//! Port of `odoo/tools/float_utils.py` (unit: tools-d).
//!
//! Numeric helpers that minimize IEEE-754 representation errors. The Python
//! `@overload` signatures (one overload taking `precision_digits`, the other
//! `precision_rounding`) are merged into single functions taking both as
//! `Option` — exactly one of them must be given, as in Python.
//!
//! Deviations (see the status file): `rounding_method` is an enum instead of a
//! string literal; `round()`/`float_div()` work on `f64`/`i64` instead of
//! Python's arbitrary-precision integers, so out-of-range values saturate.

use odoo::prelude::*;

/// Python `Literal['UP', 'DOWN', 'HALF-UP', 'HALF-DOWN', 'HALF-EVEN']`
/// (`float_utils.RoundingMethod`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum RoundingMethod {
    /// always round away from 0
    Up,
    /// always round towards 0
    Down,
    /// round to the closest number with ties going away from zero
    #[default]
    HalfUp,
    /// round to the closest number with ties going towards zero
    HalfDown,
    /// round to the closest number with ties going to the closest even number
    HalfEven,
}

/// Python 3's built-in `round(x)`: nearest integer, ties going to the even
/// integer. Returned as `f64` because the callers here keep doing float math
/// with it (Python returns an `int`).
fn py3_round(x: f64) -> f64 {
    if x.is_nan() {
        return f64::NAN;
    }
    if !x.is_finite() || x == 0.0 {
        return 0.0;
    }
    let r = x.abs();
    let floor = r.floor();
    // `r - floor` is exact (Sterbenz), so the tie detection below is reliable.
    let diff = r - floor;
    let res = if diff > 0.5 {
        floor + 1.0
    } else if diff < 0.5 {
        floor
    } else {
        // exact tie: round towards the even neighbour
        let floor_is_odd = (floor / 2.0).fract() != 0.0;
        if floor_is_odd { floor + 1.0 } else { floor }
    };
    if x < 0.0 { -res } else { res }
}

/// Port of `float_utils.round` (float_utils.py:21): Python 2's `round` as a
/// compatibility shim over Python 3's `round` — rounds half away from zero and
/// keeps the sign of `-0.0`.
///
/// ```python
/// # P3's builtin round differs from P2 in the following manner:
/// # * it rounds half to even rather than up (away from 0)
/// # * round(-0.) loses the sign (it returns -0 rather than 0)
/// # * round(x) returns an int rather than a float
/// ```
pub fn round(f: f64) -> f64 {
    let roundf = py3_round(f);
    if py3_round(f + 1.0) - roundf != 1.0 {
        return f + 0.5_f64.copysign(f);
    }
    // copysign ensures round(-0.) -> -0 *and* result is a float
    roundf.copysign(f)
}

/// Port of `_float_check_precision` (float_utils.py:38): validate the
/// precision arguments and return the rounding factor.
fn float_check_precision(precision_digits: Option<i64>, precision_rounding: Option<f64>) -> OdooResult<f64> {
    match (precision_digits, precision_rounding) {
        (None, Some(precision_rounding)) => {
            if !(precision_rounding > 0.0) {
                return Err(OdooError::internal(format!(
                    "precision_rounding must be positive, got {precision_rounding}"
                )));
            }
            Ok(precision_rounding)
        }
        (Some(precision_digits), None) => {
            if precision_digits < 0 {
                return Err(OdooError::internal(format!(
                    "precision_digits must be a non-negative integer, got {precision_digits}"
                )));
            }
            Ok(1.0 / 10_f64.powi(precision_digits as i32))
        }
        _ => Err(OdooError::internal(
            "exactly one of precision_digits and precision_rounding must be specified",
        )),
    }
}

