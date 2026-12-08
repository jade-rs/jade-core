use statrs::distribution::{Binomial, Discrete, DiscreteCDF};

use super::{probability_deviance, stirling_correction};
use crate::expressions::types::CellReferenceIndex;
use crate::{
    calc_result::CalcResult, expressions::parser::Node, expressions::token::Error, model::Model,
};

const NEGATIVE_BINOMIAL_SMALL_COUNT: f64 = 16.0;
const NEGATIVE_BINOMIAL_EXACT_COUNT_LIMIT: f64 = 9_007_199_254_740_992.0;

fn negative_binomial_probability_result(probability: f64) -> CalcResult {
    CalcResult::Number(if probability.is_subnormal() {
        0.0
    } else {
        probability
    })
}

fn negative_binomial_small_failures(
    failures: u32,
    successes: f64,
    p: f64,
    cumulative: bool,
) -> Option<f64> {
    let mass = (successes * p.ln()).exp();
    mass.is_normal().then(|| {
        negative_binomial_failure_recurrence(failures, successes, 1.0 - p, mass, cumulative)
    })
}

fn negative_binomial_failure_recurrence(
    failures: u32,
    successes: f64,
    q: f64,
    mut mass: f64,
    cumulative: bool,
) -> f64 {
    let expected_failures = q * successes;
    let mut probability = mass;
    for count in 1..=failures {
        mass *= (expected_failures + q * f64::from(count - 1)) / f64::from(count);
        probability += mass;
    }
    if cumulative {
        probability.min(1.0)
    } else {
        mass
    }
}

fn negative_binomial_wide_mass(failures: u32, successes: f64, p: f64) -> f64 {
    let log_mass = successes * p.ln();
    let mass = log_mass.exp();
    let (seed, scale) = if mass.is_normal() {
        (mass, 1.0)
    } else {
        // Keep a scale factor outside the recurrence so later terms can
        // recover from an unrepresentable starting probability.
        let half_mass = (0.5 * log_mass).exp();
        (half_mass, half_mass)
    };
    negative_binomial_failure_recurrence(failures, successes, 1.0 - p, seed, false) * scale
}

fn wide_binomial_deviance(observed: f64, expected: f64) -> f64 {
    let difference = observed - expected;
    let ratio = observed / expected;
    if (difference / observed).abs() >= 0.1 && ratio.is_normal() {
        observed * ratio.ln() - difference
    } else {
        probability_deviance(observed, expected, difference)
    }
}

fn negative_binomial_wide_density(trials: f64, successes: f64, failures: f64, p: f64) -> f64 {
    let q = 1.0 - p;
    let expected_successes = p * trials;
    let expected_failures = q * trials;
    let exponent = stirling_correction(trials)
        - stirling_correction(successes)
        - stirling_correction(failures)
        - wide_binomial_deviance(successes, expected_successes)
        - wide_binomial_deviance(failures, expected_failures);
    let scale = std::f64::consts::TAU.sqrt() * ((successes / trials) * failures).sqrt();
    // The beta-density representation is p times this binomial mass.
    p * exponent.exp() / scale
}

fn negative_binomial_small_successes(
    failures: f64,
    successes: u32,
    p: f64,
    cumulative: bool,
) -> Option<f64> {
    // The CDF is the probability of at least s successes in f+s trials.
    let trials = failures + f64::from(successes);
    let failure_probability = 1.0 - p;
    let mut mass = (trials * (-p).ln_1p()).exp();
    if !mass.is_normal() {
        return None;
    }
    let expected = failures * p;
    let ratio = |count: u32| {
        let remaining = f64::from(successes) + 1.0 - f64::from(count);
        (expected + remaining * p) / (failure_probability * f64::from(count))
    };
    let complement = cumulative && trials * p > f64::from(successes);
    let stop = if complement { successes - 1 } else { successes };
    let mut lower_probability = mass;
    for count in 1..=stop {
        mass *= ratio(count);
        lower_probability += mass;
    }
    if !cumulative {
        // The last trial must be one of the successes.
        return Some(mass * (f64::from(successes) / trials));
    }
    if complement {
        return Some(1.0 - lower_probability);
    }
    let mut probability = mass;
    for count in (successes + 1)..=(successes + 128) {
        let rate = ratio(count);
        mass *= rate;
        if rate < 1.0 && mass <= f64::EPSILON * probability * (1.0 - rate) {
            return Some(probability);
        }
        probability += mass;
    }
    None
}

