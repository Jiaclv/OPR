//! Port of `odoo/tests/common.py` L1200-1302 (unit: tests-common): the
//! comparison helpers used by the test assertions — `Like`, `QueryLike`,
//! `WhitespaceInsensitive` and `Approx`.
//!
//! Python subclasses `str` for `QueryLike` / `WhitespaceInsensitive` and
//! overloads `__eq__`; Rust types carry the original string and implement
//! `PartialEq` (and `Hash` where the Python has `__hash__`).

use std::fmt;
use std::sync::LazyLock;

use regex::Regex;

use odoo::prelude::*;
use odoo::value::py_float_repr;
use odoo_orm::records::Records;
use odoo_tools::float_utils::float_compare;

/// `Like` (common.py:1200): a string-like object comparable to other strings
/// but where the substring `'...'` can match anything in the other string.
///
/// Example of usage (from the Python docstring):
///
/// ```ignore
/// self.assertEqual("SELECT field1, field2, field3 FROM model", Like('SELECT ... FROM model'))
/// self.assertIn(Like('Company ... (SF)'), ['TestPartner', 'Company 8 (SF)', 'SomeAdress'])
/// self.assertEqual([
///     'TestPartner',
///     'Company 8 (SF)',
///     'Anything else'
/// ], [
///     'TestPartner',
///     Like('Company 8 (SF)'.replace('8', '...')),
///     Like('...'),
/// ])
/// ```
#[derive(Debug, Clone)]
pub struct Like {
    /// `self.pattern`
    pub pattern: String,
    /// `self.regex`: `'.'.join([re.escape(part.strip()) for part in pattern.split('...')])`
    /// joined with `.*` — pre-compiled with the `fullmatch` anchors and
    /// `re.DOTALL`.
    pub regex: Regex,
}

impl Like {
    /// `Like.__init__(self, pattern)`
    pub fn new(pattern: impl Into<String>) -> Like {
        let pattern = pattern.into();
        let regex = pattern
            .split("...")
            .map(|part| regex::escape(part.trim()))
            .collect::<Vec<_>>()
            .join(".*");
        // `re.fullmatch(self.regex, other.strip(), re.DOTALL)` — the anchors
        // and the dotall flag are baked in.
        let regex = Regex::new(&format!(r"(?s)\A(?:{regex})\z")).expect("Like pattern");
        Like { pattern, regex }
    }

    /// `Like.__eq__(self, other)`: the other string matches the pattern
    /// (the Python strips `other` before matching).
    pub fn matches(&self, other: &str) -> bool {
        self.regex.is_match(other.trim())
    }

    /// `Like.__repr__`: `repr(self.pattern)`.
    pub fn py_repr(&self) -> String {
        Value::from(self.pattern.as_str()).py_repr()
    }
}

impl PartialEq<str> for Like {
    fn eq(&self, other: &str) -> bool {
        self.matches(other)
    }
}

impl PartialEq<&str> for Like {
    fn eq(&self, other: &&str) -> bool {
        self.matches(other)
    }
}

// `'a b' == Like('a ... b')`: `str.__eq__` fails, Python tries the reflected
// `Like.__eq__` — which accepts a plain string.
impl PartialEq<Like> for str {
    fn eq(&self, other: &Like) -> bool {
        other.matches(self)
    }
}

impl PartialEq<Like> for &str {
    fn eq(&self, other: &Like) -> bool {
        other.matches(self)
    }
}

impl fmt::Display for Like {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.py_repr())
    }
}

/// `QueryLike` (common.py:1243): wrapper for comparing query strings. The
/// comparison ignores case and spaces, and the substring `"..."` can match
/// anything on the right-hand side of `==`.
#[derive(Debug, Clone)]
pub struct QueryLike {
    /// the wrapped `str` value (Python: the `str` base).
    value: String,
    /// `self._stripped`: `"".join(value.lower().split())` — ignore case and
    /// spaces when comparing.
    _stripped: String,
    /// `self._regex`: `".*".join(re.escape(part) for part in _stripped.split('...'))`,
    /// pre-compiled with the `fullmatch` anchors and `re.DOTALL`.
    _regex: Regex,
}

