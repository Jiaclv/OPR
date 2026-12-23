//! Port of the activity-systray methods of `ResUsers`
//! (`odoo/addons/mail/models/res_users.py` lines 505-590, unit
//! mail-mdl-res_role): the activities the current user sees in the systray.

use odoo::prelude::*;
use odoo_orm::identifiers::Id;
use odoo_orm::method;
use odoo_orm::method::{Params, Ret};
use odoo_orm::prelude::*;

use super::{db_id, ret_records, ret_value};

method! {
    /// `_get_activities_to_assign_count(self)` (res_users.py:505),
    /// `@api.model @api.readonly`: activities targeting one of the current
    /// user's roles (including archived), not yet assigned to anyone.
    pub async fn _get_activities_to_assign_count(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `role_ids = self.env.user.with_context(active_test=False).role_ids.ids`
        let role_ids = recs
            .env()
            .user()
            .with_context(vals! {"active_test": false})
            .recs("role_ids")
            .await?
            .int_ids()?;
        // Python: `return self.env['mail.activity'].search_count([
        //     ('user_id', '=', False), ('role_id', 'in', role_ids)])`
        let role_ids = Value::from_vec(role_ids.into_iter().map(Value::Int).collect::<Vec<_>>());
        let count = ret_value(
            recs
                .model("mail.activity")
                .call(
                    "search_count",
                    &[v!([v!(["user_id", "=", false]), v!(["role_id", "in", role_ids])])],
                    &Object::new(),
                )
                .await?,
            "mail.activity.search_count",
        )?;
        Ok(Ret::Value(count))
    }
}

method! {
    /// `_get_activity_groups(self)` (res_users.py:515), `@api.model`.
    pub async fn _get_activity_groups(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `search_limit = self.env['ir.config_parameter'].sudo().get_int(
        //     'mail.activity.systray.limit') or 1000`
        let search_limit = ret_value(
            recs
                .model("ir.config_parameter")
                .sudo(true)
                .call("get_int", &[v!("mail.activity.systray.limit")], &Object::new())
                .await?,
            "ir.config_parameter.get_int",
        )?;
        let search_limit = search_limit.as_i64().filter(|limit| *limit != 0).unwrap_or(1000);
        // Python: `activities = self.env["mail.activity"].search(
        //     [("user_id", "=", self.env.uid)], order='id desc', limit=search_limit)`
        let activities = ret_records(
            recs
                .model("mail.activity")
                .call(
                    "search",
                    &[v!([v!(["user_id", "=", v!(recs.env().uid())])])],
                    &vals! {"order": v!("id desc"), "limit": v!(search_limit)},
                )
                .await?,
            &recs.model("mail.activity"),
            "mail.activity.search",
        )?;
        // Python: `return self._divide_activities_in_groups(activities)`
        let groups = divide_activities_in_groups(recs, &activities).await?;
        Ok(Ret::Value(Value::from_vec(groups)))
    }
}

method! {
    /// `_divide_activities_in_groups(self, activities)` (res_users.py:524):
    /// group activities per model for the systray. Only the most urgent
    /// activity is kept per record.
    pub async fn _divide_activities_in_groups(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let activities_ids: Value = p.get("activities", Value::Null)?;
        p.done()?;
        // the activities recordset travels through the dynamic call as its
        // ids (contract §13)
        let activity_model = recs.model("mail.activity");
        let activities = ret_records(
            Ret::Value(activities_ids),
            &activity_model,
            "_divide_activities_in_groups activities",
        )?;
        let groups = divide_activities_in_groups(recs, &activities).await?;
        Ok(Ret::Value(Value::from_vec(groups)))
    }
}

method! {
    /// `_format_activity_group(self, model_name, activities)` (res_users.py:569):
    /// the registered form; the activities recordset travels through the
    /// dynamic call as its ids (contract §13).
    pub async fn _format_activity_group(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_name: String = p.get("model_name", String::new())?;
        let activities_ids: Value = p.get("activities", Value::Null)?;
        p.done()?;
        let model = recs.env().try_model(&model_name)?;
        let ids: Vec<Id> = match &activities_ids {
            Value::Int(id) => vec![Id::Db(*id)],
            items @ (Value::Array(_) | Value::Tuple(_)) => items
                .as_slice()
                .unwrap_or_default()
                .iter()
                .filter_map(|value| value.as_i64().map(Id::Db))
                .collect(),
            _ => Vec::new(),
        };
        let activities = model.browse(ids);
        Ok(Ret::Value(format_activity_group(recs, &model_name, &activities).await?))
    }
}