fn negative_binomial_mass(failures: f64, successes: f64, p: f64) -> Option<f64> {
    let total = failures + successes;
    // The central expansion requires exactly representable integer counts.
    if total >= NEGATIVE_BINOMIAL_EXACT_COUNT_LIMIT {
        return None;
    }
    if failures.min(successes) < NEGATIVE_BINOMIAL_SMALL_COUNT {
        if total > 1024.0 {
            return None;
        }
        let terms = failures.min(successes - 1.0) as i32;
        let coefficient = (1..=terms).fold(1.0, |factor, i| {
            let i = f64::from(i);
            factor * ((total - i) / i)
        });
        let success_mass = p.powf(successes);
        let failure_mass = (failures * (-p).ln_1p()).exp();
        return (success_mass.is_normal() && failure_mass.is_normal())
            .then_some(coefficient * success_mass * failure_mass);
    }
    // The negative binomial mass is s/(s+f) times the corresponding binomial mass.
    let delta = (-p).mul_add(total, successes);
    let exponent = stirling_correction(total)
        - stirling_correction(successes)
        - stirling_correction(failures)
        - probability_deviance(successes, p * total, delta)
        - probability_deviance(failures, (1.0 - p) * total, -delta);
    let scale = (std::f64::consts::TAU * (failures / total) * successes).sqrt();
    let mass = (successes / total) * exponent.exp() / scale;
    mass.is_finite().then_some(mass)
}

fn negative_binomial_cumulative(failures: f64, successes: f64, p: f64) -> Option<f64> {
    let q = 1.0 - p;
    let upper_tail = failures * p >= (successes - 1.0) * q;
    let mut count = if upper_tail { failures + 1.0 } else { failures };
    let mut term = negative_binomial_mass(count, successes, p)?;
    if !term.is_normal() {
        return None;
    }
    let mut sum = term;
    let mut correction = 0.0;
    let tail = |sum: f64| if upper_tail { 1.0 - sum } else { sum };
    // Move away from the mode so each ratio bounds all subsequent ratios.
    for _ in 0..4096 {
        if count == 0.0 {
            return Some(tail(sum));
        }
        let ratio = if upper_tail {
            q * ((count + successes) / (count + 1.0))
        } else {
            count / (q * (count + successes - 1.0))
        };
        if ratio < 1.0 && term * ratio <= f64::EPSILON * sum * (1.0 - ratio) {
            return Some(tail(sum));
        }
        count += if upper_tail { 1.0 } else { -1.0 };
        term *= ratio;
        let adjusted = term - correction;
        let next = sum + adjusted;
        correction = (next - sum) - adjusted;
        sum = next;
    }
    None
}

fn binomial_first_mass(n: u64, p: f64) -> f64 {
    (n as f64 * (-p).ln_1p()).exp()
}

fn binomial_interval(dist: &Binomial, n: u64, p: f64, lower: u64, upper: u64) -> f64 {
    if p == 0.0 || p == 1.0 {
        let point = if p == 0.0 { 0 } else { n };
        return f64::from(lower <= point && point <= upper);
    }

    // This limit keeps the binomial coefficient finite and bounds the recurrence.
    if n <= 1024 {
        let q = 1.0 - p;
        let mode = (((n + 1) as f64 * p).floor() as u64).clamp(lower, upper);
        let terms = mode.min(n - mode);
        let coefficient = (1..=terms).fold(1.0, |product, i| {
            product * ((n - terms + i) as f64 / i as f64)
        });
        let left_power = p.powi(mode as i32);
        let right_power = q.powi((n - mode) as i32);
        let seed = if left_power.is_normal() && right_power.is_normal() {
            coefficient * left_power * right_power
        } else {
            dist.pmf(mode)
        };

        let mut probability = seed;
        let mut term = seed;
        for k in (lower + 1..=mode).rev() {
            term *= (k as f64 / (n - k + 1) as f64) * (q / p);
            probability += term;
        }
        term = seed;
        for k in mode..upper {
            term *= ((n - k) as f64 / (k + 1) as f64) * (p / q);
            probability += term;
        }
        return probability.min(1.0);
    }

    if lower == 0 {
        dist.cdf(upper)
    } else if lower == upper {
        dist.pmf(lower)
    } else if lower as f64 > n as f64 * p {
        // Subtract probabilities from the upper tail without rounding either CDF to one.
        dist.sf(lower - 1) - dist.sf(upper)
    } else {
        dist.cdf(upper) - dist.cdf(lower - 1)
    }
}

