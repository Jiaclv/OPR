//! Port of the iterables / ordering half of `odoo/tools/misc.py`:
//! `reverse_enumerate`, `partition`, `topological_sort`,
//! `find_circular_dependency`, `merge_sequences`, `split_every`, `groupby`,
//! `unique`, `submap`, `is_list_of`, `has_list_types`, `clean_context`,
//! `replace_exceptions`, `ReversedIterable`.

use indexmap::IndexMap;

use odoo::prelude::*;

/// Like enumerate but in the other direction
///
/// Usage (Python doctest)::
///
/// ```text
/// >>> a = ['a', 'b', 'c']
/// >>> list(reverse_enumerate(a))
/// [(2, 'c'), (1, 'b'), (0, 'a')]
/// ```
pub fn reverse_enumerate<T>(lst: &[T]) -> impl Iterator<Item = (usize, &T)> {
    lst.iter().enumerate().rev()
}

/// Return a pair equivalent to:
/// ``filter(pred, elems), filter(lambda x: not pred(x), elems)``
pub fn partition<T, F: Fn(&T) -> bool>(pred: F, elems: impl IntoIterator<Item = T>) -> (Vec<T>, Vec<T>) {
    let mut yes = Vec::new();
    let mut nos = Vec::new();
    for elem in elems {
        if pred(&elem) {
            yes.push(elem);
        } else {
            nos.push(elem);
        }
    }
    (yes, nos)
}

/// Return a list of elements sorted so that their dependencies are listed
/// before them in the result.
///
/// `elems` specifies the elements to sort with their dependencies: it is a
/// dictionary like `{element: dependencies}` where `dependencies` is a
/// collection of elements that must appear before `element`. The elements of
/// `dependencies` are not required to appear in `elems`; they will simply not
/// appear in the result.
///
/// Returns the keys of `elems` sorted according to their specification.
pub fn topological_sort<T>(elems: &IndexMap<T, Vec<T>>) -> Vec<T>
where
    T: Eq + std::hash::Hash + Clone,
{
    // the algorithm is inspired by [Tarjan 1976],
    // http://en.wikipedia.org/wiki/Topological_sorting#Algorithms
    let mut result = Vec::new();
    let mut visited = std::collections::HashSet::new();

    fn visit<T: Eq + std::hash::Hash + Clone>(
        n: &T,
        elems: &IndexMap<T, Vec<T>>,
        visited: &mut std::collections::HashSet<T>,
        result: &mut Vec<T>,
    ) {
        if visited.insert(n.clone()) {
            if let Some(deps) = elems.get(n) {
                // first visit all dependencies of n, then append n to result
                for it in deps {
                    visit(it, elems, visited, result);
                }
                result.push(n.clone());
            }
        }
    }

    for el in elems.keys() {
        visit(el, elems, &mut visited, &mut result);
    }

    result
}

/// Check for circular dependencies in the given mapping.
///
/// Uses procedural DFS implementation.
///
/// `elems` is a mapping of elements to their dependencies (see
/// [`topological_sort`]). Returns the circular dependency chain if found,
/// empty list otherwise (the first element is repeated at the end, like the
/// Python version).
pub fn find_circular_dependency<T>(elems: &IndexMap<T, Vec<T>>) -> Vec<T>
where
    T: Eq + std::hash::Hash + Clone,
{
    // The Python version keeps a stack of dependency iterators; each frame
    // here is one of those iterators (top-level keys, or the deps of a node)
    // with its current position.
    enum Frame<T> {
        Keys(usize),
        Deps { node: T, index: usize },
    }
    let mut visited = std::collections::HashSet::new();
    let mut path: Vec<T> = Vec::new();
    let mut frames: Vec<Frame<T>> = vec![Frame::Keys(0)];

    while let Some(frame) = frames.pop() {
        let node = match frame {
            Frame::Keys(index) => match elems.get_index(index) {
                Some((key, _)) => {
                    frames.push(Frame::Keys(index + 1));
                    key.clone()
                }
                None => {
                    // Backtrack
                    if path.is_empty() {
                        return Vec::new();
                    }
                    path.pop();
                    continue;
                }
            },
            Frame::Deps { node, index } => match elems.get(&node).and_then(|deps| deps.get(index)) {
                Some(dep) => {
                    frames.push(Frame::Deps { node, index: index + 1 });
                    dep.clone()
                }
                None => {
                    // Backtrack: the iterator over the node's deps is exhausted
                    path.pop();
                    continue;
                }
            },
        };

        if !visited.insert(node.clone()) {
            if let Some(start) = path.iter().position(|p| p == &node) {
                // Cycle found
                let mut cycle = path[start..].to_vec();
                cycle.push(node);
                return cycle;
            }
            continue;
        }
        // Traverse
        path.push(node.clone());
        frames.push(Frame::Deps { node, index: 0 });
    }
    Vec::new()
}

