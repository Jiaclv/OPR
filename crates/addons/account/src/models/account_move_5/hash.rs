//! The HASH methods of `account.move`
//! (`odoo/addons/account/models/account_move.py` lines 4747-4967): the
//! integrity hash fields, the move-hash domain, the chains to hash and the
//! hash computation itself.

use odoo::prelude::*;
use odoo_orm::domains::Domain;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::{call_recs, call_value, dumps_sorted_ascii, ids_of_value, rec_ids_value, sha256_hex, MAX_HASH_VERSION};

method! {
    /// `_get_integrity_hash_fields(self)` (account_move.py:4751): use the
    /// latest hash version by default, but keep the old one for backward
    /// compatibility when generating the integrity report.
    pub async fn _get_integrity_hash_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let hash_version = recs.env().context().get("hash_version").and_then(Value::as_i64).unwrap_or(MAX_HASH_VERSION);
        if hash_version == 1 {
            Ok(Ret::Value(v!(["date", "journal_id", "company_id"])))
        } else if hash_version == 2 || hash_version == 3 || hash_version == 4 {
            Ok(Ret::Value(v!(["name", "date", "journal_id", "company_id"])))
        } else {
            Err(OdooError::internal(format!("hash_version={hash_version} doesn't exist")))
        }
    }
}

method! {
    /// `_get_integrity_hash_fields_and_subfields(self)` (account_move.py:4760).
    pub async fn _get_integrity_hash_fields_and_subfields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let hash_fields = call_value(recs.call("_get_integrity_hash_fields", &[], &Object::new()).await?);
        let line_hash_fields = call_value(
            recs
                .recs("line_ids")
                .await?
                .call("_get_integrity_hash_fields", &[], &Object::new())
                .await?,
        );
        let mut subfields = Vec::new();
        if let Some(items) = line_hash_fields.as_slice() {
            for subfield in items {
                subfields.push(Value::from(format!("line_ids.{}", subfield.to_string())));
            }
        }
        let mut fields = hash_fields.as_slice().map(|items| items.to_vec()).unwrap_or_default();
        fields.extend(subfields);
        Ok(Ret::Value(Value::from_vec(fields)))
    }
}

method! {
    /// `_get_move_hash_domain(self, common_domain=False, force_hash=False)`
    /// — `@api.model` (account_move.py:4764): a search domain on
    /// `account.move` checking whether the moves should be hashed.
    ///
    /// Python returns a `Domain` object; the port returns its legacy list
    /// representation (the shape the search APIs take).
    pub async fn _get_move_hash_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let common_domain: Value = p.get("common_domain", Value::Bool(false))?;
        let force_hash: bool = p.get("force_hash", false)?;
        p.done()?;
        // Domain(common_domain or Domain.TRUE) & Domain('state', '=', 'posted')
        let common = if common_domain.is_truthy() {
            Domain::new(&common_domain)?
        } else {
            Domain::true_()
        };
        let domain = common
            .and_(Domain::leaf(&v!("state"), &v!("="), &v!("posted"))?);
        let domain = if force_hash {
            domain
        } else {
            domain.and_(Domain::leaf(&v!("restrict_mode_hash_table"), &v!("="), &Value::Bool(true))?)
        };
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }
}

method! {
    /// `_is_move_restricted(self, move, force_hash=False)` — `@api.model`
    /// (account_move.py:4776): whether a move should be hashed (depending on
    /// journal settings).
    ///
    /// Python takes a `move` recordset; the port takes its ids (contract §14)
    /// and returns the filtered recordset.
    pub async fn _is_move_restricted(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let move_value: Value = p.get("move", Value::Bool(false))?;
        let force_hash: bool = p.get("force_hash", false)?;
        p.done()?;
        let domain = call_value(
            recs.call("_get_move_hash_domain", &[], &vals! {"force_hash": force_hash}).await?,
        );
        let moves = recs.browse(ids_of_value(&move_value));
        let filtered = moves.filtered_domain(&Domain::new(&domain)?).await?;
        Ok(Ret::Records(filtered))
    }
}

