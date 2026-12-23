//! Port of `odoo/addons/portal/models/portal_entry.py` (unit portal-mdl-ir_http):
//! the `portal.entry` model — the cards of the portal home page.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

/// `class PortalEntry(models.Model)`, `_name = "portal.entry"`
/// (portal_entry.py:4).
pub struct PortalEntry;

impl ModelDef for PortalEntry {
    fn module(&self) -> &'static str {
        "portal"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("portal.entry") // _name
            .description("Portal Entry") // _description
            .order("sequence, id") // _order
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // name = fields.Char("Title of Card", required=True, translate=True)
            FieldDef::char("name").string("Title of Card").required(true).translate(true),
            // url = fields.Char("Target URL")
            FieldDef::char("url").string("Target URL"),
            // description = fields.Text("Description of Card", translate=True)
            FieldDef::text("description").string("Description of Card").translate(true),
            // image = fields.Binary("Image")
            FieldDef::binary("image").string("Image"),
            // sequence = fields.Integer("sequence", default="999")
            // (the Python passes the string "999"; the ORM converts it like
            // `int("999")` at default time — the port keeps the literal)
            FieldDef::integer("sequence").string("sequence").default(v!("999")),
            // placeholder_count = fields.Char("Placeholder Count")
            FieldDef::char("placeholder_count").string("Placeholder Count"),
            // category = fields.Char("Category", default="common_category")
            FieldDef::char("category").string("Category").default(v!("common_category")),
            // show_in_portal = fields.Boolean("Show in Portal", default=True)
            FieldDef::boolean("show_in_portal").string("Show in Portal").default(v!(true)),
            // is_config_card = fields.Boolean("Config Card", default=False)
            FieldDef::boolean("is_config_card").string("Config Card").default(v!(false)),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("_filter_visible_portal_cards", _filter_visible_portal_cards)]
    }
}

odoo_orm::method! {
    /// `_filter_visible_portal_cards(self)` (portal_entry.py:20): Override me
    /// to add custom logic.
    async fn _filter_visible_portal_cards(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // return self.filtered(lambda entry: entry.is_config_card
        //     and not entry.placeholder_count)
        let visible = recs
            .filtered(|entry| {
                Box::pin(async move {
                    Ok(entry.get("is_config_card").await?.is_truthy()
                        && !entry.get("placeholder_count").await?.is_truthy())
                })
            })
            .await?;
        Ok(Ret::Records(visible))
    }
}

/// The classes of this file, for the unit's `defs()`.
pub fn defs() -> Vec<std::sync::Arc<dyn ModelDef>> {
    vec![std::sync::Arc::new(PortalEntry)]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The fields of the model, in the Python declaration order, with their
    /// defaults and the `_order` of the meta.
    #[test]
    fn model_shape() {
        let meta = PortalEntry.meta();
        assert_eq!(meta.name.as_deref(), Some("portal.entry"));
        assert_eq!(meta.description.as_deref(), Some("Portal Entry"));
        assert_eq!(meta.order.as_deref(), Some("sequence, id"));
        assert!(!meta.abstract_);
        assert!(!meta.transient);

        let fields = PortalEntry.fields();
        assert_eq!(
            fields.iter().map(|field| field.name.as_str()).collect::<Vec<_>>(),
            [
                "name",
                "url",
                "description",
                "image",
                "sequence",
                "placeholder_count",
                "category",
                "show_in_portal",
                "is_config_card",
            ],
        );
        let field_of = |name: &str| fields.iter().find(|field| field.name == name).expect("field");
        assert_eq!(field_of("name").required, Some(true));
        assert!(field_of("name").is_translated(), "name is translate=True");
        assert!(field_of("description").is_translated(), "description is translate=True");
        assert!(!field_of("url").is_translated());
        // the Python `default="999"` is the string, converted by the ORM
        assert_eq!(
            field_of("sequence").default.as_ref().and_then(|spec| match spec {
                odoo_orm::fields::MethodSpec::Static(value) => Some(value.clone()),
                _ => None,
            }),
            Some(v!("999")),
        );
        assert_eq!(
            field_of("category").default.as_ref().and_then(|spec| match spec {
                odoo_orm::fields::MethodSpec::Static(value) => Some(value.clone()),
                _ => None,
            }),
            Some(v!("common_category")),
        );
        assert_eq!(
            field_of("show_in_portal").default.as_ref().and_then(|spec| match spec {
                odoo_orm::fields::MethodSpec::Static(value) => Some(value.clone()),
                _ => None,
            }),
            Some(v!(true)),
        );
        assert_eq!(
            field_of("is_config_card").default.as_ref().and_then(|spec| match spec {
                odoo_orm::fields::MethodSpec::Static(value) => Some(value.clone()),
                _ => None,
            }),
            Some(v!(false)),
        );
    }
}

