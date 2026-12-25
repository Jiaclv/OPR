//! Port of `odoo/addons/account/models/account_move.py` lines 3306-3386 and
//! 3825-3887 (unit account-mdl-account_move_4): the pieces of the dynamic
//! lines synchronization that own the containers and the sync stack.
//!
//! The Python methods of this range are `@contextmanager`s (they `yield` in
//! their middle): the enter/yield/exit protocol has no representation in the
//! `method!` calling convention, so every one of them is registered with a
//! `todo!()` body and ported as a closure-taking `*_impl` function — the
//! pre-yield part, the body, the post-yield part (the `__enter__`/`__exit__`
//! idiom of docs/PORTING_GUIDE.md §1). A `@contextmanager` runs its
//! post-yield part only when the body succeeded, hence the `result?` before
//! it. `_sync_dynamic_line_needed_values` is a plain `@api.model` and is
//! ported in full.

use std::collections::HashMap;
use std::future::Future;
use std::sync::Arc;

use odoo::prelude::*;

use odoo_orm::identifiers::Id;
use odoo_orm::method::{Params, Ret};
use odoo_orm::records::Records;

use super::{
    container_records, m2o_id_of, rec_ids_value_of, ret_value, set_container_records, SyncContainer, SyncContainers,
};

// ---------------------------------------------------------------------------
// The sync stack (account_move.py:3825).
// ---------------------------------------------------------------------------

/// The fixed arguments of one `_sync_dynamic_line(...)` entry of the stack
/// (account_move.py:3839, 3848, 3857).
#[derive(Clone, Copy)]
pub(crate) struct DynamicLineKeys {
    /// `existing_key_fname`
    pub existing_key_fname: &'static str,
    /// `needed_vals_fname`
    pub needed_vals_fname: &'static str,
    /// `needed_dirty_fname`
    pub needed_dirty_fname: &'static str,
    /// `line_type`
    pub line_type: &'static str,
}

/// One entry of the sync stack: `(seq, context manager)` in Python, the
/// sequence number ordering the enter order of the `ExitStack`.
#[derive(Clone, Copy)]
pub(crate) enum SyncStep {
    DynamicLine(DynamicLineKeys),
    UnbalancedLines,
    RoundingLines,
    TaxLines,
    NonDeductibleBaseLines,
    Invoice,
}

/// `update_containers()` (account_move.py:3828): only invoice-like and
/// journal entries in "auto tax mode" are synced.
pub(crate) async fn update_containers(
    _recs: &Records,
    container: &SyncContainer,
    containers: &SyncContainers,
) -> OdooResult<()> {
    let records = container_records(container);

    // Python: `m.is_invoice(True) or m.line_ids.tax_ids or m.line_ids.tax_repartition_line_id`
    let tax = records
        .filtered(|m| {
            Box::pin(async move {
                let is_invoice = ret_value(m.call("is_invoice", &[Value::Bool(true)], &Object::new()).await?, "is_invoice")?;
                if is_invoice.is_truthy() {
                    return Ok(true);
                }
                let line_ids = m.recs("line_ids").await?;
                if !line_ids.recs("tax_ids").await?.is_empty() {
                    return Ok(true);
                }
                Ok(!line_ids.recs("tax_repartition_line_id").await?.is_empty())
            })
        })
        .await?;
    set_container_records(&containers.tax, tax);

    // Python: `m.is_invoice(True)`
    let invoice = records
        .filtered(|m| {
            Box::pin(async move {
                let is_invoice = ret_value(m.call("is_invoice", &[Value::Bool(true)], &Object::new()).await?, "is_invoice")?;
                Ok(is_invoice.is_truthy())
            })
        })
        .await?;
    set_container_records(&containers.invoice, invoice);

    // Python: `m.is_entry() and not m.tax_cash_basis_origin_move_id`
    let misc = records
        .filtered(|m| {
            Box::pin(async move {
                let is_entry = ret_value(m.call("is_entry", &[], &Object::new()).await?, "is_entry")?;
                if !is_entry.is_truthy() {
                    return Ok(false);
                }
                Ok(m.recs("tax_cash_basis_origin_move_id").await?.is_empty())
            })
        })
        .await?;
    set_container_records(&containers.misc, misc);
    Ok(())
}

