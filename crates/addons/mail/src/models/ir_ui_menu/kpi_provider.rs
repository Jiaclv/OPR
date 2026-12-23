//! Port of `odoo/addons/mail/models/kpi_provider.py` (unit
//! mail-mdl-ir_ui_menu): the `KpiProvider` extension of `kpi.provider` with
//! the mail activities KPIs.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::identifiers::Id;
use odoo_orm::method;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

/// `re.sub(r'[^a-z0-9]', '_', identifier.lower())`: the identifier
/// normalization (a module-level pattern, compiled once).
static NON_ALNUM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^a-z0-9]").expect("valid NON_ALNUM"));

/// `class KpiProvider(models.AbstractModel)` (kpi_provider.py:6):
/// `_inherit = 'kpi.provider'`.
pub struct KpiProvider;

impl ModelDef for KpiProvider {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["kpi.provider"]) // _inherit, no _name
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model
            Method::new("get_mail_activities_kpi_summary", get_mail_activities_kpi_summary).model(),
            // @api.model
            Method::new("get_kpi_summary", get_kpi_summary).model(),
        ]
    }
}

method! {
    /// `get_mail_activities_kpi_summary(self)` (kpi_provider.py:10),
    /// `@api.model`: the count of mail activities per activity type, as KPI
    /// entries.
    pub async fn get_mail_activities_kpi_summary(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // domain = ['|', ('activity_type_id.kpi_provider_visibility', '=', 'all'),
        //              '&', ('activity_type_id.kpi_provider_visibility', '=', 'own'),
        //                   ('user_id', '=', self.env.uid)]
        let domain = v!([
            "|",
            v!(["activity_type_id.kpi_provider_visibility", "=", "all"]),
            "&",
            v!(["activity_type_id.kpi_provider_visibility", "=", "own"]),
            v!(["user_id", "=", recs.env().uid()]),
        ]);
        // count_by_activity_type = self.env['mail.activity'].sudo()._read_group(
        //     domain=domain, groupby=['activity_type_id'], aggregates=['__count'])
        // — the relational groupby values are ids (see models_read_group.rs).
        let count_by_activity_type = recs
            .model("mail.activity")
            .sudo(true)
            ._read_group(&domain, &["activity_type_id".to_string()], &["__count".to_string()], &[], 0, None, None)
            .await?;

        // activity_types = self.env['mail.activity.type'].browse([pair[0].id for pair in count_by_activity_type])
        // — a falsy group value (unset activity_type_id) is dropped, like
        // Python's browse of a list holding `False`.
        let type_ids: Vec<Id> = count_by_activity_type
            .iter()
            .filter_map(|pair| pair.idx(0).and_then(Value::as_i64).filter(|id| *id != 0).map(Id::Db))
            .collect();
        let activity_types = recs.model("mail.activity.type").browse(type_ids);
        // activity_types_external_ids = activity_types._get_external_ids()
        let activity_types_external_ids = activity_types.get_external_ids().await?;
        let xmlids_of = |id: &Id| -> Vec<String> {
            activity_types_external_ids
                .iter()
                .find(|(key, _)| key == id)
                .map(|(_, xmlids)| xmlids.clone())
                .unwrap_or_default()
        };

        // identifier_by_activity_type_id[act_type.id] = 'mail_activity_type.' + normalized
        let mut identifier_by_activity_type_id: HashMap<i64, String> = HashMap::new();
        for act_type in activity_types.iter() {
            let act_type_id = act_type.id()?;
            let xmlids = xmlids_of(&act_type_id);
            let identifier = if !xmlids.is_empty() {
                xmlids[0].clone()
            } else {
                // identifier = act_type.name — a str in Python (a falsy name
                // would crash `identifier.lower()`; the port raises the same
                // internal error)
                let name = act_type.get("name").await?;
                let Value::Str(name) = name else {
                    return Err(OdooError::internal(format!(
                        "'bool' object has no attribute 'lower' (mail.activity.type.name is {name})",
                    )));
                };
                name
            };
            let normalized_identifier = NON_ALNUM.replace_all(&identifier.to_lowercase(), "_").into_owned();
            identifier_by_activity_type_id
                .insert(act_type_id.as_i64().unwrap_or(0), format!("mail_activity_type.{normalized_identifier}"));
        }

        // return [{'id': ..., 'name': ..., 'type': 'integer', 'value': count} ...]
        let mut result: Vec<Value> = Vec::new();
        for pair in &count_by_activity_type {
            let (act_type, count) = (pair.idx(0).cloned().unwrap_or(Value::Null), pair.idx(1).cloned().unwrap_or(Value::Null));
            let Some(act_type_id) = act_type.as_i64() else {
                // `identifier_by_activity_type_id[act_type.id]` with
                // act_type.id = False: Python raises KeyError (the falsy
                // group value was dropped by browse)
                return Err(OdooError::internal(format!(
                    "KeyError: {act_type} (identifier_by_activity_type_id)",
                )));
            };
            let activity_type = activity_types.browse(vec![Id::Db(act_type_id)]);
            let name = activity_type.get("name").await?;
            let Some(identifier) = identifier_by_activity_type_id.get(&act_type_id) else {
                return Err(OdooError::internal(format!("KeyError: {act_type_id} (identifier_by_activity_type_id)")));
            };
            result.push(v!({"id": identifier, "name": name, "type": "integer", "value": count}));
        }
        Ok(Ret::Value(Value::from_vec(result)))
    }
}

method! {
    /// `get_kpi_summary(self)` (kpi_provider.py:40), `@api.model`: the base
    /// KPIs plus the mail activities ones.
    pub async fn get_kpi_summary(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // result = super().get_kpi_summary()
        let mut result = match cx.call_super(recs, args, kwargs).await? {
            Ret::Value(value) => value.as_slice().map(<[Value]>::to_vec).unwrap_or_default(),
            Ret::None => Vec::new(),
            Ret::Records(_) => {
                return Err(OdooError::internal("kpi.provider.get_kpi_summary did not return a value"));
            }
        };
        // result.extend(self.get_mail_activities_kpi_summary())
        let ret = recs.call("get_mail_activities_kpi_summary", &[], &Object::new()).await?;
        let mail_activities_kpi_summary = super::ret_value(ret, "get_mail_activities_kpi_summary")?;
        if let Some(items) = mail_activities_kpi_summary.as_slice() {
            result.extend(items.iter().cloned());
        }
        Ok(Ret::Value(Value::from_vec(result)))
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_is_a_pure_extension() {
        let def = KpiProvider;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["kpi.provider".to_string()]);
    }

    #[test]
    fn test_methods_are_model_methods() {
        let methods = KpiProvider.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(names, vec!["get_mail_activities_kpi_summary", "get_kpi_summary"]);
        // @api.model
        assert!(methods.iter().all(|m| m.flags.model));
    }

    /// The identifier normalization of `get_mail_activities_kpi_summary`
    /// (kpi_provider.py:29): `re.sub(r'[^a-z0-9]', '_', identifier.lower())`
    /// — `str.lower()` does not strip accents, so every non-ASCII letter is
    /// replaced too.
    #[test]
    fn test_identifier_normalization() {
        let normalize = |identifier: &str| NON_ALNUM.replace_all(&identifier.to_lowercase(), "_").into_owned();
        assert_eq!(normalize("mail.mail_activity_type_todo"), "mail_mail_activity_type_todo");
        assert_eq!(normalize("To-Do"), "to_do");
        assert_eq!(normalize("Àction Ünits"), "_ction__nits");
        assert_eq!(normalize("1 2 3!"), "1_2_3_");
    }
}
