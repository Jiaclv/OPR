//! Port of the subscription helpers of
//! `odoo/addons/mail/models/mail_followers.py` lines 351-524 (unit
//! mail-mdl-mail_followers): `_get_subscription_data`, `_insert_followers`,
//! `_add_default_followers` and `_add_followers` — the private tools fetching
//! and generating new subscriptions. They are registered on `MailFollowers`
//! by the sibling module `followers`.

use std::collections::{HashMap, HashSet};

use odoo::prelude::*;
use odoo_orm::identifiers::Id;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_orm::query::Query;
use odoo_tools::sql::{SqlArg, SQL};

use super::ret_value;

/// The two dicts the `_add_followers` family returns, decoded from the
/// `(new, update)` tuple the dynamic calls carry (`new` keyed by res_id,
/// `update` keyed by follower id — Python int keys as strings).
fn two_objects_of_value(value: &Value, what: &str) -> OdooResult<(Object, Object)> {
    let items = value
        .as_slice()
        .filter(|items| items.len() == 2)
        .ok_or_else(|| OdooError::internal(format!("{what} did not return a (new, update) pair")))?;
    let new = items[0]
        .as_object()
        .cloned()
        .ok_or_else(|| OdooError::internal(format!("{what} did not return a (new, update) pair")))?;
    let update = items[1]
        .as_object()
        .cloned()
        .ok_or_else(|| OdooError::internal(format!("{what} did not return a (new, update) pair")))?;
    Ok((new, update))
}

/// `str` → `i64`: the Python int keys of the returned dicts are strings in
/// the `Value::Object`s; parse them back (a malformed key is an internal
/// error, like the `KeyError` Python would raise on a non-int key).
fn int_key(key: &str, what: &str) -> OdooResult<i64> {
    key.parse::<i64>()
        .map_err(|_| OdooError::internal(format!("{what}: key {key:?} is not an id")))
}

