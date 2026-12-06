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
struct Dispersion {
    count: u64,
    origin: f64,
    mean_offset: f64,
    squared_deviations: f64,
    sum: f64,
    sum_of_squares: f64,
}

impl Dispersion {
    fn add(&mut self, value: f64) {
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
        let adjustment = u64::from(sample);
        // Excel reports overflow of its uncentered intermediates even when a
        // centered calculation can represent the final result.
        let squared_sum = stats.sum * stats.sum;
        let check_squares = if sample {
            stats.sum_of_squares
        } else {
            stats.sum_of_squares * stats.count as f64
        };
        if !squared_sum.is_finite() || !check_squares.is_finite() {
            return CalcResult::new_error(Error::NUM, cell, "Dispersion input out of range".into());
        }
        if stats.count <= adjustment {
            return CalcResult::new_error(Error::DIV, cell, "Insufficient dispersion data".into());
        }

        let variance = stats.squared_deviations / (stats.count - adjustment) as f64;
        let variance = if variance.is_subnormal() {
            0.0
        } else {
            variance
        };
        CalcResult::from_number(finish(variance), cell)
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
