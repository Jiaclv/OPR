//! Port of `odoo/addons/account/models/account_move.py` lines 3950-4166 (unit
//! account-mdl-account_move_4): the review-state access checks, the values
//! sanitization, the stolen-move/protected-values helpers and the `create` /
//! `write` overrides of `AccountMove`.
//!
//! Both overrides enter context managers on their main path:
//! `create` and `write` wrap their body in `_check_balanced`
//! (account_move.py:2969, unit account-mdl-account_move_3) and — inside it —
//! in `_sync_dynamic_lines` (ported in `sync_stack.rs`). The `@contextmanager`
//! protocol cannot cross the dynamic call boundary yet, so the with-blocks
//! are `todo!()`s and the rest of the bodies stays unreachable-but-compiled
//! until the integrator wires the context managers (`#[allow(unreachable_code)]`).

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use odoo::prelude::*;

use regex::Regex;

use odoo_orm::fields::FieldDef;
use odoo_orm::identifiers::Id;
use odoo_orm::method::{MethodCtx, Params, Ret};
use odoo_orm::records::Records;

use super::{
    field_description_string, m2o_id_of, rec_ids_value_of, ret_records, ret_value, set_container_records,
    SyncContainer,
};

// ---------------------------------------------------------------------------
// Review state access (account_move.py:3950).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_get_review_state_access_groups()` (account_move.py:3950): return a
    /// tuple (is_user_able_to_review, is_user_able_to_supervise) for the
    /// current user.
    pub(crate) async fn _get_review_state_access_groups(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let is_supervise = ret_value(
            recs.env().user().call("has_group", &[v!("account.group_account_manager")], &Object::new()).await?,
            "res.users.has_group",
        )?;
        let is_review = ret_value(
            recs.env().user().call("has_group", &[v!("account.group_account_user")], &Object::new()).await?,
            "res.users.has_group",
        )?;
        let is_user_able_to_supervise = is_supervise.is_truthy();
        let is_user_able_to_review = is_review.is_truthy() || is_user_able_to_supervise;
        Ok(Ret::Value(Value::Tuple(vec![
            Value::from(is_user_able_to_review),
            Value::from(is_user_able_to_supervise),
        ])))
    }
}

