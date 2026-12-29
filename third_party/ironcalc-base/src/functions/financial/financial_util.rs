use crate::expressions::token::Error;

// Here we use some numerical routines to solve for some functions:
// RATE, IRR, XIRR
// We use a combination of heuristics, bisection and Newton-Raphson
// If you want to improve on this methods you probably would want to find failing tests first

// From Microsoft docs:
// https://support.microsoft.com/en-us/office/rate-function-9f665657-4a7e-4bb7-a030-83fc59e748ce
// Returns the interest rate per period of an annuity.
// RATE is calculated by iteration (using Newton-Raphson) and can have zero or more solutions.
// If the successive results of RATE do not converge to within 0.0000001 after 20 iterations,
// RATE returns the #NUM! error value.
// NOTE: We need a better algorithm here
pub(crate) fn compute_rate(
    pv: f64,
    fv: f64,
    nper: f64,
    pmt: f64,
    annuity_type: i32,
    guess: f64,
) -> Result<f64, (Error, String)> {
    let mut rate = guess;
    // Excel _claims_ to do 20 iterations, but that will have tests failing
    let max_iterations = 50;
    let eps = 0.0000001;
    let annuity_type = annuity_type as f64;
    if guess <= -1.0 {
        return Err((Error::VALUE, "Rate initial guess must be > -1".to_string()));
    }
    for _ in 1..=max_iterations {
        let previous_growth = (1.0 + rate).powf(nper - 1.0);
        let growth = previous_growth * (1.0 + rate);
        let growth_derivative = nper * previous_growth;
        let (annuity_factor, annuity_derivative) = if rate.abs() * nper.abs().max(1.0) < 1e-3 {
            // Binomial coefficients give (growth - 1) / rate and its
            // derivative without subtracting nearly equal numbers.
            let c2 = nper * (nper - 1.0) / 2.0;
            let c3 = c2 * (nper - 2.0) / 3.0;
            let c4 = c3 * (nper - 3.0) / 4.0;
            let c5 = c4 * (nper - 4.0) / 5.0;
            (
                nper + rate * (c2 + rate * (c3 + rate * (c4 + rate * c5))),
                c2 + rate * (2.0 * c3 + rate * (3.0 * c4 + rate * 4.0 * c5)),
            )
        } else {
            let factor = (growth - 1.0) / rate;
            (factor, (growth_derivative - factor) / rate)
        };
        let timing = 1.0 + rate * annuity_type;
        let residual = pv * growth + pmt * timing * annuity_factor + fv;
        let derivative = pv * growth_derivative
            + pmt * (annuity_type * annuity_factor + timing * annuity_derivative);
        let new_rate = rate - residual / derivative;
        if !new_rate.is_finite() || new_rate <= -1.0 {
            return Err((Error::NUM, "Failed to converge".to_string()));
        }
        if (new_rate - rate).abs() < eps {
            return Ok(new_rate);
        }
        rate = new_rate;
    }
    Err((Error::NUM, "Failed to converge".to_string()))
}

pub(crate) fn compute_npv(rate: f64, values: &[f64]) -> Result<f64, (Error, String)> {
    let mut npv = 0.0;
    for (i, item) in values.iter().enumerate() {
        npv += item / (1.0 + rate).powi(i as i32 + 1)
    }
    Ok(npv)
}

// Tries to solve npv(r, values) = 0 for r given values
// Uses a bit of heuristics:
// * First tries Newton-Raphson around the guess
// * Failing that uses bisection and bracketing
// * If that fails (no root found of the interval) uses Newton-Raphson around the edges
// Values for x1, x2 and the guess for N-R are fine tuned using heuristics
pub(crate) fn compute_irr(values: &[f64], guess: f64) -> Result<f64, (Error, String)> {
    let growth = 1.0 + guess;
    if growth <= 0.0 || !growth.is_finite() || growth == guess {
        return Err((Error::VALUE, "Invalid initial guess".to_string()));
    }
    // The values cannot be all positive or all negative
    if values.iter().all(|&x| x >= 0.0) || values.iter().all(|&x| x <= 0.0) {
        return Err((Error::NUM, "Failed to converge".to_string()));
    }
    if let Ok(f) = compute_irr_newton_raphson(values, guess) {
        return Ok(f);
    };
    let scale = values.iter().map(|value| value.abs()).fold(0.0, f64::max);
    let first = values.iter().position(|&value| value != 0.0).unwrap_or(0);
    let last = values
        .iter()
        .rposition(|&value| value != 0.0)
        .unwrap_or(first);
    let balance = |rate| irr_balance(rate, &values[first..=last], scale);
    let mut lower = (-1.0_f64).next_up();
    let mut upper = 100.0;
    let low_balance = balance(lower);
    let high_balance = balance(upper);
    if low_balance == 0.0 {
        return Ok(lower);
    }
    if high_balance == 0.0 {
        return Ok(upper);
    }
    if low_balance.is_sign_negative() == high_balance.is_sign_negative() {
        // There may be two roots, or the root may be above the upper bound.
        if let Ok(rate) = compute_irr_newton_raphson(values, 200.0) {
            return Ok(rate);
        }
        if let Ok(rate) = compute_irr_newton_raphson(values, -2.0) {
            return Ok(rate);
        }
        return Err((Error::NUM, "Failed to converge".to_string()));
    }
    for _ in 0..100 {
        let middle = (lower + upper) * 0.5;
        let value = balance(middle);
        if value == 0.0 || middle == lower || middle == upper {
            return Ok(middle);
        }
        if value.is_sign_negative() == low_balance.is_sign_negative() {
            lower = middle;
        } else {
            upper = middle;
        }
    }
    Err((Error::NUM, "Failed to converge".to_string()))
}

