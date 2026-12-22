//! Port of `odoo/addons/base/report/report_base_report_irmodulereference.py`
//! (unit base-ir-module).

use odoo_orm::addon::ModelDef;
use odoo_orm::prelude::*;

use super::RetExt;

/// `ReportBaseReport_Irmodulereference(models.AbstractModel)`: `_name =
/// 'report.base.report_irmodulereference'`.
pub struct ReportBaseReportIrmodulereference;

impl ModelDef for ReportBaseReportIrmodulereference {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("report.base.report_irmodulereference")
            .description("Module Reference Report (base)")
            .abstract_()
    }

    fn fields(&self) -> Vec<FieldDef> {
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_object_find", _object_find).model(),
            Method::new("_fields_find", _fields_find),
            Method::new("_get_report_values", _get_report_values).model(),
        ]
    }
}

odoo_orm::method! {
    /// `_object_find(self, module)` (report_base_report_irmodulereference.py:11,
    /// `@api.model`): the ir.model records documented by the module.
    async fn _object_find(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let module_ids: Option<Vec<i64>> = p.opt("module")?;
        let module = match module_ids {
            Some(ids) => recs.model("ir.module.module").browse(ids),
            None => recs.model("ir.module.module").browse(()),
        };
        p.done()?;
        let data = recs
            .model("ir.model.data")
            .sudo(true)
            .search(
                &v!([
                    v!(["model", "=", "ir.model"]),
                    v!(["module", "=", module.get("name").await?.to_string()]),
                    v!(["res_id", "!=", false]),
                ]),
                0,
                None,
                None,
            )
            .await?;
        let res_ids = data.mapped("res_id").await?;
        let ids: Vec<Id> = res_ids.iter().filter_map(|id| Id::from_value(id).ok()).collect();
        Ok(Ret::Records(recs.model("ir.model").browse(ids)))
    }
}

odoo_orm::method! {
    /// `_fields_find(self, model, module)`
    /// (report_base_report_irmodulereference.py:21): the sorted field
    /// descriptions of the model's custom fields documented by the module.
    async fn _fields_find(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model: String = p.get("model", String::new())?;
        let module_ids: Option<Vec<i64>> = p.opt("module")?;
        let module = match module_ids {
            Some(ids) => recs.model("ir.module.module").browse(ids),
            None => recs.model("ir.module.module").browse(()),
        };
        p.done()?;
        let fname_wildcard = format!("field_{}_%", model.replace('.', "_"));
        let data = recs
            .model("ir.model.data")
            .sudo(true)
            .search(
                &v!([
                    v!(["model", "=", "ir.model.fields"]),
                    v!(["module", "=", module.get("name").await?.to_string()]),
                    v!(["name", "like", fname_wildcard]),
                    v!(["res_id", "!=", false]),
                ]),
                0,
                None,
                None,
            )
            .await?;
        if data.is_empty() {
            return Ok(Ret::Value(Value::Array(Vec::new())));
        }
        let res_ids = data.mapped("res_id").await?;
        let ids: Vec<Id> = res_ids.iter().filter_map(|id| Id::from_value(id).ok()).collect();
        let fnames: Vec<String> = recs
            .model("ir.model.fields")
            .browse(ids)
            .mapped("name")
            .await?
            .iter()
            .map(Value::to_string)
            .collect();
        // Python: sorted(self.env[model].fields_get(fnames).items()) -- the
        // (field_name, description) pairs sorted by name; the port keeps the
        // dict value and sorts on the key (the Python `sorted` of .items()
        // compares tuples: name first).
        let fields = recs
            .model(&model)
            .call("fields_get", &[Value::from_vec(fnames.iter().map(|name| Value::from(name.as_str())).collect::<Vec<_>>())], &Object::new())
            .await?
            .into_value()?;
        let mut items: Vec<(String, Value)> = match fields.as_object() {
            Some(fields) => fields
                .iter()
                .filter(|(name, _)| fnames.contains(name))
                .map(|(name, description)| (name.clone(), description.clone()))
                .collect(),
            None => Vec::new(),
        };
        items.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(Ret::Value(Value::from_vec(
            items.into_iter().map(|(name, description)| Value::from_vec([Value::from(name), description])).collect::<Vec<_>>(),
        )))
    }
}

odoo_orm::method! {
    /// `_get_report_values(self, docids, data=None)`
    /// (report_base_report_irmodulereference.py:37, `@api.model`). The Python
    /// returns the report context with the two lookup functions
    /// (`findobj` / `findfields`) as callables -- a `Value` cannot carry a
    /// function and the QWeb report engine does not exist yet, so the return
    /// is a todo (see the status file).
    async fn _get_report_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let docids: Vec<i64> = p.get("docids", Vec::new())?;
        let _data: Value = p.opt("data")?.unwrap_or(null);
        p.done()?;
        // report = self.env['ir.actions.report']._get_report_from_name(
        //     'base.report_irmodulereference')
        let report = recs
            .model("ir.actions.report")
            .call("_get_report_from_name", &[v!("base.report_irmodulereference")], &Object::new())
            .await?;
        let Ret::Records(report) = report else {
            return Err(OdooError::internal("_get_report_from_name() did not return a recordset"));
        };
        let selected_modules = recs.model("ir.module.module").browse(docids);
        // Python returns:
        //   'doc_ids': docids, 'doc_model': report.model, 'docs': selected_modules,
        //   'findobj': self._object_find, 'findfields': self._fields_find
        let _ = (report, selected_modules);
        todo!("TODO(port): report_base_report_irmodulereference.py:40 returns callables (findobj/findfields) for the report engine (QWeb)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The report model shape: an abstract model with the three methods.
    #[test]
    fn test_meta_and_methods() {
        let report = ReportBaseReportIrmodulereference;
        let meta = report.meta();
        assert_eq!(meta.name.as_deref(), Some("report.base.report_irmodulereference"));
        assert_eq!(meta.description.as_deref(), Some("Module Reference Report (base)"));
        assert!(meta.abstract_);
        let methods = report.methods();
        let method_names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(method_names, vec!["_object_find", "_fields_find", "_get_report_values"]);
        for name in ["_object_find", "_get_report_values"] {
            let method = methods.iter().find(|m| m.name == name).expect(name);
            assert!(method.flags.model, "{name} is a model method");
        }
    }
}
