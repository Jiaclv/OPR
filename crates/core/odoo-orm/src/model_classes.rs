//! Port of `odoo/orm/model_classes.py` (unit: orm-registry).
//!
//! The framework deals with two kinds of classes for models: the "model
//! definitions" and the "model classes". The definitions are the classes
//! defined in modules source code ([`ModelDef`] values here); the model
//! classes are the ones you find in the registry ([`ModelClass`]).
//!
//! Python builds a model class with the metaclass: the class inherits (in the
//! Python sense) from all the model definitions of the model, and possibly
//! other model classes (when the model inherits from another model). The Rust
//! port composes the *descriptions* into the plain [`ModelClass`] struct
//! instead (docs/ORM_DESIGN.md §3/§4):
//!
//! - the definitions of a model are kept in [`Registry::models_meta`]
//!   ([`ModelComposition`], the port of the `_base_classes__` /
//!   `_inherit_children` / ... bookkeeping the Python metaclass keeps on the
//!   class);
//! - [`add_to_registry`] creates or extends the composed class of a model
//!   from one [`ModelDef`];
//! - [`init_model_class_attributes`] recomputes the merged metadata
//!   (`_init_model_class_attributes`), and the setup itself (fields, rec_name,
//!   table objects) lives in `registry_setup.rs`.
//!
//! Python's memory-optimization machinery (the shared field instances of
//! `SHARED_FIELD_CACHE`, the `_shareable` flag) has no equivalent here: a
//! [`FieldDef`] is a plain cloned value, so every merged field is as cheap as
//! a shared one.

use std::sync::Arc;

use indexmap::{IndexMap, IndexSet};

use odoo::prelude::*;

use crate::addon::ModelDef;
use crate::fields::{FieldArgs, FieldDef, FieldType};
use crate::model_class::{MethodChain, ModelClass, SqlConstraint};
use crate::records::Records;
use crate::registry::Registry;
use crate::table_objects::TableObject;
use crate::utils::check_pg_name;

/// The composition bookkeeping of one model (the per-class state the Python
/// metaclass and `add_to_registry` maintain):
///
/// | Python | Rust |
/// |---|---|
/// | `_base_classes__` | [`ModelComposition::defs`] |
/// | `_inherit_children` | [`ModelComposition::inherit_children`] |
/// | `_inherits_children` | [`ModelComposition::inherits_children`] |
/// | `_setup_done__` | [`ModelComposition::setup_done`] |
/// | `_original_module` | [`ModelComposition::module`] |
/// | `_inherit_module` | [`ModelComposition::inherit_module`] |
/// | `_custom` | [`ModelComposition::custom`] |
/// | `_table_objects` | [`ModelComposition::table_objects`] |
/// | `_depends` | [`ModelComposition::depends`] |
#[derive(Default)]
pub struct ModelComposition {
    /// The definitions composing the model, in override order: the most
    /// derived definition first, the definitions of `base` last (Python
    /// `_base_classes__`, a `LastOrderedSet`: re-adding a definition moves it
    /// to the end, so the newest extension comes first).
    pub defs: Vec<Arc<dyn ModelDef>>,
    /// The names of the models extending this one by `_inherit`
    /// (`_inherit_children`, an `OrderedSet`).
    pub inherit_children: IndexSet<String>,
    /// The names of the models delegating to this one by `_inherits`
    /// (`_inherits_children`).
    pub inherits_children: IndexSet<String>,
    /// Whether the model is completely set up (`_setup_done__`).
    pub setup_done: bool,
    /// The module that introduced the model (`_original_module`).
    pub module: Option<String>,
    /// Parent model -> module introducing the extension (`_inherit_module`).
    pub inherit_module: IndexMap<String, String>,
    /// Whether the model is a custom (manual) one (`_custom`).
    pub custom: bool,
    /// The SQL table objects of the model, by full name (`_table_objects`,
    /// filled by the setup).
    pub table_objects: IndexMap<String, TableObject>,
    /// The `_depends` of the model (models.py:506): the changes of those
    /// fields must be flushed before searching the model (SQL views).
    pub depends: IndexMap<String, Vec<String>>,
}

impl ModelComposition {
    /// The modules that define or extend the model, in load order (the
    /// modules of the definitions, least derived first, deduplicated).
    pub fn modules(&self) -> Vec<String> {
        let mut modules = Vec::new();
        for def in self.defs.iter().rev() {
            let module = def.module().to_string();
            if !modules.contains(&module) {
                modules.push(module);
            }
        }
        modules
    }

    /// The definition that *defines* the model (`meta.name == Some(name)` and
    /// the name is not in its `_inherit`); `None` for pure extensions.
    pub fn defining_def(&self, name: &str) -> Option<&Arc<dyn ModelDef>> {
        self.defs.iter().find(|def| match def.meta().name {
            Some(def_name) => def_name == name && !def.meta().inherit.iter().any(|i| i == name),
            None => false,
        })
    }
}

/// `discardattr(obj, key)` (model_classes.py:147): Python attribute machinery;
/// the port has no attributes to discard.
///
/// `is_model_definition` / `is_model_class` (model_classes.py:155, 160): the
/// distinction does not exist in the port — a [`ModelDef`] is always a
/// definition, a [`ModelClass`] always a registry class.

/// `_check_model_extension(model_cls, model_def)` (model_classes.py:248):
/// check whether ``model_cls`` can be extended with ``model_def``.
pub fn _check_model_extension(model_cls: &ModelClass, model_def: &dyn ModelDef) -> OdooResult<()> {
    let meta = model_def.meta();
    if let Some(table) = &meta.table {
        if !table.is_empty() {
            return Err(OdooError::internal(format!(
                "model definition from module {:?} cannot redefine _table while extending model {:?}. \
                 That class should either remove '_table', or set a different '_name'.",
                model_def.module(),
                model_cls.name,
            )));
        }
    }
    if model_cls.is_abstract() && !meta.abstract_ {
        return Err(OdooError::internal(format!(
            "model definition from module {:?} transforms the abstract model {:?} into a non-abstract model. \
             That class should either inherit from AbstractModel, or set a different '_name'.",
            model_def.module(),
            model_cls.name,
        )));
    }
    if model_cls.is_transient() != meta.transient {
        if model_cls.is_transient() {
            return Err(OdooError::internal(format!(
                "model definition from module {:?} transforms the transient model {:?} into a non-transient model. \
                 That class should either inherit from TransientModel, or set a different '_name'.",
                model_def.module(),
                model_cls.name,
            )));
        } else {
            return Err(OdooError::internal(format!(
                "model definition from module {:?} transforms the model {:?} into a transient model. \
                 That class should either inherit from Model, or set a different '_name'.",
                model_def.module(),
                model_cls.name,
            )));
        }
    }
    Ok(())
}

/// `_check_model_parent_extension(model_cls, model_def, parent_cls)`
/// (model_classes.py:273): check whether the model being defined can inherit
/// from ``parent_cls``. Python reads `_name`/`_abstract` on the model class
/// being built; the port takes them as arguments, because the composed class
/// may not exist in the registry yet.
pub fn _check_model_parent_extension(
    model_name: &str,
    model_is_abstract: bool,
    model_def: &dyn ModelDef,
    parent_cls: &ModelClass,
) -> OdooResult<()> {
    if model_is_abstract && !parent_cls.is_abstract() {
        return Err(OdooError::internal(format!(
            "In model definition from module {:?}, abstract model {:?} cannot inherit from non-abstract model {:?}.",
            model_def.module(),
            model_name,
            parent_cls.name,
        )));
    }
    Ok(())
}

/// The fields of `BaseModel` itself (`id` and `display_name`, models.py:514):
/// they are in the mro of every model, so the composition collects them for
/// every model, before the fields of its definitions.
pub fn magic_base_fields() -> Vec<FieldDef> {
    vec![
        FieldDef::id(),
        FieldDef::char("display_name")
            .string("Display Name")
            .compute("_compute_display_name")
            .search("_search_display_name"),
    ]
}

/// The log-access columns `MetaModel.__init__` adds to the classes that
/// define a model (models.py:304-313): the `create_uid`/`create_date`/
/// `write_uid`/`write_date` fields.
pub fn magic_log_access_fields() -> Vec<FieldDef> {
    vec![
        FieldDef::many2one("create_uid", "res.users").string("Created by").readonly(true),
        FieldDef::datetime("create_date").string("Created on").readonly(true),
        FieldDef::many2one("write_uid", "res.users").string("Last Updated by").readonly(true),
        FieldDef::datetime("write_date").string("Last Updated on").readonly(true),
    ]
}