/// Port of `float_round` (float_utils.py:72). Return `value` rounded to
/// `precision_digits` decimal digits, minimizing IEEE-754 floating point
/// representation errors, and applying the tie-breaking rule selected with
/// `rounding_method`, by default HALF-UP (away from zero).
/// Precision must be given by `precision_digits` or `precision_rounding`,
/// not both!
///
/// * `HalfUp` will round to the closest number with ties going away from zero.
/// * `HalfDown` will round to the closest number with ties going towards zero.
/// * `HalfEven` will round to the closest number with ties going to the closest
///   even number.
/// * `Up` will always round away from 0.
/// * `Down` will always round towards 0.
pub fn float_round(
    value: f64,
    precision_digits: Option<i64>,
    precision_rounding: Option<f64>,
    rounding_method: RoundingMethod,
) -> OdooResult<f64> {
    let mut rounding_factor = float_check_precision(precision_digits, precision_rounding)?;
    if rounding_factor == 0.0 || value == 0.0 {
        return Ok(0.0);
    }

    // NORMALIZE - ROUND - DENORMALIZE
    // In order to easily support rounding to arbitrary 'steps' (e.g. coin
    // values), we normalize the value before rounding it as an integer, and
    // de-normalize after rounding: e.g. float_round(1.3, precision_rounding=.5) == 1.5
    // inverting small rounding factors reduces rounding errors; the swap makes
    // `normalize` multiply and `denormalize` divide.
    let normalize_multiplies;
    if rounding_factor < 1.0 {
        rounding_factor = float_invert(rounding_factor);
        normalize_multiplies = true;
    } else {
        normalize_multiplies = false;
    }

    let normalized_value = if normalize_multiplies {
        value * rounding_factor
    } else {
        value / rounding_factor
    };

    // Due to IEEE-754 float/double representation limits, the approximation of
    // the real value may be slightly below the tie limit, resulting in an error
    // of 1 unit in the last place (ulp) after rounding.
    // For example 2.675 == 2.6749999999999998.
    // To correct this, we add a very small epsilon value, scaled to the
    // order of magnitude of the value, to tip the tie-break in the right
    // direction.
    // Credit: discussion with OpenERP community members on bug 882036
    let epsilon_magnitude = normalized_value.abs().log2();
    // `2**(epsilon_magnitude - 52)` would be the minimal size, but we increase
    // it to be more tolerant of inaccuracies accumulated after multiple floating
    // point operations.
    let epsilon = 2_f64.powf(epsilon_magnitude - 50.0);

    let result = match rounding_method {
        RoundingMethod::HalfUp => round(normalized_value + epsilon.copysign(normalized_value)),
        RoundingMethod::HalfEven => {
            let integral = normalized_value.floor();
            let remainder = (normalized_value - integral).abs();
            let is_half = (0.5 - remainder).abs() < epsilon;
            // if is_half & integral is odd, add odd bit to make it even
            if is_half {
                let integral_is_odd = (integral / 2.0).fract() != 0.0;
                integral + if integral_is_odd { 1.0 } else { 0.0 }
            } else {
                round(normalized_value)
            }
        }
        RoundingMethod::HalfDown => round(normalized_value - epsilon.copysign(normalized_value)),
        RoundingMethod::Up => (normalized_value + (1.0 - epsilon).copysign(normalized_value)).trunc(),
        RoundingMethod::Down => (normalized_value + epsilon.copysign(normalized_value)).trunc(),
    };

    Ok(if normalize_multiplies {
        result / rounding_factor
    } else {
        result * rounding_factor
    })
}

/// Port of `float_is_zero` (float_utils.py:170). Returns true if `value` is
/// small enough to be treated as zero at the given precision (smaller than the
/// corresponding *epsilon*). The precision (`10**-precision_digits` or
/// `precision_rounding`) is used as the zero *epsilon*: values less than that
/// are considered to be zero.
/// Precision must be given by `precision_digits` or `precision_rounding`,
/// not both!
///
/// Warning: `float_is_zero(value1-value2)` is not equivalent to
/// `float_compare(value1,value2) == 0`, as the former will round after
/// computing the difference, while the latter will round before, giving
/// different results for e.g. 0.006 and 0.002 at 2 digits precision.
pub fn float_is_zero(value: f64, precision_digits: Option<i64>, precision_rounding: Option<f64>) -> OdooResult<bool> {
    let epsilon = float_check_precision(precision_digits, precision_rounding)?;
    Ok(value == 0.0
        || float_round(value, None, Some(epsilon), RoundingMethod::HalfUp)?.abs() < epsilon)
}

