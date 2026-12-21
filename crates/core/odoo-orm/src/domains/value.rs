//! The right-hand value of a domain condition: Python's `Any`, narrowed to
//! the shapes the ORM manipulates (`odoo/orm/domains.py`, unit: orm-domain).

use odoo::prelude::*;

use odoo_tools::sql::{SqlArg, SQL};

use super::domain::Domain;
use crate::query::Query;

/// Python `OrderedSet` over dynamic values: a de-duplicated sequence with
/// set operations, keeping the first occurrence of each element. The port
/// keeps the elements in a `Vec` and tests membership with `py_eq`
/// (`Value` cannot be `Hash`: it holds floats).
#[derive(Clone, Debug, Default)]
pub struct OrderedSet(Vec<Value>);

impl OrderedSet {
    /// `OrderedSet(items)`: de-duplicate, keeping the first occurrences.
    pub fn new(items: impl IntoIterator<Item = Value>) -> OrderedSet {
        let mut set = OrderedSet(Vec::new());
        for item in items {
            set.add(item);
        }
        set
    }

    /// `set.add(item)`.
    pub fn add(&mut self, item: Value) {
        if !self.contains(&item) {
            self.0.push(item);
        }
    }

    /// `item in set`.
    pub fn contains(&self, item: &Value) -> bool {
        self.0.iter().any(|x| x.py_eq(item))
    }

    pub fn iter(&self) -> impl Iterator<Item = &Value> {
        self.0.iter()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// `set | other` / `set.update(other)`: the union, self first.
    pub fn union(&self, other: &OrderedSet) -> OrderedSet {
        let mut result = self.clone();
        for item in other.iter() {
            result.add(item.clone());
        }
        result
    }

    /// `set & other`: the intersection, self order.
    pub fn intersection(&self, other: &OrderedSet) -> OrderedSet {
        OrderedSet(self.0.iter().filter(|item| other.contains(item)).cloned().collect())
    }

    /// `set - other`: the difference, self order.
    pub fn difference(&self, other: &OrderedSet) -> OrderedSet {
        OrderedSet(self.0.iter().filter(|item| !other.contains(item)).cloned().collect())
    }
}

/// Python `set` / `OrderedSet` equality: same elements, any order.
impl PartialEq for OrderedSet {
    fn eq(&self, other: &Self) -> bool {
        self.len() == other.len() && self.0.iter().all(|item| other.contains(item))
    }
}

impl Eq for OrderedSet {}

impl FromIterator<Value> for OrderedSet {
    fn from_iter<I: IntoIterator<Item = Value>>(iter: I) -> Self {
        OrderedSet::new(iter)
    }
}

/// The right-hand value of a condition (Python: `Any`). The variants stand
/// for the Python value *classes* the optimizations distinguish — the
/// condition equality requires the same class (`OrderedSet([x]) != {x}` is
/// not enforced: both are the [`CondValue::Set`] variant here).
#[derive(Clone)]
pub enum CondValue {
    /// A plain dynamic value (Python: anything else — scalars, lists, `False`,
    /// `NewId` objects, ...).
    Value(Value),
    /// Python `OrderedSet` / `set` (the values of `in` / `not in`).
    Set(OrderedSet),
    /// A nested domain (the value of `any` / `not any`).
    Domain(Box<Domain>),
    /// A query (the value of `in` / `any!`, the result of a search).
    Query(Query),
    /// An SQL expression (compare two fields, `id IN subselect`, ...).
    Sql(SQL),
}

impl CondValue {
    /// Wrap a plain value.
    pub fn from_value(value: impl Into<Value>) -> CondValue {
        CondValue::Value(value.into())
    }

    /// The plain value, if this is one.
    pub fn as_value(&self) -> Option<&Value> {
        match self {
            CondValue::Value(v) => Some(v),
            _ => None,
        }
    }

    /// `isinstance(value, ANY_TYPES)`: a domain, a query or an SQL expression.
    pub fn is_any_type(&self) -> bool {
        matches!(self, CondValue::Domain(_) | CondValue::Query(_) | CondValue::Sql(_))
    }

    /// Whether the value is a collection (`COLLECTION_TYPES`) or a set.
    pub fn is_collection(&self) -> bool {
        match self {
            CondValue::Set(_) => true,
            CondValue::Value(v) => matches!(v, Value::Array(_) | Value::Tuple(_)),
            _ => false,
        }
    }