/// Whether ``sub`` may contribute parameters to a merged field of type
/// ``sup``: Python's `isinstance(field, type(self))` check of `_get_attrs`
/// (fields.py:446), where `type(self)` is the type of the most derived
/// definition. The port mirrors the Python field class hierarchy.
fn field_type_is_a(sub: &FieldType, sup: &FieldType) -> bool {
    use FieldType as F;
    if sub == sup {
        return true;
    }
    match (sub, sup) {
        // Many2oneReference extends Integer (fields_reference.py:58).
        (F::Many2oneReference, F::Integer) => true,
        // Reference extends Selection (fields_reference.py:13).
        (F::Reference, F::Selection) => true,
        // Image extends Binary (fields_binary.py:279).
        (F::Image, F::Binary) => true,
        _ => false,
    }
}

/// The port of the `_base_fields__` consolidation of `_get_attrs`
/// (fields.py:440-463): merge the definitions of one field (least derived
/// first, like the Python `_base_fields__` tuple) parameter by parameter, the
/// most derived definition winning for every parameter it sets. A definition
/// whose type is incompatible with the merged type resets the parameters
/// collected so far, as the Python `attrs.clear()` does.
pub fn merge_field_defs(defs: &[FieldDef]) -> FieldDef {
    debug_assert!(!defs.is_empty(), "merge_field_defs: no definitions");
    // the merged field carries the type of the most derived definition
    let Some(last) = defs.last() else {
        return FieldDef::char("");
    };
    let mut merged = FieldDef::char("");
    merged.ty = last.ty;
    for def in defs {
        if !field_type_is_a(&def.ty, &last.ty) {
            // 'self' overrides 'field' and their types are not compatible; so
            // we ignore all the parameters collected so far
            merged = FieldDef::char("");
            merged.ty = last.ty;
        }
        merge_field_into(&mut merged, def);
    }
    merged
}

/// Merge one definition into the merged field, parameter by parameter
/// (`attrs.update(field._args__)`): a value explicitly set on the definition
/// wins over the merged one.
fn merge_field_into(merged: &mut FieldDef, def: &FieldDef) {
    if def.string.is_some() {
        merged.string.clone_from(&def.string);
    }
    if def.help.is_some() {
        merged.help.clone_from(&def.help);
    }
    if def.compute.is_some() {
        merged.compute.clone_from(&def.compute);
    }
    if def.compute_sudo.is_some() {
        merged.compute_sudo.clone_from(&def.compute_sudo);
    }
    if def.related_sudo.is_some() {
        merged.related_sudo.clone_from(&def.related_sudo);
    }
    if def.inverse.is_some() {
        merged.inverse.clone_from(&def.inverse);
    }
    if def.search.is_some() {
        merged.search.clone_from(&def.search);
    }
    if def.compute_sql.is_some() {
        merged.compute_sql.clone_from(&def.compute_sql);
    }
    if def.group_expand.is_some() {
        merged.group_expand.clone_from(&def.group_expand);
    }
    if def.tracking.is_some() {
        merged.tracking = def.tracking;
    }
    if def.related.is_some() {
        merged.related.clone_from(&def.related);
    }
    if def.default.is_some() {
        merged.default.clone_from(&def.default);
    }
    if def.depends.is_some() {
        merged.depends.clone_from(&def.depends);
    }
    if def.depends_context.is_some() {
        merged.depends_context.clone_from(&def.depends_context);
    }
    if def.store.is_some() {
        merged.store.clone_from(&def.store);
    }
    if def.readonly.is_some() {
        merged.readonly.clone_from(&def.readonly);
    }
    if def.required.is_some() {
        merged.required.clone_from(&def.required);
    }
    if def.copy.is_some() {
        merged.copy.clone_from(&def.copy);
    }
    if def.index.is_some() {
        merged.index.clone_from(&def.index);
    }
    if def.group_operator.is_some() {
        merged.group_operator.clone_from(&def.group_operator);
    }
    if def.sortable.is_some() {
        merged.sortable.clone_from(&def.sortable);
    }
    if def.exportable.is_some() {
        merged.exportable.clone_from(&def.exportable);
    }
    if def.prefetch.is_some() {
        merged.prefetch.clone_from(&def.prefetch);
    }
    if def.precompute.is_some() {
        merged.precompute.clone_from(&def.precompute);
    }
    if def.recursive.is_some() {
        merged.recursive.clone_from(&def.recursive);
    }
    if def.lazy.is_some() {
        merged.lazy.clone_from(&def.lazy);
    }
    if def.validate.is_some() {
        merged.validate.clone_from(&def.validate);
    }
    if def.aggregator.is_some() {
        merged.aggregator.clone_from(&def.aggregator);
    }
    // the boolean flags merge like the Python dict keys: truthy wins
    if def.company_dependent {
        merged.company_dependent = true;
    }
    if def.allow_sudo_search {
        merged.allow_sudo_search = true;
    }
    if def.groups.is_some() {
        merged.groups.clone_from(&def.groups);
    }
    if def.deprecated {
        merged.deprecated = true;
    }
    if def.manual {
        merged.manual = true;
    }
    if def.inherited {
        merged.inherited = true;
    }
    merge_field_args_into(&mut merged.args, &def.args);
}

/// Merge the type-specific parameters (`attrs.update` on the per-type
/// constructor arguments): same-variant merges update slot by slot; different
/// variants cannot happen for compatible types, except `Reference` (which
/// keeps `Selection`-shaped args like its Python superclass) — the most
/// derived definition wins as a whole there.
fn merge_field_args_into(merged: &mut FieldArgs, def: &FieldArgs) {
    use FieldArgs as A;
    match (merged, def) {
        (A::Float { digits, min_display_digits }, A::Float { digits: d, min_display_digits: m }) => {
            if d.is_some() {
                *digits = d.clone();
            }
            if m.is_some() {
                *min_display_digits = m.clone();
            }
        }
        (A::Monetary { currency_field }, A::Monetary { currency_field: c }) => {
            if c.is_some() {
                *currency_field = c.clone();
            }
        }
        (A::Char { translate, trim, size }, A::Char { translate: t, trim: tr, size: s }) => {
            if t.is_some() {
                *translate = t.clone();
            }
            if tr.is_some() {
                *trim = *tr;
            }
            if s.is_some() {
                *size = *s;
            }
        }
        (A::Text { translate }, A::Text { translate: t }) => {
            if t.is_some() {
                *translate = t.clone();
            }
        }
        (
            A::Html {
                translate,
                sanitize,
                sanitize_overridable,
                sanitize_tags,
                sanitize_attributes,
                sanitize_style,
                sanitize_form,
                sanitize_conditional_comments,
                sanitize_output_method,
                strip_style,
                strip_classes,
            },
            A::Html {
                translate: t,
                sanitize: sa,
                sanitize_overridable: so,
                sanitize_tags: st,
                sanitize_attributes: sat,
                sanitize_style: ss,
                sanitize_form: sf,
                sanitize_conditional_comments: scc,
                sanitize_output_method: som,
                strip_style: sts,
                strip_classes: stc,
            },
        ) => {
            if t.is_some() {
                *translate = t.clone();
            }
            if sa.is_some() {
                *sanitize = *sa;
            }
            if so.is_some() {
                *sanitize_overridable = *so;
            }
            if st.is_some() {
                *sanitize_tags = *st;
            }
            if sat.is_some() {
                *sanitize_attributes = *sat;
            }
            if ss.is_some() {
                *sanitize_style = *ss;
            }
            if sf.is_some() {
                *sanitize_form = *sf;
            }
            if scc.is_some() {
                *sanitize_conditional_comments = *scc;
            }
            if som.is_some() {
                *sanitize_output_method = som.clone();
            }
            if sts.is_some() {
                *strip_style = *sts;
            }
            if stc.is_some() {
                *strip_classes = *stc;
            }
        }
        (
            A::Selection { selection, selection_add, order_by_key, validate, ondelete },
            A::Selection {
                selection: se,
                selection_add: sa,
                order_by_key: obk,
                validate: v,
                ondelete: od,
            },
        ) => {
            if se.is_some() {
                *selection = se.clone();
            }
            if sa.is_some() {
                *selection_add = sa.clone();
            }
            if obk.is_some() {
                *order_by_key = *obk;
            }
            if v.is_some() {
                *validate = *v;
            }
            if od.is_some() {
                *ondelete = od.clone();
            }
        }
        (
            A::Many2one { comodel, ondelete, delegate, domain, context, check_company, bypass_search_access },
            A::Many2one {
                comodel: c,
                ondelete: od,
                delegate: dg,
                domain: dm,
                context: cx,
                check_company: cc,
                bypass_search_access: bsa,
            },
        ) => {
            if c.is_some() {
                *comodel = c.clone();
            }
            if od.is_some() {
                *ondelete = od.clone();
            }
            if dg.is_some() {
                *delegate = *dg;
            }
            if !matches!(dm, crate::fields::DomainSpec::None) {
                *domain = dm.clone();
            }
            if cx.is_some() {
                *context = cx.clone();
            }
            if cc.is_some() {
                *check_company = *cc;
            }
            if bsa.is_some() {
                *bypass_search_access = *bsa;
            }
        }
        (
            A::One2many { comodel, inverse_name, domain, context, check_company, bypass_search_access },
            A::One2many {
                comodel: c,
                inverse_name: i,
                domain: dm,
                context: cx,
                check_company: cc,
                bypass_search_access: bsa,
            },
        ) => {
            if c.is_some() {
                *comodel = c.clone();
            }
            if i.is_some() {
                *inverse_name = i.clone();
            }
            if !matches!(dm, crate::fields::DomainSpec::None) {
                *domain = dm.clone();
            }
            if cx.is_some() {
                *context = cx.clone();
            }
            if cc.is_some() {
                *check_company = *cc;
            }
            if bsa.is_some() {
                *bypass_search_access = *bsa;
            }
        }
        (
            A::Many2many {
                comodel,
                relation,
                column1,
                column2,
                ondelete,
                domain,
                context,
                check_company,
                bypass_search_access,
            },
            A::Many2many {
                comodel: c,
                relation: r,
                column1: c1,
                column2: c2,
                ondelete: od,
                domain: dm,
                context: cx,
                check_company: cc,
                bypass_search_access: bsa,
            },
        ) => {
            if c.is_some() {
                *comodel = c.clone();
            }
            if r.is_some() {
                *relation = r.clone();
            }
            if c1.is_some() {
                *column1 = c1.clone();
            }
            if c2.is_some() {
                *column2 = c2.clone();
            }
            if od.is_some() {
                *ondelete = od.clone();
            }
            if !matches!(dm, crate::fields::DomainSpec::None) {
                *domain = dm.clone();
            }
            if cx.is_some() {
                *context = cx.clone();
            }
            if cc.is_some() {
                *check_company = *cc;
            }
            if bsa.is_some() {
                *bypass_search_access = *bsa;
            }
        }
        (A::Many2oneReference { model_field }, A::Many2oneReference { model_field: mf }) => {
            if mf.is_some() {
                *model_field = mf.clone();
            }
        }
        (A::Binary { attachment }, A::Binary { attachment: a }) => {
            if a.is_some() {
                *attachment = *a;
            }
        }
        (
            A::Image { attachment, max_width, max_height, verify_resolution },
            A::Image {
                attachment: a,
                max_width: w,
                max_height: h,
                verify_resolution: v,
            },
        ) => {
            if a.is_some() {
                *attachment = *a;
            }
            if w.is_some() {
                *max_width = *w;
            }
            if h.is_some() {
                *max_height = *h;
            }
            if v.is_some() {
                *verify_resolution = *v;
            }
        }
        (A::Properties { definition }, A::Properties { definition: d }) => {
            if d.is_some() {
                *definition = d.clone();
            }
        }
        // different variants (the port keeps `Reference` fields with
        // Selection-shaped args, so this only happens on a genuine type
        // change that `field_type_is_a` accepted, e.g. Selection over
        // Reference): the most derived definition wins as a whole
        (merged_slot, _) => *merged_slot = def.clone(),
    }
}