/// `_get_sync_stack(container)` (account_move.py:3825): the stack of
/// `(seq, step)` pairs and the three containers `update_containers` fills.
/// The Python `update_containers` closure becomes the [`update_containers`]
/// function called with the same containers.
pub(crate) async fn get_sync_stack_impl(
    recs: &Records,
    container: &SyncContainer,
) -> OdooResult<(Vec<(i64, SyncStep)>, SyncContainers)> {
    let containers = SyncContainers::empty(recs);
    update_containers(recs, container, &containers).await?;

    let stack = vec![
        (
            10,
            SyncStep::DynamicLine(DynamicLineKeys {
                existing_key_fname: "term_key",
                needed_vals_fname: "needed_terms",
                needed_dirty_fname: "needed_terms_dirty",
                line_type: "payment_term",
            }),
        ),
        (20, SyncStep::UnbalancedLines),
        (30, SyncStep::RoundingLines),
        (
            40,
            SyncStep::DynamicLine(DynamicLineKeys {
                existing_key_fname: "discount_allocation_key",
                needed_vals_fname: "line_ids.discount_allocation_needed",
                needed_dirty_fname: "line_ids.discount_allocation_dirty",
                line_type: "discount",
            }),
        ),
        (50, SyncStep::TaxLines),
        (60, SyncStep::NonDeductibleBaseLines),
        (
            70,
            SyncStep::DynamicLine(DynamicLineKeys {
                existing_key_fname: "epd_key",
                needed_vals_fname: "line_ids.epd_needed",
                needed_dirty_fname: "line_ids.epd_dirty",
                line_type: "epd",
            }),
        ),
        (80, SyncStep::Invoice),
    ];
    Ok((stack, containers))
}

// ---------------------------------------------------------------------------
// `_sync_unbalanced_lines` (account_move.py:3306).
// ---------------------------------------------------------------------------

/// `has_tax(move)` (account_move.py:3307): `bool(move.line_ids.tax_ids)`.
async fn has_tax(move_recs: &Records) -> OdooResult<bool> {
    Ok(!move_recs.recs("line_ids").await?.recs("tax_ids").await?.is_empty())
}

