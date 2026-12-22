//! Tests of the pure cores of the search panel: the parent hierarchy
//! sanitization (`_search_panel_sanitized_parent_hierarchy`) and the global
//! counters (`_search_panel_global_counters`). The Python file documents the
//! expected properties; there is no database-free case in `web/tests/`, so
//! the expected values below are computed from the Python logic.

use super::*;

fn record(id: i64, parent: Option<(i64, &str)>) -> Object {
    let mut record = Object::new();
    record.insert("id".to_string(), Value::Int(id));
    record.insert(
        "parent_id".to_string(),
        match parent {
            Some((parent_id, name)) => v!([parent_id, name]),
            None => Value::Bool(false),
        },
    );
    record
}

// ---------------------------------------------------------------------------
// _search_panel_sanitized_parent_hierarchy.
// ---------------------------------------------------------------------------

#[test]
fn test_hierarchy_keeps_the_ancestor_chain() {
    // records: 1 (root), 2 (child of 1), 3 (child of 2), 4 (another root)
    let records = vec![
        record(1, None),
        record(2, Some((1, "A"))),
        record(3, Some((2, "B"))),
        record(4, None),
    ];
    // ids = [3]: the sublist must hold 3 and its ancestors, closed and
    // maximal, in the initial order
    let kept = sanitized_parent_hierarchy_impl(&records, "parent_id", &[v!(3)]);
    let ids: Vec<i64> = kept
        .iter()
        .filter_map(|record| record.get("id").and_then(Value::as_i64))
        .collect();
    assert_eq!(ids, vec![1, 2, 3]);
}

#[test]
fn test_hierarchy_with_several_ids() {
    let records = vec![
        record(1, None),
        record(2, Some((1, "A"))),
        record(3, Some((2, "B"))),
        record(4, None),
    ];
    let kept = sanitized_parent_hierarchy_impl(&records, "parent_id", &[v!(3), v!(4)]);
    let ids: Vec<i64> = kept
        .iter()
        .filter_map(|record| record.get("id").and_then(Value::as_i64))
        .collect();
    assert_eq!(ids, vec![1, 2, 3, 4]);
}

#[test]
fn test_hierarchy_with_full_ids_keeps_everything() {
    let records = vec![record(1, None), record(2, Some((1, "A")))];
    // "if ids = records.ids, that condition is automatically satisfied"
    let kept = sanitized_parent_hierarchy_impl(&records, "parent_id", &[v!(1), v!(2)]);
    assert_eq!(kept.len(), 2);
}

#[test]
fn test_hierarchy_drops_chains_with_missing_ancestors() {
    // record 5 has a parent (99) that is not among the records: its chain is
    // not fully included, so it is dropped
    let records = vec![record(1, None), record(5, Some((99, "X")))];
    let kept = sanitized_parent_hierarchy_impl(&records, "parent_id", &[v!(5)]);
    assert!(kept.is_empty());
    // the record itself is only kept when the whole chain is in the list
    let kept = sanitized_parent_hierarchy_impl(&records, "parent_id", &[v!(1)]);
    let ids: Vec<i64> = kept.iter().filter_map(|r| r.get("id").and_then(Value::as_i64)).collect();
    assert_eq!(ids, vec![1]);
}

#[test]
fn test_hierarchy_reuses_known_chain_status() {
    // two leaves sharing the same ancestor chain: walking the second one
    // must find the chain status of the first (the known_status break)
    let records = vec![
        record(1, None),
        record(2, Some((1, "A"))),
        record(3, Some((2, "B"))),
        record(4, Some((2, "B'"))),
        record(9, None),
    ];
    let kept = sanitized_parent_hierarchy_impl(&records, "parent_id", &[v!(3), v!(4)]);
    let ids: Vec<i64> = kept.iter().filter_map(|r| r.get("id").and_then(Value::as_i64)).collect();
    assert_eq!(ids, vec![1, 2, 3, 4]);
    // and when the first chain is incomplete, the shared ancestor is dropped
    let records = vec![
        record(1, None),
        record(3, Some((99, "X"))),
        record(4, Some((3, "C"))),
    ];
    let kept = sanitized_parent_hierarchy_impl(&records, "parent_id", &[v!(3), v!(4)]);
    assert!(kept.is_empty(), "no record of an incomplete chain is kept");
}