/// The field definitions of one model, per field name, in composition order
/// (`_setup` step 1, model_classes.py:394-399): the magic fields of
/// `BaseModel` (`id`, `display_name`) first, then the fields of each
/// definition, least derived first, with the log-access columns of the
/// defining definition. The setup re-collects them with the database patches
/// (see `Registry::collect_field_definitions`); the composition uses this
/// plain form.
pub fn collect_definitions(name: &str, defs: &[Arc<dyn ModelDef>]) -> IndexMap<String, Vec<FieldDef>> {
    let defining_index = defs.iter().position(|def| match def.meta().name {
        Some(def_name) => def_name == name && !def.meta().inherit.iter().any(|i| i == name),
        None => false,
    });
    let mut definitions: IndexMap<String, Vec<FieldDef>> = IndexMap::new();
    let mut insert = |field: FieldDef| {
        definitions.entry(field.name.clone()).or_default().push(field);
    };
    // the fields of BaseModel (models.py:514: `id`, `display_name`)
    for field in magic_base_fields() {
        insert(field);
    }
    // the fields of the definitions, least derived first (`reversed(
    // model_cls._model_classes__)`)
    for (index, def) in defs.iter().enumerate().rev() {
        for field in def.fields() {
            insert(field);
        }
        // the log-access columns of the defining definition
        // (models.py:304-313, added to its own fields)
        if Some(index) == defining_index && !def.meta().abstract_ && def.meta().log_access {
            for field in magic_log_access_fields() {
                insert(field);
            }
        }
    }
    definitions
}

/// The SQL constraints and indexes of the definitions, as table objects
/// (`_setup` step 7, model_classes.py:487-494): the Python `models.Constraint`
/// declarations ([`ModelMeta::sql_constraints`]) and the `models.Index` /
/// `models.UniqueIndex` class attributes ([`ModelMeta::indexes`]); a
/// redefinition of the same name wins (most derived).
pub fn collect_table_objects(
    defs: &[Arc<dyn ModelDef>],
    class: &ModelClass,
) -> IndexMap<String, TableObject> {
    let mut table_objects = IndexMap::new();
    // reversed(model_cls._model_classes__): least derived first
    for def in defs.iter().rev() {
        for SqlConstraint { name, definition, message } in &def.meta().sql_constraints {
            let object = TableObject::constraint(name.clone(), definition.clone(), message.clone());
            let Ok(full_name) = object.full_name(&class.table()) else { continue };
            table_objects.insert(full_name, object);
        }
        for object in &def.meta().indexes {
            let Ok(full_name) = object.full_name(&class.table()) else { continue };
            table_objects.insert(full_name, object.clone());
        }
    }
    table_objects
}

/// `add_field(model_cls, name, field, shareable=False)` (model_classes.py:628):
/// add ``field`` to ``model_cls`` under ``name`` and set it up on its model
/// (Python `Field.__set_name__`).
///
/// The `_shareable` flag has no equivalent in the port (fields are plain
/// values); the parameter is kept for the shape of the Python call.
pub fn add_field(
    registry: &Registry,
    model_cls: &mut ModelClass,
    name: &str,
    mut field: FieldDef,
    _shareable: bool,
) -> OdooResult<()> {
    // assert the name is an existing field in the model, or any model in the
    // _inherits, or a custom field (starting by `x_`) — the check Python
    // delegates to `ir.model.fields._is_manual_name(None, name)` is inlined
    // here (ir_model.py:1586: `name.startswith('x_')`). The `getattr` of
    // Python finds the fields of `BaseModel` through the mro (`id`,
    // `display_name`, models.py:514) and the log-access columns
    // `MetaModel.__init__` adds; the port names them explicitly.
    let mut is_class_field = model_cls.fields.contains_key(name)
        || magic_base_fields().iter().any(|field| field.name == name)
        || magic_log_access_fields().iter().any(|field| field.name == name);
    // the fields of the definitions of the model (Python finds them on the
    // mro of the class)
    if !is_class_field {
        is_class_field = registry
            .models_meta()
            .get(&model_cls.name)
            .map(|composition| {
                composition.defs.iter().any(|def| def.fields().iter().any(|field| field.name == name))
            })
            .unwrap_or(false);
    }
    if !is_class_field {
        for inherit_name in model_cls.inherits.keys() {
            if let Some(inherit_class) = registry.get(inherit_name) {
                if inherit_class.fields.contains_key(name) {
                    is_class_field = true;
                    break;
                }
            }
        }
    }
    if !is_class_field && !name.starts_with("x_") {
        return Err(OdooError::validation(format!(
            "The field `{name}` is not defined in the `{}` Python class and does not start with 'x_'",
            model_cls.name,
        )));
    }

    // assert the attribute to assign is a Field: every value here is a
    // `FieldDef`; the port warns when it would override a method instead
    // (Python warns when the previous attribute is not a field)
    if model_cls.methods.contains_key(name) {
        log::warn!("In model {:?}, field {:?} overriding existing value", model_cls.name, name);
    }
    // Python: `field.__set_name__(model_cls, name)` — the base field setup
    field.setup_attrs(&model_cls.name, name);
    // add field as an attribute and in model_cls._fields__ (for reflection)
    model_cls.fields.insert(name.to_string(), field);
    Ok(())
}