method! {
    /// `_get_subscription_data(doc_data, pids=None, include_pshare=False,
    /// include_active=False)` (mail_followers.py:351): fetch follower data
    /// from several documents of a given model. MailFollowers can be filtered
    /// given partner IDs and channel IDs.
    ///
    /// :param doc_data: list of pair (res_model, res_ids) that are the
    ///   documents from which we want to have subscription data (encoded as
    ///   a list of ``(model_name, [ids])`` tuples across the dynamic-call
    ///   boundary);
    /// :param pids: optional partner to filter; if None take all, otherwise
    ///   limitate to pids
    /// :param include_pshare: optional join in partner to fetch their share
    ///   status
    /// :param include_active: optional join in partner to fetch their active
    ///   flag
    ///
    /// :return: list of followers data which is a list of tuples containing
    ///   follower ID, document ID, partner ID, followed subtype IDs,
    ///   share status of partner (returned only if include_pshare is True)
    ///   active flag status of partner (returned only if include_active is
    ///   True)
    pub async fn _get_subscription_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let Some(doc_data): Option<Value> = p.opt("doc_data")? else {
            return Err(OdooError::internal(
                "_get_subscription_data() missing 1 required positional argument: 'doc_data'",
            ));
        };
        let pids: Option<Vec<i64>> = p.opt("pids")?;
        let include_pshare: bool = p.get("include_pshare", false)?;
        let include_active: bool = p.get("include_active", false)?;
        p.done()?;

        let sudo_recs = recs.sudo(true);
        let query = Query::new(Some(&sudo_recs), None, None)?;
        let fol = query.table();

        if pids.as_ref().is_some_and(|pids| !pids.is_empty()) {
            query.add_where(SQL::format(
                "%s IN %s",
                [
                    SqlArg::Sql(fol.get("partner_id")?),
                    SqlArg::Value(Value::Tuple(pids.iter().flatten().map(|pid| Value::Int(*pid)).collect())),
                ],
            )?)?;
        } else if pids.is_some() {
            // `elif pids is not None`: an explicitly empty partner list
            query.add_where(SQL::format("%s IS NULL", [SqlArg::Sql(fol.get("partner_id")?)])?)?;
        }

        // `for rm, rids in doc_data` — the pairs the caller encoded as
        // (model_name, [ids]) tuples
        let Some(doc_pairs) = doc_data.as_slice() else {
            return Err(OdooError::internal(
                "_get_subscription_data: doc_data must encode (model_name, ids) pairs",
            ));
        };
        let mut clauses = Vec::with_capacity(doc_pairs.len());
        for pair in doc_pairs {
            let Some(pair) = pair.as_slice() else {
                return Err(OdooError::internal(
                    "_get_subscription_data: doc_data must encode (model_name, ids) pairs",
                ));
            };
            if pair.len() != 2 {
                return Err(OdooError::internal(
                    "_get_subscription_data: doc_data must encode (model_name, ids) pairs",
                ));
            }
            let rids = pair[1]
                .as_slice()
                .map(|ids| Value::Tuple(ids.to_vec()))
                .unwrap_or(Value::Tuple(Vec::new()));
            clauses.push(SqlArg::Sql(SQL::format(
                "(%s = %s AND %s IN %s)",
                [
                    SqlArg::Sql(fol.get("res_model")?),
                    SqlArg::Value(pair[0].clone()),
                    SqlArg::Sql(fol.get("res_id")?),
                    SqlArg::Value(rids),
                ],
            )?));
        }
        query.add_where(SQL::format("(%s)", [SqlArg::Sql(SQL::new(" OR ")?.join(clauses)?)])?)?;

        let fol_rel = fol.make_alias("rel");
        // Python passes `to_flush=self._fields['subtype_ids']` to SQL(); the
        // port's SQL carries no flush metadata, so the field is flushed here
        // (see the unit status file).
        recs.flush_model(Some(&["subtype_ids"])).await?;
        query.add_join(
            "LEFT JOIN",
            fol_rel.clone(),
            Some("mail_followers_mail_message_subtype_rel".into()),
            SQL::format("%s = %s", [SqlArg::Sql(fol_rel.get("mail_followers_id")?), SqlArg::Sql(fol.id()?)])?,
        )?;

        let mut columns = vec![
            fol.id()?,
            fol.get("res_id")?,
            fol.get("partner_id")?,
            SQL::format("array_agg(%s)", [SqlArg::Sql(fol_rel.get("mail_message_subtype_id")?)])?,
        ];
        let mut group_by = vec![fol.id()?];
        if include_pshare {
            columns.push(fol.get_path_sql("partner_id.partner_share").await?);
            group_by.push(columns.last().cloned().ok_or_else(|| OdooError::internal("no column"))?);
        }
        if include_active {
            columns.push(fol.get_path_sql("partner_id.active").await?);
            group_by.push(columns.last().cloned().ok_or_else(|| OdooError::internal("no column"))?);
        }
        query.set_groupby(Some(SQL::new(",")?.join(group_by.into_iter().map(SqlArg::Sql))?));
        let rows = recs.env().execute_query(&query.select(&columns)?).await?;
        Ok(Ret::Value(Value::from_vec(
            rows.into_iter().map(|row| Value::from_vec(row)).collect::<Vec<_>>(),
        )))
    }
}

