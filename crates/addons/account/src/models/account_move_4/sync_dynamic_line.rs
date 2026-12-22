//! Port of `odoo/addons/account/models/account_move.py` lines 3694-3823 (unit
//! account-mdl-account_move_4): the `_sync_dynamic_line` context manager
//! (payment terms, discount allocations, epd lines) and the `_sync_invoice`
//! context manager.

use std::collections::HashSet;
use std::future::Future;

use odoo::prelude::*;

use odoo_tools::misc::clean_context;

use odoo_orm::identifiers::Id;
use odoo_orm::method::Params;
use odoo_orm::records::{ContextReplace, Records};

use super::{container_records, ret_value, SyncContainer};

/// `_sync_dynamic_line`'s `existing()` (account_move.py:3695): the lines of
/// the container and their existing sync key — the Python dict keyed by line
/// recordsets becomes `(line_id, key)` pairs.
async fn existing_lines(
    recs: &Records,
    container: &SyncContainer,
    keys: super::sync_stack::DynamicLineKeys,
) -> OdooResult<Vec<(Id, Object)>> {
    let mut existing: Vec<(Id, Object)> = Vec::new();
    for line in container_records(container).recs("line_ids").await?.iter() {
        if keys.line_type == "epd" {
            // Keep keyless EPD lines in the sync map so they can be cleaned/rebuilt
            // when invoice lines/taxes are overwritten (e.g. PO auto-complete on OCR bills).
            let display_type = line.get("display_type").await?;
            if !display_type.py_eq(&v!("epd")) {
                continue;
            }
            // Python: `if line[existing_key_fname] or line.id`
            let key_value = line.get(keys.existing_key_fname).await?;
            let line_id = line.id()?;
            if !key_value.is_truthy() && !line_id.is_truthy() {
                continue;
            }
            // Python: `frozendict(line[existing_key_fname] or {'epd_line_id': line.id})`
            let key = if key_value.is_truthy() {
                key_value
                    .as_object()
                    .cloned()
                    .ok_or_else(|| OdooError::internal("an existing sync key must be a dict"))?
            } else {
                vals! {"epd_line_id": line_id.to_value()}
            };
            existing.push((line_id, key));
        } else {
            // Python: `if (line_value := line[existing_key_fname])`
            let key_value = line.get(keys.existing_key_fname).await?;
            if !key_value.is_truthy() {
                continue;
            }
            let key = key_value
                .as_object()
                .cloned()
                .ok_or_else(|| OdooError::internal("an existing sync key must be a dict"))?;
            existing.push((line.id()?, key));
        }
    }
    let _ = recs;
    Ok(existing)
}

/// `_sync_dynamic_line`'s `needed()` (account_move.py:3711): the needed
/// values of the container records, through
/// `_sync_dynamic_line_needed_values` (the registered method returns the
/// `(key, values)` pairs, parsed back here).
async fn needed_values(recs: &Records, container: &SyncContainer, keys: super::sync_stack::DynamicLineKeys)
    -> OdooResult<super::sync_stack::NeededValues>
{
    let mapped = container_records(container).mapped(keys.needed_vals_fname).await?;
    let needed = ret_value(
        recs.call("_sync_dynamic_line_needed_values", &[Value::from_vec(mapped)], &Object::new()).await?,
        "_sync_dynamic_line_needed_values",
    )?;
    let pairs = needed.as_slice().unwrap_or(&[]);
    let mut result = Vec::with_capacity(pairs.len());
    for pair in pairs {
        let parts = pair
            .as_slice()
            .filter(|parts| parts.len() == 2)
            .ok_or_else(|| OdooError::internal("_sync_dynamic_line_needed_values must return (key, values) pairs"))?;
        let key = parts[0]
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("a needed-values key must be a dict"))?;
        let values = parts[1]
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("needed values must be a dict"))?;
        result.push((key, values));
    }
    Ok(result)
}

/// Python dict equality on the needed-values maps: the same keys with the
/// same values (order-insensitive).
fn needed_values_eq(a: &super::sync_stack::NeededValues, b: &super::sync_stack::NeededValues) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().all(|(key, values)| {
        b.iter().any(|(other_key, other_values)| {
            keys_py_eq(key, other_key) && objects_py_eq(values, other_values)
        })
    })
}