    /// Python `bool(value)`. For a `Query` this is "known to return
    /// something" (the memoized ids — Python executes the query; make sure it
    /// is memoized, e.g. through `set_result_ids`, before relying on it).
    pub fn is_truthy(&self) -> bool {
        match self {
            CondValue::Value(v) => v.is_truthy(),
            CondValue::Set(s) => !s.is_empty(),
            CondValue::Domain(d) => !d.is_true(), // Python bool(Domain) = not is_true()
            CondValue::Query(q) => !q.is_empty(),
            CondValue::Sql(s) => s.is_truthy(),
        }
    }

    /// The value as an iterable of plain values: `Value` collections are
    /// flattened to their items, a `Set` to its elements; anything else gives
    /// a single item (Python `Collection[int]` and `list(value)` shapes).
    pub fn as_value_list(&self) -> Vec<Value> {
        match self {
            CondValue::Value(Value::Array(items)) | CondValue::Value(Value::Tuple(items)) => items.clone(),
            CondValue::Set(set) => set.iter().cloned().collect(),
            CondValue::Value(v) => vec![v.clone()],
            CondValue::Domain(_) | CondValue::Query(_) | CondValue::Sql(_) => Vec::new(),
        }
    }

    /// `list(value)` for the legacy list form: collections become lists, a
    /// domain becomes its legacy list; queries and SQL render as their repr
    /// strings (Python keeps the objects in the list).
    pub fn to_legacy(&self) -> Value {
        match self {
            CondValue::Value(v) => v.clone(),
            CondValue::Set(set) => Value::from_vec(set.iter().cloned()),
            CondValue::Domain(d) => Value::from_vec(d.iter_legacy()),
            CondValue::Query(q) => Value::from(format!("{q:?}")),
            CondValue::Sql(s) => Value::from(format!("{:?}", s.sql_tuple().0)),
        }
    }
}

impl From<Value> for CondValue {
    fn from(v: Value) -> CondValue {
        CondValue::Value(v)
    }
}

impl From<OrderedSet> for CondValue {
    fn from(s: OrderedSet) -> CondValue {
        CondValue::Set(s)
    }
}

impl From<Domain> for CondValue {
    fn from(d: Domain) -> CondValue {
        CondValue::Domain(Box::new(d))
    }
}

impl From<Query> for CondValue {
    fn from(q: Query) -> CondValue {
        CondValue::Query(q)
    }
}

impl From<SQL> for CondValue {
    fn from(s: SQL) -> CondValue {
        CondValue::Sql(s)
    }
}

impl std::fmt::Debug for CondValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CondValue::Value(v) => write!(f, "{}", v.py_repr()),
            CondValue::Set(s) => write!(f, "OrderedSet({:?})", s.iter().map(|v| v.py_repr()).collect::<Vec<_>>()),
            CondValue::Domain(d) => write!(f, "{d:?}"),
            CondValue::Query(_) => write!(f, "<Query>"),
            CondValue::Sql(s) => write!(f, "SQL({:?})", s.sql_tuple().0),
        }
    }
}

/// `intersection(sets)`: the intersection of a list of ordered sets
/// (domains.py:2070).
pub fn intersection(sets: impl IntoIterator<Item = OrderedSet>) -> OrderedSet {
    let mut sets: Vec<OrderedSet> = sets.into_iter().collect();
    let mut result = sets.pop().unwrap_or_default();
    for set in sets {
        result = result.intersection(&set);
    }
    result
}

/// `union(sets)`: the union of a list of ordered sets, in order
/// (domains.py:2075).
pub fn union(sets: impl IntoIterator<Item = OrderedSet>) -> OrderedSet {
    let mut result = OrderedSet::default();
    for set in sets {
        for item in set.iter() {
            result.add(item.clone());
        }
    }
    result
}

