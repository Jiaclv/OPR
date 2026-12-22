//! Port of `odoo/orm/fields_relational.py` (unit: orm-fields-2).
//!
//! Python implements the relational fields as a class hierarchy: `_Relational`
//! (many2one and x2many in common), `Many2one`, `_RelationalMulti` (x2many in
//! common), `One2many` and `Many2many`. The Rust port has no subclassing: a
//! relational field is a [`FieldDef`] whose [`FieldArgs`] carries the
//! type-specific parameters, and the methods of the Python classes are free
//! functions taking the field as first argument. The shared `_Relational`
//! behavior is implemented once and dispatched by [`FieldType`] from the
//! conversion entry points, like Python's method resolution did.
//!
//! Per-type functions keep their Python name prefixed with the class they
//! come from (`many2one_setup_nonrelated`, `many2many_setup_relation`, ...);
//! the ones the base-class dispatch calls keep the plain Python name
//! (`convert_to_cache`, `get_comodel_domain`, ...).
//!
//! Value conventions for the relational fields (Python formats, expressed
//! with `Value`):
//!
//! - many2one cache format (`id or None`, where the id may be a `NewId`):
//!   `Value::Null`, `Value::Int`, or a NewId-carrier object
//!   (`{"__new_id__": ...}`, see `NewId::to_value`);
//! - x2many cache format (Python: a tuple of ids): `Value::Array` of id
//!   values (an array, not a tuple, so that values stay JSON-friendly);
//! - many2one read format: `Value::Tuple` `(id, display_name)`;
//! - x2many read format: `Value::Array` of ids;
//! - write format: `Value::Array` of command triples (see `crate::commands`),
//!   or a plain array of ids, `false`/`null`, a `(id, name)` tuple (many2one),
//!   or a `{...}` dict creating a new record.
//!
//! A recordset cannot travel inside a `Value` (contract §13), so the record
//! format of a relational field is the ids themselves; the comodel recordset
//! is built by the recordset layer (`Records::recs`, unit orm-records).

use std::sync::Arc;

use indexmap::IndexMap;
use odoo::prelude::*;
use odoo::sql_db::BoxFuture;

use odoo_tools::misc::collections::{Collector, OrderedSet};
use odoo_tools::sql::{CursorSqlExt, SqlArg, SQL};

use crate::commands::Command;
use crate::domains::value::CondValue;
use crate::domains::Domain;
use crate::environments::Environment;
use crate::fields::{field_key, ClosureFn, DomainSpec, FieldArgs, FieldDef, FieldKey, FieldType};
use crate::identifiers::{Id, NewId};
use crate::method::{MethodCtx, Ret};
use crate::model_class::{MethodChain, ModelClass};
use crate::records::Records;
use crate::registry::Registry;
use crate::utils::check_pg_name;

#[path = "fields_relational/sql.rs"]
pub mod sql;

/// `IR_MODELS` (fields.py:38): the models whose records are only deleted by
/// module operations; `Many2one.setup_nonrelated` refuses
/// `ondelete='restrict'` towards them.
pub const IR_MODELS: &[&str] = &[
    "ir.model",
    "ir.model.data",
    "ir.model.fields",
    "ir.model.fields.selection",
    "ir.model.relation",
    "ir.model.constraint",
    "ir.module.module",
];

/// The `OnDelete` values of a many2one / many2many (fields_relational.py:27).
pub const ONDELETE_VALUES: &[&str] = &["cascade", "set null", "restrict"];

// ---------------------------------------------------------------------------
// Setup — `setup_nonrelated` / `_setup_attrs__` / `setup_inverses`
// (`fields_relational.py:83`, `:248`, `:88`).
// ---------------------------------------------------------------------------

/// `_Relational.setup_nonrelated(model)` (fields_relational.py:83): check the
/// comodel, then apply the per-type setup (the base attributes are already
/// handled by `FieldDef::setup_attrs`).
///
/// The `many2many` part needs to register the field in the registry's
/// `many2many_relations`, hence the mutable registry (Python mutates the
/// shared `model.pool`).
pub fn setup_nonrelated(field: &mut FieldDef, model: &Records, registry: &mut Registry) -> OdooResult<()> {
    // assert self.comodel_name in model.pool
    let comodel_name = field.comodel().unwrap_or_default().to_string();
    if !registry.contains(&comodel_name) {
        return Err(OdooError::internal(format!(
            "Field {} with unknown comodel_name {:?}",
            field.display_name(),
            comodel_name
        )));
    }
    match field.ty {
        FieldType::Many2one => many2one_setup_nonrelated(field, model)?,
        FieldType::One2many => one2many_setup_nonrelated(field, model)?,
        FieldType::Many2many => many2many_setup_relation(field, model, registry)?,
        _ => {}
    }
    Ok(())
}

/// The `Many2one` part of `_setup_attrs__` (fields_relational.py:248):
/// determine `self.delegate` from the model's `_inherits`.
pub fn many2one_setup_attrs(field: &mut FieldDef, class: &ModelClass) -> OdooResult<()> {
    let FieldArgs::Many2one { delegate, bypass_search_access, .. } = &mut field.args else {
        return Ok(());
    };
    if class.inherits().values().any(|field_name| field_name == &field.name) {
        *delegate = Some(true);
        // self.delegate implies self.bypass_search_access
        *bypass_search_access = Some(true);
    } else if *delegate == Some(true) {
        let comodel_name = field.comodel().unwrap_or("comodel_name");
        return Err(OdooError::internal(format!(
            "The delegate field {} must be declared in the model class e.g.\n\
             _inherits = {{\"{comodel_name}\": \"{}\"}}",
            field.display_name(),
            field.name
        )));
    }
    Ok(())
}

/// The `Many2one` part of `setup_nonrelated` (fields_relational.py:262):
/// determine `self.ondelete` and validate it.
pub fn many2one_setup_nonrelated(field: &mut FieldDef, model: &Records) -> OdooResult<()> {
    let required = field.required.unwrap_or(false);
    let comodel_name = field.comodel().unwrap_or_default().to_string();
    let FieldArgs::Many2one { ondelete, .. } = &mut field.args else { return Ok(()) };

    // 3 cases:
    // 1) The ondelete attribute is not defined, we assign it a sensible default
    // 2) The ondelete attribute is defined and its definition makes sense
    // 3) The ondelete attribute is explicitly defined as 'set null' for a
    //    required m2o, this is considered a programming error.
    if ondelete.as_deref().map(str::is_empty).unwrap_or(true) {
        let comodel_transient = model
            .env()
            .registry()
            .get_model(&comodel_name)?
            .is_transient();
        // Many2one relations from TransientModel are annoying because they can
        // block deletion due to foreign keys: default them to 'cascade'.
        *ondelete = Some(
            if model.class().is_transient() && !comodel_transient {
                if required { "cascade" } else { "set null" }
            } else if required {
                "restrict"
            } else {
                "set null"
            }
            .to_string(),
        );
    }
    if ondelete.as_deref() == Some("set null") && required {
        return Err(OdooError::internal(format!(
            "The m2o field {} of model {} is required but declares its ondelete policy \
             as being 'set null'. Only 'restrict' and 'cascade' make sense.",
            field.name,
            model.model_name(),
        )));
    }
    if ondelete.as_deref() == Some("restrict") && IR_MODELS.contains(&comodel_name.as_str()) {
        return Err(OdooError::internal(format!(
            "Field {} of model {} is defined as ondelete='restrict' while having {} as comodel, \
             the 'restrict' mode is not supported for this type of field as comodel.",
            field.name,
            model.model_name(),
            comodel_name
        )));
    }
    Ok(())
}

/// The `One2many` part of `setup_nonrelated` (fields_relational.py:936): link
/// the field to its inverse field. The `field.setup(comodel)` call of the
/// Python source is the setup machinery of unit orm-registry.
pub fn one2many_setup_nonrelated(field: &FieldDef, model: &Records) -> OdooResult<()> {
    let Some(inverse_name) = one2many_inverse_name(field) else { return Ok(()) };
    let comodel_name = field.comodel().unwrap_or_default();
    let comodel = model.env().registry().get_model(comodel_name)?;
    if comodel.field(&inverse_name).is_none() {
        return Err(OdooError::internal(format!(
            "{inverse_name:?} declared in {:?} does not exist on {comodel_name:?}.",
            field.display_name(),
        )));
    }
    // Python: field.setup(comodel) — unit orm-registry (model setup).
    Ok(())
}

/// `Many2many._setup_relation(model)` (fields_relational.py:1311): validate
/// `ondelete`, compute the implicit relation table name and columns, and
/// register the field in `registry.many2many_relations`.
pub fn many2many_setup_relation(field: &mut FieldDef, model: &Records, registry: &mut Registry) -> OdooResult<()> {
    let FieldArgs::Many2many { ondelete, .. } = &field.args else { return Ok(()) };
    // 2 cases:
    // 1) The ondelete attribute is defined and its definition makes sense
    // 2) The ondelete attribute is explicitly defined as 'set null' for a m2m,
    //    this is considered a programming error.
    // Python's class attribute default is `ondelete = 'cascade'`
    // (fields_relational.py:1289): unset means cascade here.
    let ondelete = match ondelete.as_deref() {
        None | Some("") => "cascade".to_string(),
        Some("cascade") | Some("restrict") => ondelete.clone().unwrap_or_default(),
        Some(other) => other.to_string(),
    };
    if ondelete != "cascade" && ondelete != "restrict" {
        return Err(OdooError::internal(format!(
            "The m2m field {} of model {} declares its ondelete policy as being {:?}. \
             Only 'restrict' and 'cascade' make sense.",
            field.name,
            model.model_name(),
            ondelete
        )));
    }

    let mut explicit = true;
    let model_table = model.class().table();
    let comodel_name = field.comodel().unwrap_or_default().to_string();
    if field.store.unwrap_or(true) {
        let FieldArgs::Many2many { relation, column1, column2, .. } = &mut field.args else {
            return Ok(())
        };
        // Python: `if not (self.relation and self.column1 and self.column2)`
        // — an empty string counts as unset
        if !(is_set(relation) && is_set(column1) && is_set(column2)) {
            if !is_set(relation) {
                explicit = false;
            }
            // table name is based on the stable alphabetical order of tables
            let comodel_table = registry.get_model(&comodel_name)?.table();
            if !is_set(relation) {
                let mut tables = [model_table.clone(), comodel_table.clone()];
                tables.sort();
                if tables[0] == tables[1] {
                    return Err(OdooError::internal(format!(
                        "{}: Implicit/canonical naming of many2many relationship table \
                         is not possible when source and destination models are the same",
                        field.display_name(),
                    )));
                }
                *relation = Some(format!("{}_{}_rel", tables[0], tables[1]));
            }
            if !is_set(column1) {
                *column1 = Some(format!("{model_table}_id"));
            }
            if !is_set(column2) {
                *column2 = Some(format!("{comodel_table}_id"));
            }
        }
        let relation = relation.clone().unwrap_or_default();
        // check validity of table name
        check_pg_name(&relation)?;
    } else {
        let FieldArgs::Many2many { relation, column1, column2, .. } = &mut field.args else {
            return Ok(())
        };
        *relation = None;
        *column1 = None;
        *column2 = None;
    }

    let FieldArgs::Many2many { relation, column1, column2, .. } = &field.args else {
        return Ok(())
    };
    let Some(relation) = relation.as_ref() else { return Ok(()) };
    // check whether other fields use the same schema
    let key = (relation.clone(), column1.clone().unwrap_or_default(), column2.clone().unwrap_or_default());
    for (mname, fname) in registry.many2many_relations.get(&key).cloned().unwrap_or_default() {
        let field_class = registry.get_model(&mname)?;
        let Some(other) = field_class.field(&fname) else { continue };
        // Python keeps a `_explicit` flag on the field object; the port
        // tracks the implicit ones in the registry (see
        // `Registry::many2many_implicit_fields`)
        let other_explicit =
            is_explicit_relation(other) && !registry.many2many_implicit_fields.contains(&field_key(&mname, &fname));
        let same_field = mname == model.model_name() && fname == field.name;
        let same_model_explicit = model.model_name() == mname
            && field.comodel() == other.comodel()
            && explicit
            && other_explicit;
        let different_models_auto = model.model_name() != mname
            && !(model.class().is_auto()
                && registry.get_model(&mname).map(|c| c.is_auto()).unwrap_or(false));
        if same_field || same_model_explicit || different_models_auto {
            continue;
        }
        return Err(OdooError::internal(format!(
            "Many2many fields {} and {} use the same table and columns",
            field.display_name(),
            other.display_name(),
        )));
    }
    let mine = (model.model_name().to_string(), field.name.clone());
    if !explicit {
        registry
            .many2many_implicit_fields
            .insert(field_key(&model.model_name(), &field.name));
    }
    registry.many2many_relations.entry(key).or_default().push(mine);
    Ok(())
}

/// Whether the relation schema of a many2many field was explicitly given
/// (Python `_explicit`, `true` unless `relation` was computed by
/// [`many2many_setup_relation`]).
fn is_explicit_relation(field: &FieldDef) -> bool {
    matches!(&field.args, FieldArgs::Many2many { relation, .. } if is_set(relation))
}

/// Whether the string parameter is set (Python truthiness: `None` and `''`
/// are falsy).
fn is_set(value: &Option<String>) -> bool {
    value.as_deref().is_some_and(|value| !value.is_empty())
}