method! {
    /// `_insert_followers(res_model, res_ids, partner_ids, subtypes=None,
    /// customer_ids=None, check_existing=True, existing_policy='skip')`
    /// (mail_followers.py:405): main internal method allowing to create or
    /// update followers for documents, given a res_model and the document
    /// res_ids. This method does not handle access rights. This is the role
    /// of the caller to ensure there is no security breach.
    ///
    /// :param subtypes: see ``_add_followers``. If not given, default ones
    ///   are computed;
    /// :param customer_ids: see ``_add_default_followers``;
    /// :param check_existing: see ``_add_followers``;
    /// :param existing_policy: see ``_add_followers``.
    pub async fn _insert_followers(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let Some(res_model): Option<String> = p.opt("res_model")? else {
            return Err(OdooError::internal(
                "_insert_followers() missing 1 required positional argument: 'res_model'",
            ));
        };
        let Some(res_ids): Option<Vec<i64>> = p.opt("res_ids")? else {
            return Err(OdooError::internal(
                "_insert_followers() missing 1 required positional argument: 'res_ids'",
            ));
        };
        let Some(partner_ids): Option<Vec<i64>> = p.opt("partner_ids")? else {
            return Err(OdooError::internal(
                "_insert_followers() missing 1 required positional argument: 'partner_ids'",
            ));
        };
        let subtypes: Option<Value> = p.opt("subtypes")?;
        let customer_ids: Option<Vec<i64>> = p.opt("customer_ids")?;
        let check_existing: bool = p.get("check_existing", true)?;
        let existing_policy: String = p.get("existing_policy", "skip".to_string())?;
        p.done()?;

        let sudo_self = recs.sudo(true).with_context(vals! {"default_partner_id": false});
        let partner_ids_value = Value::from_vec(partner_ids.clone());
        let (new, upd) = if !subtypes.as_ref().is_some_and(Value::is_truthy) {
            // no subtypes -> default computation, no force, skip existing
            let ret = recs
                .call(
                    "_add_default_followers",
                    &[v!(res_model.clone()), Value::from_vec(res_ids.clone()), partner_ids_value.clone()],
                    &vals! {
                        "customer_ids": customer_ids.clone().map(Value::from_vec).unwrap_or(Value::Null),
                        "check_existing": check_existing,
                        "existing_policy": existing_policy.clone(),
                    },
                )
                .await?;
            two_objects_of_value(&ret_value(ret, "mail.followers._add_default_followers")?, "_add_default_followers")?
        } else {
            let ret = recs
                .call(
                    "_add_followers",
                    &[
                        v!(res_model.clone()),
                        Value::from_vec(res_ids.clone()),
                        partner_ids_value.clone(),
                        subtypes.clone().unwrap_or(Value::Null),
                    ],
                    &vals! {
                        "check_existing": check_existing,
                        "existing_policy": existing_policy.clone(),
                    },
                )
                .await?;
            two_objects_of_value(&ret_value(ret, "mail.followers._add_followers")?, "_add_followers")?
        };
        if !new.is_empty() {
            let mut vals_list: Vec<Object> = Vec::new();
            for (res_id, values_list) in &new {
                let res_id = int_key(res_id, "_insert_followers")?;
                for values in values_list.as_slice().unwrap_or(&[]) {
                    let mut vals = values
                        .as_object()
                        .cloned()
                        .ok_or_else(|| OdooError::internal("_insert_followers: a new-follower value is not a dict"))?;
                    vals.insert("res_id".to_string(), Value::Int(res_id));
                    vals_list.push(vals);
                }
            }
            sudo_self.create(vals_list).await?;
        }
        for (fol_id, values) in &upd {
            let fol_id = Id::Db(int_key(fol_id, "_insert_followers")?);
            let vals = values
                .as_object()
                .cloned()
                .ok_or_else(|| OdooError::internal("_insert_followers: an update value is not a dict"))?;
            sudo_self.browse(vec![fol_id]).write(vals).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_add_default_followers(res_model, res_ids, partner_ids,
    /// customer_ids=None, check_existing=True, existing_policy='skip')`
    /// (mail_followers.py:439): shortcut to ``_add_followers`` that computes
    /// default subtypes. Existing followers are skipped as their subscription
    /// is considered as more important compared to new default subscription.
    ///
    /// :param customer_ids: optional list of partner ids that are customers.
    ///   It is used if computing default subtype is necessary and allow to
    ///   avoid the check of partners being customers (no user or share user).
    ///   It is just a matter of saving queries if the info is already known;
    /// :param check_existing: see ``_add_followers``;
    /// :param existing_policy: see ``_add_followers``;
    ///
    /// :return: see ``_add_followers``.
    pub async fn _add_default_followers(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let Some(res_model): Option<String> = p.opt("res_model")? else {
            return Err(OdooError::internal(
                "_add_default_followers() missing 1 required positional argument: 'res_model'",
            ));
        };
        let Some(res_ids): Option<Vec<i64>> = p.opt("res_ids")? else {
            return Err(OdooError::internal(
                "_add_default_followers() missing 1 required positional argument: 'res_ids'",
            ));
        };
        let Some(partner_ids): Option<Vec<i64>> = p.opt("partner_ids")? else {
            return Err(OdooError::internal(
                "_add_default_followers() missing 1 required positional argument: 'partner_ids'",
            ));
        };
        let mut customer_ids: Option<Vec<i64>> = p.opt("customer_ids")?;
        let check_existing: bool = p.get("check_existing", true)?;
        let existing_policy: String = p.get("existing_policy", "skip".to_string())?;
        p.done()?;
        if partner_ids.is_empty() {
            return Ok(Ret::Value(Value::Tuple(vec![v!({}), v!({})])));
        }

        // default, _, external = self.env['mail.message.subtype'].default_subtypes(res_model)
        let subtypes_value = ret_value(
            recs.model("mail.message.subtype")
                .call("default_subtypes", &[v!(res_model.clone())], &Object::new())
                .await?,
            "mail.message.subtype.default_subtypes",
        )?;
        let subtypes = subtypes_value.as_slice().ok_or_else(|| {
            OdooError::internal("mail.message.subtype.default_subtypes did not return a (default, _, external) tuple")
        })?;
        let ids_of = |value: &Value| -> Vec<i64> {
            value.as_slice().map(|ids| ids.iter().filter_map(Value::as_i64).collect()).unwrap_or_default()
        };
        let default_ids = ids_of(&subtypes[0]);
        let external_ids = ids_of(&subtypes[2]);
        if !partner_ids.is_empty() && customer_ids.is_none() {
            let domain = v!([
                v!(["id", "in", Value::from_vec(partner_ids.clone())]),
                v!(["partner_share", "=", true]),
            ]);
            customer_ids =
                Some(recs.model("res.partner").sudo(true).search(&domain, 0, None, None).await?.int_ids()?);
        }

        let customer_set: HashSet<i64> = customer_ids.unwrap_or_default().into_iter().collect();
        let mut p_stypes = Object::new();
        for partner_id in &partner_ids {
            let sids = if customer_set.contains(partner_id) { &external_ids } else { &default_ids };
            p_stypes.insert(partner_id.to_string(), Value::from_vec(sids.clone()));
        }

        let ret = recs
            .call(
                "_add_followers",
                &[
                    v!(res_model),
                    Value::from_vec(res_ids),
                    Value::from_vec(partner_ids),
                    Value::Object(p_stypes),
                ],
                &vals! {
                    "check_existing": check_existing,
                    "existing_policy": existing_policy,
                },
            )
            .await?;
        Ok(Ret::Value(ret_value(ret, "mail.followers._add_followers")?))
    }
}

method! {
    /// `_add_followers(res_model, res_ids, partner_ids, subtypes,
    /// check_existing=False, existing_policy='skip')` (mail_followers.py:464):
    /// internal method that generates values to insert or update followers.
    /// Callers have to handle the result, for example by making a valid ORM
    /// command, inserting or updating directly follower records, ... This
    /// method returns two main data:
    ///
    /// * first one is a dict which keys are res_ids. Value is a list of dict
    ///   of values valid for creating new followers for the related res_id;
    /// * second one is a dict which keys are follower ids. Value is a dict of
    ///   values valid for updating the related follower record;
    ///
    /// :param subtypes: optional subtypes for new partner followers. This
    ///   is a dict whose keys are partner IDs and value subtype IDs for that
    ///   partner (the keys as strings in the port's `Value::Object`);
    /// :param check_existing: if True, check for existing followers for given
    ///   documents and handle them according to existing_policy parameter.
    ///   Setting to False allows to save some computation if caller is sure
    ///   there are no conflict for followers;
    /// :param existing_policy: if check_existing, tells what to do with
    ///   already existing followers:
    ///
    ///   * skip: simply skip existing followers, do not touch them;
    ///   * force: update existing with given subtypes only;
    ///   * replace: replace existing with new subtypes (like force without
    ///     old / new follower);
    ///   * update: gives an update dict allowing to add missing subtypes (no
    ///     subtype removal);
    pub async fn _add_followers(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let Some(res_model): Option<String> = p.opt("res_model")? else {
            return Err(OdooError::internal(
                "_add_followers() missing 1 required positional argument: 'res_model'",
            ));
        };
        let Some(res_ids): Option<Vec<i64>> = p.opt("res_ids")? else {
            return Err(OdooError::internal(
                "_add_followers() missing 1 required positional argument: 'res_ids'",
            ));
        };
        let Some(partner_ids): Option<Vec<i64>> = p.opt("partner_ids")? else {
            return Err(OdooError::internal(
                "_add_followers() missing 1 required positional argument: 'partner_ids'",
            ));
        };
        let Some(subtypes): Option<Value> = p.opt("subtypes")? else {
            return Err(OdooError::internal(
                "_add_followers() missing 1 required positional argument: 'subtypes'",
            ));
        };
        let check_existing: bool = p.get("check_existing", false)?;
        let existing_policy: String = p.get("existing_policy", "skip".to_string())?;
        p.done()?;

        let _res_ids: Vec<i64> = if !res_ids.is_empty() { res_ids.clone() } else { vec![0] };
        // data_fols: follower id -> (res_id, partner id, subtype ids)
        let mut data_fols: Vec<(i64, i64, Option<i64>, Vec<i64>)> = Vec::new();
        let mut doc_pids: HashMap<i64, HashSet<i64>> =
            _res_ids.iter().map(|res_id| (*res_id, HashSet::new())).collect();

        if check_existing && !res_ids.is_empty() {
            // `_get_subscription_data([(res_model, res_ids)], partner_ids or None)`
            let pids_arg =
                if !partner_ids.is_empty() { Value::from_vec(partner_ids.clone()) } else { Value::Null };
            let ret = recs
                .call(
                    "_get_subscription_data",
                    &[Value::from_vec([Value::Tuple(vec![v!(res_model.clone()), Value::from_vec(res_ids.clone())])])],
                    &vals! {"pids": pids_arg},
                )
                .await?;
            let rows = ret_value(ret, "mail.followers._get_subscription_data")?;
            for row in rows.as_slice().unwrap_or(&[]) {
                let Some(cols) = row.as_slice() else {
                    return Err(OdooError::internal(
                        "_add_followers: _get_subscription_data did not return rows",
                    ));
                };
                let Some(fid) = cols.first().and_then(Value::as_i64) else {
                    return Err(OdooError::internal(
                        "_add_followers: _get_subscription_data row without follower id",
                    ));
                };
                let Some(rid) = cols.get(1).and_then(Value::as_i64) else {
                    return Err(OdooError::internal(
                        "_add_followers: _get_subscription_data row without res_id",
                    ));
                };
                let pid = cols.get(2).and_then(Value::as_i64).filter(|pid| *pid != 0);
                let sids: Vec<i64> = cols
                    .get(3)
                    .and_then(Value::as_slice)
                    .map(|sids| sids.iter().filter_map(Value::as_i64).collect())
                    .unwrap_or_default();
                if existing_policy != "force" {
                    if let Some(pid) = pid {
                        if let Some(doc) = doc_pids.get_mut(&rid) {
                            doc.insert(pid);
                        }
                    }
                }
                data_fols.push((fid, rid, pid, sids));
            }

            if existing_policy == "force" {
                let ids: Vec<Id> = data_fols.iter().map(|(fid, _, _, _)| Id::Db(*fid)).collect();
                recs.sudo(true).browse(ids).unlink().await?;
            }
        }

        let mut new: Object = Object::new();
        let mut update: Object = Object::new();
        // Python iterates `set(partner_ids or [])`: an unordered set; the port
        // keeps the first-seen order (see the unit status file).
        let mut partner_set: Vec<i64> = Vec::new();
        for partner_id in partner_ids.iter().copied() {
            if !partner_set.contains(&partner_id) {
                partner_set.push(partner_id);
            }
        }
        for res_id in &_res_ids {
            for partner_id in &partner_set {
                let is_existing = doc_pids.get(res_id).is_some_and(|pids| pids.contains(partner_id));
                if !is_existing {
                    let subtypes_for = subtypes
                        .as_object()
                        .and_then(|subtypes| subtypes.get(&partner_id.to_string()))
                        .cloned()
                        .unwrap_or(Value::Array(Vec::new()));
                    let entry = new.entry(res_id.to_string()).or_insert_with(|| Value::Array(Vec::new()));
                    let Value::Array(items) = entry else {
                        return Err(OdooError::internal("_add_followers: a new-follower entry is not a list"));
                    };
                    // `Command.set(subtypes[partner_id])` — `(6, False, [sids])`
                    items.push(Value::Object(vals! {
                        "res_model": res_model.clone(),
                        "partner_id": *partner_id,
                        "subtype_ids": v!([v!([6, false, subtypes_for])]),
                    }));
                } else if existing_policy == "replace" || existing_policy == "update" {
                    let found = data_fols
                        .iter()
                        .find(|(_, rid, pid, _)| *rid == *res_id && *pid == Some(*partner_id));
                    let (fol_id, sids) = match found {
                        Some((fid, _, _, sids)) => (Some(*fid), sids.clone()),
                        None => (None, Vec::new()),
                    };
                    let subtypes_for: Vec<i64> = subtypes
                        .as_object()
                        .and_then(|subtypes| subtypes.get(&partner_id.to_string()))
                        .and_then(Value::as_slice)
                        .map(|sids| sids.iter().filter_map(Value::as_i64).collect())
                        .unwrap_or_default();
                    let new_sids: Vec<i64> =
                        subtypes_for.iter().copied().filter(|sid| !sids.contains(sid)).collect();
                    let old_sids: Vec<i64> = sids.iter().copied().filter(|sid| !subtypes_for.contains(sid)).collect();
                    let mut update_cmd: Vec<Value> = Vec::new();
                    if fol_id.is_some() && !new_sids.is_empty() {
                        // `Command.link(sid)` — `(4, sid)`
                        update_cmd.extend(new_sids.iter().map(|sid| v!([4, *sid])));
                    }
                    if fol_id.is_some() && !old_sids.is_empty() && existing_policy == "replace" {
                        // `Command.unlink(sid)` — `(3, sid)`
                        update_cmd.extend(old_sids.iter().map(|sid| v!([3, *sid])));
                    }
                    if !update_cmd.is_empty() {
                        // Python guards `if fol_id and ...` before filling
                        // update_cmd: fol_id is always set here
                        let Some(fol_id) = fol_id else {
                            return Err(OdooError::internal("_add_followers: an update without follower id"));
                        };
                        update.insert(
                            fol_id.to_string(),
                            Value::Object(vals! {"subtype_ids": Value::from_vec(update_cmd)}),
                        );
                    }
                }
            }
        }

        Ok(Ret::Value(Value::Tuple(vec![Value::Object(new), Value::Object(update)])))
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_two_objects_of_value_decodes_the_pair() {
        let pair = Value::Tuple(vec![
            v!({"1": v!([6, false, v!([1, 2])])}),
            v!({"2": v!({"subtype_ids": v!([])})}),
        ]);
        let (new, update) = two_objects_of_value(&pair, "test").unwrap();
        assert_eq!(new.len(), 1);
        assert_eq!(update.len(), 1);
        // not a pair
        assert!(two_objects_of_value(&v!({}), "test").is_err());
        assert!(two_objects_of_value(&v!([1, 2]), "test").is_err());
    }

    #[test]
    fn test_int_key_parses_the_object_keys() {
        assert_eq!(int_key("42", "test").unwrap(), 42);
        assert!(int_key("False", "test").is_err());
    }
}
