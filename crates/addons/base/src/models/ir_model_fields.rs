//! Port of `odoo/addons/base/models/ir_model.py` lines 579-1648 (`IrModelFields`)
//! and lines 1736-2084 (`IrModelFieldsSelection`) (unit base-ir-model-fields).
//!
//! The bodies of the methods live in the submodules next to this file:
//! `checks` (computed/onchange/constraint methods), `crud` (get/drop/update/
//! unlink/create/write), `reflect` (registry reflection and translations) and
//! `selection` (`IrModelFieldsSelection`).

use std::sync::Arc;

use odoo::prelude::*;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, SelectionSpec};
use odoo_orm::method::{Method, Ret};
use odoo_orm::model_class::{ModelMeta, SqlConstraint};
use odoo_orm::records::Records;

// The submodules live in the `ir_model_fields/` directory next to this file;
// the explicit paths are needed because this file itself is loaded through a
// `#[path]` attribute (the unit crates and the models aggregator do that), in
// which case child modules resolve against the containing directory.
#[path = "ir_model_fields/checks.rs"]
mod checks;
#[path = "ir_model_fields/crud.rs"]
mod crud;
#[path = "ir_model_fields/reflect.rs"]
mod reflect;
#[path = "ir_model_fields/selection.rs"]
mod selection;

/// `FIELD_TYPES` (ir_model.py:570): the type strings of the framework's field
/// classes (`fields.Field._by_type__` keys, sorted) -- written as its result,
/// like every import-time computed attribute.
pub static FIELD_TYPES: &[(&str, &str)] = &[
    ("binary", "binary"),
    ("boolean", "boolean"),
    ("char", "char"),
    ("date", "date"),
    ("datetime", "datetime"),
    ("float", "float"),
    ("html", "html"),
    ("integer", "integer"),
    ("json", "json"),
    ("many2many", "many2many"),
    ("many2one", "many2one"),
    ("many2one_reference", "many2one_reference"),
    ("monetary", "monetary"),
    ("one2many", "one2many"),
    ("properties", "properties"),
    ("properties_definition", "properties_definition"),
    ("reference", "reference"),
    ("selection", "selection"),
    ("text", "text"),
];

/// `FIELD_INDEX_TYPES` (ir_model.py:572).
pub static FIELD_INDEX_TYPES: &[(&str, &str)] = &[
    ("btree", "B-tree"),
    ("btree_not_null", "B-tree, excluding nulls"),
    ("trigram", "Trigram"),
];

/// `selection=FIELD_TYPES` / `selection=FIELD_INDEX_TYPES`: the `SelectionSpec`
/// of a static list of pairs.
pub(crate) fn selection_pairs(pairs: &[(&str, &str)]) -> SelectionSpec {
    SelectionSpec::Static(pairs.iter().map(|(v, l)| (v.to_string(), l.to_string())).collect())
}

/// The value of a `Ret`, for the model methods that return one.
pub(crate) fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        _ => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// The records of a `Ret`, for the model methods that return a recordset.
pub(crate) fn ret_records(ret: Ret, what: &str) -> OdooResult<Records> {
    match ret {
        Ret::Records(records) => Ok(records),
        _ => Err(OdooError::internal(format!("{what} did not return a recordset"))),
    }
}

// ---------------------------------------------------------------------------
// `IrModelFields` (ir_model.py:579): one struct per Python class.
// ---------------------------------------------------------------------------

pub struct IrModelFields;