/// `SQL("(%s)", value)`: wrap an SQL expression in parentheses.
pub fn paren_sql(value: SQL) -> OdooResult<SQL> {
    SQL::format("(%s)", [SqlArg::Sql(value)])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ints(items: &[i64]) -> Vec<Value> {
        items.iter().map(|v| Value::Int(*v)).collect()
    }

    #[test]
    fn ordered_set_basics() {
        // de-duplication keeps the first occurrences
        let set = OrderedSet::new(ints(&[3, 1, 2, 1]));
        assert_eq!(set.len(), 3);
        let items: Vec<i64> = set.iter().filter_map(|v| v.as_i64()).collect();
        assert_eq!(items, vec![3, 1, 2]);
        assert!(set.contains(&Value::Int(1)));
        assert!(!set.contains(&Value::Int(9)));
    }

    #[test]
    fn ordered_set_equality_is_order_insensitive() {
        let a = OrderedSet::new(ints(&[1, 2]));
        let b = OrderedSet::new(ints(&[2, 1]));
        assert_eq!(a, b);
        let c = OrderedSet::new(ints(&[1, 2, 3]));
        assert_ne!(a, c);
    }

    #[test]
    fn ordered_set_operations() {
        let a = OrderedSet::new(ints(&[1, 2, 3]));
        let b = OrderedSet::new(ints(&[2, 5]));
        // union: a | b
        let u = a.union(&b);
        assert_eq!(u, OrderedSet::new(ints(&[1, 2, 3, 5])));
        // intersection: a & b
        let i = a.intersection(&b);
        assert_eq!(i, OrderedSet::new(ints(&[2])));
        // difference: a - b
        let d = a.difference(&b);
        assert_eq!(d, OrderedSet::new(ints(&[1, 3])));
    }

    #[test]
    fn intersection_union_helpers() {
        // intersection(sets) — the last reduce, order of the first set
        let merged = intersection([OrderedSet::new(ints(&[1, 2, 3])), OrderedSet::new(ints(&[2, 3, 4]))]);
        assert_eq!(merged, OrderedSet::new(ints(&[2, 3])));
        // union(sets) — in order
        let merged = union([OrderedSet::new(ints(&[1])), OrderedSet::new(ints(&[2, 1]))]);
        assert_eq!(merged, OrderedSet::new(ints(&[1, 2])));
    }

    #[test]
    fn cond_value_truthiness() {
        assert!(CondValue::from_value(Value::Int(1)).is_truthy());
        assert!(!CondValue::from_value(Value::Int(0)).is_truthy());
        assert!(!CondValue::from_value(Value::Bool(false)).is_truthy());
        assert!(!CondValue::Set(OrderedSet::default()).is_truthy());
        assert!(CondValue::Set(OrderedSet::new(ints(&[1]))).is_truthy());
        // Python bool(Domain) is `not is_true()`: the TRUE domain is falsy
        assert!(!CondValue::Domain(Box::new(Domain::true_())).is_truthy());
        assert!(CondValue::Domain(Box::new(Domain::false_())).is_truthy());
        let query = crate::query::Query::from_table("t", SQL::identifier("t").unwrap()).unwrap();
        query.set_result_ids([1], false).unwrap();
        assert!(CondValue::Query(query.clone()).is_truthy());
        assert!(CondValue::Sql(SQL::new("1").unwrap()).is_truthy());
        assert!(!CondValue::Sql(SQL::new("").unwrap()).is_truthy());
    }

    #[test]
    fn cond_value_lists_and_legacy() {
        // a plain collection flattens to its items
        let value = CondValue::from_value(Value::from_vec(ints(&[1, 2])));
        assert_eq!(value.as_value_list(), ints(&[1, 2]));
        assert!(value.is_collection());
        // a set too
        let value = CondValue::Set(OrderedSet::new(ints(&[1, 2])));
        assert_eq!(value.as_value_list(), ints(&[1, 2]));
        assert!(value.is_collection());
        // a single value wraps into a list
        let value = CondValue::from_value(Value::Int(1));
        assert_eq!(value.as_value_list(), ints(&[1]));
        assert!(!value.is_collection());
        // any types are not collections
        let query = crate::query::Query::from_table("t", SQL::identifier("t").unwrap()).unwrap();
        assert!(!CondValue::Query(query).is_collection());
        // legacy form
        let domain = Domain::condition("a", "=", CondValue::from_value(Value::Int(1)));
        assert_eq!(
            CondValue::Domain(Box::new(domain)).to_legacy(),
            Value::from_vec([Value::from_vec([v!("a"), v!("="), v!(1)])])
        );
    }

    #[test]
    fn any_types() {
        assert!(CondValue::Domain(Box::new(Domain::true_())).is_any_type());
        let query = crate::query::Query::from_table("t", SQL::identifier("t").unwrap()).unwrap();
        assert!(CondValue::Query(query).is_any_type());
        assert!(CondValue::Sql(SQL::new("x").unwrap()).is_any_type());
        assert!(!CondValue::from_value(Value::Int(1)).is_any_type());
        assert!(!CondValue::Set(OrderedSet::default()).is_any_type());
    }

    #[test]
    fn paren_sql_wraps() {
        let wrapped = paren_sql(SQL::new("x = y").unwrap()).unwrap();
        assert_eq!(wrapped.sql_tuple().0, "(x = y)");
    }
}

