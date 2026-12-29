use crate::{
    calc_result::CalcResult,
    expressions::{parser::Node, token::Error, types::CellReferenceIndex},
    model::Model,
};

// 8_i64.pow(10);
const OCT_MAX: i64 = 1_073_741_824;
const OCT_MAX_HALF: i64 = 536_870_912;
// 16_i64.pow(10)
const HEX_MAX: i64 = 1_099_511_627_776;
const HEX_MAX_HALF: i64 = 549_755_813_888;
// Binary numbers are 10 bits and the most significant bit is the sign

fn radix_to_decimal(digits: &str, radix: u32, cell: CellReferenceIndex) -> Result<i64, CalcResult> {
    if digits.is_empty() {
        return Ok(0);
    }
    let invalid = || CalcResult::new_error(Error::NUM, cell, "Invalid radix digits".into());
    if digits.len() > 10 || digits.starts_with(['+', '-']) {
        return Err(invalid());
    }

    let value = i64::from_str_radix(digits, radix).map_err(|_| invalid())?;
    let modulus = i64::from(radix).pow(10);
    Ok(if value >= modulus / 2 {
        value - modulus
    } else {
        value
    })
}

impl<'a> Model<'a> {
    fn radix_places(
        &mut self,
        value: Option<&CalcResult>,
        cell: CellReferenceIndex,
    ) -> Result<Option<i32>, CalcResult> {
        let Some(value) = value.filter(|value| !matches!(value, CalcResult::EmptyArg)) else {
            return Ok(None);
        };
        let places = self.cast_to_number_no_bools(value.clone(), cell)?.trunc() as i32;
        if !(1..=10).contains(&places) {
            return Err(CalcResult::new_error(
                Error::NUM,
                cell,
                "Places must be between 1 and 10".into(),
            ));
        }
        Ok(Some(places))
    }

    fn radix_digits(
        &mut self,
        value: &CalcResult,
        cell: CellReferenceIndex,
    ) -> Result<String, CalcResult> {
        if matches!(value, CalcResult::Boolean(_)) {
            return Err(CalcResult::new_error(
                Error::VALUE,
                cell,
                "Expected radix digits".into(),
            ));
        }
        self.cast_to_string(value.clone(), cell)
    }

