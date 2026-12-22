//! Port of `odoo/addons/account/report/account_hash_integrity_templates.py`
//! (unit account-rep-account_hash_integrity_templates): the abstract model
//! `report.account.report_hash_integrity`, the `_get_report_values` helper
//! of the hash integrity PDF report.

use odoo::prelude::*;
use odoo_orm::prelude::*;

use super::ret_object;

/// `class ReportAccountReport_Hash_Integrity(models.AbstractModel)`
/// (account_hash_integrity_templates.py:7): `_name =
/// 'report.account.report_hash_integrity'`, `_description = 'Get hash
/// integrity result as PDF.'`.
pub struct ReportAccountReportHashIntegrity;

impl ModelDef for ReportAccountReportHashIntegrity {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("report.account.report_hash_integrity") // _name
            .description("Get hash integrity result as PDF.")   // _description
            .abstract_()                                        // models.AbstractModel
    }

    fn fields(&self) -> Vec<FieldDef> {
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model
            Method::new("_get_report_values", _get_report_values).model(),
        ]
    }
}

odoo_orm::method! {
    /// `_get_report_values(self, docids, data=None)`
    /// (account_hash_integrity_templates.py:12, `@api.model`).
    pub async fn _get_report_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let docids: Value = p.get("docids", Value::Array(Vec::new()))?;
        let data: Value = p.opt("data")?.unwrap_or(Value::Null);
        p.done()?;
        // self.env.company
        let company = recs.env().company().await?;
        let integrity = ret_object(
            company.call("_check_hash_integrity", &[], &Object::new()).await?,
            "res.company._check_hash_integrity",
        )?;
        // `if data: data.update(self.env.company._check_hash_integrity())`
        // `else: data = self.env.company._check_hash_integrity()` — Python
        // updates the caller's dict in place; the port works on its own copy
        // (the dict travels by value).
        let data = if data.is_truthy() {
            let Some(object) = data.as_object() else {
                return Err(OdooError::internal("'dict' object has no attribute 'update'"));
            };
            let mut object = object.clone();
            for (key, value) in integrity {
                object.insert(key, value);
            }
            object
        } else {
            integrity
        };
        // `'docs': self.env['res.company'].browse(self.env.company.id)`
        let docs_ids: Vec<Value> = company.ids().iter().map(Id::to_value).collect();
        Ok(Ret::Value(v!({
            "doc_ids": docids,
            // `'doc_model': self.env['res.company']` — the model class; the
            // port keeps its name (a class is not a `Value`, contract §14)
            "doc_model": "res.company",
            "data": Value::Object(data),
            "docs": Value::from_vec(docs_ids),
        })))
    }
}


#[cfg(test)]
mod tests {
    use super::super::{ret_value, test_fixture};
    use super::*;

    /// The report model shape: an abstract model with `_get_report_values`
    /// as a model method.
    #[test]
    fn test_meta_and_methods() {
        let report = ReportAccountReportHashIntegrity;
        assert_eq!(report.module(), "account");
        let meta = report.meta();
        assert_eq!(meta.name.as_deref(), Some("report.account.report_hash_integrity"));
        assert_eq!(meta.description.as_deref(), Some("Get hash integrity result as PDF."));
        assert!(meta.abstract_);
        assert!(report.fields().is_empty());
        let methods = report.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(names, vec!["_get_report_values"]);
        assert!(methods[0].flags.model, "_get_report_values is a model method");
    }

    #[test]
    fn test_get_report_values_merges_the_integrity_data() {
        let recs = test_fixture::hash_recs();
        let data = v!({"report_type": "qweb-pdf"});
        let values = test_fixture::block_on(async {
            ret_value(
                recs.call(
                    "_get_report_values",
                    &[v!([12, 13])],
                    &vals! {"data": data},
                )
                .await?,
                "_get_report_values",
            )
        })
        .expect("the report values");
        let object = values.as_object().expect("the report context dict");
        // doc_ids / doc_model pass through; data (truthy) is updated with the
        // integrity dict of the stub company
        assert_eq!(object.get("doc_ids"), Some(&v!([12, 13])));
        assert_eq!(object.get("doc_model"), Some(&v!("res.company")));
        let report_data = object.get("data").and_then(Value::as_object).expect("data dict");
        assert_eq!(report_data.get("report_type"), Some(&v!("qweb-pdf")));
        assert_eq!(report_data.get("hash_integrity"), Some(&v!(true)));
        // docs: the ids of `res.company.browse(env.company.id)`
        assert_eq!(object.get("docs"), Some(&v!([1])));
    }

    #[test]
    fn test_get_report_values_replaces_falsy_data() {
        let recs = test_fixture::hash_recs();
        // no data: `data = self.env.company._check_hash_integrity()`
        let values = test_fixture::block_on(async {
            ret_value(
                recs.call("_get_report_values", &[v!([])], &Object::new()).await?,
                "_get_report_values",
            )
        })
        .expect("the report values");
        let object = values.as_object().expect("the report context dict");
        let report_data = object.get("data").and_then(Value::as_object).expect("data dict");
        assert_eq!(report_data.get("hash_integrity"), Some(&v!(true)));
        assert!(!report_data.contains_key("report_type"));
    }
}