odoo_orm::method! {
    /// `_check_review_state_access(review_state)` (account_move.py:3956):
    /// raise an AccessError if the current user cannot modify a record with
    /// the given review_state.
    ///
    /// - 'supervised': requires account.group_account_manager
    /// - 'reviewed', 'no_review' or falsy: requires account.group_account_user
    ///   or account.group_account_manager
    /// - 'todo', 'anomaly': no restriction
    pub(crate) async fn _check_review_state_access(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let review_state: Value = p.get("review_state", Value::Bool(false))?;
        p.done()?;
        // Since self might be empty, we fallback on the company
        // Python: `if self.env.su or not all(self.mapped('set_to_review_documents'))
        //           or not self.env.company.set_to_review_documents: return`
        let all_set_to_review = recs
            .mapped("set_to_review_documents")
            .await?
            .iter()
            .all(Value::is_truthy);
        let company_set_to_review = recs.env().company().await?.get("set_to_review_documents").await?.is_truthy();
        if recs.env().su() || !all_set_to_review || !company_set_to_review {
            return Ok(Ret::None);
        }
        let groups = ret_value(
            recs.call("_get_review_state_access_groups", &[], &Object::new()).await?,
            "_get_review_state_access_groups",
        )?;
        let is_user_able_to_review = groups.idx(0).map(Value::is_truthy).unwrap_or(false);
        let is_user_able_to_supervise = groups.idx(1).map(Value::is_truthy).unwrap_or(false);
        let review_state_str = review_state.to_string();
        if review_state_str == "supervised" && !is_user_able_to_supervise {
            return Err(OdooError::access(
                "This entry has already been supervised. You need the accounting manager role to change it.",
            ));
        }
        if review_state_str == "reviewed" && !is_user_able_to_review {
            return Err(OdooError::access(
                "This entry has been reviewed by accountants, only them can edit it now.",
            ));
        }
        // Python: `(review_state == 'no_review' or not review_state)`
        if (review_state_str == "no_review" || !review_state.is_truthy()) && !is_user_able_to_review {
            return Err(OdooError::access("You don't have the access rights to perform this action."));
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_check_user_access(vals_list)` (account_move.py:3974).
    pub(crate) async fn _check_user_access(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list: Value = p.get("vals_list", Value::Bool(false))?;
        p.done()?;
        for vals in vals_list.as_slice().unwrap_or(&[]) {
            let Some(vals) = vals.as_object() else { continue };
            if let Some(review_state) = vals.get("review_state") {
                recs.call("_check_review_state_access", &[review_state.clone()], &Object::new()).await?;
            }
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// `_sanitize_vals` (account_move.py:3979).
// ---------------------------------------------------------------------------

/// `_sanitize_vals(vals)` (account_move.py:3979): merge the
/// `invoice_line_ids` commands into `line_ids`. The Python mutates the dict
/// in place; the port takes the mutable `Object` (a dynamic call cannot
/// carry the mutation back, the registered method returns the dict).
pub(crate) async fn sanitize_vals_impl(recs: &Records, vals: &mut Object) -> OdooResult<()> {
    let invoice_line_ids_truthy = vals.get("invoice_line_ids").map(Value::is_truthy).unwrap_or(false);
    let line_ids_truthy = vals.get("line_ids").map(Value::is_truthy).unwrap_or(false);
    if !(invoice_line_ids_truthy && line_ids_truthy) {
        return Ok(());
    }
    // values can sometimes be in only one of the two fields, sometimes in
    // both fields, sometimes one field can be explicitely empty while the other
    // one is not, sometimes not...
    // Python: `update_vals = {line_id: line_vals[0] for command, line_id, *line_vals in vals['invoice_line_ids']
    //            if command == Command.UPDATE}`
    let invoice_line_ids = vals
        .get("invoice_line_ids")
        .and_then(Value::as_slice)
        .map(<[Value]>::to_vec)
        .ok_or_else(|| OdooError::internal("KeyError: 'invoice_line_ids'"))?;
    let mut update_vals: Vec<(Value, Object)> = Vec::new();
    for command in &invoice_line_ids {
        let parts = command
            .as_slice()
            .filter(|parts| !parts.is_empty())
            .ok_or_else(|| OdooError::internal("invoice_line_ids entries must be command tuples"))?;
        if parts[0].as_i64() == Some(Command::Update.code()) {
            let line_id = parts.get(1).cloned().unwrap_or(Value::Bool(false));
            let line_vals = parts
                .get(2)
                .and_then(Value::as_object)
                .cloned()
                .ok_or_else(|| OdooError::internal("an UPDATE command must carry a dict of values"))?;
            update_vals.push((line_id, line_vals));
        }
    }
    // Python: `for command, line_id, *line_vals in vals['line_ids']:
    //            if command == Command.UPDATE and line_id in update_vals:
    //                line_vals[0].update(update_vals.pop(line_id))`
    let line_ids_value = vals
        .get_mut("line_ids")
        .ok_or_else(|| OdooError::internal("KeyError: 'line_ids'"))?;
    if let Some(line_ids) = line_ids_value.as_array_mut() {
        for command in line_ids.iter_mut() {
            let is_update = command
                .as_slice()
                .and_then(|parts| parts.first())
                .and_then(Value::as_i64)
                == Some(Command::Update.code());
            if !is_update {
                continue;
            }
            let parts = command
                .as_slice()
                .filter(|parts| parts.len() >= 2)
                .ok_or_else(|| OdooError::internal("line_ids entries must be command tuples"))?;
            let line_id = parts[1].clone();
            let merged = update_vals.iter().position(|(update_id, _)| update_id.py_eq(&line_id));
            if let Some(index) = merged {
                let (_update_id, update_line_vals) = update_vals.swap_remove(index);
                // Python: `line_vals[0].update(...)` — the dict of the command
                // is merged in place.
                let line_vals = command
                    .as_array_mut()
                    .and_then(|parts| parts.get_mut(2))
                    .ok_or_else(|| OdooError::internal("an UPDATE command must carry a dict of values"))?;
                if let Some(line_vals_object) = line_vals.as_object_mut() {
                    for (fname, value) in update_line_vals {
                        line_vals_object.insert(fname.clone(), value.clone());
                    }
                }
            }
        }
    }
    // Python: `for line_id, line_vals in update_vals.items(): vals['line_ids'] += [Command.update(line_id, line_vals)]`
    let line_ids_value = vals
        .get_mut("line_ids")
        .ok_or_else(|| OdooError::internal("KeyError: 'line_ids'"))?;
    for (line_id, line_vals) in &update_vals {
        line_ids_value.push(Value::Tuple(vec![
            Value::Int(Command::Update.code()),
            line_id.clone(),
            Value::Object(line_vals.clone()),
        ]));
    }
    // Python: `for command, line_id, *line_vals in vals['invoice_line_ids']:
    //            assert command not in (Command.SET, Command.CLEAR)
    //            if [command, line_id, *line_vals] not in vals['line_ids']:
    //                vals['line_ids'] += [(command, line_id, *line_vals)]`
    let line_ids = vals
        .get("line_ids")
        .and_then(Value::as_slice)
        .map(<[Value]>::to_vec)
        .ok_or_else(|| OdooError::internal("KeyError: 'line_ids'"))?;
    for command in &invoice_line_ids {
        let parts = command
            .as_slice()
            .filter(|parts| !parts.is_empty())
            .ok_or_else(|| OdooError::internal("invoice_line_ids entries must be command tuples"))?;
        let command_code = parts[0].as_i64().unwrap_or(-1);
        if command_code == Command::Set.code() || command_code == Command::Clear.code() {
            return Err(OdooError::internal(
                "assertion failed: command not in (Command.SET, Command.CLEAR)",
            ));
        }
        let contained = line_ids
            .iter()
            .any(|line_command| line_command.as_slice().map(|entry| entry == parts).unwrap_or(false));
        if !contained {
            let line_ids_value = vals
                .get_mut("line_ids")
                .ok_or_else(|| OdooError::internal("KeyError: 'line_ids'"))?;
            line_ids_value.push(command.clone());
        }
    }
    // Python: `del vals['invoice_line_ids']`
    vals.shift_remove("invoice_line_ids");
    let _ = recs;
    Ok(())
}

odoo_orm::method! {
    /// `_sanitize_vals(vals)` (account_move.py:3979). The Python mutates the
    /// dict in place and returns it; the port takes and returns the dict (a
    /// dynamic caller adopts the returned value, the in-unit callers mutate
    /// through [`sanitize_vals_impl`]).
    pub(crate) async fn _sanitize_vals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_value: Value = p.get("vals", Value::Bool(false))?;
        p.done()?;
        let mut vals = Object::from_value(&vals_value)?;
        sanitize_vals_impl(recs, &mut vals).await?;
        Ok(Ret::Value(Value::Object(vals)))
    }
}

// ---------------------------------------------------------------------------
// `_stolen_move` (account_move.py:4001).
// ---------------------------------------------------------------------------

/// `_stolen_move(vals)` (account_move.py:4001): the ids of the moves the
/// commands of ``vals`` would steal lines from. The Python generator is
/// collected into a list here; the callers deduplicate it like Python's
/// `set(...)` (in first-occurrence order, where Python's set order is
/// arbitrary).
pub(crate) async fn stolen_move_impl(recs: &Records, vals: &Object) -> OdooResult<Vec<Id>> {
    let line_model = recs.env().model("account.move.line");
    let mut stolen: Vec<Id> = Vec::new();
    let empty_commands: Vec<Value> = Vec::new();
    let line_ids_commands = vals.get("line_ids").and_then(Value::as_slice).unwrap_or(&empty_commands);
    let invoice_line_ids_commands = vals
        .get("invoice_line_ids")
        .and_then(Value::as_slice)
        .unwrap_or(&empty_commands);
    for command in line_ids_commands.iter().chain(invoice_line_ids_commands) {
        let parts = command
            .as_slice()
            .filter(|parts| !parts.is_empty())
            .ok_or_else(|| OdooError::internal("line command entries must be command tuples"))?;
        let command_code = parts[0].as_i64().unwrap_or(-1);
        if command_code == Command::Link.code() {
            // Python: `yield self.env['account.move.line'].browse(command[1]).move_id.id`
            let line_id = parts
                .get(1)
                .and_then(Value::as_i64)
                .map(Id::Db);
            if let Some(line_id) = line_id {
                let move_recs = line_model.browse(vec![line_id]).recs("move_id").await?;
                if let Some(id) = move_recs.ids().first() {
                    stolen.push(id.clone());
                }
            }
        }
        if command_code == Command::Set.code() {
            // Python: `yield from self.env['account.move.line'].browse(command[2]).move_id.ids`
            let line_ids = parts
                .get(2)
                .map(super::ids_of_value)
                .unwrap_or_default();
            let moves = line_model.browse(line_ids).recs("move_id").await?;
            stolen.extend(moves.ids().iter().cloned());
        }
    }
    Ok(stolen)
}

odoo_orm::method! {
    /// `_stolen_move(vals)` (account_move.py:4001): the ids of the moves
    /// lines would be stolen from, as a list (Python yields a generator).
    pub(crate) async fn _stolen_move(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_value: Value = p.get("vals", Value::Bool(false))?;
        p.done()?;
        let vals = Object::from_value(&vals_value)?;
        let stolen = stolen_move_impl(recs, &vals).await?;
        Ok(Ret::Value(Value::from_vec(
            stolen.iter().map(Id::to_value),
        )))
    }
}

// ---------------------------------------------------------------------------
// `_get_protected_vals` (account_move.py:4008).
// ---------------------------------------------------------------------------

/// `_get_protected_vals(vals, records)` (account_move.py:4008): the
/// `(protected fields, records)` pairs for `env.protecting()`.
pub(crate) async fn get_protected_vals_impl(
    recs: &Records,
    vals: &Object,
    records: &Records,
) -> OdooResult<Vec<(Vec<FieldDef>, Records)>> {
    let registry = recs.env().registry();
    let field_computed = registry.field_computed()?;
    let mut protected: Vec<odoo_orm::fields::FieldKey> = Vec::new();
    for fname in vals.keys() {
        if fname == "tax_totals" {
            continue; // Skip protecting tax_totals since it is updated explicitly after create/write
        }
        let field = records.class().get_field(fname)?;
        // Python: `if field.inverse or (field.compute and not field.readonly)`
        let inverse = field.inverse.is_some();
        let computed_not_readonly = field.compute.is_some() && field.readonly != Some(true);
        if inverse || computed_not_readonly {
            // Python: `protected.update(self.pool.field_computed.get(field, [field]))`
            let key = odoo_orm::fields::field_key(records.model_name(), fname);
            let computed = field_computed.get(&key).cloned().unwrap_or_else(|| vec![key.clone()]);
            for computed_key in computed {
                if !protected.contains(&computed_key) {
                    protected.push(computed_key);
                }
            }
        }
    }
    if protected.is_empty() {
        return Ok(Vec::new());
    }
    let mut fields: Vec<FieldDef> = Vec::new();
    for key in &protected {
        let class = registry.get_model(&key.0)?;
        let field = class.get_field(&key.1)?;
        fields.push(field.clone());
    }
    // Python: `[(protected, rec) for rec in records]`
    Ok(records.iter().map(|recs| (fields.clone(), recs)).collect())
}

odoo_orm::method! {
    /// `_get_protected_vals(vals, records)` (account_move.py:4008).
    pub(crate) async fn _get_protected_vals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_value: Value = p.get("vals", Value::Bool(false))?;
        let records_value: Value = p.get("records", Value::Bool(false))?;
        p.done()?;
        let vals = Object::from_value(&vals_value)?;
        let records = recs.env().model(recs.model_name()).browse(super::ids_of_value(&records_value));
        let protected = get_protected_vals_impl(recs, &vals, &records).await?;
        // The `Value` form carries the pairs as (field names, record ids) —
        // the `FieldDef`s themselves cannot travel (contract §13).
        let pairs: Vec<Value> = protected
            .into_iter()
            .map(|(fields, records)| {
                Ok(Value::Tuple(vec![
                    Value::from_vec(fields.iter().map(|field| Value::from(field.name.as_str()))),
                    rec_ids_value_of(&records)?,
                ]))
            })
            .collect::<OdooResult<Vec<_>>>()?;
        Ok(Ret::Value(Value::from_vec(pairs)))
    }
}

// ---------------------------------------------------------------------------
// `create` (account_move.py:4019).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `create(vals_list)` — `@api.model_create_multi` (account_move.py:4019).
    ///
    /// The with-blocks of the Python body (`with self._check_balanced(container):`
    /// — a context manager of unit account-mdl-account_move_3 — and the sync
    /// stack) cannot be entered through the dynamic call boundary yet: the
    /// `todo!` below stands at the `_check_balanced` entry point and the rest
    /// of the body is unreachable until the integrator wires the context
    /// managers.
    #[allow(unreachable_code, unused_variables, unused_mut, unused_assignments)]
    pub(crate) async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list_value: Value = p.get("vals_list", Value::Bool(false))?;
        p.done()?;
        // a single dict of values is accepted for backward compatibility, as
        // in `create()` (models.py)
        let mut vals_list: Vec<Object> = match &vals_list_value {
            Value::Object(_) => vec![Object::from_value(&vals_list_value)?],
            _ => {
                let items = Vec::<Value>::from_value(&vals_list_value)?;
                let mut vals_list = Vec::with_capacity(items.len());
                for item in &items {
                    vals_list.push(Object::from_value(item)?);
                }
                vals_list
            }
        };
        // Python: `if any('state' in vals and vals.get('state') == 'posted' for vals in vals_list)`
        let any_posted = vals_list.iter().any(|vals| {
            vals.get("state").map(|state| state.py_eq(&v!("posted"))).unwrap_or(false)
        });
        if any_posted {
            return Err(OdooError::user(
                "You cannot create a move already in the posted state. Please create a draft move and post it after.",
            ));
        }
        // Python: `self._check_user_access(vals_list)`
        recs.call(
            "_check_user_access",
            &[Value::from_vec(vals_list.iter().map(|vals| Value::Object(vals.clone())))],
            &Object::new(),
        )
        .await?;
        // Python: `container = {'records': self}`
        let container: SyncContainer = Arc::new(Mutex::new(recs.clone()));

        // Python: `with self._check_balanced(container):` — a `@contextmanager`
        // of account_move.py:2969 (unit account-mdl-account_move_3); a context
        // manager cannot be entered through the dynamic call boundary yet.
        todo!(
            "TODO(port): account_move.py:4024 uses account.move._check_balanced (contextmanager, unit account-mdl-account_move_3)"
        );

        // Python: `with ExitStack() as exit_stack, self._sync_dynamic_lines(container):`
        let moves = super::sync_stack::sync_dynamic_lines_impl(
            recs,
            &container,
            create_sync_body(recs, &container, &mut vals_list, kwargs, cx),
        )
        .await?;

        // Python: `for move, vals in zip(moves, vals_list): if 'tax_totals' in vals: move.tax_totals = vals['tax_totals']`
        for (move_recs, vals) in moves.iter().zip(vals_list.iter()) {
            if let Some(tax_totals) = vals.get("tax_totals") {
                move_recs.set("tax_totals", tax_totals.clone()).await?;
            }
        }
        // Python: `moves.is_manually_modified = False`
        moves.set("is_manually_modified", Value::Bool(false)).await?;
        Ok(Ret::Records(moves))
    }
}

