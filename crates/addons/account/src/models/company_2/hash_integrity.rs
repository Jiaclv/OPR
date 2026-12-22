//! Port of `odoo/addons/account/models/company.py`: the hash-integrity report,
//! the record locking helper and the fiscal year dates of `ResCompany`
//! (lines 1158-1279) (unit account-mdl-company_2).

use odoo::prelude::*;

use odoo_orm::fields_temporal;
use odoo_orm::method::{Params, Ret};
use odoo_orm::prelude::*;
use odoo_orm::query::Query;

use odoo_tools::sql::{SqlArg, SQL};

use super::util::{db_id, format_date_value, rec_ids_value, ret_value};
use super::{INTEGRITY_HASH_BATCH_SIZE, MAX_HASH_VERSION};

// ---------------------------------------------------------------------------
// `_check_hash_integrity` (company.py:1161).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_check_hash_integrity(self)` (company.py:1161): checks that all hashed
    /// moves have still the same data as when they were hashed and raises an
    /// error with the result.
    pub async fn _check_hash_integrity(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        if !ret_value(
            recs.env().user().call("has_group", &[v!("account.group_account_user")], &Object::new()).await?,
            "has_group",
        )?
        .is_truthy()
        {
            return Err(OdooError::user("Please contact your accountant to print the Hash integrity result."));
        }

        let journal_model = recs.model("account.journal");
        let check_domain = ret_value(
            journal_model
                .call("_check_company_domain", &[rec_ids_value(recs)?], &Object::new())
                .await?,
            "_check_company_domain",
        )?;
        let journals = journal_model.search(&check_domain, 0, None, None).await?;
        let mut results: Vec<Value> = Vec::new();

        for journal in journals.iter() {
            let restricted_by_hash_table_flag =
                if journal.get("restrict_mode_hash_table").await?.is_truthy() { "V" } else { "X" };
            // We need the `sudo()` to ensure that all the moves are searched, no matter the user's access rights.
            // This is required in order to generate consistent hashes.
            // It is not an issue, since the data is only used to compute a hash and not to return the actual values.
            // Python: `self.env['account.move'].sudo()._search(domain=..., order="...")` — the
            // registered `_search` returns the query as a token (contract §13).
            let move_model = recs.model("account.move").sudo(true);
            let query_token = ret_value(
                move_model
                    .call(
                        "_search",
                        &[v!([
                            v!(["journal_id", "=", journal.id()?.to_value()]),
                            v!(["inalterable_hash", "!=", false]),
                        ])],
                        &vals! {"order": "secure_sequence_number ASC NULLS LAST, sequence_prefix, sequence_number ASC"},
                    )
                    .await?,
                "_search",
            )?;
            let query = Query::from_token(&query_token)
                .ok_or_else(|| OdooError::internal("_search did not return a query token"))?;

            let mut prefix2result: std::collections::HashMap<String, PrefixResult> = std::collections::HashMap::new();
            let mut last_move: Option<odoo_orm::identifiers::Id> = None;
            let env = recs.env().clone();
            env.execute_query(&SQL::format(
                "DECLARE hashed_moves CURSOR FOR %s",
                [SqlArg::Sql(query.select(&[])?)],
            )?)
            .await?;
            // Python: `while move_ids := self.env.execute_query(SQL("FETCH %s FROM hashed_moves", BATCH)):`
            loop {
                let rows = env
                    .execute_query(&SQL::format(
                        "FETCH %s FROM hashed_moves",
                        [SqlArg::Value(Value::Int(INTEGRITY_HASH_BATCH_SIZE))],
                    )?)
                    .await?;
                if rows.is_empty() {
                    break;
                }
                let move_ids: Vec<odoo_orm::identifiers::Id> = rows
                    .into_iter()
                    .filter_map(|row| row.first().and_then(Value::as_i64).map(odoo_orm::identifiers::Id::Db))
                    .collect();
                env.invalidate_all(false).await?;
                let moves = move_model.browse(move_ids);
                if moves.is_empty() && last_move.is_none() {
                    results.push(v!({
                        "journal_name": journal.get("name").await?,
                        "restricted_by_hash_table": restricted_by_hash_table_flag,
                        "status": "no_data",
                        "msg_cover": "There is no journal entry flagged for accounting data inalterability yet.",
                    }));
                    continue;
                }

                let mut current_hash_version: i64 = 1;
                for hashed_move in moves.iter() {
                    let prefix = hashed_move.get("sequence_prefix").await?.to_string();
                    let prefix_result = prefix2result.entry(prefix).or_default();
                    if prefix_result.corrupted_move.is_some() {
                        continue;
                    }
                    let secure_sequence_number = hashed_move.get("secure_sequence_number").await?;
                    // `prefix_result['last_move'] if not move.secure_sequence_number else last_move`
                    let previous_move = if secure_sequence_number.is_truthy() {
                        last_move.clone()
                    } else {
                        prefix_result.last_move.clone()
                    };
                    let previous_hash = match previous_move {
                        Some(id) => read_move_field(&move_model, &id, "inalterable_hash").await?.to_string(),
                        None => String::new(),
                    };
                    let mut computed_hash = calculate_hash(&hashed_move, &previous_hash, current_hash_version).await?;
                    let inalterable_hash = hashed_move.get("inalterable_hash").await?.to_string();
                    while inalterable_hash != computed_hash && current_hash_version < MAX_HASH_VERSION {
                        current_hash_version += 1;
                        computed_hash = calculate_hash(&hashed_move, &previous_hash, current_hash_version).await?;
                    }
                    if inalterable_hash != computed_hash {
                        prefix_result.corrupted_move = Some(hashed_move.id()?);
                        continue;
                    }
                    if prefix_result.first_move.is_none() {
                        prefix_result.first_move = Some(hashed_move.id()?);
                    }
                    prefix_result.last_move = Some(hashed_move.id()?);
                    last_move = Some(hashed_move.id()?);
                }
            }

            env.execute_query(&SQL::format("CLOSE hashed_moves", [])?).await?;

            for (prefix, prefix_result) in &prefix2result {
                let journal_name = format!("{} ({}...)", journal.get("name").await?, prefix);
                if let Some(corrupted_move) = prefix_result.corrupted_move.clone() {
                    let corrupted_name = read_move_field(&move_model, &corrupted_move, "name").await?;
                    results.push(v!({
                        "restricted_by_hash_table": restricted_by_hash_table_flag,
                        "journal_name": journal_name,
                        "status": "corrupted",
                        "msg_cover": format!(
                            "Corrupted data on journal entry with id {} ({}).",
                            db_id(&corrupted_move)?,
                            corrupted_name,
                        ),
                    }));
                } else {
                    let first_move_name = read_optional_move_field(&move_model, prefix_result.first_move.clone(), "name").await?;
                    let first_hash =
                        read_optional_move_field(&move_model, prefix_result.first_move.clone(), "inalterable_hash").await?;
                    let first_move_date = read_optional_move_field(&move_model, prefix_result.first_move.clone(), "date").await?;
                    let last_move_name = read_optional_move_field(&move_model, prefix_result.last_move.clone(), "name").await?;
                    let last_hash = read_optional_move_field(&move_model, prefix_result.last_move.clone(), "inalterable_hash").await?;
                    let last_move_date = read_optional_move_field(&move_model, prefix_result.last_move.clone(), "date").await?;
                    results.push(v!({
                        "restricted_by_hash_table": restricted_by_hash_table_flag,
                        "journal_name": journal_name,
                        "status": "verified",
                        "msg_cover": "Entries are correctly hashed",
                        "first_move_name": first_move_name,
                        "first_hash": first_hash,
                        "first_move_date": format_date_value(recs, &first_move_date).await?,
                        "last_move_name": last_move_name,
                        "last_hash": last_hash,
                        "last_move_date": format_date_value(recs, &last_move_date).await?,
                    }));
                }
            }
        }

        let printing_date = fields_temporal::date_context_today(recs, None).await?;
        Ok(Ret::Value(v!({
            "results": Value::from_vec(results),
            "printing_date": format_date_value(recs, &Value::Date(printing_date)).await?,
        })))
    }
}