const BINOMIAL_TRIAL_LIMIT: f64 = i32::MAX as f64;

impl<'a> Model<'a> {
    fn get_finite_binomial_number(
        &mut self,
        arg: &Node,
        cell: CellReferenceIndex,
    ) -> Result<f64, CalcResult> {
        let value = self.evaluate_node_in_context(arg, cell);
        let is_text = matches!(value, CalcResult::String(_));
        let number = self.cast_to_number(value, cell)?;
        if is_text && !number.is_finite() {
            return Err(CalcResult::new_error(
                Error::VALUE,
                cell,
                "Expecting finite number text".into(),
            ));
        }
        Ok(number)
    }

    pub(crate) fn fn_binom_dist(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 4 {
            return CalcResult::new_args_number_error(cell);
        }

        // number_s
        let number_s = match self.get_number(&args[0], cell) {
            Ok(f) => f,
            Err(e) => return e,
        };

        // trials
        let trials = match self.get_finite_binomial_number(&args[1], cell) {
            Ok(f) => f,
            Err(e) => return e,
        };

        // probability_s
        let p = match self.get_number(&args[2], cell) {
            Ok(f) => f,
            Err(e) => return e,
        };

        // cumulative (logical)
        let cumulative = match self.get_boolean(&args[3], cell) {
            Ok(b) => b,
            Err(e) => return e,
        };

        // Domain checks
        if trials < 0.0
            || number_s < 0.0
            || number_s.trunc() > trials.trunc()
            || p.is_nan()
            || !(0.0..=1.0).contains(&p)
        {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "Invalid parameters for BINOM.DIST".to_string(),
            );
        }

