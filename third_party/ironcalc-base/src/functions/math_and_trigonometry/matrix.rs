use crate::{
    calc_result::CalcResult,
    expressions::{
        parser::{ArrayNode, Node},
        token::Error,
        types::CellReferenceIndex,
    },
    functions::math_and_trigonometry::array_size::check_array_size,
    model::Model,
};

fn matrix_number(node: &ArrayNode, cell: CellReferenceIndex) -> Result<f64, CalcResult> {
    match node {
        ArrayNode::Number(v) => Ok(*v),
        ArrayNode::Boolean(_) | ArrayNode::Empty | ArrayNode::String(_) => {
            Err(CalcResult::new_error(
                Error::VALUE,
                cell,
                "matrix requires numeric values".to_string(),
            ))
        }
        ArrayNode::Error(e) => Err(CalcResult::new_error(
            e.clone(),
            cell,
            "matrix received an error value".to_string(),
        )),
    }
}

/// Read matrix elements in row-major order, returning the first invalid value.
pub(super) fn matrix_numbers(
    matrix: &[Vec<ArrayNode>],
    cell: CellReferenceIndex,
) -> Result<Vec<f64>, CalcResult> {
    matrix
        .iter()
        .flatten()
        .map(|node| matrix_number(node, cell))
        .collect()
}

/// Coerce a matrix to row-major numbers and validate that it is square.
fn to_square_matrix(
    arr: &[Vec<ArrayNode>],
    cell: CellReferenceIndex,
) -> Result<(usize, Vec<f64>), CalcResult> {
    // Excel reports invalid entries before rejecting the dimensions.
    let mat = matrix_numbers(arr, cell)?;
    let n = arr.len();
    if n == 0 {
        return Err(CalcResult::new_error(
            Error::VALUE,
            cell,
            "matrix must be non-empty".to_string(),
        ));
    }
    if arr.iter().any(|row| row.len() != n) {
        return Err(CalcResult::new_error(
            Error::VALUE,
            cell,
            "MDETERM/MINVERSE requires a square matrix".to_string(),
        ));
    }
    Ok((n, mat))
}

/// LU decomposition with partial pivoting (in-place).
/// Returns (sign, swaps) where swaps[k] is the row swapped with row k at step k.
/// After the call `mat` holds the LU factors (L below diagonal, U on/above diagonal).
fn lu_decompose(mat: &mut [f64], n: usize) -> Result<(f64, Vec<usize>), ()> {
    let mut swaps: Vec<usize> = vec![0; n];
    let mut sign = 1.0f64;

    for col in 0..n {
        let mut max_val = mat[col * n + col].abs();
        let mut max_row = col;
        for row in (col + 1)..n {
            let v = mat[row * n + col].abs();
            if v > max_val {
                max_val = v;
                max_row = row;
            }
        }
        if max_val == 0.0 {
            return Err(());
        }
        swaps[col] = max_row;
        if max_row != col {
            for k in 0..n {
                mat.swap(col * n + k, max_row * n + k);
            }
            sign = -sign;
        }
        let pivot = mat[col * n + col];
        for row in (col + 1)..n {
            mat[row * n + col] /= pivot;
            for k in (col + 1)..n {
                let tmp = mat[col * n + k];
                mat[row * n + k] -= mat[row * n + col] * tmp;
            }
        }
    }
    Ok((sign, swaps))
}

impl<'a> Model<'a> {
    pub(super) fn eval_matrix(
        &mut self,
        arg: &Node,
        cell: CellReferenceIndex,
    ) -> Result<Vec<Vec<ArrayNode>>, CalcResult> {
        match self.evaluate_node_in_context(arg, cell) {
            CalcResult::Range { left, right } => Ok(self.evaluate_range(left, right)),
            CalcResult::Array(array) => Ok(array),
            CalcResult::Number(number) => Ok(vec![vec![ArrayNode::Number(number)]]),
            error @ CalcResult::Error { .. } => Err(error),
            _ => Err(CalcResult::new_error(
                Error::VALUE,
                cell,
                "matrix requires numeric values".to_string(),
            )),
        }
    }