/// The body of the `with ExitStack() as exit_stack, self._sync_dynamic_lines(container):`
/// block of `create` (account_move.py:4025-4031).
async fn create_sync_body(
    recs: &Records,
    container: &SyncContainer,
    vals_list: &mut [Object],
    kwargs: &Object,
    cx: &mut MethodCtx,
) -> OdooResult<Records> {
    for vals in vals_list.iter_mut() {
        // Python: `self._sanitize_vals(vals)`
        sanitize_vals_impl(recs, vals).await?;
    }
    // Python: `stolen_moves = self.browse(set(move for vals in vals_list for move in self._stolen_move(vals)))`
    let mut stolen_ids: Vec<Id> = Vec::new();
    for vals in vals_list.iter() {
        stolen_ids.extend(stolen_move_impl(recs, vals).await?);
    }
    let mut seen: HashSet<Id> = HashSet::new();
    let stolen_ids: Vec<Id> = stolen_ids.into_iter().filter(|id| seen.insert(id.clone())).collect();
    let stolen_moves = recs.browse(stolen_ids);
    // Python: `moves = super().create(vals_list)`
    let vals_list_value = Value::from_vec(vals_list.iter().map(|vals| Value::Object(vals.clone())));
    let moves = ret_records(cx.call_super(recs, &[vals_list_value], kwargs).await?, "super().create()")?;
    // Python: `exit_stack.enter_context(self.env.protecting(
    //     [protected for vals, move in zip(vals_list, moves) for protected in self._get_protected_vals(vals, move)]))`
    let mut what: Vec<(Vec<FieldDef>, Records)> = Vec::new();
    for (vals, move_recs) in vals_list.iter().zip(moves.iter()) {
        what.extend(get_protected_vals_impl(recs, vals, &move_recs).await?);
    }
    let container_ref = container;
    let moves_ref = &moves;
    let stolen_ref = &stolen_moves;
    recs.env()
        .protecting(what, || async move {
            // Python: `container['records'] = moves | stolen_moves`
            set_container_records(container_ref, moves_ref.union_one(stolen_ref)?);
            Ok(())
        })
        .await?;
    Ok(moves)
}