/// `_sync_unbalanced_lines(container)` (account_move.py:3306): the context
/// manager keeping the non-tax moves balanced with an "Automatic Balancing
/// Line".
pub(crate) async fn unbalanced_lines_impl<T, F>(recs: &Records, container: &SyncContainer, body: F) -> OdooResult<T>
where
    F: Future<Output = OdooResult<T>>,
{
    // Python: `move_had_tax = {move: has_tax(move) for move in container['records']}`
    let mut move_had_tax: HashMap<Id, bool> = HashMap::new();
    for move_recs in container_records(container).iter() {
        let had_tax = has_tax(&move_recs).await?;
        move_had_tax.insert(move_recs.id()?, had_tax);
    }

    let result = body.await?;

    let balance_name = "Automatic Balancing Line";
    // Skip posted moves.
    let container_moves: Vec<Records> = container_records(container).iter().collect();
    for move_recs in container_moves {
        let state = move_recs.get("state").await?;
        if state.py_eq(&v!("posted")) {
            continue;
        }
        let has_tax_now = has_tax(&move_recs).await?;
        let had_tax = move_had_tax.get(&move_recs.id()?).copied().unwrap_or(false);
        if !has_tax_now && !had_tax {
            continue; // only manage automatically unbalanced when taxes are involved
        }
        if had_tax && !has_tax_now {
            // taxes have been removed, the tax sync is deactivated so we need to clear everything here
            move_recs.recs("line_ids").await?.filtered_field("tax_line_id").await?.unlink().await?;
            // Python: `move.line_ids.tax_tag_ids = [Command.set([])]`
            move_recs
                .recs("line_ids")
                .await?
                .set(
                    "tax_tag_ids",
                    Value::from_vec([Value::Tuple(vec![
                        Value::Int(Command::Set.code()),
                        Value::Int(0),
                        Value::from_vec(Vec::<Value>::new()),
                    ])]),
                )
                .await?;
        }

        // Set the balancing line's balance and amount_currency to zero,
        // so that it does not interfere with _get_unbalanced_moves() below.
        let existing_balancing_line = move_recs
            .recs("line_ids")
            .await?
            .filtered(|line| {
                let balance_name = balance_name.to_string();
                Box::pin(async move {
                    let name = line.get("name").await?;
                    Ok(name.py_eq(&Value::from(balance_name.as_str())))
                })
            })
            .await?;
        if !existing_balancing_line.is_empty() {
            // Python: `existing_balancing_line.balance = existing_balancing_line.amount_currency = 0.0`
            existing_balancing_line.set("balance", 0.0).await?;
            existing_balancing_line.set("amount_currency", 0.0).await?;
        }

        // Create an automatic balancing line to make sure the entry can be saved/posted.
        // If such a line already exists, we simply update its amounts.
        let unbalanced_moves = ret_value(
            recs.call(
                "_get_unbalanced_moves",
                &[Value::Object(vals! {"records": rec_ids_value_of(&move_recs)?})],
                &Object::new(),
            )
            .await?,
            "_get_unbalanced_moves",
        )?;
        if let Some(unbalanced) = unbalanced_moves.as_slice().filter(|rows| rows.len() == 1) {
            // Python: `dummy, debit, credit = unbalanced_moves[0]`
            let row = &unbalanced[0];
            let debit = row.idx(1).and_then(Value::as_f64).unwrap_or(0.0);
            let credit = row.idx(2).and_then(Value::as_f64).unwrap_or(0.0);
            let mut vals = vals! {"balance": credit - debit};
            if !existing_balancing_line.is_empty() {
                existing_balancing_line.write(vals.clone()).await?;
            } else {
                vals.insert("name".to_string(), Value::from(balance_name));
                vals.insert("move_id".to_string(), move_recs.id()?.to_value());
                let account_id = ret_value(
                    move_recs.call("_get_automatic_balancing_account", &[], &Object::new()).await?,
                    "_get_automatic_balancing_account",
                )?;
                vals.insert("account_id".to_string(), account_id);
                vals.insert("currency_id".to_string(), m2o_id_of(&move_recs.recs("currency_id").await?));
                // A balancing line should never have default taxes applied to it, it doesn't work well and wouldn't make much sense.
                vals.insert("tax_ids".to_string(), Value::Bool(false));
                recs.model("account.move.line").create(vec![vals]).await?;
            }
        }
    }
    Ok(result)
}

// ---------------------------------------------------------------------------
// `_sync_rounding_lines` (account_move.py:3349).
// ---------------------------------------------------------------------------

/// `_sync_rounding_lines(container)` (account_move.py:3349): the context
/// manager recomputing the cash rounding lines of the not-posted invoices
/// after the body.
pub(crate) async fn rounding_lines_impl<T, F>(recs: &Records, container: &SyncContainer, body: F) -> OdooResult<T>
where
    F: Future<Output = OdooResult<T>>,
{
    let result = body.await?;
    for invoice in container_records(container).iter() {
        let state = invoice.get("state").await?;
        if !state.py_eq(&v!("posted")) {
            invoice.call("_recompute_cash_rounding_lines", &[], &Object::new()).await?;
        }
    }
    let _ = recs;
    Ok(result)
}

// ---------------------------------------------------------------------------
// `_sync_dynamic_line_needed_values` (account_move.py:3356).
// ---------------------------------------------------------------------------

/// A `frozendict` key of the needed-values map. Python keys a dict by
/// frozendicts; the port keeps `(key, values)` pairs and compares the keys
/// with Python equality.
pub(crate) type NeededValues = Vec<(Object, Object)>;

/// The lookup of the Python dict `res[key]`: the entry whose key is equal to
/// ``key`` (`key not in res` is the `None` case).
fn needed_values_entry<'a>(res: &'a NeededValues, key: &Object) -> Option<usize> {
    res.iter().position(|(entry_key, _)| {
        entry_key.len() == key.len()
            && entry_key.iter().all(|(fname, value)| {
                key.get(fname).map(|other| other.py_eq(value)).unwrap_or(false)
            })
    })
}

