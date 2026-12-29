use chrono::Datelike;

use crate::{
    calc_result::CalcResult,
    constants::{EXCEL_DATE_BASE, LAST_COLUMN, LAST_ROW},
    expressions::{
        parser::{ArrayNode, Node},
        token::Error,
        types::CellReferenceIndex,
    },
    formatter::{
        dates::from_excel_date,
        format::{parse_conversion_number_text, parse_mixed_fraction_text},
    },
    model::Model,
};

mod accrint;
mod financial_bonds;
mod financial_depreciation;
mod financial_util;

use super::date_and_time::parse_timevalue_clock;
use super::lookup_and_reference::array_node_to_calc_result;
use financial_util::{compute_irr, compute_npv, compute_rate, compute_xirr, compute_xnpv};

// See:
// https://github.com/apache/openoffice/blob/c014b5f2b55cff8d4b0c952d5c16d62ecde09ca1/main/scaddins/source/analysis/financial.cxx

fn tbill_days(settlement: i64, maturity: i64) -> Option<f64> {
    // Excel applies the 1904 epoch offset again when checking Treasury dates.
    // The offset affects the anniversary and date range, not the elapsed days.
    let epoch_offset = i64::from(crate::date_system::base() - crate::constants::EXCEL_DATE_BASE);
    let end = from_excel_date(maturity + epoch_offset).ok()?;
    let minimum = i64::from(crate::date_system::minimum_serial());
    let mut start = from_excel_date((settlement + epoch_offset).max(minimum)).ok()?;
    let days = maturity - settlement;
    if days <= 0 {
        return None;
    }
    if settlement < minimum {
        // Serial zero is the day before the 1900 date system's first day.
        start = start.pred_opt()?;
    }
    if start.year() >= 9999 {
        return None;
    }
    let leap_day = (start.month(), start.day()) == (2, 29)
        || (!crate::date_system::is_1904() && settlement == 60);
    let (month, day) = if leap_day {
        (3, 1)
    } else {
        (start.month(), start.day())
    };
    ((end.year(), end.month(), end.day()) <= (start.year() + 1, month, day)).then_some(days as f64)
}

fn compute_payment(
    rate: f64,
    nper: f64,
    pv: f64,
    fv: f64,
    period_start: bool,
) -> Result<f64, (Error, String)> {
    if rate == 0.0 {
        if nper == 0.0 {
            return Err((Error::NUM, "Period count must be non zero".to_string()));
        }
        return Ok(-(pv + fv) / nper);
    }
    if rate <= -1.0 {
        return Err((Error::NUM, "Rate must be > -1".to_string()));
    };
    let exponent = nper * rate.ln_1p();
    let result = if rate > 0.0 && 1.0 - (-exponent).exp() == 1.0 {
        // Once the discount disappears from the denominator, Excel drops the
        // future value and computes the payment without the growing power.
        let payment_rate = if period_start {
            rate / (1.0 + rate)
        } else {
            rate
        };
        -pv * payment_rate
    } else {
        let growth = exponent.exp();
        let denominator = -exponent.exp_m1();
        if period_start {
            (fv + pv * growth) * rate / ((1.0 + rate) * denominator)
        } else {
            (fv * rate + pv * rate * growth) / denominator
        }
    };
    if result.is_nan() || result.is_infinite() {
        return Err((Error::NUM, "Invalid result".to_string()));
    }
    Ok(result)
}

fn payment_discount_denominator(exponent: f64) -> f64 {
    if exponent >= std::f64::consts::LN_2 {
        // This denominator is in [0.5, 1], where a 64-bit significand
        // rounds the discount in units of 2^-64 before conversion to f64.
        const EXTENDED_PRECISION_SCALE: f64 = (1u128 << 64) as f64;
        let discount = (-exponent).exp();
        let rounded_discount =
            (discount * EXTENDED_PRECISION_SCALE).round_ties_even() / EXTENDED_PRECISION_SCALE;
        1.0 - rounded_discount
    } else {
        -(-exponent).exp_m1()
    }
}

fn compute_rounded_payment(
    rate: f64,
    nper: f64,
    pv: f64,
    fv: f64,
    period_start: bool,
) -> Result<f64, (Error, String)> {
    if rate <= 0.0 || nper <= 0.0 || pv != 0.0 {
        return compute_payment(rate, nper, pv, fv, period_start);
    }

    let denominator = payment_discount_denominator(nper * rate.ln_1p());
    let payment_rate = if period_start {
        rate / (1.0 + rate)
    } else {
        rate
    };
    // PMT subtracts the discounted future balance before applying the rate.
    // IPMT accrues interest from the internal payment calculation.
    let payment = (fv - fv / denominator) * payment_rate;
    if !payment.is_finite() {
        return Err((Error::NUM, "Invalid result".to_string()));
    }
    Ok(payment)
}

fn compute_future_value(
    rate: f64,
    nper: f64,
    pmt: f64,
    pv: f64,
    period_start: bool,
) -> Result<f64, (Error, String)> {
    if rate == 0.0 {
        return Ok(-pv - pmt * nper);
    }
    if rate == -1.0 && nper < 0.0 {
        return Err((Error::DIV, "Divide by zero".to_string()));
    }

    let growth = (1.0 + rate).powf(nper);
    future_value_with_growth(rate, pmt, pv, period_start, growth, growth - 1.0)
}

fn future_value_with_growth(
    rate: f64,
    pmt: f64,
    pv: f64,
    period_start: bool,
    growth: f64,
    increment: f64,
) -> Result<f64, (Error, String)> {
    let fv = if period_start {
        -pv * growth - pmt * (1.0 + rate) * increment / rate
    } else {
        -pv * growth - pmt * increment / rate
    };
    if fv.is_nan() {
        return Err((Error::NUM, "Invalid result".to_string()));
    }
    if !fv.is_finite() {
        return Err((Error::DIV, "Divide by zero".to_string()));
    }
    Ok(fv)
}

fn compute_ipmt(
    rate: f64,
    period: f64,
    period_count: f64,
    present_value: f64,
    future_value: f64,
    period_start: bool,
) -> Result<f64, (Error, String)> {
    if rate > 0.0 {
        let log_rate = rate.ln_1p();
        if payment_discount_denominator(period_count * log_rate) == 1.0 {
            validate_installment_period(period, period_count)?;
            if period_start && period == 1.0 {
                return Ok(0.0);
            }
            // Once the full-term denominator rounds to one, discount the
            // future value over the remaining term to recover the balance.
            let remaining_exponent = (period_count - (period - 1.0)) * log_rate;
            let remaining_discount = payment_discount_denominator(remaining_exponent);
            let interest_rate = if period_start {
                rate / (1.0 + rate)
            } else {
                rate
            };
            let discounted_balance = (present_value + future_value) * remaining_discount;
            // Excel treats a subnormal discounted balance as zero.
            let discounted_balance = if discounted_balance.is_subnormal() {
                0.0
            } else {
                discounted_balance
            };
            let interest = (future_value - discounted_balance) * interest_rate;
            if !interest.is_finite() {
                return Err((Error::NUM, "Invalid result".to_string()));
            }
            return Ok(interest);
        }
    }

    // http://www.staff.city.ac.uk/o.s.kerr/CompMaths/WSheet4.pdf
    // https://www.experts-exchange.com/articles/1948/A-Guide-to-the-PMT-FV-IPMT-and-PPMT-Functions.html
    // type = 0 (end of period)
    // impt = -[(1+rate)^(period-1)*(pv*rate+pmt)-pmt]
    // ipmt = FV(rate, period-1, payment, pv, type) * rate
    // type = 1 (beginning of period)
    // ipmt = (FV(rate, period-2, payment, pv, type) - payment) * rate
    let payment = compute_payment(
        rate,
        period_count,
        present_value,
        future_value,
        period_start,
    )?;
    compute_installment_interest(
        rate,
        period,
        period_count,
        present_value,
        period_start,
        payment,
    )
}

fn validate_installment_period(period: f64, period_count: f64) -> Result<(), (Error, String)> {
    if period < 1.0 || period >= period_count + 1.0 {
        return Err((
            Error::NUM,
            format!("Period must be between 1 and {}", period_count + 1.0),
        ));
    }
    Ok(())
}

fn compute_installment_interest(
    rate: f64,
    period: f64,
    period_count: f64,
    present_value: f64,
    period_start: bool,
    payment: f64,
) -> Result<f64, (Error, String)> {
    validate_installment_period(period, period_count)?;
    if period == 1.0 && period_start {
        Ok(0.0)
    } else {
        let p = if period_start {
            period - 2.0
        } else {
            period - 1.0
        };
        let c = if period_start { -payment } else { 0.0 };
        let fv = if rate == 0.0 {
            -present_value - payment * p
        } else {
            let exponent = p * rate.ln_1p();
            future_value_with_growth(
                rate,
                payment,
                present_value,
                period_start,
                exponent.exp(),
                exponent.exp_m1(),
            )?
        };
        Ok((fv + c) * rate)
    }
}

fn compute_ppmt(
    rate: f64,
    period: f64,
    period_count: f64,
    present_value: f64,
    future_value: f64,
    period_start: bool,
) -> Result<f64, (Error, String)> {
    let total_value = present_value + future_value;
    if !total_value.is_finite() {
        return Err((Error::NUM, "Invalid result".to_string()));
    }
    let payment_fn = if period_start && period == 1.0 {
        compute_rounded_payment
    } else {
        compute_payment
    };
    let payment = payment_fn(
        rate,
        period_count,
        present_value,
        future_value,
        period_start,
    )?;
    validate_installment_period(period, period_count)?;
    if rate == 0.0 || (period_start && period == 1.0) {
        return Ok(payment);
    }

    let principal = installment_principal(rate, period, period_count, total_value, period_start);
    if !principal.is_finite() {
        return Err((Error::NUM, "Invalid result".to_string()));
    }
    Ok(principal)
}

// Compute the principal directly so subtracting the interest does not cancel it.
fn installment_principal(
    rate: f64,
    period: f64,
    period_count: f64,
    total_value: f64,
    period_start: bool,
) -> f64 {
    let log_rate = rate.ln_1p();
    let elapsed = period - if period_start { 2.0 } else { 1.0 };
    let full_growth = period_count * log_rate;
    let (growth, rate_factor) = if rate > 0.0 {
        (
            ((elapsed - period_count) * log_rate).exp(),
            rate / (-full_growth).exp_m1(),
        )
    } else {
        ((elapsed * log_rate).exp(), -rate / full_growth.exp_m1())
    };
    total_value * rate_factor * growth
}

