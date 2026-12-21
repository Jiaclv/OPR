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

use odoo::prelude::*;

use odoo_tools::misc::collections::{Collector, OrderedSet};

use crate::commands::Command;
use crate::domains::Domain;
use crate::environments::Environment;
use crate::fields::{field_key, ClosureFn, DomainSpec, FieldArgs, FieldDef, FieldKey, FieldType};
use crate::identifiers::{Id, NewId};
use crate::method::{MethodCtx, Ret};
use crate::model_class::{MethodChain, ModelClass};
use crate::records::{ContextReplace, Records};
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
                                    let _ = values;
                                    todo!("TODO(port): fields_relational.py:674 uses Field._update_cache (unit orm-records)");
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
        FieldType::One2many | FieldType::Many2many => multi_convert_to_write(field, value),
        _ => Err(OdooError::internal(format!("{} is not a relational field", field.display_name()))),
    }
}

/// `_RelationalMulti.convert_to_write` (fields_relational.py:737).
fn multi_convert_to_write(field: &FieldDef, value: &Value) -> OdooResult<Value> {
    match value {
        Value::Tuple(items) => {
            // a tuple of ids, this is the cache format: make result with new
            // and existing records. Real records give `[Command.set(ids)]`;
            // new records need the recordset machinery of the Python source.
            let ids = items
                .iter()
                .map(|id| id_of(id).and_then(|id| id.as_i64()))
                .collect::<Option<Vec<_>>>();
            match ids {
                Some(ids) => Ok(Value::from_vec(vec![set_command_value(ids)])),
                None => todo!("TODO(port): fields_relational.py:742 convert_to_write of new records uses record._convert_to_write (unit orm-records)"),
            }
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
            let _ = cache_value;
            todo!("TODO(port): fields_relational.py:412 uses Field._filter_not_equal/_remove_inverses/_update_cache/_update_inverses (unit orm-records)")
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

/// `_Relational._update_inverse(records, value)` (fields_relational.py:73):
/// update the cached value of the field for `records` with `value`.
pub async fn update_inverse(field: &FieldDef, records: &Records, value: &Value) -> OdooResult<()> {
    let _ = (field, records, value);
    todo!("TODO(port): fields_relational.py:73 uses Field._update_cache/convert_to_cache on the record cache (unit orm-records)")
}

/// `Many2one._remove_inverses(records, value)` (fields_relational.py:425):
/// remove `records` from the cached values of the inverse fields (o2m).
pub async fn remove_inverses(field: &FieldDef, records: &Records, value: &Value) -> OdooResult<()> {
    let _ = (field, records, value);
    todo!("TODO(port): fields_relational.py:425 uses registry.field_inverses and the field cache (units orm-registry/orm-records)")
}

/// `Many2one._update_inverses(records, value)` (fields_relational.py:448):
/// add `records` to the cached values of the inverse fields (o2m).
pub async fn update_inverses(field: &FieldDef, records: &Records, value: &Value) -> OdooResult<()> {
    let _ = (field, records, value);
    todo!("TODO(port): fields_relational.py:448 uses registry.field_inverses, filtered_domain and the field cache (units orm-records/orm-access)")
}

// ---------------------------------------------------------------------------
// Reading and writing the x2many relations — `read` (`:1002` One2many,
// `:1432` Many2many), `create` (`:794`), `write_batch` (`:808`), and
/// `_parse_write_commands` (`:811`).
// ---------------------------------------------------------------------------

/// `One2many.read(records)` (fields_relational.py:1002): retrieve the lines in
/// the comodel, and store the result in cache.
pub async fn read(field: &FieldDef, records: &Records) -> OdooResult<()> {
    let Some(inverse) = one2many_inverse_name(field) else {
        return Err(OdooError::internal(format!("{} has no inverse_name", field.display_name())));
    };
    let mut context = vals! {"active_test": false};
    if let Some(field_context) = context_of(field) {
        for (key, value) in field_context {
            context.insert(key.clone(), value.clone());
        }
    }
    let _comodel = records.model(field.comodel().unwrap_or_default()).with_context(ContextReplace(context));

    // optimization: fetch the inverse and active fields with search()
    let domain = get_comodel_domain_full(field, records).await?;
    let _ = domain;
    let mut field_names = vec![inverse];
    let comodel_class = records.env().registry().get_model(field.comodel().unwrap_or_default())?;
    if comodel_class.field("active").is_some() {
        // add the active field
        field_names.push("active".to_string());
    }
    let _ = field_names;
    todo!("TODO(port): fields_relational.py:1020 uses Records::search_fetch and the field cache (units orm-search/orm-records)")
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
    let _ = (field, record_values);
    todo!("TODO(port): fields_relational.py:801 uses write_batch, i.e. the write machinery of the comodel (units orm-crud/orm-records)")
}

/// `_RelationalMulti.write_batch(records_commands_list, create=False)`
/// (fields_relational.py:808 for One2many, `:1461` for Many2many).
pub async fn write_batch(field: &FieldDef, records_commands_list: &[(Records, Value)], create: bool) -> OdooResult<()> {
    let _ = (field, records_commands_list, create);
    todo!("TODO(port): fields_relational.py:808 write_batch drives the whole comodel write/create/unlink machinery (units orm-crud/orm-records)")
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
/// doesn't accept sudo commands, disable sudo and reset the transaction
/// origin user.
///
/// The `_allow_sudo_commands` attribute and `with_user()` belong to the
/// recordset layer, so the check is `todo!()` (see the status file).
pub async fn check_sudo_commands(comodel: &Records) -> OdooResult<Records> {
    let _ = comodel;
    todo!("TODO(port): fields_relational.py:835 uses comodel._allow_sudo_commands and with_user (unit orm-records)")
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
        FieldType::Many2many => many2many_update_db(field, model),
        _ => Err(OdooError::internal(format!("{} is not a relational field", field.display_name()))),
    }
}

/// `Many2one.update_db` (fields_relational.py:293).
pub async fn many2one_update_db(field: &FieldDef, model: &Records, columns: &Object) -> OdooResult<bool> {
    let _ = columns;
    let comodel = model.env().registry().get_model(field.comodel().unwrap_or_default())?;
    if !model.class().is_transient() && comodel.is_transient() {
        return Err(OdooError::internal(format!(
            "Many2one {} from Model to TransientModel is forbidden",
            field.display_name()
        )));
    }
    // return super().update_db(model, columns) — the base column creation and
    // the foreign key bookkeeping belong to the schema machinery
    todo!("TODO(port): fields_relational.py:297 uses Field.update_db/update_db_column (units orm-crud/orm-fields-1)")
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
pub fn many2many_update_db(field: &FieldDef, model: &Records) -> OdooResult<bool> {
    let _ = model;
    let FieldArgs::Many2many { relation: Some(relation), column1: Some(column1), column2: Some(column2), .. } = &field.args
    else {
        return Err(OdooError::internal(format!(
            "Many2many {} has no relation table (setup_nonrelated was not applied)",
            field.display_name()
        )));
    };
    let _ = (relation, column1, column2);
    // The DDL itself (CREATE TABLE + index) and the reflection in
    // ir.model.relation are post-init work of the schema machinery.
    todo!("TODO(port): fields_relational.py:1374 uses model.pool.post_init and ir.model.relation._reflect_relation (units orm-crud/orm-registry)")
}

#[cfg(test)]
#[path = "fields_relational/tests.rs"]
mod tests;
