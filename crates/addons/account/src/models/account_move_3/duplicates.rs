//! The duplicated-reference detection of `AccountMove`
//! (`odoo/addons/account/models/account_move.py` lines 2194-2344): the
//! `duplicated_ref_ids` compute, the SQL scan for duplicates and the
//! `has_draft_move_duplicate` / `is_exact_move_duplicate` computes.

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_tools::sql::{SQL, SqlArg};

use super::helpers::{call_value, ids_of_value, is_purchase_document, is_sale_document};

/// The `(move_type -> compatible duplicate move types)` table of
/// `_fetch_duplicate_reference` (account_move.py:2241-2248). Python builds it
/// inline; the port keeps it as a constant, in the same order.
const DUPLICATE_MOVE_TYPES: &[(&str, &[&str])] = &[
    ("out_invoice", &["out_invoice", "out_receipt"]),
    ("out_receipt", &["out_invoice", "out_receipt"]),
    ("out_refund", &["out_refund"]),
    ("in_invoice", &["in_invoice", "in_receipt"]),
    ("in_receipt", &["in_invoice", "in_receipt"]),
    ("in_refund", &["in_refund"]),
];

/// `duplicate_move_types[move_type]` as the `Value::Tuple` the SQL parameter
/// carries; Python raises `KeyError` for an unknown type.
pub(crate) fn duplicate_move_types_of(move_type: &str) -> OdooResult<Value> {
    DUPLICATE_MOVE_TYPES
        .iter()
        .find(|(from, _)| *from == move_type)
        .map(|(_, types)| Value::Tuple(types.iter().map(|entry| Value::from(*entry)).collect()))
        .ok_or_else(|| OdooError::internal(format!("KeyError: '{move_type}' is not in duplicate_move_types")))
}

