use crate::{
    calc_result::CalcResult,
    expressions::{parser::Node, token::Error, types::CellReferenceIndex},
    model::Model,
};

pub(super) enum DispersionKind {
    Population,
    Sample,
    PopulationA,
    SampleA,
}

#[derive(Default)]
pub(in crate::functions) struct Dispersion {
    count: u64,
    origin: f64,
    mean_offset: f64,
    squared_deviations: f64,
    sum: f64,
    sum_of_squares: f64,
}

impl Dispersion {
    pub(in crate::functions) fn add(&mut self, value: f64) {
        self.sum += value;
        self.sum_of_squares += value * value;
        if self.count == 0 {
            self.origin = value;
        }
        self.count += 1;
        // Welford's update on offsets preserves a small spread around a large origin.
        let offset = value - self.origin;
        let delta = offset - self.mean_offset;
        self.mean_offset += delta / self.count as f64;
        self.squared_deviations += delta * (offset - self.mean_offset);
    }

    fn finish(
        &self,
        sample: bool,
        cell: CellReferenceIndex,
        finish: impl FnOnce(f64) -> f64,
    ) -> CalcResult {
        let adjustment = u64::from(sample);
        // Excel reports overflow of its uncentered intermediates even when a
        // centered calculation can represent the final result.
        let squared_sum = self.sum * self.sum;
        let check_squares = if sample {
            self.sum_of_squares
        } else {
            self.sum_of_squares * self.count as f64
        };
        if !squared_sum.is_finite() || !check_squares.is_finite() {
            return CalcResult::new_error(Error::NUM, cell, "Dispersion input out of range".into());
        }
        if self.count <= adjustment {
            return CalcResult::new_error(Error::DIV, cell, "Insufficient dispersion data".into());
        }

        let variance = self.squared_deviations / (self.count - adjustment) as f64;
        let variance = if variance.is_subnormal() {
            0.0
        } else {
            variance
        };
        CalcResult::from_number(finish(variance), cell)
    }

    pub(in crate::functions) fn finish_database(
        &self,
        sample: bool,
        cell: CellReferenceIndex,
        finish: impl FnOnce(f64) -> f64,
    ) -> CalcResult {
        if sample && self.count < 2 {
            return CalcResult::new_error(Error::DIV, cell, "Insufficient dispersion data".into());
        }
        self.finish(sample, cell, finish)
    }
}

impl<'a> Model<'a> {
    pub(super) fn dispersion(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
        kind: DispersionKind,
        finish: impl FnOnce(f64) -> f64,
    ) -> CalcResult {
        if args.is_empty() {
            return CalcResult::new_args_number_error(cell);
        }

        let mut stats = Dispersion::default();
        let coerce_references =
            matches!(kind, DispersionKind::PopulationA | DispersionKind::SampleA);
        if let Err(error) =
            self.for_each_value_with_reference_coercion(args, cell, coerce_references, |value| {
                stats.add(value)
            })
        {
            return error;
        }

        let sample = matches!(kind, DispersionKind::Sample | DispersionKind::SampleA);
        stats.finish(sample, cell, finish)
    }

    pub(crate) fn fn_var_p(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.dispersion(args, cell, DispersionKind::Population, |variance| variance)
    }

    pub(crate) fn fn_var_s(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.dispersion(args, cell, DispersionKind::Sample, |variance| variance)
    }

    pub(crate) fn fn_vara(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.dispersion(args, cell, DispersionKind::SampleA, |variance| variance)
    }

    pub(crate) fn fn_varpa(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        self.dispersion(args, cell, DispersionKind::PopulationA, |variance| variance)
    }
}
