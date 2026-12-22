//! Port of `odoo/addons/base/models/decimal_precision.py` (unit
//! base-ir-model-data).

use odoo::prelude::*;
use odoo_orm::fields::FieldDef;
use odoo_orm::prelude::*;

/// `class DecimalPrecision(models.Model)` (decimal_precision.py:9).
pub struct DecimalPrecision;

impl ModelDef for DecimalPrecision {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("decimal.precision").description("Decimal Precision")
        // `_clear_cache_name = 'stable'` has no declaration slot on
        // `ModelMeta` yet -- see the status file.
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").string("Usage").required(true),
            FieldDef::integer("digits").string("Digits").required(true).default(v!(2)),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // `@api.model` + `@api.ormcache('application', cache='stable')`
            Method::new("precision_get", precision_get).model().ormcache("stable", &["application"]),
            Method::new("_onchange_digits_warning", _onchange_digits_warning).onchange(&["digits"]),
        ]
    }
}

odoo_orm::method! {
    /// `precision_get(application)` (decimal_precision.py:24, `@api.model`,
    /// `@api.ormcache('application', cache='stable')`): the digits of an
    /// application (2 when the application is not configured).
    async fn precision_get(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let application: String = p.get("application", String::new())?;
        p.done()?;
        recs.flush_model(Some(&["name", "digits"])).await?;
        let cr = recs.env().cr();
        cr.execute("select digits from decimal_precision where name=%s", &[v!(application)]).await?;
        let res: Option<Vec<Value>> = cr.fetchone().await?;
        Ok(Ret::Value(match res.and_then(|row| row.into_iter().next()) {
            Some(digits) => digits,
            None => v!(2),
        }))
    }
}

odoo_orm::method! {
    /// `_onchange_digits_warning()` (decimal_precision.py:31,
    /// `@api.onchange('digits')`): warn when the precision is reduced.
    async fn _onchange_digits_warning(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let digits = recs.get("digits").await?;
        let origin_digits = recs.origin().get("digits").await?;
        if digits.to_i64().unwrap_or(0) >= origin_digits.to_i64().unwrap_or(0) {
            return Ok(Ret::None);
        }
        let name = recs.get("name").await?.to_string();
        let mut warning = Object::new();
        warning.insert("title".into(), v!(format!("Warning for {name}")));
        warning.insert(
            "message".into(),
            v!(format!(
                "The precision has been reduced for {name}.\n\
                 Note that existing data WON'T be updated by this change.\n\n\
                 As decimal precisions impact the whole system, this may cause critical issues.\n\
                 E.g. reducing the precision could disturb your financial balance.\n\n\
                 Therefore, changing decimal precisions in a running database is not recommended."
            )),
        );
        let mut result = Object::new();
        result.insert("warning".into(), Value::Object(warning));
        Ok(Ret::Value(Value::Object(result)))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    /// A minimal registry with the `decimal.precision` class (no database).
    fn test_env() -> odoo_orm::environments::Environment {
        use odoo_orm::environments::Environment;
        use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
        use odoo_orm::registry::Registry;
        let mut registry = Registry::init("base-decimal-precision-test", Vec::new());
        let mut class = ModelClass::new("decimal.precision", ModelMeta::new("decimal.precision"));
        for name in ["id", "name", "digits"] {
            let mut field = match name {
                "id" => FieldDef::id(),
                "name" => FieldDef::char("name"),
                _ => FieldDef::integer("digits"),
            };
            field.setup_attrs("decimal.precision", name);
            class.fields.insert(name.to_string(), field);
        }
        class.methods.insert(
            "_onchange_digits_warning".into(),
            Arc::new(MethodChain::from_methods(vec![Method::new("_onchange_digits_warning", _onchange_digits_warning)])),
        );
        registry.models.insert("decimal.precision".into(), Arc::new(class));
        Environment::detached(Arc::new(registry))
    }

    #[test]
    fn test_fields_and_meta() {
        // the fields of decimal_precision.py:14-15
        let fields = DecimalPrecision.fields();
        let names: Vec<&str> = fields.iter().map(|field| field.name.as_str()).collect();
        assert_eq!(names, ["name", "digits"]);
        let digits = fields.iter().find(|field| field.name == "digits").unwrap();
        assert!(matches!(digits.ty, odoo_orm::fields::FieldType::Integer));
        assert_eq!(digits.required, Some(true));
        let meta = DecimalPrecision.meta();
        assert_eq!(meta.name.as_deref(), Some("decimal.precision"));
        assert_eq!(meta.description.as_deref(), Some("Decimal Precision"));
    }

    #[tokio::test]
    async fn test_onchange_digits_warning() {
        let env = test_env();
        let recs = env.model("decimal.precision");
        // a reduction of the digits warns (decimal_precision.py:32); the origin
        // record is a database id with its values in cache (`self._origin`)
        let origin = recs.browse(Id::Db(3));
        origin.update_cache(vals! {"name": "Sale Price", "digits": 3}, false).await.unwrap();
        let record = recs.new_record(vals! {"name": "Sale Price", "digits": 2}, Some(&origin), None).await.unwrap();
        let ret = record.call("_onchange_digits_warning", &[], &Object::new()).await.unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        let warning = value.get("warning").expect("a warning");
        let title = warning.get("title").and_then(Value::as_str).unwrap_or_default();
        assert_eq!(title, "Warning for Sale Price");
        let message = warning.get("message").and_then(Value::as_str).unwrap_or_default();
        assert!(message.starts_with("The precision has been reduced for Sale Price."), "{message}");

        // an increase does not warn
        let origin = recs.browse(Id::Db(3));
        origin.update_cache(vals! {"name": "Sale Price", "digits": 2}, false).await.unwrap();
        let record = recs.new_record(vals! {"name": "Sale Price", "digits": 4}, Some(&origin), None).await.unwrap();
        let ret = record.call("_onchange_digits_warning", &[], &Object::new()).await.unwrap();
        assert!(matches!(ret, Ret::None));
    }
}
