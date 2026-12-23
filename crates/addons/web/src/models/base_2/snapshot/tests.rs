//! Tests of `RecordSnapshot` (fetch / has_changed / diff): the snapshots are
//! taken on new records whose values are seeded in the cache, and the
//! `web_read` resolver reads the cache too — no database involved. The
//! expected commands follow the Python serialization of `diff` (models.py:
//! 2566-2634).

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::identifiers::{Id, NewId};
use odoo_orm::prelude::*;

use super::{entries_get, RecordSnapshot, SharedWebRead, SnapshotValue};
use crate::models::base_2::test_util;

type BoxedWebRead = Pin<Box<dyn Future<Output = OdooResult<Object>> + Send + 'static>>;

/// Install the `web_read` stand-in of the tests: it reads the record's cache
/// (`{id: <id or origin>, <field>: <value>}` per requested field), like the
/// Python `web_read` of a new record. The first installation wins (a
/// process-wide fixture).
fn install_cache_web_read() {
    let stub: SharedWebRead = Arc::new(move |record: &Records, spec: &Object| -> BoxedWebRead {
        let record = record.clone();
        let spec = spec.clone();
        Box::pin(async move {
            let mut values = Object::new();
            let id = record.ids().first().cloned().unwrap_or(Id::Db(0));
            let id_value = match &id {
                Id::Db(db) => Value::Int(*db),
                Id::New(new_id) => new_id
                    .origin()
                    .filter(|origin| *origin != 0)
                    .map(Value::Int)
                    .unwrap_or(Value::Bool(false)),
            };
            values.insert("id".to_string(), id_value);
            for name in spec.keys() {
                let field = record.class().get_field(name)?;
                let value = record.env().cache().get(&record, field).await?;
                values.insert(name.clone(), value);
            }
            // the resolver returns the `web_read` dict itself
            Ok(values)
        })
    });
    super::set_web_read_resolver(stub);
}

/// The fields spec of the tests: `{'name': {}, 'line_ids': {'fields':
/// {'name': {}}}}`.
fn fields_spec() -> Object {
    vals!({
        "name": v!({}),
        "line_ids": v!({"fields": v!({"name": v!({})})}),
    })
}

/// A `test.model` new record with origin 42, named ``name``, whose
/// `line_ids` cache holds the given new line records.
async fn test_record(env: &odoo_orm::environments::Environment, name: &str, lines: &[Records]) -> Records {
    let class = env.registry().get_model("test.model").expect("test.model registered");
    let record = Records::new(env.clone(), class, vec![Id::New(NewId::with_origin(42))]);
    let mut values = Object::new();
    values.insert("name".to_string(), Value::from(name));
    record.update_cache(values, false).await.expect("seed name");
    let line_ids_field = record.class().get_field("line_ids").expect("line_ids").clone();
    let line_ids: Vec<Value> = lines.iter().map(|line| line.ids()[0].to_value()).collect();
    record
        .env()
        .cache()
        .set(&record, &line_ids_field, Value::from_vec(line_ids), false)
        .await
        .expect("seed line_ids");
    record
}

/// A `test.line` new record with the given origin (or ref) and name.
async fn test_line(
    env: &odoo_orm::environments::Environment,
    origin: Option<i64>,
    ref_: Option<&str>,
    name: &str,
) -> Records {
    let class = env.registry().get_model("test.line").expect("test.line registered");
    let new_id = match (origin, ref_) {
        (Some(origin), None) => NewId::with_origin(origin),
        (None, Some(ref_)) => NewId::with_ref(ref_),
        _ => NewId::new(),
    };
    let line = Records::new(env.clone(), class, vec![Id::New(new_id)]);
    let mut values = Object::new();
    values.insert("name".to_string(), Value::from(name));
    line.update_cache(values, false).await.expect("seed line name");
    line
}

fn x2many<'a>(snapshot: &'a RecordSnapshot, field_name: &str) -> &'a [(Id, RecordSnapshot)] {
    match entries_get(&snapshot.values, &field_name.to_string()) {
        Some(SnapshotValue::X2many(lines)) => lines,
        other => panic!("expected the x2many value of {field_name:?}, got {other:?}"),
    }
}

/// The `Value` of a simple snapshot entry (`None` for anything else).
fn simple_of(value: Option<&SnapshotValue>) -> Option<Value> {
    match value {
        Some(SnapshotValue::Simple(value)) => Some(value.clone()),
        _ => None,
    }
}

