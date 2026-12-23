//! Port of `odoo/addons/analytic/models/ir_config_parameter.py`: the
//! `ir.config_parameter` write override syncing the dynamic plan columns
//! (ir_config_parameter.py:7-29).

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

/// `ir.config_parameter` (`_inherit = 'ir.config_parameter'`): when the
/// `analytic.project_plan` parameter changes, the dynamic fields of the plans
/// need to be recomputed.
pub struct IrConfigParameter;

impl ModelDef for IrConfigParameter {
    fn module(&self) -> &'static str {
        "analytic"
    }

    fn meta(&self) -> ModelMeta {
        // `_inherit = 'ir.config_parameter'`, no `_name`: a pure extension.
        ModelMeta::extending(&["ir.config_parameter"])
    }

    fn fields(&self) -> Vec<FieldDef> {
        // the fields belong to the defining unit (base-ir-model-data)
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("write", write)]
    }
}

method! {
    /// `write(self, vals)` (ir_config_parameter.py:11): when this parameter is
    /// changed, dynamic fields need to be recomputed.
    async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        // param = self.filtered(lambda x: x.key == 'analytic.project_plan')
        let param = recs
            .filtered(|x| Box::pin(async move { Ok(x.get("key").await?.as_str() == Some("analytic.project_plan")) }))
            .await?;
        if param.is_empty() {
            return cx.call_super(recs, args, kwargs).await;
        }
        // old_plan_id = param.value; new_plan_id = vals.get('value')
        let old_plan_id = param.get("value").await?;
        let new_plan_id = vals.get("value").cloned().unwrap_or(Value::Null);
        // if not (new_plan_id and str(new_plan_id).isnumeric() and (plan := ...browse...)
        //         and (plan_field := plan._find_plan_column())):
        let is_numeric = new_plan_id
            .to_string()
            .chars()
            .all(|c| c.is_ascii_digit())
            && !new_plan_id.to_string().is_empty();
        let plan = if new_plan_id.is_truthy() && is_numeric {
            recs.model("account.analytic.plan").browse(
                new_plan_id
                    .to_string()
                    .parse::<i64>()
                    .ok()
                    .map(|id| vec![Id::Db(id)])
                    .unwrap_or_default(),
            )
        } else {
            recs.model("account.analytic.plan")
        };
        let plan_field = if plan.is_empty() {
            None
        } else {
            let ir_model_fields = recs.model("ir.model.fields");
            Some(super::shared::ret_records(
                plan.call("_find_plan_column", &[], &Object::new()).await?,
                &ir_model_fields,
                "plan._find_plan_column",
            )?)
        };
        let plan_field = match plan_field {
            Some(fields) if !fields.is_empty() => fields,
            _ => {
                return Err(OdooError::user(format!(
                    "The value for {} must be the ID to a valid analytic plan that is not a subplan",
                    param.get("key").await?
                )))
            }
        };
        let res = cx.call_super(recs, args, kwargs).await?;
        // old_plan._sync_all_plan_column(); plan_field.unlink()
        let old_plan = recs.model("account.analytic.plan").browse(
            old_plan_id
                .to_string()
                .parse::<i64>()
                .ok()
                .map(|id| vec![Id::Db(id)])
                .unwrap_or_default(),
        );
        old_plan.call("_sync_all_plan_column", &[], &Object::new()).await?;
        plan_field.unlink().await?;
        Ok(res)
    }
}

// ---------------------------------------------------------------------------
// Tests: the write override of the system parameters.
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::shared::fixture;

    #[test]
    fn test_extension_surface() {
        let meta = IrConfigParameter.meta();
        assert_eq!(meta.name, None, "_inherit only");
        assert_eq!(meta.inherit, vec!["ir.config_parameter".to_string()]);
        assert!(IrConfigParameter.fields().is_empty());
        let names: Vec<&str> = IrConfigParameter.methods().iter().map(|m| m.name).collect();
        assert_eq!(names, vec!["write"]);
    }

    #[tokio::test]
    async fn test_write_of_other_parameters_passes_through() {
        // ir_config_parameter.py:13: only the `analytic.project_plan` key
        // triggers the plan columns sync.
        let parameters = fixture::recs("ir.config_parameter");
        parameters
            .call("write", &[Value::Object(vals! {"value": "42"})], &Object::new())
            .await
            .expect("a non-analytic parameter goes through super().write");
    }
}
