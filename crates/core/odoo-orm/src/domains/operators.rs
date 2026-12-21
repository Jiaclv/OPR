//! Port of the operator tables and the `OptimizationLevel` of
//! `odoo/orm/domains.py` (unit: orm-domain).

use std::collections::HashSet;

use once_cell::sync::Lazy;

/// List of standard operators for conditions (`STANDARD_CONDITION_OPERATORS`).
/// This should be supported in the framework at all levels.
pub static STANDARD_CONDITION_OPERATORS: Lazy<HashSet<&'static str>> = Lazy::new(|| {
    [
        "any", "not any", "any!", "not any!", "in", "not in", "<", ">", "<=", ">=", "like", "not like", "ilike",
        "not ilike", "=like", "not =like", "=ilike", "not =ilike",
    ]
    .into_iter()
    .collect()
});

/// List of available operators for conditions (`CONDITION_OPERATORS`): the
/// standard ones plus the operators the `@operator_optimization` decorators
/// register — `=` / `!=` (normalized to `in` / `not in`), `=?`, `parent_of`,
/// `child_of` and `access`.
pub static CONDITION_OPERATORS: Lazy<HashSet<&'static str>> = Lazy::new(|| {
    let mut ops = STANDARD_CONDITION_OPERATORS.clone();
    ops.extend(["=", "!=", "=?", "parent_of", "child_of", "access"]);
    ops
});

/// Internal operators, not accepted in domain lists
/// (`INTERNAL_CONDITION_OPERATORS`).
pub static INTERNAL_CONDITION_OPERATORS: Lazy<HashSet<&'static str>> =
    Lazy::new(|| ["any!", "not any!"].into_iter().collect());

/// A subset of operators with a 'negative' semantic, mapping to the
/// 'positive' operator (`NEGATIVE_CONDITION_OPERATORS`).
pub static NEGATIVE_CONDITION_OPERATORS: Lazy<std::collections::HashMap<&'static str, &'static str>> =
    Lazy::new(|| {
        [
            ("not any", "any"),
            ("not any!", "any!"),
            ("not in", "in"),
            ("not like", "like"),
            ("not ilike", "ilike"),
            ("not =like", "=like"),
            ("not =ilike", "=ilike"),
            ("!=", "="),
        ]
        .into_iter()
        .collect()
    });

/// Negations for operators (`_INVERSE_OPERATOR`).
pub static _INVERSE_OPERATOR: Lazy<std::collections::HashMap<&'static str, &'static str>> = Lazy::new(|| {
    [
        // from NEGATIVE_CONDITION_OPERATORS
        ("not any", "any"),
        ("not any!", "any!"),
        ("not in", "in"),
        ("not like", "like"),
        ("not ilike", "ilike"),
        ("not =like", "=like"),
        ("not =ilike", "=ilike"),
        ("!=", "="),
        // positive to negative
        ("any", "not any"),
        ("any!", "not any!"),
        ("in", "not in"),
        ("like", "not like"),
        ("ilike", "not ilike"),
        ("=like", "not =like"),
        ("=ilike", "not =ilike"),
        ("=", "!="),
    ]
    .into_iter()
    .collect()
});

/// The inverse of inequality operators (`_INVERSE_INEQUALITY`), handled
/// differently because of null values.
pub static _INVERSE_INEQUALITY: Lazy<std::collections::HashMap<&'static str, &'static str>> = Lazy::new(|| {
    [("<", ">="), (">", "<="), (">=", "<"), ("<=", ">")].into_iter().collect()
});

/// Whether a `(left, operator, right)` triple is the TRUE leaf `(1, '=', 1)`
/// (`_TRUE_LEAF`).
pub fn is_true_leaf(left: &odoo::Value, operator: &str, right: &odoo::Value) -> bool {
    left == &odoo::Value::Int(1) && operator == "=" && right == &odoo::Value::Int(1)
}

/// Whether a `(left, operator, right)` triple is the FALSE leaf `(0, '=', 1)`
/// (`_FALSE_LEAF`).
pub fn is_false_leaf(left: &odoo::Value, operator: &str, right: &odoo::Value) -> bool {
    left == &odoo::Value::Int(0) && operator == "=" && right == &odoo::Value::Int(1)
}