method! {
    /// `_compute_duplicated_ref_ids(self)` (account_move.py:2195),
    /// `@api.depends(lambda self: self._duplicated_ref_ids_depends())` — the
    /// port flattens the callable to its constant result (see the entry file).
    pub async fn _compute_duplicated_ref_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // `_fetch_duplicate_reference` returns `{origin move id: duplicate ids}`:
        // the port keys the mapping by the stringified id (a `Value` object
        // cannot carry recordset keys).
        let move_to_duplicate_move = call_value(
            recs.call("_fetch_duplicate_reference", &[], &Object::new()).await?,
        );
        for mv in recs.iter() {
            // Uses move._origin.id to handle records in edition/existing
            // records and 0 for new records
            let origin_id = super::helpers::origin_db_id(&mv);
            let duplicates = match origin_id {
                Some(origin_id) => move_to_duplicate_move
                    .as_object()
                    .and_then(|mapping| mapping.get(&origin_id.to_string()))
                    .cloned()
                    .unwrap_or(Value::Array(Vec::new())),
                // Python: `move._origin` is an empty recordset, never a key
                None => Value::Array(Vec::new()),
            };
            mv.set("duplicated_ref_ids", duplicates).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_duplicated_ref_ids_depends(self)` (account_move.py:2201): the field
    /// names the callable `@api.depends` of `_compute_duplicated_ref_ids`
    /// returns.
    pub async fn _duplicated_ref_ids_depends(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Value(v!(["ref", "move_type", "partner_id", "invoice_date", "tax_totals", "currency_id"])))
    }
}

method! {
    /// `_fetch_duplicate_reference(self, matching_states=('draft', 'posted'))`
    /// (account_move.py:2204): the moves of ``self`` that duplicate another
    /// move. The port returns `{origin move id: duplicate ids}` — the Python
    /// dict is keyed by recordsets, a `Value` object by the stringified ids.
    pub async fn _fetch_duplicate_reference(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let matching_states = p.get("matching_states", v!(["draft", "posted"]))?;
        p.done()?;
        let moves = recs
            .filtered(|mv| {
                Box::pin(async move {
                    Ok(is_sale_document(&mv, true).await? || is_purchase_document(&mv, true).await?)
                })
            })
            .await?;
        if moves.is_empty() {
            return Ok(Ret::Value(Value::Object(Object::new())));
        }

        let depends = call_value(
            recs.call("_duplicated_ref_ids_depends", &[], &Object::new()).await?,
        );
        let mut used_field_names: Vec<String> = depends
            .as_slice()
            .unwrap_or(&[])
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .filter(|name| {
                recs.class()
                    .field(name)
                    .map(|field| field.store == Some(true))
                    .unwrap_or(false)
            })
            .collect();
        for name in ["commercial_partner_id", "company_id", "amount_total", "state"] {
            used_field_names.push(name.to_string());
        }
        let used_fields: Vec<&str> = used_field_names.iter().map(String::as_str).collect();

        recs.model("account.move").flush_model(Some(&used_fields)).await?;

        let mut move_table_and_alias = SQL::new("account_move AS move")?;
        if moves.ids().iter().any(|id| !id.is_truthy()) {
            // check if record is under creation/edition in UI
            // New record aren't searchable in the DB and record in edition aren't up to date yet
            // Replace the table by safely injecting the values in the query
            let mut all_values: Vec<SQL> = Vec::with_capacity(moves.len());
            let mut column_names: Vec<SQL> = Vec::with_capacity(used_fields.len() + 1);
            for field_name in &used_fields {
                column_names.push(SQL::identifier(field_name)?);
            }
            column_names.push(SQL::identifier("id")?);
            for mv in moves.iter() {
                // `values = {field_name: move._fields[field_name].convert_to_write(
                //     move[field_name], move) or None ...}`
                let mut raw_values = Object::new();
                for field_name in &used_fields {
                    raw_values.insert((*field_name).to_string(), mv.get(*field_name).await?);
                }
                let mut values = mv.convert_to_write_values(&raw_values).await?;
                // `... or None` — any falsy converted value reads as `None`
                for value in values.values_mut() {
                    if !value.is_truthy() {
                        *value = Value::Null;
                    }
                }
                // values["id"] = move._origin.id or 0
                values.insert(
                    "id".to_string(),
                    Value::from(super::helpers::origin_db_id(&mv).unwrap_or(0)),
                );
                // The amount total depends on the field line_ids and is calculated upon saving,
                // we needed a way to get it even when the invoices has not been saved yet.
                let tax_totals = mv.get("tax_totals").await?;
                let amount_total = tax_totals
                    .as_object()
                    .and_then(|totals| totals.get("total_amount_currency"))
                    .cloned()
                    .unwrap_or(Value::from(0));
                values.insert("amount_total".to_string(), amount_total);

                // `SQL(', ').join(SQL("%s::%s", value, SQL.identifier(column_type[0]))
                //  for field_name, value in values.items())`
                let mut casted: Vec<SqlArg> = Vec::with_capacity(values.len());
                for (field_name, value) in &values {
                    let column_type = recs
                        .class()
                        .get_field(field_name)?
                        .column_type()
                        .ok_or_else(|| {
                            OdooError::internal(format!(
                                "field {field_name:?} has no column type (used by _fetch_duplicate_reference)"
                            ))
                        })?;
                    casted.push(SqlArg::Sql(SQL::format(
                        "%s::%s",
                        [SqlArg::Value(value.clone()), SqlArg::Sql(SQL::identifier(&column_type.ident)?)],
                    )?));
                }
                let casted_values = SQL::new(", ")?.join(casted)?;
                all_values.push(SQL::format("(%s)", [SqlArg::Sql(casted_values)])?);
            }
            let column_names = SQL::new(", ")?.join(column_names.into_iter().map(SqlArg::Sql))?;
            move_table_and_alias = SQL::format(
                "(VALUES %s) AS move(%s)",
                [
                    SqlArg::Sql(SQL::new(", ")?.join(all_values.into_iter().map(SqlArg::Sql))?),
                    SqlArg::Sql(column_names),
                ],
            )?;
        }

        // The helper takes an `SQL` fragment: it cannot cross the dynamic-call
        // boundary, so the port calls the local helper directly (see the
        // status file — the registered method is a stub).
        let to_query = duplicate_ref_sql_conditions(recs, &moves, &move_table_and_alias).await?;
        if to_query.is_empty() {
            return Ok(Ret::Value(Value::Object(Object::new())));
        }

        // Moves can only be duplicates of moves with a compatible type.
        // Each condition and type group is a separate branch of the UNION ALL: a disjunction
        // would prevent Postgres from using a precise index for each of its parts.
        let matching_states = match &matching_states {
            Value::Tuple(_) => matching_states.clone(),
            other => Value::Tuple(other.as_slice().unwrap_or(&[]).to_vec()),
        };
        let mut branches: Vec<SQL> = Vec::new();
        for (subset_moves, move_type_sql_condition) in &to_query {
            for (move_types, type_moves) in group_by_compatible_types(subset_moves).await? {
                // `moves=tuple(type_moves.ids or [0])`
                let ids: Vec<Value> = type_moves
                    .ids()
                    .iter()
                    .filter_map(Id::as_i64)
                    .map(Value::Int)
                    .collect();
                let moves_param = if ids.is_empty() {
                    Value::Tuple(vec![Value::Int(0)])
                } else {
                    Value::Tuple(ids)
                };
                // the `%(name)s` parameters of the Python query, in the order
                // the SQL text uses them; the two SQL fragments go through
                // `SqlArg::Sql`, the tuples through `SqlArg::Value`
                branches.push(SQL::format(
                    r#"
                    SELECT move.id AS move_id,
                           duplicate_move.id AS duplicate_id
                      FROM %s
                      JOIN account_move AS duplicate_move
                        ON move.company_id = duplicate_move.company_id
                       AND move.id != duplicate_move.id
                       AND duplicate_move.state IN %s
                       AND duplicate_move.move_type IN %s
                       AND move.currency_id = duplicate_move.currency_id
                       AND (%s)
                     WHERE move.id IN %s
                    "#,
                    [
                        SqlArg::Sql(move_table_and_alias.clone()),
                        SqlArg::Value(matching_states.clone()),
                        SqlArg::Value(move_types.clone()),
                        SqlArg::Sql(move_type_sql_condition.clone()),
                        SqlArg::Value(moves_param),
                    ],
                )?);
            }
        }
        let joined = SQL::new(" UNION ALL ")?.join(branches.into_iter().map(SqlArg::Sql))?;
        let query = SQL::format(
            r#"
            SELECT move_id, array_agg(DISTINCT duplicate_id)
              FROM (%s) AS duplicates
             GROUP BY move_id
            "#,
            [SqlArg::Sql(joined)],
        )?;
        let rows = recs.env().execute_query(&query).await?;

        // `{browse(move_id): browse(duplicate_ids)._filtered_access('read')}`
        let mut result = Object::new();
        for row in &rows {
            let move_id = row.first().and_then(Value::as_i64).unwrap_or(0);
            let duplicate_ids = row.get(1).cloned().unwrap_or(Value::Bool(false));
            let duplicates = recs
                .model("account.move")
                .browse(ids_of_value(&duplicate_ids))
                .call("_filtered_access", &[v!("read")], &Object::new())
                .await?;
            let Ret::Records(duplicates) = duplicates else {
                return Err(OdooError::internal("_filtered_access() did not return a recordset"));
            };
            result.insert(
                move_id.to_string(),
                Value::from_vec(duplicates.int_ids()?),
            );
        }
        Ok(Ret::Value(Value::Object(result)))
    }
}