/// `_Relational.setup_inverses(registry, inverses)` (fields_relational.py:88):
/// the base version populates nothing.
pub fn setup_inverses(_field: &FieldDef, _registry: &Registry, _inverses: &mut Collector<FieldKey, FieldKey>) {
    // no inverses for _Relational itself
}

/// The `One2many` part of `setup_inverses` (fields_relational.py:947).
pub fn one2many_setup_inverses(field: &FieldDef, registry: &Registry, inverses: &mut Collector<FieldKey, FieldKey>) -> OdooResult<()> {
    let Some(inverse_name) = one2many_inverse_name(field) else { return Ok(()) };
    let comodel_name = field.comodel().unwrap_or_default();
    let comodel = registry.get_model(comodel_name)?;
    if field.manual && comodel.field(&inverse_name).is_none() {
        // ignore manual fields (e.g. from Studio) that may reference a
        // non-existent inverse field in the registry to avoid crashing
        log::warn!("{}: ignoring manual field with invalid inverse name {:?}", field.display_name(), inverse_name);
        return Ok(());
    }
    let Some(invf) = comodel.field(&inverse_name) else { return Ok(()) };
    if matches!(invf.ty, FieldType::Many2one | FieldType::Many2oneReference) {
        // setting one2many fields only invalidates many2one inverses;
        // integer inverses (res_model/res_id pairs) are not supported
        inverses.add(field_key(&field.model_name, &field.name), field_key(&invf.model_name, &invf.name));
    }
    inverses.add(field_key(&invf.model_name, &invf.name), field_key(&field.model_name, &field.name));
    Ok(())
}

/// The `Many2many` part of `setup_inverses` (fields_relational.py:1366):
/// retrieve inverse fields, and link them in `field_inverses`.
pub fn many2many_setup_inverses(field: &FieldDef, registry: &Registry, inverses: &mut Collector<FieldKey, FieldKey>) -> OdooResult<()> {
    let FieldArgs::Many2many { relation: Some(relation), column1, column2, .. } = &field.args else {
        return Ok(())
    };
    // the inverse pairs use the mirrored key (column2, column1)
    let key = (relation.clone(), column2.clone().unwrap_or_default(), column1.clone().unwrap_or_default());
    for (mname, fname) in registry.many2many_relations.get(&key).cloned().unwrap_or_default() {
        let field_class = registry.get_model(&mname)?;
        let Some(other) = field_class.field(&fname) else { continue };
        inverses.add(field_key(&field.model_name, &field.name), field_key(&other.model_name, &other.name));
        inverses.add(field_key(&other.model_name, &other.name), field_key(&field.model_name, &field.name));
    }
    Ok(())
}

