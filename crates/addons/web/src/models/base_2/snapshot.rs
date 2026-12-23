//! Port of `RecordSnapshot` (`odoo/addons/web/models/models.py:2526-2634`,
//! unit web-base-2): a dict with the values of a record, following a prefix
//! tree, used by `onchange` to compute the values that changed.
//!
//! Python's `RecordSnapshot` subclasses `dict` and carries `record` and
//! `fields_spec` in `__slots__`; the port keeps the same three parts in a
//! struct, with the dict entries in [`RecordSnapshot::values`]. The values
//! are compared with Python equality (`py_eq`), like `dict.__eq__` does.
//!
//! The port has no `indexmap` dependency: Python's dicts (insertion
//! ordered) become ordered `Vec<(key, value)>` pairs with linear lookups
//! ([`entries_get`], [`entries_upsert`]).
//!
//! `diff()` reads the simple fields through `web_read()` (unit web-base-1):
//! the call goes through a resolver parameter ([`WebReadFn`]) so the pure
//! command/serialization logic stays unit-testable — the production resolver
//! is the dynamic `record.call("web_read", ...)`, the tests install a
//! cache-reading stub through [`set_web_read_resolver`].

use std::collections::HashSet;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::fields::FieldType;
use odoo_orm::identifiers::Id;
use odoo_orm::prelude::*;

/// The value of one field of a snapshot: the record value for a simple
/// field, the (ordered) dict of line snapshots for an x2many field.
#[derive(Debug, Clone)]
pub(crate) enum SnapshotValue {
    /// `self[field_name] = self.record[field_name]`.
    Simple(Value),
    /// `self[field_name] = {line.id: RecordSnapshot(line, sub_fields_spec)
    /// for line in lines}` — the insertion-ordered dict of the lines.
    X2many(Vec<(Id, RecordSnapshot)>),
}

impl SnapshotValue {
    /// Python `dict.__eq__` / `==` on the snapshot values: same keys (as a
    /// set) and equal values, recursively.
    pub(crate) fn py_eq(&self, other: &SnapshotValue) -> bool {
        match (self, other) {
            (SnapshotValue::Simple(a), SnapshotValue::Simple(b)) => a.py_eq(b),
            (SnapshotValue::X2many(a), SnapshotValue::X2many(b)) => {
                if a.len() != b.len() {
                    return false;
                }
                a.iter().all(|(id, snapshot)| match entries_get(b, id) {
                    Some(other) => snapshot.py_eq(other),
                    None => false,
                })
            }
            _ => false,
        }
    }
}

/// `dict.get(key)` on an ordered entry list.
pub(crate) fn entries_get<'a, K: PartialEq, V>(entries: &'a [(K, V)], key: &K) -> Option<&'a V> {
    entries.iter().find(|(entry_key, _)| entry_key == key).map(|(_, value)| value)
}

/// `dict[key] = value` on an ordered entry list (replaces in place, or
/// appends like a fresh dict key).
pub(crate) fn entries_upsert<K: PartialEq, V>(entries: &mut Vec<(K, V)>, key: K, value: V) {
    if let Some(entry) = entries.iter_mut().find(|(entry_key, _)| *entry_key == key) {
        entry.1 = value;
    } else {
        entries.push((key, value));
    }
}

/// The `web_read` resolver of [`RecordSnapshot::diff`] (see
/// [`set_web_read_resolver`]).
pub(crate) type SharedWebRead = Arc<dyn Fn(&Records, &Object) -> BoxedWebRead + Send + Sync>;
/// The future a resolver returns: the `web_read` dict of a singleton
/// record (Python takes the first element of the list).
pub(crate) type BoxedWebRead = Pin<Box<dyn Future<Output = OdooResult<Object>> + Send + 'static>>;
/// The resolver parameter of [`RecordSnapshot::diff_impl`].
pub(crate) type WebReadFn<'a> = &'a (dyn Fn(&Records, &Object) -> BoxedWebRead + Send + Sync);