#[tokio::test]
async fn test_fetch_collects_record_values() {
    let env = test_util::fixture_env();
    let line5 = test_line(&env, Some(5), None, "A").await;
    let record = test_record(&env, "Root", &[line5]).await;

    let snapshot = RecordSnapshot::new(record.clone(), fields_spec(), true).await.unwrap();

    assert_eq!(
        simple_of(entries_get(&snapshot.values, &"name".to_string())),
        Some(v!("Root")),
        "the simple field holds the record value"
    );
    let lines = x2many(&snapshot, "line_ids");
    assert_eq!(lines.len(), 1);
    let line_snapshot = lines.iter().next().map(|(_, snapshot)| snapshot).expect("one line snapshot");
    assert_eq!(simple_of(entries_get(&line_snapshot.values, &"name".to_string())), Some(v!("A")));
}

#[tokio::test]
async fn test_equality_follows_the_record_and_values() {
    let env = test_util::fixture_env();
    let line5 = test_line(&env, Some(5), None, "A").await;
    let record = test_record(&env, "Root", &[line5]).await;

    let snapshot0 = RecordSnapshot::new(record.clone(), fields_spec(), true).await.unwrap();
    let snapshot1 = RecordSnapshot::new(record.clone(), fields_spec(), true).await.unwrap();
    assert!(snapshot0.py_eq(&snapshot1), "two snapshots of the same unchanged record are equal");

    // change the record: the snapshots differ
    record.set("name", v!("Changed")).await.unwrap();
    let snapshot2 = RecordSnapshot::new(record.clone(), fields_spec(), true).await.unwrap();
    assert!(!snapshot0.py_eq(&snapshot2), "a snapshot of the changed record differs");
}

#[tokio::test]
async fn test_has_changed_on_simple_fields() {
    let env = test_util::fixture_env();
    let record = test_record(&env, "Root", &[]).await;
    let snapshot = RecordSnapshot::new(record.clone(), fields_spec(), true).await.unwrap();

    assert!(!snapshot.has_changed("name").await.unwrap(), "an unchanged field has not changed");
    assert!(snapshot.has_changed("id").await.unwrap(), "a field outside the snapshot has changed");

    record.set("name", v!("Changed")).await.unwrap();
    assert!(snapshot.has_changed("name").await.unwrap());
}

#[tokio::test]
async fn test_has_changed_on_x2many() {
    let env = test_util::fixture_env();
    let line5 = test_line(&env, Some(5), None, "A").await;
    let record = test_record(&env, "Root", &[line5.clone()]).await;
    let snapshot = RecordSnapshot::new(record.clone(), fields_spec(), true).await.unwrap();
    assert!(!snapshot.has_changed("line_ids").await.unwrap());

    // a line's subfield changed
    line5.set("name", v!("A2")).await.unwrap();
    assert!(snapshot.has_changed("line_ids").await.unwrap(), "a changed line subfield counts");
    line5.set("name", v!("A")).await.unwrap();

    // the line ids changed (a line added)
    let line6 = test_line(&env, Some(6), None, "B").await;
    let line_ids_field = record.class().get_field("line_ids").expect("line_ids").clone();
    let ids = vec![line5.ids()[0].to_value(), line6.ids()[0].to_value()];
    record.env().cache().set(&record, &line_ids_field, Value::from_vec(ids), false).await.unwrap();
    assert!(snapshot.has_changed("line_ids").await.unwrap(), "different line ids count");
}

#[tokio::test]
async fn test_diff_reports_changed_and_added_values() {
    install_cache_web_read();
    let env = test_util::fixture_env();
    let line5 = test_line(&env, Some(5), None, "A").await;
    let record = test_record(&env, "Root", &[line5]).await;
    let snapshot0 = RecordSnapshot::new(record.clone(), fields_spec(), true).await.unwrap();

    // the record changed: a new name and a new line
    record.set("name", v!("New")).await.unwrap();
    let new_line = test_line(&env, None, Some("line-1"), "C").await;
    let line_ids_field = record.class().get_field("line_ids").expect("line_ids").clone();
    let line5_id = {
        let lines = x2many(&snapshot0, "line_ids");
        lines.iter().next().map(|(id, _)| id.clone()).expect("line5 in snapshot0")
    };
    let new_ids = vec![line5_id.to_value(), new_line.ids()[0].to_value()];
    record
        .env()
        .cache()
        .set(&record, &line_ids_field, Value::from_vec(new_ids), false)
        .await
        .unwrap();

    let snapshot1 = RecordSnapshot::new(record.clone(), fields_spec(), true).await.unwrap();
    let diff = snapshot1.diff(Some(&snapshot0), false).await.unwrap();

    assert_eq!(diff.get("name").and_then(Value::as_str), Some("New"), "the changed simple field");
    let Some(Value::Array(commands)) = diff.get("line_ids") else {
        panic!("expected commands for line_ids, got {diff:?}");
    };
    assert_eq!(commands.len(), 1, "only the new line produces a command");
    let command = &commands[0];
    assert_eq!(command.idx(0).and_then(Value::as_i64), Some(0), "Command.CREATE");
    assert_eq!(command.idx(1).and_then(Value::as_str), Some("line-1"), "the ref of the new id");
    let values = command.idx(2).and_then(Value::as_object).expect("create values");
    assert_eq!(values.get("name").and_then(Value::as_str), Some("C"));
    assert_eq!(values.get("id"), None, "the NewId is discarded from the diff");
}