// ---------------------------------------------------------------------------
// `write` (account_move.py:4038).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `write(vals)` (account_move.py:4038).
    ///
    /// The with-block `with self.env.protecting(...), self._check_balanced(container):`
    /// cannot be entered through the dynamic call boundary yet (`_check_balanced`
    /// is a context manager of unit account-mdl-account_move_3): the `todo!`
    /// below stands at that entry point, inside the `env.protecting` scope
    /// which the port can enter, and the rest of the body is
    /// unreachable-but-compiled until the integrator wires the context
    /// managers.
    #[allow(unreachable_code, unused_variables)]
    pub(crate) async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_value: Value = p.get("vals", Value::Bool(false))?;
        p.done()?;
        let mut vals = Object::from_value(&vals_value)?;
        // Python: `if not vals: return True`
        if vals.is_empty() {
            return Ok(Ret::Value(Value::Bool(true)));
        }
        // Python: `self._sanitize_vals(vals)` — the dict is mutated in place;
        // the port calls the local implementation.
        sanitize_vals_impl(recs, &mut vals).await?;
        // Python: `self._check_user_access([vals])`
        recs.call(
            "_check_user_access",
            &[Value::from_vec([Value::Object(vals.clone())])],
            &Object::new(),
        )
        .await?;

        // Python: `unmodifiable_fields`
        const UNMODIFIABLE_FIELDS: [&str; 9] = [
            "line_ids",
            "invoice_line_ids",
            "date",
            "invoice_date",
            "partner_id",
            "fiscal_position_id",
            "invoice_payment_term_id",
            "currency_id",
            "invoice_cash_rounding_id",
        ];

        // Python: `is_user_able_to_review, _unused = self._get_review_state_access_groups()`
        let groups = ret_value(
            recs.call("_get_review_state_access_groups", &[], &Object::new()).await?,
            "_get_review_state_access_groups",
        )?;
        let is_user_able_to_review = groups.idx(0).map(Value::is_truthy).unwrap_or(false);

        let mut move_ids_review_done: Vec<Id> = Vec::new();
        let mut move_ids_review_todo: Vec<Id> = Vec::new();
        // Python: `vals.get('state') == 'posted'` — loop-independent, read once
        let vals_state_posted = vals.get("state").map(|state| state.py_eq(&v!("posted"))).unwrap_or(false);
        for move_recs in recs.iter() {
            // Python: `modified_accounting_fields = self._field_will_change_list(move, vals, unmodifiable_fields)`
            // (account_move.py:7999, unit account-mdl-account_move_7)
            let modified_accounting_fields = ret_value(
                recs.call(
                    "_field_will_change_list",
                    &[
                        rec_ids_value_of(&move_recs)?,
                        Value::Object(vals.clone()),
                        Value::from_vec(UNMODIFIABLE_FIELDS.iter().map(|fname| Value::from(*fname))),
                    ],
                    &Object::new(),
                )
                .await?,
                "account.move._field_will_change_list",
            )?;
            let modified_fields: Vec<String> = modified_accounting_fields
                .as_slice()
                .map(|fields| fields.iter().filter_map(Value::as_str).map(String::from).collect())
                .unwrap_or_default();

            // Python: `if vals.get('state') == 'draft': move._check_review_state_access(move.review_state)`
            if vals.get("state").map(|state| state.py_eq(&v!("draft"))).unwrap_or(false) {
                let review_state = move_recs.get("review_state").await?;
                move_recs.call("_check_review_state_access", &[review_state], &Object::new()).await?;
            }

            // Python: `if (vals.get('state') == 'posted' and move.auto_post == 'no') or vals.get('auto_post', 'no') != 'no':`
            let auto_post_is_no = move_recs.get("auto_post").await?.py_eq(&v!("no"));
            let vals_auto_post = vals
                .get("auto_post")
                .map(Value::to_string)
                .unwrap_or_else(|| "no".to_string());
            if (vals_state_posted && auto_post_is_no) || vals_auto_post != "no" {
                if is_user_able_to_review {
                    if !move_recs.get("review_state").await?.py_eq(&v!("no_review")) {
                        move_ids_review_done.push(move_recs.id()?);
                    }
                } else if move_recs.get("set_to_review_documents").await?.is_truthy() {
                    move_ids_review_todo.push(move_recs.id()?);
                }
            }
            if !is_user_able_to_review && !modified_fields.is_empty() && move_recs.get("set_to_review_documents").await?.is_truthy() {
                move_ids_review_todo.push(move_recs.id()?);
            }

            // Python: `violated_fields = set(vals).intersection(move._get_integrity_hash_fields() + ['inalterable_hash'])`
            let integrity_fields = ret_value(
                move_recs.call("_get_integrity_hash_fields", &[], &Object::new()).await?,
                "account.move._get_integrity_hash_fields",
            )?;
            let mut hash_fields: Vec<String> = integrity_fields
                .as_slice()
                .map(|fields| fields.iter().filter_map(Value::as_str).map(String::from).collect())
                .unwrap_or_default();
            hash_fields.push("inalterable_hash".to_string());
            let violated_fields: Vec<String> = vals
                .keys()
                .filter(|fname| hash_fields.iter().any(|hash_field| hash_field == *fname))
                .cloned()
                .collect();
            let inalterable_hash = move_recs.get("inalterable_hash").await?;
            if inalterable_hash.is_truthy() && !violated_fields.is_empty() {
                // Python: `', '.join(f['string'] for f in self.fields_get(violated_fields).values())`
                let refs: Vec<String> = violated_fields.clone();
                let descriptions = recs.fields_get(Some(&refs), None).await?;
                let strings: Vec<String> = descriptions
                    .values()
                    .map(|field| field.get("string").map(Value::to_string).unwrap_or_default())
                    .collect();
                return Err(OdooError::user(format!(
                    "This document is protected by a hash. Therefore, you cannot edit the following fields: {}.",
                    strings.join(", "),
                )));
            }

            let move_journal = move_recs.recs("journal_id").await?;
            let move_journal_id = m2o_id_of(&move_journal);
            let move_name = move_recs.get("name").await?;

            // Python: `if (move.posted_before and 'journal_id' in vals and move.journal_id.id != vals['journal_id']
            //            and not (move.name == '/' or not move.name
            //                     or ('name' in vals and (vals['name'] == '/' or not vals['name'])))):`
            let posted_before = move_recs.get("posted_before").await?.is_truthy();
            let name_cleared = move_name.py_eq(&v!("/")) || !move_name.is_truthy();
            let vals_name_cleared = vals
                .get("name")
                .map(|name| name.py_eq(&v!("/")) || !name.is_truthy())
                .unwrap_or(false);
            let journal_changed = vals
                .get("journal_id")
                .map(|vals_journal| !vals_journal.py_eq(&move_journal_id))
                .unwrap_or(false);
            if posted_before
                && journal_changed
                && !(name_cleared || (vals.contains_key("name") && vals_name_cleared))
            {
                return Err(OdooError::user(
                    "You cannot edit the journal of a journal entry if it has been posted once, unless the name is removed or set to \"/\". \
                     This might create a gap in the sequence.",
                ));
            }

            // Python: `if (move.name and move.name != '/' and move.sequence_number not in (0, 1)
            //            and 'journal_id' in vals and move.journal_id.id != vals['journal_id']
            //            and not move.document_sequence_editable
            //            and not ('name' in vals and (vals['name'] == '/' or not vals['name']))):`
            let sequence_number = move_recs.get("sequence_number").await?.to_i64().unwrap_or(0);
            let document_sequence_editable = move_recs.get("document_sequence_editable").await?.is_truthy();
            if move_name.is_truthy()
                && !move_name.py_eq(&v!("/"))
                && sequence_number != 0
                && sequence_number != 1
                && journal_changed
                && !document_sequence_editable
                && !(vals.contains_key("name") && vals_name_cleared)
            {
                return Err(OdooError::user(
                    "You cannot edit the journal of a journal entry with a sequence number assigned, unless the name is removed or set to \"/\". \
                     This might create a gap in the sequence.",
                ));
            }

            let move_state = move_recs.get("state").await?;

            // You can't change the date or name of a move being inside a locked period.
            // Python: `if move.state == "posted" and (('name' in vals and move.name != vals['name'])
            //            or ('date' in vals and move.date != vals['date'])):`
            let name_will_change = vals
                .get("name")
                .map(|vals_name| !move_name.py_eq(vals_name))
                .unwrap_or(false);
            let date_will_change = match vals.get("date") {
                Some(vals_date) => {
                    let move_date = move_recs.get("date").await?;
                    !move_date.py_eq(vals_date)
                }
                None => false,
            };
            if move_state.py_eq(&v!("posted")) && (name_will_change || date_will_change) {
                move_recs.call("_check_fiscal_lock_dates", &[], &Object::new()).await?;
                move_recs.recs("line_ids").await?.call("_check_tax_lock_date", &[], &Object::new()).await?;
            }

            // You can't post subtract a move to a locked period.
            // Python: `if 'state' in vals and move.state == 'posted' and vals['state'] != 'posted':`
            if vals.contains_key("state") && move_state.py_eq(&v!("posted")) && !vals_state_posted {
                move_recs.call("_check_fiscal_lock_dates", &[], &Object::new()).await?;
                move_recs.recs("line_ids").await?.call("_check_tax_lock_date", &[], &Object::new()).await?;
            }

            // Disallow modifying readonly fields on a posted move
            // Python: `move_state = vals.get('state', move.state)`
            let effective_state = vals.get("state").cloned().unwrap_or(move_state.clone());
            let skip_readonly_check = recs
                .env()
                .context()
                .get("skip_readonly_check")
                .map(Value::is_truthy)
                .unwrap_or(false);
            if !skip_readonly_check && effective_state.py_eq(&v!("posted")) && !modified_fields.is_empty() {
                // Python: `fields=', '.join(self._fields[fname]._description_string(self.env) for fname in modified_accounting_fields)`
                let mut field_strings: Vec<String> = Vec::new();
                for fname in &modified_fields {
                    let field = recs.class().get_field(fname)?;
                    field_strings.push(field_description_string(field));
                }
                // Python: `move=move.name or move.ref or move.id`
                let name_or_ref = if move_name.is_truthy() {
                    move_name.to_string()
                } else {
                    let move_ref = move_recs.get("ref").await?;
                    if move_ref.is_truthy() {
                        move_ref.to_string()
                    } else {
                        move_recs.id()?.to_value().to_string()
                    }
                };
                return Err(OdooError::user(format!(
                    "You cannot modify the following readonly fields on the posted move {}: {}",
                    name_or_ref,
                    field_strings.join(", "),
                )));
            }

            // Python: `if move.journal_id.sequence_override_regex and vals.get('name') and vals['name'] != '/'
            //            and not re.match(move.journal_id.sequence_override_regex, vals['name']):`
            let sequence_override_regex = move_journal.get("sequence_override_regex").await?;
            let vals_name = vals.get("name").cloned();
            if let Some(vals_name) = vals_name.filter(|name| name.is_truthy() && !name.py_eq(&v!("/"))) {
                if sequence_override_regex.is_truthy() {
                    // Python `re.match` anchors at the start of the string
                    let regex = Regex::new(&sequence_override_regex.to_string())
                        .map_err(|error| OdooError::internal(format!("re.error: {error}")))?;
                    let name = vals_name.to_string();
                    let matched = regex.find(&name).map(|m| m.start() == 0).unwrap_or(false);
                    if !matched {
                        let is_manager = ret_value(
                            recs.env().user().call("has_group", &[v!("account.group_account_manager")], &Object::new()).await?,
                            "res.users.has_group",
                        )?
                        .is_truthy();
                        if !is_manager {
                            return Err(OdooError::user(
                                "The Journal Entry sequence is not conform to the current format. Only the Accountant can change it.",
                            ));
                        }
                        // Python: `move.journal_id.sequence_override_regex = False`
                        move_journal.set("sequence_override_regex", Value::Bool(false)).await?;
                    }
                }
            }
        }

        // Python: `if {'sequence_prefix', 'sequence_number', 'journal_id', 'name'} & vals.keys():`
        const SEQUENCE_KEYS: [&str; 4] = ["sequence_prefix", "sequence_number", "journal_id", "name"];
        if SEQUENCE_KEYS.iter().any(|key| vals.contains_key(*key)) {
            recs.call("_update_sequence_made_gap", &[], &vals! {"invalidate_current": true}).await?;
        }

        // Python: `stolen_moves = self.browse(set(move for move in self._stolen_move(vals)))`
        let stolen_ids = stolen_move_impl(recs, &vals).await?;
        let mut seen: HashSet<Id> = HashSet::new();
        let stolen_ids: Vec<Id> = stolen_ids.into_iter().filter(|id| seen.insert(id.clone())).collect();
        let stolen_moves = recs.browse(stolen_ids);
        // Python: `container = {'records': self | stolen_moves}`
        let container: SyncContainer = Arc::new(Mutex::new(recs.union_one(&stolen_moves)?));
        // Python: `with self.env.protecting(self._get_protected_vals(vals, self)), self._check_balanced(container):`
        let what = get_protected_vals_impl(recs, &vals, recs).await?;
        let review_done = move_ids_review_done.clone();
        let review_todo = move_ids_review_todo.clone();
        let res = recs
            .env()
            .protecting(what, || {
                write_protected_body(recs, &container, &mut vals, &review_done, &review_todo, vals_state_posted, kwargs, cx)
            })
            .await?;

        // Python: `if any(field in vals for field in ['journal_id', 'currency_id']):
        //            self.line_ids._check_constrains_account_id_journal_id()`
        if vals.contains_key("journal_id") || vals.contains_key("currency_id") {
            recs.recs("line_ids")
                .await?
                .call("_check_constrains_account_id_journal_id", &[], &Object::new())
                .await?;
        }
        Ok(res)
    }
}