/// `_sync_dynamic_line_needed_values(values_list)` — `@api.model`
/// (account_move.py:3356): merge the per-recordset needed values of the
/// dynamic lines. The keys are `frozendict`s; the port carries them as
/// `Object`s and the result as `(key, values)` pairs (see
/// [`NeededValues`]).
pub(crate) async fn sync_dynamic_line_needed_values_impl(
    recs: &Records,
    values_list_value: &Value,
) -> OdooResult<NeededValues> {
    let line_model = recs.env().model("account.move.line");
    let mut res: NeededValues = Vec::new();
    let values_list = values_list_value.as_slice().unwrap_or(&[]);
    for computed_needed in values_list {
        if !computed_needed.is_truthy() {
            continue; // there was an invalidation, let's hope nothing needed to be changed...
        }
        let computed_needed = computed_needed
            .as_slice()
            .ok_or_else(|| OdooError::internal("a computed_needed entry must be a list of (key, values) pairs"))?;
        for pair in computed_needed {
            // Python: `for key, values in computed_needed: key = frozendict(key)`
            let key = pair
                .idx(0)
                .and_then(Value::as_object)
                .cloned()
                .ok_or_else(|| OdooError::internal("a needed-values key must be a dict"))?;
            let values = pair
                .idx(1)
                .and_then(Value::as_object)
                .cloned()
                .ok_or_else(|| OdooError::internal("needed values must be a dict"))?;
            match needed_values_entry(&res, &key) {
                None => res.push((key, values)),
                Some(index) => {
                    // Python: merge the monetary fields of the existing entry
                    // with the new ones, and drop the entry when everything
                    // merged back to zero.
                    let mut ignore = true;
                    let existing = &mut res[index].1;
                    let fnames: Vec<String> = existing.keys().cloned().collect();
                    for fname in fnames {
                        let field = line_model.class().get_field(&fname)?;
                        if field.ty == odoo_orm::fields::FieldType::Monetary {
                            let new_value = values
                                .get(&fname)
                                .ok_or_else(|| OdooError::internal(format!("KeyError: {fname:?}")))?;
                            let current = existing.get(&fname).cloned().unwrap_or(Value::Int(0));
                            let merged = current.to_f64().unwrap_or(0.0) + new_value.to_f64().unwrap_or(0.0);
                            let merged_value = Value::from(merged);
                            if merged_value.is_truthy() {
                                ignore = false;
                            }
                            existing.insert(fname, merged_value);
                        }
                    }
                    if ignore {
                        res.remove(index);
                    }
                }
            }
        }
    }

    // Convert float values to their "ORM cache" one to prevent different rounding calculations
    for (key, values) in res.iter_mut() {
        let Some(move_id) = key.get("move_id").filter(|move_id| move_id.is_truthy()).and_then(Value::as_i64) else {
            continue;
        };
        let record = recs.env().model("account.move").browse([Id::Db(move_id)]);
        let fnames: Vec<String> = values.keys().cloned().collect();
        for fname in fnames {
            let field = line_model.class().get_field(&fname)?;
            let current_value = values.get(&fname).cloned().unwrap_or(Value::Null);
            // Python: `if isinstance(current_value, float)`
            if current_value.as_f64().is_some() {
                let converted = field.convert_to_cache(&current_value, &record, true).await?;
                values.insert(fname, converted);
            }
        }
    }
    Ok(res)
}

odoo_orm::method! {
    /// `_sync_dynamic_line_needed_values(values_list)` — `@api.model`
    /// (account_move.py:3356). The result is the list of `(key, values)`
    /// pairs of the needed-values map (Python keys a dict by frozendicts,
    /// which cannot be `Value` map keys).
    pub(crate) async fn _sync_dynamic_line_needed_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let values_list: Value = p.get("values_list", Value::Bool(false))?;
        p.done()?;
        let res = sync_dynamic_line_needed_values_impl(recs, &values_list).await?;
        Ok(Ret::Value(Value::from_vec(res.into_iter().map(|(key, values)| {
            Value::Tuple(vec![Value::Object(key), Value::Object(values)])
        }))))
    }
}