#[tokio::test]
async fn test_diff_serializes_updated_and_removed_lines() {
    install_cache_web_read();
    let env = test_util::fixture_env();
    let line5 = test_line(&env, Some(5), None, "A").await;
    let line6 = test_line(&env, Some(6), None, "B").await;
    let record = test_record(&env, "Root", &[line5.clone(), line6.clone()]).await;
    let snapshot0 = RecordSnapshot::new(record.clone(), fields_spec(), true).await.unwrap();

    // line5 renamed, line6 removed from the relation
    line5.set("name", v!("A2")).await.unwrap();
    let line_ids_field = record.class().get_field("line_ids").expect("line_ids").clone();
    let new_ids = vec![line5.ids()[0].to_value()];
    record
        .env()
        .cache()
        .set(&record, &line_ids_field, Value::from_vec(new_ids), false)
        .await
        .unwrap();

    let snapshot1 = RecordSnapshot::new(record.clone(), fields_spec(), true).await.unwrap();
    let diff = snapshot1.diff(Some(&snapshot0), false).await.unwrap();

    let Some(Value::Array(commands)) = diff.get("line_ids") else {
        panic!("expected commands for line_ids, got {diff:?}");
    };
    assert_eq!(commands.len(), 2);
    // the removed line: Command.delete(6) on a one2many
    let removed = commands
        .iter()
        .find(|c| c.idx(0).and_then(Value::as_i64) == Some(2))
        .expect("remove command");
    assert_eq!(removed.idx(1).and_then(Value::as_i64), Some(6), "the origin id of the removed line");
    // the modified line: Command.update(5, {'name': 'A2'})
    let updated = commands
        .iter()
        .find(|c| c.idx(0).and_then(Value::as_i64) == Some(1))
        .expect("update command");
    assert_eq!(updated.idx(1).and_then(Value::as_i64), Some(5));
    let values = updated.idx(2).and_then(Value::as_object).expect("update values");
    assert_eq!(values.get("name").and_then(Value::as_str), Some("A2"));
}

#[tokio::test]
async fn test_diff_force_sends_everything() {
    install_cache_web_read();
    let env = test_util::fixture_env();
    // the origin record of the line (a real record: the LINK branch reads it
    // through web_read)
    let base_line = Records::new(env.clone(), env.registry().get_model("test.line").unwrap(), 5);
    test_util::seed_cache_value(&base_line, "name", v!("A")).await;
    let line5 = test_line(&env, Some(5), None, "A").await;
    let record = test_record(&env, "Root", &[line5]).await;
    let snapshot0 = RecordSnapshot::new(record.clone(), fields_spec(), true).await.unwrap();

    // with force=True (the first onchange call), every field is sent, even
    // the unchanged ones; the line with an origin takes the LINK branch
    // (Python `else: base_line = line_snapshot.record._origin`)
    let diff = snapshot0.diff(Some(&snapshot0), true).await.unwrap();
    assert_eq!(diff.get("name").and_then(Value::as_str), Some("Root"));
    let Some(Value::Array(commands)) = diff.get("line_ids") else {
        panic!("expected commands for line_ids, got {diff:?}");
    };
    assert_eq!(commands.len(), 1);
    assert_eq!(commands[0].idx(0).and_then(Value::as_i64), Some(4), "Command.LINK");
    assert_eq!(commands[0].idx(1).and_then(Value::as_i64), Some(5), "the origin id");
    let values = commands[0].idx(2).and_then(Value::as_object).expect("link data");
    assert_eq!(values.get("name").and_then(Value::as_str), Some("A"));
}

#[tokio::test]
async fn test_diff_against_no_other_sends_the_full_new_lines() {
    install_cache_web_read();
    let env = test_util::fixture_env();
    let new_line = test_line(&env, None, None, "C").await;
    let record = test_record(&env, "Root", &[new_line]).await;
    let snapshot = RecordSnapshot::new(record.clone(), fields_spec(), true).await.unwrap();

    // Python: `line_snapshot.diff({})` — a diff against an empty dict
    let diff = snapshot.diff(None, false).await.unwrap();
    assert_eq!(diff.get("name").and_then(Value::as_str), Some("Root"), "None != any value");
    let Some(Value::Array(commands)) = diff.get("line_ids") else {
        panic!("expected commands for line_ids, got {diff:?}");
    };
    assert_eq!(commands.len(), 1);
    assert_eq!(commands[0].idx(0).and_then(Value::as_i64), Some(0), "Command.CREATE");
    assert_eq!(commands[0].idx(1).and_then(Value::as_i64), Some(0), "no origin, no ref: 0");
}
