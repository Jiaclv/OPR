//! The reconciliation machinery of `account.move.line`
//! (`odoo/addons/account/models/account_move_line.py` lines 2920-3584): the
//! plan preparation (`_prepare_reconciliation_amls`,
//! `_prepare_reconciliation_plan`, `_optimize_reconciliation_plan`), the
//! `_reconcile_plan` / `_reconcile_plan_with_sync` drivers, the exchange
//! difference entries and the small reconcile actions.

use std::collections::HashMap;
use std::cmp::Ordering;
use std::future::Future;
use std::pin::Pin;

use odoo::prelude::*;
use odoo_orm::identifiers::Id;
use odoo_orm::method::{Params, Ret};
use odoo_orm::method;
use odoo_orm::records::Records;

use super::helpers::{
    call_recs, call_value, command_triple, dict_get, dict_get_opt, ids_of_value, ids_value,
    list_idx, m2o_id_value, plan_items_of, plan_node_of, plan_node_to_value, record_key,
    recs_of_value, sort_key, val_f64, values_aml, values_aml_id, PlanItem, PlanNode,
};

// ---------------------------------------------------------------------------
// Shared private helpers of this module.
// ---------------------------------------------------------------------------

/// `aml._get_reconciliation_aml_field_value(fname, shadowed_aml_values)`
/// (account_move_line.py:2524, unit account-mdl-account_move_line_2): the
/// dynamic call; a relational value comes back as ids (the RPC convention of
/// the dynamic calls).
async fn recon_field_value(aml: &Records, fname: &str, shadowed_aml_values: Option<&Value>) -> OdooResult<Value> {
    let kwargs = match shadowed_aml_values {
        Some(shadowed) => vals! {"shadowed_aml_values": shadowed.clone()},
        None => Object::new(),
    };
    let ret = aml
        .call("_get_reconciliation_aml_field_value", &[Value::from(fname)], &kwargs)
        .await?;
    call_value(ret, "_get_reconciliation_aml_field_value")
}

/// The kwargs dict carrying `shadowed_aml_values` (the parameter the
/// reconciliation methods pass along to the dynamic calls).
fn shadowed_kwargs(shadowed_aml_values: Option<&Value>) -> Object {
    match shadowed_aml_values {
        Some(shadowed) => vals! {"shadowed_aml_values": shadowed.clone()},
        None => Object::new(),
    }
}

// ---------------------------------------------------------------------------
// `_prepare_reconciliation_amls` (account_move_line.py:2920) â€” `@api.model`.
// ---------------------------------------------------------------------------

/// The body of `_prepare_reconciliation_amls(values_list, shadowed_aml_values)`:
/// prepare the partials on the current journal items to perform the
/// reconciliation. The order of the values matters: the journal items are
/// reconciled in that order.
///
/// :return: (the vals of the partial reconciliations to create, the ids of the
///     fully reconciled amls)
/// One amount of a values dict through
/// `_get_reconciliation_aml_field_value` (the `x['aml']` reads of
/// `_prepare_reconciliation_amls`).
async fn amount_of(
    recs: &Records,
    values: &Value,
    fname: &str,
    shadowed_aml_values: Option<&Value>,
) -> OdooResult<f64> {
    let aml = values_aml(values, recs)?;
    let value = recon_field_value(&aml, fname, shadowed_aml_values).await?;
    val_f64(&value, fname)
}

pub(crate) async fn prepare_reconciliation_amls_impl(
    recs: &Records,
    values_list: &[Value],
    shadowed_aml_values: Option<&Value>,
) -> OdooResult<(Vec<Value>, Vec<Id>)> {
    // debit_values_list = iter([x for x in values_list if x['aml'].balance > 0.0
    //                            or x['aml'].amount_currency > 0.0])
    let mut debit_values_list = Vec::new();
    let mut credit_values_list = Vec::new();
    for values in values_list {
        let balance = amount_of(recs, values, "balance", shadowed_aml_values).await?;
        let amount_currency = amount_of(recs, values, "amount_currency", shadowed_aml_values).await?;
        if balance > 0.0 || amount_currency > 0.0 {
            debit_values_list.push(values.clone());
        }
        if balance < 0.0 || amount_currency < 0.0 {
            credit_values_list.push(values.clone());
        }
    }

    let mut debit_iter = debit_values_list.into_iter();
    let mut credit_iter = credit_values_list.into_iter();
    // Python: `if not debit_values` â€” `None` and any falsy value both mean
    // "move to the next line"
    let is_falsy = |value: &Option<Value>| match value {
        Some(value) => !value.is_truthy(),
        None => true,
    };
    let mut debit_values: Option<Value> = None;
    let mut credit_values: Option<Value> = None;
    let mut fully_reconciled_aml_ids: Vec<Id> = Vec::new();
    let mut all_results: Vec<Value> = Vec::new();
    loop {
        // Move to the next available debit line.
        if is_falsy(&debit_values) {
            debit_values = debit_iter.next();
            if is_falsy(&debit_values) {
                break;
            }
        }
        // Move to the next available credit line.
        if is_falsy(&credit_values) {
            credit_values = credit_iter.next();
            if is_falsy(&credit_values) {
                break;
            }
        }
        let debit = debit_values.clone().expect("a debit line was picked above");
        let credit = credit_values.clone().expect("a credit line was picked above");
        let kwargs = shadowed_kwargs(shadowed_aml_values);
        let ret = recs
            .call("_prepare_reconciliation_single_partial", &[debit.clone(), credit.clone()], &kwargs)
            .await?;
        let results = call_value(ret, "_prepare_reconciliation_single_partial")?;
        if dict_get_opt(&results, "partial_values").map_or(false, |value| value.is_truthy()) {
            all_results.push(results.clone());
        }
        // `results['debit_values'] is None`
        let is_none = |key: &str| -> OdooResult<bool> {
            Ok(dict_get(&results, key)?.is_null())
        };
        if is_none("debit_values")? {
            fully_reconciled_aml_ids.push(values_aml_id(&debit)?);
            debit_values = None;
        }
        if is_none("credit_values")? {
            fully_reconciled_aml_ids.push(values_aml_id(&credit)?);
            credit_values = None;
        }
    }
    Ok((all_results, fully_reconciled_aml_ids))
}

method! {
    /// `_prepare_reconciliation_amls(values_list, shadowed_aml_values=None)` â€”
    /// `@api.model` (account_move_line.py:2920). The `values_list` dicts carry
    /// their aml as ids (a recordset cannot travel, contract Â§14); the result
    /// is the `(all_results, fully_reconciled_aml_ids)` tuple of the Python
    /// method.
    pub async fn _prepare_reconciliation_amls(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let values_list: Value = p.get("values_list", Value::Null)?;
        let shadowed_aml_values: Option<Value> = p.opt("shadowed_aml_values")?;
        p.done()?;
        let items = values_list
            .as_slice()
            .ok_or_else(|| OdooError::internal("values_list must be a list of aml values dicts"))?
            .to_vec();
        let (all_results, fully_reconciled_aml_ids) =
            prepare_reconciliation_amls_impl(recs, &items, shadowed_aml_values.as_ref()).await?;
        Ok(Ret::Value(Value::Tuple(vec![
            Value::from_vec(all_results),
            Value::from_vec(fully_reconciled_aml_ids.iter().map(Id::to_value)),
        ])))
    }
}

// ---------------------------------------------------------------------------
// `_prepare_reconciliation_plan` (account_move_line.py:2987) â€” `@api.model`.
// ---------------------------------------------------------------------------

/// `def is_exchange_line(aml)` â€” the inner helper of
/// `_prepare_reconciliation_plan`: lines only fixing the amount in company
/// currency are matched first, whatever their date.
async fn is_exchange_line(
    recs: &Records,
    aml: &Records,
    values: &Value,
    shadowed_aml_values: Option<&Value>,
) -> OdooResult<bool> {
    let currency_value = recon_field_value(aml, "currency_id", shadowed_aml_values).await?;
    let currency = recs.model("res.currency").browse(ids_of_value(&currency_value));
    let company_currency_id = aml.recs("company_currency_id").await?;
    let amount_residual_currency = val_f64(
        dict_get(values, "amount_residual_currency")?,
        "amount_residual_currency",
    )?;
    let amount_residual = val_f64(dict_get(values, "amount_residual")?, "amount_residual")?;
    Ok(&currency != &company_currency_id
        && super::helpers::currency_is_zero(&currency, amount_residual_currency).await?
        && !super::helpers::currency_is_zero(&company_currency_id, amount_residual).await?)
}