/// `pop_field(model_cls, name)` (model_classes.py:655): remove the field with
/// the given ``name`` from the model class of ``model``, fixing up `_rec_name`
/// and the dependencies of `display_name`.
pub fn pop_field(registry: &mut Registry, model_cls: &mut ModelClass, name: &str) -> Option<FieldDef> {
    let field = model_cls.fields.shift_remove(name);
    if model_cls.meta.rec_name.as_deref() == Some(name) {
        // fixup _rec_name and display_name's dependencies
        model_cls.meta.rec_name = None;
        let display_key = crate::fields::field_key(&model_cls.name, "display_name");
        if let Some(depends) = registry.field_depends.get_mut(&display_key) {
            depends.retain(|dep| dep != name);
        }
    }
    field
}

/// The identity of a definition in the override order (`LastOrderedSet.add`):
/// drop the previous position and move it to the end.
fn bases_add(bases: &mut Vec<Arc<dyn ModelDef>>, def: Arc<dyn ModelDef>) {
    let ptr = Arc::as_ptr(&def) as *const u8 as usize;
    bases.retain(|existing| Arc::as_ptr(existing) as *const u8 as usize != ptr);
    bases.push(def);
}

/// `add_to_registry(registry, model_def)` (model_classes.py:165): add a model
/// definition to the given registry, and return its corresponding model
/// class. This function creates or extends a model class for the given model
/// definition.
pub fn add_to_registry(registry: &mut Registry, model_def: Arc<dyn ModelDef>) -> OdooResult<Arc<ModelClass>> {
    // all models except 'base' implicitly inherit from 'base'
    let meta = model_def.meta();
    let module = model_def.module();
    let (name, extends_existing) = match &meta.name {
        Some(name) => {
            let extends_existing = meta.inherit.iter().any(|inherit| inherit == name);
            (name.clone(), extends_existing)
        }
        None => {
            // a pure extension extends the models of `_inherit`; the first
            // one is the model whose class is returned (Python gives the
            // class a `_name` derived from its own name — see the status file
            // for this deviation)
            let first = meta.inherit.first().cloned().ok_or_else(|| {
                OdooError::internal(format!(
                    "model definition from module {module:?} has neither _name nor _inherit"
                ))
            })?;
            (first, true)
        }
    };
    let mut parent_names = meta.inherit.clone();
    if name != "base" {
        parent_names.push("base".to_string());
    }

    // create or retrieve the model's class
    if extends_existing {
        if !registry.contains(&name) {
            return Err(OdooError::internal(format!("Model {name:?} does not exist in registry.")));
        }
        let model_cls = registry.get(&name).expect("checked above").clone();
        _check_model_extension(&model_cls, model_def.as_ref())?;
    } else {
        // type(name, (model_def,), {...}): a fresh composed class; the merged
        // attributes are recomputed right after, the meta only seeds them
        registry.set_model(&name, Arc::new(ModelClass::new(name.clone(), meta.clone())));
    }

    // determine all the classes the model should inherit from: `bases` keeps
    // the definitions in override order, most derived first
    let mut bases: Vec<Arc<dyn ModelDef>> = Vec::new();
    bases_add(&mut bases, Arc::clone(&model_def));
    {
        let compositions = registry.models_meta();
        if extends_existing {
            if let Some(composition) = compositions.get(&name) {
                for base in &composition.defs {
                    bases_add(&mut bases, Arc::clone(base));
                }
            }
        }
        for parent_name in &parent_names {
            if parent_name == &name {
                continue;
            }
            let Some(parent_composition) = compositions.get(parent_name) else {
                return Err(OdooError::internal(format!(
                    "Model {name:?} inherits from non-existing model {parent_name:?}."
                )));
            };
            let parent_cls = registry
                .get(parent_name)
                .ok_or_else(|| OdooError::internal(format!("Model {parent_name:?} not found in registry")))?
                .clone();
            _check_model_parent_extension(&name, meta.abstract_, model_def.as_ref(), &parent_cls)?;
            for base in &parent_composition.defs {
                bases_add(&mut bases, Arc::clone(base));
            }
        }
    }

    // the definition order and the extension bookkeeping (`_inherit_module`,
    // `_inherit_children`) are updated after all checks have passed
    {
        let mut compositions = registry.models_meta();
        let composition = compositions.entry(name.clone()).or_default();
        composition.defs = bases;
        if composition.module.is_none() {
            composition.module = Some(module.to_string());
        }
        for parent_name in &parent_names {
            if parent_name != &name {
                composition.inherit_module.insert(parent_name.clone(), module.to_string());
            }
        }
    }
    {
        let mut compositions = registry.models_meta();
        for parent_name in &parent_names {
            if parent_name != &name {
                if let Some(parent_composition) = compositions.get_mut(parent_name) {
                    parent_composition.inherit_children.insert(name.clone());
                }
            }
        }
    }

    // determine the attributes of the model's class
    init_model_class_attributes(registry, &name)?;

    let model_cls = registry
        .get(&name)
        .expect("registered above")
        .clone();
    let result = (|| -> OdooResult<()> {
        check_pg_name(&model_cls.table())?;
        // Transience
        if model_cls.is_transient() && !model_cls.log_access() {
            return Err(OdooError::internal(
                "TransientModels must have log_access turned on, in order to implement their vacuum policy",
            ));
        }
        Ok(())
    })();
    if let Err(err) = result {
        // Python never stores the class in the registry when a check fails;
        // undo the early insertion
        registry.remove_model(&name).ok();
        registry.models_meta().shift_remove(&name);
        return Err(err);
    }

    // mark all impacted models for setup
    let descendants = descendants_of(registry, &[name.clone()], &["_inherit", "_inherits"])?;
    {
        let mut compositions = registry.models_meta();
        for model_name in descendants {
            if let Some(composition) = compositions.get_mut(&model_name) {
                composition.setup_done = false;
            }
        }
    }
    Ok(model_cls)
}

/// `registry.descendants(model_names, *kinds)` (registry.py:417): return the
/// models corresponding to ``model_names`` and all those that inherit or
/// delegate to them.
///
/// This is the body of the `Registry::descendants` stub of `registry.rs`
/// (kept there by the first wave); the integrator points the stub at it.
pub fn descendants_of(registry: &Registry, model_names: &[String], kinds: &[&str]) -> OdooResult<Vec<String>> {
    debug_assert!(
        kinds.iter().all(|kind| matches!(*kind, "_inherit" | "_inherits")),
        "descendants: kinds must be '_inherit'/'_inherits'"
    );
    let compositions = registry.models_meta();
    let mut models: Vec<String> = Vec::new();
    let mut queue: std::collections::VecDeque<String> = model_names.iter().cloned().collect();
    while let Some(model_name) = queue.pop_front() {
        let Some(composition) = compositions.get(&model_name) else {
            continue;
        };
        if models.iter().any(|name| name == &model_name) {
            continue;
        }
        models.push(model_name.clone());
        if kinds.contains(&"_inherit") {
            for child in &composition.inherit_children {
                queue.push_back(child.clone());
            }
        }
        if kinds.contains(&"_inherits") {
            for child in &composition.inherits_children {
                queue.push_back(child.clone());
            }
        }
    }
    Ok(models)
}