/// `frozendict` equality: the same items, whatever the insertion order.
fn keys_py_eq(a: &Object, b: &Object) -> bool {
    a.len() == b.len()
        && a.iter().all(|(fname, value)| b.get(fname).map(|other| other.py_eq(value)).unwrap_or(false))
}

/// Python dict equality for the values dicts.
fn objects_py_eq(a: &Object, b: &Object) -> bool {
    keys_py_eq(a, b)
}

/// `_sync_dynamic_line`'s `filter_trivial(mapping)` (account_move.py:3722):
/// the entries whose key carries no `id`.
fn filter_trivial(mapping: &[(Id, Object)]) -> Vec<(Id, Object)> {
    mapping.iter().filter(|(_line_id, key)| !key.contains_key("id")).cloned().collect()
}

/// `_sync_dynamic_line(existing_key_fname, needed_vals_fname,
/// needed_dirty_fname, line_type, container)` (account_move.py:3694): the
/// context manager rebuilding the dynamic lines of one kind after the body.
pub(crate) async fn dynamic_line_impl<T, F>(
    recs: &Records,
    keys: super::sync_stack::DynamicLineKeys,
    container: &SyncContainer,
    body: F,
) -> OdooResult<T>
where
    F: Future<Output = OdooResult<T>>,
{
    // Python: `inv_existing_before = existing()`
    let inv_existing_before = existing_lines(recs, container, keys).await?;
    // Python: `needed_before = needed()`
    let needed_before = needed_values(recs, container, keys).await?;
    // Python: `dirty_recs_before, dirty_fname = dirty()` then
    // `dirty_recs_before[dirty_fname] = False`
    let _dirty_fname = {
        let (dirty_recs, dirty_fname) = dirty_recs(container, keys).await?;
        dirty_recs.set(dirty_fname, Value::Bool(false)).await?;
        dirty_fname
    };

    let result = body.await?;

    // Python: `dirty_recs_after, dirty_fname = dirty()`
    let (dirty_recs_after, _dirty_fname) = dirty_recs(container, keys).await?;
    if dirty_recs_after.is_empty() {
        // TODO improve filter
        return Ok(result);
    }
    let inv_existing_after = existing_lines(recs, container, keys).await?;
    let needed_after = needed_values(recs, container, keys).await?;

    // Filter out deleted lines from `needed_before` to not recompute lines if not necessary or wanted
    // Python: `line_ids = set(self.env['account.move.line'].browse(k['id'] for k in needed_before
    //            if 'id' in k).exists().ids)`
    let needed_before_line_ids: Vec<Id> = needed_before
        .iter()
        .filter_map(|(key, _values)| key.get("id"))
        .filter_map(|id| match id.as_i64() {
            Some(id) => Some(Id::Db(id)),
            None => odoo_orm::identifiers::NewId::from_value(id).map(Id::New),
        })
        .collect();
    let existing_line_ids: HashSet<Id> = recs
        .env()
        .model("account.move.line")
        .browse(needed_before_line_ids)
        .exists()
        .await?
        .ids()
        .iter()
        .cloned()
        .collect();
    // Python: `needed_before = {k: v for k, v in needed_before.items() if 'id' not in k or k['id'] in line_ids}`
    let needed_before: super::sync_stack::NeededValues = needed_before
        .into_iter()
        .filter(|(key, _values)| match key.get("id") {
            None => true,
            Some(id) => match id.as_i64() {
                Some(id) => existing_line_ids.contains(&Id::Db(id)),
                None => match odoo_orm::identifiers::NewId::from_value(id) {
                    Some(new_id) => existing_line_ids.contains(&Id::New(new_id)),
                    None => false,
                },
            },
        })
        .collect();

    // old key to new key for the same line
    // Python: `before2after = {before: inv_existing_after[bline] for bline, before in inv_existing_before.items()
    //            if bline in inv_existing_after}`
    let mut before2after: Vec<(Object, Object)> = Vec::new();
    for (bline_id, before_key) in &inv_existing_before {
        if let Some((_after_line_id, after_key)) = inv_existing_after.iter().find(|(line_id, _)| line_id == bline_id) {
            before2after.push((before_key.clone(), after_key.clone()));
        }
    }

    if needed_values_eq(&needed_after, &needed_before) {
        return Ok(result); // do not modify user input if nothing changed in the needs
    }
    if needed_before.is_empty()
        && !existing_maps_eq(&filter_trivial(&inv_existing_after), &filter_trivial(&inv_existing_before))
    {
        return Ok(result); // do not modify user input if already created manually
    }

    // Python: `existing_after = defaultdict(list)` — keyed by sync key, the
    // lines carrying it.
    let mut existing_after: Vec<(Object, Vec<Id>)> = Vec::new();
    for (line_id, key) in &inv_existing_after {
        match existing_after
            .iter_mut()
            .find(|(existing_key, _lines)| keys_py_eq(existing_key, key))
        {
            Some((_existing_key, lines)) => lines.push(line_id.clone()),
            None => existing_after.push((key.clone(), vec![line_id.clone()])),
        }
    }
    let key_needed = |needed: &super::sync_stack::NeededValues, key: &Object| -> bool {
        needed.iter().any(|(needed_key, _values)| keys_py_eq(needed_key, key))
    };

    let mut to_delete: Vec<Id> = Vec::new();
    // Python: `to_delete = [line.id for line, key in inv_existing_before.items()
    //            if key not in needed_after and key in existing_after and before2after[key] not in needed_after]`
    for (line_id, key) in &inv_existing_before {
        let before2after_key = before2after
            .iter()
            .find(|(before_key, _)| keys_py_eq(before_key, key))
            .map(|(_before, after)| after.clone());
        let key_in_existing_after = existing_after.iter().any(|(existing_key, _)| keys_py_eq(existing_key, key));
        let after_key_needed = before2after_key
            .as_ref()
            .map(|after_key| key_needed(&needed_after, after_key))
            .unwrap_or(false);
        if !key_needed(&needed_after, key) && key_in_existing_after && !after_key_needed {
            to_delete.push(line_id.clone());
        }
    }
    let to_delete_set: HashSet<Id> = to_delete.iter().cloned().collect();
    // Python: `to_delete.extend(line.id for line, key in inv_existing_after.items()
    //            if key not in needed_after and line.id not in to_delete_set)`
    for (line_id, key) in &inv_existing_after {
        if !key_needed(&needed_after, key) && !to_delete_set.contains(line_id) {
            to_delete.push(line_id.clone());
        }
    }
    // Python: `to_create = {key: values for key, values in needed_after.items() if key not in existing_after}`
    let mut to_create: Vec<(Object, Object)> = Vec::new();
    for (key, values) in &needed_after {
        let key_in_existing = existing_after.iter().any(|(existing_key, _)| keys_py_eq(existing_key, key));
        if !key_in_existing {
            to_create.push((key.clone(), values.clone()));
        }
    }
    // Python: `to_write = {line: values for key, values in needed_after.items() for line in existing_after[key]
    //            if any(... != values[fname] for fname in values)}`
    let mut to_write: Vec<(Id, Object)> = Vec::new();
    let line_model = recs.env().model("account.move.line");
    for (key, values) in &needed_after {
        let lines = existing_after
            .iter()
            .find(|(existing_key, _)| keys_py_eq(existing_key, key))
            .map(|(_key, lines)| lines.clone())
            .unwrap_or_default();
        for line_id in lines {
            let line = line_model.browse(vec![line_id.clone()]);
            let mut write_needed = false;
            for (fname, value) in values {
                let field = line_model.class().get_field(fname)?;
                let line_value = line.get(fname).await?;
                let converted = field.convert_to_write(&line_value, &line).await?;
                if !converted.py_eq(value) {
                    write_needed = true;
                    break;
                }
            }
            if write_needed {
                to_write.push((line_id.clone(), values.clone()));
            }
        }
    }

    while !to_create.is_empty() && !to_delete.is_empty() {
        // Python: `key, values = to_create.popitem()` — the last inserted entry
        let (key, values) = to_create.pop().expect("checked above");
        let line_id = to_delete.pop().expect("checked above");
        let mut vals = key.clone();
        for (fname, value) in &values {
            vals.insert(fname.clone(), value.clone());
        }
        vals.insert("display_type".to_string(), Value::from(keys.line_type));
        line_model.browse(vec![line_id]).write(vals).await?;
    }
    if !to_delete.is_empty() {
        line_model
            .browse(to_delete)
            .with_context(vals! {"dynamic_unlink": true})
            .unlink()
            .await?;
    }
    if !to_create.is_empty() {
        // Python: `self.env['account.move.line'].with_context(clean_context(self.env.context)).create([...])`
        let cleaned = clean_context(recs.env().context());
        let vals_list: Vec<Object> = to_create
            .into_iter()
            .map(|(key, values)| {
                let mut vals = key;
                for (fname, value) in &values {
                    vals.insert(fname.clone(), value.clone());
                }
                vals.insert("display_type".to_string(), Value::from(keys.line_type));
                vals
            })
            .collect();
        line_model.with_context(ContextReplace(cleaned)).create(vals_list).await?;
    }
    if !to_write.is_empty() {
        for (line_id, values) in to_write {
            line_model.browse(vec![line_id]).write(values).await?;
        }
    }
    Ok(result)
}