method! {
    /// `_get_duplicate_ref_sql_conditions(self, moves, move_table_and_alias)`
    /// (account_move.py:2287). The Python method carries an `SQL` fragment
    /// argument, which cannot travel through a dynamic call: the registered
    /// method is a stub and `_fetch_duplicate_reference` calls the local
    /// [`duplicate_ref_sql_conditions`] helper directly (see the status file).
    pub async fn _get_duplicate_ref_sql_conditions(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        todo!("TODO(port): account_move.py:2287 the moves/SQL argument shape cannot cross the dynamic-call boundary; _fetch_duplicate_reference uses the local duplicate_ref_sql_conditions() helper")
    }
}

/// The body of `_get_duplicate_ref_sql_conditions` (account_move.py:2287): the
/// `(moves subset, SQL condition)` pairs the duplicate scan runs, one branch of
/// the `UNION ALL` each.
async fn duplicate_ref_sql_conditions(
    _recs: &Records,
    moves: &Records,
    _move_table_and_alias: &SQL,
) -> OdooResult<Vec<(Records, SQL)>> {
    let mut to_query: Vec<(Records, SQL)> = Vec::new();
    let out_moves = moves
        .filtered(|mv| {
            Box::pin(async move {
                let move_type = mv.get("move_type").await?.to_string();
                let invoice_date = mv.get("invoice_date").await?;
                Ok((move_type == "out_invoice" || move_type == "out_refund" || move_type == "out_receipt")
                    && invoice_date.is_truthy())
            })
        })
        .await?;
    // `if out_moves_with_partner := out_moves.filtered('commercial_partner_id'):`
    let out_moves_with_partner = out_moves.filtered_field("commercial_partner_id").await?;
    if !out_moves_with_partner.is_empty() {
        to_query.push((
            out_moves_with_partner,
            SQL::new(
                r#"
                move.commercial_partner_id = duplicate_move.commercial_partner_id
                AND move.invoice_date = duplicate_move.invoice_date
                AND move.amount_total = duplicate_move.amount_total
                "#,
            )?,
        ));
    }
    // `if out_moves_without_partner := out_moves.filtered(lambda m: not m.commercial_partner_id):`
    let out_moves_without_partner = out_moves
        .filtered(|mv| {
            Box::pin(async move { Ok(!mv.get("commercial_partner_id").await?.is_truthy()) })
        })
        .await?;
    if !out_moves_without_partner.is_empty() {
        to_query.push((
            out_moves_without_partner,
            SQL::new(
                r#"
                duplicate_move.state = 'draft'
                AND move.invoice_date = duplicate_move.invoice_date
                AND move.amount_total = duplicate_move.amount_total
                "#,
            )?,
        ));
    }

    let in_moves = moves
        .filtered(|mv| {
            Box::pin(async move {
                let move_type = mv.get("move_type").await?.to_string();
                Ok(move_type == "in_invoice" || move_type == "in_refund" || move_type == "in_receipt")
            })
        })
        .await?;
    // case 1: same ref and (no date or same year)
    // `if in_moves_with_ref := in_moves.filtered('ref'):`
    let in_moves_with_ref = in_moves.filtered_field("ref").await?;
    if !in_moves_with_ref.is_empty() {
        to_query.push((
            in_moves_with_ref,
            SQL::new(
                r#"
                move.ref = duplicate_move.ref
                AND (
                    move.invoice_date IS NULL
                    OR duplicate_move.invoice_date IS NULL
                    OR date_part('year', move.invoice_date) = date_part('year', duplicate_move.invoice_date)
                )
                AND (
                    move.commercial_partner_id = duplicate_move.commercial_partner_id
                    OR (move.commercial_partner_id IS NULL AND duplicate_move.state = 'draft')
                )
                "#,
            )?,
        ));
    }
    // case 2: different refs, same partner, amount and date
    // `if in_moves_with_partner_and_date := in_moves.filtered(lambda m:
    //  m.commercial_partner_id and m.invoice_date):`
    let in_moves_with_partner_and_date = in_moves
        .filtered(|mv| {
            Box::pin(async move {
                Ok(mv.get("commercial_partner_id").await?.is_truthy()
                    && mv.get("invoice_date").await?.is_truthy())
            })
        })
        .await?;
    if !in_moves_with_partner_and_date.is_empty() {
        to_query.push((
            in_moves_with_partner_and_date,
            SQL::new(
                r#"
                move.commercial_partner_id = duplicate_move.commercial_partner_id
                AND move.invoice_date = duplicate_move.invoice_date
                AND move.amount_total = duplicate_move.amount_total
                AND move.amount_total != 0.0
                "#,
            )?,
        ));
    }
    Ok(to_query)
}

