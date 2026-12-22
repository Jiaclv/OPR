//! Port of `odoo/addons/base/models/clearing_label.py` (unit base-mixins).

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::Method;
use odoo_orm::method::{Params, Ret};
use odoo_orm::model_class::ModelMeta;

/// `clearing.label` (a `models.Model`): the label of a bank account clearing
/// number, per country.
pub struct ClearingLabel;

impl ModelDef for ClearingLabel {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        // `_rec_names_search = ('name', 'country_id')` has no slot in the port
        // (only `_rec_name` is carried by `ModelMeta`).
        ModelMeta::new("clearing.label")
            .description("Bank Account Clearing Number Label")
            .order("country_id NULLS FIRST")
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").required(true),
            FieldDef::many2one("country_id", "res.country"),
            FieldDef::char("country_code").related("country_id.code"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("_compute_display_name", _compute_display_name)
            .depends(&["name", "country_id"])
            .depends_context(&["formatted_display_name"])]
    }
}

/// The formatted display name: `{name} \v --{country name}--` -- the vertical
/// tab keeps the country part out of single-line displays, as in Python.
fn formatted_display_name(name: &str, country_name: &str) -> String {
    format!("{name} \u{b} --{country_name}--")
}

odoo_orm::method! {
    /// `_compute_display_name(self)` (clearing_label.py:16).
    async fn _compute_display_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for label in recs.iter() {
            let formatted = label.env().context().opt::<Value>("formatted_display_name")?.is_some();
            let country_id = label.get("country_id").await?;
            if formatted && country_id.is_truthy() {
                let country_name = label.recs("country_id").await?.get("name").await?;
                let name = label.get("name").await?;
                label.set(
                    "display_name",
                    formatted_display_name(name.as_str().unwrap_or_default(), country_name.as_str().unwrap_or_default()),
                )
                .await?;
            } else {
                let name = label.get("name").await?;
                label.set("display_name", name).await?;
            }
        }
        Ok(Ret::None)
    }
}

/// The classes of this Python file, for `mixins::defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(ClearingLabel)]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The formatted display name shape: `{name} \v --{country}--`
    /// (clearing_label.py:19).
    #[test]
    fn test_formatted_display_name() {
        assert_eq!(formatted_display_name("0101", "Belgium"), "0101 \u{b} --Belgium--");
        assert_eq!(formatted_display_name("BLADELFD", "United States"), "BLADELFD \u{b} --United States--");
    }
}
