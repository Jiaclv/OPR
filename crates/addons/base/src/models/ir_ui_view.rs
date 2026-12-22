//! Port of `odoo/addons/base/models/ir_ui_view.py` lines 67-1459 (unit
//! base-ir-ui-view): `IrUiViewCustom`, the module-level helpers (`att_names`,
//! `get_view_arch_from_file`, the XPath regexes) and the first part of
//! `IrUiView` -- its fields and every method whose `def` lies in that range.
//! Lines 1460-2807 (postprocessing internals, validators, `ResetViewArchWizard`)
//! are unit base-ir-ui-view-2; lines 2810-3699 (`Base`, `NameManager`) are unit
//! base-ir-ui-view-base.
//!
//! The methods that take or return lxml elements cannot travel through the
//! `Value`-based calling convention: their logic is ported as free functions in
//! the submodules (`*_xml` / `*_strings` names) and the registered form is a
//! `todo!()` wrapper pointing at it (see the status file).

// Explicit paths: this file is loaded through `#[path]` in the porting unit
// scratch crates, where the default `mod x;` lookup does not find the sibling
// directory. The submodules are public so that the sibling units
// (base-ir-ui-view-2, base-ir-ui-view-base, web) can reach the free functions
// (`locate_node_xml`, `getpath`, `CombineView`, ...) that stand in for the
// lxml-element methods.
#[path = "ir_ui_view/compute.rs"]
pub mod compute;
#[path = "ir_ui_view/crud.rs"]
pub mod crud;
#[path = "ir_ui_view/inherit.rs"]
pub mod inherit;
#[path = "ir_ui_view/module_level.rs"]
pub mod module_level;
#[path = "ir_ui_view/postprocess.rs"]
pub mod postprocess;
#[path = "ir_ui_view/template.rs"]
pub mod template;
#[path = "ir_ui_view/validate.rs"]
pub mod validate;

use std::sync::Arc;

use odoo_orm::fields::{FieldDef, IndexSpec, SelectionSpec};
use odoo_orm::method::Method;
use odoo_orm::prelude::*;

use compute::*;
use crud::*;
use inherit::*;
use postprocess::*;
use template::*;
use validate::*;

/// `ir.ui.view.custom` (`ir_ui_view.py:73`): a user-specific override of a
/// view architecture, used for personal dashboards and the like.
pub struct IrUiViewCustom;

impl ModelDef for IrUiViewCustom {
    fn module(&self) -> &'static str {
        "base"
    }
    fn meta(&self) -> ModelMeta {
        ModelMeta::new("ir.ui.view.custom")
            .description("Custom View")
            // _order: search(limit=1) should return the last customization
            .order("create_date desc, id desc")
            .rec_name("user_id")
    }
    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2one("ref_id", "ir.ui.view")
                .string("Original View")
                .index(true)
                .required(true)
                .ondelete("cascade"),
            FieldDef::many2one("user_id", "res.users")
                .string("User")
                .index(true)
                .required(true)
                .ondelete("cascade"),
            FieldDef::text("arch").string("View Architecture").required(true),
        ]
    }
}

/// `ir.ui.view` (`ir_ui_view.py:146`), first part: the fields and the methods
/// of lines 146-1459. The methods of lines 1460-2807 are registered by unit
/// base-ir-ui-view-2 as a pure extension of this model.
pub struct IrUiView;

