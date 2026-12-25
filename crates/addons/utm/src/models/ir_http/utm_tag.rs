//! Port of `odoo/addons/utm/models/utm_tag.py` (27 lines): the `utm.tag`
//! model — the categories of utm campaigns, i.e. marketing, newsletter, ...

// The unit convention: every file starts with the prelude import. This file
// only describes metadata and a stubbed default, so nothing of it is used yet.
#[allow(unused_imports)]
use odoo::prelude::*;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::{Method, Params};
use odoo_orm::model_class::{ModelMeta, SqlConstraint};

/// `utm.tag` (utm_tag.py:9).
pub struct UtmTag;

impl ModelDef for UtmTag {
    fn module(&self) -> &'static str {
        "utm"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("utm.tag")
            .description("UTM Tag")
            .order("name")
            .sql_constraint(SqlConstraint::new("_name_uniq", "unique (name)", "Tag name already exists!"))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").required(true).translate(true),
            // default=lambda self: self._default_color()
            FieldDef::integer("color")
                .string("Color Index")
                .default("_default_color")
                .help("Tag color. No color means no display in kanban to distinguish internal tags from public categorization tags."),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("_default_color", _default_color).model()]
    }
}

odoo_orm::method! {
    /// `_default_color(self)` (utm_tag.py:16): a random color index in [1, 11].
    pub async fn _default_color(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let _ = recs;
        // Python: `randint(1, 11)` -- the rand crate is not a dependency of
        // this crate (see the unit status file).
        todo!("TODO(port): utm_tag.py:17 uses random.randint -- the rand crate is not a dependency of this crate")
    }
}