/// The installed `web_read` resolver: the production one is a `todo!` until
/// unit web-base-1 lands (the integrator then replaces it with a dynamic
/// `record.call("web_read", ...)`); the tests install a cache-reading stub
/// through [`set_web_read_resolver`].
static WEB_READ_RESOLVER: std::sync::OnceLock<SharedWebRead> = std::sync::OnceLock::new();

/// Install the `web_read` resolver (test-only seam; the first installation
/// wins, like a fixture).
#[cfg(test)]
pub(crate) fn set_web_read_resolver(resolver: SharedWebRead) {
    let _ = WEB_READ_RESOLVER.set(resolver);
}

/// The `web_read` resolver of `diff`.
pub(crate) fn web_read_resolver() -> SharedWebRead {
    WEB_READ_RESOLVER
        .get_or_init(|| {
            // Python: `[result] = self.record.web_read(simple_fields_spec)` —
            // the production resolver calls `web_read` through the method chain
            // (unit web-base-1) and takes the first row.
            Arc::new(|record: &Records, spec: &Object| {
                let record = record.clone();
                let spec = spec.clone();
                Box::pin(async move {
                    let ret = record
                        .call("web_read", &[Value::Object(spec)], &Object::new())
                        .await?;
                    let rows = match ret {
                        Ret::Value(Value::Array(rows)) => rows,
                        _ => {
                            return Err(OdooError::internal(
                                "web_read() did not return a list of dicts",
                            ))
                        }
                    };
                    let Some(row) = rows.into_iter().next() else {
                        return Err(OdooError::internal("web_read() returned no row for the snapshot"));
                    };
                    row.as_object()
                        .cloned()
                        .ok_or_else(|| OdooError::internal("web_read() returned a non-dict row"))
                }) as BoxedWebRead
            })
        })
        .clone()
}

/// A dict with the values of a record, following a prefix tree
/// (`RecordSnapshot(dict)`, `__slots__ = ['record', 'fields_spec']`).
#[derive(Debug, Clone)]
pub(crate) struct RecordSnapshot {
    /// The record the snapshot is taken of (`self.record`; put in the object
    /// to include it when comparing snapshots).
    record: Records,
    /// The specification the values are read with (`self.fields_spec`).
    fields_spec: Object,
    /// The dict entries (`self[field_name]`), in insertion order.
    values: Vec<(String, SnapshotValue)>,
}

impl RecordSnapshot {
    /// `RecordSnapshot(record, fields_spec, fetch=True)`.
    pub(crate) async fn new(record: Records, fields_spec: Object, fetch: bool) -> OdooResult<RecordSnapshot> {
        let mut snapshot = RecordSnapshot { record, fields_spec, values: Vec::new() };
        if fetch {
            let names: Vec<String> = snapshot.fields_spec.keys().cloned().collect();
            for name in names {
                snapshot.fetch(&name).await?;
            }
        }
        Ok(snapshot)
    }

    /// `fetch(field_name)`: set the value of field ``name`` from the
    /// record's value.
    pub(crate) async fn fetch(&mut self, field_name: &str) -> OdooResult<()> {
        let field = self.record.class().get_field(field_name)?.clone();
        if field.ty == FieldType::One2many || field.ty == FieldType::Many2many {
            // x2many fields are serialized as a dict of line snapshots
            let mut lines = self.record.recs(field_name).await?;
            if let Some(context) = self
                .fields_spec
                .get(field_name)
                .and_then(|spec| spec.get("context"))
                .and_then(Value::as_object)
                .cloned()
            {
                lines = lines.with_context(context);
            }
            let sub_fields_spec = self
                .fields_spec
                .get(field_name)
                .and_then(|spec| spec.get("fields"))
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            let mut line_map: Vec<(Id, RecordSnapshot)> = Vec::new();
            for line in lines.iter() {
                let line_id = line.id()?;
                // boxing: new() -> fetch() -> new() recurses on the lines
                let line_snapshot =
                    Box::pin(RecordSnapshot::new(line, sub_fields_spec.clone(), true)).await?;
                entries_upsert(&mut line_map, line_id, line_snapshot);
            }
            entries_upsert(&mut self.values, field_name.to_string(), SnapshotValue::X2many(line_map));
        } else {
            let value = self.record.get(field_name).await?;
            entries_upsert(&mut self.values, field_name.to_string(), SnapshotValue::Simple(value));
        }
        Ok(())
    }