    // ── MDETERM ───────────────────────────────────────────────────────────────

    /// `=MDETERM(array)`
    ///
    /// Returns the determinant of a square matrix using LU decomposition
    /// with partial pivoting.
    pub(crate) fn fn_mdeterm(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 1 {
            return CalcResult::new_args_number_error(cell);
        }
        let arr = match self.eval_matrix(&args[0], cell) {
            Ok(a) => a,
            Err(e) => return e,
        };
        let (n, mut mat) = match to_square_matrix(&arr, cell) {
            Ok(v) => v,
            Err(e) => return e,
        };

        match lu_decompose(&mut mat, n) {
            Err(()) => CalcResult::Number(0.0),
            Ok((sign, _)) => {
                let mut det = sign;
                for i in 0..n {
                    det *= mat[i * n + i];
                }
                CalcResult::from_number(det, cell)
            }
        }
    }

    // ── MINVERSE ──────────────────────────────────────────────────────────────

    /// `=MINVERSE(array)`
    ///
    /// Returns the inverse of a square matrix via LU decomposition.
    /// Returns `#NUM!` for a singular matrix.
    pub(crate) fn fn_minverse(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 1 {
            return CalcResult::new_args_number_error(cell);
        }
        let arr = match self.eval_matrix(&args[0], cell) {
            Ok(a) => a,
            Err(e) => return e,
        };
        let (n, mut mat) = match to_square_matrix(&arr, cell) {
            Ok(v) => v,
            Err(e) => return e,
        };

        let (_, swaps) = match lu_decompose(&mut mat, n) {
            Ok(v) => v,
            Err(()) => {
                return CalcResult::new_error(Error::NUM, cell, "matrix is singular".to_string())
            }
        };

        // Solve A*X = I column by column: apply P, then forward/back substitution.
        let mut inv = vec![0.0f64; n * n];
        let mut col_vec = vec![0.0f64; n];
        for col in 0..n {
            // Build identity column, then apply the same row swaps (P * e_col).
            col_vec.fill(0.0);
            col_vec[col] = 1.0;
            for (i, &s) in swaps.iter().enumerate() {
                col_vec.swap(i, s);
            }
            // Forward substitution (L * y = P*e_col); L has implicit 1s on diagonal.
            for i in 1..n {
                for k in 0..i {
                    col_vec[i] -= mat[i * n + k] * col_vec[k];
                }
            }
            // Back substitution (U * x = y).
            for i in (0..n).rev() {
                for k in (i + 1)..n {
                    col_vec[i] -= mat[i * n + k] * col_vec[k];
                }
                col_vec[i] /= mat[i * n + i];
            }
            for row in 0..n {
                inv[row * n + col] = col_vec[row];
            }
        }

        let result = inv
            .chunks_exact(n)
            .map(|row| {
                row.iter()
                    .map(|&number| {
                        crate::cast::calc_result_to_array_node(CalcResult::from_number(
                            number, cell,
                        ))
                    })
                    .collect()
            })
            .collect();
        CalcResult::Array(result)
    }

    // ── MUNIT ─────────────────────────────────────────────────────────────────

    /// `=MUNIT(dimension)`
    ///
    /// Returns the identity matrix of the given size.
    pub(crate) fn fn_munit(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 1 {
            return CalcResult::new_args_number_error(cell);
        }
        let n = match self.get_number(&args[0], cell) {
            Ok(v) => v.trunc() as i64,
            Err(e) => return e,
        };
        if n <= 0 {
            return CalcResult::new_error(
                Error::VALUE,
                cell,
                "MUNIT requires a positive integer".to_string(),
            );
        }
        let n = n as usize;
        if let Some((error, message)) = check_array_size(n, n) {
            return CalcResult::new_error(error, cell, message);
        }
        let result: Vec<Vec<ArrayNode>> = (0..n)
            .map(|i| {
                (0..n)
                    .map(|j| ArrayNode::Number(if i == j { 1.0 } else { 0.0 }))
                    .collect()
            })
            .collect();
        CalcResult::Array(result)
    }
}