// ---------------------------------------------------------------------------
// `_get_sync_stack` / `_sync_dynamic_lines` (account_move.py:3825, 3870).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_get_sync_stack(container)` (account_move.py:3825): the
    /// `(stack, update_containers)` pair of the dynamic lines
    /// synchronization. Deviation: the stack entries are context managers
    /// and `update_containers` a closure — neither travels through a dynamic
    /// call; the ported logic is [`get_sync_stack_impl`] (the in-unit callers
    /// use it).
    pub(crate) async fn _get_sync_stack(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = recs;
        Params::new(args, kwargs).done()?;
        todo!(
            "TODO(port): account_move.py:3825 _get_sync_stack returns (stack of context managers, update_containers closure): \
             neither travels through the method! calling convention; the ported logic is sync_stack::get_sync_stack_impl"
        )
    }
}

/// `_sync_dynamic_lines(container)` (account_move.py:3870): the context
/// manager running the whole sync stack around the body. The two context
/// managers it enters — `_disable_recursion` (account_move.py:8006, the
/// closure-taking [`crate::models::account_move_7::tooling::disable_recursion`])
/// and `account.move.line._sync_invoice` (account_move_line.py:2137, the
/// [`crate::models::account_move_line_2::crud_write::sync_invoice_impl`] of
/// unit account-mdl-account_move_line_2) — are called in their in-crate
/// closure-taking forms.
///
/// The `ExitStack` of the Python code nests the eight entered context
/// managers around the body; the port nests the same eight calls explicitly
/// (the first entered, the lowest sequence, is the outermost wrapper).
pub(crate) async fn sync_dynamic_lines_impl<T, F>(recs: &Records, container: &SyncContainer, body: F) -> OdooResult<T>
where
    F: Future<Output = OdooResult<T>>,
{
    // Python: `with self._disable_recursion(container, 'skip_invoice_sync') as disabled:`
    // (the defaults: `default=None, target=True`)
    crate::models::account_move_7::tooling::disable_recursion(
        recs,
        &Value::Null,
        "skip_invoice_sync",
        Value::Null,
        Value::Bool(true),
        |disabled| async move {
            if disabled {
                // Python: `if disabled: yield; return` — the body runs, the
                // stack is not entered.
                return body.await;
            }

            let (mut stack_list, containers) = get_sync_stack_impl(recs, container).await?;
            update_containers(recs, container, &containers).await?;
            // Python: `stack_list.sort()` — the pairs sort by sequence number
            stack_list.sort_by_key(|(seq, _step)| *seq);
            // The stack this unit builds is always the same eight steps, in this
            // order; destructuring them keeps the explicit nesting below faithful to
            // `stack.enter_context` (and an unexpected stack is the internal error
            // Python would raise by unpacking).
            let [
                (10, SyncStep::DynamicLine(term_keys)),
                (20, SyncStep::UnbalancedLines),
                (30, SyncStep::RoundingLines),
                (40, SyncStep::DynamicLine(discount_keys)),
                (50, SyncStep::TaxLines),
                (60, SyncStep::NonDeductibleBaseLines),
                (70, SyncStep::DynamicLine(epd_keys)),
                (80, SyncStep::Invoice),
            ] = stack_list.as_slice()
            else {
                return Err(OdooError::internal(
                    "_get_sync_stack returned an unexpected stack of sync steps",
                ));
            };

            // Python: `line_container = {'records': self.line_ids}` and
            // `with self.line_ids._sync_invoice(line_container):`
            let line_container: SyncContainer = Arc::new(std::sync::Mutex::new(recs.recs("line_ids").await?));
            let result = super::sync_dynamic_line::dynamic_line_impl(recs, *term_keys, &containers.invoice, async {
                unbalanced_lines_impl(recs, &containers.misc, async {
                    rounding_lines_impl(recs, &containers.invoice, async {
                        super::sync_dynamic_line::dynamic_line_impl(recs, *discount_keys, &containers.invoice, async {
                            super::sync_tax::tax_lines_impl(recs, &containers.tax, async {
                                super::sync_tax::non_deductible_base_lines_impl(recs, &containers.invoice, async {
                                    super::sync_dynamic_line::dynamic_line_impl(recs, *epd_keys, &containers.invoice, async {
                                        super::sync_dynamic_line::invoice_sync_impl(recs, &containers.invoice, async {
                                            // Python: `with self.line_ids._sync_invoice(line_container):`
                                            let inner_result =
                                                crate::models::account_move_line_2::crud_write::sync_invoice_impl(
                                                    recs,
                                                    &line_container,
                                                    async {
                                                        let inner_result = body.await?;
                                                        // Python: `line_container['records'] = self.line_ids`
                                                        set_container_records(&line_container, recs.recs("line_ids").await?);
                                                        Ok(inner_result)
                                                    },
                                                )
                                                .await?;
                                            // Python: `update_containers()` — after the
                                            // inner block, before the stack managers exit.
                                            update_containers(recs, container, &containers).await?;
                                            Ok(inner_result)
                                        }).await
                                    }).await
                                }).await
                            }).await
                        }).await
                    }).await
                }).await
            })
            .await?;
            Ok(result)
        },
    )
    .await
}