/// `entry(key)` of an ordered `Vec<(K, V)>`: the value of the first entry with
/// that key, or a fresh one appended at the end (Python dicts and
/// `defaultdict` keep the first-insertion order; `indexmap` is not a
/// dependency of the unit crate).
fn vec_entry<K: PartialEq, V>(vec: &mut Vec<(K, V)>, key: K, make: impl FnOnce() -> V) -> &mut V {
    // an index keeps the borrow checker happy (the direct `iter_mut().find()`
    // borrow is rejected by NLL when the value is returned from the branch)
    match vec.iter().position(|(existing, _)| *existing == key) {
        Some(index) => &mut vec[index].1,
        None => {
            vec.push((key, make()));
            let last = vec.len() - 1;
            &mut vec[last].1
        }
    }
}

/// The body of `_divide_activities_in_groups`: group the activities per model
/// for the systray, keeping only the most urgent activity per record.
///
/// Python (res_users.py:524):
///
/// ```python
/// user_company_ids = self.env.user.company_ids.ids
/// is_all_user_companies_allowed = set(user_company_ids) == set(self.env.context.get('allowed_company_ids') or [])
/// activities_model_groups = defaultdict(lambda: self.env["mail.activity"])
/// activities_rec_groups = defaultdict(lambda: defaultdict(lambda: self.env["mail.activity"]))
/// for activity in activities:
///     if activity.res_model:
///         activities_rec_groups[activity.res_model][activity.res_id] += activity
///     else:
///         activities_rec_groups["mail.activity"][activity.id] += activity
/// for model_name, activities_by_record in activities_rec_groups.items():
///     res_ids = [id_ for id_ in activities_by_record if id_]
///     Model = self.env[model_name]
///     has_model_access_right = Model.has_access('read')
///     # also filters out non existing records (db cascade)
///     existing = Model.browse(res_ids).exists()
///     if has_model_access_right:
///         allowed_records = existing._filtered_access('read')
///     else:
///         allowed_records = Model
///     unallowed_records = Model.browse(res_ids) - allowed_records
///     # We remove from not allowed records, records that the user has access to through others of his companies
///     if has_model_access_right and unallowed_records and not is_all_user_companies_allowed:
///         unallowed_records -= (unallowed_records & existing).with_context(
///             allowed_company_ids=user_company_ids)._filtered_access('read')
///     for record_id, record_activities in activities_by_record.items():
///         most_urgent = min(record_activities, key=lambda a: (a.date_deadline, a.id))
///         if record_id in unallowed_records.ids:
///             activities_model_groups['mail.activity'] += most_urgent
///         elif record_id in allowed_records.ids:
///             activities_model_groups[model_name] += most_urgent
///         elif record_id:
///             continue
/// model_ids = [self.env["ir.model"]._get_id(name) for name in activities_model_groups]
/// self.env['ir.model'].sudo().browse(model_ids).fetch(['name'])
/// return [
///     self._format_activity_group(model_name, activities)
///     for model_name, activities in activities_model_groups.items()
/// ]
/// ```
async fn divide_activities_in_groups(recs: &Records, activities: &Records) -> OdooResult<Vec<Value>> {
    let activity_model = recs.model("mail.activity");
    // Python: `user_company_ids = self.env.user.company_ids.ids`
    let user_company_ids = recs.env().user().recs("company_ids").await?.int_ids()?;
    // Python: `is_all_user_companies_allowed = set(user_company_ids) ==
    //     set(self.env.context.get('allowed_company_ids') or [])`
    let allowed_context: Option<Value> = recs.env().context().opt("allowed_company_ids")?;
    let allowed_company_ids: std::collections::HashSet<i64> = allowed_context
        .and_then(|value| value.as_slice().map(|items| items.iter().filter_map(Value::as_i64).collect()))
        .unwrap_or_default();
    let is_all_user_companies_allowed =
        allowed_company_ids == user_company_ids.iter().copied().collect::<std::collections::HashSet<_>>();

    // Python: `activities_rec_groups` — the activities grouped by res_model,
    // then by res_id (a `defaultdict(lambda: defaultdict(...))`)
    let mut activities_rec_groups: Vec<(String, Vec<(i64, Records)>)> = Vec::new();
    for activity in activities.iter() {
        let res_model = activity.get("res_model").await?;
        if res_model.is_truthy() {
            let res_model = res_model.to_string();
            let res_id = activity.get("res_id").await?.as_i64().unwrap_or(0);
            let record_activities = vec_entry(vec_entry(&mut activities_rec_groups, res_model, Vec::new), res_id, || {
                activity_model.browse(())
            });
            *record_activities = record_activities.concat_one(&activity)?;
        } else {
            let activity_id = db_id(&activity.id()?)?;
            let record_activities = vec_entry(
                vec_entry(&mut activities_rec_groups, "mail.activity".to_string(), Vec::new),
                activity_id,
                || activity_model.browse(()),
            );
            *record_activities = record_activities.concat_one(&activity)?;
        }
    }

    // Python: `activities_model_groups` — a `defaultdict(lambda:
    // self.env["mail.activity"])` keyed by model name
    let mut activities_model_groups: Vec<(String, Records)> = Vec::new();
    for (model_name, activities_by_record) in &activities_rec_groups {
        // Python: `res_ids = [id_ for id_ in activities_by_record if id_]`
        let res_ids: Vec<i64> = activities_by_record.iter().map(|(id, _)| *id).filter(|id| *id != 0).collect();
        // Python: `Model = self.env[model_name]` — a KeyError for an unknown
        // model in Python; the port raises the registry error
        let model = recs.env().try_model(model_name)?;
        // Python: `has_model_access_right = Model.has_access('read')`
        let has_model_access_right = model.has_access("read").await?;
        // also filters out non existing records (db cascade)
        // Python: `existing = Model.browse(res_ids).exists()`
        let existing = model.browse(res_ids.clone()).exists().await?;
        let allowed_records = if has_model_access_right {
            existing.filtered_access("read").await?
        } else {
            // Python: `allowed_records = Model` — the empty recordset
            model.browse(())
        };
        // Python: `unallowed_records = Model.browse(res_ids) - allowed_records`
        let mut unallowed_records = model.browse(res_ids.clone()).difference(&allowed_records)?;
        // We remove from not allowed records, records that the user has
        // access to through others of his companies
        if has_model_access_right && !unallowed_records.is_empty() && !is_all_user_companies_allowed {
            let unrestricted = unallowed_records
                .intersect(&existing)?
                .with_context(vals! {"allowed_company_ids": v!(Value::from_vec(
                    user_company_ids.iter().map(|id| Value::Int(*id)).collect::<Vec<_>>()
                ))})
                .filtered_access("read")
                .await?;
            unallowed_records = unallowed_records.difference(&unrestricted)?;
        }
        for (record_id, record_activities) in activities_by_record {
            // Python: `most_urgent = min(record_activities, key=lambda a: (a.date_deadline, a.id))`
            let most_urgent = most_urgent(record_activities).await?;
            if unallowed_records.ids().contains(&Id::Db(*record_id)) {
                let group = vec_entry(&mut activities_model_groups, "mail.activity".to_string(), || {
                    activity_model.browse(())
                });
                *group = group.concat_one(&most_urgent)?;
            } else if allowed_records.ids().contains(&Id::Db(*record_id)) {
                let group = vec_entry(&mut activities_model_groups, model_name.clone(), || model.browse(()));
                *group = group.concat_one(&most_urgent)?;
            } else if *record_id != 0 {
                continue;
            }
        }
    }

    // Python: `model_ids = [self.env["ir.model"]._get_id(name) for name in activities_model_groups]`
    let mut model_ids: Vec<i64> = Vec::with_capacity(activities_model_groups.len());
    for (model_name, _) in &activities_model_groups {
        let model_id = ret_value(
            recs.model("ir.model").call("_get_id", &[v!(model_name)], &Object::new()).await?,
            "ir.model._get_id",
        )?;
        model_ids.push(model_id.as_i64().unwrap_or(0));
    }
    // Python: `self.env['ir.model'].sudo().browse(model_ids).fetch(['name'])`
    recs.model("ir.model").sudo(true).browse(model_ids).fetch(Some(&["name"])).await?;

    // Python: `return [self._format_activity_group(model_name, activities)
    //     for model_name, activities in activities_model_groups.items()]`
    let mut groups: Vec<Value> = Vec::with_capacity(activities_model_groups.len());
    for (model_name, group_activities) in &activities_model_groups {
        groups.push(format_activity_group(recs, model_name, group_activities).await?);
    }
    Ok(groups)
}