/// The body of the `with self.env.protecting(...), self._check_balanced(container):`
/// block of `write` (account_move.py:4126-4161), as a standalone async
/// function taking the context manager state explicitly. The
/// `_check_balanced` entry point is a `todo!` (a context manager of unit
/// account-mdl-account_move_3), so the whole body stays unreachable until the
/// integrator wires the context managers.
#[allow(unreachable_code, unused_variables)]
async fn write_protected_body(
    recs: &Records,
    container: &SyncContainer,
    vals: &mut Object,
    review_done: &[Id],
    review_todo: &[Id],
    vals_state_posted: bool,
    kwargs: &Object,
    cx: &mut MethodCtx,
) -> OdooResult<Ret> {
    // Python: `with self._check_balanced(container):` — a `@contextmanager`
    // of account_move.py:2969 (unit account-mdl-account_move_3).
    todo!(
        "TODO(port): account_move.py:4126 uses account.move._check_balanced (contextmanager, unit account-mdl-account_move_3)"
    );

    // Python: `with self._sync_dynamic_lines(container):`
    let res = super::sync_stack::sync_dynamic_lines_impl(
        recs,
        container,
        write_sync_body(recs, vals, review_done, review_todo, vals_state_posted, kwargs, cx),
    )
    .await?;

    // Python: `self._synchronize_business_models(set(vals.keys()))`
    recs.call(
        "_synchronize_business_models",
        &[Value::from_vec(vals.keys().map(|key| Value::from(key.as_str())))],
        &Object::new(),
    )
    .await?;

    // Apply the rounding on the Quick Edit mode only when adding a new line
    // Python: `for move in self: if 'tax_totals' in vals: super(AccountMove, move).write({'tax_totals': vals['tax_totals']})`
    if vals.contains_key("tax_totals") {
        let tax_totals = vals.get("tax_totals").cloned().unwrap_or(Value::Bool(false));
        for move_recs in recs.iter() {
            cx.call_super(&move_recs, &[Value::Object(vals! {"tax_totals": tax_totals.clone()})], kwargs).await?;
        }
    }
    Ok(res)
}