odoo_orm::method! {
    /// `_sync_dynamic_lines(container)` — `@contextmanager`
    /// (account_move.py:3870). The yield protocol has no representation in
    /// the `method!` calling convention; the ported logic is
    /// [`sync_dynamic_lines_impl`] (the in-unit callers use it).
    pub(crate) async fn _sync_dynamic_lines(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = recs;
        Params::new(args, kwargs).done()?;
        todo!(
            "TODO(port): account_move.py:3870 @contextmanager: the yield protocol has no representation in the method! calling convention; \
             the ported logic is sync_stack::sync_dynamic_lines_impl"
        )
    }
}

odoo_orm::method! {
    /// `_sync_unbalanced_lines(container)` — `@contextmanager`
    /// (account_move.py:3306). The yield protocol has no representation in
    /// the `method!` calling convention; the ported logic is
    /// [`unbalanced_lines_impl`] (the in-unit callers use it).
    pub(crate) async fn _sync_unbalanced_lines(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = recs;
        Params::new(args, kwargs).done()?;
        todo!(
            "TODO(port): account_move.py:3306 @contextmanager: the yield protocol has no representation in the method! calling convention; \
             the ported logic is sync_stack::unbalanced_lines_impl"
        )
    }
}

odoo_orm::method! {
    /// `_sync_rounding_lines(container)` — `@contextmanager`
    /// (account_move.py:3349). The yield protocol has no representation in
    /// the `method!` calling convention; the ported logic is
    /// [`rounding_lines_impl`] (the in-unit callers use it).
    pub(crate) async fn _sync_rounding_lines(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = recs;
        Params::new(args, kwargs).done()?;
        todo!(
            "TODO(port): account_move.py:3349 @contextmanager: the yield protocol has no representation in the method! calling convention; \
             the ported logic is sync_stack::rounding_lines_impl"
        )
    }
}
// ---------------------------------------------------------------------------
// Tests: the needed-values merging of `_sync_dynamic_line_needed_values`
// (account_move.py:3356) — the Python code merges the monetary fields of
// entries sharing a frozendict key and drops the entries that merged back to
// zero. The keys carry no `move_id`, so the ORM-cache conversion of the last
// loop is skipped (it needs a database).
// ---------------------------------------------------------------------------
#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_needed_values_merge_monetary_and_drop_zero() -> OdooResult<()> {
        let env = super::super::tests::test_env();
        let recs = env.model("account.move");
        let values_list = v!([
            // a computed_needed list with one entry
            v!([v!([v!({"term_key": "T1"}), v!({"balance": 10.0})])]),
            // another recordset's entry with the same key: the monetary
            // fields are merged
            v!([v!([v!({"term_key": "T1"}), v!({"balance": 5.0})])]),
            // two entries of the same key that merge back to zero are dropped
            v!([
                v!([v!({"term_key": "T2"}), v!({"balance": 0.0})]),
                v!([v!({"term_key": "T2"}), v!({"balance": 0.0})]),
            ]),
        ]);
        let res = sync_dynamic_line_needed_values_impl(&recs, &values_list).await?;
        assert_eq!(res.len(), 1);
        let (key, values) = &res[0];
        assert_eq!(key.get("term_key"), Some(&v!("T1")));
        assert_eq!(values.get("balance"), Some(&Value::from(15.0)));
        Ok(())
    }
}