/// Python dict equality on the line → key maps (the
/// `filter_trivial(...) != filter_trivial(...)` comparison): the same
/// (line, key) pairs.
fn existing_maps_eq(a: &[(Id, Object)], b: &[(Id, Object)]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().all(|(line_id, key)| {
        b.iter().any(|(other_id, other_key)| line_id == other_id && keys_py_eq(key, other_key))
    })
}

/// `_sync_dynamic_line`'s `dirty()` (account_move.py:3714).
async fn dirty_recs(
    container: &SyncContainer,
    keys: super::sync_stack::DynamicLineKeys,
) -> OdooResult<(Records, &'static str)> {
    // Python: `*path, dirty_fname = needed_dirty_fname.split('.')`
    let mut path: Vec<&str> = keys.needed_dirty_fname.split('.').collect();
    let dirty_fname = path.pop().unwrap_or("");
    let records = container_records(container);
    let eligible_recs = if path.is_empty() {
        // Python: `mapped('')` returns the recordset itself
        records
    } else {
        records.mapped_recs(&path.join(".")).await?
    };
    let eligible_recs = if eligible_recs.model_name() == "account.move.line" {
        eligible_recs
            .filtered(|line| {
                Box::pin(async move {
                    let display_type = line.get("display_type").await?;
                    Ok(!display_type.py_eq(&v!("cogs")))
                })
            })
            .await?
    } else {
        eligible_recs
    };
    // Python: `dirty_recs = eligible_recs.filtered(dirty_fname)` — a truthy
    // filter on the dirty field.
    let dirty_recs = eligible_recs.filtered_field(dirty_fname).await?;
    Ok((dirty_recs, dirty_fname))
}