/// Merge several iterables into a list. The result is the union of the
/// iterables, ordered following the partial order given by the iterables,
/// with a bias towards the end for the last iterable::
///
/// ```text
/// let seq = merge_sequences(&[vec!['A', 'B', 'C']]);
/// assert_eq!(seq, vec!['A', 'B', 'C']);
///
/// let seq = merge_sequences(&[
///     vec!['A', 'B', 'C'],
///     vec!['Z'],           // 'Z' can be anywhere
///     vec!['Y', 'C'],      // 'Y' must precede 'C'
///     vec!['A', 'X', 'Y'], // 'X' must follow 'A' and precede 'Y'
/// ]);
/// assert_eq!(seq, vec!['A', 'B', 'X', 'Y', 'C', 'Z']);
/// ```
pub fn merge_sequences<T>(iterables: &[Vec<T>]) -> Vec<T>
where
    T: Eq + std::hash::Hash + Clone,
{
    // IndexMap is ordered, like Python's dict
    let mut deps: IndexMap<T, Vec<T>> = IndexMap::new(); // {item: elems_before_item}
    for iterable in iterables {
        let mut prev: Option<T> = None;
        for item in iterable {
            match prev.clone() {
                None => {
                    deps.entry(item.clone()).or_default(); // just set the default
                }
                Some(prev) => deps.entry(item.clone()).or_default().push(prev),
            }
            prev = Some(item.clone());
        }
    }
    topological_sort(&deps)
}

/// Splits an iterable into length-n pieces. The last piece will be shorter
/// if `n` does not evenly divide the iterable length.
///
/// The `piece_maker` of the Python version (which converts each chunk to any
/// collection type) is a closure here — see [`split_every_with`]; this
/// convenience collects into `Vec<T>` like `piece_maker=list`.
pub fn split_every<T: Clone>(n: usize, iterable: impl IntoIterator<Item = T>) -> Vec<Vec<T>> {
    let items: Vec<T> = iterable.into_iter().collect();
    items.chunks(n.max(1)).map(<[T]>::to_vec).collect()
}

/// [`split_every`] with a `piece_maker` closure collecting each chunk, like
/// the `piece_maker` argument of the Python version.
pub fn split_every_with<T: Clone, P, F: Fn(Vec<T>) -> P>(n: usize, iterable: impl IntoIterator<Item = T>, piece_maker: F) -> Vec<P> {
    let items: Vec<T> = iterable.into_iter().collect();
    items.chunks(n.max(1)).map(|chunk| piece_maker(chunk.to_vec())).collect()
}

/// Return a collection of pairs `(key, elements)` from `iterable`. The `key`
/// is a function computing a key value for each element. This function is
/// similar to `itertools.groupby`, but aggregates all elements under the same
/// key, not only consecutive elements.
pub fn groupby<T, K, F: Fn(&T) -> K>(iterable: impl IntoIterator<Item = T>, key: F) -> Vec<(K, Vec<T>)>
where
    K: Eq + std::hash::Hash + Clone,
{
    let mut groups: IndexMap<K, Vec<T>> = IndexMap::new();
    for elem in iterable {
        groups.entry(key(&elem)).or_default().push(elem);
    }
    groups.into_iter().collect()
}

/// "Uniquifier" for the provided iterable: will output each element of the
/// iterable once. The iterable's elements must be hashable (`Hash + Eq`).
pub fn unique<T>(it: impl IntoIterator<Item = T>) -> impl Iterator<Item = T>
where
    T: Eq + std::hash::Hash + Clone,
{
    let mut seen = std::collections::HashSet::new();
    it.into_iter().filter(move |e| seen.insert(e.clone()))
}

/// [`unique`] for elements that are not `Hash` (e.g. [`Value`]): the `key`
/// closure computes the hashable identity of each element.
pub fn unique_by<T, K, F: Fn(&T) -> K>(it: impl IntoIterator<Item = T>, key: F) -> impl Iterator<Item = T>
where
    K: Eq + std::hash::Hash + Clone,
{
    let mut seen = std::collections::HashSet::new();
    it.into_iter().filter(move |e| seen.insert(key(e)))
}

