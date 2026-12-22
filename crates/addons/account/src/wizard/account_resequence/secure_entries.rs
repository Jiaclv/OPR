//! Port of `odoo/addons/account/wizard/account_secure_entries_wizard.py`
//! (unit account-wiz-account_resequence): `AccountSecureEntriesWizard`
//! (`account.secure.entries.wizard`), the transient wizard used to secure
//! journal entries (with a hash).
//!
//! This wizard is a thin client of the hashing machinery of `account.move`
//! (unit account-mdl-account_move*): `_get_chain_info`, `_hash_moves`,
//! `_check_company_domain`, `_get_unreconciled_statement_lines_redirect_action`
//! and `account.journal._show_sequence_holes` are called dynamically. The
//! values travelling through those calls follow the port's serialization
//! contract: the chain dicts of `_get_chain_info` carry `moves`,
//! `remaining_moves` and `last_move_hashed` as ids (`False` when empty), the
//! `warnings` set as a list, and the domains travel in their legacy list form.

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::domains::Domain;
use odoo_orm::fields::FieldDef;
use odoo_orm::fields_temporal::date_context_today;
use odoo_orm::method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

use super::{command_set, ids_list_value_of, ids_of_value, ret_value};

// ---------------------------------------------------------------------------
// `AccountSecureEntriesWizard` (account_secure_entries_wizard.py:9-272).
// ---------------------------------------------------------------------------

/// `class AccountSecureEntriesWizard(models.TransientModel)` (account_secure_entries_wizard.py:9):
/// "This wizard is used to secure journal entries (with a hash)"
pub struct AccountSecureEntriesWizard;

impl ModelDef for AccountSecureEntriesWizard {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("account.secure.entries.wizard") // _name
            .description("Secure Journal Entries") // _description
            .transient()
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // `default=lambda self: self.env.company` — the default lambda is
            // registered as the `_default_company_id` method (ORM_DESIGN §13).
            FieldDef::many2one("company_id", "res.company")
                .required(true)
                .readonly(true)
                .default("_default_company_id"),
            FieldDef::char("country_code").related("company_id.account_fiscal_country_id.code"),
            FieldDef::date("hash_date")
                .string("Hash All Entries")
                .required(true)
                .compute("_compute_hash_date")
                .store(true)
                .readonly(false)
                .help("The selected Date"),
            FieldDef::json("chains_to_hash_with_gaps").compute("_compute_data"),
            FieldDef::date("max_hash_date")
                .string("Max Hash Date")
                .compute("_compute_max_hash_date")
                .help("Highest Date such that all posted journal entries prior to (including) the date are secured. Only journal entries after the hard lock date are considered."),
            FieldDef::many2many("unreconciled_bank_statement_line_ids", "account.bank.statement.line", "", "", "")
                .compute("_compute_data")
                .help("All unreconciled bank transactions before the selected date."),
            FieldDef::many2many("not_hashable_unlocked_move_ids", "account.move", "", "", "")
                .compute("_compute_data")
                .help("All unhashable moves before the selected date that are not protected by the Hard Lock Date"),
            FieldDef::many2many("move_to_hash_ids", "account.move", "", "", "")
                .compute("_compute_data")
                .help("All moves that will be hashed"),
            FieldDef::json("warnings").compute("_compute_warnings"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_compute_hash_date", _compute_hash_date).depends(&["max_hash_date"]),
            Method::new("_compute_max_hash_date", _compute_max_hash_date)
                .depends(&["company_id", "company_id.user_hard_lock_date"]),
            Method::new("_get_chains_to_hash", _get_chains_to_hash).model(),
            Method::new("_compute_data", _compute_data)
                .depends(&["company_id", "company_id.user_hard_lock_date", "hash_date"]),
            Method::new("_compute_warnings", _compute_warnings).depends(&[
                "company_id",
                "chains_to_hash_with_gaps",
                "hash_date",
                "not_hashable_unlocked_move_ids",
                "max_hash_date",
                "unreconciled_bank_statement_line_ids",
            ]),
            Method::new("_get_unhashed_moves_in_hashed_period_domain", _get_unhashed_moves_in_hashed_period_domain)
                .model(),
            Method::new("_get_draft_moves_in_hashed_period_domain", _get_draft_moves_in_hashed_period_domain),
            Method::new("action_show_moves", action_show_moves),
            Method::new("action_show_draft_moves_in_hashed_period", action_show_draft_moves_in_hashed_period),
            Method::new("action_secure_entries", action_secure_entries),
        ]
    }
}