impl QueryLike {
    /// `QueryLike.__init__(self, value)`
    pub fn new(value: impl Into<String>) -> QueryLike {
        let value = value.into();
        // ignore case and spaces when comparing
        let _stripped = value.to_lowercase().split_whitespace().collect::<String>();
        // "..." matches anything
        let regex = _stripped
            .split("...")
            .map(regex::escape)
            .collect::<Vec<_>>()
            .join(".*");
        // `re.fullmatch(self._regex, other._stripped, re.DOTALL)`
        let _regex = Regex::new(&format!(r"(?s)\A(?:{regex})\z")).expect("QueryLike pattern");
        QueryLike { value, _stripped, _regex }
    }

    /// the wrapped query string (`str(self)`).
    pub fn as_str(&self) -> &str {
        &self.value
    }

    /// `self._stripped`, for the tests.
    pub fn stripped(&self) -> &str {
        &self._stripped
    }
}

/// `QueryLike.__eq__` — the Python returns `NotImplemented` for a
/// non-`QueryLike` right-hand side, so only same-type equality exists.
impl PartialEq for QueryLike {
    fn eq(&self, other: &QueryLike) -> bool {
        self._regex.is_match(&other._stripped)
    }
}

impl Eq for QueryLike {}

/// `QueryLike.__hash__ = hash(self._stripped)` — the hash ignores case and
/// spaces, like the equality.
impl std::hash::Hash for QueryLike {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self._stripped.hash(state);
    }
}

impl fmt::Display for QueryLike {
    /// `str(query_like)` — the original string.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.value)
    }
}

/// `re.sub(r'\s+', ' ', value)`, the normalization of
/// [`WhitespaceInsensitive`].
fn normalize_whitespace(value: &str) -> String {
    static RE_WS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());
    RE_WS.replace_all(value, " ").into_owned()
}

/// `WhitespaceInsensitive` (common.py:1265): a string that compares equal
/// when only the whitespace differs (every whitespace run counts as one
/// space), and hashes like it compares.
#[derive(Debug, Clone)]
pub struct WhitespaceInsensitive(pub String);

impl WhitespaceInsensitive {
    /// `WhitespaceInsensitive(string)`.
    pub fn new(value: impl Into<String>) -> WhitespaceInsensitive {
        WhitespaceInsensitive(value.into())
    }

    /// `re.sub(r'\s+', ' ', self)`, the value the equality and the hash use.
    pub fn normalized(&self) -> String {
        normalize_whitespace(&self.0)
    }

    /// the wrapped string (`str(self)`).
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// `WhitespaceInsensitive.__eq__` (the `isinstance(other, str)` branch: a
/// non-string right-hand side returns `NotImplemented` in Python, i.e. no
/// equality). The equality is an equivalence relation (the hash is
/// normalized with it), so `Eq` holds.
impl PartialEq for WhitespaceInsensitive {
    fn eq(&self, other: &WhitespaceInsensitive) -> bool {
        self.normalized() == other.normalized()
    }
}

impl Eq for WhitespaceInsensitive {}

impl PartialEq<str> for WhitespaceInsensitive {
    fn eq(&self, other: &str) -> bool {
        self.normalized() == normalize_whitespace(other)
    }
}

impl PartialEq<&str> for WhitespaceInsensitive {
    fn eq(&self, other: &&str) -> bool {
        self == *other
    }
}

// `'a b' == WhitespaceInsensitive('a  b')`: `str.__eq__` fails, Python tries
// the reflected `WhitespaceInsensitive.__eq__` — which accepts a plain str.
impl PartialEq<WhitespaceInsensitive> for str {
    fn eq(&self, other: &WhitespaceInsensitive) -> bool {
        other == self
    }
}

impl PartialEq<WhitespaceInsensitive> for &str {
    fn eq(&self, other: &WhitespaceInsensitive) -> bool {
        other == *self
    }
}

/// `WhitespaceInsensitive.__hash__ = hash(re.sub(r'\s+', ' ', self))`.
impl std::hash::Hash for WhitespaceInsensitive {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.normalized().hash(state);
    }
}