/// Get a filtered copy of the mapping where only some keys are present.
///
/// `keys` is the list of keys to keep; the original order of `mapping` is
/// preserved.
pub fn submap<K, T>(mapping: &IndexMap<K, T>, keys: &[K]) -> IndexMap<K, T>
where
    K: Eq + std::hash::Hash + Clone,
    T: Clone,
{
    let keys: std::collections::HashSet<&K> = keys.iter().collect();
    mapping.iter().filter(|(key, _)| keys.contains(key)).map(|(k, v)| (k.clone(), v.clone())).collect()
}

/// Return True if the given values is a list / tuple of the given type.
///
/// `type_` is the check applied to the elements of the list / tuple.
pub fn is_list_of(values: &Value, type_: impl Fn(&Value) -> bool) -> bool {
    match values.as_slice() {
        Some(items) => items.iter().all(type_),
        None => false,
    }
}

/// Return True if the given values have the same types as the one given in
/// argument, in the same order.
///
/// `types` are the checks applied element-wise to the list / tuple.
pub fn has_list_types(values: &Value, types: &[fn(&Value) -> bool]) -> bool {
    match values.as_slice() {
        Some(items) => items.len() == types.len() && items.iter().zip(types).all(|(item, check)| check(item)),
        None => false,
    }
}

/// This function takes a dictionary and removes each entry with its key
/// starting with `default_`.
pub fn clean_context(context: &Object) -> Object {
    context.iter().filter(|(k, _)| !k.starts_with("default_")).map(|(k, v)| (k.clone(), v.clone())).collect()
}

/// Hide some errors behind another error: the [`replace_exceptions`] context
/// manager of the Python version becomes this helper, which maps the errors
/// matched by `matches` through `by` (receiving the original message to copy,
/// like Python copies `exc_value.args[0]` when `by` is an exception *class*).
///
/// Usage (Python `with replace_exceptions(ValueError, by=UserError("bad")):`
/// around a block becomes):
///
/// ```text
/// let result: OdooResult<i64> = Err(OdooError::internal("not a number"));
/// let result = replace_exceptions(result, |e| e.to_string().contains("not a number"),
///                                |_msg| OdooError::user("bad"));
/// assert!(result.is_err());
/// ```
pub fn replace_exceptions<T>(
    result: OdooResult<T>,
    matches: impl Fn(&OdooError) -> bool,
    by: impl Fn(Option<&str>) -> OdooError,
) -> OdooResult<T> {
    result.map_err(|e| {
        if matches(&e) {
            let message = match &e {
                OdooError::Internal(message)
                | OdooError::UserError(message)
                | OdooError::ValidationError(message)
                | OdooError::AccessError(message)
                | OdooError::AccessDenied(message)
                | OdooError::MissingError(message)
                | OdooError::LockError(message)
                | OdooError::ConcurrencyError(message)
                | OdooError::CacheMiss(message) => Some(message.as_str()),
                _ => None,
            };
            by(message)
        } else {
            e
        }
    })
}

/// An iterable implementing the reversal of another iterable. Iterating it
/// yields the wrapped items in reverse; `reversed()` yields them in order.
pub struct ReversedIterable<T: Clone> {
    pub iterable: Vec<T>,
}

impl<T: Clone> ReversedIterable<T> {
    pub fn new(iterable: impl IntoIterator<Item = T>) -> Self {
        ReversedIterable { iterable: iterable.into_iter().collect() }
    }

    /// `__iter__`: the items, reversed.
    pub fn iter(&self) -> impl Iterator<Item = &T> {
        self.iterable.iter().rev()
    }