method! {
    /// `_hash_moves(self, **kwargs)` (account_move.py:4784).
    pub async fn _hash_moves(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let (_args, kwargs) = p.remaining(); // **kwargs passed to _get_chains_to_hash
        let chains_value = call_value(recs.call("_get_chains_to_hash", &[], &kwargs).await?);
        let mut grant_secure_group_access = false;
        let chains = chains_value.as_slice().map(|items| items.to_vec()).unwrap_or_default();
        for chain in chains {
            let chain = chain
                .as_object()
                .cloned()
                .ok_or_else(|| OdooError::internal("_get_chains_to_hash() must return dicts"))?;
            let moves = recs
                .browse(ids_of_value(
                    chain.get("moves").unwrap_or(&Value::Bool(false)),
                ))
                .sudo(true);
            let previous_hash = chain.get("previous_hash").cloned().unwrap_or(Value::Bool(false));
            // move_hashes = chain['moves'].sudo()._calculate_hashes(chain['previous_hash'])
            let move_hashes = call_value(
                moves
                    .call("_calculate_hashes", &[previous_hash], &Object::new())
                    .await?,
            );
            let move_hashes = move_hashes
                .as_object()
                .cloned()
                .ok_or_else(|| OdooError::internal("_calculate_hashes() must return a dict"))?;
            // for move, move_hash in move_hashes.items(): move.inalterable_hash = move_hash
            // (the Python dict is keyed by the move records; the port keys it
            // by the move ids)
            for (move_id, move_hash) in &move_hashes {
                let move_id: i64 = move_id
                    .parse()
                    .map_err(|_| OdooError::internal("_calculate_hashes() keys must be move ids"))?;
                recs.browse(vec![Id::Db(move_id)]).set("inalterable_hash", move_hash.clone()).await?;
            }
            // If any secured entries belong to journals without 'hash on post',
            // the user should be granted access rights
            let journal_restrict_mode = chain
                .get("journal_restrict_mode")
                .cloned()
                .unwrap_or(Value::Bool(false));
            if !journal_restrict_mode.is_truthy() {
                grant_secure_group_access = true;
            }
            // chain['moves']._message_log_batch(bodies={m.id: ... for m in chain['moves']})
            let mut bodies = Object::new();
            for m in moves.iter() {
                let id = m.id()?;
                let key = match id {
                    Id::Db(db_id) => db_id.to_string(),
                    Id::New(_) => {
                        return Err(OdooError::internal("cannot log a message on a not-yet-saved move"));
                    }
                };
                bodies.insert(key, v!("This journal entry has been secured."));
            }
            moves
                .call(
                    "_message_log_batch",
                    &[],
                    &vals! {"bodies": Value::Object(bodies)},
                )
                .await?;
        }
        if grant_secure_group_access {
            recs.model("res.groups").call("_activate_group_account_secured", &[], &Object::new()).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_chain_info(self, force_hash=False, include_pre_last_hash=False,
    /// early_stop=False)` (account_move.py:4798): all records in `self` must
    /// belong to the same journal and sequence_prefix.
    ///
    /// The Python result dict carries recordsets (`last_move_hashed`, `moves`,
    /// `remaining_moves`) and a set (`warnings`); the port carries their ids
    /// and the warnings as a list (contract §14). The early-stop form returns
    /// the search count.
    pub async fn _get_chain_info(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let force_hash: bool = p.get("force_hash", false)?;
        let include_pre_last_hash: bool = p.get("include_pre_last_hash", false)?;
        let early_stop: bool = p.get("early_stop", false)?;
        p.done()?;
        if recs.is_empty() {
            return Ok(Ret::Value(Value::Bool(false)));
        }
        let move_model = recs.model("account.move").sudo(true);
        // Delegate to the database, instead of
        // max(self, key=lambda m: m.sequence_number)
        let last_move_in_chain = move_model
            .search_fetch(
                &Value::from_vec(vec![v!(["id", "in", rec_ids_value(recs)?])]),
                Some(&["sequence_prefix", "sequence_number", "journal_id", "state", "restrict_mode_hash_table"]),
                0,
                Some(1),
                Some("sequence_number desc"),
            )
            .await?;
        let journal = last_move_in_chain.recs("journal_id").await?;
        let restricted = call_recs(
            recs
                .call(
                    "_is_move_restricted",
                    &[rec_ids_value(&last_move_in_chain)?],
                    &vals! {"force_hash": force_hash},
                )
                .await?,
            &move_model,
        );
        if restricted.is_empty() {
            return Ok(Ret::Value(Value::Bool(false)));
        }
        let common_domain = Value::from_vec(vec![
            v!(["journal_id", "=", journal.get("id").await?]),
            v!(["sequence_prefix", "=", last_move_in_chain.get("sequence_prefix").await?]),
        ]);
        let sequence_number_reset = call_value(
            last_move_in_chain
                .call(
                    "_deduce_sequence_number_reset",
                    &[last_move_in_chain.get("name").await?],
                    &Object::new(),
                )
                .await?,
        )
        .to_string();
        let date_range = call_value(
            last_move_in_chain
                .call(
                    "_get_sequence_date_range",
                    &[Value::from(sequence_number_reset)],
                    &Object::new(),
                )
                .await?,
        );
        let date_start = date_range.idx(0).cloned().ok_or_else(|| OdooError::internal("empty date range"))?;
        let date_end = date_range.idx(1).cloned().ok_or_else(|| OdooError::internal("empty date range"))?;
        let mut hashed_domain_items = common_domain.as_slice().map(|items| items.to_vec()).unwrap_or_default();
        hashed_domain_items.push(v!(["inalterable_hash", "!=", Value::Bool(false)]));
        hashed_domain_items.push(v!(["date", ">=", date_start]));
        hashed_domain_items.push(v!(["date", "<=", date_end]));
        let last_move_hashed = move_model
            .search_fetch(
                &Value::from_vec(hashed_domain_items),
                Some(&["sequence_number", "inalterable_hash"]),
                0,
                Some(1),
                Some("sequence_number desc"),
            )
            .await?;
        let mut domain_items = common_domain.as_slice().map(|items| items.to_vec()).unwrap_or_default();
        domain_items.push(v!(["sequence_number", "<=", last_move_in_chain.get("sequence_number").await?]));
        domain_items.push(v!(["inalterable_hash", "=", Value::Bool(false)]));
        let domain_value = call_value(
            recs
                .call(
                    "_get_move_hash_domain",
                    &[Value::from_vec(domain_items)],
                    &vals! {"force_hash": true},
                )
                .await?,
        );
        let mut domain = Domain::new(&domain_value)?;
        if !last_move_hashed.is_empty() && !include_pre_last_hash {
            // Hash moves only after the last hashed move, not the ones that
            // may have been posted before the journal was set on restrict mode
            domain = domain.and_(Domain::leaf(
                &v!("sequence_number"),
                &v!(">"),
                &last_move_hashed.get("sequence_number").await?,
            )?);
        }
        let domain_value = Value::from_vec(domain.iter_legacy());

        // On the accounting dashboard, we are only interested on whether
        // there are documents to hash or not, so we can stop the computation
        // early if we find at least one document to hash
        if early_stop {
            let count = move_model.search_count(&domain_value, Some(1)).await?;
            return Ok(Ret::Value(Value::Int(count)));
        }
        let moves_to_hash = move_model
            .search_fetch(&domain_value, Some(&["sequence_number"]), 0, None, Some("sequence_number"))
            .await?;
        let mut info = Object::new();
        info.insert(
            "previous_hash".to_string(),
            last_move_hashed.get("inalterable_hash").await?,
        );
        info.insert("last_move_hashed".to_string(), rec_ids_value(&last_move_hashed)?);
        if recs.env().context().get("chain_info_warnings").map_or(true, Value::is_truthy) {
            let mut warnings: Vec<Value> = Vec::new();
            if !moves_to_hash.is_empty() {
                // gap warning
                let sequence_numbers = moves_to_hash.mapped("sequence_number").await?;
                let to_i64 = |value: &Value| {
                    value
                        .as_i64()
                        .ok_or_else(|| OdooError::internal("sequence_number must be an integer"))
                };
                let (first, difference) = if !last_move_hashed.is_empty() {
                    (
                        to_i64(&last_move_hashed.get("sequence_number").await?)?,
                        moves_to_hash.len() as i64,
                    )
                } else {
                    (
                        to_i64(sequence_numbers.first().ok_or_else(|| OdooError::internal("empty moves"))?)?,
                        moves_to_hash.len() as i64 - 1,
                    )
                };
                let last = to_i64(
                    sequence_numbers
                        .last()
                        .ok_or_else(|| OdooError::internal("empty moves"))?,
                )?;
                if first + difference != last {
                    warnings.push(v!("gap"));
                }
                // unreconciled warning
                let has_unreconciled = recs
                    .model("account.bank.statement.line")
                    .search_count(
                        &v!([
                            v!(["move_id", "in", rec_ids_value(&moves_to_hash)?]),
                            v!(["is_reconciled", "=", Value::Bool(false)]),
                        ]),
                        Some(1),
                    )
                    .await?;
                if has_unreconciled != 0 {
                    warnings.push(v!("unreconciled"));
                }
            } else {
                warnings.push(v!("no_document"));
            }
            info.insert("warnings".to_string(), Value::from_vec(warnings));
        }
        let moves = moves_to_hash.sudo(false);
        let remaining_moves = recs.difference(&moves)?;
        info.insert("moves".to_string(), rec_ids_value(&moves)?);
        info.insert("remaining_moves".to_string(), rec_ids_value(&remaining_moves)?);
        Ok(Ret::Value(Value::Object(info)))
    }
}

method! {
    /// `_get_chains_to_hash(self, force_hash=False, raise_if_gap=True,
    /// raise_if_no_document=True, include_pre_last_hash=False,
    /// early_stop=False)` (account_move.py:4891): from a recordset of moves,
    /// retrieve the chains of moves that need to be hashed by taking into
    /// account the last move of each chain of the recordset.
    /// So if we have INV/1, INV/2, INV/3, INV4 that are not hashed yet in the
    /// database but self contains INV/2, INV/3, we will return INV/1, INV/2
    /// and INV/3. Not INV/4.
    pub async fn _get_chains_to_hash(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let force_hash: bool = p.get("force_hash", false)?;
        let raise_if_gap: bool = p.get("raise_if_gap", true)?;
        let raise_if_no_document: bool = p.get("raise_if_no_document", true)?;
        let include_pre_last_hash: bool = p.get("include_pre_last_hash", false)?;
        let early_stop: bool = p.get("early_stop", false)?;
        p.done()?;
        let mut res = Vec::new();
        let by_journal = recs.grouped_field("journal_id").await?;
        for (_key, (_journal_value, journal_moves)) in by_journal {
            let by_prefix = journal_moves.grouped_field("sequence_prefix").await?;
            for (_prefix_key, (_prefix_value, chain_moves)) in by_prefix {
                let chain_info = call_value(
                    chain_moves
                        .call(
                            "_get_chain_info",
                            &[],
                            &vals! {
                                "force_hash": force_hash,
                                "include_pre_last_hash": include_pre_last_hash,
                                "early_stop": early_stop,
                            },
                        )
                        .await?,
                );
                if !chain_info.is_truthy() {
                    continue;
                }
                if early_stop {
                    return Ok(Ret::Value(Value::Bool(true)));
                }
                let mut chain_info = chain_info
                    .as_object()
                    .cloned()
                    .ok_or_else(|| OdooError::internal("_get_chain_info() must return a dict"))?;
                let journal = journal_moves.recs("journal_id").await?;
                chain_info.insert(
                    "journal_restrict_mode".to_string(),
                    journal.get("restrict_mode_hash_table").await?,
                );
                // Python reads `chain_info['warnings']` (KeyError when the
                // context key `chain_info_warnings` disabled them)
                let warnings = chain_info
                    .get("warnings")
                    .cloned()
                    .ok_or_else(|| OdooError::internal("KeyError: 'warnings'"))?;
                let has_warning = |name: &str| {
                    warnings
                        .as_slice()
                        .map(|items| items.iter().any(|item| item.as_str() == Some(name)))
                        .unwrap_or(false)
                };
                if has_warning("unreconciled") {
                    return Err(OdooError::user(
                        "An error occurred when computing the inalterability. All entries have to be reconciled.",
                    ));
                }
                if raise_if_no_document && has_warning("no_document") {
                    return Err(OdooError::user(
                        "This move could not be locked either because some move with the same sequence prefix \
                         has a higher number. You may need to resequence it.",
                    ));
                }
                if raise_if_gap && has_warning("gap") {
                    return Err(OdooError::user(
                        "An error occurred when computing the inalterability. A gap has been detected in the sequence.",
                    ));
                }
                res.push(Value::Object(chain_info));
            }
        }
        if early_stop {
            return Ok(Ret::Value(Value::Bool(false)));
        }
        Ok(Ret::Value(Value::from_vec(res)))
    }
}

method! {
    /// `_calculate_hashes(self, previous_hash)` (account_move.py:4935): the
    /// inalterability hash of every move of `self`.
    ///
    /// Python returns a dict keyed by the move records; the port returns an
    /// object keyed by the move ids (contract §14).
    pub async fn _calculate_hashes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let previous_hash_value: Value = p.get("previous_hash", Value::Bool(false))?;
        p.done()?;
        let hash_version = recs.env().context().get("hash_version").and_then(Value::as_i64).unwrap_or(MAX_HASH_VERSION);

        let mut move2hash = Object::new();
        let mut previous_hash = if previous_hash_value.is_truthy() {
            previous_hash_value.to_string()
        } else {
            String::new()
        };

        for mv in recs.iter() {
            if !previous_hash.is_empty() && previous_hash.starts_with('$') {
                // The hash version is not used for the computation of the next hash
                previous_hash = previous_hash.split('$').nth(2).unwrap_or("").to_string();
            }
            let mut values = Object::new();
            let hash_fields = call_value(mv.call("_get_integrity_hash_fields", &[], &Object::new()).await?);
            if let Some(fields) = hash_fields.as_slice() {
                for fname in fields {
                    let fname = fname.as_str().ok_or_else(|| OdooError::internal("hash field names must be strings"))?;
                    values.insert(fname.to_string(), Value::from(getattrstring(&mv, fname, hash_version).await?));
                }
            }
            for line in mv.recs("line_ids").await?.iter() {
                let line_hash_fields = call_value(line.call("_get_integrity_hash_fields", &[], &Object::new()).await?);
                if let Some(fields) = line_hash_fields.as_slice() {
                    for fname in fields {
                        let fname = fname.as_str().ok_or_else(|| OdooError::internal("hash field names must be strings"))?;
                        // k = 'line_%d_%s' % (line.id, fname)
                        let line_id = match line.id()? {
                            Id::Db(id) => id.to_string(),
                            Id::New(new_id) => new_id.py_str(),
                        };
                        values.insert(
                            format!("line_{line_id}_{fname}"),
                            Value::from(getattrstring(&line, fname, hash_version).await?),
                        );
                    }
                }
            }
            let current_record = dumps_sorted_ascii(&Value::Object(values));
            let hash_string = sha256_hex(&format!("{previous_hash}{current_record}"))?;
            let digest = if hash_version >= 4 { format!("${hash_version}${hash_string}") } else { hash_string };
            let key = match mv.id()? {
                Id::Db(id) => id.to_string(),
                Id::New(new_id) => new_id.py_str(),
            };
            move2hash.insert(key, Value::from(digest.clone()));
            previous_hash = digest;
        }
        Ok(Ret::Value(Value::Object(move2hash)))
    }
}

/// The `_getattrstring(obj, field_name)` inner helper of `_calculate_hashes`
/// (account_move.py:4941): the string a hash field contributes.
async fn getattrstring(obj: &Records, field_name: &str, hash_version: i64) -> OdooResult<String> {
    let field_value = obj.get(field_name).await?;
    let field = obj.class().get_field(field_name)?;
    if field.ty.python_name() == "monetary" && hash_version >= 3 {
        let decimal_places = obj
            .recs("currency_id")
            .await?
            .get("decimal_places")
            .await?
            .as_i64()
            .ok_or_else(|| OdooError::internal("decimal_places must be an integer"))?;
        let amount = field_value
            .to_f64()
            .ok_or_else(|| OdooError::internal("monetary value must be a float"))?;
        return Ok(odoo_tools::float_utils::float_repr(amount, decimal_places)?);
    }
    // a many2one reads as its id already (`field_value = field_value.id`);
    // `str(field_value)` otherwise
    Ok(field_value.to_string())
}