/// The inverse field name of a one2many (`self.inverse_name`).
pub fn one2many_inverse_name(field: &FieldDef) -> Option<String> {
    match &field.args {
        FieldArgs::One2many { inverse_name, .. } => inverse_name.clone().filter(|name| !name.is_empty()),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Domains — `get_comodel_domain` (fields_relational.py:91), the One2many
// additional domain (`:975`) and the `_related_*` properties (`:104`).
// ---------------------------------------------------------------------------

/// Call a `domain=...` closure (a `ClosureFn` has the full calling convention).
async fn call_domain_closure(recs: &Records, closure: &ClosureFn) -> OdooResult<Ret> {
    let chain = Arc::new(MethodChain::from_methods(Vec::new()));
    let mut cx = MethodCtx::new(chain, 0);
    closure(recs, &[], &Object::new(), &mut cx).await
}

/// The `domain` parameter of a relational field.
fn domain_spec_of(field: &FieldDef) -> &DomainSpec {
    match &field.args {
        FieldArgs::Many2one { domain, .. } | FieldArgs::One2many { domain, .. } | FieldArgs::Many2many { domain, .. } => domain,
        _ => &DomainSpec::None,
    }
}

/// The `context` parameter of a relational field.
pub fn context_of(field: &FieldDef) -> Option<&Object> {
    match &field.args {
        FieldArgs::Many2one { context, .. } | FieldArgs::One2many { context, .. } | FieldArgs::Many2many { context, .. } => {
            context.as_ref()
        }
        _ => None,
    }
}

/// `get_comodel_domain(model)` (fields_relational.py:91): return a domain from
/// the `domain` attribute. A falsy or string domain (the string form is only
/// meaningful client-side) gives `Domain.TRUE`.
pub async fn get_comodel_domain(field: &FieldDef, model: &Records) -> OdooResult<Domain> {
    let domain_value = match domain_spec_of(field) {
        DomainSpec::None => None,
        DomainSpec::Static(domain) => {
            // if we don't have a domain or domain=str is used only for the client-side
            if domain.is_truthy() && domain.as_str().is_none() {
                Some(domain.clone())
            } else {
                None
            }
        }
        DomainSpec::Expr(_) => None,
        DomainSpec::Callable(closure) => {
            // the callable can return either a list, Domain or a string
            match call_domain_closure(model, closure).await? {
                Ret::Value(domain) if domain.is_truthy() && domain.as_str().is_none() => Some(domain),
                _ => None,
            }
        }
    };
    match domain_value {
        Some(domain) => Domain::new(&domain),
        None => Ok(Domain::true_()),
    }
}

/// The `One2many._additional_domain(env)` (fields_relational.py:975): when the
/// inverse field is a `Many2oneReference`, restrict it to this model.
pub fn additional_domain(field: &FieldDef, env: &Environment) -> OdooResult<Domain> {
    let comodel_name = field.comodel().unwrap_or_default();
    if let Some(inverse_name) = one2many_inverse_name(field) {
        let comodel = env.registry().get_model(comodel_name)?;
        if let Some(inverse_field) = comodel.field(&inverse_name) {
            if inverse_field.ty == FieldType::Many2oneReference {
                let model_field = match &inverse_field.args {
                    FieldArgs::Many2oneReference { model_field } => model_field.clone().unwrap_or_default(),
                    _ => String::new(),
                };
                return Ok(Domain::condition(model_field, "=", Value::from(field.model_name.as_str())));
            }
        }
    }
    Ok(Domain::true_())
}

/// The `One2many` override of `get_comodel_domain` (fields_relational.py:983).
pub async fn one2many_get_comodel_domain(field: &FieldDef, model: &Records) -> OdooResult<Domain> {
    let additional = additional_domain(field, model.env())?;
    if additional.is_true() {
        return get_comodel_domain(field, model).await;
    }
    Ok(get_comodel_domain(field, model).await?.and_(additional))
}

/// `_related_domain` (fields_relational.py:104): the domain as seen by a
/// related field. String domains are expressions that are not valid for the
/// related model, so they are dropped unless the field is inherited.
pub fn related_domain_spec(field: &FieldDef) -> Option<DomainSpec> {
    let validated = |domain: &DomainSpec| match domain {
        DomainSpec::Expr(_) if !field.inherited => None,
        other => Some(other.clone()),
    };
    match domain_spec_of(field) {
        DomainSpec::Callable(_) => {
            // will be called with another model than self's: wrap the call to
            // evaluate the closure on `recs.env[self.model_name]`
            let model_name = field.model_name.clone();
            let closure = match domain_spec_of(field) {
                DomainSpec::Callable(closure) => Arc::clone(closure),
                _ => unreachable!(),
            };
            Some(DomainSpec::Callable(Arc::new(move |recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx| {
                let closure = Arc::clone(&closure);
                let model_name = model_name.clone();
                Box::pin(async move {
                    let on_model = recs.model(&model_name);
                    closure(&on_model, args, kwargs, cx).await
                })
            })))
        }
        other => validated(other),
    }
}

// ---------------------------------------------------------------------------
// Descriptions — the `_description_*` methods consumed by `fields_get`
// (unit orm-read).
// ---------------------------------------------------------------------------

/// `_description_relation` (fields_relational.py:122): the comodel name.
pub fn description_relation(field: &FieldDef) -> Option<&str> {
    field.comodel()
}

/// `_description_context` (fields_relational.py:123): the field context.
pub fn description_context(field: &FieldDef) -> Option<&Object> {
    context_of(field)
}

/// `_description_relation_field` (fields_relational.py:962): the inverse name
/// of a one2many.
pub fn description_relation_field(field: &FieldDef) -> Option<String> {
    one2many_inverse_name(field)
}

/// `_internal_description_domain_raw(env)` (fields_relational.py:161): the raw
/// domain (a list value) as `fields_get` exposes it.
pub async fn internal_description_domain_raw(field: &FieldDef, env: &Environment) -> OdooResult<Value> {
    let domain = match domain_spec_of(field) {
        DomainSpec::None => None,
        DomainSpec::Static(domain) => Some(domain.clone()),
        DomainSpec::Expr(expr) => Some(Value::from(expr.as_str())),
        DomainSpec::Callable(closure) => {
            let model = env.model(&field.model_name);
            match call_domain_closure(&model, closure).await? {
                Ret::Value(domain) => Some(domain),
                _ => None,
            }
        }
    };
    let mut domain = match domain {
        // Python: `if isinstance(domain, Domain): domain = list(domain)` —
        // then `return domain or []`; a string domain is returned as is
        // (a `Domain` AST value travels as its legacy list in the port)
        Some(domain) if domain.is_truthy() => domain,
        _ => Value::Array(Vec::new()),
    };
    if field.ty == FieldType::One2many {
        // One2many override (fields_relational.py:986): add the additional domain
        let additional = additional_domain(field, env)?;
        if !additional.is_true() {
            let legacy = additional.iter_legacy();
            let combined = format!("({}) + ({})", domain.py_repr(), Value::from_vec(legacy).py_repr());
            domain = Value::from(combined);
        }
    }
    Ok(domain)
}

/// `_description_domain(env)` (fields_relational.py:125): the client-side
/// domain, extended with the company domain when `check_company` is set.
pub async fn description_domain(field: &FieldDef, env: &Environment) -> OdooResult<Value> {
    let domain = internal_description_domain_raw(field, env).await?;
    let check_company = matches!(
        &field.args,
        FieldArgs::Many2one { check_company: Some(true), .. }
            | FieldArgs::One2many { check_company: Some(true), .. }
            | FieldArgs::Many2many { check_company: Some(true), .. }
    );
    if !check_company {
        return Ok(domain);
    }
    let mut field_to_check: Option<&str> = None;
    let cids = if field.company_dependent {
        "[allowed_company_ids[0]]".to_string()
    } else if field.model_name == "res.company" {
        // when using check_company=True on a field on 'res.company', the
        // company_id comes from the id of the current record
        "[id]".to_string()
    } else {
        let class = env.registry().get_model(&field.model_name)?;
        if class.field("company_id").is_some() {
            field_to_check = Some("company_id");
            "[company_id]".to_string()
        } else if class.field("company_ids").is_some() {
            field_to_check = Some("company_ids");
            "company_ids".to_string()
        } else {
            log::warn!(
                "Couldn't generate a company-dependent domain for field {}.{}. \
                 The model doesn't have a 'company_id' or 'company_ids' field, and isn't company-dependent either.",
                field.model_name,
                field.name
            );
            return Ok(domain);
        }
    };
    // company_domain = env[comodel]._check_company_domain(companies=unquote(cids));
    // the unquote marker of the Python source travels as the raw string here
    // (see the status file)
    let mut kwargs = Object::new();
    kwargs.insert("companies".to_string(), Value::from(cids.as_str()));
    let comodel = env.model(field.comodel().unwrap_or_default());
    let company_domain = match comodel.call("_check_company_domain", &[], &kwargs).await? {
        Ret::Value(domain) => domain,
        _ => return Err(OdooError::internal("_check_company_domain did not return a domain")),
    };
    if field_to_check.is_none() {
        return Ok(Value::from(format!("{} + {}", company_domain.py_repr(), domain.py_repr())));
    }
    let field_to_check = field_to_check.unwrap_or_default();
    let mut kwargs = Object::new();
    kwargs.insert("companies".to_string(), Value::from(""));
    let no_company_domain = match comodel.call("_check_company_domain", &[], &kwargs).await? {
        Ret::Value(domain) => domain,
        _ => return Err(OdooError::internal("_check_company_domain did not return a domain")),
    };
    Ok(Value::from(format!(
        "({field_to_check} and {company_domain} or {no_company_domain}) + ({domain})"
    )))
}

/// `_description_allow_hierachy_operators(env)` (fields_relational.py:156):
/// return if the child_of/parent_of makes sense on this field.
pub async fn description_allow_hierachy_operators(field: &FieldDef, env: &Environment) -> OdooResult<bool> {
    let comodel = env.registry().get_model(field.comodel().unwrap_or_default())?;
    Ok(comodel.field(comodel.parent_name()).is_some())
}

// ---------------------------------------------------------------------------
// Value conversions.
// ---------------------------------------------------------------------------

/// The `Value` a cached id travels in, or `null` when unset.
fn id_to_value(id: Option<Id>) -> Value {
    id.map(|id| id.to_value()).unwrap_or(null)
}

/// Read a cache id out of a `Value`: `None` for `null`/`False`/anything that
/// is not an id (Python: the `else` branch of `convert_to_cache`).
fn id_of(value: &Value) -> Option<Id> {
    if value.is_null() || matches!(value, Value::Bool(false)) {
        return None;
    }
    Id::from_value(value).ok()
}

/// `it and NewId(it)` — when the records are new, their related values are new
/// records too: a real id becomes a new id carrying it as origin.
fn align_new_id(id: Id) -> Id {
    match id {
        Id::Db(db) if db != 0 => Id::New(NewId::with_origin(db)),
        other => other,
    }
}

/// Whether the field declares `delegate=True` (Many2one).
fn is_delegate(field: &FieldDef) -> bool {
    matches!(&field.args, FieldArgs::Many2one { delegate: Some(true), .. })
}

/// Whether the field declares `bypass_search_access=True`.
pub fn bypass_search_access(field: &FieldDef) -> bool {
    matches!(
        &field.args,
        FieldArgs::Many2one { bypass_search_access: Some(true), .. }
            | FieldArgs::One2many { bypass_search_access: Some(true), .. }
            | FieldArgs::Many2many { bypass_search_access: Some(true), .. }
    )
}

/// `Many2one.convert_to_column` (fields_relational.py:323).
pub async fn convert_to_column(field: &FieldDef, value: &Value, recs: &Records, validate: bool) -> OdooResult<Value> {
    if field.ty != FieldType::Many2one {
        // one2many / many2many fields have no column; Python never writes them
        // through a column
        return Err(OdooError::internal(format!(
            "Cannot write a value of type {} in a column",
            field.ty.python_name()
        )));
    }
    // validate=True: value = self.convert_to_cache(value, record)
    let cache = if validate {
        convert_to_cache(field, value, recs, true).await?
    } else {
        value.clone()
    };
    let id = id_of(&cache);
    let id = if is_delegate(field) && !recs.is_empty() && recs.ids().iter().all(|id| !id.is_truthy()) {
        // if all records are new, then so is the parent
        id.map(align_new_id)
    } else {
        id
    };
    // `value or None`
    Ok(id_to_value(id))
}

/// `convert_to_cache` (fields_relational.py:328 for Many2one, `:626` for
/// `_RelationalMulti`).
pub async fn convert_to_cache(field: &FieldDef, value: &Value, recs: &Records, validate: bool) -> OdooResult<Value> {
    match field.ty {
        FieldType::Many2one => many2one_convert_to_cache(field, value, recs, validate).await,
        FieldType::One2many | FieldType::Many2many => multi_convert_to_cache(field, value, recs, validate).await,
        _ => Err(OdooError::internal(format!("{} is not a relational field", field.display_name()))),
    }
}

/// `Many2one.convert_to_cache` (fields_relational.py:328): the cache format is
/// `id or None`.
async fn many2one_convert_to_cache(field: &FieldDef, value: &Value, recs: &Records, validate: bool) -> OdooResult<Value> {
    let _ = validate;
    let id: Option<Id> = match value {
        // type(value) is int or type(value) is NewId
        Value::Int(0) => None,
        Value::Int(id) => Some(Id::Db(*id)),
        Value::Bool(_) | Value::Null => None,
        Value::Tuple(items) => {
            // value is either a pair (id, name), or a tuple of ids
            match items.first() {
                Some(first) => return Box::pin(many2one_convert_to_cache(field, first, recs, validate)).await,
                None => None,
            }
        }
        Value::Object(_) => match id_of(value) {
            Some(Id::New(_)) => id_of(value),
            _ => {
                // return a new record (with the given field 'id' as origin)
                let comodel = recs.model(field.comodel().unwrap_or_default());
                let obj = value.as_object().cloned().unwrap_or_default();
                let origin = match obj.get("id").filter(|id| !id.is_null()) {
                    Some(id) => Some(comodel.browse(vec![Id::from_value(id)?])),
                    None => None,
                };
                let record = comodel.new_record(obj, origin.as_ref(), None).await?;
                Some(record.id()?)
            }
        },
        _ => None,
    };
    let id = if is_delegate(field) && !recs.is_empty() && recs.ids().iter().all(|id| !id.is_truthy()) {
        // if all records are new, then so is the parent
        id.map(align_new_id)
    } else {
        id
    };
    Ok(id_to_value(id))
}

/// The plain-id elements of an x2many value (Python: the tuple branch of
/// `convert_to_cache` and the list branch of non-command values).
fn is_id_value(value: &Value) -> bool {
    matches!(value, Value::Int(_)) || NewId::from_value(value).is_some()
}

/// `_RelationalMulti.convert_to_cache` (fields_relational.py:626): the cache
/// format is a tuple of ids; command lists are resolved into it.
async fn multi_convert_to_cache(field: &FieldDef, value: &Value, recs: &Records, validate: bool) -> OdooResult<Value> {
    let _ = validate;
    // records are all new: their x2many values are new records too
    let records_all_new = !recs.is_empty() && recs.ids().iter().all(|id| !id.is_truthy());
    let map_new = |items: &[Value]| -> OdooResult<Vec<Id>> {
        let mut ids = Vec::with_capacity(items.len());
        for item in items {
            // Python: `it and NewId(it)` — a falsy id like 0 is kept as is
            let id = match item {
                Value::Int(0) => Id::Db(0),
                other => id_of(other).ok_or_else(|| {
                    OdooError::internal(format!("Wrong value for {}: {}", field.display_name(), value.py_repr()))
                })?,
            };
            ids.push(if records_all_new { align_new_id(id) } else { id });
        }
        Ok(ids)
    };

    match value {
        Value::Tuple(items) => {
            // (1, 2, 3)
            return Ok(Value::from_vec(map_new(items)?.iter().map(|id| id.to_value())));
        }
        // isinstance(value, BaseModel): a recordset value cannot travel in a
        // Value (contract §13); the port receives the ids directly.
        Value::Null | Value::Bool(false) => return Ok(Value::Array(Vec::new())),
        Value::Array(items) if !items.is_empty() && items.iter().all(is_id_value) => {
            // [1,2,3]
            return Ok(Value::from_vec(map_new(items)?.iter().map(|id| id.to_value())));
        }
        Value::Array(items) => {
            // [(COMMAND.LINK, 100, 0), ...], [] — a list/tuple of commands,
            // dicts or record ids
            if recs.len() > 1 {
                return Err(OdooError::internal(format!(
                    "Wrong value for {} with {} records: {}",
                    field.display_name(),
                    recs.len(),
                    value.py_repr()
                )));
            }
            let comodel_name = field.comodel().unwrap_or_default();
            let comodel = recs.model(comodel_name);
            // if record is new, the field's value is new records
            let browse_new = !recs.is_empty() && !recs.ids()[0].is_truthy();
            let browse_id = |raw: &Value| -> OdooResult<Id> {
                let id = Id::from_value(raw)?;
                Ok(if browse_new { align_new_id(id) } else { id })
            };
            // determine the value ids: in case of a real record or a new
            // record with origin, take its current value
            let mut ids: OrderedSet<Id> = OrderedSet::new(Vec::new());
            let has_origin = recs.ids().iter().any(|id| id.as_i64().is_some() || id.origin().is_some());
            if has_origin {
                let current = recs.get(&field.name).await?;
                for id in current.as_slice().unwrap_or_default() {
                    if let Some(id) = id_of(id) {
                        ids.add(id);
                    }
                }
            }
            // modify ids with the commands
            for command in items {
                match command {
                    Value::Tuple(parts) | Value::Array(parts) if !parts.is_empty() => {
                        let (code, id, values) = parse_command(field, parts)?;
                        match code {
                            Command::Create => {
                                let vals = values.as_object().cloned().unwrap_or_default();
                                let ref_ = command_ref(parts.get(1));
                                let line = comodel.new_record(vals, None, ref_).await?;
                                ids.add(line.id()?);
                            }
                            Command::Update => {
                                let line = browse_id(&Value::Int(id))?;
                                // don't update real records, otherwise some
                                // subsequent write() won't do the actual update
                                if line.is_new() {
                                    // Python: `line._update_cache(command[2], validate)`
                                    let record = comodel.browse(vec![line.clone()]);
                                    record.update_cache(values.as_object().cloned().unwrap_or_default(), validate).await?;
                                }
                                ids.add(line);
                            }
                            Command::Delete | Command::Unlink => {
                                ids.discard(&browse_id(&Value::Int(id))?);
                            }
                            Command::Link => {
                                ids.add(browse_id(&Value::Int(id))?);
                            }
                            Command::Clear => {
                                ids = OrderedSet::new(Vec::new());
                            }
                            Command::Set => {
                                let new_ids = values
                                    .as_slice()
                                    .unwrap_or_default()
                                    .iter()
                                    .map(|raw| browse_id(raw))
                                    .collect::<OdooResult<Vec<_>>>()?;
                                ids = OrderedSet::new(new_ids);
                            }
                        }
                    }
                    Value::Object(_) => {
                        // a dict creates a new record
                        let vals = command.as_object().cloned().unwrap_or_default();
                        let line = comodel.new_record(vals, None, None).await?;
                        ids.add(line.id()?);
                    }
                    _ => {
                        // a bare record id
                        ids.add(browse_id(command)?);
                    }
                }
            }
            // return result as a tuple (an array of ids in the port)
            return Ok(Value::from_vec(ids.iter().map(|id| id.to_value())));
        }
        _ => {
            return Err(OdooError::internal(format!(
                "Wrong value for {}: {}",
                field.display_name(),
                value.py_repr()
            )))
        }
    }
}

/// The `ref` of a `Command.create`: the second element of the command triple.
/// The Python source passes it to `NewId(ref=...)`; the port keeps truthy
/// values only (a falsy ref like `0` is dropped).
fn command_ref(raw: Option<&Value>) -> Option<String> {
    raw.filter(|value| value.is_truthy())
        .and_then(Value::as_str)
        .map(str::to_string)
        .or_else(|| raw.filter(|value| value.is_truthy()).and_then(Value::to_i64).map(|id| id.to_string()))
}

/// Parse a command triple `(code, id, values)` out of the elements of a
/// command value (`CommandValue` in Python, the numeric codes over RPC).
fn parse_command(field: &FieldDef, parts: &[Value]) -> OdooResult<(Command, i64, Value)> {
    let code = parts
        .first()
        .and_then(Value::as_i64)
        .ok_or_else(|| OdooError::internal(format!("Wrong value for {}: {}", field.display_name(), Value::from_vec(parts.to_vec()).py_repr())))?;
    let command = [Command::Create, Command::Update, Command::Delete, Command::Unlink, Command::Link, Command::Clear, Command::Set]
        .into_iter()
        .find(|command| command.code() == code)
        .ok_or_else(|| {
            OdooError::internal(format!(
                "Wrong value for {}: {}",
                field.display_name(),
                Value::from_vec(parts.to_vec()).py_repr()
            ))
        })?;
    let id = parts.get(1).and_then(Value::as_i64).unwrap_or(0);
    let values = parts.get(2).cloned().unwrap_or(Value::Int(0));
    Ok((command, id, values))
}

/// `convert_to_record` (fields_relational.py:353 for Many2one, `:693` for
/// `_RelationalMulti`).
///
/// Deviation: the record format of a relational field is the ids themselves,
/// because a recordset cannot travel inside a `Value` (contract §13). The
/// comodel recordset is built by `Records::recs` (unit orm-records); Python's
/// access/active filtering of x2many values belongs there too (see the status
/// file).
pub async fn convert_to_record(field: &FieldDef, value: &Value, recs: &Records) -> OdooResult<Value> {
    let _ = recs;
    match field.ty {
        FieldType::Many2one => Ok(id_to_value(id_of(value))),
        FieldType::One2many | FieldType::Many2many => Ok(value.clone()),
        _ => Err(OdooError::internal(format!("{} is not a relational field", field.display_name()))),
    }
}

/// `convert_to_record_multi` (fields_relational.py:359 for Many2one, `:728`
/// for `_RelationalMulti`): the ids as a recordset without duplicates — the
/// deduplicated ids here (see [`convert_to_record`]).
pub fn convert_to_record_multi(field: &FieldDef, values: &[Value], recs: &Records) -> OdooResult<Value> {
    let _ = (field, recs);
    let mut seen = std::collections::HashSet::new();
    let mut ids = Vec::new();
    for value in values {
        for id in value.as_slice().unwrap_or_default() {
            if let Some(id) = id_of(id) {
                if seen.insert(id.clone()) {
                    ids.push(id.to_value());
                }
            }
        }
    }
    Ok(Value::from_vec(ids))
}

/// `Many2one.convert_to_read` (fields_relational.py:365).
pub async fn convert_to_read(field: &FieldDef, value: &Value, recs: &Records, use_name_get: bool) -> OdooResult<Value> {
    match field.ty {
        FieldType::Many2one => {
            let id = id_of(value);
            if use_name_get {
                if let Some(Id::Db(db_id)) = id {
                    // evaluate display_name as superuser, because the
                    // visibility of a many2one field value (id and name)
                    // depends on the current record's access rights, and not
                    // the value's access rights.
                    let comodel = recs.model(field.comodel().unwrap_or_default()).browse(vec![Id::Db(db_id)]).sudo(true);
                    let display_name = match comodel.get("display_name").await {
                        Ok(display_name) => display_name,
                        Err(err) if err.exception_type() == "MissingError" => {
                            // Should not happen, unless the foreign key is missing.
                            return Ok(Value::Bool(false));
                        }
                        Err(err) => return Err(err),
                    };
                    return Ok(Value::Tuple(vec![Value::Int(db_id), display_name]));
                }
            }
            // `value.id`: the id, or False for an empty recordset
            Ok(match id {
                Some(id) if id.is_truthy() => id.to_value(),
                _ => Value::Bool(false),
            })
        }
        FieldType::One2many | FieldType::Many2many => {
            // `value.ids`: a list of database ids
            let ids = value
                .as_slice()
                .unwrap_or_default()
                .iter()
                .map(|id| {
                    id_of(id).and_then(|id| id.as_i64()).ok_or_else(|| {
                        OdooError::internal(format!("cannot read the id of {} on new records", value.py_repr()))
                    })
                })
                .collect::<OdooResult<Vec<_>>>()?;
            Ok(Value::from_vec(ids))
        }
        _ => Err(OdooError::internal(format!("{} is not a relational field", field.display_name()))),
    }
}

/// `Many2one.convert_to_write` (fields_relational.py:379).
///
/// Deviation: the Python recordset branch (`isinstance(value, BaseModel)`) has
/// no equivalent — recordsets cannot travel in a `Value`; a value that is a
/// recordset is written as its id by the caller.
pub async fn convert_to_write(field: &FieldDef, value: &Value, recs: &Records) -> OdooResult<Value> {
    match field.ty {
        FieldType::Many2one => match value {
            // type(value) is int or type(value) is NewId
            Value::Int(_) => Ok(value.clone()),
            _ if NewId::from_value(value).is_some() => Ok(value.clone()),
            Value::Bool(false) | Value::Null => Ok(Value::Bool(false)),
            Value::Tuple(items) => {
                // value is either a pair (id, name), or a tuple of ids
                Ok(items.first().cloned().unwrap_or(Value::Bool(false)))
            }
            Value::Object(_) => {
                // return the id of a new record
                let comodel = recs.model(field.comodel().unwrap_or_default());
                let obj = value.as_object().cloned().unwrap_or_default();
                let record = comodel.new_record(obj, None, None).await?;
                Ok(record.id()?.to_value())
            }
            _ => Err(OdooError::internal(format!(
                "Wrong value for {}: {}",
                field.display_name(),
                value.py_repr()
            ))),
        },
        FieldType::One2many | FieldType::Many2many => multi_convert_to_write(field, value, recs).await,
        _ => Err(OdooError::internal(format!("{} is not a relational field", field.display_name()))),
    }
}

/// `_RelationalMulti.convert_to_write` (fields_relational.py:737).
async fn multi_convert_to_write(field: &FieldDef, value: &Value, recs: &Records) -> OdooResult<Value> {
    match value {
        Value::Tuple(items) => {
            // a tuple of ids, this is the cache format: make result with new
            // and existing records (Box::pin cuts the async cycle: the record
            // conversions go through `convert_to_write` again)
            let ids = items.iter().map(Id::from_value).collect::<OdooResult<Vec<_>>>()?;
            let comodel = recs.env().model(field.comodel().unwrap_or_default()).browse(ids);
            Box::pin(multi_convert_to_write_records(field, &comodel)).await
        }
        Value::Bool(false) | Value::Null => Ok(Value::from_vec(vec![clear_command_value()])),
        Value::Array(_) => Ok(value.clone()),
        _ => Err(OdooError::internal(format!(
            "Wrong value for {}: {}",
            field.display_name(),
            value.py_repr()
        ))),
    }
}

/// The recordset branch of `_RelationalMulti.convert_to_write`
/// (fields_relational.py:742-768): a command list mixing the existing records
/// (`Command.set` of their origin ids) and the new records (`Command.create`
/// of their write-format values).
async fn multi_convert_to_write_records(field: &FieldDef, value: &Records) -> OdooResult<Value> {
    let registry = value.env().registry();
    let inverses = registry.field_inverses()?;
    let inv_names: Vec<String> = inverses
        .get(&field_key(&field.model_name, &field.name))
        .iter()
        .map(|key| key.1.clone())
        .collect();
    // the ids of the existing records (`result[0][2]`)
    let mut origin_ids: Vec<i64> = Vec::new();
    let mut result: Vec<Value> = Vec::new();
    for record in value.iter() {
        let origin = record.origin();
        if origin.is_empty() {
            // Python: `values = record._convert_to_write({name: record[name]
            // for name in record._cache if name not in inv_names})`
            let cache = record.cache()?;
            let mut vals = Object::new();
            for name in cache.iter().await? {
                if inv_names.contains(&name) {
                    continue;
                }
                vals.insert(name.clone(), cache.get(&name).await?);
            }
            let values = record.convert_to_write_values(&vals).await?;
            result.push(Value::Tuple(vec![
                Value::Int(Command::Create.code()),
                Value::Int(0),
                Value::Object(values),
            ]));
        } else {
            let origin_id = origin.ids()[0].as_i64().ok_or_else(|| {
                OdooError::internal("the origin of a record must hold a database id")
            })?;
            origin_ids.push(origin_id);
            // Python: `record != origin` — the port compares the id sets
            let not_equal = matches!(record.py_cmp(&origin)?, None | Some(std::cmp::Ordering::Greater | std::cmp::Ordering::Less));
            if not_equal {
                // Python: the diff of the cached values against the origin
                let cache = record.cache()?;
                let origin_cache = origin.cache()?;
                let mut vals = Object::new();
                for name in cache.iter().await? {
                    if inv_names.contains(&name) {
                        continue;
                    }
                    let record_value = cache.get(&name).await?;
                    let origin_value = origin_cache.get(&name).await?;
                    // Python: `get_origin(record[name]) != origin[name]` — the
                    // origin of each value is compared (a record reads as its
                    // id in the port)
                    let record_value = id_of(&record_value).map(|id| id.to_value()).unwrap_or(record_value);
                    if !record_value.py_eq(&origin_value) {
                        vals.insert(name.clone(), record_value);
                    }
                }
                let values = record.convert_to_write_values(&vals).await?;
                if !values.is_empty() {
                    result.push(Value::Tuple(vec![
                        Value::Int(Command::Update.code()),
                        Value::Int(origin_id),
                        Value::Object(values),
                    ]));
                }
            }
        }
    }
    let mut commands = vec![set_command_value(origin_ids)];
    commands.append(&mut result);
    Ok(Value::from_vec(commands))
}

/// `Command.set(ids)` as a `Value` triple.
fn set_command_value(ids: Vec<i64>) -> Value {
    Value::Tuple(vec![Value::Int(Command::Set.code()), Value::Int(0), Value::from_vec(ids)])
}

/// `Command.clear()` as a `Value` triple.
fn clear_command_value() -> Value {
    Value::Tuple(vec![Value::Int(Command::Clear.code()), Value::Int(0), Value::Int(0)])
}

/// `Many2one.convert_to_export` (fields_relational.py:393).
pub async fn convert_to_export(field: &FieldDef, value: &Value, recs: &Records) -> OdooResult<Value> {
    match field.ty {
        FieldType::Many2one => {
            // value.display_name if value else ''
            if let Some(Id::Db(db_id)) = id_of(value).filter(|id| id.is_truthy()) {
                let comodel = recs.model(field.comodel().unwrap_or_default()).browse(vec![Id::Db(db_id)]).sudo(true);
                let display_name = comodel.get("display_name").await?;
                return Ok(display_name);
            }
            Ok(Value::from(""))
        }
        FieldType::One2many | FieldType::Many2many => {
            // ','.join(value.mapped('display_name')) if value else ''
            let ids = value
                .as_slice()
                .unwrap_or_default()
                .iter()
                .map(|id| id_of(id).and_then(|id| id.as_i64()))
                .collect::<Option<Vec<_>>>();
            let Some(ids) = ids.filter(|ids| !ids.is_empty()) else {
                return Ok(Value::from(""));
            };
            let comodel = recs.model(field.comodel().unwrap_or_default()).browse(ids).sudo(true);
            let names = comodel.get("display_name").await?;
            Ok(Value::from(names.to_string()))
        }
        _ => Err(OdooError::internal(format!("{} is not a relational field", field.display_name()))),
    }
}

/// `convert_to_display_name` (fields_relational.py:396 for Many2one, `:781`
/// raises for x2many).
pub async fn convert_to_display_name(field: &FieldDef, value: &Value, recs: &Records) -> OdooResult<Value> {
    match field.ty {
        FieldType::Many2one => {
            if let Some(Id::Db(db_id)) = id_of(value).filter(|id| id.is_truthy()) {
                let comodel = recs.model(field.comodel().unwrap_or_default()).browse(vec![Id::Db(db_id)]).sudo(true);
                return comodel.get("display_name").await;
            }
            Ok(Value::Bool(false))
        }
        _ => Err(OdooError::internal("NotImplementedError")),
    }
}

// ---------------------------------------------------------------------------
// Inverses and write — `write` (fields_relational.py:399), `_update_inverse`
// (`:73`), `_remove_inverses` (`:425`) and `_update_inverses` (`:448`) of
// `Many2one`.
// ---------------------------------------------------------------------------

/// `Many2one.write(records, value)` (fields_relational.py:399).
pub async fn write(field: &FieldDef, records: &Records, value: &Value) -> OdooResult<()> {
    match field.ty {
        FieldType::Many2one => {
            // discard recomputation of self on records
            records
                .env()
                .remove_to_compute(&field_key(&field.model_name, &field.name), records)?;
            let cache_value = convert_to_cache(field, value, records, true).await?;

            if bypass_search_access(field) && !records.env().su() {
                let comodel = records.model(field.comodel().unwrap_or_default());
                let id = id_of(&cache_value).map(|id| vec![id]).unwrap_or_default();
                if let Err(err) = comodel.browse(id).call("check_access", &[Value::from("read")], &Object::new()).await {
                    if err.exception_type() == "AccessError" {
                        return Err(OdooError::access(format!(
                            "Failed to write field {}\n{err}",
                            field.display_name()
                        )));
                    }
                    return Err(err);
                }
            }
            // discard the records that are not modified (fields_relational.py:412)
            let records = records.filter_not_equal(field, records, &cache_value).await?;
            if records.is_empty() {
                return Ok(());
            }
            // remove records from the cache of one2many fields of old corecords
            remove_inverses(field, &records, &cache_value).await?;
            // update the cache of self (Python: `self._update_cache(records,
            // cache_value, dirty=True)`)
            records.env().cache().set(&records, field, cache_value.clone(), true).await?;
            // update the cache of one2many fields of new corecord
            update_inverses(field, &records, &cache_value).await
        }
        FieldType::One2many | FieldType::Many2many => {
            // discard recomputation of self on records
            records
                .env()
                .remove_to_compute(&field_key(&field.model_name, &field.name), records)?;
            write_batch(field, &[(records.clone(), value.clone())], false).await
        }
        _ => Err(OdooError::internal(format!("{} is not a relational field", field.display_name()))),
    }
}

/// `_update_inverse(records, value)` (fields_relational.py:319 for Many2one,
/// `:596` for the x2many fields): update the cached value of ``self`` for
/// ``records`` with ``value``.
pub async fn update_inverse(field: &FieldDef, records: &Records, value: &Value) -> OdooResult<()> {
    match field.ty {
        FieldType::Many2one => {
            // Python: `for record in records:
            // self._update_cache(record, self.convert_to_cache(value, record,
            // validate=False))`
            let cache = records.env().cache();
            for record in records.iter() {
                let cache_value = convert_to_cache(field, value, &record, false).await?;
                cache.set(&record, field, cache_value, false).await?;
            }
            Ok(())
        }
        _ => {
            // Python (fields_relational.py:596-606): the new record's id is
            // appended to the cached values, or patched for later when the
            // records are not in cache yet (`field_data_patches`)
            let value_id = Id::from_value(value)?;
            let Some(new_id) = Some(value_id).filter(|id| id.is_new()) else {
                return Err(OdooError::internal(
                    "Field._update_inverse can only be called with a new id",
                ));
            };
            let cache = records.env().cache();
            for record in records.iter() {
                let record_id = record.ids()[0].clone();
                if record_id.is_truthy() {
                    return Err(OdooError::internal(
                        "Field._update_inverse can only be called with new records",
                    ));
                }
                // Python: `cache_value = field_cache.get(record_id, SENTINEL)`
                let cached = match cache.get(&record, field).await {
                    Ok(value) => Some(value),
                    Err(err) if matches!(err, OdooError::CacheMiss(_)) => None,
                    Err(err) => return Err(err),
                };
                match cached {
                    Some(cached) if !cached.is_null() => {
                        // Python: `field_cache[record_id] = tuple(unique(cache_value + (new_id,)))`
                        let mut ids: Vec<Value> = cached.as_slice().unwrap_or_default().to_vec();
                        if !ids.iter().any(|id| id.py_eq(&new_id.to_value())) {
                            ids.push(new_id.to_value());
                        }
                        cache.set(&record, field, Value::from_vec(ids), false).await?;
                    }
                    _ => {
                        // Python: `field_data_patches[self][record_id].append(new_id)`
                        let mut data = records.env().transaction().lock();
                        data.field_data_patches
                            .entry(field_key(&field.model_name, &field.name))
                            .or_default()
                            .entry(record_id)
                            .or_default()
                            .push(new_id.clone());
                    }
                }
            }
            Ok(())
        }
    }
}

/// The inverse fields of ``field`` (`registry.field_inverses[self]`), resolved
/// to their composed fields.
fn inverse_fields_of(model: &Records, field: &FieldDef) -> OdooResult<Vec<FieldDef>> {
    let registry = model.env().registry();
    let inverses = registry.field_inverses()?;
    let mut result = Vec::new();
    for key in inverses.get(&field_key(&field.model_name, &field.name)) {
        let class = registry.get_model(&key.0)?;
        let invf = class
            .field(&key.1)
            .ok_or_else(|| OdooError::internal(format!("{} has no field {:?}", key.0, key.1)))?
            .clone();
        result.push(invf);
    }
    Ok(result)
}

/// `Many2one._remove_inverses(records, value)` (fields_relational.py:425):
/// remove `records` from the cached values of the inverse fields (o2m).
pub async fn remove_inverses(field: &FieldDef, records: &Records, value: &Value) -> OdooResult<()> {
    let _ = value;
    let inverse_fields = inverse_fields_of(records, field)?;
    if inverse_fields.is_empty() {
        return Ok(());
    }
    let record_ids: Vec<Id> = records.ids().to_vec();
    // align(id) returns a NewId if records are new, a real id otherwise
    let align_new = !record_ids.iter().all(Id::is_truthy);
    let cache = records.env().cache();
    // the comodel records currently cached as the field's value
    let mut corecord_ids: Vec<Id> = Vec::new();
    for record in records.iter() {
        if let Ok(cached) = cache.get(&record, field).await {
            if let Some(id) = id_of(&cached) {
                corecord_ids.push(if align_new { align_new_id(id) } else { id });
            }
        }
    }
    let corecords = records.env().model(field.comodel().unwrap_or_default()).browse(corecord_ids);

    for invf in &inverse_fields {
        for corecord in corecords.iter() {
            // Python: `ids0 = inv_cache.get(corecord.id)` — absent values are
            // skipped (a CacheMiss in the port)
            let ids0 = match cache.get(&corecord, invf).await {
                Ok(ids) => ids,
                Err(err) if matches!(err, OdooError::CacheMiss(_)) => continue,
                Err(err) => return Err(err),
            };
            let ids1: Vec<Value> = ids0
                .as_slice()
                .unwrap_or_default()
                .iter()
                .filter(|id| id_of(id).map_or(true, |id| !record_ids.contains(&id)))
                .cloned()
                .collect();
            // Python: `invf._update_cache(corecord, ids1)`
            cache.set(&corecord, invf, Value::from_vec(ids1), false).await?;
        }
    }
    Ok(())
}

/// `Many2one._update_inverses(records, value)` (fields_relational.py:448):
/// add `records` to the cached values of the inverse fields (o2m).
pub async fn update_inverses(field: &FieldDef, records: &Records, value: &Value) -> OdooResult<()> {
    if value.is_null() {
        return Ok(());
    }
    // Python: `corecord = self.convert_to_record(value, records)` — the m2o
    // value as a comodel record; the port keeps ids in the cache, so the
    // record is browsed from the value's id
    let Some(corecord_id) = id_of(value) else {
        return Ok(());
    };
    let corecord = records
        .env()
        .model(field.comodel().unwrap_or_default())
        .browse(vec![corecord_id.clone()]);
    let inverse_fields = inverse_fields_of(records, field)?;
    let cache = records.env().cache();
    for invf in &inverse_fields {
        let domain = get_comodel_domain(invf, &corecord).await?;
        let valid_records = records.filtered_domain(&domain).await?;
        if valid_records.is_empty() {
            continue;
        }
        // Python: `ids0 = invf._get_cache(corecord.env).get(corecord.id)` —
        // if the value for the corecord is not in cache, but this is a new
        // record, assign it anyway, as you won't be able to fetch it from
        // database
        let ids0 = match cache.get(&corecord, invf).await {
            Ok(ids) => Some(ids),
            Err(err) if matches!(err, OdooError::CacheMiss(_)) => None,
            Err(err) => return Err(err),
        };
        if ids0.is_some() || !corecord_id.is_truthy() {
            let mut ids1: Vec<Value> = ids0.and_then(|ids| ids.as_slice().map(<[Value]>::to_vec)).unwrap_or_default();
            let mut new_ids: Vec<Value> = valid_records.ids().iter().map(|id| id.to_value()).collect();
            ids1.append(&mut new_ids);
            // Python: `tuple(unique(...))` — deduplicate, keeping the order
            let mut unique_ids: Vec<Value> = Vec::with_capacity(ids1.len());
            for id in ids1 {
                if !unique_ids.iter().any(|seen| seen.py_eq(&id)) {
                    unique_ids.push(id);
                }
            }
            // Python: `invf._update_cache(corecord, ids1)`
            cache.set(&corecord, invf, Value::from_vec(unique_ids), false).await?;
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Reading and writing the x2many relations — `read` (`:1002` One2many,
// `:1432` Many2many), `create` (`:794`), `write_batch` (`:808`), and
/// `_parse_write_commands` (`:811`).
// ---------------------------------------------------------------------------

/// `read(records)` dispatched by type: `One2many.read` (fields_relational.py:1002)
/// and `Many2many.read` (`:1432`).
pub async fn read(field: &FieldDef, records: &Records) -> OdooResult<()> {
    match field.ty {
        FieldType::One2many => one2many_read(field, records).await,
        FieldType::Many2many => many2many_read(field, records).await,
        _ => Err(OdooError::internal(format!("{} is not an x2many field", field.display_name()))),
    }
}

/// `One2many.read(records)` (fields_relational.py:1002): retrieve the lines in
/// the comodel, and store the result in cache.
async fn one2many_read(field: &FieldDef, records: &Records) -> OdooResult<()> {
    let Some(inverse) = one2many_inverse_name(field) else {
        return Err(OdooError::internal(format!("{} has no inverse_name", field.display_name())));
    };
    let comodel = field_comodel(field, records).with_context(vals! {"active_test": false});

    // optimization: fetch the inverse and active fields with search()
    let mut domain = get_comodel_domain_full(field, records).await?;
    domain = domain.and_(Domain::condition(&inverse, "in", ids_cond_value(records.ids())));
    let mut field_names: Vec<String> = vec![inverse.clone()];
    if comodel.class().active_name().is_some() {
        // add the active field
        field_names.push("active".to_string());
    }
    if !records.env().su() {
        // add fields for security rules (fields_relational.py:1016-1019)
        let sec_domain = comodel.access_domain("read").await?;
        for condition in sec_domain.optimize(&comodel.sudo(true)).await?.iter_conditions().iter() {
            let name = condition.field_expr.clone();
            if !field_names.contains(&name) {
                field_names.push(name);
            }
        }
    }
    let field_names: Vec<&str> = field_names.iter().map(String::as_str).collect();
    // Box::pin cuts the async cycle: search_fetch fetches the missing fields,
    // which reads the x2many fields through `read` again
    let lines = Box::pin(comodel.sudo(true).search_fetch(
        &Value::from_vec(domain.iter_legacy()),
        Some(&field_names),
        0,
        None,
        None,
    ))
    .await?;

    // group lines by inverse field (without prefetching other fields);
    // Python: `get_id = (lambda rec: rec.id) if inverse_field.type == 'many2one' else int`
    let mut group: IndexMap<Id, Vec<Id>> = IndexMap::new();
    for line in lines.iter() {
        let line_id = line.ids()[0].clone();
        let value = line.get(&inverse).await?;
        let Some(key) = id_of(&value) else {
            return Err(OdooError::internal(format!(
                "cannot read the inverse {} of {} on {}",
                inverse,
                field.display_name(),
                line,
            )));
        };
        group.entry(key).or_default().push(line_id);
    }

    // store result in cache (Python: `self._insert_cache(records, values)` —
    // a setdefault that keeps the pending updates)
    let cache = records.env().cache();
    for record in records.iter() {
        let record_id = record.ids()[0].clone();
        let values = Value::from_vec(group.get(&record_id).into_iter().flatten().map(Id::to_value));
        if !cache.contains(&record, field).await? {
            cache.set(&record, field, values, false).await?;
        }
    }
    Ok(())
}

/// `Many2many.read(records)` (fields_relational.py:1432): select the pairs of
/// the relation table, and group them by record.
async fn many2many_read(field: &FieldDef, records: &Records) -> OdooResult<()> {
    let FieldArgs::Many2many { relation: Some(rel_table), column1: Some(rel_id1), column2: Some(rel_id2), .. } =
        &field.args
    else {
        return Err(OdooError::internal(format!("{} has no relation table", field.display_name())));
    };
    let comodel = field_comodel(field, records).sudo(true);
    // make the query for the lines (bypass_access set because of context
    // management in ir.attachment)
    let domain = get_comodel_domain(field, records).await?;
    let query = comodel
        ._search(&domain, 0, None, Some(&comodel.class().order()), true, true)
        .await?;
    // join with many2many relation table
    let sql_id1 = SQL::identifier_sub(rel_table, rel_id1)?;
    let sql_id2 = SQL::identifier_sub(rel_table, rel_id2)?;
    let comodel_table = comodel.class().table();
    let condition = SQL::format(
        "%s = %s",
        [
            SqlArg::Sql(sql_id2.clone()),
            SqlArg::Sql(SQL::identifier_sub(&comodel_table, "id")?),
        ],
    )?;
    query.add_join("JOIN", rel_table.to_string(), None, condition)?;
    query.add_where(SQL::format(
        "%s IN %s",
        [SqlArg::Sql(sql_id1.clone()), SqlArg::Value(Value::Tuple(records.int_ids()?.into_iter().map(Value::Int).collect()))],
    )?)?;

    // retrieve pairs (record, line) and group by record
    let rows = records.env().execute_query(&query.select(&[sql_id1, sql_id2])?).await?;
    let mut group: IndexMap<i64, Vec<i64>> = IndexMap::new();
    for row in rows {
        let id1 = row.first().and_then(Value::as_i64).unwrap_or_default();
        let id2 = row.get(1).and_then(Value::as_i64).unwrap_or_default();
        group.entry(id1).or_default().push(id2);
    }

    // store result in cache (Python: `self._insert_cache(records, values)`)
    let cache = records.env().cache();
    for record in records.iter() {
        let record_id = record.ids()[0].as_i64().unwrap_or_default();
        let values = Value::from_vec(group.get(&record_id).into_iter().flatten().map(|id| Value::Int(*id)));
        if !cache.contains(&record, field).await? {
            cache.set(&record, field, values, false).await?;
        }
    }
    Ok(())
}

/// `get_comodel_domain` dispatched for the field type (the One2many override
/// adds the additional domain).
pub async fn get_comodel_domain_full(field: &FieldDef, model: &Records) -> OdooResult<Domain> {
    match field.ty {
        FieldType::One2many => one2many_get_comodel_domain(field, model).await,
        _ => get_comodel_domain(field, model).await,
    }
}

/// `_RelationalMulti.create(record_values)` (fields_relational.py:794): write
/// the value of the field on the given records, which have just been created.
pub async fn create(field: &FieldDef, record_values: &[(Records, Value)]) -> OdooResult<()> {
    // Python: `self.write_batch(record_values, create=True)`
    // boxed: the one2many batch creates comodel lines, which comes back here
    // through `_create` → `field_create`
    Box::pin(write_batch(field, record_values, true)).await
}

/// `_RelationalMulti.write_batch(records_commands_list, create=False)`
/// (fields_relational.py:808 for One2many, `:1461` for Many2many).
pub async fn write_batch(field: &FieldDef, records_commands_list: &[(Records, Value)], create: bool) -> OdooResult<()> {
    match field.ty {
        FieldType::One2many => one2many_write_batch(field, records_commands_list, create).await,
        FieldType::Many2many => many2many_write_batch(field, records_commands_list, create).await,
        _ => Err(OdooError::internal(format!("{} is not an x2many field", field.display_name()))),
    }
}

/// The comodel of the field, with the field's context
/// (`model.env[self.comodel_name].with_context(**self.context)`).
fn field_comodel(field: &FieldDef, model: &Records) -> Records {
    match context_of(field) {
        Some(context) => model.env().model(field.comodel().unwrap_or_default()).with_context(context),
        None => model.env().model(field.comodel().unwrap_or_default()),
    }
}

/// `One2many.write_batch` (fields_relational.py:1033).
async fn one2many_write_batch(field: &FieldDef, records_commands_list: &[(Records, Value)], create: bool) -> OdooResult<()> {
    let (records, records_commands_list) = parse_write_commands(field, records_commands_list.to_vec())?;
    let Some(records) = records.filter(|records| !records.is_empty()) else {
        return Ok(());
    };
    let records_commands_list: Vec<(Records, Vec<Value>)> = records_commands_list
        .into_iter()
        .map(|(recs, value)| {
            let commands = match value {
                Value::Null | Value::Bool(false) => Vec::new(),
                other => other.as_slice().unwrap_or(&[]).to_vec(),
            };
            (recs, commands)
        })
        .collect();

    let is_real = records.ids().iter().any(Id::is_truthy);
    let model = records.browse(());
    let comodel = check_sudo_commands(&field_comodel(field, &model))?;

    // Python: `browse = comodel.browse`, or the new-id wrapping when the
    // records are new
    let browse_ids = |ids: Vec<Id>| -> Records {
        if is_real {
            comodel.browse(ids)
        } else {
            comodel.browse(ids.into_iter().map(align_new_id).collect::<Vec<_>>())
        }
    };
    let browse_raw = |raw: &Value| -> OdooResult<Records> {
        let id = Id::from_value(raw)?;
        Ok(browse_ids(vec![id]))
    };
    if !is_real {
        // make sure self is in cache (Python: `records[self.name]`)
        records.get(&field.name).await?;
    }

    // Python reads `self.inverse_name` and the comodel's inverse field only on
    // the stored branches (fields_relational.py:1053, 1128): a not-stored
    // one2many may have no inverse field on its comodel
    let inverse = one2many_inverse_name(field).unwrap_or_default().to_string();
    let inverse_field_of = || comodel.class().get_field(&inverse).cloned();
    let cache = records.env().cache();

    if field.store == Some(true) && is_real {
        let inverse_field = inverse_field_of()?;
        let mut to_create: Vec<Object> = Vec::new(); // line vals to create
        let mut to_delete: Vec<Id> = Vec::new(); // line ids to delete
        let mut to_link: IndexMap<Id, Vec<Value>> = IndexMap::new(); // {record_id: line_ids}
        let mut allow_full_delete = !create;
        let comodel_domain = get_comodel_domain(field, &model).await?.optimize_dynamic(&comodel).await?;

        // `unlink(lines)`: cascade deletes the lines, else nulls the inverse
        macro_rules! unlink_lines {
            ($lines:expr) => {{
                if inverse_field_ondelete(&inverse_field) == Some("cascade") {
                    to_delete.extend($lines.ids().iter().cloned());
                } else {
                    $lines.set(&inverse, Value::Bool(false)).await?;
                }
            }};
        }
        // `flush()`: apply the pending operations
        macro_rules! flush {
            () => {{
                let mut before: IndexMap<Id, Records> = IndexMap::new();
                if !to_link.is_empty() {
                    for record_id in to_link.keys() {
                        let record = records.browse(vec![record_id.clone()]);
                        // Python: `before = {record: record[self.name] ...}` —
                        // the current value of the field, as a recordset
                        let value = record.get(&field.name).await?;
                        let value_lines = browse_ids(value.as_slice().unwrap_or_default().iter().filter_map(id_of).collect());
                        before.insert(record_id.clone(), value_lines);
                    }
                }
                if !to_delete.is_empty() {
                    // unlink() will remove the lines from the cache
                    browse_ids(std::mem::take(&mut to_delete)).unlink().await?;
                }
                if !to_create.is_empty() {
                    // create() will add the new lines to the cache of records
                    let lines = comodel.create(std::mem::take(&mut to_create)).await?;
                    if lines.filtered_domain(&comodel_domain).await?.len() < lines.len() {
                        return Err(OdooError::internal(format!(
                            "Cannot link inaccessible records in {} ({})",
                            field.display_name(),
                            comodel_domain,
                        )));
                    }
                }
                for (record_id, line_ids) in to_link.drain(..) {
                    let lines = browse_ids(line_ids.iter().filter_map(|raw| id_of(raw)).collect());
                    let lines = lines.difference(before.get(&record_id).unwrap_or(&records.browse(())))?;
                    // linking missing lines should fail (Python: `lines.mapped(inverse)`)
                    lines.recs(&inverse).await?;
                    if lines.filtered_domain(&comodel_domain).await?.len() < lines.len() {
                        return Err(OdooError::internal(format!(
                            "Cannot link inaccessible records in {} ({})",
                            field.display_name(),
                            comodel_domain,
                        )));
                    }
                    lines.set(&inverse, Value::Int(record_id.as_i64().unwrap_or_default())).await?;
                }
            }};
        }

        for (recs, commands) in &records_commands_list {
            for command in commands {
                let (code, id, values) = parse_command_args(command)?;
                match code {
                    Command::Create => {
                        for record in recs.iter() {
                            let mut vals = values.as_object().cloned().unwrap_or_default();
                            vals.insert(inverse.clone(), record.id()?.to_value());
                            to_create.push(vals);
                        }
                        allow_full_delete = false;
                    }
                    Command::Update => {
                        // Python: `browse((command[1],)).with_prefetch(prefetch_ids).write(command[2])`
                        browse_raw(&Value::Int(id))?.write(values.as_object().cloned().unwrap_or_default()).await?;
                    }
                    Command::Delete => {
                        to_delete.push(Id::from_value(&Value::Int(id))?);
                    }
                    Command::Unlink => {
                        unlink_lines!(browse_raw(&Value::Int(id))?);
                    }
                    Command::Link => {
                        to_link.entry(recs.ids().last().cloned().unwrap_or_default()).or_default().push(Value::Int(id));
                        allow_full_delete = false;
                    }
                    Command::Clear | Command::Set => {
                        let line_ids: Vec<Value> = if code == Command::Set {
                            values.as_slice().unwrap_or_default().to_vec()
                        } else {
                            Vec::new()
                        };
                        if !allow_full_delete {
                            // do not try to delete anything in creation mode if
                            // nothing has been created before
                            if !line_ids.is_empty() {
                                // equivalent to Command.LINK
                                let entry = to_link.entry(recs.ids().last().cloned().unwrap_or_default()).or_default();
                                entry.extend(line_ids);
                                allow_full_delete = false;
                            }
                            continue;
                        }
                        flush!();
                        // assign the given lines to the last record only
                        let lines = browse_ids(line_ids.iter().filter_map(|raw| id_of(raw)).collect());
                        let domain = get_comodel_domain(field, &model)
                            .await?
                            .and_(Domain::condition(&inverse, "in", ids_cond_value(recs.ids())))
                            .and_(Domain::condition("id", "not in", ids_cond_value(lines.ids())));
                        let unlinked = comodel.search(&Value::from_vec(domain.iter_legacy()), 0, None, None).await?;
                        unlink_lines!(unlinked);
                        lines.set(&inverse, Value::Int(recs.ids().last().and_then(Id::as_i64).unwrap_or_default())).await?;
                    }
                }
            }
        }
        flush!();
    } else if field.store == Some(true) {
        // stored and new records (fields_relational.py:1124)
        let inverse_field = inverse_field_of()?;
        // make sure self's inverse is in cache
        for record in records.iter() {
            // Python: `inverse_field._update_cache(record[self.name], record.id)`
            let value = record.get(&field.name).await?;
            let line_ids: Vec<Id> = value.as_slice().unwrap_or_default().iter().filter_map(id_of).collect();
            let record_id = record.ids()[0].clone();
            for line_id in line_ids {
                let line = comodel.browse(vec![align_new_id(line_id)]);
                cache.set(&line, &inverse_field, record_id.to_value(), false).await?;
            }
        }

        for (recs, commands) in &records_commands_list {
            for command in commands {
                let (code, id, values) = parse_command_args(command)?;
                match code {
                    Command::Create => {
                        for record in recs.iter() {
                            let ref_ = command_ref(command.idx(1));
                            let line = comodel.new_record(values.as_object().cloned().unwrap_or_default(), None, ref_).await?;
                            line.set(&inverse, record.id()?.to_value()).await?;
                        }
                    }
                    Command::Update => {
                        browse_raw(&Value::Int(id))?.update(values.as_object().cloned().unwrap_or_default()).await?;
                    }
                    Command::Delete | Command::Unlink => {
                        browse_raw(&Value::Int(id))?.set(&inverse, Value::Bool(false)).await?;
                    }
                    Command::Link => {
                        let last = recs.ids().last().cloned().unwrap_or_default();
                        browse_raw(&Value::Int(id))?.set(&inverse, Value::Int(last.as_i64().unwrap_or_default())).await?;
                    }
                    Command::Clear => {
                        for record in recs.iter() {
                            cache.set(&record, field, Value::from_vec(Vec::<Value>::new()), false).await?;
                        }
                    }
                    Command::Set => {
                        // assign the given lines to the last record only
                        for record in recs.iter() {
                            cache.set(&record, field, Value::from_vec(Vec::<Value>::new()), false).await?;
                        }
                        let last_id = recs.ids().last().cloned().unwrap_or_default();
                        let last = recs.browse(vec![last_id.clone()]);
                        let lines = browse_ids(values.as_slice().unwrap_or_default().iter().filter_map(id_of).collect());
                        cache.set(&last, field, Value::from_vec(lines.ids().iter().map(Id::to_value)), false).await?;
                        cache.set(&lines, &inverse_field, last_id.to_value(), false).await?;
                    }
                }
            }
        }
    } else {
        // not stored (fields_relational.py:1153)
        for (recs, commands) in &records_commands_list {
            for command in commands {
                let (code, id, values) = parse_command_args(command)?;
                match code {
                    Command::Set => {
                        // assign the given lines to the last record only
                        for record in recs.iter() {
                            cache.set(&record, field, Value::from_vec(Vec::<Value>::new()), false).await?;
                        }
                        let lines = browse_ids(values.as_slice().unwrap_or_default().iter().filter_map(id_of).collect());
                        let last = recs.browse(vec![recs.ids().last().cloned().unwrap_or_default()]);
                        cache.set(&last, field, Value::from_vec(lines.ids().iter().map(Id::to_value)), false).await?;
                    }
                    Command::Clear => {
                        for record in recs.iter() {
                            cache.set(&record, field, Value::from_vec(Vec::<Value>::new()), false).await?;
                        }
                    }
                    Command::Link => {
                        let last = recs.browse(vec![recs.ids().last().cloned().unwrap_or_default()]);
                        link_lines(field, &last, &browse_raw(&Value::Int(id))?, &cache).await?;
                    }
                    Command::Create => {
                        for record in recs.iter() {
                            let ref_ = command_ref(command.idx(1));
                            let line = comodel.new_record(values.as_object().cloned().unwrap_or_default(), None, ref_).await?;
                            link_lines(field, &record, &line, &cache).await?;
                        }
                    }
                    Command::Update => {
                        let lines = browse_raw(&Value::Int(id))?;
                        if is_real {
                            lines.write(values.as_object().cloned().unwrap_or_default()).await?;
                        } else {
                            lines.update(values.as_object().cloned().unwrap_or_default()).await?;
                        }
                    }
                    Command::Delete | Command::Unlink => {
                        let lines = browse_raw(&Value::Int(id))?;
                        // Python: `self._update_cache(record, (record[self.name] - lines)._ids)`
                        for record in records.iter() {
                            let value = record.get(&field.name).await?;
                            let before = browse_ids(value.as_slice().unwrap_or_default().iter().filter_map(id_of).collect());
                            let after = before.difference(&lines)?;
                            cache.set(&record, field, Value::from_vec(after.ids().iter().map(Id::to_value)), false).await?;
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

/// `Many2many.write_batch` (fields_relational.py:1461): maintain the relation
/// through the comodel write/create/unlink machinery, then update the relation
/// table and the caches of the fields sharing it.
async fn many2many_write_batch(field: &FieldDef, records_commands_list: &[(Records, Value)], create: bool) -> OdooResult<()> {
    let _ = create;
    let (records, records_commands_list) = parse_write_commands(field, records_commands_list.to_vec())?;
    let Some(records) = records.filter(|records| !records.is_empty()) else {
        return Ok(());
    };
    let records_commands_list: Vec<(Records, Vec<Value>)> = records_commands_list
        .into_iter()
        .map(|(recs, value)| {
            let commands = match value {
                Value::Null | Value::Bool(false) => Vec::new(),
                other => other.as_slice().unwrap_or(&[]).to_vec(),
            };
            (recs, commands)
        })
        .collect();

    let is_real = records.ids().iter().any(Id::is_truthy);
    let model = records.browse(());
    let comodel = check_sudo_commands(&field_comodel(field, &model))?;
    let cr = model.env().cr();
    let cache = records.env().cache();

    if is_real && field.store == Some(true) {
        // shortcut the first of the two queries `record[self.name]` would
        // generate (fields_relational.py:1472-1480)
        let missing_ids = cache.get_missing_ids(&records, field).await?;
        if !missing_ids.is_empty() {
            crate::fields_relational::read(field, &records.browse(missing_ids)).await?;
        }
    }

    // determine old and new relation {x: ys}. Deviation inherited from
    // `convert_to_record` (contract §6): the port's cached values hold ALL the
    // ids (inactive records are not filtered out), so Python's
    // `old_inactive_relation` is empty by construction and
    // `inaccessible_coids` always is too.
    let relation_records = if field.store == Some(true) { records.sudo(true) } else { records.clone() };
    let mut old_relation: IndexMap<Id, OrderedSet<Id>> = IndexMap::new();
    for record in relation_records.iter() {
        let value = record.get(&field.name).await?;
        old_relation.insert(record.ids()[0].clone(), OrderedSet::new(value.as_slice().unwrap_or_default().iter().filter_map(id_of)));
    }
    let mut new_relation: IndexMap<Id, OrderedSet<Id>> =
        old_relation.iter().map(|(id, ys)| (id.clone(), ys.clone())).collect();
    let mut added_ids: OrderedSet<Id> = OrderedSet::new(Vec::new());

    macro_rules! relation_add {
        ($xs:expr, $y:expr) => {{
            added_ids.add($y.clone());
            for x in $xs.iter() {
                if let Some(ys) = new_relation.get_mut(x) {
                    ys.add($y.clone());
                }
            }
        }};
    }
    macro_rules! relation_remove {
        ($xs:expr, $y:expr) => {{
            for x in $xs.iter() {
                if let Some(ys) = new_relation.get_mut(x) {
                    ys.discard(&$y);
                }
            }
        }};
    }
    macro_rules! relation_set {
        ($xs:expr, $ys:expr) => {{
            for y in $ys.iter() {
                added_ids.add(y.clone());
            }
            for x in $xs.iter() {
                if let Some(ys) = new_relation.get_mut(x) {
                    *ys = OrderedSet::new($ys.iter().cloned());
                }
            }
        }};
    }
    macro_rules! relation_delete {
        ($ys:expr) => {{
            let ys: Vec<Id> = $ys;
            for ys1 in new_relation.values_mut() {
                for y in &ys {
                    ys1.discard(y);
                }
            }
            for ys1 in old_relation.values_mut() {
                for y in &ys {
                    ys1.discard(y);
                }
            }
        }};
    }

    for (recs, commands) in &records_commands_list {
        let mut to_create: Vec<(Vec<Id>, Object)> = Vec::new(); // line vals to create
        let mut to_delete: Vec<Id> = Vec::new(); // line ids to delete
        for command in commands {
            let (code, id, values) = parse_command_args(command)?;
            match code {
                Command::Create => {
                    if is_real {
                        to_create.push((recs.ids().to_vec(), values.as_object().cloned().unwrap_or_default()));
                    } else {
                        let ref_ = command_ref(command.idx(1));
                        let line_id = comodel.new_record(values.as_object().cloned().unwrap_or_default(), None, ref_).await?;
                        relation_add!(recs.ids(), line_id.ids()[0].clone());
                    }
                }
                Command::Update => {
                    let raw_id = Value::Int(id);
                    if is_real && id != 0 {
                        comodel.browse(vec![Id::from_value(&raw_id)?]).write(values.as_object().cloned().unwrap_or_default()).await?;
                    } else {
                        let line_id = if id != 0 { align_new_id(Id::Db(id)) } else { Id::Db(0) };
                        comodel.browse(vec![line_id]).update(values.as_object().cloned().unwrap_or_default()).await?;
                    }
                }
                Command::Delete => {
                    if is_real && id != 0 {
                        to_delete.push(Id::Db(id));
                    } else {
                        let line_id = if id != 0 { align_new_id(Id::Db(id)) } else { Id::Db(0) };
                        relation_delete!(vec![line_id]);
                    }
                }
                Command::Unlink => {
                    let line_id = if !is_real && id != 0 { align_new_id(Id::Db(id)) } else { Id::Db(id) };
                    relation_remove!(recs.ids(), line_id);
                }
                Command::Link => {
                    let line_id = if !is_real && id != 0 { align_new_id(Id::Db(id)) } else { Id::Db(id) };
                    relation_add!(recs.ids(), line_id);
                }
                Command::Clear | Command::Set => {
                    // new lines must no longer be linked to records
                    let recs_ids: OrderedSet<Id> = OrderedSet::new(recs.ids().iter().cloned());
                    to_create = to_create
                        .into_iter()
                        .map(|(ids, vals)| {
                            let mut kept_set = OrderedSet::new(ids);
                            kept_set.difference_update(recs_ids.iter().cloned());
                            (kept_set.iter().cloned().collect::<Vec<Id>>(), vals)
                        })
                        .collect();
                        let line_ids: Vec<Id> = if code == Command::Set {
                        values
                            .as_slice()
                            .unwrap_or_default()
                            .iter()
                            .filter(|raw| !raw.is_null() && **raw != Value::Bool(false))
                            .filter_map(id_of)
                            .map(|id| if !is_real { align_new_id(id) } else { id })
                            .collect()
                    } else {
                        Vec::new()
                    };
                    relation_set!(recs.ids(), line_ids);
                }
            }
        }

        if !to_create.is_empty() {
            // create lines in batch, and link them
            let vals_list: Vec<Object> = to_create.iter().map(|(_ids, vals)| vals.clone()).collect();
            let lines = comodel.create(vals_list).await?;
            for (line, (ids, _vals)) in lines.iter().zip(to_create.iter()) {
                relation_add!(ids, line.ids()[0].clone());
            }
        }
        if !to_delete.is_empty() {
            // delete lines in batch
            comodel.browse(to_delete.clone()).unlink().await?;
            relation_delete!(to_delete);
        }
    }

    // check comodel access of added records
    let lines = comodel.browse(added_ids.iter().cloned().collect::<Vec<_>>());
    if !model.env().su() {
        if let Err(err) = lines.call("check_access", &[Value::from("read")], &Object::new()).await {
            if err.exception_type() == "AccessError" {
                return Err(OdooError::access(format!(
                    "Failed to write field {}\n{err}",
                    field.display_name()
                )));
            }
            return Err(err);
        }
    }
    if is_real {
        let comodel_domain = get_comodel_domain(field, &model).await?;
        if lines.filtered_domain(&comodel_domain).await?.len() < lines.len() {
            return Err(OdooError::internal(format!(
                "Cannot link inaccessible records in {} ({})",
                field.display_name(),
                comodel_domain,
            )));
        }
    }

    if new_relation == old_relation {
        return Ok(());
    }

    // update the cache of self
    for record in records.iter() {
        let record_id = record.ids()[0].clone();
        let new_ids = new_relation.get(&record_id).cloned().unwrap_or_default();
        // Python adds `old_inactive_relation[record.id]` — empty in the port
        // (the cached values are not active-filtered, see above)
        cache.set(&record, field, Value::from_vec(new_ids.iter().map(Id::to_value)), false).await?;
    }

    // determine pairs to add and to remove in the relation
    let mut add_pairs: Vec<(Id, Id)> = Vec::new();
    let mut remove_pairs: Vec<(Id, Id)> = Vec::new();
    for (x, ys) in &new_relation {
        if let Some(old) = old_relation.get(x) {
            for y in ys.iter() {
                if !old.contains(y) {
                    add_pairs.push((x.clone(), y.clone()));
                }
            }
        }
    }
    for (x, ys) in &old_relation {
        if let Some(new) = new_relation.get(x) {
            for y in ys.iter() {
                if !new.contains(y) {
                    remove_pairs.push((x.clone(), y.clone()));
                }
            }
        }
    }

    if is_real && field.store == Some(true) {
        let FieldArgs::Many2many { relation: Some(rel_table), column1: Some(rel_id1), column2: Some(rel_id2), .. } =
            &field.args
        else {
            return Err(OdooError::internal(format!("{} has no relation table", field.display_name())));
        };
        if !add_pairs.is_empty() {
            let sql = SQL::format(
                "INSERT INTO %s (%s, %s) SELECT * FROM UNNEST(%s, %s) ON CONFLICT DO NOTHING",
                [
                    SqlArg::Sql(SQL::identifier(rel_table)?),
                    SqlArg::Sql(SQL::identifier(rel_id1)?),
                    SqlArg::Sql(SQL::identifier(rel_id2)?),
                    SqlArg::Value(Value::from_vec(add_pairs.iter().map(|(x, _y)| x.to_value()))),
                    SqlArg::Value(Value::from_vec(add_pairs.iter().map(|(_x, y)| y.to_value()))),
                ],
            )?;
            cr.execute_sql(&sql).await?;
        }
        if !remove_pairs.is_empty() {
            let sql = SQL::format(
                "DELETE FROM %s WHERE (%s, %s) IN (SELECT * FROM UNNEST(%s, %s))",
                [
                    SqlArg::Sql(SQL::identifier(rel_table)?),
                    SqlArg::Sql(SQL::identifier(rel_id1)?),
                    SqlArg::Sql(SQL::identifier(rel_id2)?),
                    SqlArg::Value(Value::from_vec(remove_pairs.iter().map(|(x, _y)| x.to_value()))),
                    SqlArg::Value(Value::from_vec(remove_pairs.iter().map(|(_x, y)| y.to_value()))),
                ],
            )?;
            cr.execute_sql(&sql).await?;
        }
    }

    update_relation_dependents(field, &model, &comodel, &records, &add_pairs, &remove_pairs).await
}

/// The tail of `Many2many.write_batch` (fields_relational.py:1636-1706):
/// update the cache of the other fields using the same relation (the sibling
/// m2m fields and the inverse o2m/m2o fields), then trigger `modified` on the
/// impacted records.
async fn update_relation_dependents(
    field: &FieldDef,
    model: &Records,
    comodel: &Records,
    records: &Records,
    add_pairs: &[(Id, Id)],
    remove_pairs: &[(Id, Id)],
) -> OdooResult<()> {
    let registry = model.env().registry().clone();
    let FieldArgs::Many2many { relation: Some(rel_table), column1: Some(rel_id1), column2: Some(rel_id2), .. } =
        &field.args
    else {
        return Ok(());
    };
    // modified {model_name: (ids, field_names)}
    let mut modified: IndexMap<String, (OrderedSet<Id>, Vec<String>)> = IndexMap::new();

    // the sibling fields using the same relation
    let key = (rel_table.clone(), rel_id1.clone(), rel_id2.clone());
    let mut sibling_fields: Vec<FieldDef> = Vec::new();
    for (model_name, field_name) in registry.many2many_relations.get(&key).map(Vec::as_slice).unwrap_or(&[]) {
        let sibling = registry.get_model(model_name)?.get_field(field_name)?.clone();
        if sibling.model_name == field.model_name && sibling.name == field.name {
            continue;
        }
        sibling_fields.push(sibling);
    }
    if !sibling_fields.is_empty() {
        // group coids to add/remove by id
        let mut more: IndexMap<Id, OrderedSet<Id>> = IndexMap::new();
        let mut less: IndexMap<Id, OrderedSet<Id>> = IndexMap::new();
        for (x, y) in add_pairs {
            more.entry(y.clone()).or_default().add(x.clone());
        }
        for (x, y) in remove_pairs {
            less.entry(y.clone()).or_default().add(x.clone());
        }
        let mut ids: OrderedSet<Id> = OrderedSet::new(Vec::new());
        for id in more.keys().chain(less.keys()) {
            ids.add(id.clone());
        }
        let cache = model.env().cache();
        for sibling in &sibling_fields {
            let entry = modified.entry(sibling.model_name.clone()).or_default();
            for id in ids.iter() {
                entry.0.add(id.clone());
            }
            entry.1.push(sibling.name.clone());
            if sibling.model_name != field.model_name || sibling.comodel() != field.comodel() {
                // this may happen when the relation is reused with an SQL view
                let spec: crate::environments::InvalidateSpec =
                    vec![(field_key(&sibling.model_name, &sibling.name), Some(ids.iter().cloned().collect()))];
                model.env().cache().invalidate(Some(spec)).await?;
                continue;
            }
            let domain = get_comodel_domain(sibling, model).await?.optimize_dynamic(comodel).await?;
            for id in ids.iter() {
                let record = model.browse(vec![id.clone()]);
                if !cache.contains(&record, sibling).await? {
                    continue;
                }
                let value = OrderedSet::new(
                    cache.get(&record, sibling).await?.as_slice().unwrap_or_default().iter().filter_map(id_of),
                );
                let mut value = value;
                if let Some(ys) = more.get(id) {
                    let browsed = comodel.browse(ys.iter().cloned().collect::<Vec<_>>());
                    for id in browsed.filtered_domain(&domain).await?.ids() {
                        value.add(id.clone());
                    }
                }
                if let Some(ys) = less.get(id) {
                    for y in ys.iter() {
                        value.discard(y);
                    }
                }
                cache.set(&record, sibling, Value::from_vec(value.iter().map(Id::to_value)), false).await?;
            }
        }
    }

    // the inverse fields of self
    let inverse_keys = registry.field_inverses()?.get(&field_key(&field.model_name, &field.name)).to_vec();
    if !inverse_keys.is_empty() {
        // group ids to add/remove by coid
        let mut more: IndexMap<Id, OrderedSet<Id>> = IndexMap::new();
        let mut less: IndexMap<Id, OrderedSet<Id>> = IndexMap::new();
        for (x, y) in add_pairs {
            more.entry(x.clone()).or_default().add(y.clone());
        }
        for (x, y) in remove_pairs {
            less.entry(x.clone()).or_default().add(y.clone());
        }
        let mut ids: OrderedSet<Id> = OrderedSet::new(Vec::new());
        for id in more.keys().chain(less.keys()) {
            ids.add(id.clone());
        }
        let cache = comodel.env().cache();
        for key in &inverse_keys {
            let inverse = registry.get_model(&key.0)?.get_field(&key.1)?.clone();
            let entry = modified.entry(inverse.model_name.clone()).or_default();
            for id in ids.iter() {
                entry.0.add(id.clone());
            }
            entry.1.push(inverse.name.clone());
            if inverse.model_name != field.comodel().unwrap_or_default() || inverse.comodel() != Some(field.model_name.as_str()) {
                // this may happen when the relation is reused with an SQL view
                let spec: crate::environments::InvalidateSpec =
                    vec![(field_key(&inverse.model_name, &inverse.name), Some(ids.iter().cloned().collect()))];
                comodel.env().cache().invalidate(Some(spec)).await?;
                continue;
            }
            let domain = get_comodel_domain(&inverse, comodel).await?.optimize_dynamic(model).await?;
            let valid_ids: OrderedSet<Id> = OrderedSet::new(records.filtered_domain(&domain).await?.ids().iter().cloned());
            if valid_ids.is_empty() {
                continue;
            }
            for coid in ids.iter() {
                let corecord = comodel.browse(vec![coid.clone()]);
                if !cache.contains(&corecord, &inverse).await? {
                    continue;
                }
                let value = OrderedSet::new(
                    cache.get(&corecord, &inverse).await?.as_slice().unwrap_or_default().iter().filter_map(id_of),
                );
                let mut value = value;
                if let Some(xs) = more.get(coid) {
                    for x in xs.iter() {
                        if valid_ids.contains(x) {
                            value.add(x.clone());
                        }
                    }
                }
                if let Some(xs) = less.get(coid) {
                    for x in xs.iter() {
                        value.discard(x);
                    }
                }
                cache.set(&corecord, &inverse, Value::from_vec(value.iter().map(Id::to_value)), false).await?;
            }
        }
    }

    // trigger the recomputation of fields that depend on the inverse fields of
    // self on the modified corecords and on sibling fields
    for (model_name, (ids, field_names)) in modified {
        let fnames: Vec<&str> = field_names.iter().map(String::as_str).collect();
        model.env().model(&model_name).browse(ids.iter().cloned().collect::<Vec<_>>()).modified(&fnames, false, false).await?;
    }
    Ok(())
}

/// `link(record, lines)` of the non-stored branch (fields_relational.py:1154):
/// the cached ids of ``record`` extended with the ids of ``lines``.
async fn link_lines(field: &FieldDef, record: &Records, lines: &Records, cache: &crate::environments::cache::Cache) -> OdooResult<()> {
    let value = record.get(&field.name).await?;
    let mut ids: Vec<Value> = value.as_slice().unwrap_or_default().to_vec();
    for id in lines.ids() {
        let value = id.to_value();
        if !ids.iter().any(|seen| seen.py_eq(&value)) {
            ids.push(value);
        }
    }
    cache.set(record, field, Value::from_vec(ids), false).await
}

/// The `ondelete` of a `Many2one` field (the inverse of an o2m).
fn inverse_field_ondelete(field: &FieldDef) -> Option<&str> {
    match &field.args {
        FieldArgs::Many2one { ondelete, .. } => ondelete.as_deref().filter(|ondelete| !ondelete.is_empty()),
        _ => None,
    }
}

/// The ids of a recordset as a condition value (`'in'` domain values).
fn ids_cond_value(ids: &[Id]) -> CondValue {
    CondValue::Set(crate::domains::value::OrderedSet::new(ids.iter().map(Id::to_value)))
}

/// `(code, id, values)` out of a command triple (the elements of
/// `parse_command`, on already-normalized commands).
fn parse_command_args(command: &Value) -> OdooResult<(Command, i64, Value)> {
    let parts = command.as_slice().unwrap_or_default();
    let code = parts.first().and_then(Value::as_i64).unwrap_or_default();
    let id = parts.get(1).and_then(Value::as_i64).unwrap_or_default();
    let values = parts.get(2).cloned().unwrap_or(Value::Bool(false));
    let command = [Command::Create, Command::Update, Command::Delete, Command::Unlink, Command::Link, Command::Clear, Command::Set]
        .into_iter()
        .find(|command| command.code() == code)
        .ok_or_else(|| OdooError::internal(format!("Wrong command code {code}")))?;
    Ok((command, id, values))
}

/// `_RelationalMulti._parse_write_commands` (fields_relational.py:811): mutate
/// the command list to make sure we only have command values.
pub fn parse_write_commands(field: &FieldDef, records_commands_list: Vec<(Records, Value)>) -> OdooResult<(Option<Records>, Vec<(Records, Value)>)> {
    if records_commands_list.is_empty() {
        return Ok((None, records_commands_list));
    }
    let mut records_commands_list = records_commands_list;
    for index in 0..records_commands_list.len() {
        let value = records_commands_list[index].1.clone();
        let new_value = match value {
            Value::Tuple(_) => {
                // a tuple of ids
                let ids = value.as_slice().unwrap_or_default().iter().map(|id| id_of(id).and_then(|id| id.as_i64()));
                let Some(ids) = ids.collect::<Option<Vec<_>>>() else {
                    return Err(OdooError::internal(format!("Wrong value for {}: {}", field.display_name(), value.py_repr())));
                };
                Value::from_vec(vec![set_command_value(ids)])
            }
            Value::Bool(false) | Value::Null => Value::from_vec(vec![clear_command_value()]),
            Value::Array(ref items) if !items.is_empty() && items.iter().all(is_id_value) => {
                let ids = items.iter().map(|id| id_of(id).and_then(|id| id.as_i64())).collect::<Option<Vec<_>>>();
                let Some(ids) = ids else {
                    return Err(OdooError::internal(format!("Wrong value for {}: {}", field.display_name(), value.py_repr())));
                };
                Value::from_vec(vec![set_command_value(ids)])
            }
            Value::Array(_) => value.clone(),
            _ => {
                return Err(OdooError::internal(format!(
                    "Wrong value for {}: {}",
                    field.display_name(),
                    value.py_repr()
                )))
            }
        };
        records_commands_list[index].1 = new_value;
    }
    let records = if records_commands_list.len() == 1 {
        Some(records_commands_list[0].0.clone())
    } else {
        let model = records_commands_list[0].0.browse(());
        let mut ids = Vec::new();
        for (recs, _commands) in &records_commands_list {
            for id in recs.ids() {
                if !ids.contains(id) {
                    ids.push(id.clone());
                }
            }
        }
        Some(model.browse(ids))
    };
    // assert all(records._ids) or not any(records._ids)
    let all_real = records.as_ref().map(|records| records.ids().iter().all(|id| id.is_truthy()));
    let all_new = records.as_ref().map(|records| records.ids().iter().all(|id| !id.is_truthy()));
    if !matches!((all_real, all_new), (Some(true), _) | (_, Some(true))) {
        return Err(OdooError::internal(format!(
            "{records_commands_list:?} contains a mix of real and new records. It is not supported."
        )));
    }
    Ok((records, records_commands_list))
}

/// `_check_sudo_commands(comodel)` (fields_relational.py:835): if the model
/// doesn't accept sudo commands (`_allow_sudo_commands`, models.py:499),
/// disable sudo and reset the transaction origin user.
pub fn check_sudo_commands(comodel: &Records) -> OdooResult<Records> {
    if !comodel.class().allow_sudo_commands() {
        // Python: `comodel.sudo(False).with_user(comodel.env.transaction.default_env.uid)`
        let uid = comodel
            .env()
            .transaction()
            .lock()
            .default_env
            .as_ref()
            .and_then(std::sync::Weak::upgrade)
            .map(crate::environments::Environment)
            .map(|env| env.uid())
            .unwrap_or_else(|| comodel.env().uid());
        return Ok(comodel.sudo(false).with_user(uid));
    }
    Ok(comodel.clone())
}

// ---------------------------------------------------------------------------
// Schema — `update_db` (fields_relational.py:293 for Many2one, `:964` for
// One2many, `:1374` for Many2many).
// ---------------------------------------------------------------------------

/// `update_db(model, columns)` dispatched by type.
pub async fn update_db(field: &FieldDef, model: &Records, columns: &Object) -> OdooResult<bool> {
    match field.ty {
        FieldType::Many2one => many2one_update_db(field, model, columns).await,
        FieldType::One2many => one2many_update_db(field, model),
        FieldType::Many2many => many2many_update_db(field, model).await,
        _ => Err(OdooError::internal(format!("{} is not a relational field", field.display_name()))),
    }
}

/// `Many2one.update_db` (fields_relational.py:293).
pub async fn many2one_update_db(field: &FieldDef, model: &Records, columns: &Object) -> OdooResult<bool> {
    let comodel = model.env().registry().get_model(field.comodel().unwrap_or_default())?;
    if !model.class().is_transient() && comodel.is_transient() {
        return Err(OdooError::internal(format!(
            "Many2one {} from Model to TransientModel is forbidden",
            field.display_name()
        )));
    }
    // Python: `super().update_db(model, columns)` — the column, then the
    // `update_db_column` override (fields_relational.py:299) posts the foreign
    // key creation, and the base tail handles the values and the NOT NULL
    let column = columns.get(&field.name).cloned();
    let changed = field.update_db_column_generic(model, column.as_ref()).await?;
    // Python: `model.pool.post_init(self.update_db_foreign_key, model, column)`.
    // `self._module` is not carried by `FieldDef`; the empty module name is
    // the port's stand-in (the foreign key bookkeeping only logs it).
    let module = String::new();
    let env = model.env().clone();
    let model_name = model.model_name().to_string();
    let field_name = field.name.clone();
    model.env().registry().post_init(Arc::new(move || {
        let env = env.clone();
        let model_name = model_name.clone();
        let field_name = field_name.clone();
        let module = module.clone();
        Box::pin(async move {
            let model = env.model(&model_name);
            let field = model.class().get_field(&field_name)?.clone();
            // Python: `update_db_foreign_key(self, model, column)`
            if field.company_dependent {
                return Ok(());
            }
            let comodel = model.env().model(field.comodel().unwrap_or_default());
            // foreign keys do not work on views, and users can define custom
            // models on sql views
            if !crate::registry_init::_is_an_ordinary_table(&model).await?
                || !crate::registry_init::_is_an_ordinary_table(&comodel).await?
            {
                return Ok(());
            }
            // ir_actions is inherited, so foreign key doesn't work on it
            let comodel_class = comodel.class();
            if !comodel_class.is_auto() || comodel_class.table() == "ir_actions" {
                return Ok(());
            }
            // create/update the foreign key, and reflect it in
            // 'ir.model.constraint'
            let ondelete =
                inverse_field_ondelete(&field).unwrap_or("set null").to_string();
            model.env().registry().add_foreign_key(
                &model.class().table(),
                &field.name,
                &comodel_class.table(),
                "id",
                &ondelete,
                model.model_name(),
                &module,
                false,
            );
            Ok(())
        }) as BoxFuture<'static, OdooResult<()>>
    }));
    field.update_db_null_handling(model, column.as_ref(), changed).await
}

/// `One2many.update_db` (fields_relational.py:964).
pub fn one2many_update_db(field: &FieldDef, model: &Records) -> OdooResult<bool> {
    let comodel_name = field.comodel().unwrap_or_default();
    if model.env().registry().contains(comodel_name) {
        let comodel = model.env().registry().get_model(comodel_name)?;
        if let Some(inverse_name) = one2many_inverse_name(field) {
            if comodel.field(&inverse_name).is_none() {
                return Err(OdooError::user(format!(
                    "No inverse field \"{inverse_name}\" found for \"{comodel_name}\""
                )));
            }
        }
    }
    // Python: assert not self.init_storage — the port has no init_storage
    Ok(false)
}

/// `Many2many.update_db` (fields_relational.py:1374): create the relation
/// table when missing.
pub async fn many2many_update_db(field: &FieldDef, model: &Records) -> OdooResult<bool> {
    let FieldArgs::Many2many { relation: Some(relation), column1: Some(column1), column2: Some(column2), .. } = &field.args
    else {
        return Err(OdooError::internal(format!(
            "Many2many {} has no relation table (setup_nonrelated was not applied)",
            field.display_name()
        )));
    };
    let cr = model.env().cr();
    // Python: `if not self.manual: model.pool.post_init(
    // model.env['ir.model.relation']._reflect_relation, model, self.relation,
    // self._module)` — `ir.model.relation` is a base-addon model and the
    // `_reflect_relation` argument is a recordset, which cannot travel through
    // the calling convention; the reflection waits for the base addon
    // integration.
    if !field.manual {
        todo!("TODO(port): fields_relational.py:1380 uses ir.model.relation._reflect_relation (base addon ir.model; the model argument cannot travel in a Value)")
    }
    let comodel = field_comodel(field, model);
    if !odoo_tools::sql::table_exists(&cr, relation).await? {
        let comment = format!("RELATION BETWEEN {} AND {}", model.class().table(), comodel.class().table());
        let sql = SQL::format(
            r#" CREATE TABLE %s (%s INTEGER NOT NULL,
                                      %s INTEGER NOT NULL,
                                      PRIMARY KEY(%s, %s));
                COMMENT ON TABLE %s IS %s;
                CREATE INDEX ON %s (%s, %s); "#,
            [
                SqlArg::Sql(SQL::identifier(relation)?),
                SqlArg::Sql(SQL::identifier(column1)?),
                SqlArg::Sql(SQL::identifier(column2)?),
                SqlArg::Sql(SQL::identifier(column1)?),
                SqlArg::Sql(SQL::identifier(column2)?),
                SqlArg::Sql(SQL::identifier(relation)?),
                SqlArg::Value(Value::from(comment)),
                SqlArg::Sql(SQL::identifier(relation)?),
                SqlArg::Sql(SQL::identifier(column2)?),
                SqlArg::Sql(SQL::identifier(column1)?),
            ],
        )?;
        cr.execute_sql(&sql).await?;
        log::debug!(
            "Create table {:?}: m2m relation between {:?} and {:?}",
            relation,
            model.class().table(),
            comodel.class().table()
        );
        model.env().registry().post_init(post_init_foreign_keys(field.clone(), model.clone()));
    }
    // Python posts `update_db_foreign_keys` unconditionally at the end
    model.env().registry().post_init(post_init_foreign_keys(field.clone(), model.clone()));
    Ok(false)
}

/// `Many2many.update_db_foreign_keys` (fields_relational.py:1418) as a
/// post-init closure: add the foreign keys corresponding to the relation
/// table.
fn post_init_foreign_keys(field: FieldDef, model: Records) -> crate::registry_init::PostInitFn {
    Arc::new(move || {
        let field = field.clone();
        let model = model.clone();
        Box::pin(async move {
            // Python: `update_db_foreign_keys(self, model)`
            let FieldArgs::Many2many { relation: Some(relation), column1: Some(column1), column2: Some(column2), .. } =
                &field.args
            else {
                return Ok(());
            };
            let comodel = model.env().model(field.comodel().unwrap_or_default());
            if crate::registry_init::_is_an_ordinary_table(&model).await? {
                model.env().registry().add_foreign_key(
                    relation,
                    column1,
                    &model.class().table(),
                    "id",
                    "cascade",
                    model.model_name(),
                    "",
                    false,
                );
            }
            if crate::registry_init::_is_an_ordinary_table(&comodel).await? {
                let ondelete = match &field.args {
                    FieldArgs::Many2many { ondelete: Some(ondelete), .. } => ondelete.as_str(),
                    _ => "set null",
                };
                model.env().registry().add_foreign_key(
                    relation,
                    column2,
                    &comodel.class().table(),
                    "id",
                    ondelete,
                    model.model_name(),
                    "",
                    false,
                );
            }
            Ok(())
        }) as BoxFuture<'static, OdooResult<()>>
    })
}

#[cfg(test)]
#[path = "fields_relational/tests.rs"]
mod tests;