method! {
    /// The `default=lambda self: self.env.company` of `company_id`.
    pub async fn _default_company_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let company = recs.env().company().await?;
        Ok(Ret::Value(super::m2o_id_value(&company)))
    }
}

method! {
    /// `_compute_hash_date(self)` (account_secure_entries_wizard.py:61),
    /// `@api.depends('max_hash_date')`.
    pub async fn _compute_hash_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let today = date_context_today(recs, None).await?;
        for wizard in recs.iter() {
            if !wizard.get("hash_date").await?.is_truthy() {
                let max_hash_date = wizard.get("max_hash_date").await?;
                wizard.set("hash_date", super::py_or(&max_hash_date, &Value::from(today))).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_max_hash_date(self)` (account_secure_entries_wizard.py:67),
    /// `@api.depends('company_id', 'company_id.user_hard_lock_date')`.
    pub async fn _compute_max_hash_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let today = date_context_today(recs, None).await?;
        let moves_model = recs.model("account.move");
        for wizard in recs.iter() {
            let company = wizard.recs("company_id").await?;
            // `wizard.with_context(chain_info_warnings=False)._get_chains_to_hash(wizard.company_id, today)`
            let wizard_ctx = wizard.with_context(vals! {"chain_info_warnings": false});
            let chains = chains_to_hash(
                &wizard_ctx,
                &[super::rec_ids_value(&company)?, Value::from(today)],
            )
            .await?;
            // `self.env['account.move'].concat([chain['moves'] for chain in chains_to_hash]
            //     + [chain['not_hashable_unlocked_moves'] for chain in chains_to_hash])`
            let mut moves_parts: Vec<Records> = Vec::new();
            for chain in &chains {
                moves_parts.push(chain_moves(&moves_model, chain)?);
                moves_parts.push(chain_not_hashable(&moves_model, chain)?);
            }
            let moves = moves_model.browse(()).concat(moves_parts)?;
            if !moves.is_empty() {
                // `self.env.execute_query(self.env['account.move']._search([('id', 'in', moves.ids)])
                //     .select(SQL('MIN(date)')))[0][0]`
                let domain = Domain::new(&v!([v!(["id", "in", ids_list_value_of(&moves)])]))?;
                let query = moves_model._search(&domain, 0, None, None, true, false).await?;
                let sql = query.select(&[odoo_tools::sql::SQL::new("MIN(date)")?])?;
                let rows = recs.env().execute_query(&sql).await?;
                let min_date = rows
                    .first()
                    .and_then(|row| row.first())
                    .ok_or_else(|| OdooError::internal("IndexError: list index out of range"))?;
                // `min_date - timedelta(days=1)`
                let min_date = min_date
                    .as_date()
                    .ok_or_else(|| OdooError::internal("_compute_max_hash_date: MIN(date) is not a date"))?;
                wizard.set("max_hash_date", Value::from(min_date - chrono::Duration::days(1))).await?;
            } else {
                wizard.set("max_hash_date", Value::Bool(false)).await?;
            }
        }
        Ok(Ret::None)
    }
}

/// `_get_chains_to_hash(self, company_id, hash_date)` as the computes of this
/// wizard call it: the registered method (the chain dicts with ids) returned
/// as Rust objects.
async fn chains_to_hash(recs: &Records, args: &[Value]) -> OdooResult<Vec<Object>> {
    let ret = recs.call("_get_chains_to_hash", args, &Object::new()).await?;
    let value = ret_value(ret, "_get_chains_to_hash")?;
    let empty = Vec::new();
    Ok(value
        .as_slice()
        .unwrap_or(&empty)
        .iter()
        .filter_map(|item| item.as_object().cloned())
        .collect())
}

/// The `'moves'` of a chain dict (carried as ids by the dynamic call), browsed
/// on the `account.move` model.
fn chain_moves(moves_model: &Records, chain: &Object) -> OdooResult<Records> {
    let ids = chain.get("moves").cloned().unwrap_or(Value::Bool(false));
    Ok(moves_model.browse(ids_of_value(&ids)))
}

/// The `'not_hashable_unlocked_moves'` of a chain dict, browsed likewise.
fn chain_not_hashable(moves_model: &Records, chain: &Object) -> OdooResult<Records> {
    let ids = chain
        .get("not_hashable_unlocked_moves")
        .cloned()
        .unwrap_or(Value::Bool(false));
    Ok(moves_model.browse(ids_of_value(&ids)))
}

method! {
    /// `_get_chains_to_hash(self, company_id, hash_date)` (account_secure_entries_wizard.py:86),
    /// `@api.model`: the chains of moves to hash of the company.
    ///
    /// The chain dicts of `account.move._get_chain_info` carry their
    /// recordsets as ids (contract §14); the port browses them, filters
    /// `remaining_moves` into `not_hashable_unlocked_moves` and carries it
    /// back as ids too.
    pub async fn _get_chains_to_hash(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let company_id: Value = p.get("company_id", Value::Bool(false))?;
        let hash_date: Value = p.get("hash_date", Value::Bool(false))?;
        p.done()?;
        recs.ensure_one()?;
        let company = recs.model("res.company").browse(ids_of_value(&company_id));
        let moves_model = recs.model("account.move");
        // `self._get_unhashed_moves_in_hashed_period_domain(company_id, hash_date, [('state', '=', 'posted')])`
        let domain = ret_value(
            recs.call(
                "_get_unhashed_moves_in_hashed_period_domain",
                &[company_id.clone(), hash_date.clone(), v!([v!(["state", "=", "posted"])])],
                &Object::new(),
            )
            .await?,
            "_get_unhashed_moves_in_hashed_period_domain",
        )?;
        // `self.env['account.move'].sudo()._read_group(domain=..., groupby=['journal_id', 'sequence_prefix'], aggregates=['id:recordset'])`
        let rows = moves_model
            .sudo(true)
            ._read_group(
                &domain,
                &["journal_id".to_string(), "sequence_prefix".to_string()],
                &["id:recordset".to_string()],
                &[],
                0,
                None,
                None,
            )
            .await?;
        let mut res: Vec<Value> = Vec::new();
        for row in rows {
            // `for *__, chain_moves in ...` — the last column is the chain
            let Some(chain_ids) = row.as_slice().and_then(|items| items.last()).and_then(Value::as_slice) else {
                continue;
            };
            let chain_moves = moves_model.browse(ids_of_value(&Value::from_vec(chain_ids.to_vec())));
            // `chain_info = chain_moves._get_chain_info(force_hash=True)` — the
            // account.move models unit owns it; its recordsets travel as ids and
            // the empty result reads as `False`.
            let chain_info = ret_value(
                chain_moves.call("_get_chain_info", &[], &vals! {"force_hash": true}).await?,
                "account.move._get_chain_info",
            )?;
            if !chain_info.is_truthy() {
                continue;
            }
            let mut info = chain_info
                .as_object()
                .cloned()
                .ok_or_else(|| OdooError::internal("_get_chain_info did not return a dict"))?;
            let last_move_hashed = moves_model.browse(ids_of_value(info.get("last_move_hashed").unwrap_or(&Value::Bool(false))));
            // It is possible that some moves cannot be hashed (i.e. after upgrade).
            // We show a warning ('account_not_hashable_unlocked_moves') if that is the case.
            // These moves are ignored for the warning and max_hash_date in case they are protected by the Hard Lock Date
            let not_hashable_unlocked_moves = if !last_move_hashed.is_empty() {
                // `remaining_moves.filtered(lambda move: (not move.inalterable_hash
                //     and move.sequence_number < last_move_hashed.sequence_number
                //     and move.date > self.company_id.user_hard_lock_date))`
                let remaining = moves_model.browse(ids_of_value(info.get("remaining_moves").unwrap_or(&Value::Bool(false))));
                let last_number = last_move_hashed.get("sequence_number").await?;
                let hard_lock_date = company.get("user_hard_lock_date").await?;
                remaining
                    .filtered(|mv| {
                        let last_number = last_number.clone();
                        let hard_lock_date = hard_lock_date.clone();
                        Box::pin(async move {
                            let hashable = !mv.get("inalterable_hash").await?.is_truthy();
                            let older =
                                mv.get("sequence_number").await?.py_cmp(&last_number) == Some(std::cmp::Ordering::Less);
                            let date = mv.get("date").await?;
                            let after_lock = date.py_cmp(&hard_lock_date) == Some(std::cmp::Ordering::Greater);
                            Ok(hashable && older && after_lock)
                        })
                    })
                    .await?
            } else {
                moves_model.browse(())
            };
            info.insert(
                "not_hashable_unlocked_moves".to_string(),
                super::rec_ids_value(&not_hashable_unlocked_moves)?,
            );
            res.push(Value::Object(info));
        }
        Ok(Ret::Value(Value::from_vec(res)))
    }
}

method! {
    /// `_compute_data(self)` (account_secure_entries_wizard.py:116),
    /// `@api.depends('company_id', 'company_id.user_hard_lock_date', 'hash_date')`.
    pub async fn _compute_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let moves_model = recs.model("account.move");
        for wizard in recs.iter() {
            let mut unreconciled_bank_statement_line_ids: Vec<i64> = Vec::new();
            let mut kept_chains: Vec<Object> = Vec::new();
            if wizard.get("hash_date").await?.is_truthy() {
                let company = wizard.recs("company_id").await?;
                let hash_date = wizard.get("hash_date").await?;
                let chains = chains_to_hash(&wizard.clone(), &[super::rec_ids_value(&company)?, hash_date]).await?;
                for chain in chains {
                    if chain
                        .get("warnings")
                        .and_then(Value::as_slice)
                        .is_some_and(|warnings| warnings.iter().any(|warning| warning.as_str() == Some("unreconciled")))
                    {
                        // `chain_info['moves'].statement_line_ids.filtered(lambda l: not l.is_reconciled).ids`
                        let moves = chain_moves(&moves_model, &chain)?;
                        let statement_lines = moves
                            .mapped_recs("statement_line_ids")
                            .await?
                            .filtered(|line| {
                                Box::pin(async move { Ok(!line.get("is_reconciled").await?.is_truthy()) })
                            })
                            .await?;
                        for id in statement_lines.ids() {
                            if let Some(id) = id.as_i64() {
                                unreconciled_bank_statement_line_ids.push(id);
                            }
                        }
                    } else {
                        kept_chains.push(chain);
                    }
                }
            }
            wizard
                .set(
                    "unreconciled_bank_statement_line_ids",
                    v!([command_set(std::mem::take(&mut unreconciled_bank_statement_line_ids))]),
                )
                .await?;
            // `chains_to_hash_with_gaps = [{'first_move_id': ..., 'last_move_id': ...}
            //     for chain in chains_to_hash if 'gap' in chain['warnings']]`
            let mut gaps: Vec<Value> = Vec::new();
            for chain in &kept_chains {
                let has_gap = chain
                    .get("warnings")
                    .and_then(Value::as_slice)
                    .is_some_and(|warnings| warnings.iter().any(|warning| warning.as_str() == Some("gap")));
                if !has_gap {
                    continue;
                }
                let moves = chain_moves(&moves_model, chain)?;
                let first_move = moves.at(0)?;
                let last_move = moves.at(moves.len() as i64 - 1)?;
                gaps.push(v!({
                    "first_move_id": first_move.id()?.to_value(),
                    "last_move_id": last_move.id()?.to_value(),
                }));
            }
            wizard.set("chains_to_hash_with_gaps", Value::from_vec(gaps)).await?;

            let mut not_hashable_unlocked_moves: Vec<i64> = Vec::new();
            let mut move_to_hash_ids: Vec<i64> = Vec::new();
            for chain in &kept_chains {
                for id in ids_of_value(chain.get("not_hashable_unlocked_moves").unwrap_or(&Value::Bool(false))) {
                    if let Some(id) = id.as_i64() {
                        not_hashable_unlocked_moves.push(id);
                    }
                }
                for id in ids_of_value(chain.get("moves").unwrap_or(&Value::Bool(false))) {
                    if let Some(id) = id.as_i64() {
                        move_to_hash_ids.push(id);
                    }
                }
            }
            wizard
                .set("not_hashable_unlocked_move_ids", v!([command_set(not_hashable_unlocked_moves)]))
                .await?;
            wizard.set("move_to_hash_ids", v!([command_set(move_to_hash_ids)])).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_warnings(self)` (account_secure_entries_wizard.py:145),
    /// `@api.depends('company_id', 'chains_to_hash_with_gaps', 'hash_date',
    /// 'not_hashable_unlocked_move_ids', 'max_hash_date',
    /// 'unreconciled_bank_statement_line_ids')`.
    pub async fn _compute_warnings(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let moves_model = recs.model("account.move");
        for wizard in recs.iter() {
            let mut warnings = Object::new();

            if !wizard.get("hash_date").await?.is_truthy() {
                wizard.set("warnings", Value::Object(warnings)).await?;
                continue;
            }

            let unreconciled = wizard.recs("unreconciled_bank_statement_line_ids").await?;
            if !unreconciled.is_empty() {
                // `list(set(...move_id.mapped('sequence_prefix')))` — the Python
                // set is unordered; the port keeps the first-occurrence order.
                let prefixes =
                    super::resequence::distinct_values(&unreconciled.mapped_recs("move_id").await?.mapped("sequence_prefix").await?);
                // `self.env._("...", prefix_info=ignored_sequence_prefixes)` — the
                // English text with the named substitution (translations are data
                // in the port); Python renders the list with `str()`.
                let message = format!(
                    "There are still unreconciled bank transactions before the selected date. \
                     The entries from journal prefixes containing them will not be secured: {}",
                    Value::from_vec(prefixes).py_repr(),
                );
                let action = ret_value(
                    wizard
                        .recs("company_id")
                        .await?
                        .call("_get_unreconciled_statement_lines_redirect_action", &[super::rec_ids_value(&unreconciled)?], &Object::new())
                        .await?,
                    "res.company._get_unreconciled_statement_lines_redirect_action",
                )?;
                warnings.insert(
                    "account_unreconciled_bank_statement_line_ids".to_string(),
                    v!({
                        "message": message,
                        "level": "danger",
                        "action_text": "Review Statements",
                        "action": action,
                    }),
                );
            }

            let draft_domain = ret_value(
                wizard.call("_get_draft_moves_in_hashed_period_domain", &[], &Object::new()).await?,
                "_get_draft_moves_in_hashed_period_domain",
            )?;
            let draft_entries = moves_model.search_count(&draft_domain, Some(1)).await?;
            if draft_entries > 0 {
                let action = ret_value(
                    wizard.call("action_show_draft_moves_in_hashed_period", &[], &Object::new()).await?,
                    "action_show_draft_moves_in_hashed_period",
                )?;
                warnings.insert(
                    "account_unhashed_draft_entries".to_string(),
                    v!({
                        "message": "There are still draft entries before the selected date.",
                        "action_text": "Review Entries",
                        "action": action,
                    }),
                );
            }

            let not_hashable_unlocked_moves = wizard.recs("not_hashable_unlocked_move_ids").await?;
            if !not_hashable_unlocked_moves.is_empty() {
                let action = ret_value(
                    wizard.call("action_show_moves", &[super::rec_ids_value(&not_hashable_unlocked_moves)?], &Object::new()).await?,
                    "action_show_moves",
                )?;
                warnings.insert(
                    "account_not_hashable_unlocked_moves".to_string(),
                    v!({
                        "message": "There are entries that cannot be hashed. They can be protected by the Hard Lock Date.",
                        "action_text": "Review Entries",
                        "action": action,
                    }),
                );
            }

            let chains_with_gaps = wizard.get("chains_to_hash_with_gaps").await?;
            if chains_with_gaps.is_truthy() {
                let mut or_domains: Vec<Domain> = Vec::new();
                for chain in chains_with_gaps.as_slice().unwrap_or(&[]) {
                    let first_move = moves_model.browse(ids_of_value(chain.get("first_move_id").unwrap_or(&Value::Bool(false))));
                    let last_move = moves_model.browse(ids_of_value(chain.get("last_move_id").unwrap_or(&Value::Bool(false))));
                    // `self.env['account.move']._check_company_domain(wizard.company_id)` —
                    // the models unit returns the domain in its list form.
                    let company_domain = ret_value(
                        moves_model
                            .call("_check_company_domain", &[super::m2o_id_value(&wizard.recs("company_id").await?)], &Object::new())
                            .await?,
                        "account.move._check_company_domain",
                    )?;
                    let mut leaves: Vec<Value> = company_domain.as_slice().unwrap_or(&[]).to_vec();
                    leaves.push(v!(["journal_id", "=", super::m2o_value_id(&last_move.get("journal_id").await?)]));
                    leaves.push(v!(["sequence_prefix", "=", last_move.get("sequence_prefix").await?]));
                    leaves.push(v!(["sequence_number", "<=", last_move.get("sequence_number").await?]));
                    leaves.push(v!(["sequence_number", ">=", first_move.get("sequence_number").await?]));
                    or_domains.push(Domain::new(&Value::from_vec(leaves))?);
                }
                let domain = Domain::or_all(or_domains);
                // `self.env['account.journal']._show_sequence_holes(list(domain))`
                let holes_action = ret_value(
                    recs.model("account.journal")
                        .call("_show_sequence_holes", &[Value::from_vec(domain.iter_legacy())], &Object::new())
                        .await?,
                    "account.journal._show_sequence_holes",
                )?;
                let mut action = holes_action.as_object().cloned().unwrap_or_default();
                action.insert(
                    "views".to_string(),
                    v!([
                        v!([xmlid_to_id(recs, "account.view_move_tree_multi_edit").await?, "list"]),
                        v!([xmlid_to_id(recs, "account.view_move_form").await?, "form"]),
                    ]),
                );
                warnings.insert(
                    "account_sequence_gap".to_string(),
                    v!({
                        "message": "Securing these entries will create at least one gap in the sequence.",
                        "action_text": "Review Entries",
                        "action": Value::Object(action),
                    }),
                );
            }

            let hash_date = wizard.get("hash_date").await?;
            let moves_to_hash_after_selected_date = wizard
                .recs("move_to_hash_ids")
                .await?
                .filtered(|mv| {
                    let hash_date = hash_date.clone();
                    Box::pin(async move {
                        let date = mv.get("date").await?;
                        Ok(date.py_cmp(&hash_date) == Some(std::cmp::Ordering::Greater))
                    })
                })
                .await?;
            if !moves_to_hash_after_selected_date.is_empty() {
                let action = ret_value(
                    wizard
                        .call("action_show_moves", &[super::rec_ids_value(&moves_to_hash_after_selected_date)?], &Object::new())
                        .await?,
                    "action_show_moves",
                )?;
                warnings.insert(
                    "account_move_to_secure_after_selected_date".to_string(),
                    v!({
                        "message": "Securing these entries will also secure entries after the selected date.",
                        "action_text": "Review Entries",
                        "action": action,
                    }),
                );
            }

            wizard.set("warnings", Value::Object(warnings)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_unhashed_moves_in_hashed_period_domain(self, company_id, hash_date, domain=False)`
    /// (account_secure_entries_wizard.py:218), `@api.model`: the domain to
    /// find all moves before `self.hash_date` that have not been hashed yet.
    /// We ignore whether hashing is activated for the journal or not.
    ///
    /// The domain travels in its legacy list form through the dynamic calls.
    pub async fn _get_unhashed_moves_in_hashed_period_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let company_id: Value = p.get("company_id", Value::Bool(false))?;
        let hash_date: Value = p.get("hash_date", Value::Bool(false))?;
        let domain: Value = p.opt("domain")?.unwrap_or(Value::Bool(false));
        p.done()?;
        let domain = if domain.is_truthy() {
            Domain::new(&domain)?
        } else {
            Domain::true_() // `domain or Domain.TRUE`
        };
        if !company_id.is_truthy() || !hash_date.is_truthy() {
            return Ok(Ret::Value(Value::from_vec(Domain::false_().iter_legacy())));
        }
        // `fields.Date.to_string(hash_date)` — the ISO shape of a date
        let hash_date_string = hash_date.to_string();
        let conditions = v!([
            v!(["date", "<=", hash_date_string]),
            v!(["company_id", "child_of", single_id(&company_id)]),
            v!(["inalterable_hash", "=", false]),
        ]);
        let result = Domain::and_all(vec![Domain::new(&conditions)?, domain]);
        Ok(Ret::Value(Value::from_vec(result.iter_legacy())))
    }
}

/// The single id of a company argument (Python `company_id.id`; `False` when
/// the recordset is empty).
fn single_id(value: &Value) -> Value {
    match value {
        Value::Int(id) => Value::Int(*id),
        items @ (Value::Array(_) | Value::Tuple(_)) => items
            .as_slice()
            .and_then(|items| items.first())
            .and_then(Value::as_i64)
            .map(Value::Int)
            .unwrap_or(Value::Bool(false)),
        _ => Value::Bool(false),
    }
}

method! {
    /// `_get_draft_moves_in_hashed_period_domain(self)` (account_secure_entries_wizard.py:235).
    pub async fn _get_draft_moves_in_hashed_period_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let company_id = super::rec_ids_value(&recs.recs("company_id").await?)?;
        let hash_date = recs.get("hash_date").await?;
        ret_value(
            recs.call(
                "_get_unhashed_moves_in_hashed_period_domain",
                &[company_id, hash_date, v!([v!(["state", "=", "draft"])])],
                &Object::new(),
            )
            .await?,
            "_get_unhashed_moves_in_hashed_period_domain",
        )
        .map(Ret::Value)
    }
}

method! {
    /// `action_show_moves(self, moves)` (account_secure_entries_wizard.py:239).
    pub async fn action_show_moves(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let moves: Value = p.get("moves", Value::Bool(false))?;
        p.done()?;
        recs.ensure_one()?;
        let moves = recs.model("account.move").browse(ids_of_value(&moves));
        Ok(Ret::Value(v!({
            "view_mode": "list",
            "name": "Journal Entries",
            "res_model": "account.move",
            "type": "ir.actions.act_window",
            "domain": v!([v!(["id", "in", ids_list_value_of(&moves)])]),
            "search_view_id": v!([xmlid_to_id(recs, "account.view_account_move_filter").await?, "search"]),
            "views": v!([
                v!([xmlid_to_id(recs, "account.view_move_tree_multi_edit").await?, "list"]),
                v!([xmlid_to_id(recs, "account.view_move_form").await?, "form"]),
            ]),
        })))
    }
}

method! {
    /// `action_show_draft_moves_in_hashed_period(self)` (account_secure_entries_wizard.py:251).
    pub async fn action_show_draft_moves_in_hashed_period(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        // `list(self._get_draft_moves_in_hashed_period_domain())`
        let domain = ret_value(
            recs.call("_get_draft_moves_in_hashed_period_domain", &[], &Object::new()).await?,
            "_get_draft_moves_in_hashed_period_domain",
        )?;
        Ok(Ret::Value(v!({
            "view_mode": "list,form",
            "name": "Draft Entries",
            "res_model": "account.move",
            "type": "ir.actions.act_window",
            "domain": domain.as_slice().map(<[Value]>::to_vec).unwrap_or_default(),
            "search_view_id": v!([xmlid_to_id(recs, "account.view_account_move_filter").await?, "search"]),
            "views": v!([
                v!([xmlid_to_id(recs, "account.view_move_tree_multi_edit").await?, "list"]),
                v!([xmlid_to_id(recs, "account.view_move_form").await?, "form"]),
            ]),
        })))
    }
}

method! {
    /// `action_secure_entries(self)` (account_secure_entries_wizard.py:263).
    pub async fn action_secure_entries(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;

        if !recs.get("hash_date").await?.is_truthy() {
            return Err(OdooError::user(
                "Set a date. The moves will be secured up to including this date.",
            ));
        }

        let move_to_hash_ids = recs.recs("move_to_hash_ids").await?;
        if move_to_hash_ids.is_empty() {
            return Ok(Ret::None);
        }

        move_to_hash_ids
            .call("_hash_moves", &[], &vals! {"force_hash": true, "raise_if_gap": false})
            .await?;
        Ok(Ret::None)
    }
}

/// `self.env.ref(xmlid).id` — the id of the data record, raising like Python
/// when the xmlid does not exist.
async fn xmlid_to_id(recs: &Records, xmlid: &str) -> OdooResult<Value> {
    let record = recs
        .env()
        .ref_(xmlid, true)
        .await?
        .ok_or_else(|| OdooError::internal(format!("ref(): {xmlid:?} not found")))?;
    Ok(record.id()?.to_value())
}

/// The classes of this unit file, for `defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(AccountSecureEntriesWizard)]
}