odoo_orm::method! {
    /// `_sync_dynamic_line(existing_key_fname, needed_vals_fname,
    /// needed_dirty_fname, line_type, container)` — `@contextmanager`
    /// (account_move.py:3694). The yield protocol has no representation in
    /// the `method!` calling convention; the ported logic is
    /// [`dynamic_line_impl`] (the in-unit callers use it).
    pub(crate) async fn _sync_dynamic_line(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = recs;
        let mut p = Params::new(args, kwargs);
        let _existing_key_fname: String = p.get("existing_key_fname", String::new())?;
        let _needed_vals_fname: String = p.get("needed_vals_fname", String::new())?;
        let _needed_dirty_fname: String = p.get("needed_dirty_fname", String::new())?;
        let _line_type: String = p.get("line_type", String::new())?;
        p.done()?;
        todo!(
            "TODO(port): account_move.py:3694 @contextmanager: the yield protocol has no representation in the method! calling convention; \
             the ported logic is sync_dynamic_line::dynamic_line_impl"
        )
    }
}

// ---------------------------------------------------------------------------
// `_sync_invoice` (account_move.py:3801).
// ---------------------------------------------------------------------------

/// `_sync_invoice(container)` (account_move.py:3801): the context manager
/// propagating a changed commercial partner to the invoice lines.
pub(crate) async fn invoice_sync_impl<T, F>(recs: &Records, container: &SyncContainer, body: F) -> OdooResult<T>
where
    F: Future<Output = OdooResult<T>>,
{
    // Python: `def existing(): return {move: {'commercial_partner_id': move.commercial_partner_id}
    //            for move in container['records'].filtered(lambda m: m.is_invoice(True))}`
    pub(crate) async fn existing(container: &SyncContainer) -> OdooResult<Vec<(Id, Option<Id>)>> {
        let mut existing: Vec<(Id, Option<Id>)> = Vec::new();
        let records = container_records(container);
        let invoices = records
            .filtered(|m| {
                Box::pin(async move {
                    let is_invoice = ret_value(m.call("is_invoice", &[Value::Bool(true)], &Object::new()).await?, "is_invoice")?;
                    Ok(is_invoice.is_truthy())
                })
            })
            .await?;
        for move_recs in invoices.iter() {
            let partner = move_recs.recs("commercial_partner_id").await?;
            existing.push((move_recs.id()?, partner.ids().first().cloned()));
        }
        Ok(existing)
    }

    let before = existing(container).await?;

    let result = body.await?;

    let after = existing(container).await?;

    // Python: `partner_id_to_update = defaultdict(set)` — the new partner id
    // to the line ids to update.
    let mut partner_id_to_update: Vec<(Id, Vec<Id>)> = Vec::new();
    for (move_id, partner_id) in &after {
        // Python: `changed(fname) = move not in before or before[move][fname] != after[move][fname]`
        let changed = match before.iter().find(|(before_id, _)| before_id == move_id) {
            None => true,
            Some((_, before_partner)) => before_partner != partner_id,
        };
        if changed {
            // Python: `partner_id_to_update[after[move]['commercial_partner_id']].update(move.line_ids.ids)`
            let Some(partner_id) = partner_id else { continue };
            let move_lines = recs
                .env()
                .model("account.move")
                .browse(vec![move_id.clone()])
                .recs("line_ids")
                .await?;
            let existing = partner_id_to_update.iter_mut().find(|(id, _lines)| *id == *partner_id);
            match existing {
                Some((_id, lines)) => lines.extend(move_lines.ids().iter().cloned()),
                None => partner_id_to_update.push((partner_id.clone(), move_lines.ids().iter().cloned().collect())),
            }
        }
    }

    let line_model = recs.env().model("account.move.line");
    for (partner_id, line_ids) in partner_id_to_update {
        // Python: `self.env['account.move.line'].browse(line_ids).partner_id = partner_id`
        line_model
            .browse(line_ids)
            .set("partner_id", partner_id.to_value())
            .await?;
    }
    Ok(result)
}