/// Port of `float_compare` (float_utils.py:216). Compare `value1` and `value2`
/// after rounding them according to the given precision. A value is considered
/// lower/greater than another value if their rounded value is different. This is
/// not the same as having a non-zero difference!
/// Precision must be given by `precision_digits` or `precision_rounding`,
/// not both!
///
/// Example: 1.432 and 1.431 are equal at 2 digits precision, so this method
/// would return 0. However 0.006 and 0.002 are considered different (this
/// method returns 1) because they respectively round to 0.01 and 0.0, even
/// though 0.006-0.002 = 0.004 which would be considered zero at 2 digits
/// precision.
///
/// Returns -1, 0 or 1, if `value1` is (resp.) lower than, equal to, or greater
/// than `value2`, at the given precision.
pub fn float_compare(
    value1: f64,
    value2: f64,
    precision_digits: Option<i64>,
    precision_rounding: Option<f64>,
) -> OdooResult<i32> {
    let rounding_factor = float_check_precision(precision_digits, precision_rounding)?;
    // equal numbers round equally, so we can skip that step
    // doing this after float_check_precision to validate parameters first
    if value1 == value2 {
        return Ok(0);
    }
    let value1 = float_round(value1, None, Some(rounding_factor), RoundingMethod::HalfUp)?;
    let value2 = float_round(value2, None, Some(rounding_factor), RoundingMethod::HalfUp)?;
    let delta = value1 - value2;
    if float_is_zero(delta, None, Some(rounding_factor))? {
        return Ok(0);
    }
    Ok(if delta < 0.0 { -1 } else { 1 })
}

/// Python `divmod(a, b)` on integers: quotient is floored, the remainder has
/// the sign of the divisor.
fn py_divmod(a: i64, b: i64) -> OdooResult<(i64, i64)> {
    if b == 0 {
        return Err(OdooError::internal("integer division or modulo by zero"));
    }
    let mut q = a / b;
    let mut r = a % b;
    if r != 0 && (r < 0) != (b < 0) {
        q -= 1;
        r += b;
    }
    Ok((q, r))
}

/// Port of `float_div` (float_utils.py:279). Return the euclidean division of
/// `value1` by `value2` as the tuple `(quotient, remainder)`, computed at the
/// given precision so that the result is free of the IEEE-754 representation
/// errors that affect the native `int(value1 / value2)` and `value1 % value2`
/// operations. Both operands are rounded onto the precision grid and scaled to
/// integers before dividing, so that `value1` rounds to
/// `quotient * value2 + remainder` at the given precision, with `quotient` an
/// integer. Precision must be given by `precision_digits` or
/// `precision_rounding`, not both!
pub fn float_div(
    value1: f64,
    value2: f64,
    precision_digits: Option<i64>,
    precision_rounding: Option<f64>,
) -> OdooResult<(i64, f64)> {
    let rounding = float_check_precision(precision_digits, precision_rounding)?;
    // snap both operands onto the precision grid and scale them to exact
    // integers, so the euclidean division carries no representation error
    let scaled_value1 = py3_round(float_round(value1, None, Some(rounding), RoundingMethod::HalfUp)? / rounding) as i64;
    let scaled_value2 = py3_round(float_round(value2, None, Some(rounding), RoundingMethod::HalfUp)? / rounding) as i64;
    let (quotient, remainder) = py_divmod(scaled_value1, scaled_value2)?;
    Ok((quotient, float_round(remainder as f64 * rounding, None, Some(rounding), RoundingMethod::HalfUp)?))
}