impl ModelDef for IrModelFields {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("ir.model.fields")                     // _name
            .description("Field")                              // _description
            .order("name, id")                                 // _order
            .rec_name("field_description")                     // _rec_name
            .allow_sudo_commands(false)                        // _allow_sudo_commands
            // _sql_constraints (models.Constraint definitions, ir_model.py:770-775);
            // the names are the class attribute names without their leading '_'
            // (TableObject.__set_name__, orm/table_objects.py:47).
            .sql_constraint(SqlConstraint::new(
                "name_unique",
                "UNIQUE(model, name)",
                "Field names must be unique per model.",
            ))
            .sql_constraint(SqlConstraint::new(
                "size_gt_zero",
                "CHECK (size>=0)",
                "Size of the field cannot be negative.",
            ))
            .sql_constraint(SqlConstraint::new(
                "name_manual_field",
                "CHECK (state != 'manual' OR name LIKE 'x\\_%')",
                "Custom fields must have a name that starts with 'x_'!",
            ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").string("Field Name").default(v!("x_")).required(true).index(true),
            FieldDef::char("model").string("Model Name").required(true).index(true)
                .help("The technical name of the model this field belongs to"),
            FieldDef::char("relation").string("Related Model")
                .help("For relationship fields, the technical name of the target model"),
            FieldDef::char("relation_field")
                .help("For one2many fields, the field on the target model that implements the opposite many2one relationship"),
            FieldDef::char("relation_model_field")
                .help("For many2one_reference fields, the field that stores the technical name of the target model"),
            FieldDef::many2one("relation_field_id", "ir.model.fields").string("Relation field")
                .compute("_compute_relation_field_id").store(true).ondelete("cascade"),
            FieldDef::many2one("model_id", "ir.model").string("Model").required(true).index(true)
                .ondelete("cascade")
                .help("The model this field belongs to"),
            FieldDef::char("field_description").string("Field Label").default(v!("")).required(true).translate(true),
            FieldDef::text("help").string("Field Help").translate(true),
            FieldDef::selection("ttype", selection_pairs(FIELD_TYPES)).string("Field Type").required(true),
            FieldDef::char("selection").string("Selection Options (Deprecated)")
                .compute("_compute_selection").inverse("_inverse_selection"),
            FieldDef::one2many("selection_ids", "ir.model.fields.selection", "field_id")
                .string("Selection Options").copy(true),
            FieldDef::boolean("copied").string("Copied")
                .compute("_compute_copied").store(true).readonly(false)
                .help("Whether the value is copied when duplicating a record."),
            FieldDef::char("related").string("Related Field Definition")
                .help("The corresponding related field, if any. This must be a dot-separated list of field names."),
            FieldDef::many2one("related_field_id", "ir.model.fields").string("Related Field")
                .compute("_compute_related_field_id").store(true).ondelete("cascade"),
            FieldDef::boolean("required"),
            FieldDef::boolean("readonly"),
            FieldDef::selection("index", selection_pairs(FIELD_INDEX_TYPES)).string("Index")
                .help("The kind of database index requested for this field. \
                       B-tree indexes support equality and range searches; excluding nulls makes the index smaller \
                       when most values are empty; trigram indexes speed up text pattern searches. \
                       Leaving this empty does not remove an index that already exists."),
            FieldDef::json("allowed_index_types").compute("_compute_allowed_index_types"),
            FieldDef::selection("translate", selection_pairs(&[
                ("standard", "Translate as a whole"),
                ("html_translate", "Translate HTML terms"),
                ("xml_translate", "Translate XML terms"),
            ])).string("Translatable")
                .help("Whether values for this field can be translated (enables the translation mechanism for that field)"),
            FieldDef::boolean("company_dependent").string("Company Dependent").readonly(true)
                .help("Whether values for this field is company dependent"),
            FieldDef::integer("size"),
            FieldDef::selection("state", selection_pairs(&[
                ("manual", "Custom Field"),
                ("base", "Base Field"),
            ])).string("Type").default(v!("manual")).required(true).readonly(true).index(true),
            FieldDef::selection("on_delete", selection_pairs(&[
                ("cascade", "Cascade"),
                ("set null", "Set NULL"),
                ("restrict", "Restrict"),
            ])).string("On Delete").default(v!("set null"))
                .help("On delete property for many2one fields"),
            FieldDef::char("domain").default(v!("[]"))
                .help("The optional domain to restrict possible values for relationship fields, \
                       specified as a Python expression defining a list of triplets. \
                       For example: [('color','=','red')]"),
            FieldDef::many2many("groups", "res.groups", "ir_model_fields_group_rel", "field_id", "group_id"),
            FieldDef::boolean("group_expand").string("Expand Groups")
                .help("If checked, all the records of the target model will be included\n\
                       in a grouped result (e.g. 'Group By' filters, Kanban columns, etc.).\n\
                       Note that it can significantly reduce performance if the target model\n\
                       of the field contains a lot of records; usually used on models with\n\
                       few records (e.g. Stages, Job Positions, Event Types, etc.)."),
            FieldDef::boolean("selectable").default(v!(true)),
            FieldDef::char("modules").compute("_in_modules").string("In Apps")
                .help("List of modules in which the field is defined"),
            FieldDef::char("relation_table")
                .help("Used for custom many2many fields to define a custom relation table name"),
            FieldDef::char("column1").string("Column 1")
                .help("Column referring to the record in the model table"),
            FieldDef::char("column2").string("Column 2")
                .help("Column referring to the record in the comodel table"),
            FieldDef::text("compute")
                .help("Code to compute the value of the field.\n\
                       Iterate on the recordset 'self' and assign the field's value:\n\n\
                           for record in self:\n\
                               record['size'] = len(record.name)\n\n\
                       Modules time, datetime, dateutil are available."),
            FieldDef::char("depends").string("Dependencies")
                .help("Dependencies of compute method; \
                       a list of comma-separated field names, like\n\n\
                           name, partner_id.name"),
            FieldDef::boolean("store").string("Stored").default(v!(true))
                .help("Whether the value is stored in the database."),
            FieldDef::char("currency_field").string("Currency field")
                .help("Name of the Many2one field holding the res.currency"),
            // HTML sanitization reflection, useless for other kinds of fields
            FieldDef::boolean("sanitize").string("Sanitize HTML").default(v!(true)),
            FieldDef::boolean("sanitize_overridable").string("Sanitize HTML overridable").default(v!(false)),
            FieldDef::boolean("sanitize_tags").string("Sanitize HTML Tags").default(v!(true)),
            FieldDef::boolean("sanitize_attributes").string("Sanitize HTML Attributes").default(v!(true)),
            FieldDef::boolean("sanitize_style").string("Sanitize HTML Style").default(v!(false)),
            FieldDef::boolean("sanitize_form").string("Sanitize HTML Form").default(v!(true)),
            FieldDef::boolean("strip_style").string("Strip Style Attribute").default(v!(false)),
            FieldDef::boolean("strip_classes").string("Strip Class Attribute").default(v!(false)),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_compute_relation_field_id", checks::_compute_relation_field_id)
                .depends(&["relation", "relation_field"]),
            Method::new("_compute_related_field_id", checks::_compute_related_field_id).depends(&["related"]),
            Method::new("_compute_selection", checks::_compute_selection).depends(&["selection_ids"]),
            Method::new("_inverse_selection", checks::_inverse_selection),
            Method::new("_compute_copied", checks::_compute_copied).depends(&["ttype", "related", "compute"]),
            Method::new("_get_allowed_index_types", checks::_get_allowed_index_types),
            Method::new("_compute_allowed_index_types", checks::_compute_allowed_index_types)
                .depends(&["state", "ttype", "store", "translate", "company_dependent"]),
            Method::new("_onchange_index", checks::_onchange_index)
                .onchange(&["store", "ttype", "translate", "company_dependent"]),
            Method::new("_check_index", checks::_check_index)
                .constrains(&["index", "state", "ttype", "store", "translate", "company_dependent"]),
            Method::new("_in_modules", checks::_in_modules).depends(&[]),
            Method::new("_check_domain", checks::_check_domain).constrains(&["domain"]),
            Method::new("_check_name", checks::_check_name).constrains(&["name"]),
            Method::new("_related_field", checks::_related_field),
            Method::new("_check_related", checks::_check_related).constrains(&["related"]),
            Method::new("_onchange_related", checks::_onchange_related).onchange(&["related"]),
            Method::new("_onchange_relation", checks::_onchange_relation).onchange(&["relation"]),
            Method::new("_check_relation", checks::_check_relation).constrains(&["relation"]),
            Method::new("_check_depends", checks::_check_depends).constrains(&["depends"]),
            Method::new("_onchange_compute", checks::_onchange_compute).onchange(&["compute"]),
            Method::new("_check_relation_table", checks::_check_relation_table).constrains(&["relation_table"]),
            Method::new("_check_relation_field", checks::_check_relation_field)
                .constrains(&["relation", "relation_field"]),
            Method::new("_check_currency_field", checks::_check_currency_field).constrains(&["currency_field"]),
            Method::new("_custom_many2many_names", checks::_custom_many2many_names).model(),
            Method::new("_onchange_ttype", checks::_onchange_ttype).onchange(&["ttype", "model_id", "relation"]),
            Method::new("_onchange_relation_table", checks::_onchange_relation_table).onchange(&["relation_table"]),
            Method::new("_check_on_delete_required_m2o", checks::_check_on_delete_required_m2o)
                .constrains(&["required", "ttype", "on_delete"]),
            Method::new("_get", crud::_get),
            Method::new("_get_ids", crud::_get_ids).ormcache("stable", &["model_name"]),
            Method::new("_drop_column", crud::_drop_column),
            Method::new("_prepare_update", crud::_prepare_update),
            Method::new("unlink", crud::unlink),
            Method::new("create", crud::create).create_multi(),
            Method::new("_get_writable_properties", crud::_get_writable_properties),
            Method::new("write", crud::write),
            Method::new("_compute_display_name", reflect::_compute_display_name)
                .depends(&["field_description", "model"]),
            Method::new("_reflect_field_params", reflect::_reflect_field_params),
            Method::new("_reflect_fields", reflect::_reflect_fields),
            Method::new("_is_field_defined_by_module", reflect::_is_field_defined_by_module).model(),
            Method::new("_reflect_field_groups", reflect::_reflect_field_groups),
            Method::new("_all_manual_field_data", reflect::_all_manual_field_data).ormcache("stable", &[]),
            Method::new("_get_manual_field_data", reflect::_get_manual_field_data),
            Method::new("_instanciate_attrs", reflect::_instanciate_attrs),
            Method::new("_is_manual_name", reflect::_is_manual_name).model(),
            Method::new("get_field_string", reflect::get_field_string).model(),
            Method::new("get_field_help", reflect::get_field_help).model(),
            Method::new("get_field_selection", reflect::get_field_selection).model(),
            Method::new("_get_fields_cached", reflect::_get_fields_cached)
                .model()
                .ormcache("stable", &["model_name", "self.env.lang"]),
        ]
    }
}

