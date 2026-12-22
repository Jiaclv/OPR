//! The sequence-hole and hashing computes and the actions that expose them, in
//! `odoo/addons/account/models/account_journal_dashboard.py` lines 337-443 and
//! 1355-1398: `_query_has_sequence_holes`, `_get_moves_to_hash`,
//! `_compute_has_sequence_holes`, `_compute_has_unhashed_entries`,
//! `_compute_has_entries`, `_compute_entries_count`, `_show_sequence_holes`,
//! `show_sequence_holes` and `show_unhashed_entries`
//! (unit account-mdl-account_journal_dashboard).

use std::collections::HashSet;

use odoo::prelude::*;
use odoo_orm::domains::{CondValue, Domain};
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_tools::sql::{CursorSqlExt, SqlArg, SQL};

use super::actions::get_move_action_context;
use super::helpers::{
    call_object, call_value, db_id, id_value, into_value, rec_ids_value, ret_value, ids_param,
    ids_tuple_param,
};

// ---------------------------------------------------------------------------
// `_query_has_sequence_holes` (account_journal_dashboard.py:337-367)
// ---------------------------------------------------------------------------

method! {
    /// `_query_has_sequence_holes(self)`: the `(journal_id, sequence_prefix)`
    /// of the moves that created a hole since the fiscal lock date of their
    /// journal's company.
    pub(crate) async fn _query_has_sequence_holes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // self.env['account.move'].flush_model(['journal_id', 'date',
        //                                       'sequence_prefix', 'made_sequence_gap'])
        recs.model("account.move")
            .flush_model(Some(&["journal_id", "date", "sequence_prefix", "made_sequence_gap"]))
            .await?;

        // A branch company is locked when the parent is locked.
        // Parent companies of the journal company can not add moves to the journal.
        // Thus it is good enough to consider all moves in the journal after the
        // journal company lockdate.
        // This way we find all holes that can still be corrected.
        // to_check = self.grouped(lambda j:
        //     j.company_id._get_user_fiscal_lock_date(j, ignore_exceptions=True))
        let mut to_check: Vec<(Value, Records)> = Vec::new();
        let grouped = recs
            .grouped(|journal| {
                let journal = journal.clone();
                async move {
                    let company = journal.recs("company_id").await?;
                    let lock_date = call_value(
                        &company,
                        "_get_user_fiscal_lock_date",
                        &[rec_ids_value(&journal)?],
                        &vals! {"ignore_exceptions": true},
                    )
                    .await?;
                    Ok(lock_date)
                }
            })
            .await?;
        for (_key, (lock_date, journals)) in grouped.iter() {
            to_check.push((lock_date.clone(), journals.clone()));
        }

        let mut queries: Vec<SQL> = Vec::new();
        for (lock_date, journals) in to_check {
            // We add the companies to the query to benefit from index
            // `account_move_journal_id_company_id_idx`
            let journal_company_ids = Value::from_vec(journals.recs("company_id").await?.int_ids()?);
            let companies = recs
                .model("res.company")
                .sudo(true)
                .search(
                    &v!([v!(["id", "child_of", journal_company_ids])]),
                    0,
                    None,
                    None,
                )
                .await?;
            queries.push(SQL::format_named(
                r#"
                    SELECT move.journal_id,
                           move.sequence_prefix
                      FROM account_move move
                     WHERE move.journal_id = ANY(%(journal_ids)s)
                       AND move.company_id = ANY(%(company_ids)s)
                       AND move.made_sequence_gap IS TRUE
                       AND move.date > %(lock_date)s
                  GROUP BY move.journal_id, move.sequence_prefix
                "#,
                &vals! {
                    "journal_ids": ids_param(&journals)?,
                    "company_ids": Value::from_vec(companies.int_ids()?),
                    "lock_date": lock_date,
                },
            )?);
        }
        let cr = recs.env().cr();
        cr.execute_sql(&SQL::new(" UNION ALL ")?.join(queries.into_iter().map(SqlArg::Sql))?)
            .await?;
        let rows = cr.fetchall().await?;
        Ok(Ret::Value(Value::from_vec(
            rows.into_iter().map(|row| Value::Tuple(row)).collect::<Vec<_>>(),
        )))
    }
}