/// Port of `float_repr` (float_utils.py:313). Returns a string representation
/// of a float with the given number of fractional digits. This should not be
/// used to perform a rounding operation (this is done via [`float_round`]), but
/// only to produce a suitable string representation for a float.
pub fn float_repr(value: f64, precision_digits: i64) -> OdooResult<String> {
    if precision_digits < 0 {
        return Err(OdooError::internal(format!(
            "precision_digits must be a non-negative integer, got {precision_digits}"
        )));
    }
    // Can't use str() here because it seems to have an intrinsic
    // rounding to 12 significant digits, which causes a loss of
    // precision. e.g. str(123456789.1234) == str(123456789.123)!!
    let mut value = value;
    if float_is_zero(value, Some(precision_digits), None)? {
        value = 0.0;
    }
    Ok(format!("{value:.*}", precision_digits as usize))
}

/// Port of `float_split_str` (float_utils.py:332). Splits the given float
/// `value` in its unitary and decimal parts, returning each of them as a
/// string, rounding the value using the provided `precision_digits` argument.
///
/// The length of the string returned for decimal places will always be equal to
/// `precision_digits`, adding zeros at the end if needed.
///
/// In case `precision_digits` is zero, an empty string is returned for the
/// decimal places.
///
/// Examples:
/// ```text
///     1.432 with precision 2 => ('1', '43')
///     1.49  with precision 1 => ('1', '5')
///     1.1   with precision 3 => ('1', '100')
///     1.12  with precision 0 => ('1', '')
/// ```
pub fn float_split_str(value: f64, precision_digits: i64) -> OdooResult<(String, String)> {
    let value = float_round(value, Some(precision_digits), None, RoundingMethod::HalfUp)?;
    let value_repr = float_repr(value, precision_digits)?;
    if precision_digits == 0 {
        return Ok((value_repr, String::new()));
    }
    Ok(match value_repr.split_once('.') {
        Some((units, decimals)) => (units.to_string(), decimals.to_string()),
        None => (value_repr, String::new()),
    })
}

/// Port of `float_split` (float_utils.py:358): same as [`float_split_str`]
/// except that it returns the unitary and decimal parts as integers instead of
/// strings. In case `precision_digits` is zero, 0 is always returned as decimal
/// part.
pub fn float_split(value: f64, precision_digits: i64) -> OdooResult<(i64, i64)> {
    let (units, cents) = float_split_str(value, precision_digits)?;
    let units = units
        .parse::<i64>()
        .map_err(|_| OdooError::internal(format!("invalid unit part {units:?}")))?;
    if cents.is_empty() {
        return Ok((units, 0));
    }
    let cents = cents
        .parse::<i64>()
        .map_err(|_| OdooError::internal(format!("invalid decimal part {cents:?}")))?;
    Ok((units, cents))
}

/// Port of `json_float_round` (float_utils.py:369). Not suitable for float
/// calculations! Similar to `float_repr` except that it returns a float
/// suitable for json dump.
///
/// This may be necessary to produce "exact" representations of rounded float
/// values during serialization, such as what is done by `json.dumps()`.
///
/// * `precision_digits`: number of fractional digits to round to.
/// * `rounding_method`: the rounding method used.
///
/// Returns a rounded float value that must not be used for calculations, but is
/// ready to be serialized in JSON with minimal chances of representation
/// errors.
pub fn json_float_round(value: f64, precision_digits: i64, rounding_method: RoundingMethod) -> OdooResult<f64> {
    let rounded_value = float_round(value, Some(precision_digits), None, rounding_method)?;
    let rounded_repr = float_repr(rounded_value, precision_digits)?;
    // As of Python 3.1, rounded_repr should be the shortest representation for
    // our rounded float, so we create a new float whose repr is expected
    // to be the same value, or a value that is semantically identical
    // and will be used in the json serialization.
    // e.g. if rounded_repr is '3.1750', the new float repr could be 3.175
    // but not 3.174999999999322452.
    // Cfr. bpo-1580: https://bugs.python.org/issue1580
    rounded_repr
        .parse::<f64>()
        .map_err(|_| OdooError::internal(format!("invalid float representation {rounded_repr:?}")))
}