// These formulas revolve around compound interest and annuities.
// The financial functions pv, rate, nper, pmt and fv:
// rate = interest rate per period
// nper (number of periods) = loan term
// pv (present value) = loan amount
// fv (future value) = cash balance after last payment. Default is 0
// type = the annuity type indicates when payments are due
//         * 0 (default) Payments are made at the end of the period
//         * 1 Payments are made at the beginning of the period (like a lease or rent)
// The variable period_start is true if type is 1
// They are linked by the formulas:
// If rate != 0
//   $pv*(1+rate)^nper+pmt*(1+rate*type)*((1+rate)^nper-1)/rate+fv=0$
// If rate = 0
//   $pmt*nper+pv+fv=0$
// All, except for rate are easily solvable in terms of the others.
// In these formulas the payment (pmt) is normally negative

enum CashFlowElement {
    Cell(CellReferenceIndex),
    Array(ArrayNode),
}

struct CashFlowSeries {
    len: u64,
    elements: Box<dyn Iterator<Item = CashFlowElement>>,
}

fn xirr_decimal_text(text: &str, number: f64) -> Option<f64> {
    if !number.is_finite() {
        return None;
    }
    let (mantissa, exponent) = text.split_once(['e', 'E']).unwrap_or((text, "0"));
    let exponent = i64::from(exponent.parse::<i32>().ok()?);
    let mantissa = mantissa.trim_start_matches(['+', '-']);
    let (integer, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let first_digit = integer
        .bytes()
        .chain(fraction.bytes())
        .position(|digit| digit != b'0');
    let Some(first_digit) = first_digit else {
        let zero_exponent = exponent - fraction.len() as i64;
        return (-308..=308).contains(&zero_exponent).then_some(number);
    };
    let decimal_exponent = exponent + integer.len() as i64 - 1 - first_digit as i64;
    if !(-309..=307).contains(&decimal_exponent) {
        return None;
    }

    // The first 15-digit decimal above the minimum normal double stays nonzero.
    const MIN_NORMAL_TEXT: f64 = 2.225_073_858_507_21e-308;
    Some(if number.abs() < MIN_NORMAL_TEXT {
        0.0
    } else {
        number
    })
}

// Depreciation functions treat this lower range as zero during period and factor validation.
const MIN_DEPRECIATION_INPUT: f64 = f64::MIN_POSITIVE / 16.0;

impl<'a> Model<'a> {
    fn get_array_of_numbers_generic(
        &mut self,
        value: CalcResult,
        cell: &CellReferenceIndex,
        accept_number_node: bool,
        handle_empty_cell: impl Fn() -> Result<Option<f64>, CalcResult>,
        handle_non_number_cell: impl Fn() -> Result<Option<f64>, CalcResult>,
    ) -> Result<Vec<f64>, CalcResult> {
        let mut values = Vec::new();
        match value {
            CalcResult::Number(value) if accept_number_node => values.push(value),
            CalcResult::Number(_) => {
                return Err(CalcResult::new_error(
                    Error::VALUE,
                    *cell,
                    "Expected range of numbers".to_string(),
                ));
            }
            CalcResult::Range { left, right } => {
                if left.sheet != right.sheet {
                    return Err(CalcResult::new_error(
                        Error::VALUE,
                        *cell,
                        "Ranges are in different sheets".to_string(),
                    ));
                }
                let sheet = left.sheet;
                let row1 = left.row;
                let mut row2 = right.row;
                let column1 = left.column;
                let mut column2 = right.column;
                if row1 == 1 && row2 == LAST_ROW {
                    row2 = self
                        .workbook
                        .worksheet(sheet)
                        .map_err(|_| {
                            CalcResult::new_error(
                                Error::ERROR,
                                *cell,
                                format!("Invalid worksheet index: '{sheet}'"),
                            )
                        })?
                        .dimension()
                        .max_row;
                }
                if column1 == 1 && column2 == LAST_COLUMN {
                    column2 = self
                        .workbook
                        .worksheet(sheet)
                        .map_err(|_| {
                            CalcResult::new_error(
                                Error::ERROR,
                                *cell,
                                format!("Invalid worksheet index: '{sheet}'"),
                            )
                        })?
                        .dimension()
                        .max_column;
                }
                for row in row1..=row2 {
                    for column in column1..=column2 {
                        let cell_ref = CellReferenceIndex { sheet, row, column };
                        match self.evaluate_cell(cell_ref) {
                            CalcResult::Number(value) => values.push(value),
                            error @ CalcResult::Error { .. } => return Err(error),
                            CalcResult::EmptyCell => {
                                if let Some(value) = handle_empty_cell()? {
                                    values.push(value);
                                }
                            }
                            _ => {
                                if let Some(value) = handle_non_number_cell()? {
                                    values.push(value);
                                }
                            }
                        }
                    }
                }
            }
            CalcResult::Array(arr) => {
                for row in arr {
                    for node in row {
                        match node {
                            ArrayNode::Number(f) => values.push(f),
                            ArrayNode::Error(e) => {
                                return Err(CalcResult::new_error(
                                    e,
                                    *cell,
                                    "Error in array".to_string(),
                                ));
                            }
                            ArrayNode::Empty => {
                                if let Some(value) = handle_empty_cell()? {
                                    values.push(value);
                                }
                            }
                            _ => {
                                if let Some(value) = handle_non_number_cell()? {
                                    values.push(value);
                                }
                            }
                        }
                    }
                }
            }
            error @ CalcResult::Error { .. } => return Err(error),
            _ => {
                handle_non_number_cell()?;
            }
        }
        Ok(values)
    }

    fn get_array_of_numbers(
        &mut self,
        arg: &Node,
        cell: &CellReferenceIndex,
    ) -> Result<Vec<f64>, CalcResult> {
        let value = self.evaluate_node_in_context(arg, *cell);
        self.get_array_of_numbers_generic(
            value,
            cell,
            true,        // accept_number_node
            || Ok(None), // Ignore empty cells
            || Ok(None), // Ignore non-number cells
        )
    }

    fn xnpv_series(
        &mut self,
        arg: &Node,
        cell: CellReferenceIndex,
    ) -> Result<CashFlowSeries, CalcResult> {
        let value = match self.evaluate_node_in_context(arg, cell) {
            CalcResult::Range { left, right } if left == right => self.evaluate_cell(left),
            value => value,
        };
        let value = match value {
            value @ (CalcResult::Range { .. } | CalcResult::Array(_)) => value,
            scalar => CalcResult::Number(self.cast_to_number(scalar, cell)?),
        };
        Self::cash_flow_series(value, cell)
    }

    fn cash_flow_series(
        value: CalcResult,
        cell: CellReferenceIndex,
    ) -> Result<CashFlowSeries, CalcResult> {
        let series = match value {
            CalcResult::Range { left, right } => {
                if left.sheet != right.sheet {
                    return Err(CalcResult::new_error(
                        Error::VALUE,
                        cell,
                        "Ranges are in different sheets".to_string(),
                    ));
                }
                let len = u64::try_from(right.row - left.row + 1).unwrap_or(0)
                    * u64::try_from(right.column - left.column + 1).unwrap_or(0);
                let elements = (left.row..=right.row).flat_map(move |row| {
                    (left.column..=right.column).map(move |column| {
                        CashFlowElement::Cell(CellReferenceIndex {
                            sheet: left.sheet,
                            row,
                            column,
                        })
                    })
                });
                CashFlowSeries {
                    len,
                    elements: Box::new(elements),
                }
            }
            CalcResult::Array(array) => CashFlowSeries {
                len: array.iter().map(|row| row.len() as u64).sum(),
                elements: Box::new(array.into_iter().flatten().map(CashFlowElement::Array)),
            },
            error @ CalcResult::Error { .. } => return Err(error),
            scalar => CashFlowSeries {
                len: 1,
                elements: Box::new(std::iter::once(CashFlowElement::Array(
                    crate::cast::calc_result_to_array_node(scalar),
                ))),
            },
        };
        Ok(series)
    }

    fn xnpv_number(
        &mut self,
        element: CashFlowElement,
        cell: CellReferenceIndex,
    ) -> Result<Option<f64>, CalcResult> {
        match element {
            CashFlowElement::Cell(reference) => match self.evaluate_cell(reference) {
                CalcResult::Number(number) => Ok(Some(number)),
                error @ CalcResult::Error { .. } => Err(error),
                _ => Ok(None),
            },
            CashFlowElement::Array(ArrayNode::Number(number)) => Ok(Some(number)),
            CashFlowElement::Array(ArrayNode::Error(error)) => Err(CalcResult::new_error(
                error,
                cell,
                "Error in array".to_string(),
            )),
            CashFlowElement::Array(_) => Ok(None),
        }
    }

    fn xirr_number(
        &mut self,
        element: CashFlowElement,
        cell: CellReferenceIndex,
    ) -> Result<f64, CalcResult> {
        let value = match element {
            CashFlowElement::Cell(reference) => self.evaluate_cell(reference),
            CashFlowElement::Array(value) => {
                crate::functions::lookup_and_reference::array_node_to_calc_result(&value, cell)
            }
        };
        self.xirr_finite_number(value, cell)
    }

    fn xirr_finite_number(
        &mut self,
        value: CalcResult,
        cell: CellReferenceIndex,
    ) -> Result<f64, CalcResult> {
        let error = if let CalcResult::String(text) = &value {
            let text = text.trim();
            if let Ok(number) = text.parse::<f64>() {
                return xirr_decimal_text(text, number).ok_or_else(|| {
                    CalcResult::new_error(
                        Error::VALUE,
                        cell,
                        "Expected a finite number".to_string(),
                    )
                });
            }
            Error::VALUE
        } else {
            Error::NUM
        };
        let number = self.cast_to_number_no_bools(value, cell)?;
        if !number.is_finite() {
            return Err(CalcResult::new_error(
                error,
                cell,
                "Expected a finite number".to_string(),
            ));
        }
        Ok(number)
    }

    fn get_localized_financial_number(
        &mut self,
        arg: &Node,
        cell: CellReferenceIndex,
    ) -> Result<f64, CalcResult> {
        let value = self.evaluate_node_in_context(arg, cell);
        self.cast_to_localized_argument_number(&value, cell)
    }

    /// PMT(rate, nper, pv, [fv], [type])
    pub(crate) fn fn_pmt(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if !(3..=5).contains(&args.len()) {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_loan_arguments(args, cell, true, |[rate, nper, pv, fv, timing]| {
            compute_rounded_payment(rate, nper, pv, fv, timing != 0.0)
                .map_err(|(error, message)| CalcResult::new_error(error, cell, message))
        })
    }

    // PV(rate, nper, pmt, [fv], [type])
    pub(crate) fn fn_pv(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        let arg_count = args.len();
        if !(3..=5).contains(&arg_count) {
            return CalcResult::new_args_number_error(cell);
        }
        let rate = match self.get_localized_financial_number(&args[0], cell) {
            Ok(f) => f,
            Err(s) => return s,
        };
        // nper
        let period_count = match self.get_localized_financial_number(&args[1], cell) {
            Ok(f) => f,
            Err(s) => return s,
        };
        // pmt
        let payment = match self.get_localized_financial_number(&args[2], cell) {
            Ok(f) => f,
            Err(s) => return s,
        };
        // fv
        let future_value = if arg_count > 3 {
            match self.get_localized_financial_number(&args[3], cell) {
                Ok(f) => f,
                Err(s) => return s,
            }
        } else {
            0.0
        };
        let period_start = if arg_count > 4 {
            match self.get_localized_financial_number(&args[4], cell) {
                Ok(f) => f != 0.0,
                Err(s) => return s,
            }
        } else {
            // at the end of the period
            false
        };
        if rate == 0.0 {
            return CalcResult::Number(-future_value - payment * period_count);
        }
        if rate == -1.0 {
            return CalcResult::Error {
                error: Error::DIV,
                origin: cell,
                message: "Rate must be != -1".to_string(),
            };
        };
        let rate_nper = (1.0 + rate).powf(period_count);
        let result = if period_start {
            // type = 1
            -(future_value * rate + payment * (1.0 + rate) * (rate_nper - 1.0)) / (rate * rate_nper)
        } else {
            (-future_value * rate - payment * (rate_nper - 1.0)) / (rate * rate_nper)
        };
        if result.is_nan() || result.is_infinite() {
            return CalcResult::Error {
                error: Error::NUM,
                origin: cell,
                message: "Invalid result".to_string(),
            };
        }

        CalcResult::Number(result)
    }

    // RATE(nper, pmt, pv, [fv], [type], [guess])
    pub(crate) fn fn_rate(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if !(3..=6).contains(&args.len()) {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            // The defaults survive only for arguments that are absent. An
            // explicit blank guess is coerced to zero like any other value.
            let mut numbers = [0.0, 0.0, 0.0, 0.0, 0.0, 0.1];
            for (number, value) in numbers.iter_mut().zip(values) {
                *number = match model.cast_to_number(value.clone(), cell) {
                    Ok(value) => value,
                    Err(error) => return error,
                };
            }
            let [nper, pmt, pv, fv, timing, guess] = numbers;
            match compute_rate(pv, fv, nper, pmt, i32::from(timing != 0.0), guess) {
                Ok(rate) => CalcResult::Number(rate),
                Err((error, message)) => CalcResult::new_error(error, cell, message),
            }
        })
    }

    // NPER(rate,pmt,pv,[fv],[type])
    pub(crate) fn fn_nper(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        let arg_count = args.len();
        if !(3..=5).contains(&arg_count) {
            return CalcResult::new_args_number_error(cell);
        }
        let rate = match self.get_localized_financial_number(&args[0], cell) {
            Ok(f) => f,
            Err(s) => return s,
        };
        // pmt
        let payment = match self.get_localized_financial_number(&args[1], cell) {
            Ok(f) => f,
            Err(s) => return s,
        };
        // pv
        let present_value = match self.get_localized_financial_number(&args[2], cell) {
            Ok(f) => f,
            Err(s) => return s,
        };
        // fv
        let future_value = if arg_count > 3 {
            match self.get_localized_financial_number(&args[3], cell) {
                Ok(f) => f,
                Err(s) => return s,
            }
        } else {
            0.0
        };
        let period_start = if arg_count > 4 {
            match self.get_localized_financial_number(&args[4], cell) {
                Ok(f) => f != 0.0,
                Err(s) => return s,
            }
        } else {
            // at the end of the period
            false
        };
        if rate == 0.0 {
            if payment == 0.0 {
                return CalcResult::Error {
                    error: Error::DIV,
                    origin: cell,
                    message: "Divide by zero".to_string(),
                };
            }
            return CalcResult::Number(-(future_value + present_value) / payment);
        }
        if rate < -1.0 {
            return CalcResult::Error {
                error: Error::NUM,
                origin: cell,
                message: "Rate must be > -1".to_string(),
            };
        };
        let rate_nper = if period_start {
            // type = 1
            if payment != 0.0 {
                let term = payment * (1.0 + rate) / rate;
                (1.0 - future_value / term) / (1.0 + present_value / term)
            } else {
                -future_value / present_value
            }
        } else {
            // type = 0
            if payment != 0.0 {
                let term = payment / rate;
                (1.0 - future_value / term) / (1.0 + present_value / term)
            } else {
                -future_value / present_value
            }
        };
        if rate_nper <= 0.0 {
            return CalcResult::Error {
                error: Error::NUM,
                origin: cell,
                message: "Cannot compute.".to_string(),
            };
        }
        let result = rate_nper.ln() / (1.0 + rate).ln();
        CalcResult::Number(result)
    }

    // FV(rate, nper, pmt, [pv], [type])
    pub(crate) fn fn_fv(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        let arg_count = args.len();
        if !(3..=5).contains(&arg_count) {
            return CalcResult::new_args_number_error(cell);
        }
        let rate = match self.get_localized_financial_number(&args[0], cell) {
            Ok(f) => f,
            Err(s) => return s,
        };
        // number of periods
        let nper = match self.get_localized_financial_number(&args[1], cell) {
            Ok(f) => f,
            Err(s) => return s,
        };
        // payment
        let pmt = match self.get_localized_financial_number(&args[2], cell) {
            Ok(f) => f,
            Err(s) => return s,
        };
        // present value
        let pv = if arg_count > 3 {
            match self.get_localized_financial_number(&args[3], cell) {
                Ok(f) => f,
                Err(s) => return s,
            }
        } else {
            0.0
        };
        let period_start = if arg_count > 4 {
            match self.get_localized_financial_number(&args[4], cell) {
                Ok(f) => f != 0.0,
                Err(s) => return s,
            }
        } else {
            // at the end of the period
            false
        };
        match compute_future_value(rate, nper, pmt, pv, period_start) {
            Ok(f) => CalcResult::Number(f),
            Err(error) => CalcResult::Error {
                error: error.0,
                origin: cell,
                message: error.1,
            },
        }
    }

    // IPMT(rate, per, nper, pv, [fv], [type])
    pub(crate) fn fn_ipmt(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.installment_payment(args, cell, false)
    }

    // PPMT(rate, per, nper, pv, [fv], [type])
    pub(crate) fn fn_ppmt(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.installment_payment(args, cell, true)
    }

    fn installment_payment(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
        principal: bool,
    ) -> CalcResult {
        if !(4..=6).contains(&args.len()) {
            return CalcResult::new_args_number_error(cell);
        }
        let payment = if principal {
            compute_ppmt
        } else {
            compute_ipmt
        };
        self.map_loan_arguments(args, cell, true, |[rate, period, nper, pv, fv, timing]| {
            payment(rate, period, nper, pv, fv, timing != 0.0)
                .map_err(|(error, message)| CalcResult::new_error(error, cell, message))
        })
    }

    // NPV(rate, value1, [value2],...)
    // npv = Sum[value[i]/(1+rate)^i, {i, 1, n}]
    pub(crate) fn fn_npv(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        let arg_count = args.len();
        if arg_count < 2 {
            return CalcResult::new_args_number_error(cell);
        }
        let rate = match self.get_formatted_argument_number(&args[0], cell) {
            Ok(rate) => rate,
            Err(error) => return error,
        };

        // Scalar coercion errors take precedence over errors inside ranges and arrays.
        let mut cash_flows = Vec::with_capacity(arg_count - 1);
        for arg in &args[1..] {
            let value = self.evaluate_node_with_reference(arg, cell);
            let value = match value {
                CalcResult::String(_) | CalcResult::Boolean(_) | CalcResult::EmptyArg => {
                    match self.cast_to_formatted_argument_number(&value, cell) {
                        Ok(value) => CalcResult::Number(value),
                        Err(error) => return error,
                    }
                }
                error @ CalcResult::Error { .. } => return error,
                value => value,
            };
            cash_flows.push(value);
        }

        let mut values = Vec::new();
        for value in cash_flows {
            match value {
                CalcResult::Number(value) => values.push(value),
                CalcResult::Range { .. } | CalcResult::Array(_) => {
                    match self.get_array_of_numbers_generic(
                        value,
                        &cell,
                        true,
                        || Ok(None),
                        || Ok(None),
                    ) {
                        Ok(numbers) => values.extend(numbers),
                        Err(error) => return error,
                    }
                }
                _ => {}
            }
        }
        if rate == -1.0 {
            return CalcResult::new_error(
                Error::DIV,
                cell,
                "A rate of -100% makes the discount factor zero".to_string(),
            );
        }
        match compute_npv(rate, &values) {
            Ok(value) if value.is_finite() => CalcResult::Number(value),
            Ok(_) => {
                CalcResult::new_error(Error::NUM, cell, "NPV result is not finite".to_string())
            }
            Err(error) => CalcResult::new_error(error.0, cell, error.1),
        }
    }

    // Returns the internal rate of return for a series of cash flows represented by the numbers
    // in values.
    // These cash flows do not have to be even, as they would be for an annuity.
    // However, the cash flows must occur at regular intervals, such as monthly or annually.
    // The internal rate of return is the interest rate received for an investment consisting
    // of payments (negative values) and income (positive values) that occur at regular periods

    // IRR(values, [guess])
    pub(crate) fn fn_irr(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        let arg_count = args.len();
        if arg_count > 2 || arg_count == 0 {
            return CalcResult::new_args_number_error(cell);
        }
        let values = match self.evaluate_node_with_reference(&args[0], cell) {
            error @ CalcResult::Error { .. } => return error,
            values => values,
        };
        let guess = if arg_count == 2 {
            match self.get_formatted_argument_number(&args[1], cell) {
                Ok(f) => f,
                Err(s) => return s,
            }
        } else {
            0.1
        };
        if matches!(values, CalcResult::String(_) | CalcResult::Boolean(_)) {
            return CalcResult::new_error(
                Error::VALUE,
                cell,
                "Expected numeric cash flows".to_string(),
            );
        }
        let values = match self.get_array_of_numbers_generic(
            values,
            &cell,
            true,
            || Ok(None),
            || Ok(None),
        ) {
            Ok(values) => values,
            Err(_) => {
                return CalcResult::new_error(
                    Error::VALUE,
                    cell,
                    "Invalid value in cash flows".to_string(),
                );
            }
        };
        match compute_irr(&values, guess) {
            Ok(f) => CalcResult::Number(f),
            Err(error) => CalcResult::Error {
                error: error.0,
                origin: cell,
                message: error.1,
            },
        }
    }

    // XNPV(rate, values, dates)
    pub(crate) fn fn_xnpv(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 3 {
            return CalcResult::new_args_number_error(cell);
        }
        match self.xnpv(args, cell) {
            Ok(value) => CalcResult::Number(value),
            Err(error) => error,
        }
    }

    fn xnpv(&mut self, args: &[Node], cell: CellReferenceIndex) -> Result<f64, CalcResult> {
        let rate = self.evaluate_node_in_context(&args[0], cell);
        if matches!(rate, CalcResult::Boolean(_)) {
            return Err(CalcResult::new_error(
                Error::VALUE,
                cell,
                "Expecting numeric discount rate".into(),
            ));
        }
        let rate = self.cast_to_formatted_argument_number(&rate, cell)?;
        let values = self.xnpv_series(&args[1], cell)?;
        let dates = self.xnpv_series(&args[2], cell)?;
        if rate <= 0.0 {
            return Err(CalcResult::new_error(
                Error::NUM,
                cell,
                "Rate needs to be > 0".to_string(),
            ));
        }
        if values.len != dates.len {
            return Err(CalcResult::new_error(
                Error::NUM,
                cell,
                "Values and dates must be the same length".to_string(),
            ));
        }
        let mut pairs = values.elements.zip(dates.elements);
        let Some((first_value, first_date)) = pairs.next() else {
            return Err(CalcResult::new_error(
                Error::NUM,
                cell,
                "Not enough values".to_string(),
            ));
        };

        // XNPV tests serials against the same numeric limits in both date systems.
        let min_date = f64::from(crate::constants::MINIMUM_DATE_SERIAL_NUMBER);
        let max_date = f64::from(crate::constants::MAXIMUM_DATE_SERIAL_NUMBER);
        let expect_number = |number: Option<f64>, error| {
            number.ok_or_else(|| CalcResult::new_error(error, cell, "Expected number".to_string()))
        };
        let serial = |number, error| {
            let date = expect_number(number, error)?.floor();
            if (min_date..=max_date).contains(&date) {
                Ok(date)
            } else {
                Err(CalcResult::new_error(
                    Error::NUM,
                    cell,
                    "Invalid number for date".to_string(),
                ))
            }
        };

        // The starting date is needed before processing any of the cash flows.
        let first_date = serial(self.xnpv_number(first_date, cell)?, Error::VALUE)?;
        let first_value = expect_number(self.xnpv_number(first_value, cell)?, Error::VALUE)?;
        let mut cash_flows = vec![first_value];
        let mut serials = vec![first_date];

        // Check both errors in a pair before converting its values.
        for (value, date) in pairs {
            let value = self.xnpv_number(value, cell)?;
            let date = self.xnpv_number(date, cell)?;
            let date = serial(date, Error::NUM)?;
            if date < first_date {
                return Err(CalcResult::new_error(
                    Error::NUM,
                    cell,
                    "Date precedes the starting date".to_string(),
                ));
            }
            cash_flows.push(expect_number(value, Error::NUM)?);
            serials.push(date);
        }
        compute_xnpv(rate, &cash_flows, &serials)
            .map_err(|(error, message)| CalcResult::new_error(error, cell, message))
    }

    // XIRR(values, dates, [guess])
    pub(crate) fn fn_xirr(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        let arg_count = args.len();
        if !(2..=3).contains(&arg_count) {
            return CalcResult::new_args_number_error(cell);
        }
        match self.xirr(args, cell) {
            Ok(value) => CalcResult::Number(value),
            Err(error) => error,
        }
    }

    fn xirr(&mut self, args: &[Node], cell: CellReferenceIndex) -> Result<f64, CalcResult> {
        let guess = match args.get(2) {
            None | Some(Node::EmptyArgKind) => 0.1,
            Some(arg) => {
                let value = self.evaluate_node_in_context(arg, cell);
                self.xirr_finite_number(value, cell)?
            }
        };
        if guess <= -1.0 {
            return Err(CalcResult::new_error(
                Error::NUM,
                cell,
                "Rate initial guess must be > -1".to_string(),
            ));
        }
        let values = Self::cash_flow_series(self.evaluate_node_in_context(&args[0], cell), cell)?;
        let dates = Self::cash_flow_series(self.evaluate_node_in_context(&args[1], cell), cell)?;
        if values.len != dates.len {
            return Err(CalcResult::new_error(
                Error::NUM,
                cell,
                "Values and dates must be the same length".to_string(),
            ));
        }
        if values.len < 2 {
            return Err(CalcResult::new_error(
                Error::NA,
                cell,
                "At least two cash flows are required".to_string(),
            ));
        }
        let max_date = f64::from(crate::date_system::maximum_serial());
        let mut serials = Vec::new();
        for date in dates.elements {
            let date = self.xirr_number(date, cell)?.floor();
            if !(0.0..=max_date).contains(&date) {
                return Err(CalcResult::new_error(
                    Error::NUM,
                    cell,
                    "Invalid number for date".to_string(),
                ));
            }
            serials.push(date);
        }
        let cash_flows = values
            .elements
            .map(|value| self.xirr_number(value, cell))
            .collect::<Result<Vec<_>, _>>()?;
        compute_xirr(&cash_flows, &serials, guess)
            .map_err(|(error, message)| CalcResult::new_error(error, cell, message))
    }

    //  MIRR(values, finance_rate, reinvest_rate)
    // The formula is:
    // $$ (-NPV(r1, v_p) * (1+r1)^y)/(NPV(r2, v_n)*(1+r2))^(1/y)-1$$
    // where:
    // $r1$ is the reinvest_rate, $r2$ the finance_rate
    // $v_p$ the vector of positive values
    // $v_n$ the vector of negative values
    // and $y$ is dimension of $v$ - 1 (number of years)
    pub(crate) fn fn_mirr(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 3 {
            return CalcResult::new_args_number_error(cell);
        }
        let finance_rate = match self.get_formatted_argument_number(&args[1], cell) {
            Ok(f) => f,
            Err(s) => return s,
        };
        let reinvest_rate = match self.get_formatted_argument_number(&args[2], cell) {
            Ok(f) => f,
            Err(s) => return s,
        };
        let values = match self.get_array_of_numbers(&args[0], &cell) {
            Ok(s) => s,
            Err(error) => return error,
        };
        let mut positive_values = Vec::new();
        let mut negative_values = Vec::new();
        let mut last_negative_index = None;
        for (index, &value) in values.iter().enumerate() {
            let (positive, negative) = if value < 0.0 {
                last_negative_index = Some(index);
                (0.0, value)
            } else {
                (value, 0.0)
            };
            positive_values.push(positive);
            negative_values.push(negative);
        }
        if values.len() < 2
            || last_negative_index.is_none()
            || reinvest_rate == -1.0
            || (finance_rate == -1.0 && last_negative_index != Some(0))
        {
            return CalcResult::new_error(
                Error::DIV,
                cell,
                "Invalid data for MIRR function".to_string(),
            );
        }
        let years = values.len() as f64;
        let top = match compute_npv(reinvest_rate, &positive_values) {
            Ok(npv) => -npv * (1.0 + reinvest_rate).powf(years),
            Err((error, message)) => return CalcResult::new_error(error, cell, message),
        };
        let bottom = if finance_rate == -1.0 {
            // The only outflow is at the start and does not need discounting.
            negative_values[0]
        } else {
            match compute_npv(finance_rate, &negative_values) {
                Ok(npv) => npv * (1.0 + finance_rate),
                Err((error, message)) => return CalcResult::new_error(error, cell, message),
            }
        };

        let result = (top / bottom).powf(1.0 / (years - 1.0)) - 1.0;
        if result.is_infinite() {
            return CalcResult::new_error(Error::DIV, cell, "Division by 0".to_string());
        }
        if result.is_nan() {
            return CalcResult::new_error(Error::NUM, cell, "Invalid data for MIRR".to_string());
        }
        CalcResult::Number(result)
    }

    // ISPMT(rate, per, nper, pv)
    // Formula is:
    // $$pv*rate*\left(\frac{per}{nper}-1\right)$$
    pub(crate) fn fn_ispmt(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 4 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let mut numbers = [0.0; 4];
            for (number, value) in numbers.iter_mut().zip(values) {
                *number = match model.cast_to_formatted_argument_number(value, cell) {
                    Ok(number) => number,
                    Err(error) => return error,
                };
            }
            let [rate, per, nper, pv] = numbers;
            if nper.abs() < f64::MIN_POSITIVE {
                return CalcResult::new_error(Error::DIV, cell, "Division by 0".into());
            }

            // Excel subtracts the periods before multiplying and divides last.
            let flush_underflow = |number: f64| {
                if number.is_subnormal() {
                    0.0
                } else {
                    number
                }
            };
            let remaining_value = flush_underflow((per - nper) * pv);
            let interest = flush_underflow(remaining_value * rate);
            let result = flush_underflow(interest / nper);
            if !result.is_finite() {
                return CalcResult::new_error(Error::NUM, cell, "Interest is out of range".into());
            }
            CalcResult::Number(result)
        })
    }

    // RRI(nper, pv, fv)
    // Formula is
    // $$ \left(\frac{fv}{pv}\right)^{\frac{1}{nper}}-1  $$
    pub(crate) fn fn_rri(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 3 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let nper = match model.cast_to_formatted_argument_number(&values[0], cell) {
                Ok(f) => f,
                Err(s) => return s,
            };
            let pv = match model.cast_to_formatted_argument_number(&values[1], cell) {
                Ok(f) => f,
                Err(s) => return s,
            };
            let fv = match model.cast_to_formatted_argument_number(&values[2], cell) {
                Ok(f) => f,
                Err(s) => return s,
            };
            if nper <= 0.0 {
                return CalcResult::new_error(Error::NUM, cell, "nper should be >0".to_string());
            }
            if pv == 0.0 {
                if fv == 0.0 {
                    return CalcResult::Number(0.0);
                }
                return CalcResult::new_error(Error::NUM, cell, "Division by 0".to_string());
            }
            if fv == 0.0 {
                return CalcResult::Number(-1.0);
            }
            if pv.is_sign_negative() != fv.is_sign_negative() {
                return CalcResult::new_error(
                    Error::NUM,
                    cell,
                    "Present and future values must have the same sign".to_string(),
                );
            }
            if nper.is_subnormal() || pv.is_subnormal() {
                return CalcResult::new_error(Error::DIV, cell, "Division by 0".to_string());
            }
            if fv == pv {
                return CalcResult::Number(0.0);
            }
            let result = (fv / pv).powf(1.0 / nper) - 1.0;
            if result.is_infinite() {
                return CalcResult::new_error(Error::NUM, cell, "Division by 0".to_string());
            }
            if result.is_nan() {
                return CalcResult::new_error(Error::NUM, cell, "Invalid data for RRI".to_string());
            }

            CalcResult::Number(result)
        })
    }

    // SLN(cost, salvage, life)
    // Formula is:
    // $$ \frac{cost-salvage}{life} $$
    pub(crate) fn fn_sln(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 3 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let cost = match model.cast_to_formatted_argument_number(&values[0], cell) {
                Ok(f) => f,
                Err(s) => return s,
            };
            let salvage = match model.cast_to_formatted_argument_number(&values[1], cell) {
                Ok(f) => f,
                Err(s) => return s,
            };
            let life = match model.cast_to_formatted_argument_number(&values[2], cell) {
                Ok(f) => f,
                Err(s) => return s,
            };
            if life == 0.0 || life.is_subnormal() {
                return CalcResult::new_error(Error::DIV, cell, "Division by 0".to_string());
            }
            CalcResult::from_number((cost - salvage) / life, cell)
        })
    }

    // SYD(cost, salvage, life, per)
    // Formula is:
    // $$ \frac{(cost-salvage)*(life-per+1)*2}{life*(life+1)} $$
    pub(crate) fn fn_syd(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 4 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let cost = match model.cast_to_formatted_argument_number(&values[0], cell) {
                Ok(f) => f,
                Err(s) => return s,
            };
            let salvage = match model.cast_to_formatted_argument_number(&values[1], cell) {
                Ok(f) => f,
                Err(s) => return s,
            };
            let life = match model.cast_to_formatted_argument_number(&values[2], cell) {
                Ok(f) => f,
                Err(s) => return s,
            };
            let per = match model.cast_to_formatted_argument_number(&values[3], cell) {
                Ok(f) => f,
                Err(s) => return s,
            };
            if salvage < 0.0 || per > life || per < MIN_DEPRECIATION_INPUT {
                return CalcResult::new_error(
                    Error::NUM,
                    cell,
                    "Invalid depreciation arguments".into(),
                );
            }
            let denominator = (life * (life + 1.0)) / 2.0;
            if denominator < f64::MIN_POSITIVE || !denominator.is_finite() {
                return CalcResult::new_error(
                    Error::DIV,
                    cell,
                    "Depreciation denominator out of range".into(),
                );
            }
            let periods = life - per + 1.0;
            let weighted = (cost - salvage) * periods;
            if !weighted.is_finite() {
                return CalcResult::from_number(weighted, cell);
            }
            if weighted.is_subnormal() || (periods / denominator).is_subnormal() {
                return CalcResult::Number(0.0);
            }
            CalcResult::from_number(weighted / denominator, cell)
        })
    }

    fn compounding_argument(
        &mut self,
        value: &CalcResult,
        cell: CellReferenceIndex,
    ) -> Result<f64, CalcResult> {
        match value {
            CalcResult::EmptyArg => Err(CalcResult::new_error(
                Error::NA,
                cell,
                "Missing argument".into(),
            )),
            CalcResult::Boolean(_) => Err(CalcResult::new_error(
                Error::VALUE,
                cell,
                "Expecting number".into(),
            )),
            _ => self.cast_to_formatted_argument_number(value, cell),
        }
    }

    // NOMINAL(effective_rate, npery)
    // Formula is:
    // $$ n\times\left(\left(1+r\right)^{\frac{1}{n}}-1\right) $$
    // where:
    //   $r$ is the effective interest rate
    //   $n$ is the number of periods per year
    pub(crate) fn fn_nominal(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 2 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let effect_rate = match model.compounding_argument(&values[0], cell) {
                Ok(f) => f,
                Err(s) => return s,
            };
            let npery = match model.compounding_argument(&values[1], cell) {
                Ok(f) => f.floor(),
                Err(s) => return s,
            };
            if effect_rate <= 0.0 || npery < 1.0 {
                return CalcResult::new_error(Error::NUM, cell, "Invalid arguments".to_string());
            }
            let result = ((1.0 + effect_rate).powf(1.0 / npery) - 1.0) * npery;
            if result.is_infinite() {
                return CalcResult::new_error(Error::DIV, cell, "Division by 0".to_string());
            }
            if result.is_nan() {
                return CalcResult::new_error(Error::NUM, cell, "Invalid data for RRI".to_string());
            }

            CalcResult::Number(result)
        })
    }

    // EFFECT(nominal_rate, npery)
    // Formula is:
    // $$ \left(1+\frac{r}{n}\right)^n-1 $$
    // where:
    //   $r$ is the nominal interest rate
    //   $n$ is the number of periods per year
    pub(crate) fn fn_effect(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 2 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let nominal_rate = match model.compounding_argument(&values[0], cell) {
                Ok(f) => f,
                Err(s) => return s,
            };
            let npery = match model.compounding_argument(&values[1], cell) {
                Ok(f) => f.floor(),
                Err(s) => return s,
            };
            if nominal_rate <= 0.0 || npery < 1.0 {
                return CalcResult::new_error(Error::NUM, cell, "Invalid arguments".to_string());
            }
            let base = 1.0 + nominal_rate / npery;
            let result = if npery < f64::from(u32::MAX) {
                // Excel uses successive squaring until the period count reaches 2^32 - 1.
                let mut power = npery as u32;
                let mut factor = base;
                let mut growth = 1.0;
                while power != 0 {
                    if power & 1 != 0 {
                        growth *= factor;
                    }
                    power >>= 1;
                    factor *= factor;
                }
                growth - 1.0
            } else {
                base.powf(npery) - 1.0
            };
            if !result.is_finite() {
                return CalcResult::new_error(
                    Error::NUM,
                    cell,
                    "Invalid EFFECT result".to_string(),
                );
            }

            CalcResult::Number(result)
        })
    }

    // PDURATION(rate, pv, fv)
    // Formula is:
    // $$ \frac{log(fv) - log(pv)}{log(1+r)} $$
    // where:
    //   * $r$ is the interest rate per period
    //   * $pv$ is the present value of the investment
    //   * $fv$ is the desired future value of the investment
    pub(crate) fn fn_pduration(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 3 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let rate = match model.cast_to_formatted_argument_number(&values[0], cell) {
                Ok(f) => f,
                Err(s) => return s,
            };
            let pv = match model.cast_to_formatted_argument_number(&values[1], cell) {
                Ok(f) => f,
                Err(s) => return s,
            };
            let fv = match model.cast_to_formatted_argument_number(&values[2], cell) {
                Ok(f) => f,
                Err(s) => return s,
            };
            if fv <= 0.0 || pv <= 0.0 || rate <= 0.0 {
                return CalcResult::new_error(Error::NUM, cell, "Invalid arguments".to_string());
            }
            let log_growth = (1.0 + rate).ln();
            if log_growth == 0.0 {
                return CalcResult::new_error(Error::DIV, cell, "Division by 0".to_string());
            }
            let result = (fv.ln() - pv.ln()) / log_growth;
            if result.is_infinite() {
                return CalcResult::new_error(Error::DIV, cell, "Division by 0".to_string());
            }
            if result.is_nan() {
                return CalcResult::new_error(Error::NUM, cell, "Invalid data for RRI".to_string());
            }

            CalcResult::Number(result)
        })
    }

    // This next three functions deal with Treasure Bills or T-Bills for short
    // They are zero-coupon that mature in one year or less.
    //  Definitions:
    //    $r$ be the discount rate
    //    $v$ the face value of the Bill
    //    $p$ the price of the Bill
    //    $d_m$ is the number of days from the settlement to maturity
    // Then:
    //   $$ p = v \times\left(1-\frac{d_m}{r}\right) $$
    // If d_m is less than 183 days the he Bond Equivalent Yield (BEY, here $y$) is given by:
    // $$ y = \frac{F - B}{M}\times \frac{365}{d_m} = \frac{365\times r}{360-r\times d_m}
    // If d_m>= 183 days things are a bit more complicated.
    // Let $d_e = d_m - 365/2$ if $d_m <= 365$ or $d_e = 183$ if $d_m = 366$.
    // $$ v = p\times \left(1+\frac{y}{2}\right)\left(1+d_e\times\frac{y}{365}\right) $$
    // Together with the previous relation of $p$ and $v$ gives us a quadratic equation for $y$.

    fn get_tbill_arguments(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
    ) -> Result<(f64, f64), CalcResult> {
        if args.len() != 3 {
            return Err(CalcResult::new_args_number_error(cell));
        }
        let settlement = self.get_number_no_bools(&args[0], cell)?;
        let maturity = self.get_number_no_bools(&args[1], cell)?;
        let quote = self.get_number_no_bools(&args[2], cell)?;
        let valid_date = 0.0..=f64::from(crate::date_system::maximum_serial());
        if !valid_date.contains(&settlement) || !valid_date.contains(&maturity) || quote <= 0.0 {
            return Err(CalcResult::new_error(
                Error::NUM,
                cell,
                "Dates must be in range and the quote must be positive".to_string(),
            ));
        }
        let days = tbill_days(settlement as i64, maturity as i64).ok_or_else(|| {
            CalcResult::new_error(
                Error::NUM,
                cell,
                "Maturity must follow settlement by at most one year".to_string(),
            )
        })?;
        Ok((days, quote))
    }

    // TBILLEQ(settlement, maturity, discount)
    pub(crate) fn fn_tbilleq(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        let (d_m, discount) = match self.get_tbill_arguments(args, cell) {
            Ok(arguments) => arguments,
            Err(error) => return error,
        };
        let result = if d_m < 183.0 {
            let denominator = 360.0 - discount * d_m;
            if denominator < 0.0 {
                return CalcResult::new_error(
                    Error::NUM,
                    cell,
                    "The implied bill price is negative".to_string(),
                );
            }
            365.0 * discount / denominator
        } else {
            let year = if d_m == 366.0 { 366.0 } else { 365.0 };
            let fraction = d_m / year;
            let price = 100.0 * (1.0 - d_m * discount / 360.0);
            if price <= 0.0 {
                return CalcResult::new_error(Error::NUM, cell, "Invalid bill price".to_string());
            }
            // Solve the semiannual yield equation using the per-100 bill price.
            let term = 2.0 * fraction - 1.0;
            let discriminant = fraction * fraction - term * (1.0 - 100.0 / price);
            2.0 * (discriminant.sqrt() - fraction) / term
        };
        if result.is_infinite() {
            return CalcResult::new_error(Error::DIV, cell, "Division by 0".to_string());
        }
        if result.is_nan() {
            return CalcResult::new_error(Error::NUM, cell, "Invalid data for RRI".to_string());
        }

        CalcResult::Number(result)
    }

    // TBILLPRICE(settlement, maturity, discount)
    pub(crate) fn fn_tbillprice(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        let (d_m, discount) = match self.get_tbill_arguments(args, cell) {
            Ok(arguments) => arguments,
            Err(error) => return error,
        };
        let result = 100.0 * (1.0 - discount * d_m / 360.0);
        if result.is_infinite() {
            return CalcResult::new_error(Error::DIV, cell, "Division by 0".to_string());
        }
        if result.is_nan() || result < 0.0 {
            return CalcResult::new_error(Error::NUM, cell, "Invalid data for RRI".to_string());
        }

        CalcResult::Number(result)
    }

    // TBILLYIELD(settlement, maturity, pr)
    pub(crate) fn fn_tbillyield(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        let (days, pr) = match self.get_tbill_arguments(args, cell) {
            Ok(arguments) => arguments,
            Err(error) => return error,
        };
        let result = (100.0 - pr) * 360.0 / (pr * days);

        CalcResult::Number(result)
    }

    fn required_financial_number(
        &mut self,
        value: CalcResult,
        cell: CellReferenceIndex,
    ) -> Result<f64, CalcResult> {
        match value {
            CalcResult::EmptyArg => Err(CalcResult::new_error(
                Error::NA,
                cell,
                "Missing argument".into(),
            )),
            CalcResult::Boolean(_) => Err(CalcResult::new_error(
                Error::VALUE,
                cell,
                "Expecting number".into(),
            )),
            value => self.cast_to_number_with_finite_text(value, cell),
        }
    }

    fn required_formatted_financial_number(
        &mut self,
        value: CalcResult,
        cell: CellReferenceIndex,
    ) -> Result<f64, CalcResult> {
        match value {
            CalcResult::String(_) => self.cast_to_formatted_argument_number(&value, cell),
            value => self.required_financial_number(value, cell),
        }
    }

    fn dollar_fraction_argument(
        &mut self,
        value: &CalcResult,
        cell: CellReferenceIndex,
    ) -> Result<f64, CalcResult> {
        match value {
            CalcResult::String(_) => self.cast_to_localized_argument_number(value, cell),
            value => self.required_financial_number(value.clone(), cell),
        }
    }

    // DOLLARDE(fractional_dollar, fraction)
    pub(crate) fn fn_dollarde(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 2 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let fractional_dollar = match model.dollar_fraction_argument(&values[0], cell) {
                Ok(f) => f,
                Err(s) => return s,
            };
            let fraction = match model.dollar_fraction_argument(&values[1], cell) {
                Ok(f) => f,
                Err(s) => return s,
            };
            if fraction < 0.0 {
                return CalcResult::new_error(
                    Error::NUM,
                    cell,
                    "fraction should be >= 1".to_string(),
                );
            }
            // `fraction` is truncated to an integer; if that is 0 it is a DIV/0.
            let a_base = fraction.trunc();
            if a_base < 1.0 {
                return CalcResult::new_error(
                    Error::DIV,
                    cell,
                    "fraction should be >= 1".to_string(),
                );
            }
            // See LibreOffice/ExcelFinancialFunctions: the fractional part is scaled
            // by 10^ceil(log10(a_base)) and divided by the fraction base.
            let dollar = fractional_dollar.trunc();
            let remainder = fractional_dollar - dollar;
            let digits = 10f64.powf(a_base.log10().ceil());
            CalcResult::Number(remainder * digits / a_base + dollar)
        })
    }

    // DOLLARFR(decimal_dollar, fraction)
    pub(crate) fn fn_dollarfr(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 2 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let decimal_dollar = match model.dollar_fraction_argument(&values[0], cell) {
                Ok(f) => f,
                Err(s) => return s,
            };
            let fraction = match model.dollar_fraction_argument(&values[1], cell) {
                Ok(f) => f,
                Err(s) => return s,
            };
            if fraction < 0.0 {
                return CalcResult::new_error(
                    Error::NUM,
                    cell,
                    "fraction should be >= 1".to_string(),
                );
            }
            // `fraction` is truncated to an integer; if that is 0 it is a DIV/0.
            let a_base = fraction.trunc();
            if a_base < 1.0 {
                return CalcResult::new_error(
                    Error::DIV,
                    cell,
                    "fraction should be >= 1".to_string(),
                );
            }
            // Inverse of DOLLARDE: the decimal remainder is expressed in fractional
            // units (a_base) and scaled down by 10^ceil(log10(a_base)).
            let dollar = decimal_dollar.trunc();
            let remainder = decimal_dollar - dollar;
            let digits = 10f64.powf(a_base.log10().ceil());
            CalcResult::Number(remainder * a_base / digits.abs() + dollar)
        })
    }

    // CUMIPMT(rate, nper, pv, start_period, end_period, type)
    pub(crate) fn fn_cumipmt(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.cumulative_payment(args, cell, false)
    }

    // CUMPRINC(rate, nper, pv, start_period, end_period, type)
    pub(crate) fn fn_cumprinc(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.cumulative_payment(args, cell, true)
    }

    fn cumulative_payment(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
        principal: bool,
    ) -> CalcResult {
        if args.len() != 6 {
            return CalcResult::new_args_number_error(cell);
        }
        if args.iter().any(|arg| matches!(arg, Node::EmptyArgKind)) {
            return CalcResult::new_error(
                Error::NA,
                cell,
                "Missing cumulative payment argument".into(),
            );
        }
        self.map_loan_arguments(
            args,
            cell,
            false,
            |[rate, nper, pv, start_period, end_period, timing]| {
                let period_start = match timing {
                    0.0 => false,
                    1.0 => true,
                    _ => {
                        return Err(CalcResult::new_error(
                            Error::NUM,
                            cell,
                            "Invalid payment timing".into(),
                        ));
                    }
                };
                if rate <= 0.0
                    || nper <= 0.0
                    || pv <= 0.0
                    || start_period < 1.0
                    || start_period > end_period
                    || end_period > nper
                {
                    return Err(CalcResult::new_error(
                        Error::NUM,
                        cell,
                        "Invalid cumulative payment parameters".into(),
                    ));
                }

                // Only whole periods within the validated bounds contribute.
                let first = start_period.ceil() as i32;
                let last = end_period.trunc() as i32;
                if first > last {
                    return Ok(0.0);
                }
                let payment = || {
                    compute_payment(rate, nper, pv, 0.0, period_start)
                        .map_err(|(error, message)| CalcResult::new_error(error, cell, message))
                };
                let full_growth = nper * rate.ln_1p();
                // Once interest can exceed half a payment, subtracting it can erase
                // the much smaller principal. Preserve Excel's accumulation order
                // for short, low-rate loans, where that subtraction is well conditioned.
                let (total_principal, payment) = if full_growth > std::f64::consts::LN_2 {
                    let total_principal = (first..=last)
                        .map(|period| {
                            if period == 1 && period_start {
                                let discount = -(-full_growth).exp_m1();
                                -pv * (rate / (1.0 + rate)) / discount
                            } else {
                                installment_principal(
                                    rate,
                                    f64::from(period),
                                    nper,
                                    pv,
                                    period_start,
                                )
                            }
                        })
                        .sum::<f64>();
                    if !total_principal.is_finite() {
                        return Err(CalcResult::new_error(
                            Error::NUM,
                            cell,
                            "Invalid result".into(),
                        ));
                    }
                    if principal {
                        return Ok(total_principal);
                    }
                    (total_principal, payment()?)
                } else {
                    let payment = payment()?;
                    let mut total_principal = 0.0;
                    for period in first..=last {
                        let interest = compute_installment_interest(
                            rate,
                            f64::from(period),
                            nper,
                            pv,
                            period_start,
                            payment,
                        )
                        .map_err(|(error, message)| CalcResult::new_error(error, cell, message))?;
                        total_principal += payment - interest;
                    }
                    (total_principal, payment)
                };
                Ok(if principal {
                    total_principal
                } else {
                    // Excel subtracts cumulative principal from total payments.
                    payment * f64::from(last - first + 1) - total_principal
                })
            },
        )
    }

    fn map_loan_arguments<const N: usize>(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
        coerce_booleans: bool,
        mut calculate: impl FnMut([f64; N]) -> Result<f64, CalcResult>,
    ) -> CalcResult {
        self.map_scalar_arguments(args, cell, |model, values| {
            let mut numbers = [0.0; N];
            for (number, value) in numbers.iter_mut().zip(values) {
                let converted = if coerce_booleans || !matches!(value, CalcResult::Boolean(_)) {
                    model.cast_to_localized_argument_number(value, cell)
                } else {
                    model.cast_to_number_no_bools(value.clone(), cell)
                };
                *number = match converted {
                    Ok(value) => value,
                    Err(error) => return error,
                };
            }
            calculate(numbers)
                .map(CalcResult::Number)
                .unwrap_or_else(|error| error)
        })
    }

    // DDB(cost, salvage, life, period, [factor])
    pub(crate) fn fn_ddb(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        let arg_count = args.len();
        if !(4..=5).contains(&arg_count) {
            return CalcResult::new_args_number_error(cell);
        }
        let cost = match self.get_formatted_argument_number(&args[0], cell) {
            Ok(f) => f,
            Err(s) => return s,
        };
        let salvage = match self.get_formatted_argument_number(&args[1], cell) {
            Ok(f) => f,
            Err(s) => return s,
        };
        let life = match self.get_formatted_argument_number(&args[2], cell) {
            Ok(f) => f,
            Err(s) => return s,
        };
        let period = match self.get_formatted_argument_number(&args[3], cell) {
            Ok(f) => f,
            Err(s) => return s,
        };
        // The rate at which the balance declines.
        let factor = if arg_count > 4 {
            match self.get_formatted_argument_number(&args[4], cell) {
                Ok(f) => f,
                Err(s) => return s,
            }
        } else {
            // If factor is omitted, it is assumed to be 2 (the double-declining balance method).
            2.0
        };
        if period > life
            || cost < 0.0
            || salvage < 0.0
            || period < MIN_DEPRECIATION_INPUT
            || factor < MIN_DEPRECIATION_INPUT
        {
            return CalcResult::new_error(Error::NUM, cell, "invalid parameters".to_string());
        }
        if life.is_subnormal() {
            return CalcResult::new_error(Error::DIV, cell, "Zero useful life".to_string());
        }
        let rate = factor / life;
        let result = financial_depreciation::ddb_depreciation(cost, salvage, period, rate);
        CalcResult::from_number(result, cell)
    }

    // DB(cost, salvage, life, period, [month])
    pub(crate) fn fn_db(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        let arg_count = args.len();
        if !(4..=5).contains(&arg_count) {
            return CalcResult::new_args_number_error(cell);
        }
        let cost = match self.get_formatted_argument_number(&args[0], cell) {
            Ok(f) => f,
            Err(s) => return s,
        };
        let salvage = match self.get_formatted_argument_number(&args[1], cell) {
            Ok(f) => f,
            Err(s) => return s,
        };
        let life = match self.get_formatted_argument_number(&args[2], cell) {
            Ok(f) => f,
            Err(s) => return s,
        };
        let period = match self.get_formatted_argument_number(&args[3], cell) {
            Ok(f) => f,
            Err(s) => return s,
        };
        let month = if arg_count > 4 {
            match self.get_formatted_argument_number(&args[4], cell) {
                Ok(f) => f.trunc(),
                Err(s) => return s,
            }
        } else {
            12.0
        };
        let whole_period = period.trunc();
        if month == 12.0 && whole_period > life
            || whole_period > life + 1.0
            || month <= 0.0
            || month > 12.0
            || period < MIN_DEPRECIATION_INPUT
            || life <= 0.0
            || cost < 0.0
            || salvage < 0.0
        {
            return CalcResult::new_error(Error::NUM, cell, "invalid parameters".to_string());
        };
        if life.is_subnormal() {
            return CalcResult::new_error(Error::DIV, cell, "Zero useful life".to_string());
        }
        if cost == 0.0 {
            return CalcResult::Number(0.0);
        }
        let result = financial_depreciation::db_depreciation(cost, salvage, life, period, month);
        CalcResult::from_number(result, cell)
    }

    fn get_accrued_interest_number(
        &mut self,
        node: &Node,
        cell: CellReferenceIndex,
    ) -> Result<f64, CalcResult> {
        match self.evaluate_node_in_context(node, cell) {
            CalcResult::String(text) => parse_conversion_number_text(&text, self.locale)
                .or_else(|| parse_mixed_fraction_text(&text))
                .or_else(|| parse_timevalue_clock(&text))
                .ok_or_else(|| {
                    CalcResult::new_error(Error::VALUE, cell, "Expecting number".into())
                }),
            value => self.required_financial_number(value, cell),
        }
    }

    // ACCRINTM(issue, settlement, rate, [par], [basis])
    pub(crate) fn fn_accrintm(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        let arg_count = args.len();
        if !(3..=5).contains(&arg_count) {
            return CalcResult::new_args_number_error(cell);
        }
        let issue_serial = match self.get_accrued_interest_date(&args[0], cell) {
            Ok(serial) => serial,
            Err(s) => return s,
        };
        let settlement_serial = match self.get_accrued_interest_date(&args[1], cell) {
            Ok(serial) => serial,
            Err(s) => return s,
        };
        let rate = match self.get_accrued_interest_number(&args[2], cell) {
            Ok(f) => f,
            Err(s) => return s,
        };
        let par = match args.get(3) {
            None | Some(Node::EmptyArgKind) => 1000.0,
            Some(node) => match self.get_accrued_interest_number(node, cell) {
                Ok(f) => f,
                Err(s) => return s,
            },
        };
        let basis = match args.get(4) {
            None | Some(Node::EmptyArgKind) => 0.0,
            Some(node) => match self.get_accrued_interest_number(node, cell) {
                Ok(f) => f,
                Err(s) => return s,
            },
        };
        if rate <= 0.0 {
            return CalcResult::new_error(Error::NUM, cell, "rate must be > 0".to_string());
        }
        if par <= 0.0 {
            return CalcResult::new_error(Error::NUM, cell, "par must be > 0".to_string());
        }
        if issue_serial > settlement_serial {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "issue must not be after settlement".to_string(),
            );
        }
        match Self::year_fraction(issue_serial, settlement_serial, basis, cell) {
            CalcResult::Number(fraction) => CalcResult::Number(par * rate * fraction),
            error => error,
        }
    }

    fn get_accrued_interest_date(
        &mut self,
        node: &Node,
        cell: CellReferenceIndex,
    ) -> Result<i64, CalcResult> {
        let (value, from_reference) = self.evaluate_operand_with_reference_origin(node, cell);
        let value = match value {
            CalcResult::Range { left, right } if left == right => self.evaluate_cell(left),
            value => value,
        };
        self.cast_year_fraction_date(value, from_reference, cell)
    }

    fn get_security_date(
        &mut self,
        node: &Node,
        cell: CellReferenceIndex,
    ) -> Result<i64, CalcResult> {
        let value = self.evaluate_node_in_context(node, cell);
        let serial = match value {
            CalcResult::String(text) => {
                // These functions apply the workbook epoch offset again to parsed date text.
                let date_offset = f64::from(EXCEL_DATE_BASE - crate::date_system::base());
                parse_conversion_number_text(&text, self.locale)
                    .or_else(|| {
                        self.conversion_temporal_number_with_date_offset(&text, date_offset)
                    })
                    .ok_or_else(|| {
                        CalcResult::new_error(Error::VALUE, cell, "Invalid date text".into())
                    })?
            }
            value => self.required_financial_number(value, cell)?,
        };
        Ok(serial.floor() as i64)
    }

    fn get_security_number(
        &mut self,
        node: &Node,
        cell: CellReferenceIndex,
    ) -> Result<f64, CalcResult> {
        let value = self.evaluate_node_in_context(node, cell);
        self.required_financial_number(value, cell)
    }

    fn get_security_basis(
        &mut self,
        node: Option<&Node>,
        cell: CellReferenceIndex,
    ) -> Result<f64, CalcResult> {
        match node {
            None | Some(Node::EmptyArgKind) => Ok(0.0),
            Some(node) => self.get_security_number(node, cell),
        }
    }

    fn get_yearfrac(
        &mut self,
        start: i64,
        end: i64,
        basis: f64,
        cell: CellReferenceIndex,
    ) -> Result<f64, CalcResult> {
        let args = [
            Node::NumberKind(start as f64),
            Node::NumberKind(end as f64),
            Node::NumberKind(basis),
        ];
        match self.fn_yearfrac(&args, cell) {
            CalcResult::Number(yf) => Ok(yf),
            error => Err(error),
        }
    }

    // Day-count factors shared by PRICEMAT and YIELDMAT, mirroring
    // `getMatFactors` in ExcelFinancialFunctions: all three terms share a single
    // denominator `b = DaysInYear(issue, settlement)`, and the settlement→maturity
    // span is `dim - a` (issue-anchored), not an independent year fraction.
    //
    // Returns `(a, dim, dsm)` already divided by `b`, i.e. in year units:
    //   a   = DaysBetween(issue, settlement) / b   (= YEARFRAC(issue, settlement))
    //   dim = DaysBetween(issue, maturity)   / b
    //   dsm = dim - a
    fn get_mat_factors(
        &mut self,
        issue: i64,
        settlement: i64,
        maturity: i64,
        basis: f64,
        cell: CellReferenceIndex,
    ) -> Result<(f64, f64, f64), CalcResult> {
        let a = self.get_yearfrac(issue, settlement, basis, cell)?;
        let dim = if basis.trunc() == 1.0 {
            // Actual/Actual has a date-dependent DaysInYear, so YEARFRAC(issue,
            // maturity) would use a different denominator. Re-base onto `b` via
            // the actual day counts: dim = dim_days * a / a_days = dim_days / b.
            let a_days = (settlement - issue) as f64;
            let dim_days = (maturity - issue) as f64;
            // Callers guarantee `issue < settlement`, so `a_days > 0`; this guard
            // is defensive only.
            if a_days == 0.0 {
                return Err(CalcResult::new_error(
                    Error::DIV,
                    cell,
                    "Division by zero".to_string(),
                ));
            }
            dim_days * a / a_days
        } else {
            // Constant DaysInYear, so the common denominator is automatic.
            self.get_yearfrac(issue, maturity, basis, cell)?
        };
        let dsm = match basis.trunc() as i32 {
            2 => (maturity - settlement) as f64 / 360.0,
            3 => (maturity - settlement) as f64 / 365.0,
            _ => dim - a,
        };
        Ok((a, dim, dsm))
    }

    // DISC(settlement, maturity, pr, redemption, [basis])
    pub(crate) fn fn_disc(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        let arg_count = args.len();
        if !(4..=5).contains(&arg_count) {
            return CalcResult::new_args_number_error(cell);
        }
        let settlement = match self.get_security_date(&args[0], cell) {
            Ok(serial) => serial,
            Err(s) => return s,
        };
        let maturity = match self.get_security_date(&args[1], cell) {
            Ok(serial) => serial,
            Err(s) => return s,
        };
        let pr = match self.get_security_number(&args[2], cell) {
            Ok(f) => f,
            Err(s) => return s,
        };
        let redemption = match self.get_security_number(&args[3], cell) {
            Ok(f) => f,
            Err(s) => return s,
        };
        let basis = match self.get_security_basis(args.get(4), cell) {
            Ok(basis) => basis,
            Err(error) => return error,
        };
        if pr <= 0.0 || redemption <= 0.0 {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "pr and redemption must be > 0".to_string(),
            );
        }
        if settlement >= maturity {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "settlement must be before maturity".to_string(),
            );
        }
        let yf = match self.get_yearfrac(settlement, maturity, basis, cell) {
            Ok(f) => f,
            Err(e) => return e,
        };
        if yf == 0.0 {
            return CalcResult::new_error(Error::NUM, cell, "Day count must be positive".into());
        }
        CalcResult::Number((1.0 - pr / redemption) / yf)
    }

    // FVSCHEDULE(principal, schedule)
    pub(crate) fn fn_fvschedule(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 2 {
            return CalcResult::new_args_number_error(cell);
        }
        let principal = match self.evaluate_node_in_context(&args[0], cell) {
            CalcResult::Range { left, right } if left == right => self.evaluate_cell(left),
            CalcResult::Array(rows) => rows
                .first()
                .and_then(|row| row.first())
                .map_or(CalcResult::EmptyCell, |node| {
                    array_node_to_calc_result(node, cell)
                }),
            CalcResult::Range { .. } | CalcResult::Lambda(_) => {
                return CalcResult::new_error(Error::VALUE, cell, "Expected a principal".into());
            }
            value => value,
        };
        let principal = match self.required_formatted_financial_number(principal, cell) {
            Ok(f) => f,
            Err(s) => return s,
        };
        let schedule = match self.evaluate_node_in_context(&args[1], cell) {
            CalcResult::Range { left, right } if left == right => self.evaluate_cell(left),
            value => value,
        };
        let schedule = match schedule {
            value @ (CalcResult::Range { .. } | CalcResult::Array(_)) => self
                .get_array_of_numbers_generic(
                    value,
                    &cell,
                    false,
                    || Ok(None),
                    || {
                        Err(CalcResult::new_error(
                            Error::VALUE,
                            cell,
                            "Expected numeric rates".into(),
                        ))
                    },
                ),
            CalcResult::Lambda(_) => {
                return CalcResult::new_error(Error::VALUE, cell, "Expected numeric rates".into());
            }
            value => self
                .required_formatted_financial_number(value, cell)
                .map(|rate| vec![rate]),
        };
        let schedule = match schedule {
            Ok(s) => s,
            Err(e) => return e,
        };
        let mut result = principal;
        for rate in schedule {
            result *= 1.0 + rate;
        }
        if result.is_infinite() {
            return CalcResult::new_error(Error::DIV, cell, "Division by zero".to_string());
        }
        CalcResult::Number(result)
    }

    // INTRATE(settlement, maturity, investment, redemption, [basis])
    pub(crate) fn fn_intrate(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        let arg_count = args.len();
        if !(4..=5).contains(&arg_count) {
            return CalcResult::new_args_number_error(cell);
        }
        let settlement = match self.get_security_date(&args[0], cell) {
            Ok(serial) => serial,
            Err(s) => return s,
        };
        let maturity = match self.get_security_date(&args[1], cell) {
            Ok(serial) => serial,
            Err(s) => return s,
        };
        let investment = match self.get_security_number(&args[2], cell) {
            Ok(f) => f,
            Err(s) => return s,
        };
        let redemption = match self.get_security_number(&args[3], cell) {
            Ok(f) => f,
            Err(s) => return s,
        };
        let basis = match self.get_security_basis(args.get(4), cell) {
            Ok(basis) => basis,
            Err(error) => return error,
        };
        if investment <= 0.0 || redemption <= 0.0 {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "investment and redemption must be > 0".to_string(),
            );
        }
        if settlement >= maturity {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "settlement must be before maturity".to_string(),
            );
        }
        let yf = match self.get_yearfrac(settlement, maturity, basis, cell) {
            Ok(f) => f,
            Err(e) => return e,
        };
        if yf == 0.0 {
            return CalcResult::new_error(Error::NUM, cell, "Day count must be positive".into());
        }
        CalcResult::Number((redemption / investment - 1.0) / yf)
    }

    // PRICEDISC(settlement, maturity, discount, redemption, [basis])
    pub(crate) fn fn_pricedisc(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        let arg_count = args.len();
        if !(4..=5).contains(&arg_count) {
            return CalcResult::new_args_number_error(cell);
        }
        let settlement = match self.get_security_date(&args[0], cell) {
            Ok(serial) => serial,
            Err(s) => return s,
        };
        let maturity = match self.get_security_date(&args[1], cell) {
            Ok(serial) => serial,
            Err(s) => return s,
        };
        let discount = match self.get_security_number(&args[2], cell) {
            Ok(f) => f,
            Err(s) => return s,
        };
        let redemption = match self.get_security_number(&args[3], cell) {
            Ok(f) => f,
            Err(s) => return s,
        };
        let basis = match self.get_security_basis(args.get(4), cell) {
            Ok(basis) => basis,
            Err(error) => return error,
        };
        if discount <= 0.0 || redemption <= 0.0 {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "discount and redemption must be > 0".to_string(),
            );
        }
        if settlement >= maturity {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "settlement must be before maturity".to_string(),
            );
        }
        let yf = match self.get_yearfrac(settlement, maturity, basis, cell) {
            Ok(f) => f,
            Err(e) => return e,
        };
        CalcResult::Number(redemption * (1.0 - discount * yf))
    }

    // PRICEMAT(settlement, maturity, issue, rate, yld, [basis])
    pub(crate) fn fn_pricemat(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        let arg_count = args.len();
        if !(5..=6).contains(&arg_count) {
            return CalcResult::new_args_number_error(cell);
        }
        let settlement = match self.get_security_date(&args[0], cell) {
            Ok(serial) => serial,
            Err(s) => return s,
        };
        let maturity = match self.get_security_date(&args[1], cell) {
            Ok(serial) => serial,
            Err(s) => return s,
        };
        let issue = match self.get_security_date(&args[2], cell) {
            Ok(serial) => serial,
            Err(s) => return s,
        };
        let rate = match self.get_security_number(&args[3], cell) {
            Ok(f) => f,
            Err(s) => return s,
        };
        let yld = match self.get_security_number(&args[4], cell) {
            Ok(f) => f,
            Err(s) => return s,
        };
        let basis = match self.get_security_basis(args.get(5), cell) {
            Ok(basis) => basis,
            Err(error) => return error,
        };
        if rate < 0.0 || yld < 0.0 {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "rate and yld must be >= 0".to_string(),
            );
        }
        if settlement >= maturity {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "settlement must be before maturity".to_string(),
            );
        }
        if issue >= settlement {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "issue must be before settlement".to_string(),
            );
        }
        let (a, dim, dsm) = match self.get_mat_factors(issue, settlement, maturity, basis, cell) {
            Ok(v) => v,
            Err(e) => return e,
        };
        let denom = 1.0 + yld * dsm;
        if denom == 0.0 {
            return CalcResult::new_error(Error::DIV, cell, "Division by zero".to_string());
        }
        CalcResult::Number(100.0 * ((1.0 + rate * dim) / denom - rate * a))
    }

    // RECEIVED(settlement, maturity, investment, discount, [basis])
    pub(crate) fn fn_received(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        let arg_count = args.len();
        if !(4..=5).contains(&arg_count) {
            return CalcResult::new_args_number_error(cell);
        }
        let settlement = match self.get_security_date(&args[0], cell) {
            Ok(serial) => serial,
            Err(s) => return s,
        };
        let maturity = match self.get_security_date(&args[1], cell) {
            Ok(serial) => serial,
            Err(s) => return s,
        };
        let investment = match self.get_security_number(&args[2], cell) {
            Ok(f) => f,
            Err(s) => return s,
        };
        let discount = match self.get_security_number(&args[3], cell) {
            Ok(f) => f,
            Err(s) => return s,
        };
        let basis = match self.get_security_basis(args.get(4), cell) {
            Ok(basis) => basis,
            Err(error) => return error,
        };
        if investment <= 0.0 || discount <= 0.0 {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "investment and discount must be > 0".to_string(),
            );
        }
        if settlement >= maturity {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "settlement must be before maturity".to_string(),
            );
        }
        let yf = match self.get_yearfrac(settlement, maturity, basis, cell) {
            Ok(f) => f,
            Err(e) => return e,
        };
        let denom = 1.0 - discount * yf;
        if denom <= 0.0 {
            return CalcResult::new_error(Error::NUM, cell, "discount * yearfrac >= 1".to_string());
        }
        CalcResult::Number(investment / denom)
    }

    // YIELDDISC(settlement, maturity, pr, redemption, [basis])
    pub(crate) fn fn_yielddisc(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        let arg_count = args.len();
        if !(4..=5).contains(&arg_count) {
            return CalcResult::new_args_number_error(cell);
        }
        let settlement = match self.get_security_date(&args[0], cell) {
            Ok(serial) => serial,
            Err(s) => return s,
        };
        let maturity = match self.get_security_date(&args[1], cell) {
            Ok(serial) => serial,
            Err(s) => return s,
        };
        let pr = match self.get_security_number(&args[2], cell) {
            Ok(f) => f,
            Err(s) => return s,
        };
        let redemption = match self.get_security_number(&args[3], cell) {
            Ok(f) => f,
            Err(s) => return s,
        };
        let basis = match self.get_security_basis(args.get(4), cell) {
            Ok(basis) => basis,
            Err(error) => return error,
        };
        if pr <= 0.0 || redemption <= 0.0 {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "pr and redemption must be > 0".to_string(),
            );
        }
        if settlement >= maturity {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "settlement must be before maturity".to_string(),
            );
        }
        let yf = match self.get_yearfrac(settlement, maturity, basis, cell) {
            Ok(f) => f,
            Err(e) => return e,
        };
        if yf == 0.0 {
            return CalcResult::new_error(Error::NUM, cell, "Day count must be positive".into());
        }
        CalcResult::Number((redemption / pr - 1.0) / yf)
    }

    // YIELDMAT(settlement, maturity, issue, rate, price, [basis])
    pub(crate) fn fn_yieldmat(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        let arg_count = args.len();
        if !(5..=6).contains(&arg_count) {
            return CalcResult::new_args_number_error(cell);
        }
        let settlement = match self.get_security_date(&args[0], cell) {
            Ok(serial) => serial,
            Err(s) => return s,
        };
        let maturity = match self.get_security_date(&args[1], cell) {
            Ok(serial) => serial,
            Err(s) => return s,
        };
        let issue = match self.get_security_date(&args[2], cell) {
            Ok(serial) => serial,
            Err(s) => return s,
        };
        let rate = match self.get_security_number(&args[3], cell) {
            Ok(f) => f,
            Err(s) => return s,
        };
        let price = match self.get_security_number(&args[4], cell) {
            Ok(f) => f,
            Err(s) => return s,
        };
        let basis = match self.get_security_basis(args.get(5), cell) {
            Ok(basis) => basis,
            Err(error) => return error,
        };
        if price <= 0.0 || rate < 0.0 {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "price must be > 0 and rate >= 0".to_string(),
            );
        }
        if settlement >= maturity {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "settlement must be before maturity".to_string(),
            );
        }
        if issue >= settlement {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "issue must be before settlement".to_string(),
            );
        }
        let (a, dim, dsm) = match self.get_mat_factors(issue, settlement, maturity, basis, cell) {
            Ok(v) => v,
            Err(e) => return e,
        };
        let denom = price / 100.0 + rate * a;
        if denom == 0.0 {
            return CalcResult::new_error(Error::DIV, cell, "Division by zero".to_string());
        }
        if dsm == 0.0 {
            return CalcResult::Number(0.0);
        }
        CalcResult::Number(((1.0 + rate * dim) / denom - 1.0) / dsm)
    }
}
