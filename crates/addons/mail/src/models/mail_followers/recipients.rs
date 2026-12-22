//! Port of the follower-data queries of
//! `odoo/addons/mail/models/mail_followers.py` lines 51-349 (unit
//! mail-mdl-mail_followers): `_get_mail_doc_to_followers` and
//! `_get_recipient_data` — the private tools fetching the followers data for
//! the notification machinery. They are registered on `MailFollowers` by the
//! sibling module `followers`.

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

method! {
    /// `_get_mail_doc_to_followers(mail_ids)` (mail_followers.py:56),
    /// `@api.model`: get partner mail recipients that follows the related
    /// record of the mails.
    ///
    /// :param mail_ids: mail_mail ids
    /// :return: for each (model, document_id): list of partner ids that are
    ///   followers
    ///
    /// The Python result is a dict keyed by `(model, doc_id)` tuples; the port
    /// keys its `Value::Object` entries by ``"{model},{doc_id}"`` (a `Value`
    /// object cannot carry tuple keys — see the unit status file).
    pub async fn _get_mail_doc_to_followers(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let Some(mail_ids): Option<Value> = p.opt("mail_ids")? else {
            return Err(OdooError::internal(
                "_get_mail_doc_to_followers() missing 1 required positional argument: 'mail_ids'",
            ));
        };
        p.done()?;
        if !mail_ids.is_truthy() {
            return Ok(Ret::Value(v!({})));
        }
        recs.model("mail.mail").flush_model(Some(&["mail_message_id", "recipient_ids", "recipient_cc_ids"])).await?;
        recs.model("mail.followers").flush_model(Some(&["partner_id", "res_model", "res_id"])).await?;
        recs.model("mail.message").flush_model(Some(&["model", "res_id"])).await?;
        // mail_mail_res_partner_rel and mail_mail_res_partner_cc_rel are the join tables
        // for the m2m recipient_ids and recipient_cc_ids fields
        let mail_ids_tuple = match mail_ids.as_slice() {
            Some(items) => Value::Tuple(items.to_vec()),
            None => Value::Tuple(vec![mail_ids.clone()]),
        };
        recs.env().cr().execute_named(r#"
              WITH mail_partner AS (
                    SELECT mail_mail_id, res_partner_id FROM mail_mail_res_partner_rel
                 UNION ALL
                    SELECT mail_mail_id, res_partner_id FROM mail_mail_res_partner_cc_rel)
            SELECT message.model, message.res_id, mail_partner.res_partner_id
              FROM mail_mail mail
              JOIN mail_partner ON mail_partner.mail_mail_id = mail.id
              JOIN mail_message message ON mail.mail_message_id = message.id
              JOIN mail_followers follower ON message.model = follower.res_model
               AND message.res_id = follower.res_id
               AND mail_partner.res_partner_id = follower.partner_id
             WHERE mail.id IN %(mail_ids)s
        "#, &vals! {"mail_ids": mail_ids_tuple}).await?;
        // Using a set because of the union all that could return duplicate partner if send in "To" and "Cc".
        let rows: Vec<Vec<Value>> = recs.env().cr().fetchall().await?;
        // (model, doc_id, partner ids in first-seen order — the Python set)
        let mut docs: Vec<(String, i64, Vec<i64>)> = Vec::new();
        for row in rows {
            let Some(model) = row.first().and_then(Value::as_str) else {
                return Err(OdooError::internal("_get_mail_doc_to_followers: the query did not return a model"));
            };
            let model = model.to_string();
            let Some(doc_id) = row.get(1).and_then(Value::as_i64) else {
                return Err(OdooError::internal("_get_mail_doc_to_followers: the query did not return a document id"));
            };
            let Some(partner_id) = row.get(2).and_then(Value::as_i64) else {
                return Err(OdooError::internal("_get_mail_doc_to_followers: the query did not return a partner id"));
            };
            match docs.iter_mut().find(|(doc_model, doc, _)| *doc_model == model && *doc == doc_id) {
                Some((_, _, partners)) => {
                    if !partners.contains(&partner_id) {
                        partners.push(partner_id);
                    }
                }
                None => docs.push((model, doc_id, vec![partner_id])),
            }
        }
        let mut doc_to_followers = Object::new();
        for (model, doc_id, partners) in docs {
            doc_to_followers.insert(format!("{model},{doc_id}"), Value::from_vec(partners));
        }
        Ok(Ret::Value(doc_to_followers.into()))
    }
}

/// The ``records`` argument of `_get_recipient_data` across the dynamic-call
/// boundary. Python passes any ``mail.thread`` recordset; a `Value` cannot
/// carry one (contract §14), so the port encodes it as a
/// ``(model_name, [ids])`` tuple (`Value::Tuple`) and `False` for an empty or
/// missing recordset — the encoding the callers must follow (see the unit
/// status file). The model name is only read when the recordset is truthy,
/// exactly like the Python method does.
fn records_of_value(value: &Value) -> OdooResult<Option<(String, Vec<i64>)>> {
    match value {
        Value::Bool(false) | Value::Null => Ok(None),
        Value::Tuple(items) if items.len() == 2 => {
            let Some(model_name) = items[0].as_str() else {
                return Err(OdooError::internal(
                    "_get_recipient_data: records must encode (model_name, ids)",
                ));
            };
            let ids = items[1].as_slice().map_or_else(Vec::new, |ids| {
                ids.iter().filter_map(Value::as_i64).collect()
            });
            Ok(Some((model_name.to_string(), ids)))
        }
        _ => Err(OdooError::internal(
            "_get_recipient_data: records must encode (model_name, ids) or be falsy",
        )),
    }
}

method! {
    /// `_get_recipient_data(records, message_type, subtype_id, pids=None)`
    /// (mail_followers.py:91): fetch recipients data based on a subtype.
    ///
    /// The purpose of this method is to fetch all data necessary to notify
    /// recipients in a single query. It fetches data from:
    ///
    /// * followers of records that follow the given subtype, if ``records``
    ///   and ``subtype_id`` are set;
    /// * partners if ``pids`` is given.
    ///
    /// :param records: fetch data from followers of ``records`` that follow
    ///   ``subtype_id`` (see [`records_of_value`] for the encoding across the
    ///   dynamic-call boundary);
    /// :param message_type: ``mail.message.message_type``, in order to
    ///   allow custom behavior depending on it (SMS for example);
    /// :param subtype_id: ``mail.message.subtype`` to check against
    ///   followers;
    /// :param pids: additional set of partner IDs from which to fetch
    ///   recipient data independently from following status.
    ///
    /// :returns: recipients data based on ``record.ids`` if given, else a
    ///   generic ``0`` key to keep a dict-like return format. Each item
    ///   is a dict keyed by recipient partner IDs, with the following
    ///   keys (the Python int keys become strings in the returned
    ///   `Value::Object`):
    ///
    ///   * ``active`` -- ``partner.active``;
    ///   * ``email_normalized`` -- ``partner.email_normalized``;
    ///   * ``id`` -- ``res.partner`` ID;
    ///   * ``is_follower`` -- ``True`` if linked to a record and if the
    ///     partner is a follower;
    ///   * ``lang`` -- ``partner.lang``;
    ///   * ``name`` -- ``partner.name``;
    ///   * ``groups`` -- groups of the partner's user (see ``uid``). If
    ///     several users of the same kind (e.g. several internal users)
    ///     exist, groups are concatenated (a Python `set`, a list here);
    ///   * ``notif`` -- notification type (``'inbox'`` or ``'email'``).
    ///     Overrides may change this value (e.g. ``'sms'`` in the SMS
    ///     module);
    ///   * ``share`` -- whether the partner is a customer (no user or
    ///     share user);
    ///   * ``ushare`` -- if the partner has users, whether all are
    ///     shared (public or portal);
    ///   * ``type`` -- summary of partner usage (``'portal'``,
    ///     ``'customer'``, ``'user'``);
    ///   * ``uid`` -- linked ``res.users`` ID. If several users exist,
    ///     preference is given to internal user, then share users.
    pub async fn _get_recipient_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let Some(records_value): Option<Value> = p.opt("records")? else {
            return Err(OdooError::internal(
                "_get_recipient_data() missing 1 required positional argument: 'records'",
            ));
        };
        let Some(message_type): Option<String> = p.opt("message_type")? else {
            return Err(OdooError::internal(
                "_get_recipient_data() missing 1 required positional argument: 'message_type'",
            ));
        };
        let Some(subtype_id): Option<Value> = p.opt("subtype_id")? else {
            return Err(OdooError::internal(
                "_get_recipient_data() missing 1 required positional argument: 'subtype_id'",
            ));
        };
        let pids: Option<Vec<i64>> = p.opt("pids")?;
        p.done()?;
        let records = records_of_value(&records_value)?;
        let (records_model, records_ids) = match &records {
            Some((model, ids)) => (model.clone(), ids.clone()),
            None => (String::new(), Vec::new()),
        };
        recs.model("mail.followers").flush_model(Some(&["partner_id", "subtype_ids"])).await?;
        recs.model("mail.message.subtype").flush_model(Some(&["internal"])).await?;
        recs.model("res.users").flush_model(Some(&["notification_type", "active", "partner_id", "group_ids"])).await?;
        recs.model("res.partner").flush_model(Some(&["active", "email_normalized", "name", "partner_share"])).await?;
        recs.model("res.groups").flush_model(Some(&["user_ids"])).await?;
        // res: the rows, in the 12-column shape of the first query
        // (partner_id, is_active, email_normalized, lang, name, pshare, uid,
        //  ushare, notif, groups, res_id, is_follower)
        let res: Vec<Vec<Value>>;
        // if we have records and a subtype: we have to fetch followers, unless being
        // in user notification mode (contact only pids)
        if message_type != "user_notification" && records_value.is_truthy() && subtype_id.is_truthy() {
            let pids_list = pids.clone().unwrap_or_default();
            recs.env().cr().execute(r#"
    WITH sub_followers AS (
        SELECT fol.partner_id AS pid,
               fol.id AS fid,
               fol.res_id AS res_id,
               TRUE as is_follower,
               COALESCE(subrel.follow, FALSE) AS subtype_follower,
               COALESCE(subrel.internal, FALSE) AS internal
          FROM mail_followers fol
     LEFT JOIN LATERAL (
            SELECT TRUE AS follow,
                   subtype.internal AS internal
              FROM mail_followers_mail_message_subtype_rel m
         LEFT JOIN mail_message_subtype subtype ON subtype.id = m.mail_message_subtype_id
             WHERE m.mail_followers_id = fol.id AND m.mail_message_subtype_id = %s
            ) subrel ON TRUE
         WHERE fol.res_model = %s
               AND fol.res_id IN %s

     UNION ALL

        SELECT res_partner.id AS pid,
               0 AS fid,
               0 AS res_id,
               FALSE as is_follower,
               FALSE as subtype_follower,
               FALSE as internal
          FROM res_partner
         WHERE res_partner.id = ANY(%s)
    )
    SELECT partner.id as pid,
           partner.active as active,
           partner.email_normalized AS email_normalized,
           partner.lang as lang,
           partner.name as name,
           partner.partner_share as pshare,
           sub_user.uid as uid,
           COALESCE(sub_user.share, FALSE) as ushare,
           COALESCE(sub_user.notification_type, 'email') as notif,
           sub_user.groups as groups,
           sub_followers.res_id as res_id,
           sub_followers.is_follower as _insert_followerslower
      FROM res_partner partner
      JOIN sub_followers ON sub_followers.pid = partner.id
                        AND (sub_followers.internal IS NOT TRUE OR partner.partner_share IS NOT TRUE)
 LEFT JOIN LATERAL (
        SELECT users.id AS uid,
               users.share AS share,
               users.notification_type AS notification_type,
               ARRAY_AGG(groups_rel.gid) FILTER (WHERE groups_rel.gid IS NOT NULL) AS groups
          FROM res_users users
     LEFT JOIN res_groups_users_rel groups_rel ON groups_rel.uid = users.id
         WHERE users.partner_id = partner.id AND users.active
      GROUP BY users.id,
               users.share,
               users.notification_type
      ORDER BY users.share ASC NULLS FIRST, users.id ASC
         FETCH FIRST ROW ONLY
         ) sub_user ON TRUE

     WHERE sub_followers.subtype_follower OR partner.id = ANY(%s)
"#, &[
                subtype_id.clone(),
                Value::from(records_model.as_str()),
                Value::Tuple(records_ids.iter().map(|id| Value::Int(*id)).collect()),
                Value::from_vec(pids_list.clone()),
                Value::from_vec(pids_list),
            ]).await?;
            res = recs.env().cr().fetchall().await?;
        }
        // partner_ids and records: no sub query for followers but check for follower status
        else if pids.as_ref().is_some_and(|pids| !pids.is_empty()) && records_value.is_truthy() {
            recs.env().cr().execute(r#"
    SELECT partner.id as pid,
           partner.active as active,
           partner.email_normalized AS email_normalized,
           partner.lang as lang,
           partner.name as name,
           partner.partner_share as pshare,
           sub_user.uid as uid,
           COALESCE(sub_user.share, FALSE) as ushare,
           COALESCE(sub_user.notification_type, 'email') as notif,
           sub_user.groups as groups,
           ARRAY_AGG(fol.res_id) FILTER (WHERE fol.res_id IS NOT NULL) AS res_ids
      FROM res_partner partner
 LEFT JOIN mail_followers fol ON fol.partner_id = partner.id
                              AND fol.res_model = %s
                              AND fol.res_id IN %s
 LEFT JOIN LATERAL (
        SELECT users.id AS uid,
               users.share AS share,
               users.notification_type AS notification_type,
               ARRAY_AGG(groups_rel.gid) FILTER (WHERE groups_rel.gid IS NOT NULL) AS groups
          FROM res_users users
     LEFT JOIN res_groups_users_rel groups_rel ON groups_rel.uid = users.id
         WHERE users.partner_id = partner.id AND users.active
      GROUP BY users.id,
               users.share,
               users.notification_type
      ORDER BY users.share ASC NULLS FIRST, users.id ASC
         FETCH FIRST ROW ONLY
         ) sub_user ON TRUE

     WHERE partner.id IN %s
  GROUP BY partner.id,
           sub_user.uid,
           sub_user.share,
           sub_user.notification_type,
           sub_user.groups
"#, &[
                Value::from(records_model.as_str()),
                Value::Tuple(records_ids.iter().map(|id| Value::Int(*id)).collect()),
                Value::Tuple(pids.clone().unwrap_or_default().into_iter().map(Value::Int).collect()),
            ]).await?;
            let simplified_res: Vec<Vec<Value>> = recs.env().cr().fetchall().await?;
            // simplified query contains res_ids -> flatten it by making it a list
            // with res_id and add follower status
            let mut flattened_rows: Vec<Vec<Value>> = Vec::new();
            for item in simplified_res {
                let (base, res_ids) = item.split_at(item.len() - 1);
                let res_ids = &res_ids[0];
                if !res_ids.is_truthy() {
                    // keep res_ids Falsy (global), set as not follower
                    let mut flattened = base.to_vec();
                    flattened.push(Value::Bool(false));
                    flattened_rows.push(flattened);
                } else {
                    // generate an entry for each res_id with partner being follower
                    for res_id in res_ids.as_slice().unwrap_or(&[]) {
                        let mut flattened = base.to_vec();
                        flattened.push(res_id.clone());
                        flattened.push(Value::Bool(true));
                        flattened_rows.push(flattened);
                    }
                }
            }
            res = flattened_rows;
        }
        // only partner ids: no follower status involved, fetch only direct recipients information
        else if pids.as_ref().is_some_and(|pids| !pids.is_empty()) {
            recs.env().cr().execute(r#"
    SELECT partner.id as pid,
           partner.active as active,
           partner.email_normalized AS email_normalized,
           partner.lang as lang,
           partner.name as name,
           partner.partner_share as pshare,
           sub_user.uid as uid,
           COALESCE(sub_user.share, FALSE) as ushare,
           COALESCE(sub_user.notification_type, 'email') as notif,
           sub_user.groups as groups,
           0 as res_id,
           FALSE as is_follower
      FROM res_partner partner
 LEFT JOIN LATERAL (
        SELECT users.id AS uid,
               users.share AS share,
               users.notification_type AS notification_type,
               ARRAY_AGG(groups_rel.gid) FILTER (WHERE groups_rel.gid IS NOT NULL) AS groups
          FROM res_users users
     LEFT JOIN res_groups_users_rel groups_rel ON groups_rel.uid = users.id
         WHERE users.partner_id = partner.id AND users.active
      GROUP BY users.id,
               users.share,
               users.notification_type
      ORDER BY users.share ASC NULLS FIRST, users.id ASC
         FETCH FIRST ROW ONLY
         ) sub_user ON TRUE

     WHERE partner.id IN %s
  GROUP BY partner.id,
           sub_user.uid,
           sub_user.share,
           sub_user.notification_type,
           sub_user.groups
"#, &[Value::Tuple(pids.clone().unwrap_or_default().into_iter().map(Value::Int).collect())]).await?;
            res = recs.env().cr().fetchall().await?;
        } else {
            res = Vec::new();
        }

        let doc_res_ids: Vec<i64> = if records_value.is_truthy() { records_ids } else { vec![0] };
        // (res_id, {str(partner_id): follower data}) — Python's doc_infos dict
        let mut doc_infos: Vec<(i64, Object)> =
            doc_res_ids.iter().map(|res_id| (*res_id, Object::new())).collect();
        for row in res {
            let wrong_shape =
                || OdooError::internal("_get_recipient_data: the query did not return the expected 12 columns");
            let partner_id = row.first().ok_or_else(wrong_shape)?.clone();
            let is_active = row.get(1).ok_or_else(wrong_shape)?.clone();
            let email_normalized = row.get(2).ok_or_else(wrong_shape)?.clone();
            let lang = row.get(3).ok_or_else(wrong_shape)?.clone();
            let name = row.get(4).ok_or_else(wrong_shape)?.clone();
            let pshare = row.get(5).ok_or_else(wrong_shape)?.clone();
            let uid = row.get(6).ok_or_else(wrong_shape)?.clone();
            let ushare = row.get(7).ok_or_else(wrong_shape)?.clone();
            let notif = row.get(8).ok_or_else(wrong_shape)?.clone();
            let groups_value = row.get(9).ok_or_else(wrong_shape)?.clone();
            let res_id = row.get(10).ok_or_else(wrong_shape)?.clone();
            let is_follower = row.get(11).ok_or_else(wrong_shape)?.clone();
            let to_update: Vec<i64> = if res_id.is_truthy() {
                vec![res_id.as_i64().unwrap_or(0)]
            } else {
                doc_res_ids.clone()
            };
            // add transitive closure of implied groups; note that the field
            // all_implied_ids relies on ormcache'd data, which shouldn't add
            // more queries
            let group_ids: Vec<i64> = groups_value
                .as_slice()
                .map(|groups| groups.iter().filter_map(Value::as_i64).collect())
                .unwrap_or_default();
            let groups = recs.model("res.groups").browse(group_ids).recs("all_implied_ids").await?.int_ids()?;
            for res_id_to_update in to_update {
                // avoid updating already existing information, unnecessary dict update
                if !res_id.is_truthy() {
                    let partner_key = partner_id.to_string();
                    if let Some((_, info)) = doc_infos.iter_mut().find(|(rid, _)| *rid == res_id_to_update) {
                        if info.contains_key(&partner_key) {
                            continue;
                        }
                    }
                }
                let mut follower_data = vals! {
                    "active": is_active.clone(),
                    "email_normalized": email_normalized.clone(),
                    "id": partner_id.clone(),
                    "is_cc": false,
                    "is_follower": is_follower.clone(),
                    "lang": lang.clone(),
                    "name": name.clone(),
                    // Python: a `set` of group ids; a list here (see the unit status file)
                    "groups": Value::from_vec(groups.clone()),
                    "notif": notif.clone(),
                    "share": pshare.clone(),
                    "uid": uid.clone(),
                    "ushare": ushare.clone(),
                };
                // additional information
                if follower_data.get("ushare").is_some_and(Value::is_truthy) {
                    // any type of share user
                    follower_data.insert("type".to_string(), v!("portal"));
                } else if follower_data.get("share").is_some_and(Value::is_truthy) {
                    // no user, is share -> customer (partner only)
                    follower_data.insert("type".to_string(), v!("customer"));
                } else {
                    // has a user not share -> internal user
                    follower_data.insert("type".to_string(), v!("user"));
                }
                let Some((_, info)) = doc_infos.iter_mut().find(|(rid, _)| *rid == res_id_to_update) else {
                    return Err(OdooError::internal(format!("KeyError: {res_id_to_update}")));
                };
                info.insert(partner_id.to_string(), Value::Object(follower_data));
            }
        }

        let mut result = Object::new();
        for (res_id, info) in doc_infos {
            result.insert(res_id.to_string(), Value::Object(info));
        }
        Ok(Ret::Value(result.into()))
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// The `records` argument encoding: `False` for no recordset, a
    /// `(model, ids)` tuple otherwise.
    #[test]
    fn test_records_of_value() {
        assert!(records_of_value(&Value::Bool(false)).unwrap().is_none());
        assert!(records_of_value(&Value::Null).unwrap().is_none());
        let encoded = Value::Tuple(vec![v!("mail.thread"), Value::from_vec([1, 4, 9])]);
        let decoded = records_of_value(&encoded).unwrap().unwrap();
        assert_eq!(decoded.0, "mail.thread");
        assert_eq!(decoded.1, vec![1, 4, 9]);
        // a recordset value without a model name is an error
        assert!(records_of_value(&Value::from_vec([1, 2])).is_err());
        assert!(records_of_value(&Value::Int(1)).is_err());
    }
}