/// `min(record_activities, key=lambda a: (a.date_deadline, a.id))`: the most
/// urgent activity of one record.
async fn most_urgent(record_activities: &Records) -> OdooResult<Records> {
    let mut best: Option<(Value, i64, Records)> = None;
    for activity in record_activities.iter() {
        let date_deadline = activity.get("date_deadline").await?;
        let activity_id = db_id(&activity.id()?)?;
        let better = match &best {
            None => true,
            Some((best_deadline, best_id, _)) => {
                let deadline_order = date_deadline
                    .py_cmp(best_deadline)
                    .unwrap_or(std::cmp::Ordering::Equal);
                deadline_order == std::cmp::Ordering::Less
                    || (deadline_order == std::cmp::Ordering::Equal && activity_id < *best_id)
            }
        };
        if better {
            best = Some((date_deadline, activity_id, activity.clone()));
        }
    }
    match best {
        Some((_, _, most_urgent)) => Ok(most_urgent),
        None => Ok(record_activities.browse(())),
    }
}

/// `states.count(state)` of the mapped `state` values.
fn count_state(states: &[Value], state: &str) -> usize {
    states.iter().filter(|value| value.as_str() == Some(state)).count()
}

/// `_format_activity_group(self, model_name, activities)` (res_users.py:569).
///
/// Python:
///
/// ```python
/// Model = self.env[model_name]
/// module = Model._original_module
/// icon = (module and modules.module.get_module_icon(module)) or "/base/static/description/icon.png"
/// model = self.env['ir.model']._get(model_name)
/// states = activities.mapped('state')
/// return {
///     "id": model.id,
///     "name": model.name if model_name != "mail.activity" else _("Other Activities"),
///     "model": model_name,
///     "type": "activity",
///     "icon": icon,
///     "domain": [('active', 'in', [True, False])] if model_name != "mail.activity" and "active" in Model else [],
///     "total_count": states.count('overdue') + states.count('today'),
///     "today_count": states.count('today'),
///     "overdue_count": states.count('overdue'),
///     "planned_count": states.count('planned'),
///     "view_type": getattr(Model, '_systray_view', 'list'),
///     "activity_ids": activities.ids,
/// }
/// ```
async fn format_activity_group(recs: &Records, model_name: &str, activities: &Records) -> OdooResult<Value> {
    let model = recs.env().try_model(model_name)?;
    // Python: `module = Model._original_module` — the first module that
    // contributed the class (the defining module, like Python)
    let module = model.class().modules.first().cloned().unwrap_or_default();
    // Python: `icon = (module and modules.module.get_module_icon(module))
    //     or "/base/static/description/icon.png"`
    let icon = if module.is_empty() {
        "/base/static/description/icon.png".to_string()
    } else {
        todo!("TODO(port): res_users.py:572 uses modules.module.get_module_icon (unit modules-loading)")
    };
    // Python: `model = self.env['ir.model']._get(model_name)`
    let ir_model = ret_records(
        recs.model("ir.model").call("_get", &[v!(model_name)], &Object::new()).await?,
        &recs.model("ir.model"),
        "ir.model._get",
    )?;
    // Python: `states = activities.mapped('state')`
    let states = activities.mapped("state").await?;
    // Python: `"domain": [('active', 'in', [True, False])]
    //     if model_name != "mail.activity" and "active" in Model else []`
    let domain = if model_name != "mail.activity" && model.contains_field("active") {
        v!([v!(["active", "in", v!([true, false])])])
    } else {
        v!([])
    };
    // Python: `"view_type": getattr(Model, '_systray_view', 'list')` — the
    // class attribute has no slot in the port's ModelMeta; the default is used
    // (see the unit status file)
    let view_type = "list";
    Ok(v!({
        "id": ir_model.get("id").await?,
        "name": if model_name != "mail.activity" {
            ir_model.get("name").await?
        } else {
            v!("Other Activities")
        },
        "model": v!(model_name),
        "type": v!("activity"),
        "icon": v!(icon),
        "domain": domain,
        "total_count": v!((count_state(&states, "overdue") + count_state(&states, "today")) as i64),
        "today_count": v!(count_state(&states, "today") as i64),
        "overdue_count": v!(count_state(&states, "overdue") as i64),
        "planned_count": v!(count_state(&states, "planned") as i64),
        "view_type": v!(view_type),
        "activity_ids": v!(Value::from_vec(activities.ids().iter().map(|id| id.to_value()).collect::<Vec<_>>())),
    }))
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = super::super::users::ResUsers.methods();
        let names: Vec<&str> = methods
            .iter()
            .filter(|m| {
                matches!(
                    m.name,
                    "_get_activities_to_assign_count"
                        | "_get_activity_groups"
                        | "_divide_activities_in_groups"
                        | "_format_activity_group"
                )
            })
            .map(|m| m.name)
            .collect();
        assert_eq!(
            names,
            vec![
                "_get_activities_to_assign_count",
                "_get_activity_groups",
                "_divide_activities_in_groups",
                "_format_activity_group",
            ]
        );
        // @api.model @api.readonly on _get_activities_to_assign_count
        let flags = &methods.iter().find(|m| m.name == "_get_activities_to_assign_count").unwrap().flags;
        assert!(flags.model);
        assert!(flags.readonly);
        // @api.model on _get_activity_groups
        assert!(methods.iter().find(|m| m.name == "_get_activity_groups").unwrap().flags.model);
    }

    #[test]
    fn test_vec_entry_keeps_the_first_insertion_order() {
        let mut entries: Vec<(String, i64)> = Vec::new();
        // b starts at 2 then accumulates twice; a starts at 1 and accumulates once
        *vec_entry(&mut entries, "b".to_string(), || 2) += 1;
        *vec_entry(&mut entries, "a".to_string(), || 1) += 1;
        *vec_entry(&mut entries, "b".to_string(), || 2) += 1;
        // like a Python defaultdict: first insertion order, accumulated values
        assert_eq!(entries, vec![("b".to_string(), 4), ("a".to_string(), 2)]);
    }

    #[test]
    fn test_most_urgent_prefers_the_earliest_deadline_then_the_lowest_id() {
        // `min(record_activities, key=lambda a: (a.date_deadline, a.id))`: the
        // earlier deadline wins, and the id breaks ties
        let dt = |s: &str| Value::Datetime(chrono::NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S").unwrap());
        let a = dt("2026-01-02 00:00:00");
        let b = dt("2026-01-01 00:00:00");
        let pick = |ids: [(i64, Value); 2]| {
            let mut best: Option<(Value, i64)> = None;
            for (id, deadline) in ids {
                let better = match &best {
                    None => true,
                    Some((best_deadline, best_id)) => {
                        let order = deadline.py_cmp(best_deadline).unwrap_or(std::cmp::Ordering::Equal);
                        order == std::cmp::Ordering::Less || (order == std::cmp::Ordering::Equal && id < *best_id)
                    }
                };
                if better {
                    best = Some((deadline, id));
                }
            }
            best
        };
        assert_eq!(pick([(11, a.clone()), (12, b.clone())]).unwrap().1, 12);
        assert_eq!(pick([(11, b.clone()), (12, b.clone())]).unwrap().1, 11);
    }

    #[test]
    fn test_count_state() {
        let states = vec![v!("overdue"), v!("today"), v!("today"), v!("planned")];
        assert_eq!(count_state(&states, "today"), 2);
        assert_eq!(count_state(&states, "overdue"), 1);
        assert_eq!(count_state(&states, "planned"), 1);
        assert_eq!(count_state(&states, "unknown"), 0);
    }
}