impl fmt::Display for WhitespaceInsensitive {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The `rounding` parameter of [`Approx`]: an int (`precision_digits`), a
/// float (`precision_rounding`) or a `res.currency` recordset (the Python
/// calls its `compare_amounts`). The recordset variant is the port of the
/// `odoo.addons.base.models.res_currency.ResCurrency` argument.
#[derive(Clone)]
pub enum Rounding {
    /// `partial(float_compare, precision_digits=rounding)`.
    PrecisionDigits(i64),
    /// `partial(float_compare, precision_rounding=rounding)`.
    PrecisionRounding(f64),
    /// `rounding.compare_amounts` on a `res.currency` recordset.
    Currency(Records),
}

impl fmt::Debug for Rounding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Rounding::PrecisionDigits(digits) => write!(f, "PrecisionDigits({digits})"),
            Rounding::PrecisionRounding(rounding) => write!(f, "PrecisionRounding({rounding})"),
            Rounding::Currency(recs) => write!(f, "Currency({})", recs.model_name()),
        }
    }
}

/// `Approx` (common.py:1277): a wrapper for approximate float comparisons.
/// Uses `float_compare` under the hood.
///
/// Most of the time, `TestCase.assertAlmostEqual` is more useful, but it
/// doesn't work for all helpers.
#[derive(Clone, Debug)]
pub struct Approx {
    /// `self.value`
    pub value: f64,
    /// `self.decorate`
    pub decorate: bool,
    /// `self.cmp`: the comparison callable, as [`Rounding`].
    pub cmp: Rounding,
}

impl Approx {
    /// `Approx.__init__(self, value, rounding, /, decorate)`.
    pub fn new(value: f64, rounding: impl Into<Rounding>, decorate: bool) -> Approx {
        Approx {
            value,
            decorate,
            cmp: rounding.into(),
        }
    }

    /// `Approx.__repr__`: `f"~{self.value!r}"` when decorated, else
    /// `repr(self.value)`.
    pub fn py_repr(&self) -> String {
        if self.decorate {
            format!("~{}", py_float_repr(self.value))
        } else {
            py_float_repr(self.value)
        }
    }

    /// `self.cmp(self.value, other)` — `-1`, `0` or `1`, like `float_compare`.
    /// The `res.currency` form needs the ORM (`compare_amounts`) and is
    /// async: use [`Approx::eq_value`] for it.
    pub fn compare(&self, other: f64) -> OdooResult<i32> {
        match &self.cmp {
            Rounding::PrecisionDigits(digits) => float_compare(self.value, other, Some(*digits), None),
            Rounding::PrecisionRounding(rounding) => float_compare(self.value, other, None, Some(*rounding)),
            Rounding::Currency(currency) => {
                let _ = currency;
                Err(OdooError::internal(
                    "a currency Approx compares with eq_value (the ORM call is async)",
                ))
            }
        }
    }

    /// `Approx.__eq__(self, other)` — `self.cmp(self.value, other) == 0`,
    /// with the async `res.currency.compare_amounts` for the currency form.
    pub async fn eq_value(&self, other: f64) -> bool {
        let comparison: OdooResult<i64> = match &self.cmp {
            Rounding::Currency(currency) => {
                let result = currency
                    .call(
                        "compare_amounts",
                        &[Value::from(self.value), Value::from(other)],
                        &Object::new(),
                    )
                    .await;
                result.map(|ret| match ret {
                    odoo_orm::method::Ret::Value(value) => value.to_i64().unwrap_or(1),
                    _ => 1,
                })
            }
            _ => self.compare(other).map(|result| result as i64),
        };
        match comparison {
            // an error in the comparison compares unequal (the Python
            // exception would fail the assert)
            Ok(0) => true,
            _ => false,
        }
    }
}

impl fmt::Display for Approx {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.py_repr())
    }
}

impl From<i64> for Rounding {
    /// `isinstance(rounding, int)` branch of `Approx.__init__`.
    fn from(digits: i64) -> Rounding {
        Rounding::PrecisionDigits(digits)
    }
}