        if trials >= BINOMIAL_TRIAL_LIMIT {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "Number of trials too large".to_string(),
            );
        }

        let n = trials as u64;
        let k = number_s as u64;

        if k == 0 && n != 0 {
            if p == 1.0 && !cumulative {
                return CalcResult::new_error(
                    Error::NUM,
                    cell,
                    "Invalid result for BINOM.DIST".to_string(),
                );
            }
            return CalcResult::Number(binomial_first_mass(n, p));
        }

        let dist = match Binomial::new(p, n) {
            Ok(d) => d,
            Err(_) => {
                return CalcResult::new_error(
                    Error::NUM,
                    cell,
                    "Invalid parameters for binomial distribution".to_string(),
                )
            }
        };

        let prob = if cumulative { dist.cdf(k) } else { dist.pmf(k) };

        if prob.is_nan() || prob.is_infinite() {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "Invalid result for BINOM.DIST".to_string(),
            );
        }

        CalcResult::Number(prob)
    }

    pub(crate) fn fn_binom_dist_range(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
    ) -> CalcResult {
        if args.len() < 3 || args.len() > 4 {
            return CalcResult::new_args_number_error(cell);
        }

        // trials
        let trials = match self.get_finite_binomial_number(&args[0], cell) {
            Ok(f) => f,
            Err(e) => return e,
        };

        // probability_s
        let p = match self.get_number(&args[1], cell) {
            Ok(f) => f,
            Err(e) => return e,
        };

        // number_s (lower)
        let number_s = match self.get_number(&args[2], cell) {
            Ok(f) => f,
            Err(e) => return e,
        };

        // number_s2 (upper, optional)
        let number_s2 = match args.get(3) {
            None | Some(Node::EmptyArgKind) => number_s,
            Some(upper) => match self.get_number(upper, cell) {
                Ok(value) => value,
                Err(error) => return error,
            },
        };

        if trials < 0.0
            || number_s < 0.0
            || number_s2 < 0.0
            || number_s.trunc() > number_s2.trunc()
            || number_s2.trunc() > trials.trunc()
            || p.is_nan()
            || !(0.0..=1.0).contains(&p)
        {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "Invalid parameters for BINOM.DIST.RANGE".to_string(),
            );
        }

        if trials >= BINOMIAL_TRIAL_LIMIT {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "Number of trials too large".to_string(),
            );
        }

        let n = trials as u64;
        let lower = number_s as u64;
        let upper = number_s2 as u64;

        let dist = match Binomial::new(p, n) {
            Ok(d) => d,
            Err(_) => {
                return CalcResult::new_error(
                    Error::NUM,
                    cell,
                    "Invalid parameters for binomial distribution".to_string(),
                )
            }
        };

        let prob = binomial_interval(&dist, n, p, lower, upper);

        if prob.is_nan() || prob.is_infinite() {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "Invalid result for BINOM.DIST.RANGE".to_string(),
            );
        }

        CalcResult::Number(prob)
    }

    pub(crate) fn fn_binom_inv(&mut self, args: &[Node], cell: CellReferenceIndex) -> CalcResult {
        if args.len() != 3 {
            return CalcResult::new_args_number_error(cell);
        }

        // trials
        let trials = match self.get_finite_binomial_number(&args[0], cell) {
            Ok(f) => f,
            Err(e) => return e,
        };

        // probability_s
        let p = match self.get_number(&args[1], cell) {
            Ok(f) => f,
            Err(e) => return e,
        };

        // alpha
        let alpha = match self.get_number(&args[2], cell) {
            Ok(f) => f,
            Err(e) => return e,
        };

        if !(0.0..BINOMIAL_TRIAL_LIMIT).contains(&trials)
            || p.is_nan()
            || p <= 0.0
            || p >= 1.0
            || alpha.is_nan()
            || alpha <= 0.0
            || alpha >= 1.0
        {
            return CalcResult::new_error(
                Error::NUM,
                cell,
                "Invalid parameters for BINOM.INV".to_string(),
            );
        }

        let n = trials as u64;

        let dist = match Binomial::new(p, n) {
            Ok(d) => d,
            Err(_) => {
                return CalcResult::new_error(
                    Error::NUM,
                    cell,
                    "Invalid parameters for binomial distribution".to_string(),
                )
            }
        };

        // Search the entire support, which includes zero successes.
        let mut lower = 0;
        let mut upper = n;
        while lower < upper {
            let midpoint = lower + (upper - lower) / 2;
            let reached = if midpoint == 0 {
                // Excel advances past zero when alpha equals the first mass.
                alpha < binomial_first_mass(n, p)
            } else if alpha <= 0.5 {
                binomial_interval(&dist, n, p, 0, midpoint) >= alpha
            } else {
                binomial_interval(&dist, n, p, midpoint + 1, n) <= 1.0 - alpha
            };
            if reached {
                upper = midpoint;
            } else {
                lower = midpoint + 1;
            }
        }
        CalcResult::Number(lower as f64)
    }

    pub(crate) fn fn_negbinom_dist(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
    ) -> CalcResult {
        use statrs::distribution::{Discrete, DiscreteCDF, NegativeBinomial};

        if args.len() != 4 {
            return CalcResult::new_args_number_error(cell);
        }

        let number_f = match self.get_finite_binomial_number(&args[0], cell) {
            Ok(f) => f,
            Err(e) => return e,
        };
        let number_s = match self.get_finite_binomial_number(&args[1], cell) {
            Ok(f) => f.trunc(),
            Err(e) => return e,
        };
        let probability_s = match self.get_finite_binomial_number(&args[2], cell) {
            Ok(f) => f,
            Err(e) => return e,
        };
        let cumulative = match self.get_boolean(&args[3], cell) {
            Ok(b) => b,
            Err(e) => return e,
        };

        if !number_f.is_finite()
            || number_f < 0.0
            || !number_s.is_finite()
            || number_s < 1.0
            || !probability_s.is_finite()
            || probability_s <= 0.0
            || probability_s >= 1.0
        {
            return CalcResult::Error {
                error: Error::NUM,
                origin: cell,
                message: "Invalid parameter for NEGBINOM.DIST".to_string(),
            };
        }

        let failures = number_f.trunc();
        if failures == 0.0 {
            // Both tails at zero failures are exactly the first probability mass.
            return negative_binomial_probability_result((number_s * probability_s.ln()).exp());
        }
        if number_s == 1.0 {
            let log_failure = (-probability_s).ln_1p();
            let result = if cumulative {
                -((failures + 1.0) * log_failure).exp_m1()
            } else {
                probability_s * (failures * log_failure).exp()
            };
            return negative_binomial_probability_result(result);
        }

        let total = failures + number_s;
        if total > 1024.0 {
            let stable_probability = if number_s < NEGATIVE_BINOMIAL_SMALL_COUNT {
                negative_binomial_small_successes(
                    failures,
                    number_s as u32,
                    probability_s,
                    cumulative,
                )
            } else if failures < NEGATIVE_BINOMIAL_SMALL_COUNT
                && (cumulative || total < NEGATIVE_BINOMIAL_EXACT_COUNT_LIMIT)
            {
                negative_binomial_small_failures(
                    failures as u32,
                    number_s,
                    probability_s,
                    cumulative,
                )
            } else {
                None
            };
            if let Some(result) = stable_probability {
                return CalcResult::Number(result);
            }
        }

        if !cumulative && total >= NEGATIVE_BINOMIAL_EXACT_COUNT_LIMIT {
            // Excel forms the beta density using binomial counts (s + (f + 1)) - 2
            // and s - 1. The remainder loses precision when those counts are wide.
            let trials = (number_s + (failures + 1.0)) - 2.0;
            let beta_successes = number_s - 1.0;
            let effective_failures = trials - beta_successes;
            if effective_failures <= 0.0 {
                return CalcResult::new_error(
                    Error::NUM,
                    cell,
                    "Negative binomial trial counts round to the same value".into(),
                );
            }
            let wide_mass = if effective_failures <= 64.0 {
                Some(negative_binomial_wide_mass(
                    effective_failures as u32,
                    number_s,
                    probability_s,
                ))
            } else if beta_successes >= NEGATIVE_BINOMIAL_SMALL_COUNT && trials.is_finite() {
                Some(negative_binomial_wide_density(
                    trials,
                    beta_successes,
                    effective_failures,
                    probability_s,
                ))
            } else {
                None
            };
            if let Some(mass) = wide_mass.filter(|mass| mass.is_finite()) {
                return negative_binomial_probability_result(mass);
            }
        }

        // Guard against absurdly large failures that won't fit in u64
        if failures >= u64::MAX as f64 {
            return CalcResult::Error {
                error: Error::NUM,
                origin: cell,
                message: "Invalid parameter for NEGBINOM.DIST".to_string(),
            };
        }

        let dist = match NegativeBinomial::new(number_s, probability_s) {
            Ok(d) => d,
            Err(_) => {
                return CalcResult::Error {
                    error: Error::NUM,
                    origin: cell,
                    message: "Invalid parameter for NEGBINOM.DIST".to_string(),
                }
            }
        };

        let result = if cumulative {
            negative_binomial_cumulative(failures, number_s, probability_s)
                .unwrap_or_else(|| dist.cdf(failures as u64))
        } else {
            negative_binomial_mass(failures, number_s, probability_s)
                .unwrap_or_else(|| dist.pmf(failures as u64))
        };

        if !result.is_finite() {
            return CalcResult::Error {
                error: Error::NUM,
                origin: cell,
                message: "Invalid parameter for NEGBINOM.DIST".to_string(),
            };
        }

        CalcResult::Number(result)
    }

    // NEGBINOMDIST(number_f, number_s, probability_s) — always PMF (cumulative=FALSE), 3 args
    pub(crate) fn fn_negbinomdist_compat(
        &mut self,
        args: &[Node],
        cell: CellReferenceIndex,
    ) -> CalcResult {
        if args.len() != 3 {
            return CalcResult::new_args_number_error(cell);
        }
        let mut new_args = args.to_vec();
        new_args.push(Node::BooleanKind(false));
        self.fn_negbinom_dist(&new_args, cell)
    }
}