// ---------------------------------------------------------------------------
// `_get_moves_to_hash` (account_journal_dashboard.py:369-381)
// ---------------------------------------------------------------------------

method! {
    /// `_get_moves_to_hash(self, include_pre_last_hash=False, early_stop=False)`.
    ///
    /// If we have INV/1, INV/2 not hashed, then INV/3, INV/4 hashed, then
    /// INV/5 and INV/6 not hashed.
    ///
    /// :param include_pre_last_hash: if True, this will include INV/1 and
    ///   INV/2. Otherwise not.
    /// :param early_stop: if True, stop searching when we found at least one
    ///   record.
    pub(crate) async fn _get_moves_to_hash(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let include_pre_last_hash: bool = p.get("include_pre_last_hash", false)?;
        let early_stop: bool = p.get("early_stop", false)?;
        p.done()?;
        let company = recs.recs("company_id").await?;
        let lock_date = call_value(
            &company,
            "_get_user_fiscal_lock_date",
            &[rec_ids_value(recs)?],
            &Object::new(),
        )
        .await?;
        let domain = v!([
            v!(["restrict_mode_hash_table", "=", true]),
            v!(["inalterable_hash", "=", false]),
            v!(["journal_id", "=", id_value(recs)?]),
            v!(["date", ">", lock_date]),
        ]);
        let moves = recs.model("account.move").search(&domain, 0, None, None).await?;
        moves
            .call(
                "_get_chains_to_hash",
                &[],
                &vals! {
                    "force_hash": true,
                    "raise_if_gap": false,
                    "raise_if_no_document": false,
                    "early_stop": early_stop,
                    "include_pre_last_hash": include_pre_last_hash,
                },
            )
            .await
    }
}

// ---------------------------------------------------------------------------
// The computes (account_journal_dashboard.py:383-443)
// ---------------------------------------------------------------------------