/// `_init_model_class_attributes(model_cls)` (model_classes.py:281):
/// initialize the class attributes of the model ``name`` — the merged
/// metadata (`_description`, `_table`, `_log_access`, `_inherits`,
/// `_depends`), the parents' `_inherits_children`, and the same recomputation
/// on the models extending this one.
pub fn init_model_class_attributes(registry: &mut Registry, name: &str) -> OdooResult<()> {
    let defs: Vec<Arc<dyn ModelDef>> = {
        let compositions = registry.models_meta();
        compositions
            .get(name)
            .map(|composition| composition.defs.clone())
            .unwrap_or_default()
    };

    // the class flags of the composed model: the defining definition decides
    // them (the extension metas carry them as "unset"; see the module docs)
    let defining = defs.iter().find(|def| match def.meta().name {
        Some(def_name) => def_name == name && !def.meta().inherit.iter().any(|i| i == name),
        None => false,
    });
    let (abstract_, transient, auto, explicit_log_access) = match defining {
        Some(def) => {
            let meta = def.meta();
            (meta.abstract_, meta.transient, meta.auto, Some(meta.log_access))
        }
        // a model whose defining definition is not registered yet: keep the
        // Python BaseModel defaults (_abstract = True, _auto = False)
        None => (true, false, false, None),
    };
    // Python: `model_cls._log_access = model_cls._auto`, then an explicit
    // `_log_access` on a definition wins
    let log_access = explicit_log_access.unwrap_or(auto);

    let mut description: Option<String> = None;
    let mut table: Option<String> = None;
    let mut order: Option<String> = None;
    let mut rec_name: Option<String> = None;
    let mut parent_store = false;
    let mut allow_sudo_commands = None;
    let mut check_company_auto = None;
    let mut rec_names_search = None;
    let mut explanation: Option<String> = None;
    let mut fold_name: Option<String> = None;
    let mut table_sql: Option<String> = None;
    let mut clear_cache_name = None;
    let mut clear_cache_on_fields = None;
    let mut inherits = IndexMap::new();
    let mut depends: IndexMap<String, Vec<String>> = IndexMap::new();

    // `for base in reversed(model_cls._base_classes__)`: least derived first;
    // every definition may override the attributes the previous ones set
    for def in defs.iter().rev() {
        let def_meta = def.meta();
        if !def_meta.inherit.iter().any(|inherit| inherit == name) && def_meta.description.is_none() {
            log::warn!("The model {name} has no _description");
        }
        if def_meta.allow_sudo_commands.is_some() {
            allow_sudo_commands = def_meta.allow_sudo_commands;
        }
        if def_meta.check_company_auto.is_some() {
            check_company_auto = def_meta.check_company_auto;
        }
        if def_meta.rec_names_search.is_some() {
            rec_names_search = def_meta.rec_names_search;
        }
        if def_meta.explanation.is_some() {
            explanation = def_meta.explanation;
        }
        if def_meta.fold_name.is_some() {
            fold_name = def_meta.fold_name;
        }
        if def_meta.table_sql.is_some() {
            table_sql = def_meta.table_sql;
        }
        if def_meta.clear_cache_name.is_some() {
            clear_cache_name = def_meta.clear_cache_name;
        }
        if def_meta.clear_cache_on_fields.is_some() {
            clear_cache_on_fields = def_meta.clear_cache_on_fields;
        }
        if let Some(def_description) = def_meta.description {
            if !def_description.is_empty() {
                description = Some(def_description);
            }
        }
        if let Some(def_table) = def_meta.table {
            if !def_table.is_empty() {
                table = Some(def_table);
            }
        }
        if let Some(def_order) = def_meta.order {
            if order.is_none() {
                order = Some(def_order);
            }
        }
        if let Some(def_rec_name) = def_meta.rec_name {
            if rec_name.is_none() {
                rec_name = Some(def_rec_name);
            }
        }
        parent_store = parent_store || def_meta.parent_store;

        for (comodel, field) in def_meta.inherits {
            inherits.insert(comodel, field);
        }
        for (mname, fnames) in def_depends(def) {
            depends.entry(mname).or_default().extend(fnames);
        }
    }

    // update the composed class (`Arc::make_mut`: the class is being rebuilt,
    // a shared clone is rebuilt in place)
    if let Some(model_cls_arc) = registry.models.get_mut(name) {
        let model_cls = Arc::make_mut(model_cls_arc);
        model_cls.meta.name = Some(name.to_string());
        model_cls.meta.description = description;
        model_cls.meta.table = table;
        model_cls.meta.order = order;
        model_cls.meta.rec_name = rec_name;
        model_cls.meta.abstract_ = abstract_;
        model_cls.meta.transient = transient;
        model_cls.meta.auto = auto;
        model_cls.meta.log_access = log_access;
        model_cls.meta.parent_store = parent_store;
        model_cls.meta.allow_sudo_commands = allow_sudo_commands;
        model_cls.meta.check_company_auto = check_company_auto;
        model_cls.meta.rec_names_search = rec_names_search;
        model_cls.meta.explanation = explanation;
        model_cls.meta.fold_name = fold_name;
        model_cls.meta.table_sql = table_sql;
        model_cls.meta.clear_cache_name = clear_cache_name;
        model_cls.meta.clear_cache_on_fields = clear_cache_on_fields;
        model_cls.meta.inherits.clear();
        model_cls.inherits.clear();
        for (comodel, field) in inherits {
            model_cls.meta.inherits.push((comodel.clone(), field.clone()));
            model_cls.inherits.insert(comodel, field);
        }
        // the modules that define or extend the model, in load order
        model_cls.modules = {
            let mut modules = Vec::new();
            for def in defs.iter().rev() {
                let module = def.module().to_string();
                if !modules.contains(&module) {
                    modules.push(module);
                }
            }
            modules
        };
        // the method chains: the definitions' implementations first (most
        // derived wins), the base methods closing every chain, and the
        // decorator maps of the composition
        compose_methods(model_cls, &defs);
    } else {
        return Err(OdooError::internal(format!("Model {name:?} not found in registry")));
    }
    if let Some(composition) = registry.models_meta().get_mut(name) {
        composition.depends = depends;
    }

    // the fields of the composition (Python attaches the definition fields to
    // the class at creation time through the mro; the setup re-collects them
    // with the database patches). `add_field` reads the registry (the
    // `_inherits` models), so the class is rebuilt as an owned value.
    {
        let definitions = collect_definitions(name, &defs);
        let mut model_cls = registry
            .get(name)
            .ok_or_else(|| OdooError::internal(format!("Model {name:?} not found in registry")))?
            .as_ref()
            .clone();
        model_cls.fields.clear();
        for (field_name, defs) in &definitions {
            let field = merge_field_defs(defs);
            add_field(registry, &mut model_cls, field_name, field, false)?;
        }
        registry.set_model(name, Arc::new(model_cls));
    }

    // update _inherits_children of parent models
    {
        let mut compositions = registry.models_meta();
        let parent_names: Vec<String> = compositions
            .get(name)
            .map(|composition| composition.defs.iter().flat_map(|def| def.meta().inherits).map(|(c, _)| c).collect())
            .unwrap_or_default();
        for parent_name in parent_names {
            if let Some(parent_composition) = compositions.get_mut(&parent_name) {
                parent_composition.inherits_children.insert(name.to_string());
            }
        }
    }

    // recompute attributes of _inherit_children models
    let child_names: Vec<String> = {
        let compositions = registry.models_meta();
        compositions
            .get(name)
            .map(|composition| composition.inherit_children.iter().cloned().collect())
            .unwrap_or_default()
    };
    for child_name in child_names {
        init_model_class_attributes(registry, &child_name)?;
    }
    Ok(())
}

/// The `_depends` of one definition (models.py:506): the port's [`ModelMeta`]
/// has no `_depends` slot yet (SQL-view models declare it through the schema
/// machinery); a definition currently contributes none, and the merged map
/// keeps the merge structure for the models that will.
fn def_depends(def: &Arc<dyn ModelDef>) -> Vec<(String, Vec<String>)> {
    let _ = def;
    Vec::new()
}

/// Compose the methods of the model from its definitions: the chain of a
/// method name is the definitions' implementations, most derived first, with
/// the `BaseModel` implementations closing every chain (contract §5). The
/// decorator maps (`@api.onchange`, `@api.constrains`, `@api.ondelete`) are
/// filled in the same order.
pub fn compose_methods(model_cls: &mut ModelClass, defs: &[Arc<dyn ModelDef>]) {
    let mut chains: IndexMap<String, Vec<crate::method::Method>> = IndexMap::new();

    // the definitions' implementations, most derived first: the first one
    // registered for a name is the most derived implementation
    for def in defs {
        for method in def.methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
    }
    // the base methods (the port of the `BaseModel` methods, seeded by
    // models.rs), then the post-setup no-op hook of the registry setup
    for method in crate::models::base_model_methods() {
        chains.entry(method.name.to_string()).or_default().push(method);
    }
    for method in crate::registry_setup::base_methods() {
        chains.entry(method.name.to_string()).or_default().push(method);
    }

    model_cls.methods = chains
        .into_iter()
        .map(|(name, methods)| (name, Arc::new(MethodChain::from_methods(methods))))
        .collect();

    // the decorator maps: field -> methods, most derived first; a method
    // name appears once per field (the maps are read per method name)
    model_cls.onchange_methods.clear();
    model_cls.constraint_methods.clear();
    model_cls.ondelete_methods.clear();
    for def in defs {
        for method in def.methods() {
            let name = method.name;
            if !method.flags.onchange.is_empty() {
                for field in &method.flags.onchange {
                    model_cls.onchange_methods.entry(field.clone()).or_default().push(name);
                }
            }
            if !method.flags.constrains.is_empty() {
                // keyed by the first constrained field (see models_misc.rs)
                let field = method.flags.constrains[0].clone();
                model_cls.constraint_methods.entry(field).or_default().push(name);
            }
            if method.flags.ondelete.is_some() {
                model_cls
                    .ondelete_methods
                    .entry(name.to_string())
                    .or_insert((model_cls.name.clone(), name));
            }
        }
    }
}