/// `def process_amls(amls)` â€” the inner helper of
/// `_prepare_reconciliation_plan`. Reconcile one group of amls; the amls fully
/// reconciled here are merged into ``all_fully_reconciled_aml_ids`` and the
/// partial results appended to ``all_results``.
async fn process_amls(
    recs: &Records,
    amls: &Records,
    amls_values_map: &HashMap<Id, Value>,
    shadowed_aml_values: Option<&Value>,
    all_fully_reconciled_aml_ids: &mut Vec<Id>,
    all_results: &mut Vec<Value>,
) -> OdooResult<()> {
    let missing_in_map = |id: &Id| OdooError::internal(format!("KeyError: {id:?} not in amls_values_map"));
    // the set is only read here; the mutations happen after this await
    let fully = all_fully_reconciled_aml_ids.clone();
    let mut remaining_amls = amls
        .filtered(|aml| {
            let fully = fully.clone();
            Box::pin(async move {
                let id = aml.id()?;
                Ok(!fully.contains(&id))
            })
        })
        .await?;
    let sort_by_partner = remaining_amls.mapped_recs("partner_id").await?.len() > 1;
    // remaining_amls = remaining_amls.sorted(lambda aml: (
    //     sort_by_partner and ((aml.partner_id and aml.partner_id.id) or False),
    //     not is_exchange_line(aml),
    // ))
    remaining_amls = remaining_amls
        .sorted_by(|aml| {
            let shadowed = shadowed_aml_values.cloned();
            Box::pin(async move {
                let id = aml.id()?;
                let values = amls_values_map
                    .get(&id)
                    .ok_or_else(|| missing_in_map(&id))?
                    .clone();
                let is_exchange = is_exchange_line(recs, &aml, &values, shadowed.as_ref()).await?;
                let first = if !sort_by_partner {
                    Value::Bool(false)
                } else {
                    let partner = aml.recs("partner_id").await?;
                    match partner.ids().first() {
                        Some(id) => id.to_value(),
                        None => Value::Bool(false),
                    }
                };
                Ok(sort_key(vec![first, Value::Bool(!is_exchange)]))
            })
        }, false)
        .await?;
    // amls_values_map[aml] for aml in remaining_amls
    let mut values_list = Vec::with_capacity(remaining_amls.len());
    for aml in remaining_amls.iter() {
        let id = aml.id()?;
        let value = amls_values_map
            .get(&id)
            .ok_or_else(|| missing_in_map(&id))?
            .clone();
        values_list.push(value);
    }
    let (amls_results, amls_fully_reconciled) =
        prepare_reconciliation_amls_impl(recs, &values_list, shadowed_aml_values).await?;
    for id in amls_fully_reconciled {
        if !all_fully_reconciled_aml_ids.contains(&id) {
            all_fully_reconciled_aml_ids.push(id);
        }
    }
    all_results.extend(amls_results);
    Ok(())
}

/// `def process_leaf(plan_node)` â€” the inner helper of
/// `_prepare_reconciliation_plan`: the sub plan nodes first, then the group of
/// amls of the node itself.
fn process_leaf<'a>(
    recs: &'a Records,
    plan_node: &'a PlanNode,
    amls_values_map: &'a HashMap<Id, Value>,
    shadowed_aml_values: Option<&'a Value>,
    all_fully_reconciled_aml_ids: &'a mut Vec<Id>,
    all_results: &'a mut Vec<Value>,
) -> Pin<Box<dyn Future<Output = OdooResult<()>> + Send + 'a>> {
    Box::pin(async move {
        for child_node in &plan_node.nodes {
            process_leaf(
                recs,
                child_node,
                amls_values_map,
                shadowed_aml_values,
                all_fully_reconciled_aml_ids,
                all_results,
            )
            .await?;
        }
        process_amls(
            recs,
            &plan_node.amls,
            amls_values_map,
            shadowed_aml_values,
            all_fully_reconciled_aml_ids,
            all_results,
        )
        .await
    })
}

/// The body of `_prepare_reconciliation_plan(plan, amls_values_map,
/// shadowed_aml_values)`: perform virtually the reconciliation of the plan
/// passed as parameter.
///
/// :return: the list of all the results returned by
///     `_prepare_reconciliation_amls`.
pub(crate) async fn prepare_reconciliation_plan_impl(
    recs: &Records,
    plan: &PlanNode,
    amls_values_map: &HashMap<Id, Value>,
    shadowed_aml_values: Option<&Value>,
) -> OdooResult<Vec<Value>> {
    let mut all_fully_reconciled_aml_ids: Vec<Id> = Vec::new();
    let mut all_results: Vec<Value> = Vec::new();
    process_leaf(
        recs,
        plan,
        amls_values_map,
        shadowed_aml_values,
        &mut all_fully_reconciled_aml_ids,
        &mut all_results,
    )
    .await?;
    Ok(all_results)
}

method! {
    /// `_prepare_reconciliation_plan(plan, amls_values_map,
    /// shadowed_aml_values=None)` â€” `@api.model` (account_move_line.py:2987).
    /// The `plan` node travels as the encoded form of [`plan_node_to_value`]
    /// and `amls_values_map` as the list of its values dicts (each one carries
    /// its aml as ids, see the status file).
    pub async fn _prepare_reconciliation_plan(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let plan: Value = p.get("plan", Value::Null)?;
        let amls_values_map: Value = p.get("amls_values_map", Value::Null)?;
        let shadowed_aml_values: Option<Value> = p.opt("shadowed_aml_values")?;
        p.done()?;
        let plan_node = plan_node_of(recs, &plan)?;
        let mut map: HashMap<Id, Value> = HashMap::new();
        for values in amls_values_map.as_slice().unwrap_or(&[]) {
            let id = values_aml_id(values)?;
            map.insert(id, values.clone());
        }
        let all_results =
            prepare_reconciliation_plan_impl(recs, &plan_node, &map, shadowed_aml_values.as_ref()).await?;
        Ok(Ret::Value(Value::from_vec(all_results)))
    }
}

// ---------------------------------------------------------------------------
// `_check_amls_exigibility_for_reconciliation` (account_move_line.py:3039).
// ---------------------------------------------------------------------------