// ---------------------------------------------------------------------------
// `IrModelFieldsSelection` (ir_model.py:1736).
// ---------------------------------------------------------------------------

pub struct IrModelFieldsSelection;

impl ModelDef for IrModelFieldsSelection {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("ir.model.fields.selection")            // _name
            .order("sequence, id")                              // _order
            .description("Fields Selection")                    // _description
            .allow_sudo_commands(false)                         // _allow_sudo_commands
            .sql_constraint(SqlConstraint::new(
                "selection_field_uniq",
                "UNIQUE (field_id, value)",
                "Selections values must be unique per field",
            ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2one("field_id", "ir.model.fields").required(true).ondelete("cascade").index(true)
                .domain(v!([v!(["ttype", "in", v!(["selection", "reference"])])])),
            FieldDef::char("value").required(true),
            FieldDef::char("name").translate(true).required(true),
            FieldDef::integer("sequence").default(v!(1000)),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_get_selection", selection::_get_selection),
            Method::new("_get_selection_data", selection::_get_selection_data),
            Method::new("_reflect_selections", selection::_reflect_selections),
            Method::new("_update_selection", selection::_update_selection),
            Method::new("_existing_selection_data", selection::_existing_selection_data),
            Method::new("create", selection::create).create_multi(),
            Method::new("write", selection::write),
            // @api.ondelete(at_uninstall=False)
            Method::new("_unlink_if_manual", selection::_unlink_if_manual).ondelete(false),
            Method::new("unlink", selection::unlink),
            Method::new("_process_ondelete", selection::_process_ondelete),
            Method::new("_get_records", selection::_get_records),
        ]
    }
}