impl From<f64> for Rounding {
    /// `isinstance(rounding, float)` branch of `Approx.__init__`.
    fn from(rounding: f64) -> Rounding {
        Rounding::PrecisionRounding(rounding)
    }
}

impl From<Records> for Rounding {
    /// the `res.currency` branch of `Approx.__init__`.
    fn from(currency: Records) -> Rounding {
        Rounding::Currency(currency)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::case::TestCase;
    use std::sync::Arc;

    /// `Like`'s examples from the Python docstring.
    #[test]
    fn test_like_docstring_examples() {
        let like = Like::new("SELECT ... FROM model");
        assert!(like.matches("SELECT field1, field2, field3 FROM model"));
        assert!(!like.matches("SELECT field1 FROM other JOIN model"));

        let like = Like::new("Company ... (SF)");
        assert!(like.matches("Company 8 (SF)"));
        assert!(!like.matches("Company 8 (LA)"));

        // `Like('...')` matches anything
        assert!(Like::new("...").matches("Anything else"));
        // parts are stripped before escaping, whitespace is matched by .*
        let like = Like::new("  Company  ...  (SF) ");
        assert!(like.matches("Company 8 (SF)"));
    }

    #[test]
    fn test_like_repr_and_list_compare() {
        let like = Like::new("Company ... (SF)");
        assert_eq!(like.py_repr(), "'Company ... (SF)'");
        // a list compare like `assertEqual([...], [Like(...), Like('...')])`,
        // in both directions (Python tries the reflected __eq__)
        let actual = ["TestPartner", "Company 8 (SF)", "Anything else"];
        let expected = [Like::new("Company ... (SF)"), Like::new("...")];
        assert!(actual[1] == expected[0]);
        assert!(actual[2] == expected[1]);
        assert!(expected[0] == actual[1]);
        assert!(!(actual[0] == expected[0]));
    }

    /// `QueryLike` from `assertQueries`: case and whitespace insensitive,
    /// `...` matches anything on the right-hand side.
    #[test]
    fn test_query_like() {
        let expected = QueryLike::new("SELECT id FROM res_partner WHERE  name = 'x'");
        // same query, different case and spacing
        let actual = QueryLike::new("select id from res_partner where name = 'x'");
        assert_eq!(expected, actual);
        // different query
        assert_ne!(expected, QueryLike::new("SELECT id FROM res_partner"));

        // "..." matches anything on the right
        let left = QueryLike::new("SELECT ... FROM res_partner");
        assert_eq!(left, QueryLike::new("SELECT id, name FROM res_partner"));
        // but not on the left-hand side of the comparison
        assert_ne!(QueryLike::new("SELECT id FROM res_partner"), QueryLike::new("SELECT ... FROM res_partner"));

        // `_stripped` ignores case and spaces; the regex escapes dots
        assert_eq!(QueryLike::new("A  B").stripped(), "ab");
        let escaped = QueryLike::new("a.b");
        assert_eq!(escaped, QueryLike::new("A.B"));
        assert_ne!(escaped, QueryLike::new("axb"));

        // the hash ignores case and spaces
        let mut set = std::collections::HashSet::new();
        set.insert(QueryLike::new("SELECT  id"));
        assert!(set.contains(&QueryLike::new("select ID")));

        // str() keeps the original
        assert_eq!(QueryLike::new("SELECT  id").to_string(), "SELECT  id");
    }

    /// `WhitespaceInsensitive`: every whitespace run counts as one space.
    #[test]
    fn test_whitespace_insensitive() {
        let a = WhitespaceInsensitive::new("SELECT *\n  FROM  res_partner");
        let b = WhitespaceInsensitive::new("SELECT * FROM res_partner");
        assert_eq!(a, b);
        assert_eq!(a, "SELECT * FROM res_partner");
        // and reflected ('x' == ws compares too, like Python's __eq__ fallback)
        assert_eq!("SELECT * FROM res_partner", a);
        assert_ne!(a, WhitespaceInsensitive::new("SELECT * FROM res_users"));

        // the hash matches the equality
        let mut set = std::collections::HashSet::new();
        set.insert(WhitespaceInsensitive::new("a\nb"));
        assert!(set.contains(&WhitespaceInsensitive::new("a b")));
        assert!(!set.contains(&WhitespaceInsensitive::new("ab")));
    }

    /// `Approx` via `float_compare` semantics.
    #[tokio::test]
    async fn test_approx_precision_digits() {
        let approx = Approx::new(1.432, 2_i64, true);
        // 1.431 equals 1.432 at 2 digits precision
        assert!(approx.eq_value(1.431).await);
        assert!(approx.eq_value(1.432).await);
        assert!(!approx.eq_value(1.44).await);
        assert_eq!(approx.py_repr(), "~1.432");

        // 0.006 and 0.002 differ at 2 digits precision (float_compare docstring)
        let approx = Approx::new(0.006, 2_i64, false);
        assert!(!approx.eq_value(0.002).await);
        assert_eq!(approx.py_repr(), "0.006");
    }

    #[tokio::test]
    async fn test_approx_precision_rounding() {
        let approx = Approx::new(1.5, 0.5_f64, true);
        assert!(approx.eq_value(1.4).await);
        assert!(approx.eq_value(1.6).await);
        assert!(!approx.eq_value(1.8).await);
    }

    odoo_orm::method! {
        /// A `res.currency.compare_amounts(amount1, amount2)` for the test:
        /// `0` when the amounts differ by less than 0.01, else `1`.
        async fn compare_amounts(
            _recs: &Records,
            args: &[Value],
            _kwargs: &Object,
            _cx: &mut MethodCtx,
        ) -> odoo::OdooResult<odoo::value::Ret> {
            let a = args[0].as_f64().unwrap_or(0.0);
            let b = args[1].as_f64().unwrap_or(0.0);
            Ok(odoo_orm::method::Ret::Value(Value::from(if (a - b).abs() < 0.01 { 0i64 } else { 1i64 })))
        }
    }

    /// The currency form goes through the ORM: `res.currency.compare_amounts`
    /// decides, and a currency model without that method compares unequal (the
    /// Python exception would fail the assert).
    #[tokio::test]
    async fn test_approx_currency_goes_through_the_orm() {
        let mut class = odoo_orm::model_class::ModelClass::new(
            "res.currency",
            odoo_orm::model_class::ModelMeta::new("res.currency"),
        );
        class.methods.insert(
            "compare_amounts".into(),
            std::sync::Arc::new(odoo_orm::model_class::MethodChain::from_methods([
                odoo_orm::method::Method::new("compare_amounts", compare_amounts),
            ])),
        );
        let mut registry = odoo_orm::registry::Registry::init("test_db", Vec::new());
        registry.set_model("res.currency", std::sync::Arc::new(class));
        let env = odoo_orm::environments::Environment::detached(std::sync::Arc::new(registry));
        let approx = Approx::new(42.0, env.model("res.currency"), false);
        assert!(approx.eq_value(42.005).await);
        assert!(!approx.eq_value(50.0).await);

        // without the method the ORM call fails: unequal
        let mut registry = odoo_orm::registry::Registry::init("test_db", Vec::new());
        registry.set_model(
            "res.currency",
            std::sync::Arc::new(odoo_orm::model_class::ModelClass::new(
                "res.currency",
                odoo_orm::model_class::ModelMeta::new("res.currency"),
            )),
        );
        let env = odoo_orm::environments::Environment::detached(std::sync::Arc::new(registry));
        let approx = Approx::new(42.0, env.model("res.currency"), false);
        assert!(!approx.eq_value(42.0).await);
    }

    #[test]
    fn test_rounding_from_conversions() {
        let case = test_case_of("x");
        let _ = case;
        assert!(matches!(Rounding::from(2_i64), Rounding::PrecisionDigits(2)));
        assert!(matches!(Rounding::from(0.5_f64), Rounding::PrecisionRounding(0.5)));
    }

    fn test_case_of(method: &'static str) -> TestCase {
        let registry = Arc::new(odoo_orm::registry::Registry::init("test_db", Vec::new()));
        let env = odoo_orm::environments::Environment::detached(registry.clone());
        let cr = odoo::sql_db::Cursor::detached("test_db");
        TestCase::new(method, None, registry, cr, env)
    }
}
