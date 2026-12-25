//! Port of `odoo/addons/utm/models/utm_source.py` (59 lines): the `utm.source`
//! model — the marketing sources of the tracking mixin.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::identifiers::Id;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::{ModelMeta, SqlConstraint};

use super::utm_mixin;

/// `utm.source` (utm_source.py:7).
pub struct UtmSource;

impl ModelDef for UtmSource {
    fn module(&self) -> &'static str {
        "utm"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("utm.source")
            .description("UTM Source")
            .sql_constraint(SqlConstraint::new("_unique_name", "UNIQUE(name)", "The name must be unique"))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![FieldDef::char("name").string("Source Name").required(true).translate(false).copy(true)]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("create", create).model().create_multi(),
            Method::new("_generate_name", _generate_name),
            Method::new("_unlink_except_utm_source_record", _unlink_except_utm_source_record).ondelete(false),
        ]
    }
}

odoo_orm::method! {
    /// `create(self, vals_list)` (utm_source.py:19, `@api.model_create_multi`):
    /// make every name unique through the utm.mixin helper.
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list_value: Value = p.get("vals_list", Value::Null)?;
        // a single dict of values is accepted for backward compatibility
        let vals_list: Vec<Value> = match vals_list_value {
            Value::Object(_) => vec![vals_list_value],
            value => Vec::<Value>::from_value(&value)?,
        };
        p.done()?;
        let mut vals_list: Vec<Object> = vals_list
            .iter()
            .map(|vals| {
                vals.as_object().cloned().ok_or_else(|| {
                    OdooError::internal(format!("invalid vals in create: {}", vals.py_repr()))
                })
            })
            .collect::<OdooResult<_>>()?;
        let names: Vec<Value> = vals_list
            .iter()
            .map(|vals| vals.get("name").cloned().unwrap_or(null))
            .collect();
        let Ret::Value(new_names) = recs
            .model("utm.mixin")
            .call("_get_unique_names", &[v!(recs.model_name()), Value::from_vec(names)], &Object::new())
            .await?
        else {
            return Err(OdooError::internal("_get_unique_names did not return a value"));
        };
        let Some(new_names) = new_names.as_array() else {
            return Err(OdooError::internal("_get_unique_names did not return a list"));
        };
        for (vals, new_name) in vals_list.iter_mut().zip(new_names.iter()) {
            vals.insert("name".to_string(), new_name.clone());
        }
        // `super().create(vals_list)`
        cx.call_super(recs, &[Value::from_vec(vals_list)], kwargs).await
    }
}

odoo_orm::method! {
    /// `_generate_name(self, record, content)` (utm_source.py:25): generate
    /// the UTM source name based on the content of the source.
    ///
    /// Deviation: `record` travels as ids (the recordsets cross the dynamic
    /// call boundary as ids, contract §14); the model of `record`
    /// (`record._name`) cannot cross that boundary — the port stops at the
    /// `ir.model._get(record._name)` line (no in-tree caller).
    pub async fn _generate_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let record_ids: Value = p.get("record", null)?;
        let content: Value = p.get("content", Value::Null)?;
        p.done()?;
        let Some(content) = content.as_str().filter(|text| !text.is_empty()) else {
            return Ok(Ret::Value(v!(false)));
        };
        let content = content.replace('\n', " ");
        let _content = if content.chars().count() >= 24 {
            // `content[:20]` counts unicode characters, like Python
            let head: String = content.chars().take(20).collect();
            format!("{head}...")
        } else {
            content
        };

        let record_ids: Vec<Id> = match &record_ids {
            Value::Null => Vec::new(),
            value => value.to_ids().unwrap_or_default().into_iter().map(Id::Db).collect(),
        };
        let record = recs.browse(record_ids);
        // `record.create_date or fields.Datetime.today()`
        let create_date = record.get("create_date").await?;
        let _create_date = create_date.as_datetime().unwrap_or_else(odoo_orm::fields_temporal::datetime_today);
        // Python: `self.env['ir.model']._get(record._name).name` — the model of
        // the record is not recoverable from its ids
        todo!("TODO(port): utm_source.py:35 record._name -- a recordset parameter crosses as ids, its model is unknown")
        // the remaining shape, for when the model name crosses:
        // _('%(content)s (%(model_description)s created on %(create_date)s)',
        //   content=_content, model_description=..., create_date=fields.Date.to_string(create_date))
    }
}

odoo_orm::method! {
    /// `_unlink_except_utm_source_record(self)` (utm_source.py:44,
    /// `@api.ondelete(at_uninstall=False)`): the required sources cannot be
    /// deleted.
    pub async fn _unlink_except_utm_source_record(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `self.env['utm.mixin'].SELF_REQUIRED_UTM_REF` — the property
        // of this unit (see `utm_mixin::self_required_utm_ref`)
        let utm_source_xml_ids = utm_mixin::SELF_REQUIRED_UTM_REF
            .iter()
            .filter(|(_key, (_label, model))| *model == "utm.source")
            .map(|(key, _value)| *key);

        for xml_id in utm_source_xml_ids {
            let utm_source = recs.env().ref_(xml_id, false).await?;
            if let Some(utm_source) = utm_source {
                if utm_source.is_empty() {
                    continue;
                }
                if recs.contains(&utm_source)? {
                    let name = utm_source.get("name").await?.to_string();
                    return Err(OdooError::user(format!(
                        "Oops, you can't delete the Source '{name}'.\n\
                         Doing so would be like tearing down a load-bearing wall \u{2014} not the best idea."
                    )));
                }
            }
        }
        Ok(Ret::None)
    }
}
