use crate::expressions::types::CellReferenceIndex;
use crate::{
    calc_result::CalcResult, expressions::parser::Node, expressions::token::Error, model::Model,
};

const MAX_HYPERGEOMETRIC_COUNT: f64 = i32::MAX as f64;

fn hypergeometric_probability(
    sample_s: u64,
    draws: u64,
    successes: u64,
    population: u64,
    cumulative: bool,
) -> f64 {
    let failures = population - successes;
    let low = draws.saturating_sub(failures);
    let high = draws.min(successes);
    if sample_s < low {
        return 0.0;
    }
    if sample_s > high || (cumulative && sample_s == high) {
        return if cumulative { 1.0 } else { 0.0 };
    }

    // Scale the largest mass to one. Adjacent ratios avoid large binomial
    // coefficients, and their sum gives the normalization for both tails.
    let mode = ((draws + 1) * (successes + 1) / (population + 2)).clamp(low, high);
    let mut total = 1.0;
    let mut selected = 0.0;
    let mut include = |count, mass| {
        if count == sample_s || (cumulative && count < sample_s) {
            selected += mass;
        }
    };
    include(mode, 1.0);

    let mut mass = 1.0;
    for count in (low + 1..=mode).rev() {
        let missed = draws - count;
        let ratio = (count as f64 * (failures - missed) as f64)
            / ((successes - count + 1) as f64 * (missed + 1) as f64);
        let next = mass * ratio;
        if next == 0.0 || (next.is_subnormal() && next == mass) {
            break;
        }
        mass = next;
        total += mass;
        include(count - 1, mass);
    }

    mass = 1.0;
    for count in mode..high {
        let missed = draws - count;
        let ratio = ((successes - count) as f64 * missed as f64)
            / ((count + 1) as f64 * (failures - missed + 1) as f64);
        let next = mass * ratio;
        if next == 0.0 || (next.is_subnormal() && next == mass) {
            break;
        }
        mass = next;
        total += mass;
        include(count + 1, mass);
    }

    selected / total
}
impl<'a> Model<'a> {
    // =HYPGEOM.DIST(sample_s, number_sample, population_s, number_pop, cumulative)
    pub(crate) fn fn_hyp_geom_dist(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
    ) -> CalcResult {
        if args.len() != 5 {
            return CalcResult::new_args_number_error(cell);
        }

        let sample_s = match self.get_formatted_argument_number(&args[0], cell) {
            Ok(value) => value,
            Err(error) => return error,
        };
        let draws = match self.get_formatted_argument_number(&args[1], cell) {
            Ok(value) => value,
            Err(error) => return error,
        };
        let successes = match self.get_formatted_argument_number(&args[2], cell) {
            Ok(value) => value,
            Err(error) => return error,
        };
        let population = match self.get_formatted_argument_number(&args[3], cell) {
            Ok(value) => value,
            Err(error) => return error,
        };
        let cumulative = match self.get_boolean(&args[4], cell) {
            Ok(value) => value,
            Err(error) => return error,
        };

        // Excel restricts counts to nonnegative signed 32-bit values below MAX.
        if [sample_s, draws, successes, population]
            .iter()
            .any(|value| !(0.0..MAX_HYPERGEOMETRIC_COUNT).contains(value))
            || draws.trunc() > population.trunc()
            || successes.trunc() > population.trunc()
        {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "Invalid parameters for HYPGEOM.DIST".to_string(),
            );
        }

        CalcResult::Number(hypergeometric_probability(
            sample_s as u64,
            draws as u64,
            successes as u64,
            population as u64,
            cumulative,
        ))
    }
    // HYPGEOMDIST(sample_s, number_sample, population_s, number_pop) — always PMF (cumulative=FALSE)
    pub(crate) fn fn_hypgeomdist_compat(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
    ) -> CalcResult {
        if args.len() != 4 {
            return CalcResult::new_args_number_error(cell);
        }
        let mut new_args = args.to_vec();
        new_args.push(Node::BooleanKind(false));
        self.fn_hyp_geom_dist(&new_args, cell)
    }
}