    /// `__eq__`: `self.record == other.record and super().__eq__(other)`.
    pub(crate) fn py_eq(&self, other: &RecordSnapshot) -> bool {
        if self.record != other.record {
            return false;
        }
        if self.values.len() != other.values.len() {
            return false;
        }
        self.values.iter().all(|(name, value)| match entries_get(&other.values, name) {
            Some(other_value) => value.py_eq(other_value),
            None => false,
        })
    }

    /// `has_changed(field_name)`: whether a field on the record has changed.
    pub(crate) async fn has_changed(&self, field_name: &str) -> OdooResult<bool> {
        let Some(snapshot_value) = entries_get(&self.values, &field_name.to_string()) else {
            return Ok(true);
        };
        let field = self.record.class().get_field(field_name)?;
        if field.ty != FieldType::One2many && field.ty != FieldType::Many2many {
            let current = self.record.get(field_name).await?;
            return Ok(!snapshot_value.py_eq(&SnapshotValue::Simple(current)));
        }
        let SnapshotValue::X2many(lines) = snapshot_value else {
            return Ok(true);
        };
        // the line ids must be the same (as sets, like Python's
        // `self[field_name].keys() != set(self.record[field_name]._ids)`)
        let current_value = self.record.get(field_name).await?;
        let current_ids: Vec<Id> = match &current_value {
            Value::Array(items) | Value::Tuple(items) => {
                items.iter().map(Id::from_value).collect::<OdooResult<Vec<_>>>()?
            }
            value if value.is_truthy() => vec![Id::from_value(value)?],
            _ => Vec::new(),
        };
        let snapshot_ids: HashSet<&Id> = lines.iter().map(|(id, _)| id).collect();
        let record_ids: HashSet<&Id> = current_ids.iter().collect();
        if snapshot_ids != record_ids {
            return Ok(true);
        }
        // ... or any line snapshot must have a changed subfield
        let sub_fields_spec = self
            .fields_spec
            .get(field_name)
            .and_then(|spec| spec.get("fields"))
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        for (_, line_snapshot) in lines {
            for subname in sub_fields_spec.keys() {
                // boxing: has_changed() recurses on the line snapshots
                if Box::pin(line_snapshot.has_changed(subname)).await? {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// `diff(other, force=False)`: the values in ``self`` that differ from
    /// ``other``. The production entry point: the simple fields are read
    /// through `web_read` (unit web-base-1).
    pub(crate) async fn diff(&self, other: Option<&RecordSnapshot>, force: bool) -> OdooResult<Object> {
        let resolver = web_read_resolver();
        self.diff_impl(other, force, &*resolver).await
    }

    /// The body of `diff`, taking the `web_read` resolver as a parameter.
    pub(crate) async fn diff_impl(
        &self,
        other: Option<&RecordSnapshot>,
        force: bool,
        web_read: WebReadFn<'_>,
    ) -> OdooResult<Object> {
        // determine fields to return
        let mut simple_fields_spec = Object::new();
        let mut x2many_fields_spec = Object::new();
        for (field_name, field_spec) in &self.fields_spec {
            if field_name == "id" {
                continue;
            }
            if !force && self.value_matches_other(field_name, other) {
                continue;
            }
            let field = self.record.class().get_field(field_name)?;
            if field.ty == FieldType::One2many || field.ty == FieldType::Many2many {
                x2many_fields_spec.insert(field_name.clone(), field_spec.clone());
            } else {
                simple_fields_spec.insert(field_name.clone(), field_spec.clone());
            }
        }

        // use web_read() for simple fields
        let mut result = web_read(&self.record, &simple_fields_spec).await?;

        // discard the NewId from the dict
        result.shift_remove("id");

        // for x2many fields: serialize value as commands
        let field_names: Vec<String> = x2many_fields_spec.keys().cloned().collect();
        for field_name in field_names {
            let field_spec = x2many_fields_spec
                .get(&field_name)
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            let commands = self.diff_x2many(other, force, &field_name, &field_spec, web_read).await?;
            if !commands.is_empty() {
                result.insert(field_name, Value::from_vec(commands));
            }
        }

        Ok(result)
    }

    /// `other.get(field_name) == self[field_name]` (models.py:2575): a field
    /// missing from ``other`` reads as `None` (Python `dict.get`).
    fn value_matches_other(&self, field_name: &str, other: Option<&RecordSnapshot>) -> bool {
        let Some(self_value) = entries_get(&self.values, &field_name.to_string()) else {
            // Python: `self[field_name]` raises KeyError; both snapshots are
            // built over the same fields_spec, so this cannot happen
            return false;
        };
        match other.and_then(|other| entries_get(&other.values, &field_name.to_string())) {
            Some(other_value) => self_value.py_eq(other_value),
            // None == value is only True for a None value
            None => self_value.py_eq(&SnapshotValue::Simple(Value::Null)),
        }
    }

    /// The x2many part of `diff` (models.py:2590-2632): serialize the value
    /// of ``field_name`` as commands.
    async fn diff_x2many(
        &self,
        other: Option<&RecordSnapshot>,
        force: bool,
        field_name: &str,
        field_spec: &Object,
        web_read: WebReadFn<'_>,
    ) -> OdooResult<Vec<Value>> {
        let mut commands: Vec<Value> = Vec::new();

        let empty: Vec<(Id, RecordSnapshot)> = Vec::new();
        let self_value = match entries_get(&self.values, &field_name.to_string()) {
            Some(SnapshotValue::X2many(lines)) => lines.clone(),
            _ => empty,
        };
        // other_value = {} if force else other.get(field_name) or {}
        let mut other_value: Vec<(Id, RecordSnapshot)> = match (force, other) {
            (true, _) | (false, None) => Vec::new(),
            (false, Some(other)) => match entries_get(&other.values, &field_name.to_string()) {
                Some(SnapshotValue::X2many(lines)) => lines.clone(),
                _ => Vec::new(),
            },
        };
        if other_value.iter().any(|(id, _)| id.is_truthy()) {
            // other may be a snapshot for a real record, adapt its x2many ids
            // (`{NewId(id_): snap for id_, snap in other_value.items()}`)
            other_value = other_value
                .into_iter()
                .map(|(id, snapshot)| {
                    let id = match id {
                        Id::Db(db) => Id::New(NewId::with_origin(db)),
                        id => id,
                    };
                    (id, snapshot)
                })
                .collect();
        }
        // the payload equality of Python's `NewId.__eq__` (origin/origin or
        // ref/ref), which dict lookups rely on
        let payload_eq = |a: &Id, b: &Id| -> bool {
            match (a, b) {
                (Id::Db(a), Id::Db(b)) => a == b,
                (Id::New(a), Id::New(b)) => {
                    let origins_match =
                        matches!((a.origin(), b.origin()), (Some(x), Some(y)) if x != 0 && y != 0 && x == y);
                    let refs_match = matches!((a.ref_(), b.ref_()), (Some(x), Some(y)) if x == y);
                    origins_match || refs_match
                }
                _ => false,
            }
        };

        // commands for removed lines
        let field = self.record.class().get_field(field_name)?;
        let remove_code = if field.ty == FieldType::One2many {
            Command::Delete
        } else {
            Command::Unlink
        };
        for (id, _) in &other_value {
            let in_self = self_value.iter().any(|(self_id, _)| payload_eq(self_id, id));
            if !in_self {
                commands.push(Value::Tuple(vec![
                    Value::Int(remove_code.code()),
                    command_value_id(id),
                    Value::Int(0),
                ]));
            }
        }

        // commands for modified or extra lines
        for (id, line_snapshot) in &self_value {
            let other_line = if force {
                None
            } else {
                other_value
                    .iter()
                    .find(|(other_id, _)| payload_eq(id, other_id))
                    .map(|(_, snapshot)| snapshot)
            };
            match other_line {
                // existing line: check diff and send update
                Some(other_line) => {
                    let line_diff =
                        Box::pin(line_snapshot.diff_impl(Some(other_line), false, web_read)).await?;
                    if !line_diff.is_empty() {
                        commands.push(Value::Tuple(vec![
                            Value::Int(Command::Update.code()),
                            command_value_id(id),
                            Value::Object(line_diff),
                        ]));
                    }
                }
                // new line: send diff from scratch (Python `elif not
                // id_.origin`: no origin, or a falsy one)
                None if !id.origin().is_some_and(|origin| origin != 0) => {
                    let line_diff = Box::pin(line_snapshot.diff_impl(None, false, web_read)).await?;
                    commands.push(Value::Tuple(vec![
                        Value::Int(Command::Create.code()),
                        command_value_id(id),
                        Value::Object(line_diff),
                    ]));
                }
                None => {
                    // link line: send data to client
                    let base_line = self.origin_record(&line_snapshot.record);
                    let sub_fields_spec =
                        field_spec.get("fields").and_then(Value::as_object).cloned().unwrap_or_default();
                    let base_data = web_read(&base_line, &sub_fields_spec).await?;
                    let base_line_id =
                        base_line.ids().first().and_then(Id::as_i64).map(Value::Int).unwrap_or(Value::Null);
                    commands.push(Value::Tuple(vec![
                        Value::Int(Command::Link.code()),
                        base_line_id,
                        Value::Object(base_data),
                    ]));

                    // check diff and send update
                    let base_snapshot = RecordSnapshot::new(base_line.clone(), sub_fields_spec, true).await?;
                    let line_diff =
                        Box::pin(line_snapshot.diff_impl(Some(&base_snapshot), false, web_read)).await?;
                    if !line_diff.is_empty() {
                        let origin = id.origin().filter(|origin| *origin != 0).unwrap_or_default();
                        commands.push(Value::Tuple(vec![
                            Value::Int(Command::Update.code()),
                            Value::Int(origin),
                            Value::Object(line_diff),
                        ]));
                    }
                }
            }
        }

        Ok(commands)
    }

    /// `line_snapshot.record._origin`: the record this new record originates
    /// from (an empty recordset for a bare new id, like Python's falsy
    /// `_origin`).
    fn origin_record(&self, record: &Records) -> Records {
        match record.ids().first().and_then(Id::origin) {
            Some(origin) if origin != 0 => record.env().model(record.model_name()).browse(vec![Id::Db(origin)]),
            _ => record.env().model(record.model_name()).browse(()),
        }
    }
}

/// `id_.origin or id_.ref or 0` — the id a command carries for a line (the
/// second element may be the arbitrary string `ref` of a new id).
fn command_value_id(id: &Id) -> Value {
    match id {
        Id::Db(db) => Value::Int(*db),
        Id::New(new_id) => new_id
            .origin()
            .filter(|origin| *origin != 0)
            .map(Value::Int)
            .or_else(|| new_id.ref_().map(Value::from))
            .unwrap_or(Value::Int(0)),
    }
}

#[cfg(test)]
#[path = "snapshot/tests.rs"]
mod tests;