/// The classes of this unit file, in the order of the Python file, for
/// `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(IrModelFields), Arc::new(IrModelFieldsSelection)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_defs_lists_the_two_classes() {
        let defs = defs();
        assert_eq!(defs.len(), 2);
        let meta = defs[0].meta();
        assert_eq!(meta.name.as_deref(), Some("ir.model.fields"));
        // Python: `_allow_sudo_commands = False`
        assert!(!meta.allow_sudo_commands.unwrap_or(true));
        // `_order = "name, id"`, `_rec_name = 'field_description'`
        assert_eq!(meta.order.as_deref(), Some("name, id"));
        assert_eq!(meta.rec_name.as_deref(), Some("field_description"));
        // the three `_sql_constraints` (models.Constraint), in declaration order
        let names: Vec<&str> = meta.sql_constraints.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, vec!["name_unique", "size_gt_zero", "name_manual_field"]);
        let selection_meta = defs[1].meta();
        assert_eq!(selection_meta.name.as_deref(), Some("ir.model.fields.selection"));
        assert_eq!(selection_meta.order.as_deref(), Some("sequence, id"));
        // `_sql_constraints`: `_selection_field_uniq`
        assert_eq!(selection_meta.sql_constraints.len(), 1);
        assert_eq!(selection_meta.sql_constraints[0].name, "selection_field_uniq");
    }

    #[test]
    fn test_ir_model_fields_fields_match_the_python_order() {
        let fields = IrModelFields.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "name", "model", "relation", "relation_field", "relation_model_field", "relation_field_id",
                "model_id", "field_description", "help", "ttype", "selection", "selection_ids", "copied",
                "related", "related_field_id", "required", "readonly", "index", "allowed_index_types",
                "translate", "company_dependent", "size", "state", "on_delete", "domain", "groups",
                "group_expand", "selectable", "modules", "relation_table", "column1", "column2", "compute",
                "depends", "store", "currency_field", "sanitize", "sanitize_overridable", "sanitize_tags",
                "sanitize_attributes", "sanitize_style", "sanitize_form", "strip_style", "strip_classes",
            ]
        );
        // the FIELD_TYPES constant covers the framework field type strings
        assert_eq!(FIELD_TYPES.len(), 19);
        assert_eq!(FIELD_INDEX_TYPES, &[("btree", "B-tree"), ("btree_not_null", "B-tree, excluding nulls"), ("trigram", "Trigram")]);
    }

    #[test]
    fn test_ir_model_fields_selection_fields() {
        let fields = IrModelFieldsSelection.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["field_id", "value", "name", "sequence"]);
    }
}