/// The body of the `with self._sync_dynamic_lines(container):` block of
/// `write` (account_move.py:4128-4154).
async fn write_sync_body(
    recs: &Records,
    vals: &mut Object,
    review_done: &[Id],
    review_todo: &[Id],
    vals_state_posted: bool,
    kwargs: &Object,
    cx: &mut MethodCtx,
) -> OdooResult<Ret> {
    // Python: `if 'is_manually_modified' not in vals and not self.env.context.get('skip_is_manually_modified'):`
    if !vals.contains_key("is_manually_modified")
        && !recs
            .env()
            .context()
            .get("skip_is_manually_modified")
            .map(Value::is_truthy)
            .unwrap_or(false)
    {
        vals.insert("is_manually_modified".to_string(), Value::Bool(true));
    }

    // Python: `res = super(AccountMove, self.with_context(skip_account_move_synchronization=True)).write(vals)`
    let res = cx
        .call_super(
            &recs.with_context(vals! {"skip_account_move_synchronization": true}),
            &[Value::Object(vals.clone())],
            kwargs,
        )
        .await?;

    // Reset the name of draft moves when changing the journal.
    // Protected against holes in the pre-validation checks.
    // Python: `if 'journal_id' in vals and 'name' not in vals:`
    if vals.contains_key("journal_id") && !vals.contains_key("name") {
        let draft_move = recs
            .filtered(|move_recs| {
                Box::pin(async move {
                    let posted_before = move_recs.get("posted_before").await?;
                    Ok(!posted_before.is_truthy())
                })
            })
            .await?;
        // Python: `draft_move.name = False; draft_move._compute_name()`
        draft_move.set("name", Value::Bool(false)).await?;
        draft_move.call("_compute_name", &[], &Object::new()).await?;
    }

    // You can't change the date of a not-locked move to a locked period.
    // You can't post a new journal entry inside a locked period.
    // Python: `if 'date' in vals or 'state' in vals:`
    if vals.contains_key("date") || vals.contains_key("state") {
        let posted_move = recs
            .filtered(|move_recs| {
                Box::pin(async move {
                    let state = move_recs.get("state").await?;
                    Ok(state.py_eq(&v!("posted")))
                })
            })
            .await?;
        posted_move.call("_check_fiscal_lock_dates", &[], &Object::new()).await?;
        posted_move
            .recs("line_ids")
            .await?
            .call("_check_tax_lock_date", &[], &Object::new())
            .await?;
    }

    // Python: `if vals.get('state') == 'posted':`
    if vals_state_posted {
        // Python: `self.flush_recordset()  # Ensure that the name is correctly computed`
        recs.flush_recordset(None).await?;
        // Python: `if move_to_hash := self.filtered(lambda move: move.journal_id.type != 'cash'):`
        let move_to_hash = recs
            .filtered(|move_recs| {
                Box::pin(async move {
                    let journal_type = move_recs.recs("journal_id").await?.get("type").await?;
                    Ok(!journal_type.py_eq(&v!("cash")))
                })
            })
            .await?;
        if !move_to_hash.is_empty() {
            move_to_hash.call("_hash_moves", &[], &Object::new()).await?;
        }
    }
    // Python: `super(AccountMove, self.browse(move_ids_review_done)).write({'review_state': 'reviewed'})`
    // `super(AccountMove, self.browse(move_ids_review_todo)).write({'review_state': 'todo'})`
    cx.call_super(
        &recs.browse(review_done.to_vec()),
        &[Value::Object(vals! {"review_state": "reviewed"})],
        kwargs,
    )
    .await?;
    cx.call_super(
        &recs.browse(review_todo.to_vec()),
        &[Value::Object(vals! {"review_state": "todo"})],
        kwargs,
    )
    .await?;
    Ok(res)
}