/// The per-prefix bookkeeping of `_check_hash_integrity`
/// (Python: `{'first_move': ..., 'last_move': ..., 'corrupted_move': ...}` —
/// the port keeps record ids; the fields are read back through the model).
#[derive(Default, Clone)]
struct PrefixResult {
    first_move: Option<odoo_orm::identifiers::Id>,
    last_move: Option<odoo_orm::identifiers::Id>,
    corrupted_move: Option<odoo_orm::identifiers::Id>,
}

/// Read a field of a browsed move (the Python code keeps the recordsets in
/// `prefix2result`; the port re-reads the fields from the ids).
async fn read_move_field(move_model: &Records, id: &odoo_orm::identifiers::Id, field: &str) -> OdooResult<Value> {
    move_model.browse(vec![id.clone()]).get(field).await
}

/// Read a field of a browsed move that may be unset (`False`, like Python's
/// `empty recordset.field`).
async fn read_optional_move_field(
    move_model: &Records,
    id: Option<odoo_orm::identifiers::Id>,
    field: &str,
) -> OdooResult<Value> {
    match id {
        Some(id) => read_move_field(move_model, &id, field).await,
        None => Ok(Value::Bool(false)),
    }
}

/// `move.with_context(hash_version=version)._calculate_hashes(previous_hash)[move]`
/// — the hash of the move; the dict keyed by recordsets comes back as an
/// object keyed by move id (contract §13).
async fn calculate_hash(move_recs: &Records, previous_hash: &str, hash_version: i64) -> OdooResult<String> {
    let hashes = ret_value(
        move_recs
            .with_context(vals! {"hash_version": hash_version})
            .call("_calculate_hashes", &[v!(previous_hash)], &Object::new())
            .await?,
        "_calculate_hashes",
    )?;
    let own_id = move_recs.id()?.to_value().to_string();
    Ok(hashes
        .as_object()
        .and_then(|hashes| hashes.get(&own_id))
        .map(Value::to_string)
        .unwrap_or_default())
}