method! {
    /// `_check_amls_exigibility_for_reconciliation(shadowed_aml_values=None)`:
    /// ensure the current journal items are eligible to be reconciled together.
    pub async fn _check_amls_exigibility_for_reconciliation(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let shadowed_aml_values: Option<Value> = p.opt("shadowed_aml_values")?;
        p.done()?;
        // not_reconciled_partial_matching_numbers = set(self
        //     .filtered(lambda aml: not aml.reconciled and aml.matching_number
        //               and aml.matching_number.startswith('P'))
        //     .mapped('matching_number'))
        let partial_numbers: Vec<String> = {
            let partials = recs
                .filtered(|aml| {
                    Box::pin(async move {
                        let reconciled = aml.get("reconciled").await?.is_truthy();
                        let matching_number = aml.get("matching_number").await?;
                        let starts_with_p = matching_number
                            .as_str()
                            .map(|number| number.starts_with('P'))
                            .unwrap_or(false);
                        Ok(!reconciled && matching_number.is_truthy() && starts_with_p)
                    })
                })
                .await?;
            let mut numbers = Vec::new();
            for value in partials.mapped("matching_number").await? {
                if let Some(number) = value.as_str() {
                    if !numbers.iter().any(|seen| seen == number) {
                        numbers.push(number.to_string());
                    }
                }
            }
            numbers
        };
        // self = self.filtered(lambda aml: not aml.reconciled
        //                      or aml.matching_number not in not_reconciled_partial_matching_numbers)
        let numbers = partial_numbers.clone();
        let amls = recs
            .filtered(|aml| {
                let numbers = numbers.clone();
                Box::pin(async move {
                    let reconciled = aml.get("reconciled").await?.is_truthy();
                    let matching_number = aml.get("matching_number").await?;
                    let in_set = matching_number
                        .as_str()
                        .map(|number| numbers.iter().any(|seen| seen == number))
                        .unwrap_or(false);
                    Ok(!reconciled || !in_set)
                })
            })
            .await?;
        if amls.is_empty() {
            return Ok(Ret::None);
        }
        for aml in amls.iter() {
            if aml.get("reconciled").await?.is_truthy() {
                return Err(OdooError::user(
                    "You are trying to reconcile some entries that are already reconciled.",
                ));
            }
        }
        for aml in amls.iter() {
            if aml.get("parent_state").await? == v!("cancel") {
                return Err(OdooError::user("You can not reconcile cancelled entries."));
            }
        }
        // accounts = self.mapped(lambda x: x._get_reconciliation_aml_field_value('account_id', ...))
        let mut account_ids: Vec<Id> = Vec::new();
        for aml in amls.iter() {
            let value = recon_field_value(&aml, "account_id", shadowed_aml_values.as_ref()).await?;
            for id in ids_of_value(&value) {
                if !account_ids.contains(&id) {
                    account_ids.push(id);
                }
            }
        }
        if account_ids.len() > 1 {
            let accounts = recs.model("account.account").browse(account_ids);
            let names = accounts
                .mapped("display_name")
                .await?
                .iter()
                .map(Value::to_string)
                .collect::<Vec<_>>()
                .join(", ");
            return Err(OdooError::user(format!(
                "Entries are not from the same account: {names}",
            )));
        }
        // if len(self.company_id.root_id) > 1
        let companies = amls.recs("company_id").await?;
        if companies.recs("root_id").await?.len() > 1 {
            let names = companies
                .mapped("display_name")
                .await?
                .iter()
                .map(Value::to_string)
                .collect::<Vec<_>>()
                .join(", ");
            return Err(OdooError::user(format!(
                "Entries don't belong to the same company: {names}",
            )));
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// `_optimize_reconciliation_plan` (account_move_line.py:3071) â€” `@api.model`.
// ---------------------------------------------------------------------------

/// `def process_amls(amls)` â€” the inner helper of
/// `_optimize_reconciliation_plan`: sort the amls of a group and split them by
/// currency.
async fn optimize_process_amls(
    recs: &Records,
    amls: &Records,
    shadowed_aml_values: Option<&Value>,
) -> OdooResult<PlanNode> {
    let reduced_line_sorting = recs
        .env()
        .context()
        .get("reduced_line_sorting")
        .map_or(false, Value::is_truthy);
    // sorted_amls = amls.sorted(key=lambda aml: (
    //     aml.date_maturity or aml.date,
    //     aml.currency_id,
    //     [aml.amount_currency,]
    //     [aml.balance,]
    // ))
    let shadowed = shadowed_aml_values;
    let sorted_amls = amls
        .sorted_by(
            |aml| {
                Box::pin(async move {
                    let date_maturity = recon_field_value(&aml, "date_maturity", shadowed).await?;
                    let date = recon_field_value(&aml, "date", shadowed).await?;
                    let currency_id = recon_field_value(&aml, "currency_id", shadowed).await?;
                    let mut key = vec![
                        if date_maturity.is_truthy() { date_maturity } else { date },
                        currency_id,
                    ];
                    if !reduced_line_sorting {
                        key.push(recon_field_value(&aml, "amount_currency", shadowed).await?);
                        key.push(recon_field_value(&aml, "balance", shadowed).await?);
                    }
                    Ok(sort_key(key))
                })
            },
            false,
        )
        .await?;
    // currencies = sorted_amls.mapped(lambda x: x.currency_id): the union of
    // the currency values (an empty recordset contributes nothing, like the
    // Python union of recordsets)
    let mut currencies: Vec<Value> = Vec::new();
    for aml in sorted_amls.iter() {
        let value = recon_field_value(&aml, "currency_id", shadowed_aml_values).await?;
        if value.is_truthy() && !currencies.contains(&value) {
            currencies.push(value);
        }
    }
    let aml_ids: Vec<Id> = sorted_amls.ids().to_vec();
    let mut nodes: Vec<PlanNode> = Vec::new();
    if currencies.len() != 1 {
        for currency in &currencies {
            let currency = currency.clone();
            let shadowed = shadowed_aml_values.cloned();
            let amls_in_currency = sorted_amls
                .filtered(|aml| {
                    let currency = currency.clone();
                    let shadowed = shadowed.clone();
                    Box::pin(async move {
                        let value = recon_field_value(&aml, "currency_id", shadowed.as_ref()).await?;
                        Ok(value == currency)
                    })
                })
                .await?;
            nodes.push(PlanNode {
                aml_ids: amls_in_currency.ids().to_vec(),
                amls: amls_in_currency,
                nodes: Vec::new(),
                partials: recs.model("account.move.line"),
            });
        }
    }
    Ok(PlanNode { amls: sorted_amls, aml_ids, nodes, partials: recs.model("account.move.line") })
}

/// `def process_children(children)` â€” the inner helper of
/// `_optimize_reconciliation_plan`: one plan node per child, the union of the
/// child amls.
async fn optimize_process_children(
    recs: &Records,
    children: &[PlanItem],
    shadowed_aml_values: Option<&Value>,
) -> OdooResult<PlanNode> {
    let mut node = PlanNode {
        amls: recs.model("account.move.line"),
        aml_ids: Vec::new(),
        nodes: Vec::new(),
        partials: recs.model("account.move.line"),
    };
    for child in children {
        if let Some(results) = optimize_process_leaf(recs, child, shadowed_aml_values).await? {
            for id in &results.aml_ids {
                if !node.aml_ids.contains(id) {
                    node.aml_ids.push(id.clone());
                }
            }
            node.nodes.push(results);
        }
    }
    node.amls = recs.browse(node.aml_ids.clone());
    Ok(node)
}

/// `def process_leaf(item)` â€” the inner helper of
/// `_optimize_reconciliation_plan`: a recordset goes to `process_amls`, a list
/// to `process_children`; a falsy item gives nothing.
fn optimize_process_leaf<'a>(
    recs: &'a Records,
    item: &'a PlanItem,
    shadowed_aml_values: Option<&'a Value>,
) -> Pin<Box<dyn Future<Output = OdooResult<Option<PlanNode>>> + Send + 'a>> {
    Box::pin(async move {
        match item {
            PlanItem::Amls(amls) if amls.is_empty() => Ok(None),
            PlanItem::Group(children) if children.is_empty() => Ok(None),
            PlanItem::Amls(amls) => Ok(Some(optimize_process_amls(recs, amls, shadowed_aml_values).await?)),
            PlanItem::Group(children) => {
                Ok(Some(optimize_process_children(recs, children, shadowed_aml_values).await?))
            }
        }
    })
}

/// The body of `_optimize_reconciliation_plan(reconciliation_plan,
/// shadowed_aml_values)`: decode the initial reconciliation plan, sort and
/// split the amls by currency, and check they are eligible to be reconciled
/// together.
///
/// :return: (the plan nodes, the recordset of all the amls of the plan)
pub(crate) async fn optimize_reconciliation_plan_impl(
    recs: &Records,
    reconciliation_plan: &[PlanItem],
    shadowed_aml_values: Option<&Value>,
) -> OdooResult<(Vec<PlanNode>, Records)> {
    let mut plan_list: Vec<PlanNode> = Vec::new();
    let mut all_aml_ids: Vec<Id> = Vec::new();
    for item in reconciliation_plan {
        let plan_node = optimize_process_leaf(recs, item, shadowed_aml_values).await?;
        let Some(plan_node) = plan_node else { continue };
        if !plan_node.has_amls() {
            continue;
        }
        // Check the amls to be reconciled all together.
        let kwargs = shadowed_kwargs(shadowed_aml_values);
        recs
            .call(
                "_check_amls_exigibility_for_reconciliation",
                &[ids_value(&plan_node.amls)],
                &kwargs,
            )
            .await?;
        for id in &plan_node.aml_ids {
            if !all_aml_ids.contains(id) {
                all_aml_ids.push(id.clone());
            }
        }
        plan_list.push(plan_node);
    }
    Ok((plan_list, recs.browse(all_aml_ids)))
}

method! {
    /// `_optimize_reconciliation_plan(reconciliation_plan,
    /// shadowed_aml_values=None)` â€” `@api.model` (account_move_line.py:3071).
    /// The plan items travel as ids ([`plan_items_of`]); the result is the
    /// `(plan_list, all_aml_ids)` tuple, the nodes encoded by
    /// [`plan_node_to_value`] and the recordset as ids.
    pub async fn _optimize_reconciliation_plan(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let reconciliation_plan: Value = p.get("reconciliation_plan", Value::Null)?;
        let shadowed_aml_values: Option<Value> = p.opt("shadowed_aml_values")?;
        p.done()?;
        let items = plan_items_of(recs, &reconciliation_plan)?;
        let (plan_list, all_aml_ids) =
            optimize_reconciliation_plan_impl(recs, &items, shadowed_aml_values.as_ref()).await?;
        Ok(Ret::Value(Value::Tuple(vec![
            Value::from_vec(plan_list.iter().map(plan_node_to_value).collect::<Vec<_>>()),
            ids_value(&all_aml_ids),
        ])))
    }
}

// ---------------------------------------------------------------------------
// The hooks and drivers (account_move_line.py:3165-3201).
// ---------------------------------------------------------------------------

method! {
    /// `_reconcile_pre_hook()` (account_move_line.py:3165): the invoices that
    /// are not paid yet and the ones already in payment, to track the
    /// invoice's state around the reconciliation. The recordsets travel as ids
    /// in the returned dict (contract Â§14).
    pub async fn _reconcile_pre_hook(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let invoices = recs
            .recs("move_id")
            .await?
            .filtered(|mv| {
                Box::pin(async move {
                    let ret = mv.call("is_invoice", &[Value::Bool(true)], &Object::new()).await?;
                    Ok(call_value(ret, "move.is_invoice")?.is_truthy())
                })
            })
            .await?;
        // 'not_paid_invoices': invoices.filtered(lambda inv: inv.payment_state not in ('paid', 'in_payment')),
        let not_paid_invoices = invoices
            .filtered(|inv| {
                Box::pin(async move {
                    let payment_state = inv.get("payment_state").await?;
                    Ok(payment_state != v!("paid") && payment_state != v!("in_payment"))
                })
            })
            .await?;
        // 'in_payment_invoices': invoices.filtered(lambda inv: inv.payment_state == 'in_payment'),
        let in_payment_invoices = invoices
            .filtered(|inv| {
                Box::pin(async move { Ok(inv.get("payment_state").await? == v!("in_payment")) })
            })
            .await?;
        Ok(Ret::Value(Value::Object(vals! {
            "not_paid_invoices": ids_value(&not_paid_invoices),
            "in_payment_invoices": ids_value(&in_payment_invoices),
        })))
    }
}

method! {
    /// `_reconcile_post_hook(data)` (account_move_line.py:3172): call the
    /// paid-hook of the invoices that became paid. The `data` dict carries the
    /// two invoice recordsets of `_reconcile_pre_hook` as ids.
    pub async fn _reconcile_post_hook(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let data: Value = p.get("data", Value::Null)?;
        p.done()?;
        let not_paid_invoices = recs
            .model("account.move")
            .browse(ids_of_value(dict_get(&data, "not_paid_invoices")?));
        let in_payment_invoices = recs
            .model("account.move")
            .browse(ids_of_value(dict_get(&data, "in_payment_invoices")?));
        let newly_paid = not_paid_invoices
            .filtered(|inv| {
                Box::pin(async move {
                    let payment_state = inv.get("payment_state").await?;
                    Ok(payment_state == v!("paid") || payment_state == v!("in_payment"))
                })
            })
            .await?;
        let paid = in_payment_invoices
            .filtered(|inv| {
                Box::pin(async move { Ok(inv.get("payment_state").await? == v!("paid")) })
            })
            .await?;
        let combined = newly_paid.concat_one(&paid)?;
        combined.call("_invoice_paid_hook", &[], &Object::new()).await?;
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// `_reconcile_plan` / `_reconcile_plan_with_sync`
// (account_move_line.py:3179-3375).
// ---------------------------------------------------------------------------

method! {
    /// `_reconcile_plan(reconciliation_plan)` â€” `@api.model`
    /// (account_move_line.py:3179): reconcile the amls following the
    /// reconciliation plan. The plan items travel as ids ([`plan_items_of`]).
    #[allow(unreachable_code)]
    pub async fn _reconcile_plan(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let reconciliation_plan: Value = p.get("reconciliation_plan", Value::Null)?;
        p.done()?;
        // ==== Prepare the reconciliation ====
        // Batch the amls all together to know what should be reconciled and when.
        let plan_items = plan_items_of(recs, &reconciliation_plan)?;
        let (plan_list, all_amls) = optimize_reconciliation_plan_impl(recs, &plan_items, None).await?;
        let all_moves = all_amls.recs("move_id").await?;
        let move_container = Value::Object(vals! {"records": ids_value(&all_moves)});
        let _ = &plan_list;
        // Python: `with all_amls.move_id._check_balanced(move_container),
        // all_amls.move_id._sync_dynamic_lines(move_container):` â€” the two
        // context managers cannot be entered through the dynamic-call boundary.
        let _ = &move_container;
        todo!(
            "TODO(port): account_move_line.py:3199 uses account.move._check_balanced (contextmanager, \
             account_move.py:2969, unit account-mdl-account_move_3) and account.move._sync_dynamic_lines \
             (contextmanager, account_move.py:3870, unit account-mdl-account_move_4); the guarded body \
             below runs `_reconcile_plan_with_sync` once they can be entered"
        );
        #[allow(unreachable_code)]
        {
            let plan_list_value =
                Value::from_vec(plan_list.iter().map(plan_node_to_value).collect::<Vec<_>>());
            recs
                .call(
                    "_reconcile_plan_with_sync",
                    &[plan_list_value, ids_value(&all_amls)],
                    &Object::new(),
                )
                .await?;
        }
        Ok(Ret::None)
    }
}

/// `def is_line_reconciled(aml, has_multiple_currencies)` â€” the inner helper
/// of `_reconcile_plan_with_sync`: check if the journal item passed as
/// parameter is now fully reconciled.
async fn is_line_reconciled(
    recs: &Records,
    aml: &Records,
    has_multiple_currencies: bool,
) -> OdooResult<bool> {
    let _ = recs;
    if aml.get("reconciled").await?.is_truthy() {
        return Ok(true);
    }
    let matched_debit_ids = aml.recs("matched_debit_ids").await?;
    let matched_credit_ids = aml.recs("matched_credit_ids").await?;
    if matched_debit_ids.is_empty() && matched_credit_ids.is_empty() {
        // Suppose a journal item having balance = 0 but an amount_currency
        // like an exchange difference.
        return Ok(false);
    }
    if has_multiple_currencies {
        let company_currency_id = aml.recs("company_currency_id").await?;
        let amount_residual = val_f64(&aml.get("amount_residual").await?, "amount_residual")?;
        Ok(super::helpers::currency_is_zero(&company_currency_id, amount_residual).await?)
    } else {
        let currency_id = aml.recs("currency_id").await?;
        let amount_residual_currency =
            val_f64(&aml.get("amount_residual_currency").await?, "amount_residual_currency")?;
        Ok(super::helpers::currency_is_zero(&currency_id, amount_residual_currency).await?)
    }
}

/// The body of `_reconcile_plan_with_sync(plan_list, all_amls)`
/// (account_move_line.py:3203). The `partials` of the plan nodes are filled
/// with the newly created `account.partial.reconcile` records, as the Python
/// code does on its dicts.
#[allow(unreachable_code)]
pub(crate) async fn reconcile_plan_with_sync_impl(
    recs: &Records,
    plan_list: &mut [PlanNode],
    all_amls: &Records,
) -> OdooResult<()> {
    // ==== Prefetch the fields all at once to speedup the reconciliation ====
    let _ = all_amls.recs("move_id").await?;
    let _ = all_amls.recs("matched_debit_ids").await?;
    let _ = all_amls.recs("matched_credit_ids").await?;

    // ==== Track the invoice's state to call the hook when they become paid ====
    let pre_hook_data = call_value(
        all_amls.call("_reconcile_pre_hook", &[], &Object::new()).await?,
        "_reconcile_pre_hook",
    )?;
    let not_paid_invoices = recs
        .model("account.move")
        .browse(ids_of_value(dict_get(&pre_hook_data, "not_paid_invoices")?));
    let in_payment_invoices = recs
        .model("account.move")
        .browse(ids_of_value(dict_get(&pre_hook_data, "in_payment_invoices")?));

    // ==== Collect amls data ====
    let mut aml_values_map: HashMap<Id, Value> = HashMap::new();
    for aml in all_amls.iter() {
        let id = aml.id()?;
        aml_values_map.insert(
            id.clone(),
            v!({
                "aml": id.to_value(),
                "amount_residual": aml.get("amount_residual").await?,
                "amount_residual_currency": aml.get("amount_residual_currency").await?,
                "parent_state": aml.get("parent_state").await?,
            }),
        );
    }

    // ==== Prepare the partials ====
    let mut partials_values_list: Vec<Object> = Vec::new();
    let mut exchange_diff_values_list: Vec<Value> = Vec::new();
    let mut all_plan_results: Vec<Vec<Value>> = Vec::new();
    // exchange_account_per_move: a dict keyed by moves in Python; the port
    // keys the object entries by the move id strings (see `record_key`).
    let mut exchange_account_per_move: HashMap<String, Value> = HashMap::new();
    let no_exchange_difference = recs
        .env()
        .context()
        .get("no_exchange_difference")
        .cloned()
        .unwrap_or(Value::Null);
    let no_exchange_difference_no_recursive = recs
        .env()
        .context()
        .get("no_exchange_difference_no_recursive")
        .cloned()
        .unwrap_or(v!(false));
    for plan in plan_list.iter_mut() {
        let ctx_recs = recs.with_context(vals! {
            "no_exchange_difference": no_exchange_difference.clone(),
            "no_exchange_difference_no_recursive": no_exchange_difference_no_recursive.clone(),
        });
        let plan_value = plan_node_to_value(plan);
        let map_value = Value::from_vec(aml_values_map.values().cloned().collect::<Vec<_>>());
        let ret = ctx_recs
            .call("_prepare_reconciliation_plan", &[plan_value, map_value], &Object::new())
            .await?;
        let plan_results = match ret {
            Ret::Value(Value::Array(items)) => items,
            _ => {
                return Err(OdooError::internal(
                    "_prepare_reconciliation_plan did not return a list of results",
                ))
            }
        };
        all_plan_results.push(plan_results.clone());
        for results in &plan_results {
            let partial_values = dict_get(results, "partial_values")?;
            partials_values_list.push(Object::from_value(partial_values)?);
            // exchange_values = results.get('exchange_values')
            let exchange_values = dict_get_opt(results, "exchange_values").unwrap_or(Value::Bool(false));
            let line_ids = exchange_values
                .as_object()
                .and_then(|values| values.get("move_values"))
                .and_then(|mv| mv.as_object())
                .and_then(|values| values.get("line_ids"))
                .cloned()
                .unwrap_or(Value::Bool(false));
            if exchange_values.is_truthy() && line_ids.is_truthy() {
                exchange_diff_values_list.push(exchange_values.clone());
                // exchange_values['move_values']['line_ids'][1][2]['account_id']
                let move_values = dict_get(&exchange_values, "move_values")?;
                let line_ids_commands = dict_get(move_values, "line_ids")?;
                let second_command = list_idx(line_ids_commands, 1)?;
                let command_vals = list_idx(&second_command, 2)?;
                let exchange_account_id = dict_get(&command_vals, "account_id")?.clone();
                // for move in (results['debit_aml'] + results['credit_aml']).move_id
                let debit_aml = recs_of_value(dict_get(results, "debit_aml")?, recs);
                let credit_aml = recs_of_value(dict_get(results, "credit_aml")?, recs);
                let both = debit_aml.concat_one(&credit_aml)?;
                for mv in both.recs("move_id").await?.iter() {
                    exchange_account_per_move.insert(record_key(&mv), exchange_account_id.clone());
                }
            }
        }
    }

    // ==== Create the partials ====
    let partials = recs.model("account.partial.reconcile").create(partials_values_list).await?;
    if recs.env().context().get("add_caba_vals").map_or(false, Value::is_truthy) {
        partials.call("_set_draft_caba_move_vals", &[], &Object::new()).await?;
    }
    let mut start_range = 0usize;
    for (plan, plan_results) in plan_list.iter_mut().zip(all_plan_results.iter()) {
        let size = plan_results.len();
        plan.partials = partials.slice(start_range, Some(start_range + size));
        start_range += size;
    }

    // ==== Create the partial exchange journal entries ====
    let exchange_moves = call_recs(
        recs
            .call(
                "_create_exchange_difference_moves",
                &[Value::from_vec(exchange_diff_values_list.clone())],
                &Object::new(),
            )
            .await?,
        &recs.model("account.move"),
    )?;
    let mut used_exchange_moves: Vec<Records> = Vec::new();
    let mut used_partials: Vec<Records> = Vec::new();
    for partial in partials.iter() {
        for exchange_move in exchange_moves.iter() {
            let lines = exchange_move.recs("line_ids").await?;
            let mut linked_ids: Vec<Id> = Vec::new();
            for line in lines.iter() {
                linked_ids.extend(ids_of_value(&line.get("reconciled_lines_ids").await?));
            }
            let linked_move_lines = recs.browse(linked_ids);
            let debit_move_id = partial.recs("debit_move_id").await?;
            let credit_move_id = partial.recs("credit_move_id").await?;
            let is_linked = linked_move_lines
                .iter()
                .any(|line| &line == &debit_move_id || &line == &credit_move_id);
            let exchange_move_unused = !used_exchange_moves.iter().any(|used| *used == exchange_move);
            let partial_unused = !used_partials.iter().any(|used| *used == partial);
            if is_linked && exchange_move_unused && partial_unused {
                partial.set("exchange_move_id", ids_value(&exchange_move)).await?;
                used_exchange_moves.push(exchange_move.clone());
                used_partials.push(partial.clone());
            }
        }
    }

    // ==== Create entries for cash basis taxes ====
    async fn is_cash_basis_needed(_recs: &Records, amls: &Records) -> OdooResult<bool> {
        // any(amls.company_id.mapped('tax_exigibility'))
        let mut any_exigibility = false;
        for company in amls.recs("company_id").await?.iter() {
            if company.get("tax_exigibility").await?.is_truthy() {
                any_exigibility = true;
            }
        }
        // amls.account_id.account_type in ('asset_receivable', 'liability_payable')
        let accounts = amls.recs("account_id").await?;
        let in_types = if accounts.len() == 1 {
            let account_type = accounts.get("account_type").await?.to_string();
            account_type == "asset_receivable" || account_type == "liability_payable"
        } else {
            // Python multi-reads the field into a list, which is never in the
            // tuple; an empty recordset reads as `False`.
            false
        };
        Ok(any_exigibility && in_types)
    }

    if !recs.env().context().get("move_reverse_cancel").map_or(false, Value::is_truthy)
        && !recs.env().context().get("no_cash_basis").map_or(false, Value::is_truthy)
    {
        for plan in plan_list.iter() {
            if is_cash_basis_needed(recs, &plan.amls).await? {
                let mut ctx = Object::new();
                ctx.insert(
                    "no_exchange_difference_no_recursive".to_string(),
                    Value::Bool(false),
                );
                let mut per_move = Object::new();
                for (key, value) in &exchange_account_per_move {
                    per_move.insert(key.clone(), value.clone());
                }
                ctx.insert("exchange_account_per_move".to_string(), Value::Object(per_move));
                plan.partials
                    .with_context(ctx)
                    .call("_create_tax_cash_basis_moves", &[], &Object::new())
                    .await?;
                plan.partials
                    .call("_set_draft_caba_move_vals", &[], &Object::new())
                    .await?;
            }
        }
    }

    // ==== Prepare full reconcile creation ====
    // First, we need to find all sub-set of amls that are candidates for a full.
    let mut full_batches: Vec<(Records, bool)> = Vec::new();
    let mut all_aml_ids: Vec<Id> = Vec::new();
    let number2lines = call_value(
        all_amls.call("_reconciled_by_number", &[], &Object::new()).await?,
        "_reconciled_by_number",
    )?;
    for plan in plan_list.iter() {
        for aml in plan.amls.iter() {
            let aml_id = aml.id()?;
            let entry = aml_values_map
                .get(&aml_id)
                .ok_or_else(|| OdooError::internal(format!("KeyError: {aml_id:?} not in aml_values_map")))?;
            if entry
                .as_object()
                .map_or(false, |values| values.contains_key("full_batch_index"))
            {
                continue;
            }
            let involved_amls =
                super::misc::filter_reconciled_by_number_impl(&plan.amls, &number2lines).await?;
            for id in involved_amls.ids() {
                if !all_aml_ids.contains(id) {
                    all_aml_ids.push(id.clone());
                }
            }
            let full_batch_index = full_batches.len();
            let has_multiple_currencies = involved_amls.recs("currency_id").await?.len() > 1;
            let mut is_fully_reconciled = true;
            for involved_aml in involved_amls.iter() {
                if !is_line_reconciled(recs, &involved_aml, has_multiple_currencies).await? {
                    is_fully_reconciled = false;
                }
            }
            full_batches.push((involved_amls.clone(), is_fully_reconciled));
            for involved_aml in involved_amls.iter() {
                let involved_id = involved_aml.id()?;
                if let Some(entry) = aml_values_map.get_mut(&involved_id) {
                    if let Value::Object(values) = entry {
                        values
                            .insert("full_batch_index".to_string(), Value::Int(full_batch_index as i64));
                    }
                }
            }
        }
    }

    // ==== Prefetch the fields all at once to speedup the reconciliation ====
    let all_amls = recs.browse(all_aml_ids);
    let _ = all_amls.recs("move_id").await?;
    let _ = all_amls.recs("matched_debit_ids").await?;
    let _ = all_amls.recs("matched_credit_ids").await?;

    // ==== Create the full reconcile ====
    let mut full_reconcile_values_list: Vec<Object> = Vec::new();
    let mut full_reconcile_full_batch_index: Vec<usize> = Vec::new();
    for (full_batch_index, (amls, is_fully_reconciled)) in full_batches.iter().enumerate() {
        let matched_debit_ids = amls.recs("matched_debit_ids").await?;
        let matched_credit_ids = amls.recs("matched_credit_ids").await?;
        let involved_partials = matched_debit_ids.concat_one(&matched_credit_ids)?;
        if *is_fully_reconciled {
            let mut partial_links = Vec::new();
            for partial in involved_partials.iter() {
                if let Some(id) = partial.ids().first().and_then(Id::as_i64) {
                    partial_links.push(command_triple(Command::Link, id, v!(0)));
                }
            }
            let mut line_links = Vec::new();
            for aml in amls.iter() {
                if let Some(id) = aml.ids().first().and_then(Id::as_i64) {
                    line_links.push(command_triple(Command::Link, id, v!(0)));
                }
            }
            full_reconcile_values_list.push(vals! {
                "partial_reconcile_ids": Value::from_vec(partial_links),
                "reconciled_line_ids": Value::from_vec(line_links),
            });
            full_reconcile_full_batch_index.push(full_batch_index);
        }
    }
    recs.model("account.full.reconcile").create(full_reconcile_values_list).await?;

    // === Cash basis rounding autoreconciliation ===
    // In case a cash basis rounding difference line got created for the
    // transition account, we reconcile it with the corresponding lines on the
    // cash basis moves (so that it reaches full reconciliation and creates an
    // exchange difference entry for this account as well). Python reads
    // `full_batch.get('caba_lines_to_reconcile')`, a key that is never set on
    // the batches of this file: the block below is unreachable in Python too.
    for (_amls, _is_fully_reconciled) in full_batches.iter() {
        let caba_lines_to_reconcile: Option<Value> = None;
        let Some(_caba) = caba_lines_to_reconcile.filter(|value| value.is_truthy()) else {
            continue;
        };
        todo!(
            "TODO(port): account_move_line.py:3360 caba_lines_to_reconcile is never set in the \
             Python file, this block is unreachable as written"
        );
    }

    // ==== Call the post hook ====
    all_amls
        .call(
            "_reconcile_post_hook",
            &[Value::Object(vals! {
                "not_paid_invoices": ids_value(&not_paid_invoices),
                "in_payment_invoices": ids_value(&in_payment_invoices),
            })],
            &Object::new(),
        )
        .await?;
    Ok(())
}

method! {
    /// `_reconcile_plan_with_sync(plan_list, all_amls)`
    /// (account_move_line.py:3203). The plan nodes travel as the encoded form
    /// of [`plan_node_to_value`], `all_amls` as ids; the partials attached to
    /// the nodes during the sync are local to the call, as in Python.
    #[allow(unreachable_code)]
    pub async fn _reconcile_plan_with_sync(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let plan_list_value: Value = p.get("plan_list", Value::Null)?;
        let all_amls_value: Value = p.get("all_amls", Value::Null)?;
        p.done()?;
        let mut plan_list = Vec::new();
        for node_value in plan_list_value.as_slice().unwrap_or(&[]) {
            plan_list.push(plan_node_of(recs, node_value)?);
        }
        let all_amls = recs_of_value(&all_amls_value, recs);
        reconcile_plan_with_sync_impl(recs, &mut plan_list, &all_amls).await?;
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// The exchange difference entries (account_move_line.py:3377-3543).
// ---------------------------------------------------------------------------

/// `_get_exchange_journal(company)` (account_move_line.py:3377): the journal
/// to book the exchange differences of ``company`` in.
pub(crate) async fn get_exchange_journal_impl(
    _recs: &Records,
    company: &Records,
) -> OdooResult<Records> {
    company.recs("currency_exchange_journal_id").await
}

method! {
    /// `_get_exchange_journal(company)` (account_move_line.py:3377). The
    /// company travels as ids (contract Â§14).
    pub async fn _get_exchange_journal(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let company: Value = p.get("company", Value::Null)?;
        p.done()?;
        let company = recs.model("res.company").browse(ids_of_value(&company));
        Ok(Ret::Records(get_exchange_journal_impl(recs, &company).await?))
    }
}

/// `_get_exchange_account(company, amount)` (account_move_line.py:3380): the
/// expense account for a loss, the income account for a gain.
pub(crate) async fn get_exchange_account_impl(
    _recs: &Records,
    company: &Records,
    amount: f64,
) -> OdooResult<Records> {
    if amount > 0.0 {
        return company.recs("expense_currency_exchange_account_id").await;
    }
    company.recs("income_currency_exchange_account_id").await
}

method! {
    /// `_get_exchange_account(company, amount)` (account_move_line.py:3380).
    /// The company travels as ids (contract Â§14).
    pub async fn _get_exchange_account(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let company: Value = p.get("company", Value::Null)?;
        let amount: f64 = p.get("amount", 0.0)?;
        p.done()?;
        let company = recs.model("res.company").browse(ids_of_value(&company));
        Ok(Ret::Records(get_exchange_account_impl(recs, &company, amount).await?))
    }
}

/// The body of `_prepare_exchange_difference_move_vals(amounts_list, company,
/// exchange_date, **kwargs)` (account_move_line.py:3385): prepare the values
/// to create later the exchange difference journal entry. The
/// `exchange_account_per_move` context entry is an object keyed by move id
/// strings (a dict keyed by moves in Python, see the status file); the
/// returned `'to_reconcile'` entries are `(line ids, sequence)` pairs.
pub(crate) async fn prepare_exchange_difference_move_vals_impl(
    recs: &Records,
    amounts_list: &[Value],
    company_arg: Option<&Records>,
    exchange_date: &Value,
    kwargs: &Object,
) -> OdooResult<Option<Value>> {
    // company = ((self.move_id.filtered(is_invoice(True)) or self.move_id).company_id
    //            or company)[:1]
    let moves = recs.recs("move_id").await?;
    let invoice_moves = moves
        .filtered(|mv| {
            Box::pin(async move {
                let ret = mv.call("is_invoice", &[Value::Bool(true)], &Object::new()).await?;
                Ok(call_value(ret, "move.is_invoice")?.is_truthy())
            })
        })
        .await?;
    let base = if !invoice_moves.is_empty() { invoice_moves } else { moves };
    let mut company = base.recs("company_id").await?;
    if company.is_empty() {
        company = company_arg.cloned().unwrap_or_else(|| recs.model("res.company"));
    }
    let company = company.slice(0, Some(1));
    if company.is_empty() {
        return Ok(None);
    }

    let journal = get_exchange_journal_impl(recs, &company).await?;
    // accounting_exchange_date = journal.with_context(move_date=exchange_date).accounting_date
    //     if journal else date.min
    let accounting_exchange_date = if !journal.is_empty() {
        journal
            .with_context(vals! {"move_date": exchange_date.clone()})
            .get("accounting_date")
            .await?
    } else {
        Value::from(chrono::NaiveDate::MIN)
    };

    let mut move_vals = vals! {
        "move_type": "entry",
        "name": "/", // do not trigger the compute name before posting as it will most likely be posted immediately after
        "date": accounting_exchange_date,
        "journal_id": m2o_id_value(&journal),
        "line_ids": v!([]),
        "always_tax_exigible": true,
    };

    // exchange_account_per_move: a dict keyed by moves in Python; the port
    // reads an object keyed by the move id strings (see the status file).
    let exchange_account_per_move = recs
        .env()
        .context()
        .get("exchange_account_per_move")
        .cloned()
        .unwrap_or_else(|| v!({}));
    let mut to_reconcile: Vec<Value> = Vec::new();
    let mut refs: Vec<String> = Vec::new();
    for (line, amounts) in recs.iter().zip(amounts_list.iter()) {
        let move_id = line.recs("move_id").await?;
        let move_name = move_id.get("name").await?;
        if move_name.is_truthy() {
            let name = move_name.to_string();
            if !refs.contains(&name) {
                refs.push(name);
            }
        }
        // move_vals['date'] = max(move_vals['date'], line.date)
        let line_date = line.get("date").await?;
        let current_date = move_vals.get("date").cloned().unwrap_or(Value::Null);
        let new_date = match line_date.py_cmp(&current_date) {
            Some(Ordering::Greater) => line_date,
            _ => current_date,
        };
        move_vals.insert("date".to_string(), new_date);

        let amount_residual;
        let amount_residual_currency;
        let amount_residual_to_fix;
        if amounts.as_object().map_or(false, |values| values.contains_key("amount_residual")) {
            amount_residual = val_f64(dict_get(amounts, "amount_residual")?, "amount_residual")?;
            let line_currency = line.recs("currency_id").await?;
            let company_currency = line.recs("company_id").await?.recs("currency_id").await?;
            amount_residual_currency = if line_currency == company_currency { amount_residual } else { 0.0 };
            amount_residual_to_fix = amount_residual;
            let company_currency_id = line.recs("company_currency_id").await?;
            if super::helpers::currency_is_zero(&company_currency_id, amount_residual).await? {
                continue;
            }
        } else if amounts
            .as_object()
            .map_or(false, |values| values.contains_key("amount_residual_currency"))
        {
            amount_residual = 0.0;
            amount_residual_currency =
                val_f64(dict_get(amounts, "amount_residual_currency")?, "amount_residual_currency")?;
            amount_residual_to_fix = amount_residual_currency;
            let line_currency = line.recs("currency_id").await?;
            if super::helpers::currency_is_zero(&line_currency, amount_residual_currency).await? {
                continue;
            }
        } else {
            continue;
        }

        // exchange_line_account_id = exchange_account_per_move.get(line.move_id)
        //     or self._get_exchange_account(company, amount_residual_to_fix).id
        let exchange_account_id = match exchange_account_per_move
            .as_object()
            .and_then(|values| values.get(&record_key(&move_id)))
            .filter(|value| value.is_truthy())
            .cloned()
        {
            Some(id) => id,
            None => m2o_id_value(&get_exchange_account_impl(recs, &company, amount_residual_to_fix).await?),
        };

        let fiscal_position = move_id.recs("fiscal_position_id").await?;
        let exchange_account_id = if !fiscal_position.is_empty() {
            let original = recs.model("account.account").browse(ids_of_value(&exchange_account_id));
            let mapped_account = call_recs(
                fiscal_position.call("map_account", &[ids_value(&original)], &Object::new()).await?,
                &recs.model("account.account"),
            )?;
            if !mapped_account.is_empty() {
                mapped_account.id()?.to_value()
            } else {
                exchange_account_id
            }
        } else {
            exchange_account_id
        };

        let sequence = move_vals
            .get("line_ids")
            .and_then(|line_ids| line_ids.as_slice())
            .map(<[Value]>::len)
            .unwrap_or(0) as i64;
        let currency_id = m2o_id_value(&line.recs("currency_id").await?);
        let partner_id = m2o_id_value(&line.recs("partner_id").await?);
        let account_id = m2o_id_value(&line.recs("account_id").await?);
        let full_reconcile_id = m2o_id_value(&line.recs("full_reconcile_id").await?);
        let reconciled_line_ids = Value::from_vec(vec![command_triple(
            Command::Set,
            0,
            Value::from_vec(line.ids().iter().map(Id::to_value)),
        )]);
        let mut line_vals = vec![
            vals! {
                "name": "Currency exchange rate difference",
                "debit": if amount_residual < 0.0 { Value::from(-amount_residual) } else { v!(0.0) },
                "credit": if amount_residual > 0.0 { Value::from(amount_residual) } else { v!(0.0) },
                "amount_currency": Value::from(-amount_residual_currency),
                "full_reconcile_id": full_reconcile_id,
                "account_id": account_id.clone(),
                "currency_id": currency_id.clone(),
                "partner_id": partner_id.clone(),
                "sequence": sequence,
                "reconciled_lines_ids": reconciled_line_ids,
            },
            vals! {
                "name": "Currency exchange rate difference",
                "debit": if amount_residual > 0.0 { Value::from(amount_residual) } else { v!(0.0) },
                "credit": if amount_residual < 0.0 { Value::from(-amount_residual) } else { v!(0.0) },
                "amount_currency": Value::from(amount_residual_currency),
                "account_id": exchange_account_id,
                "currency_id": currency_id,
                "partner_id": partner_id,
                "sequence": sequence + 1,
            },
        ];

        if kwargs
            .get("exchange_analytic_distribution")
            .map_or(false, |value| value.is_truthy())
        {
            if let Some(second) = line_vals.get_mut(1) {
                second.insert(
                    "analytic_distribution".to_string(),
                    kwargs.get("exchange_analytic_distribution").cloned().unwrap_or(Value::Null),
                );
            }
        }

        let mut line_ids = move_vals
            .get("line_ids")
            .and_then(|line_ids| line_ids.as_slice())
            .map(<[Value]>::to_vec)
            .unwrap_or_default();
        for vals in line_vals {
            line_ids.push(command_triple(Command::Create, 0, Value::Object(vals)));
        }
        move_vals.insert("line_ids".to_string(), Value::from_vec(line_ids));
        to_reconcile.push(Value::from_vec(vec![ids_value(&line), Value::Int(sequence)]));
    }

    // move_vals['ref'] = ','.join(refs) or None
    let reference = if refs.is_empty() { Value::Null } else { Value::from(refs.join(",")) };
    move_vals.insert("ref".to_string(), reference);

    Ok(Some(Value::Object(vals! {
        "move_values": Value::Object(move_vals),
        "to_reconcile": Value::from_vec(to_reconcile),
    })))
}

method! {
    /// `_prepare_exchange_difference_move_vals(amounts_list, company=None,
    /// exchange_date=None, **kwargs)` (account_move_line.py:3385). The company
    /// travels as ids; the result is `None` when there is no company.
    pub async fn _prepare_exchange_difference_move_vals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let amounts_list: Value = p.get("amounts_list", Value::Null)?;
        let company: Option<Value> = p.opt("company")?;
        let exchange_date: Option<Value> = p.opt("exchange_date")?;
        let (_rest_args, rest_kwargs) = p.remaining();
        let amounts = amounts_list
            .as_slice()
            .ok_or_else(|| OdooError::internal("amounts_list must be a list of dicts"))?
            .to_vec();
        let company = company.map(|value| recs.model("res.company").browse(ids_of_value(&value)));
        let exchange_date = exchange_date.unwrap_or(Value::Null);
        let result = prepare_exchange_difference_move_vals_impl(
            recs,
            &amounts,
            company.as_ref(),
            &exchange_date,
            &rest_kwargs,
        )
        .await?;
        Ok(Ret::from(result))
    }
}

method! {
    /// `_create_exchange_difference_moves(exchange_diff_values_list)` â€”
    /// `@api.model` (account_move_line.py:3491): create the exchange difference
    /// journal entries on the current journal items.
    pub async fn _create_exchange_difference_moves(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let exchange_diff_values_list: Value = p.get("exchange_diff_values_list", Value::Null)?;
        p.done()?;
        let items = exchange_diff_values_list
            .as_slice()
            .ok_or_else(|| OdooError::internal("exchange_diff_values_list must be a list"))?
            .to_vec();
        Ok(Ret::Records(create_exchange_difference_moves_impl(recs, &items).await?))
    }
}

/// The body of `_create_exchange_difference_moves` (account_move_line.py:3491).
pub(crate) async fn create_exchange_difference_moves_impl(
    recs: &Records,
    exchange_diff_values_list: &[Value],
) -> OdooResult<Records> {
    // early return to prevent endless recursive computation of reconcile plan
    if exchange_diff_values_list.is_empty() {
        return Ok(recs.model("account.move"));
    }

    let mut exchange_move_values_list: Vec<Object> = Vec::new();
    let mut journal_ids: Vec<i64> = Vec::new();
    for exchange_diff_values in exchange_diff_values_list {
        let move_values = dict_get(exchange_diff_values, "move_values")?;
        let move_vals = Object::from_value(move_values)?;
        let journal_id = dict_get(move_values, "journal_id")?.clone();
        exchange_move_values_list.push(move_vals);

        if !journal_id.is_truthy() {
            return Err(OdooError::user(
                "You have to configure the 'Exchange Gain or Loss Journal' in your company settings, \
                 to manage automatically the booking of accounting entries related to differences \
                 between exchange rates.",
            ));
        }
        if let Some(id) = journal_id.as_i64() {
            if !journal_ids.contains(&id) {
                journal_ids.push(id);
            }
        }
    }

    // ==== Check the config ====
    let journals = recs.model("account.journal").browse(Vec::from_iter(journal_ids.into_iter().map(Id::Db)));
    for journal in journals.iter() {
        let company = journal.recs("company_id").await?;
        if company.recs("expense_currency_exchange_account_id").await?.is_empty() {
            return Err(OdooError::user(
                "You should configure the 'Loss Exchange Rate Account' in your company settings, \
                 to manage automatically the booking of accounting entries related to differences \
                 between exchange rates.",
            ));
        }
        // `if not journal.company_id.income_currency_exchange_account_id.id:`
        let income = company.recs("income_currency_exchange_account_id").await?;
        if income.ids().first().and_then(Id::as_i64).is_none() {
            return Err(OdooError::user(
                "You should configure the 'Gain Exchange Rate Account' in your company settings, \
                 to manage automatically the booking of accounting entries related to differences \
                 between exchange rates.",
            ));
        }
    }

    // ==== Create the moves ====
    let exchange_moves = recs
        .model("account.move")
        .with_context(vals! {"no_exchange_difference": true, "move_reverse_cancel": false})
        .create(exchange_move_values_list)
        .await?;
    // The reconciliation of exchange moves is now dealt thanks to the
    // reconciled_lines_ids field

    // ==== See if the exchange moves need to be posted or not ====
    let mut exchange_moves_to_post = recs.model("account.move");
    for (exchange_move, exchange_diff_values) in exchange_moves.iter().zip(exchange_diff_values_list.iter()) {
        if dict_get(exchange_diff_values, "to_post")?.is_truthy() {
            exchange_moves_to_post = exchange_moves_to_post.concat_one(&exchange_move)?;
        }
    }
    if !exchange_moves_to_post.is_empty() {
        exchange_moves_to_post
            .with_context(vals! {"validate_analytic": false})
            .call("_post", &[Value::Bool(false)], &Object::new())
            .await?;
    }

    Ok(exchange_moves)
}

// ---------------------------------------------------------------------------
// The reconcile actions (account_move_line.py:3545-3584).
// ---------------------------------------------------------------------------

method! {
    /// `reconcile()` (account_move_line.py:3545): reconcile the current move
    /// lines all together.
    pub async fn reconcile(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs
            .call("_reconcile_plan", &[Value::from_vec(vec![ids_value(recs)])], &Object::new())
            .await?;
        Ok(Ret::None)
    }
}

method! {
    /// `remove_move_reconcile()` (account_move_line.py:3549): undo every
    /// reconciliation involving the lines in self, whatever the counterpart is.
    pub async fn remove_move_reconcile(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let matched_debit_ids = recs.recs("matched_debit_ids").await?;
        let matched_credit_ids = recs.recs("matched_credit_ids").await?;
        matched_debit_ids.concat_one(&matched_credit_ids)?.unlink().await?;
        Ok(Ret::None)
    }
}

method! {
    /// `action_unreconcile_match_entries()` (account_move_line.py:3553): the
    /// unreconcile action of the list view of the moves.
    pub async fn action_unreconcile_match_entries(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let active_ids = recs.env().context().get("active_ids").cloned();
        if active_ids.as_ref().map_or(false, Value::is_truthy) {
            let move_lines = recs
                .model("account.move.line")
                .browse(active_ids.as_ref().map(ids_of_value).unwrap_or_default());
            let move_lines = call_recs(
                move_lines.call("_all_reconciled_lines", &[], &Object::new()).await?,
                recs,
            )?;
            move_lines.call("remove_move_reconcile", &[], &Object::new()).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_reconcile_marked()` (account_move_line.py:3560): process the pending
    /// reconciliation of entries marked (i.e. during imports). The entries can
    /// be marked using the string `I*` as matching number where `*` can be
    /// anything. Once all the entries using identical numbers are posted, this
    /// function proceeds to do the real matching.
    pub async fn _reconcile_marked(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let mut temp_numbers: Vec<String> = Vec::new();
        for line in recs.iter() {
            let matching_number = line.get("matching_number").await?;
            if let Some(number) = matching_number.as_str() {
                if number.starts_with('I') && !temp_numbers.iter().any(|seen| seen == number) {
                    temp_numbers.push(number.to_string());
                }
            }
        }
        if !temp_numbers.is_empty() {
            let numbers = Value::from_vec(temp_numbers.iter().map(|number| Value::from(number.as_str())));
            let rows = recs
                ._read_group(
                    &v!([v!(["matching_number", "in", numbers])]),
                    &["matching_number".to_string(), "account_id".to_string()],
                    &["id:recordset".to_string()],
                    &[],
                    0,
                    None,
                    None,
                )
                .await?;
            let mut plan: Vec<Value> = Vec::new();
            for row in rows {
                // (_matching_number, _account, lines)
                let lines_value = list_idx(&row, 2)?;
                let lines = recs_of_value(&lines_value, recs);
                // if all(move.state == 'posted' for move in lines.move_id)
                let mut all_posted = true;
                for mv in lines.recs("move_id").await?.iter() {
                    if mv.get("state").await? != v!("posted") {
                        all_posted = false;
                    }
                }
                if all_posted {
                    plan.push(lines_value);
                }
            }
            recs.with_context(vals! {"no_exchange_difference": true, "no_cash_basis": true})
                .call("_reconcile_plan", &[Value::from_vec(plan)], &Object::new())
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_matched_move_ids()` (account_move_line.py:3582): a recordset with
    /// both `matched_debit_ids` and `matched_credit_ids`.
    pub async fn _get_matched_move_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let matched_debit_ids = recs.recs("matched_debit_ids").await?;
        let matched_credit_ids = recs.recs("matched_credit_ids").await?;
        Ok(Ret::Records(matched_debit_ids.union_one(&matched_credit_ids)?))
    }
}