impl ModelDef for IrUiView {
    fn module(&self) -> &'static str {
        "base"
    }
    fn meta(&self) -> ModelMeta {
        ModelMeta::new("ir.ui.view")
            .description("View")
            .order("priority,name,id")
            // _inheritance_mode = models.Constraint(...) (ir_ui_view.py:567);
            // the Python name comes from the attribute name minus its leading
            // underscore
            .sql_constraint(SqlConstraint::new(
                "inheritance_mode",
                "CHECK (mode != 'extension' OR inherit_id IS NOT NULL)",
                "Invalid inheritance mode: if the mode is 'extension', the view must extend an other view",
            ))
            // _qweb_required_key = models.Constraint(...) (ir_ui_view.py:571)
            .sql_constraint(SqlConstraint::new(
                "qweb_required_key",
                "CHECK (type != 'qweb' OR key IS NOT NULL)",
                "Invalid key: QWeb view should have a key",
            ))
    }
    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").string("View Name").required(true).copy(true),
            FieldDef::char("model").index(true),
            FieldDef::char("key").index(IndexSpec::BTreeNotNull),
            FieldDef::integer("priority").string("Sequence").default(v!(16)).required(true),
            FieldDef::selection(
                "type",
                SelectionSpec::Static(vec![
                    ("list".into(), "List".into()),
                    ("form".into(), "Form".into()),
                    ("graph".into(), "Graph".into()),
                    ("pivot".into(), "Pivot".into()),
                    ("calendar".into(), "Calendar".into()),
                    ("kanban".into(), "Kanban".into()),
                    ("search".into(), "Search".into()),
                    ("card".into(), "Card".into()),
                    ("qweb".into(), "QWeb".into()),
                ]),
            )
            .string("View Type"),
            FieldDef::text("arch")
                .compute("_compute_arch")
                .inverse("_inverse_arch")
                .string("View Architecture")
                .help("This field should be used when accessing view arch. It will use translation.\n\
                       Note that it will read `arch_db` or `arch_fs` if in dev-xml mode."),
            FieldDef::text("arch_base")
                .compute("_compute_arch_base")
                .inverse("_inverse_arch_base")
                .string("Base View Architecture")
                .help("This field is the same as `arch` field without translations"),
            // translate=xml_translate (ir_ui_view.py:171) is not carried: the
            // xml_translate callable lives in the modules crate (unit
            // modules-translate); see the status file.
            FieldDef::text("arch_db")
                .string("Arch Blob")
                .help("This field stores the view arch."),
            FieldDef::char("arch_fs")
                .string("Arch Filename")
                .help("File from where the view originates.\n\
                       Useful to (hard) reset broken views or to read arch from file in dev-xml mode."),
            FieldDef::boolean("arch_updated").string("Modified Architecture"),
            FieldDef::text("arch_prev")
                .string("Previous View Architecture")
                .help("This field will save the current `arch_db` before writing on it.\n\
                       Useful to (soft) reset a broken view."),
            FieldDef::many2one("inherit_id", "ir.ui.view")
                .string("Inherited View")
                .ondelete("restrict")
                .index(true),
            FieldDef::one2many("inherit_children_ids", "ir.ui.view", "inherit_id")
                .string("Views which inherit from this one"),
            FieldDef::many2one("model_data_id", "ir.model.data")
                .string("Model Data")
                .compute("_compute_model_data_id")
                .search("_search_model_data_id"),
            FieldDef::char("xml_id")
                .string("External ID")
                .compute("_compute_xml_id")
                .help("ID of the view defined in xml file"),
            FieldDef::many2many("group_ids", "res.groups", "ir_ui_view_group_rel", "view_id", "group_id")
                .string("Groups")
                .help("If this field is empty, the view applies to all users. Otherwise, the view applies to the users of those groups only."),
            FieldDef::selection(
                "mode",
                SelectionSpec::Static(vec![
                    ("primary".into(), "Base view".into()),
                    ("extension".into(), "Extension View".into()),
                ]),
            )
            .string("View inheritance mode")
            .default("primary")
            .required(true)
            .help("Only applies if this view inherits from an other one (inherit_id is not False/Null).\n\n\
                   * if extension (default), if this view is requested the closest primary view\n\
                   is looked up (via inherit_id), then all views inheriting from it with this\n\
                   view's model are applied\n\
                   * if primary, the closest primary view is fully resolved (even if it uses a\n\
                   different model than this one), then this view's inheritance specs\n\
                   (<xpath/>) are applied, and the result is used as if it were this view's\n\
                   actual arch.\n"),
            FieldDef::html("warning_info").string("Warning information").compute("_compute_warning_info"),
            FieldDef::html("notes").string("Notes"),
            // The "active" field is not updated during updates if <template> is
            // used instead of <record> to define the view in XML, see
            // _tag_template. For qweb views, you should not rely on the active
            // field being updated anyway as those views, if used in frontend
            // layouts, can be duplicated (see COW) and will thus always require
            // upgrade scripts if you really want to change the default value of
            // their "active" field.
            FieldDef::boolean("active")
                .default(v!(true))
                .help("If this view is inherited,\n\
                       * if True, the view always extends its parent\n\
                       * if False, the view currently does not extend its parent but can be enabled"),
            // write_sequence=-10 (ir_ui_view.py:214, inverse before 'arch') has
            // no FieldDef parameter; see the status file.
            FieldDef::many2one("model_id", "ir.model")
                .string("Model of the view")
                .compute("_compute_model_id")
                .inverse("_inverse_compute_model_id"),
            FieldDef::json("invalid_locators").compute("_compute_invalid_locators"),
            // used mainly for technical sort and find of views, as well to give
            // specific ACLs for specific flows like email marketing (snippets
            // management)
            FieldDef::selection("technical_usage", SelectionSpec::Static(Vec::new()))
                .string("Technical Usage"),
        ]
    }
    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_compute_arch", _compute_arch)
                .depends(&["arch_db", "arch_fs", "arch_updated"])
                .depends_context(&["read_arch_from_file", "lang", "edit_translations", "check_translations"]),
            Method::new("_inverse_arch", _inverse_arch),
            Method::new("_compute_arch_base", _compute_arch_base)
                .depends(&["arch"])
                .depends_context(&["read_arch_from_file"]),
            Method::new("_inverse_arch_base", _inverse_arch_base),
            Method::new("reset_arch", reset_arch),
            Method::new("_compute_model_data_id", _compute_model_data_id).depends(&["write_date"]),
            Method::new("_search_model_data_id", _search_model_data_id),
            Method::new("_compute_model_id", _compute_model_id).depends(&["model"]),
            Method::new("_inverse_compute_model_id", _inverse_compute_model_id),
            Method::new("_compute_invalid_locators", _compute_invalid_locators).depends(&["arch", "inherit_id"]),
            Method::new("_compute_xml_id", _compute_xml_id),
            Method::new("_valid_inheritance", _valid_inheritance),
            Method::new("_check_xml", _check_xml),
            Method::new("_check_groups", _check_groups).constrains(&["group_ids", "inherit_id", "mode"]),
            Method::new("_check_000_inheritance", _check_000_inheritance).constrains(&["inherit_id"]),
            Method::new("_compute_defaults", _compute_defaults).private(),
            Method::new("_compute_warning_info", _compute_warning_info).depends(&["arch"]),
            Method::new("_validate_xml_encoding", _validate_xml_encoding).private(),
            Method::new("create", create).create_multi(),
            Method::new("write", write),
            Method::new("unlink", unlink),
            Method::new("_update_field_translations", _update_field_translations),
            Method::new("copy_data", copy_data),
            Method::new("default_view", default_view).model(),
            Method::new("_get_default_view_domain", _get_default_view_domain).model(),
            Method::new("_get_inheriting_views_domain", _get_inheriting_views_domain).model(),
            Method::new("_get_filter_xmlid_query", _get_filter_xmlid_query).model(),
            Method::new("_get_inheriting_views", _get_inheriting_views),
            Method::new("_filter_loaded_views", _filter_loaded_views),
            Method::new("_check_view_access", _check_view_access),
            Method::new("_raise_view_error", _raise_view_error),
            Method::new("_log_view_warning", _log_view_warning),
            Method::new("locate_node", locate_node),
            Method::new("inherit_branding", inherit_branding),
            Method::new("_add_validation_flag", _add_validation_flag),
            Method::new("apply_inheritance_specs", apply_inheritance_specs),
            Method::new("_combine", _combine),
            Method::new("get_combined_arch", get_combined_arch),
            Method::new("_get_combined_arch", _get_combined_arch),
            Method::new("_get_combined_archs", _get_combined_archs),
            Method::new("_get_view_refs", _get_view_refs),
            Method::new("_raise_error", _raise_error).model(),
            Method::new("_get_cached_template_prefetched_keys", _get_cached_template_prefetched_keys).model(),
            Method::new("_get_template_minimal_cache_keys", _get_template_minimal_cache_keys),
            Method::new("_get_cached_template_info", _get_cached_template_info)
                .model()
                .ormcache(
                    "templates",
                    &["id_or_xmlid", "isinstance(id_or_xmlid, str) and self._get_template_minimal_cache_keys()"],
                ),
            Method::new("_get_template_view", _get_template_view).model(),
            Method::new("_get_template_domain", _get_template_domain).model(),
            Method::new("_get_template_order", _get_template_order).model(),
            Method::new("_fetch_template_views", _fetch_template_views).model(),
            Method::new("_clear_preload_views_cache_if_needed", _clear_preload_views_cache_if_needed)
                .ormcache("templates", &[]),
            Method::new("_preload_views", _preload_views),
            Method::new("postprocess_and_fields", postprocess_and_fields),
            Method::new("_postprocess_access_rights", _postprocess_access_rights),
            Method::new("_postprocess_debug_to_cache", _postprocess_debug_to_cache),
            Method::new("_postprocess_debug", _postprocess_debug),
        ]
    }
}

/// The model classes of this unit file, in the order of the Python file
/// (`IrUiViewCustom` at line 73, `IrUiView` at line 146).
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(IrUiViewCustom), Arc::new(IrUiView)]
}