fn irr_balance(rate: f64, values: &[f64], scale: f64) -> f64 {
    let growth = 1.0 + rate;
    if growth < 1.0 {
        // Evaluate the balance at the final period to keep the powers bounded.
        values
            .iter()
            .fold(0.0, |balance, value| balance * growth + value / scale)
    } else {
        values
            .iter()
            .rev()
            .fold(0.0, |balance, value| balance / growth + value / scale)
    }
}

fn compute_npv_prime(rate: f64, values: &[f64]) -> Result<f64, (Error, String)> {
    let mut npv = 0.0;
    for (i, item) in values.iter().enumerate() {
        npv += -item * (i as f64 + 1.0) / (1.0 + rate).powi(i as i32 + 2)
    }
    if npv.is_infinite() || npv.is_nan() {
        return Err((Error::NUM, "NaN".to_string()));
    }
    Ok(npv)
}

fn compute_irr_newton_raphson(values: &[f64], guess: f64) -> Result<f64, (Error, String)> {
    let mut irr = guess;
    let max_iterations = 50;
    let eps = 1e-8;
    for _ in 1..=max_iterations {
        let f = compute_npv(irr, values)?;
        if irr == 0.0 && f == 0.0 {
            // At rate zero, every discount factor is exactly one.
            return Ok(0.0);
        }
        let f_prime = compute_npv_prime(irr, values)?;
        let new_irr = irr - f / f_prime;
        if (new_irr - irr).abs() < eps {
            // A rate <= -1 is outside the valid domain (it is a root of the NPV
            // polynomial but not a real IRR). Reject it so the caller falls back
            // to bisection, which finds the economically meaningful root.
            if new_irr <= -1.0 {
                return Err((Error::NUM, "converged to invalid rate".to_string()));
            }
            if new_irr.abs() <= f64::EPSILON && values.iter().sum::<f64>() == 0.0 {
                return Ok(0.0);
            }
            return Ok(new_irr);
        }
        irr = new_irr;
    }
    Err((Error::NUM, "Failed to converge".to_string()))
}

// Formula is:
//  $$\sum_{i=1}^n\frac{v_i}{(1+r)^{\frac{(d_j-d_1)}{365}}}$$
// where $v_i$ is the ith-1 value and $d_i$ is the ith-1 date
pub(crate) fn compute_xnpv(
    rate: f64,
    values: &[f64],
    dates: &[f64],
) -> Result<f64, (Error, String)> {
    let mut xnpv = values[0];
    let d0 = dates[0];
    let n = values.len();
    for i in 1..n {
        let vi = values[i];
        let di = dates[i];
        xnpv += vi / ((1.0 + rate).powf((di - d0) / 365.0))
    }
    if xnpv.is_infinite() || xnpv.is_nan() {
        return Err((Error::NUM, "NaN".to_string()));
    }
    Ok(xnpv)
}

pub(crate) fn compute_xirr(
    values: &[f64],
    dates: &[f64],
    guess: f64,
) -> Result<f64, (Error, String)> {
    const MAX_ITERATIONS: usize = 100;
    const TOLERANCE: f64 = 1e-8;

    let failed = || (Error::NUM, "Failed to converge".to_string());
    if values.iter().all(|&value| value >= 0.0) || values.iter().all(|&value| value <= 0.0) {
        return Err(failed());
    }
    let first_value = values[0];
    let first_date = dates[0];
    if first_value != 0.0
        && dates.iter().any(|&date| date < first_date)
        && !dates.iter().any(|&date| date > first_date)
    {
        return Err(failed());
    }

    // Orient the discounted balance so the initial outflow or inflow has negative sign.
    let balance = |rate: f64| {
        // A zero initial cash flow selects the zero end of the initial bracket.
        if first_value == 0.0 {
            return Ok(0.0);
        }
        let mut value = first_value;
        for (&amount, &date) in values.iter().zip(dates).skip(1) {
            let growth = (1.0 + rate).powf((date - first_date) / 365.0);
            if growth == 0.0 || !growth.is_finite() {
                return Err(failed());
            }
            value += amount / growth;
        }
        if !value.is_finite() {
            return Err(failed());
        }
        Ok(if first_value < 0.0 { value } else { -value })
    };

    let guess = if guess == 0.0 { 1e-5 } else { guess };
    let mut iterations = 0;
    let (mut lower, mut upper, mut bracketed) = if balance(0.0)? < 0.0 {
        let rate = -guess.abs();
        if rate <= -1.0 {
            return Err(failed());
        }
        if balance(rate)? > 0.0 {
            (rate, 0.0, true)
        } else {
            (-1.0, rate, false)
        }
    } else {
        if guess < 0.0 {
            return Err(failed());
        }
        let mut upper = guess;
        while balance(upper)? > 0.0 {
            iterations += 1;
            if iterations == MAX_ITERATIONS {
                return Err(failed());
            }
            upper *= 2.0;
        }
        (0.0, upper, true)
    };

    while upper - lower > TOLERANCE * (1.0 + lower.abs() + upper.abs()) {
        iterations += 1;
        if iterations == MAX_ITERATIONS {
            return Err(failed());
        }
        let middle = (lower + upper) * 0.5;
        if balance(middle)? > 0.0 {
            lower = middle;
            bracketed = true;
        } else {
            upper = middle;
        }
    }
    if bracketed {
        Ok((lower + upper) * 0.5)
    } else {
        Err(failed())
    }
}