odoo_orm::method! {
    /// `_sync_invoice(container)` — `@contextmanager` (account_move.py:3801).
    /// The yield protocol has no representation in the `method!` calling
    /// convention; the ported logic is [`invoice_sync_impl`] (the in-unit
    /// callers use it).
    pub(crate) async fn _sync_invoice(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = recs;
        Params::new(args, kwargs).done()?;
        todo!(
            "TODO(port): account_move.py:3801 @contextmanager: the yield protocol has no representation in the method! calling convention; \
             the ported logic is sync_dynamic_line::invoice_sync_impl"
        )
    }
}
// ---------------------------------------------------------------------------
// Tests: the frozendict comparisons of `_sync_dynamic_line`
// (account_move.py:3747-3750) — Python dict equality is order-insensitive.
// ---------------------------------------------------------------------------
#[cfg(test)]
mod tests {
    use super::*;

    fn key(pairs: &[(&str, Value)]) -> Object {
        let mut object = Object::new();
        for (fname, value) in pairs {
            object.insert(fname.to_string(), value.clone());
        }
        object
    }

    #[test]
    fn test_keys_py_eq_is_order_insensitive() {
        let a = key(&[("move_id", Value::Int(1)), ("term_key", v!("2024/01"))]);
        let b = key(&[("term_key", v!("2024/01")), ("move_id", Value::Int(1))]);
        assert!(keys_py_eq(&a, &b));
        // a different value or an extra key breaks the equality
        let c = key(&[("move_id", Value::Int(2)), ("term_key", v!("2024/01"))]);
        assert!(!keys_py_eq(&a, &c));
        let d = key(&[("move_id", Value::Int(1)), ("term_key", v!("2024/01")), ("extra", Value::Int(2))]);
        assert!(!keys_py_eq(&a, &d));
    }

    #[test]
    fn test_existing_maps_eq_and_filter_trivial() {
        // Python: `filter_trivial(mapping)` keeps the entries whose key has no
        // 'id', and the two maps compare as dicts keyed by the lines
        let with_id = (Id::Db(1), key(&[("id", Value::Int(1))]));
        let plain = (Id::Db(2), key(&[("term_key", v!("T1"))]));
        let mapping = vec![with_id.clone(), plain.clone()];
        assert_eq!(filter_trivial(&mapping).len(), 1);
        assert_eq!(filter_trivial(&mapping)[0].0, plain.0);
        assert!(existing_maps_eq(&mapping, &mapping));
        assert!(!existing_maps_eq(&mapping, &vec![plain.clone()]));
    }
}
