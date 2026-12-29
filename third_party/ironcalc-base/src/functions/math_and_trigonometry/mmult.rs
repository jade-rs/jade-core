use super::matrix::{flush_matrix_underflow, matrix_numbers};
use crate::{
    calc_result::CalcResult,
    expressions::{
        parser::{ArrayNode, Node},
        token::Error,
        types::CellReferenceIndex,
    },
    model::Model,
};

impl<'a> Model<'a> {
    // ── MMULT ─────────────────────────────────────────────────────────────────

    /// `=MMULT(array1, array2)`
    ///
    /// Returns the matrix product of two arrays. The number of columns of
    /// `array1` must equal the number of rows of `array2`. All entries must
    /// be numeric. Empty cells, booleans, and strings in either argument yield
    /// `#VALUE!`. Errors are propagated. Overflow yields `#NUM!`.
    pub(crate) fn fn_mmult(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 2 {
            return CalcResult::new_args_number_error(cell);
        }

        let a = match self.eval_matrix(&args[0], cell) {
            Ok(d) => d,
            Err(e) => return e,
        };
        let b = match self.eval_matrix(&args[1], cell) {
            Ok(d) => d,
            Err(e) => return e,
        };

        // Excel validates both arrays before checking their dimensions.
        let a_num = match matrix_numbers(&a, cell) {
            Ok(numbers) => numbers,
            Err(error) => return error,
        };
        let b_num = match matrix_numbers(&b, cell) {
            Ok(numbers) => numbers,
            Err(error) => return error,
        };

        if a.is_empty() || a[0].is_empty() || b.is_empty() || b[0].is_empty() {
            return CalcResult::new_error(
                Error::VALUE,
                cell,
                "MMULT requires non-empty arrays".to_string(),
            );
        }

        let m = a.len();
        let k = a[0].len();
        let k2 = b.len();
        let n = b[0].len();

        if k != k2 {
            return CalcResult::new_error(
                Error::VALUE,
                cell,
                "MMULT dimension mismatch".to_string(),
            );
        }

        if a.iter().any(|row| row.len() != k) {
            return CalcResult::new_error(
                Error::VALUE,
                cell,
                "MMULT array1 is not rectangular".to_string(),
            );
        }
        if b.iter().any(|row| row.len() != n) {
            return CalcResult::new_error(
                Error::VALUE,
                cell,
                "MMULT array2 is not rectangular".to_string(),
            );
        }

        let mut result: Vec<Vec<ArrayNode>> = Vec::with_capacity(m);
        // Classic matrix multiplication: C[i][j] = sum over p of A[i][p] * B[p][j].
        for a_row in a_num.chunks_exact(k) {
            let mut row = Vec::with_capacity(n);
            for j in 0..n {
                let mut s = 0.0f64;
                for (p, a_entry) in a_row.iter().enumerate() {
                    s += flush_matrix_underflow(a_entry * b_num[p * n + j]);
                }
                if s.is_infinite() || s.is_nan() {
                    return CalcResult::new_error(
                        Error::NUM,
                        cell,
                        "MMULT result overflow".to_string(),
                    );
                }
                row.push(ArrayNode::Number(s));
            }
            result.push(row);
        }

        CalcResult::Array(result)
    }
}