method! {
    /// `_compute_has_sequence_holes(self)` (the compute of
    /// ``has_sequence_holes``).
    pub(crate) async fn _compute_has_sequence_holes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let rows = ret_value(
            recs.call("_query_has_sequence_holes", &[], &Object::new()).await?,
            "_query_has_sequence_holes",
        )
        .await?;
        let mut has_sequence_holes: HashSet<i64> = HashSet::new();
        for row in rows.as_slice().unwrap_or(&[]) {
            let items = row.as_slice().unwrap_or(&[]);
            if let Some(journal_id) = items.first().and_then(Value::as_i64) {
                has_sequence_holes.insert(journal_id);
            }
        }
        for journal in recs.iter() {
            let journal_id = db_id(&journal.id()?)?;
            let has_holes = has_sequence_holes.contains(&journal_id);
            journal.set("has_sequence_holes", Value::Bool(has_holes)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_has_unhashed_entries(self)` (the compute of
    /// ``has_unhashed_entries``).
    pub(crate) async fn _compute_has_unhashed_entries(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for journal in recs.iter() {
            let restrict_mode = journal.get("restrict_mode_hash_table").await?.is_truthy();
            if restrict_mode {
                let chains = into_value(
                    journal
                        .call(
                            "_get_moves_to_hash",
                            &[],
                            &vals! {"include_pre_last_hash": false, "early_stop": true},
                        )
                        .await?,
                );
                journal.set("has_unhashed_entries", Value::Bool(chains.is_truthy())).await?;
            } else {
                journal.set("has_unhashed_entries", Value::Bool(false)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_has_entries(self)` (the compute of ``has_posted_entries`` and
    /// ``has_entries``).
    pub(crate) async fn _compute_has_entries(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        if recs.is_empty() {
            for journal in recs.iter() {
                journal.set("has_posted_entries", Value::Bool(false)).await?;
                journal.set("has_entries", Value::Bool(false)).await?;
            }
            return Ok(Ret::None);
        }
        let sql_query = SQL::format_named(
            r#"
                       SELECT j.id,
                              has_posted_entries.val,
                              has_entries.val
                         FROM account_journal j
            LEFT JOIN LATERAL (
                                  SELECT bool(m.id) as val
                                    FROM account_move m
                                   WHERE m.journal_id = j.id
                                     AND m.state = 'posted'
                                   LIMIT 1
                              ) AS has_posted_entries ON true
            LEFT JOIN LATERAL (
                                  SELECT bool(m.id) as val
                                    FROM account_move m
                                   WHERE m.journal_id = j.id
                                   LIMIT 1
                              ) AS has_entries ON true
                        WHERE j.id in %(journal_ids)s
            "#,
            &vals! {"journal_ids": ids_tuple_param(recs)?},
        )?;
        let cr = recs.env().cr();
        cr.execute_sql(&sql_query).await?;
        let mut res: std::collections::HashMap<i64, (Value, Value)> = std::collections::HashMap::new();
        for row in cr.fetchall().await? {
            if let (Some(journal_id), Some(has_posted), Some(has_entries)) =
                (row.first().and_then(Value::as_i64), row.get(1), row.get(2))
            {
                res.insert(journal_id, (has_posted.clone(), has_entries.clone()));
            }
        }
        for journal in recs.iter() {
            let journal_id = db_id(&journal.id()?)?;
            let (has_posted, has_entries) =
                res.get(&journal_id).cloned().unwrap_or((Value::Bool(false), Value::Bool(false)));
            journal.set("has_posted_entries", Value::Bool(has_posted.is_truthy())).await?;
            journal.set("has_entries", Value::Bool(has_entries.is_truthy())).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_entries_count(self)` (the compute of ``entries_count``).
    pub(crate) async fn _compute_entries_count(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let companies_ids = rec_ids_value(&recs.env().companies().await?)?;
        let company_domain = call_value(
            &recs.model("account.move"),
            "_check_company_domain",
            &[companies_ids],
            &Object::new(),
        )
        .await?;
        let mut domain_items = company_domain.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
        domain_items.push(v!(["journal_id", "in", ids_param(recs)?]));
        let rows = ret_value(
            recs.model("account.move")
                .call(
                    "_read_group",
                    &[],
                    &vals! {
                        "domain": Value::from_vec(domain_items),
                        "groupby": v!(["journal_id"]),
                        "aggregates": v!(["__count"]),
                    },
                )
                .await?,
            "_read_group",
        )
        .await?;
        let mut counts: std::collections::HashMap<i64, i64> = std::collections::HashMap::new();
        for row in rows.as_slice().unwrap_or(&[]) {
            let items = row.as_slice().unwrap_or(&[]);
            if let (Some(journal_id), Some(count)) =
                (items.first().and_then(Value::as_i64), items.get(1).and_then(Value::as_i64))
            {
                counts.insert(journal_id, count);
            }
        }
        for journal in recs.iter() {
            let journal_id = db_id(&journal.id()?)?;
            journal
                .set("entries_count", Value::Int(counts.get(&journal_id).copied().unwrap_or(0)))
                .await?;
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// The sequence-hole actions (account_journal_dashboard.py:1355-1398)
// ---------------------------------------------------------------------------

method! {
    /// `_show_sequence_holes(self, domain)`: the action showing the moves
    /// matching the given domain, grouped by sequence prefix.
    pub(crate) async fn _show_sequence_holes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let domain: Value = p.get("domain", v!([]))?;
        p.done()?;
        // search_view_id = (self.env.ref(
        //     'account.view_account_move_with_gaps_in_sequence_filter').id, 'search')
        let search_view = super::helpers::env_ref(recs, "account.view_account_move_with_gaps_in_sequence_filter")
            .await?;
        let search_view_id = Value::Tuple(vec![id_value(&search_view)?, Value::from("search")]);
        Ok(Ret::Value(v!({
            "type": "ir.actions.act_window",
            "name": "Journal Entries",
            "res_model": "account.move",
            "search_view_id": search_view_id,
            "view_mode": "list,form",
            "domain": domain,
            "context": v!({
                "search_default_group_by_sequence_prefix": 1,
                "search_default_irregular_sequences": 1,
                "expand": 1,
            }),
        })))
    }
}

method! {
    /// `show_sequence_holes(self)`: the action showing the moves that made a
    /// sequence hole.
    pub(crate) async fn show_sequence_holes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let rows = ret_value(
            recs.call("_query_has_sequence_holes", &[], &Object::new()).await?,
            "_query_has_sequence_holes",
        )
        .await?;
        // domain = Domain(self.env['account.move']._check_company_domain(self.env.companies))
        let company_domain_value = call_value(
            &recs.model("account.move"),
            "_check_company_domain",
            &[rec_ids_value(&recs.env().companies().await?)?],
            &Object::new(),
        )
        .await?;
        let mut domain = Domain::new(&company_domain_value)?;
        // domain &= Domain.OR(
        //     Domain('journal_id', '=', journal_id) & Domain('sequence_prefix', '=', prefix)
        //     for journal_id, prefix in has_sequence_holes)
        let mut pairs: Vec<Domain> = Vec::new();
        for row in rows.as_slice().unwrap_or(&[]) {
            let items = row.as_slice().unwrap_or(&[]);
            let journal_id = match items.first().and_then(Value::as_i64) {
                Some(journal_id) => journal_id,
                None => continue,
            };
            let prefix = items.get(1).cloned().unwrap_or(Value::Bool(false));
            pairs.push(
                Domain::condition("journal_id", "=", CondValue::Value(Value::Int(journal_id)))
                    .and_(Domain::condition("sequence_prefix", "=", CondValue::Value(prefix))),
            );
        }
        // Python `Domain.OR(())` of an empty generator is the empty (true) domain
        let or_domain = if pairs.is_empty() { Domain::true_() } else { Domain::or_all(pairs) };
        domain = domain.and_(or_domain);
        let domain_value = Value::from_vec(domain.iter_legacy());

        let mut action = call_object(recs, "_show_sequence_holes", &[domain_value], &Object::new()).await?;
        let context = get_move_action_context(recs).await?;
        let existing = action.shift_remove("context").unwrap_or(Value::Bool(false));
        let mut merged = context;
        if let Some(existing) = existing.as_object() {
            for (key, value) in existing.iter() {
                merged.insert(key.clone(), value.clone());
            }
        }
        action.insert("context".to_string(), Value::Object(merged));
        Ok(Ret::Value(Value::Object(action)))
    }
}

method! {
    /// `show_unhashed_entries(self)`: the action showing the moves that still
    /// have to be hashed.
    pub(crate) async fn show_unhashed_entries(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let chains = ret_value(
            recs.call(
                "_get_moves_to_hash",
                &[],
                &vals! {"include_pre_last_hash": true, "early_stop": false},
            )
            .await?,
            "_get_moves_to_hash",
        )
        .await?;
        // moves = self.env['account.move'].concat(
        //     chain_moves['moves'] for chain_moves in chains_to_hash)
        let mut move_ids: Vec<Id> = Vec::new();
        for chain in chains.as_slice().unwrap_or(&[]) {
            let moves = chain
                .as_object()
                .and_then(|chain| chain.get("moves"))
                .cloned()
                .unwrap_or(Value::Bool(false));
            match moves {
                Value::Int(id) => move_ids.push(Id::Db(id)),
                items @ (Value::Array(_) | Value::Tuple(_)) => {
                    if let Some(items) = items.as_slice() {
                        move_ids.extend(items.iter().filter_map(|v| v.as_i64().map(Id::Db)));
                    }
                }
                _ => {}
            }
        }
        let moves = recs.model("account.move").browse(move_ids);
        let ids = Value::from_vec(moves.int_ids()?);
        let mut action = Object::new();
        action.insert("type".to_string(), Value::from("ir.actions.act_window"));
        action.insert("name".to_string(), Value::from("Journal Entries to Hash"));
        action.insert("res_model".to_string(), Value::from("account.move"));
        action.insert("domain".to_string(), v!([v!(["id", "in", ids])]));
        action.insert(
            "views".to_string(),
            v!([v!([false, "list"]), v!([false, "form"])]),
        );
        if moves.len() == 1 {
            let first_id = id_value(&moves.at(0)?)?;
            action.insert("res_id".to_string(), first_id);
            action.insert("views".to_string(), v!([v!([false, "form"])]));
        }
        Ok(Ret::Value(Value::Object(action)))
    }
}