// ---------------------------------------------------------------------------
// _search_panel_global_counters.
// ---------------------------------------------------------------------------

fn counter_range() -> Vec<(Value, Object)> {
    // 1 (root, 1) <- 2 (2) <- 3 (3); 4 is a separate root (5)
    let make = |id: i64, count: i64, parent: Value| {
        let mut values = Object::new();
        values.insert("id".to_string(), Value::Int(id));
        values.insert("__count".to_string(), Value::Int(count));
        values.insert("parent_id".to_string(), parent);
        (Value::Int(id), values)
    };
    vec![
        make(1, 1, Value::Bool(false)),
        make(2, 2, v!(1)),
        make(3, 3, v!(2)),
        make(4, 5, Value::Bool(false)),
    ]
}

fn count_of(range: &[(Value, Object)], id: i64) -> i64 {
    range
        .iter()
        .find(|(key, _)| key.py_eq(&v!(id)))
        .and_then(|(_, values)| values.get("__count").and_then(Value::as_i64))
        .expect("id in range")
}

#[test]
fn test_global_counters_sum_children() {
    let mut range = counter_range();
    global_counters_impl(&mut range, "parent_id").unwrap();
    // local counts (memoized before the loop): 1 -> 1, 2 -> 2, 3 -> 3.
    // Walking the ids in order adds each local count to every ancestor of
    // the walked chain: after id 2, 1 holds 1 + 2 = 3; after id 3 (whose
    // chain is 2 then 1), 2 holds 2 + 3 = 5 and 1 holds 3 + 3 = 6. The
    // separate root 4 keeps its own 5.
    assert_eq!(count_of(&range, 1), 6);
    assert_eq!(count_of(&range, 2), 5);
    // the walked id itself only receives the counts of its children
    assert_eq!(count_of(&range, 3), 3);
    assert_eq!(count_of(&range, 4), 5);
}

#[test]
fn test_global_counters_keep_local_counts_of_roots() {
    let mut range = vec![];
    // a single record without parent: its count is unchanged
    let mut values = Object::new();
    values.insert("id".to_string(), v!(7));
    values.insert("__count".to_string(), v!(2));
    values.insert("parent_id".to_string(), Value::Bool(false));
    range.push((v!(7), values));
    global_counters_impl(&mut range, "parent_id").unwrap();
    assert_eq!(count_of(&range, 7), 2);
}

#[test]
fn test_global_counters_missing_parent_is_an_error() {
    // Python raises KeyError when the parent is not in the range
    let mut values = Object::new();
    values.insert("id".to_string(), v!(1));
    values.insert("__count".to_string(), v!(1));
    values.insert("parent_id".to_string(), v!(42));
    let mut range = vec![(v!(1), values)];
    let err = global_counters_impl(&mut range, "parent_id").unwrap_err();
    assert!(err.to_string().contains("is not in the values range"), "{err}");
}

// ---------------------------------------------------------------------------
// py_json_dumps: the keys of the `group_domain` dict.
// ---------------------------------------------------------------------------

#[test]
fn test_py_json_dumps_shapes() {
    // json.dumps(False) / json.dumps(5) / json.dumps([5, "Name"])
    assert_eq!(py_json_dumps(&Value::Bool(false)), "false");
    assert_eq!(py_json_dumps(&v!(5)), "5");
    assert_eq!(py_json_dumps(&v!([5, "Name"])), r#"[5, "Name"]"#);
    assert_eq!(py_json_dumps(&v!("draft")), "\"draft\"");
    assert_eq!(py_json_dumps(&Value::Null), "null");
}