/// Indicator whether the domain was optimized (`OptimizationLevel`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum OptimizationLevel {
    None = 0,
    Basic = 1,
    DynamicValues = 2,
    Full = 3,
}

impl OptimizationLevel {
    /// The next optimization level (`next_level`).
    pub fn next_level(self) -> OptimizationLevel {
        debug_assert!(self != OptimizationLevel::Full, "FULL level is the last one");
        match self {
            OptimizationLevel::None => OptimizationLevel::Basic,
            OptimizationLevel::Basic => OptimizationLevel::DynamicValues,
            _ => OptimizationLevel::Full,
        }
    }

    /// The Python name of the level.
    pub fn name(self) -> &'static str {
        match self {
            OptimizationLevel::None => "NONE",
            OptimizationLevel::Basic => "BASIC",
            OptimizationLevel::DynamicValues => "DYNAMIC_VALUES",
            OptimizationLevel::Full => "FULL",
        }
    }
}

/// All the optimization levels but `NONE` (the keys of `_OPTIMIZATIONS_FOR`).
pub const OPTIMIZE_LEVELS: [OptimizationLevel; 3] =
    [OptimizationLevel::Basic, OptimizationLevel::DynamicValues, OptimizationLevel::Full];

/// `MAX_OPTIMIZE_ITERATIONS`: bail out after that many fixed-point loops.
pub const MAX_OPTIMIZE_ITERATIONS: u32 = 1000;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_operators() {
        for op in ["any", "not any", "any!", "not any!", "in", "not in", "<", ">", "<=", ">="] {
            assert!(STANDARD_CONDITION_OPERATORS.contains(op), "{op}");
        }
        // '=' / '!=' come from the @operator_optimization(['=', '!='])
        // registration
        assert!(CONDITION_OPERATORS.contains("="));
        assert!(CONDITION_OPERATORS.contains("!="));
        assert!(CONDITION_OPERATORS.contains("=?"));
        assert!(CONDITION_OPERATORS.contains("parent_of"));
        assert!(CONDITION_OPERATORS.contains("child_of"));
        assert!(CONDITION_OPERATORS.contains("access"));
        // '=' is not a *standard* operator: SQL generation asserts on it
        assert!(!STANDARD_CONDITION_OPERATORS.contains("="));
        assert!(INTERNAL_CONDITION_OPERATORS.contains("any!"));
        // 'any!' is standard, but not accepted in domain lists
        assert!(STANDARD_CONDITION_OPERATORS.contains("any!"));
    }

    #[test]
    fn inverse_tables() {
        // negative → positive
        for (negative, positive) in [("not in", "in"), ("!=", "="), ("not any", "any"), ("not =ilike", "=ilike")] {
            assert_eq!(NEGATIVE_CONDITION_OPERATORS[negative], positive);
            assert_eq!(_INVERSE_OPERATOR[negative], positive);
            assert_eq!(_INVERSE_OPERATOR[positive], negative);
        }
        // inequalities are handled separately (null values)
        assert_eq!(_INVERSE_INEQUALITY["<"], ">=");
        assert_eq!(_INVERSE_INEQUALITY[">"], "<=");
        assert_eq!(_INVERSE_INEQUALITY["<="], ">");
        assert_eq!(_INVERSE_INEQUALITY[">="], "<");
        assert!(!NEGATIVE_CONDITION_OPERATORS.contains_key("<"));
    }

    #[test]
    fn legacy_leaves() {
        let v = odoo::Value::Int;
        let one = v(1);
        let zero = v(0);
        let eq = "=";
        assert!(is_true_leaf(&one, eq, &one));
        assert!(is_false_leaf(&zero, eq, &one));
        assert!(!is_true_leaf(&zero, eq, &one));
        assert!(!is_true_leaf(&one, "!=", &one));
    }

    #[test]
    fn optimization_levels() {
        use OptimizationLevel::*;
        assert!(None < Basic && Basic < DynamicValues && DynamicValues < Full);
        assert_eq!(None.next_level(), Basic);
        assert_eq!(Basic.next_level(), DynamicValues);
        assert_eq!(DynamicValues.next_level(), Full);
        assert_eq!(OPTIMIZE_LEVELS.len(), 3);
    }
}