/// `moves.grouped(lambda m: duplicate_move_types[m.move_type])` (the `.items()`
/// iteration of account_move.py:2279): the first-seen `(move_types tuple,
/// moves)` groups.
async fn group_by_compatible_types(moves: &Records) -> OdooResult<Vec<(Value, Records)>> {
    let mut groups: Vec<(Value, Vec<Records>)> = Vec::new();
    for mv in moves.iter() {
        let move_type = mv.get("move_type").await?.to_string();
        let move_types = duplicate_move_types_of(&move_type)?;
        match groups
            .iter_mut()
            .find(|(existing, _)| existing.py_eq(&move_types))
        {
            Some((_, members)) => members.push(mv),
            None => groups.push((move_types, vec![mv])),
        }
    }
    Ok(groups
        .into_iter()
        .map(|(move_types, members)| {
            let ids: Vec<Id> =
                members.iter().flat_map(|record| record.ids().iter().cloned()).collect();
            (move_types, members[0].browse(ids))
        })
        .collect())
}

method! {
    /// `_compute_duplicate_move_status(self)` (account_move.py:2329),
    /// `@api.depends('duplicated_ref_ids')`.
    pub async fn _compute_duplicate_move_status(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for mv in recs.iter() {
            let duplicates = mv.recs("duplicated_ref_ids").await?;
            let mut has_draft_move_duplicate = false;
            let mut is_exact_move_duplicate = false;
            // the fields the exact-duplicate test reads on `move` once
            let move_ref = mv.get("ref").await?;
            let move_type = mv.get("move_type").await?.to_string();
            let is_purchase = is_purchase_document(&mv, false).await?;
            for duplicate_move in duplicates.iter() {
                // `any(duplicate_move.state == 'draft' ...)`
                if duplicate_move.get("state").await? == v!("draft") {
                    has_draft_move_duplicate = true;
                }
                let dup_ref = duplicate_move.get("ref").await?;
                let dup_move_type = duplicate_move.get("move_type").await?.to_string();
                let same_type_family = move_type == dup_move_type
                    || ((move_type == "in_invoice" || move_type == "in_receipt")
                        && (dup_move_type == "in_invoice" || dup_move_type == "in_receipt"))
                    || ((move_type == "out_invoice" || move_type == "out_receipt")
                        && (dup_move_type == "out_invoice" || dup_move_type == "out_receipt"));
                let exact = move_ref.is_truthy()
                    && move_ref == dup_ref
                    && same_type_family
                    && mv.recs("partner_id").await? == duplicate_move.recs("partner_id").await?
                    && mv.get("invoice_date").await? == duplicate_move.get("invoice_date").await?
                    && mv.get("amount_total").await?.py_eq(&duplicate_move.get("amount_total").await?)
                    && is_purchase;
                if exact {
                    is_exact_move_duplicate = true;
                }
                if has_draft_move_duplicate && is_exact_move_duplicate {
                    break;
                }
            }
            mv.set("has_draft_move_duplicate", Value::from(has_draft_move_duplicate)).await?;
            mv.set("is_exact_move_duplicate", Value::from(is_exact_move_duplicate)).await?;
        }
        Ok(Ret::None)
    }
}