/// `_check_inherits(model_cls)` (model_classes.py:497): the delegation fields
/// (`_inherits`) must be delegating many2one fields, required, and deleting
/// with the parent.
pub fn _check_inherits(model_cls: &ModelClass) -> OdooResult<()> {
    for (comodel_name, field_name) in &model_cls.inherits {
        let error = |message: String| {
            OdooError::internal(format!(
                "{message}Add a field like: {field_name} = fields.Many2one({comodel_name:?}, required=True, ondelete='cascade')"
            ))
        };
        let field = match model_cls.field(field_name) {
            Some(field) if field.ty != FieldType::Many2one => {
                return Err(error(format!(
                    "Missing many2one field definition for _inherits reference {field_name:?} in model {}.",
                    model_cls.name,
                )));
            }
            Some(field) => field,
            None => {
                return Err(error(format!(
                    "Missing many2one field definition for _inherits reference {field_name:?} in model {}.",
                    model_cls.name,
                )));
            }
        };
        let delegate = matches!(&field.args, FieldArgs::Many2one { delegate: Some(true), .. });
        let ondelete = matches!(&field.args, FieldArgs::Many2one { ondelete: Some(policy), .. }
            if policy.to_lowercase() == "cascade" || policy.to_lowercase() == "restrict");
        if !(delegate && field.required == Some(true) && ondelete) {
            return Err(OdooError::internal(format!(
                "Field definition for _inherits reference {field_name:?} in {} must be marked as 'delegate', \
                 'required' with ondelete='cascade' or 'restrict'",
                model_cls.name,
            )));
        }
    }
    Ok(())
}

/// `_add_inherited_fields(model_cls)` (model_classes.py:512): determine
/// inherited fields. The inherited fields are implemented as related fields,
/// with the following specific properties: reading them does not bypass
/// access rights (`related_sudo=False`), and they are copied iff their
/// original field is copied.
pub fn _add_inherited_fields(registry: &Registry, model_cls: &mut ModelClass) -> OdooResult<()> {
    if model_cls.is_abstract() || model_cls.inherits.is_empty() {
        return Ok(());
    }

    // determine which fields can be inherited (a dict comprehension: a field
    // name present on several parents keeps the last one)
    let mut to_inherit: IndexMap<String, (String, FieldDef)> = IndexMap::new();
    for (parent_model_name, parent_fname) in &model_cls.inherits {
        let parent_cls = registry
            .get(parent_model_name)
            .ok_or_else(|| OdooError::internal(format!("Model {parent_model_name:?} not found in registry")))?;
        for (name, field) in &parent_cls.fields {
            to_inherit.insert(name.clone(), (parent_fname.clone(), field.clone()));
        }
    }

    // add inherited fields that are not redefined locally
    for (name, (parent_fname, field)) in to_inherit {
        if !model_cls.fields.contains_key(&name) {
            let mut inherited = field.clone();
            inherited.inherited = true;
            inherited.related = Some(format!("{parent_fname}.{name}"));
            inherited.related_sudo = Some(false);
            inherited.copy = field.copy;
            inherited.readonly = field.readonly;
            add_field(registry, model_cls, &name, inherited, false)?;
        }
    }
    Ok(())
}