// ---------------------------------------------------------------------------
// `_with_locked_records` (company.py:1255).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_with_locked_records(self, records, allow_raising=True)` (company.py:1255)
    /// — `@api.model`: to avoid sending the same records multiple times from
    /// different transactions, we use this generic method to lock the records
    /// passed as parameter.
    ///
    /// :param records: The records to lock.
    /// :return: Whether we have locked all records (if there were records to lock)
    pub async fn _with_locked_records(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let records_value: Value = p.get("records", Value::Bool(false))?;
        let _allow_raising: bool = p.get("allow_raising", true)?;
        p.done()?;
        let _ = recs;
        let _ = records_value;
        // Python: `records.lock_for_update()` — `records` is a recordset of an
        // arbitrary model; the dynamic-call convention carries ids only, so
        // the model to lock on is unknown here (see the status file).
        todo!("TODO(port): company.py:1264 uses records.lock_for_update on a recordset of an arbitrary model; needs a (model, ids) encoding for the records argument")
    }
}

// ---------------------------------------------------------------------------
// `compute_fiscalyear_dates` (company.py:1271).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `compute_fiscalyear_dates(self, current_date)` (company.py:1271):
    /// returns the dates of the fiscal year containing the provided date for
    /// this company.
    ///
    /// :return: ``{'date_from': ..., 'date_to': ...}``
    pub async fn compute_fiscalyear_dates(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let current_date: Value = p.get("current_date", Value::Bool(false))?;
        p.done()?;
        recs.ensure_one()?;
        let current_date = current_date
            .as_date()
            .ok_or_else(|| OdooError::internal("compute_fiscalyear_dates expects a date"))?;
        let day = recs.get("fiscalyear_last_day").await?.to_i64().unwrap_or(31) as u32;
        let month = recs
            .get("fiscalyear_last_month")
            .await?
            .to_i64()
            .ok_or_else(|| OdooError::internal("fiscalyear_last_month is not a month number"))? as u32;
        let (date_from, date_to) = odoo_tools::date_utils::get_fiscal_year(current_date, day, month)?;
        Ok(Ret::Value(v!({
            "date_from": Value::Date(date_from),
            "date_to": Value::Date(date_to),
        })))
    }
}
