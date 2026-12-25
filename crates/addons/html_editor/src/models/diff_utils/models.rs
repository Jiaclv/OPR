//! Port of `odoo/addons/html_editor/models/models.py` (unit
//! html_editor-mdl-diff_utils): the `base` model extension adding the
//! sanitize flags to the view field attributes.

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::method::Method;
use odoo_orm::prelude::*;

/// `base` extension (`models.AbstractModel`, `_inherit = 'base'`).
pub struct Base;

impl ModelDef for Base {
    fn module(&self) -> &'static str {
        "html_editor"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["base"]).abstract_()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model
            Method::new("_get_view_field_attributes", _get_view_field_attributes).model(),
        ]
    }
}

odoo_orm::method! {
    /// `@api.model _get_view_field_attributes(self)` (models.py:10): the field
    /// attributes the views keep, plus the sanitize flags of the html fields.
    ///
    /// The base implementation lives in the `base` addon
    /// (`ir_ui_view.py:3280`, unit base-ir-ui-view-base) and comes through the
    /// method chain.
    async fn _get_view_field_attributes(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;

        // keys = super()._get_view_field_attributes()
        let keys = cx.call_super(recs, args, kwargs).await?;
        let mut keys = match keys {
            Ret::Value(value) => value,
            Ret::None => v!([]),
            Ret::Records(records) => Value::from(records.int_ids()?),
        };
        // keys.append('sanitize')
        keys.push("sanitize");
        // keys.append('sanitize_tags')
        keys.push("sanitize_tags");
        Ok(Ret::Value(keys))
    }
}

/// The classes of this Python file, for `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(Base)]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The registration: a pure `base` extension registering one `@api.model`
    /// method.
    #[test]
    fn test_registration() {
        let defs = defs();
        assert_eq!(defs.len(), 1);
        let meta = defs[0].meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["base".to_string()]);
        assert!(meta.abstract_);
        let methods = Base.methods();
        assert_eq!(methods.len(), 1);
        assert_eq!(methods[0].name, "_get_view_field_attributes");
        assert!(methods[0].flags.model);
    }
}