    /// `__reversed__`: the items, in original order.
    pub fn reversed(&self) -> impl Iterator<Item = &T> {
        self.iterable.iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reverse_enumerate() {
        // doctest of reverse_enumerate
        let a = vec!["a", "b", "c"];
        let collected: Vec<(usize, &str)> = reverse_enumerate(&a).map(|(i, s)| (i, *s)).collect();
        assert_eq!(collected, vec![(2, "c"), (1, "b"), (0, "a")]);
    }

    #[test]
    fn test_partition() {
        let (yes, nos) = partition(|x: &i64| x % 2 == 0, 1..=6);
        assert_eq!(yes, vec![2, 4, 6]);
        assert_eq!(nos, vec![1, 3, 5]);
    }

    #[test]
    fn test_topological_sort() {
        let mut elems: IndexMap<&str, Vec<&str>> = IndexMap::new();
        elems.insert("a", vec!["b", "c"]);
        elems.insert("b", vec!["d"]);
        elems.insert("c", vec![]);
        let sorted = topological_sort(&elems);
        let pos = |x: &str| sorted.iter().position(|s| *s == x).unwrap();
        assert!(pos("b") < pos("a"));
        assert!(pos("c") < pos("a"));
        // dependencies that are not elements of `elems` do not appear
        assert!(!sorted.contains(&"d"));
        assert_eq!(sorted.len(), 3);
    }

    #[test]
    fn test_find_circular_dependency() {
        let mut elems: IndexMap<&str, Vec<&str>> = IndexMap::new();
        elems.insert("a", vec!["b"]);
        elems.insert("b", vec!["a"]);
        assert_eq!(find_circular_dependency(&elems), vec!["a", "b", "a"]);
        let mut elems2: IndexMap<&str, Vec<&str>> = IndexMap::new();
        elems2.insert("a", vec!["b"]);
        assert_eq!(find_circular_dependency(&elems2), Vec::<&str>::new());
    }

    #[test]
    fn test_merge_sequences() {
        // docstring example of merge_sequences
        let seq = merge_sequences(&[vec!['A', 'B', 'C']]);
        assert_eq!(seq, vec!['A', 'B', 'C']);

        let seq = merge_sequences(&[vec!['A', 'B', 'C'], vec!['Z'], vec!['Y', 'C'], vec!['A', 'X', 'Y']]);
        assert_eq!(seq, vec!['A', 'B', 'X', 'Y', 'C', 'Z']);
    }

    #[test]
    fn test_split_every() {
        assert_eq!(split_every(3, 1..=7), vec![vec![1, 2, 3], vec![4, 5, 6], vec![7]]);
        assert_eq!(split_every_with(2, 1..=4, |c| c.into_iter().sum::<i64>()), vec![3, 7]);
    }

    #[test]
    fn test_groupby() {
        let groups = groupby(["a", "b", "a", "c"], |s: &&str| s.to_string());
        assert_eq!(groups, vec![("a".to_string(), vec!["a", "a"]), ("b".to_string(), vec!["b"]), ("c".to_string(), vec!["c"])]);
    }

    #[test]
    fn test_unique() {
        let items: Vec<i64> = unique([1, 2, 1, 3, 2]).collect();
        assert_eq!(items, vec![1, 2, 3]);
        // Value variant via freehash-style key
        let values = vec![Value::from(1), Value::Int(1), Value::from("x")];
        let uniq: Vec<Value> = unique_by(values, |v| v.to_string()).collect();
        assert_eq!(uniq.len(), 2);
    }

    #[test]
    fn test_submap() {
        let mut m: IndexMap<&str, i64> = IndexMap::new();
        m.insert("a", 1);
        m.insert("b", 2);
        m.insert("c", 3);
        let sub = submap(&m, &["a", "c"]);
        assert_eq!(sub.len(), 2);
        assert_eq!(sub["c"], 3);
    }

    #[test]
    fn test_is_list_of() {
        let v = v!([1, 2, 3]);
        assert!(is_list_of(&v, |x| x.as_i64().is_some()));
        assert!(!is_list_of(&v!([1, "x"]), |x| x.as_i64().is_some()));
        assert!(!is_list_of(&Value::from(1), |_| true));
        let v = v!([1, "str"]);
        assert!(has_list_types(&v, &[|x: &Value| x.as_i64().is_some(), |x: &Value| x.as_str().is_some()]));
        assert!(!has_list_types(&v, &[|_: &Value| true]));
    }

    #[test]
    fn test_clean_context() {
        let ctx = vals! {"default_name": "x", "lang": "en_US", "default_qty": 2};
        let cleaned = clean_context(&ctx);
        assert_eq!(cleaned.len(), 1);
        assert!(cleaned.contains_key("lang"));
    }

    #[test]
    fn test_replace_exceptions() {
        let result: OdooResult<i64> = Err(OdooError::internal("bad value"));
        let result = replace_exceptions(result, |e| e.to_string().contains("bad value"), |_| OdooError::user("Invalid argument"));
        match result {
            Err(e) => assert_eq!(e.exception_type(), "UserError"),
            Ok(_) => panic!("expected replacement"),
        }
    }

    #[test]
    fn test_reversed_iterable() {
        let it = ReversedIterable::new([1, 2, 3]);
        assert_eq!(it.iter().copied().collect::<Vec<_>>(), vec![3, 2, 1]);
        assert_eq!(it.reversed().copied().collect::<Vec<_>>(), vec![1, 2, 3]);
    }
}
