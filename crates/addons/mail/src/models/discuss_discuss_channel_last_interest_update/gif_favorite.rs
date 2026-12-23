//! Port of `odoo/addons/mail/models/discuss/discuss_gif_favorite.py`
//! (unit mail-mdl-discuss_discuss_channel_last_interest_update): the
//! `DiscussGifFavorite` model (`discuss.gif.favorite`).

#[allow(unused_imports)] // the shared vocabulary of every unit file (see the porting guide)
use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::model_class::{ModelMeta, SqlConstraint};

/// `class DiscussGifFavorite(models.Model)` (discuss_gif_favorite.py:6).
pub struct DiscussGifFavorite;

impl ModelDef for DiscussGifFavorite {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("discuss.gif.favorite")          // _name
            .description("Save favorite GIF from Tenor API") // _description
            .sql_constraint(SqlConstraint::new(
                // `_user_gif_favorite = models.Constraint(...)` (the attribute
                // name is the constraint name, `__set_name__`)
                "user_gif_favorite",
                "unique(create_uid,tenor_gif_id)",
                "User should not have duplicated favorite GIF",
            ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // tenor_gif_id = fields.Char("GIF id from Tenor", required=True)
            FieldDef::char("tenor_gif_id").string("GIF id from Tenor").required(true),
        ]
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::fields::FieldType;

    #[test]
    fn test_meta_describes_the_python_class() {
        let def = DiscussGifFavorite;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("discuss.gif.favorite"));
        assert_eq!(meta.description.as_deref(), Some("Save favorite GIF from Tenor API"));
        // `_user_gif_favorite = models.Constraint(...)`
        assert_eq!(meta.sql_constraints.len(), 1);
        let constraint = &meta.sql_constraints[0];
        assert_eq!(constraint.name, "user_gif_favorite");
        assert_eq!(constraint.definition, "unique(create_uid,tenor_gif_id)");
        assert_eq!(constraint.message, "User should not have duplicated favorite GIF");
    }

    #[test]
    fn test_fields_match_the_python_definitions() {
        let fields = DiscussGifFavorite.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["tenor_gif_id"]);
        let tenor_gif_id = &fields[0];
        assert_eq!(tenor_gif_id.ty, FieldType::Char);
        assert_eq!(tenor_gif_id.string.as_deref(), Some("GIF id from Tenor"));
        assert_eq!(tenor_gif_id.required, Some(true));
    }
}