/// The `_INVERTDICT` of float_utils.py:403, as exact pairs of `f64` literals.
const INVERT_TABLE: [(f64, f64); 30] = [
    (1e-1, 1e+1), (1e-2, 1e+2), (1e-3, 1e+3), (1e-4, 1e+4), (1e-5, 1e+5),
    (1e-6, 1e+6), (1e-7, 1e+7), (1e-8, 1e+8), (1e-9, 1e+9), (1e-10, 1e+10),
    (2e-1, 5e+0), (2e-2, 5e+1), (2e-3, 5e+2), (2e-4, 5e+3), (2e-5, 5e+4),
    (2e-6, 5e+5), (2e-7, 5e+6), (2e-8, 5e+7), (2e-9, 5e+8), (2e-10, 5e+9),
    (5e-1, 2e+0), (5e-2, 2e+1), (5e-3, 2e+2), (5e-4, 2e+3), (5e-5, 2e+4),
    (5e-6, 2e+5), (5e-7, 2e+6), (5e-8, 2e+7), (5e-9, 2e+8), (5e-10, 2e+9),
];

/// Port of `float_invert` (float_utils.py:413): inverts a floating point number
/// with increased accuracy.
pub fn float_invert(value: f64) -> f64 {
    for (factor, inverted) in INVERT_TABLE {
        if factor == value {
            return inverted;
        }
    }
    // Rust's `{:.15e}` is Python's f'{value:.15e}' up to the exponent
    // formatting (Python writes e.g. 'e-01', Rust 'e-1'); only the mantissa
    // digits and the integer exponent are read back, like the Python code does.
    let formatted = format!("{value:.15e}");
    let (coefficient, exponent) = match formatted.split_once('e') {
        Some(parts) => parts,
        None => return value.recip(),
    };
    // invert exponent by changing sign, and coefficient by dividing by its square
    let exponent: i64 = exponent.parse().unwrap_or(0);
    let negated_exponent = -exponent;
    let inverted = format!("{coefficient}e{negated_exponent}").parse::<f64>().unwrap_or(f64::NAN);
    let coefficient: f64 = coefficient.parse().unwrap_or(f64::NAN);
    inverted / (coefficient * coefficient)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn p2_round_shim() {
        assert_eq!(round(2.4), 2.0);
        assert_eq!(round(2.5), 3.0); // half away from zero (P2), unlike round(2.5) == 2 in P3
        assert_eq!(round(2.6), 3.0);
        assert_eq!(round(3.5), 4.0);
        assert_eq!(round(-2.4), -2.0);
        assert_eq!(round(-2.5), -3.0);
        assert_eq!(round(-2.6), -3.0);
        assert_eq!(round(0.5), 1.0);
        assert_eq!(round(-0.5), -1.0);
        assert_eq!(round(0.0), 0.0);
        assert_eq!(round(-0.0), 0.0); // copysign: -0.0, == 0.0
        assert_eq!(round(1e16), 1e16);
    }

    #[test]
    fn py3_round_is_half_even() {
        assert_eq!(py3_round(2.5), 2.0);
        assert_eq!(py3_round(3.5), 4.0);
        assert_eq!(py3_round(0.5), 0.0);
        assert_eq!(py3_round(-0.5), -0.0);
        assert_eq!(py3_round(1.5), 2.0);
        assert_eq!(py3_round(2.4), 2.0);
        assert_eq!(py3_round(2.6), 3.0);
    }

    #[test]
    fn float_round_docstring_examples() {
        // the epsilon correction of 2.675 == 2.6749999999999998 (bug 882036)
        assert_eq!(float_round(2.675, Some(2), None, RoundingMethod::HalfUp).unwrap(), 2.68);
        // arbitrary steps: float_round(1.3, precision_rounding=.5) == 1.5
        assert_eq!(float_round(1.3, None, Some(0.5), RoundingMethod::HalfUp).unwrap(), 1.5);
        assert_eq!(float_round(0.0, Some(2), None, RoundingMethod::HalfUp).unwrap(), 0.0);
        assert_eq!(float_round(-45.0, None, Some(45.0), RoundingMethod::HalfUp).unwrap(), -45.0);
    }

    #[test]
    fn float_round_methods() {
        let v = 2.5;
        assert_eq!(float_round(v, None, Some(1.0), RoundingMethod::HalfUp).unwrap(), 3.0);
        assert_eq!(float_round(v, None, Some(1.0), RoundingMethod::HalfDown).unwrap(), 2.0);
        assert_eq!(float_round(v, None, Some(1.0), RoundingMethod::HalfEven).unwrap(), 2.0);
        assert_eq!(float_round(-2.5, None, Some(1.0), RoundingMethod::HalfUp).unwrap(), -3.0);
        assert_eq!(float_round(-2.5, None, Some(1.0), RoundingMethod::HalfDown).unwrap(), -2.0);
        assert_eq!(float_round(-2.5, None, Some(1.0), RoundingMethod::HalfEven).unwrap(), -2.0);
        assert_eq!(float_round(2.1, None, Some(1.0), RoundingMethod::Up).unwrap(), 3.0);
        assert_eq!(float_round(-2.1, None, Some(1.0), RoundingMethod::Up).unwrap(), -3.0);
        assert_eq!(float_round(2.9, None, Some(1.0), RoundingMethod::Down).unwrap(), 2.0);
        assert_eq!(float_round(-2.9, None, Some(1.0), RoundingMethod::Down).unwrap(), -2.0);
        // HALF-EVEN tie handling with integral correction (float_utils.py:137-142)
        assert_eq!(float_round(2.5, None, Some(1.0), RoundingMethod::HalfEven).unwrap(), 2.0);
        assert_eq!(float_round(3.5, None, Some(1.0), RoundingMethod::HalfEven).unwrap(), 4.0);
    }

    #[test]
    fn float_round_precision_validation() {
        assert!(float_round(1.0, None, None, RoundingMethod::HalfUp).is_err());
        assert!(float_round(1.0, Some(2), Some(0.01), RoundingMethod::HalfUp).is_err());
        assert!(float_round(1.0, None, Some(0.0), RoundingMethod::HalfUp).is_err());
        assert!(float_round(1.0, Some(-1), None, RoundingMethod::HalfUp).is_err());
    }

    #[test]
    fn float_is_zero_and_compare() {
        assert!(float_is_zero(0.0, Some(2), None).unwrap());
        assert!(float_is_zero(0.001, Some(2), None).unwrap());
        assert!(!float_is_zero(0.01, Some(2), None).unwrap());
        // docstring example: 0.006 vs 0.002 at 2 digits round to 0.01 vs 0.00
        assert_eq!(float_compare(0.006, 0.002, Some(2), None).unwrap(), 1);
        // docstring example: 1.432 and 1.431 are equal at 2 digits
        assert_eq!(float_compare(1.432, 1.431, Some(2), None).unwrap(), 0);
        assert_eq!(float_compare(1.432, 1.44, Some(2), None).unwrap(), -1);
        assert_eq!(float_compare(1.5, 1.5, Some(2), None).unwrap(), 0);
        // both round onto the 0.5 grid at -1.5
        assert_eq!(float_compare(-1.5, -1.4, None, Some(0.5)).unwrap(), 0);
        assert_eq!(float_compare(-1.5, -1.8, None, Some(0.5)).unwrap(), 1);
        // float_is_zero(v1-v2) differs from float_compare == 0 for these values
        let delta = 0.006 - 0.002;
        assert!(float_is_zero(delta, Some(2), None).unwrap());
        assert_ne!(float_compare(0.006, 0.002, Some(2), None).unwrap(), 0);
    }

    #[test]
    fn float_div_examples() {
        assert_eq!(float_div(10.0, 4.0, Some(2), None).unwrap(), (2, 2.0));
        assert_eq!(float_div(7.0, 3.0, Some(2), None).unwrap(), (2, 1.0));
        assert_eq!(float_div(-7.0, 3.0, Some(2), None).unwrap(), (-3, 2.0));
        assert_eq!(float_div(7.0, -3.0, Some(2), None).unwrap(), (-3, -2.0));
        assert!(float_div(1.0, 0.0, Some(2), None).is_err());
    }

    #[test]
    fn float_repr_and_split() {
        // str(123456789.1234) keeps full precision, unlike Python str()
        assert_eq!(float_repr(123456789.1234, 4).unwrap(), "123456789.1234");
        assert_eq!(float_repr(-0.000001, 2).unwrap(), "0.00");
        assert_eq!(float_split_str(1.432, 2).unwrap(), ("1".to_string(), "43".to_string()));
        assert_eq!(float_split_str(1.49, 1).unwrap(), ("1".to_string(), "5".to_string()));
        assert_eq!(float_split_str(1.1, 3).unwrap(), ("1".to_string(), "100".to_string()));
        assert_eq!(float_split_str(1.12, 0).unwrap(), ("1".to_string(), String::new()));
        assert_eq!(float_split(1.432, 2).unwrap(), (1, 43));
        assert_eq!(float_split(-1.432, 2).unwrap(), (-1, 43));
        assert_eq!(float_split(1.12, 0).unwrap(), (1, 0));
    }

    #[test]
    fn json_round_produces_clean_floats() {
        assert_eq!(json_float_round(3.175, 3, RoundingMethod::HalfUp).unwrap(), 3.175);
        assert_eq!(json_float_round(2.675, 2, RoundingMethod::HalfUp).unwrap(), 2.68);
        assert_eq!(json_float_round(45.0, 1, RoundingMethod::Up).unwrap(), 45.0);
        // the returned value serializes without representation noise
        assert_eq!(format!("{}", json_float_round(1.005, 2, RoundingMethod::HalfUp).unwrap()), "1.01");
    }

    #[test]
    fn invert_table_and_formula() {
        assert_eq!(float_invert(1e-1), 1e+1);
        assert_eq!(float_invert(2e-2), 5e+1);
        assert_eq!(float_invert(5e-10), 2e+9);
        assert_eq!(float_invert(10.0), 0.1);
        assert_eq!(float_invert(3.0), 1.0 / 3.0);
        assert_eq!(float_invert(0.333), 3.0030030030030024);
    }

    /// The `__main__` block of float_utils.py: extended float range test,
    /// inspired by Cloves Almeida's test on bug #882036.
    #[test]
    fn extended_float_range_test() {
        let fractions = [0.0, 0.015, 0.01499, 0.675, 0.67499, 0.4555, 0.4555, 0.45555];
        let expecteds = [".00", ".02", ".01", ".68", ".67", ".46", ".456", ".4556"];
        let precisions = [2i64, 2, 2, 2, 2, 2, 3, 4];
        let mut count = 0usize;
        for magnitude in 0..7i64 {
            for ((frac, exp), prec) in fractions.iter().zip(expecteds.iter()).zip(precisions.iter()) {
                for sign in [-1.0, 1.0] {
                    for x in (0..10000i64).step_by(97) {
                        let n = x * 10i64.pow(magnitude as u32);
                        let f = sign * ((n as f64) + frac);
                        let f_exp = format!("{}{n}{exp}", if f != 0.0 && sign == -1.0 { "-" } else { "" });
                        let result = float_repr(
                            float_round(f, Some(*prec), None, RoundingMethod::HalfUp).unwrap(),
                            *prec,
                        )
                        .unwrap();
                        assert_eq!(result, f_exp, "rounding error: got {result}, expected {f_exp}");
                        count += 1;
                    }
                }
            }
        }
        assert_eq!(count, 7 * 8 * 2 * 104);
    }
}
