//! Port of `odoo/addons/base/models/report_layout.py` (unit base-ir-actions-report).

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::prelude::*;

/// `report.layout` (a `models.Model`).
pub struct ReportLayout;

impl ModelDef for ReportLayout {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("report.layout")
            .description("Report Layout")
            .order("sequence, id")
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2one("view_id", "ir.ui.view").string("Document Template").required(true),
            FieldDef::char("image").string("Preview image src"),
            FieldDef::char("pdf").string("Preview pdf src"),
            FieldDef::integer("sequence").default(v!(50)),
            FieldDef::char("name"),
        ]
    }
}