    // BIN2DEC(number)
    pub(crate) fn fn_bin2dec(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 1 {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let value = match model.radix_digits(&values[0], cell) {
                Ok(f) => f,
                Err(s) => return s,
            };
            match radix_to_decimal(&value, 2, cell) {
                Ok(n) => CalcResult::Number(n as f64),
                Err(error) => error,
            }
        })
    }

    // BIN2HEX(number, [places])
    pub(crate) fn fn_bin2hex(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if !(1..=2).contains(&args.len()) {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let places = match model.radix_places(values.get(1), cell) {
                Ok(places) => places,
                Err(error) => return error,
            };
            let value = match model.radix_digits(&values[0], cell) {
                Ok(f) => f,
                Err(s) => return s,
            };
            let value = match radix_to_decimal(&value, 2, cell) {
                Ok(n) => n,
                Err(error) => return error,
            };
            if value < 0 {
                CalcResult::String(format!("{:0width$X}", HEX_MAX + value, width = 9))
            } else {
                let result = format!("{value:X}");
                if let Some(places) = places {
                    if places < result.len() as i32 {
                        return CalcResult::new_error(
                            Error::NUM,
                            cell,
                            "Not enough places".to_string(),
                        );
                    }
                    return CalcResult::String(format!(
                        "{:0width$X}",
                        value,
                        width = places as usize
                    ));
                }
                CalcResult::String(result)
            }
        })
    }

    // BIN2OCT(number, [places])
    pub(crate) fn fn_bin2oct(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if !(1..=2).contains(&args.len()) {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let places = match model.radix_places(values.get(1), cell) {
                Ok(places) => places,
                Err(error) => return error,
            };
            let value = match model.radix_digits(&values[0], cell) {
                Ok(f) => f,
                Err(s) => return s,
            };
            let value = match radix_to_decimal(&value, 2, cell) {
                Ok(n) => n,
                Err(error) => return error,
            };
            if value < 0 {
                CalcResult::String(format!("{:0width$o}", OCT_MAX + value, width = 9))
            } else {
                let result = format!("{value:o}");
                if let Some(places) = places {
                    if places < result.len() as i32 {
                        return CalcResult::new_error(
                            Error::NUM,
                            cell,
                            "Not enough places".to_string(),
                        );
                    }
                    return CalcResult::String(format!(
                        "{:0width$o}",
                        value,
                        width = places as usize
                    ));
                }
                CalcResult::String(result)
            }
        })
    }

    pub(crate) fn fn_dec2bin(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if !(1..=2).contains(&args.len()) {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let places = match model.radix_places(values.get(1), cell) {
                Ok(places) => places,
                Err(error) => return error,
            };
            let value_raw = match model.cast_to_number_no_bools(values[0].clone(), cell) {
                Ok(f) => f,
                Err(s) => return s,
            };
            let mut value = value_raw.trunc() as i64;
            if !(-512..=511).contains(&value) {
                return CalcResult::new_error(Error::NUM, cell, "Out of bounds".to_string());
            }
            if value < 0 {
                value += 1024;
            }
            let result = format!("{value:b}");
            if let Some(places) = places {
                if value_raw > 0.0 && places < result.len() as i32 {
                    return CalcResult::new_error(Error::NUM, cell, "Out of bounds".to_string());
                }
                let result = format!("{:0width$b}", value, width = places as usize);
                return CalcResult::String(result);
            }
            CalcResult::String(result)
        })
    }

    pub(crate) fn fn_dec2hex(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if !(1..=2).contains(&args.len()) {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let places = match model.radix_places(values.get(1), cell) {
                Ok(places) => places,
                Err(error) => return error,
            };
            let value_raw = match model.cast_to_number_no_bools(values[0].clone(), cell) {
                Ok(f) => f.trunc(),
                Err(s) => return s,
            };
            let mut value = value_raw.trunc() as i64;
            if !(-HEX_MAX_HALF..=HEX_MAX_HALF - 1).contains(&value) {
                return CalcResult::new_error(Error::NUM, cell, "Out of bounds".to_string());
            }
            if value < 0 {
                value += HEX_MAX;
            }
            let result = format!("{value:X}");
            if let Some(places) = places {
                if value_raw > 0.0 && places < result.len() as i32 {
                    return CalcResult::new_error(Error::NUM, cell, "Out of bounds".to_string());
                }
                let result = format!("{:0width$X}", value, width = places as usize);
                return CalcResult::String(result);
            }
            CalcResult::String(result)
        })
    }

    pub(crate) fn fn_dec2oct(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if !(1..=2).contains(&args.len()) {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let places = match model.radix_places(values.get(1), cell) {
                Ok(places) => places,
                Err(error) => return error,
            };
            let value_raw = match model.cast_to_number_no_bools(values[0].clone(), cell) {
                Ok(f) => f,
                Err(s) => return s,
            };
            let mut value = value_raw.trunc() as i64;

            if !(-OCT_MAX_HALF..=OCT_MAX_HALF - 1).contains(&value) {
                return CalcResult::new_error(Error::NUM, cell, "Out of bounds".to_string());
            }
            if value < 0 {
                value += OCT_MAX;
            }
            let result = format!("{value:o}");
            if let Some(places) = places {
                if value_raw > 0.0 && places < result.len() as i32 {
                    return CalcResult::new_error(Error::NUM, cell, "Out of bounds".to_string());
                }
                let result = format!("{:0width$o}", value, width = places as usize);
                return CalcResult::String(result);
            }
            CalcResult::String(result)
        })
    }

    // HEX2BIN(number, [places])
    pub(crate) fn fn_hex2bin(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if !(1..=2).contains(&args.len()) {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let places = match model.radix_places(values.get(1), cell) {
                Ok(places) => places,
                Err(error) => return error,
            };
            let value = match model.radix_digits(&values[0], cell) {
                Ok(s) => s,
                Err(s) => return s,
            };
            let mut value = match radix_to_decimal(&value, 16, cell) {
                Ok(value) => value,
                Err(error) => return error,
            };
            if !(-512..=511).contains(&value) {
                return CalcResult::new_error(Error::NUM, cell, "Out of bounds".to_string());
            }
            if value < 0 {
                value += 1024;
            }
            let result = format!("{value:b}");
            if let Some(places) = places {
                if value < 512 && places < result.len() as i32 {
                    return CalcResult::new_error(Error::NUM, cell, "Out of bounds".to_string());
                }
                let result = format!("{:0width$b}", value, width = places as usize);
                return CalcResult::String(result);
            }
            CalcResult::String(result)
        })
    }

    // HEX2DEC(number)
    pub(crate) fn fn_hex2dec(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if !(1..=2).contains(&args.len()) {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let value = match model.radix_digits(&values[0], cell) {
                Ok(s) => s,
                Err(s) => return s,
            };
            let value = match radix_to_decimal(&value, 16, cell) {
                Ok(value) => value,
                Err(error) => return error,
            };
            CalcResult::Number(value as f64)
        })
    }

    pub(crate) fn fn_hex2oct(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if !(1..=2).contains(&args.len()) {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let places = match model.radix_places(values.get(1), cell) {
                Ok(places) => places,
                Err(error) => return error,
            };
            let value = match model.radix_digits(&values[0], cell) {
                Ok(s) => s,
                Err(s) => return s,
            };
            let mut value = match radix_to_decimal(&value, 16, cell) {
                Ok(value) => value,
                Err(error) => return error,
            };
            if !(-OCT_MAX_HALF..=OCT_MAX_HALF - 1).contains(&value) {
                return CalcResult::new_error(Error::NUM, cell, "Out of bounds".to_string());
            }
            if value < 0 {
                value += OCT_MAX;
            }
            let result = format!("{value:o}");
            if let Some(places) = places {
                if value < OCT_MAX_HALF && places < result.len() as i32 {
                    return CalcResult::new_error(Error::NUM, cell, "Out of bounds".to_string());
                }
                let result = format!("{:0width$o}", value, width = places as usize);
                return CalcResult::String(result);
            }
            CalcResult::String(result)
        })
    }

    pub(crate) fn fn_oct2bin(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if !(1..=2).contains(&args.len()) {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let places = match model.radix_places(values.get(1), cell) {
                Ok(places) => places,
                Err(error) => return error,
            };
            let value = match model.radix_digits(&values[0], cell) {
                Ok(s) => s,
                Err(s) => return s,
            };
            let mut value = match radix_to_decimal(&value, 8, cell) {
                Ok(value) => value,
                Err(error) => return error,
            };
            if !(-512..=511).contains(&value) {
                return CalcResult::new_error(Error::NUM, cell, "Out of bounds".to_string());
            }
            if value < 0 {
                value += 1024;
            }
            let result = format!("{value:b}");
            if let Some(places) = places {
                if value < 512 && places < result.len() as i32 {
                    return CalcResult::new_error(Error::NUM, cell, "Out of bounds".to_string());
                }
                let result = format!("{:0width$b}", value, width = places as usize);
                return CalcResult::String(result);
            }
            CalcResult::String(result)
        })
    }

    pub(crate) fn fn_oct2dec(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if !(1..=2).contains(&args.len()) {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let value = match model.radix_digits(&values[0], cell) {
                Ok(s) => s,
                Err(s) => return s,
            };
            let value = match radix_to_decimal(&value, 8, cell) {
                Ok(value) => value,
                Err(error) => return error,
            };
            CalcResult::Number(value as f64)
        })
    }

    pub(crate) fn fn_oct2hex(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if !(1..=2).contains(&args.len()) {
            return CalcResult::new_args_number_error(cell);
        }
        self.map_scalar_arguments(args, cell, |model, values| {
            let places = match model.radix_places(values.get(1), cell) {
                Ok(places) => places,
                Err(error) => return error,
            };
            let value = match model.radix_digits(&values[0], cell) {
                Ok(s) => s,
                Err(s) => return s,
            };
            let mut value = match radix_to_decimal(&value, 8, cell) {
                Ok(value) => value,
                Err(error) => return error,
            };

            if !(-HEX_MAX_HALF..=HEX_MAX_HALF - 1).contains(&value) {
                return CalcResult::new_error(Error::NUM, cell, "Out of bounds".to_string());
            }
            if value < 0 {
                value += HEX_MAX;
            }
            let result = format!("{value:X}");
            if let Some(places) = places {
                if value < HEX_MAX_HALF && places < result.len() as i32 {
                    return CalcResult::new_error(Error::NUM, cell, "Out of bounds".to_string());
                }
                let result = format!("{:0width$X}", value, width = places as usize);
                return CalcResult::String(result);
            }
            CalcResult::String(result)
        })
    }
}