/// The recordset the setup builds for `field.setup(model)` calls
/// (`model_cls(env, (), ())`): an empty recordset of the model.
pub fn empty_records(env: &crate::environments::Environment, model_name: &str) -> Records {
    env.model(model_name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identifiers::Id;
    use crate::method::{Method, Ret};
    use crate::model_class::ModelMeta;

    /// A definition the tests register (`_name = 'a'` shape).
    struct DefA;
    impl ModelDef for DefA {
        fn module(&self) -> &'static str {
            "test_a"
        }
        fn meta(&self) -> ModelMeta {
            ModelMeta::new("a").description("Model A")
        }
        fn fields(&self) -> Vec<FieldDef> {
            vec![FieldDef::char("name").string("Name"), FieldDef::integer("size")]
        }
        fn methods(&self) -> Vec<Method> {
            vec![Method::new("create", |_, _, _, _| Box::pin(async { Ok(Ret::None) }))]
        }
    }

    /// A pure extension of `a` (`_inherit = 'a'`, no `_name`).
    struct ExtA;
    impl ModelDef for ExtA {
        fn module(&self) -> &'static str {
            "test_ext"
        }
        fn meta(&self) -> ModelMeta {
            ModelMeta::extending(&["a"])
        }
        fn fields(&self) -> Vec<FieldDef> {
            vec![FieldDef::char("name").string("Name (extended)"), FieldDef::boolean("active")]
        }
    }

    /// A redefinition of `a` (`_name = _inherit = 'a'`).
    struct RedefA;
    impl ModelDef for RedefA {
        fn module(&self) -> &'static str {
            "test_redef"
        }
        fn meta(&self) -> ModelMeta {
            let mut meta = ModelMeta::new("a");
            meta.inherit = vec!["a".to_string()];
            meta
        }
        fn fields(&self) -> Vec<FieldDef> {
            vec![FieldDef::integer("size").string("Size (redefined)").required(true)]
        }
    }

    /// A delegation model (`_inherits = {'a': 'a_id'}`).
    struct DelegatesA;
    impl ModelDef for DelegatesA {
        fn module(&self) -> &'static str {
            "test_delegates"
        }
        fn meta(&self) -> ModelMeta {
            ModelMeta::new("b").description("Model B").inherits(&[("a", "a_id")])
        }
        fn fields(&self) -> Vec<FieldDef> {
            vec![FieldDef::many2one("a_id", "a").string("A").required(true).delegate().ondelete("cascade")]
        }
    }

    /// The `base` model, registered before every test model: every model but
    /// `base` implicitly inherits from it (Python loads the `base` module
    /// first; the model is abstract, like `base.models.Base`).
    struct BaseDef;
    impl ModelDef for BaseDef {
        fn module(&self) -> &'static str {
            "base"
        }
        fn meta(&self) -> ModelMeta {
            ModelMeta::new("base").description("Base").abstract_()
        }
    }

    fn registry() -> Registry {
        let mut registry = Registry::init("test_db", Vec::new());
        add_to_registry(&mut registry, Arc::new(BaseDef)).unwrap();
        registry
    }

    fn defs_of(registry: &Registry, name: &str) -> usize {
        registry.models_meta().get(name).map(|composition| composition.defs.len()).unwrap_or(0)
    }

    /// An extension declaring the registry cache it clears (`_clear_cache_name
    /// = 'default'`, `_clear_cache_on_fields = ('name',)`, the shape of
    /// mail.message.subtype, models.py:486).
    struct CacheExtA;
    impl ModelDef for CacheExtA {
        fn module(&self) -> &'static str {
            "test_cache"
        }
        fn meta(&self) -> ModelMeta {
            ModelMeta::extending(&["a"]).clear_cache_name("default").clear_cache_on_fields(&["name"])
        }
        fn fields(&self) -> Vec<FieldDef> {
            Vec::new()
        }
    }

    #[test]
    fn test_clear_cache_name_and_fields_of_the_class() {
        let mut registry = registry();
        let plain = add_to_registry(&mut registry, Arc::new(DefA)).unwrap();
        // a plain model invalidates no registry cache
        assert_eq!(crate::models_write::clear_cache_name(&plain), None);
        let class = add_to_registry(&mut registry, Arc::new(CacheExtA)).unwrap();
        assert_eq!(class.meta.clear_cache_name.as_deref(), Some("default"));
        assert_eq!(class.meta.clear_cache_on_fields, Some(Some(vec!["name".to_string()])));
        assert_eq!(crate::models_write::clear_cache_name(&class).as_deref(), Some("default"));
        // only a write on one of the listed fields invalidates it
        assert!(crate::models_write::clear_cache_on_fields(&class, &Object::new()).is_none());
        let mut vals = Object::new();
        vals.insert("size".to_string(), Value::from(1));
        assert!(crate::models_write::clear_cache_on_fields(&class, &vals).is_none());
        vals.insert("name".to_string(), Value::from("x"));
        assert_eq!(
            crate::models_write::clear_cache_on_fields(&class, &vals).as_deref(),
            Some("default")
        );
        // without `_clear_cache_on_fields` every write invalidates (Python's `None`)
        let mut class = class;
        let class = Arc::make_mut(&mut class);
        class.meta.clear_cache_on_fields = None;
        let mut vals = Object::new();
        vals.insert("size".to_string(), Value::from(2));
        assert_eq!(
            crate::models_write::clear_cache_on_fields(class, &vals).as_deref(),
            Some("default")
        );
    }

    #[test]
    fn test_add_to_registry_defines_a_model() {
        let mut registry = registry();
        let class = add_to_registry(&mut registry, Arc::new(DefA)).unwrap();
        assert_eq!(class.name, "a");
        assert_eq!(class.description(), "Model A");
        // the magic fields of BaseModel come first, then the declared fields,
        // then the log-access columns of the defining definition
        let field_names: Vec<_> = class.fields.keys().cloned().collect();
        assert_eq!(
            field_names,
            vec![
                "id",
                "display_name",
                "name",
                "size",
                "create_uid",
                "create_date",
                "write_uid",
                "write_date",
            ]
        );
        // the composition keeps the definition and the module (`base` is
        // registered first, its definition closes the list)
        let compositions = registry.models_meta();
        let composition = &compositions["a"];
        assert_eq!(composition.defs.len(), 2);
        assert_eq!(composition.module.as_deref(), Some("test_a"));
        assert!(!composition.setup_done);
        // the modules in load order (`base` first)
        assert_eq!(composition.modules(), vec!["base".to_string(), "test_a".to_string()]);
        drop(compositions);
        // descendants of a fresh model: itself only
        let descendants = descendants_of(&registry, &["a".to_string()], &["_inherit", "_inherits"]).unwrap();
        assert_eq!(descendants, vec!["a".to_string()]);
    }

    #[test]
    fn test_pure_extension_updates_fields_and_flags_setup() {
        let mut registry = registry();
        add_to_registry(&mut registry, Arc::new(DefA)).unwrap();
        // mark it as set up, to check the extension invalidates the setup
        registry.models_meta().get_mut("a").unwrap().setup_done = true;
        let class = add_to_registry(&mut registry, Arc::new(ExtA)).unwrap();
        // the extension redefines `name` and adds `active`; the field order
        // keeps the registry order (existing names keep their position)
        let field_names: Vec<_> = class.fields.keys().cloned().collect();
        assert_eq!(
            field_names,
            vec![
                "id",
                "display_name",
                "name",
                "size",
                "create_uid",
                "create_date",
                "write_uid",
                "write_date",
                "active",
            ]
        );
        // the redefined field wins, parameter by parameter
        let name_field = class.field("name").unwrap();
        assert_eq!(name_field.string.as_deref(), Some("Name (extended)"));
        // the extension flags the model for setup and records the module
        let compositions = registry.models_meta();
        let composition = &compositions["a"];
        assert!(!composition.setup_done);
        assert_eq!(composition.defs.len(), 3);
        assert_eq!(composition.inherit_module.get("base").map(String::as_str), Some("test_ext"));
        // `a` is a child of `base` (`_inherit_children`)
        assert!(compositions["base"].inherit_children.contains("a"));
        // the class modules list, in load order (base first)
        assert_eq!(class.modules, vec!["base".to_string(), "test_a".to_string(), "test_ext".to_string()]);
    }

    #[test]
    fn test_redefinition_checks_and_errors() {
        let mut registry = registry();
        add_to_registry(&mut registry, Arc::new(DefA)).unwrap();
        // `_name = _inherit = 'a'` extends the existing class
        let class = add_to_registry(&mut registry, Arc::new(RedefA)).unwrap();
        let size = class.field("size").unwrap();
        assert_eq!(size.string.as_deref(), Some("Size (redefined)"));
        assert_eq!(size.required, Some(true));
        assert_eq!(defs_of(&registry, "a"), 3);
        // extending a non-existing model is an error
        struct ExtMissing;
        impl ModelDef for ExtMissing {
            fn module(&self) -> &'static str {
                "x"
            }
            fn meta(&self) -> ModelMeta {
                ModelMeta::extending(&["nope"])
            }
        }
        let err = add_to_registry(&mut registry, Arc::new(ExtMissing)).map(|_| ()).unwrap_err();
        assert!(err.to_string().contains("does not exist in registry"), "{err}");
        // a table redefinition while extending is refused
        struct BadTable;
        impl ModelDef for BadTable {
            fn module(&self) -> &'static str {
                "x"
            }
            fn meta(&self) -> ModelMeta {
                ModelMeta::extending(&["a"]).table("other_table")
            }
        }
        let err = add_to_registry(&mut registry, Arc::new(BadTable)).map(|_| ()).unwrap_err();
        assert!(err.to_string().contains("cannot redefine _table"), "{err}");
        // transforming a transient model is refused
        struct TransientExt;
        impl ModelDef for TransientExt {
            fn module(&self) -> &'static str {
                "x"
            }
            fn meta(&self) -> ModelMeta {
                let mut meta = ModelMeta::new("a").transient();
                meta.inherit = vec!["a".to_string()];
                meta
            }
        }
        let err = add_to_registry(&mut registry, Arc::new(TransientExt)).map(|_| ()).unwrap_err();
        assert!(err.to_string().contains("into a transient model"), "{err}");
    }

    #[test]
    fn test_new_model_inherits_parents_defs() {
        let mut registry = registry();
        add_to_registry(&mut registry, Arc::new(DefA)).unwrap();
        // `b` inherits `a`: the fields of `a` reach `b` through the parents'
        // definitions (`_inherit`, not `_inherits`)
        struct ChildOfA;
        impl ModelDef for ChildOfA {
            fn module(&self) -> &'static str {
                "test_child"
            }
            fn meta(&self) -> ModelMeta {
                let mut meta = ModelMeta::new("b").description("Model B");
                meta.inherit = vec!["a".to_string()];
                meta
            }
        }
        let class = add_to_registry(&mut registry, Arc::new(ChildOfA)).unwrap();
        // b's fields: magic + a's fields (from the parent definitions) + the
        // log-access columns of its own defining definition
        let field_names: Vec<_> = class.fields.keys().cloned().collect();
        assert_eq!(
            field_names,
            vec![
                "id",
                "display_name",
                "name",
                "size",
                "create_uid",
                "create_date",
                "write_uid",
                "write_date",
            ]
        );
        assert_eq!(defs_of(&registry, "b"), 3); // child def + a's def + base's def
        // `b` is now a child of `a`
        assert!(registry.models_meta()["a"].inherit_children.contains("b"));
        // and the descendants traversal reaches it
        let descendants = descendants_of(&registry, &["a".to_string()], &["_inherit"]).unwrap();
        assert!(descendants.contains(&"b".to_string()));
    }

    #[test]
    fn test_inherits_delegation_checks_and_inherited_fields() {
        let mut registry = registry();
        add_to_registry(&mut registry, Arc::new(DefA)).unwrap();
        // a delegation model without the many2one field is refused
        struct NoField;
        impl ModelDef for NoField {
            fn module(&self) -> &'static str {
                "x"
            }
            fn meta(&self) -> ModelMeta {
                ModelMeta::new("b").inherits(&[("a", "a_id")])
            }
        }
        add_to_registry(&mut registry, Arc::new(NoField)).unwrap();
        let class = registry.get("b").unwrap().clone();
        let err = _check_inherits(&class).unwrap_err();
        assert!(err.to_string().contains("Missing many2one field definition"), "{err}");
        // a proper delegation model inherits the fields of `a` — the setup
        // step does it (`_add_inherited_fields`, run by `_setup_model`)
        let class = add_to_registry(&mut registry, Arc::new(DelegatesA)).unwrap();
        _check_inherits(&class).unwrap();
        let mut class = class.as_ref().clone();
        _add_inherited_fields(&registry, &mut class).unwrap();
        // the inherited fields are related fields pointing at the parent
        let inherited_name = class.field("name").expect("a.name inherited");
        assert!(inherited_name.inherited);
        assert_eq!(inherited_name.related.as_deref(), Some("a_id.name"));
        assert_eq!(inherited_name.related_sudo, Some(false));
        // `a` gained `b` in its `_inherits_children`
        assert!(registry.models_meta()["a"].inherits_children.contains("b"));
        // and the delegation propagates to the descendants traversal
        let descendants = descendants_of(&registry, &["a".to_string()], &["_inherits"]).unwrap();
        assert!(descendants.contains(&"b".to_string()));
        let _ = class;
    }

    #[test]
    fn test_add_field_rules() {
        let mut registry = registry();
        add_to_registry(&mut registry, Arc::new(DefA)).unwrap();
        // mutate a copy of the composed class (`add_field` reads the
        // registry, so the class is not borrowed from it)
        let mut class_mut = registry.get("a").unwrap().as_ref().clone();
        // adding an existing field name is fine
        add_field(&registry, &mut class_mut, "name", FieldDef::char("name"), false).unwrap();
        // an unknown name not starting with x_ is refused
        let err = add_field(&registry, &mut class_mut, "nope", FieldDef::char("nope"), false).unwrap_err();
        assert!(err.to_string().contains("does not start with 'x_'"), "{err}");
        // a manual field name is allowed
        add_field(&registry, &mut class_mut, "x_custom", FieldDef::char("x_custom"), false).unwrap();
        assert!(class_mut.fields.contains_key("x_custom"));
        // the added field carries the model name (`__set_name__`)
        assert_eq!(class_mut.field("x_custom").unwrap().model_name, "a");
        registry.set_model("a", Arc::new(class_mut));
        // popping the rec_name fixes up the dependencies of display_name
        // (`_rec_name` is stored on the class by the setup step 5)
        let display_key = crate::fields::field_key("a", "display_name");
        registry.field_depends.insert(display_key.clone(), vec!["name".to_string()]);
        let mut class_mut = registry.get("a").unwrap().as_ref().clone();
        class_mut.meta.rec_name = Some("name".to_string());
        let popped = pop_field(&mut registry, &mut class_mut, "name").unwrap();
        assert_eq!(popped.name, "name");
        assert_eq!(class_mut.meta.rec_name, None);
        registry.set_model("a", Arc::new(class_mut));
        assert_eq!(registry.field_depends.get(&display_key).map(Vec::as_slice), Some(&[] as &[String]));
    }

    #[test]
    fn test_merge_field_defs_parameter_by_parameter() {
        // least derived first; the most derived wins for every parameter it sets
        let least = FieldDef::char("name").string("Name").required(true).copy(false);
        let middle = FieldDef::char("name").string("Name (ext)").store(true);
        let merged = merge_field_defs(&[least, middle]);
        assert_eq!(merged.ty, FieldType::Char);
        assert_eq!(merged.string.as_deref(), Some("Name (ext)")); // most derived
        assert_eq!(merged.required, Some(true)); // only on the least derived
        assert_eq!(merged.copy, Some(false));
        assert_eq!(merged.store, Some(true));
        // an incompatible type resets the collected parameters
        let least = FieldDef::char("name").string("Name").required(true).copy(false);
        let middle = FieldDef::char("name").string("Name (ext)").store(true);
        let text = FieldDef::text("name").string("Name as text");
        let merged = merge_field_defs(&[least, middle, text]);
        assert_eq!(merged.ty, FieldType::Text);
        assert_eq!(merged.string.as_deref(), Some("Name as text"));
        assert_eq!(merged.required, None); // reset by the type change
        // a subtype keeps the parameters of its supertype
        let integer = FieldDef::integer("qty").string("Qty").aggregator("sum");
        let m2o_ref = FieldDef::many2one_reference("qty").string("Qty (ref)");
        let merged = merge_field_defs(&[integer, m2o_ref]);
        assert_eq!(merged.ty, FieldType::Many2oneReference);
        assert_eq!(merged.aggregator.as_deref(), Some("sum"));
        // most derived type first: Integer is not a Many2oneReference, the
        // parameters collected before are reset
        let integer = FieldDef::integer("qty").string("Qty").aggregator("sum");
        let m2o_ref = FieldDef::many2one_reference("qty").string("Qty (ref)");
        let merged = merge_field_defs(&[m2o_ref, integer]);
        assert_eq!(merged.ty, FieldType::Integer);
        assert_eq!(merged.string.as_deref(), Some("Qty")); // from itself
        assert_eq!(merged.aggregator.as_deref(), Some("sum"));
    }

    #[test]
    fn test_magic_fields_and_log_access() {
        // the base magic fields
        let magic = magic_base_fields();
        assert_eq!(magic[0].name, "id");
        assert_eq!(magic[0].ty, FieldType::Id);
        assert_eq!(magic[1].name, "display_name");
        assert_eq!(magic[1].compute.as_ref().and_then(|spec| spec.as_name()), Some("_compute_display_name"));
        assert_eq!(magic[1].search.as_ref().and_then(|spec| spec.as_name()), Some("_search_display_name"));
        // the log access columns
        let columns = magic_log_access_fields();
        assert_eq!(
            columns.iter().map(|field| field.name.as_str()).collect::<Vec<_>>(),
            vec!["create_uid", "create_date", "write_uid", "write_date"]
        );
    }

    #[test]
    fn test_check_inherits_rules() {
        let mut registry = registry();
        add_to_registry(&mut registry, Arc::new(DefA)).unwrap();
        // a non-delegating many2one is refused
        struct BadDelegate;
        impl ModelDef for BadDelegate {
            fn module(&self) -> &'static str {
                "x"
            }
            fn meta(&self) -> ModelMeta {
                ModelMeta::new("b").inherits(&[("a", "a_id")])
            }
            fn fields(&self) -> Vec<FieldDef> {
                vec![FieldDef::many2one("a_id", "a").required(true).ondelete("cascade")]
            }
        }
        let class = add_to_registry(&mut registry, Arc::new(BadDelegate)).unwrap();
        let err = _check_inherits(&class).unwrap_err();
        assert!(err.to_string().contains("must be marked as 'delegate'"), "{err}");
        // a wrong ondelete policy is refused
        struct BadOndelete;
        impl ModelDef for BadOndelete {
            fn module(&self) -> &'static str {
                "x"
            }
            fn meta(&self) -> ModelMeta {
                ModelMeta::new("c").inherits(&[("a", "a_id")])
            }
            fn fields(&self) -> Vec<FieldDef> {
                vec![FieldDef::many2one("a_id", "a").required(true).delegate().ondelete("set null")]
            }
        }
        let class = add_to_registry(&mut registry, Arc::new(BadOndelete)).unwrap();
        let err = _check_inherits(&class).unwrap_err();
        assert!(err.to_string().contains("must be marked as 'delegate'"), "{err}");
    }

    #[test]
    fn test_abstract_parent_checks() {
        let mut registry = registry();
        // an abstract model
        struct AbstractA;
        impl ModelDef for AbstractA {
            fn module(&self) -> &'static str {
                "x"
            }
            fn meta(&self) -> ModelMeta {
                ModelMeta::new("abs").abstract_()
            }
        }
        add_to_registry(&mut registry, Arc::new(AbstractA)).unwrap();
        // a non-abstract definition extending it is refused
        struct Concrete;
        impl ModelDef for Concrete {
            fn module(&self) -> &'static str {
                "x"
            }
            fn meta(&self) -> ModelMeta {
                let mut meta = ModelMeta::new("abs");
                meta.inherit = vec!["abs".to_string()];
                meta
            }
        }
        let err = add_to_registry(&mut registry, Arc::new(Concrete)).map(|_| ()).unwrap_err();
        assert!(err.to_string().contains("into a non-abstract model"), "{err}");
        // an abstract model cannot inherit a non-abstract one
        struct AbstractChild;
        impl ModelDef for AbstractChild {
            fn module(&self) -> &'static str {
                "x"
            }
            fn meta(&self) -> ModelMeta {
                let mut meta = ModelMeta::new("abs2").abstract_();
                meta.inherit = vec!["a".to_string()];
                meta
            }
        }
        add_to_registry(&mut registry, Arc::new(DefA)).unwrap();
        let err = add_to_registry(&mut registry, Arc::new(AbstractChild)).map(|_| ()).unwrap_err();
        assert!(err.to_string().contains("cannot inherit from non-abstract model"), "{err}");
    }

    /// The composition feeds the recordset machinery: the composed class is
    /// usable as `Records`' class (smoke test without a database).
    #[test]
    fn test_composed_class_feeds_records() {
        let mut registry = registry();
        let class = add_to_registry(&mut registry, Arc::new(DefA)).unwrap();
        let env = crate::environments::Environment::detached(Arc::new(registry));
        let recs = env.model("a").browse(vec![Id::Db(1)]);
        assert_eq!(recs.class().description(), "Model A");
        assert!(recs.class().field("name").is_some());
        assert_eq!(std::sync::Arc::as_ptr(recs.class()), std::sync::Arc::as_ptr(&class));
    }

    #[test]
    fn test_table_objects_collection() {
        let mut registry = registry();
        struct Constrained;
        impl ModelDef for Constrained {
            fn module(&self) -> &'static str {
                "x"
            }
            fn meta(&self) -> ModelMeta {
                ModelMeta::new("c")
                    .description("C")
                    .sql_constraint(SqlConstraint::new("c_name_uniq", "unique(name)", "Name must be unique"))
                    .index(TableObject::index("name_idx", "(name) WHERE active IS TRUE"))
                    .index(TableObject::unique_index("code_uniq", "(code)", ""))
            }
        }
        let class = add_to_registry(&mut registry, Arc::new(Constrained)).unwrap();
        let objects = collect_table_objects(&registry.models_meta()["c"].defs, &class);
        assert_eq!(objects.len(), 3);
        let (full_name, object) = objects.iter().next().unwrap();
        assert_eq!(full_name, "c_c_name_uniq");
        assert_eq!(object.message, "Name must be unique");
        // the `models.Index` class attributes are table objects too
        let index = &objects["c_name_idx"];
        assert_eq!(index.get_definition(), "INDEX (name) WHERE active IS TRUE");
        assert_eq!(objects["c_code_uniq"].get_definition(), "UNIQUE INDEX (code)");
    }
}
