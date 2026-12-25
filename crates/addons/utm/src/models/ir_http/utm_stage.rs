//! Port of `odoo/addons/utm/models/utm_stage.py` (16 lines): the `utm.stage`
//! model — stage for utm campaigns.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::model_class::ModelMeta;

/// `utm.stage` (utm_stage.py:8).
pub struct UtmStage;

impl ModelDef for UtmStage {
    fn module(&self) -> &'static str {
        "utm"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("utm.stage").description("Campaign Stage").order("sequence")
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").required(true).translate(true),
            FieldDef::integer("sequence").default(v!(1)),
        ]
    }
}
