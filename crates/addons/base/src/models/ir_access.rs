//! Port of `odoo/addons/base/models/ir_access.py` (unit base-access):
//! the module constants (`CRUD_SELECTION`, `IN_SELECTION`, `OPERATION_NAME`,
//! `ACCESS_ERROR_MESSAGE`), the `AccessInfo` named tuple and the `ir.access`
//! model -- access control records with domains.
//!
//! Wire notes (the ORM's `models_access.rs` calls these methods dynamically):
//! - `_get_all_access()` returns
//!   `{model_name: [[id, group_id, operation, domain], ...]}` -- `group_id`
//!   travels as `false` when unset and `domain` as the legacy list of the
//!   pre-evaluated `Domain` (or the raw string Python kept when the
//!   pre-evaluation failed);
//! - `_eval_context()` returns the evaluation context dict (the `user` entry
//!   is `null`: a recordset cannot travel inside a `Value`, contract §13);
//! - `_make_model_access_error(model_name, operation)` /
//!   `_make_record_access_error(model_name, ids, operation)` return the
//!   message string (Python returns an `AccessError` object; the caller wraps
//!   it -- the recordset travels as `(model_name, ids)`).

use std::collections::HashMap;
use std::collections::HashSet;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::OnceLock;

use odoo::prelude::*;
use odoo_orm::domains::{CondValue, Domain, DomainCondition};
use odoo_orm::fields::{FieldDef, MethodSpec, SelectionSpec};
use odoo_orm::method::{BoxedMethod, Method};
use odoo_orm::prelude::*;
use odoo_orm::query::TableSQL;
use odoo_orm::records::ContextReplace;
use odoo_tools::set_expression::SetDefinitions;
use odoo_tools::sql::{SqlArg, SQL};

/// `CRUD_SELECTION` (ir_access.py:16): the combined-operation codes of the
/// `operation` selection, in the Python dict order.
const CRUD_SELECTION: &[(&str, &str)] = &[
    ("crud", "Create, Read, Update, Delete"),
    ("cru", "Create, Read, Update"),
    ("crd", "Create, Read, Delete"),
    ("cud", "Create, Update, Delete"),
    ("rud", "Read, Update, Delete"),
    ("cr", "Create, Read"),
    ("cu", "Create, Update"),
    ("cd", "Create, Delete"),
    ("ru", "Read, Update"),
    ("rd", "Read, Delete"),
    ("ud", "Update, Delete"),
    ("c", "Create"),
    ("r", "Read"),
    ("u", "Update"),
    ("d", "Delete"),
];

/// `IN_SELECTION` (ir_access.py:34): for each of the four access operations,
/// the combined codes that include it (Python builds frozensets from
/// `CRUD_SELECTION`; the port keeps the code list in `CRUD_SELECTION` order --
/// membership only).
static IN_SELECTION: OnceLock<Vec<(&'static str, Vec<&'static str>)>> = OnceLock::new();

fn in_selection() -> &'static Vec<(&'static str, Vec<&'static str>)> {
    IN_SELECTION.get_or_init(|| {
        [("read", 'r'), ("write", 'u'), ("create", 'c'), ("unlink", 'd')]
            .into_iter()
            .map(|(operation, letter)| {
                let codes = CRUD_SELECTION
                    .iter()
                    .map(|(code, _)| *code)
                    .filter(|code| code.contains(letter))
                    .collect();
                (operation, codes)
            })
            .collect()
    })
}

/// `IN_SELECTION[operation]`, with Python's `KeyError` for an unknown
/// operation.
fn in_selection_of(operation: &str) -> Option<&'static Vec<&'static str>> {
    in_selection().iter().find(|(op, _)| *op == operation).map(|(_, codes)| codes)
}

/// `OPERATION_NAME` (ir_access.py:41): the user-facing operation names.
const OPERATION_NAME: &[(&str, &str)] =
    &[("read", "read"), ("write", "write"), ("create", "create"), ("unlink", "delete")];

fn operation_name(operation: &str) -> Option<&'static str> {
    OPERATION_NAME.iter().find(|(op, _)| *op == operation).map(|(_, name)| *name)
}

/// `ACCESS_ERROR_MESSAGE` (ir_access.py:48): the message templates, keyed by
/// operation.
const ACCESS_ERROR_MESSAGE: &[(&str, &str)] = &[
    ("read", "You are not allowed to access '%(document_kind)s' (%(document_model)s) records."),
    ("write", "You are not allowed to modify '%(document_kind)s' (%(document_model)s) records."),
    ("create", "You are not allowed to create '%(document_kind)s' (%(document_model)s) records."),
    ("unlink", "You are not allowed to delete '%(document_kind)s' (%(document_model)s) records."),
];

fn access_error_message(operation: &str, document_kind: &str, document_model: &str) -> Option<String> {
    let template = ACCESS_ERROR_MESSAGE.iter().find(|(op, _)| *op == operation).map(|(_, template)| *template)?;
    Some(
        template
            .replace("%(document_kind)s", document_kind)
            .replace("%(document_model)s", document_model),
    )
}

/// The future the recursive helpers of this module resolve to.
pub type BoxedAccessFuture<'a, T> = Pin<Box<dyn Future<Output = OdooResult<T>> + Send + 'a>>;

/// `AccessInfo` (ir_access.py:56): the data of an ir.access record for a
/// given model, for caching purpose.
#[derive(Clone, Debug)]
pub struct AccessInfo {
    /// `id`: the ir.access record id.
    pub id: i64,
    /// `group_id`: the group the access is for; `None` is Python's `False`
    /// (a global access).
    pub group_id: Option<i64>,
    /// `operation`: the combined-operation code of the record.
    pub operation: String,
    /// `domain`: the pre-evaluated domain when it could be evaluated, else
    /// the raw domain string Python kept (`Domain | str`).
    pub domain: AccessDomain,
}

/// The `domain: Domain | str` of an [`AccessInfo`].
#[derive(Clone, Debug)]
pub enum AccessDomain {
    /// The pre-evaluated (and optimized) domain.
    Domain(Domain),
    /// The raw domain string Python kept when the pre-evaluation failed.
    Str(String),
}

impl AccessDomain {
    /// The wire form of the domain: the legacy list of the `Domain`, or the
    /// raw string.
    pub fn to_value(&self) -> Value {
        match self {
            AccessDomain::Domain(domain) => Value::from_vec(domain.iter_legacy()),
            AccessDomain::Str(text) => Value::from(text.as_str()),
        }
    }
}

/// The result of `_get_all_access`: the active access records grouped by model
/// name, in insertion order (Python `defaultdict(list)`; an `IndexMap` is not
/// reachable from this crate, a vector of pairs stands in for it).
#[derive(Debug, Default)]
pub struct AccessInfosByModel(Vec<(String, Vec<AccessInfo>)>);

impl AccessInfosByModel {
    /// `result[model_name].append(info)`.
    fn push(&mut self, model_name: String, info: AccessInfo) {
        match self.0.iter_mut().find(|(name, _)| *name == model_name) {
            Some((_, infos)) => infos.push(info),
            None => self.0.push((model_name, vec![info])),
        }
    }

    /// `result.get(model_name, ())`.
    pub fn get(&self, model_name: &str) -> Option<&Vec<AccessInfo>> {
        self.0.iter().find(|(name, _)| name == model_name).map(|(_, infos)| infos)
    }

    /// The grouped entries, in insertion order.
    pub fn iter(&self) -> impl Iterator<Item = &(String, Vec<AccessInfo>)> {
        self.0.iter()
    }
}

/// The wire form of one [`AccessInfo`]: `[id, group_id, operation, domain]`
/// (`group_id` as `false` when unset), the shape `models_access.rs` reads.
pub fn access_info_value(info: &AccessInfo) -> Value {
    Value::from_vec(vec![
        Value::Int(info.id),
        match info.group_id {
            Some(group_id) => Value::Int(group_id),
            None => Value::Bool(false),
        },
        Value::from(info.operation.as_str()),
        info.domain.to_value(),
    ])
}

/// `ir.access` (ir_access.py:64): access control records with domains.
pub struct IrAccess;

impl ModelDef for IrAccess {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("ir.access")
            .description("Access")
            .order("model_id, group_id, id")
            .allow_sudo_commands(false)
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").required(true),
            FieldDef::boolean("active")
                .default(v!(true))
                .help("Only active accesses are taken into account when checking access rights."),
            FieldDef::many2one("model_id", "ir.model")
                .string("Model")
                .required(true)
                .ondelete("cascade")
                .index(true),
            FieldDef::many2one("group_id", "res.groups").string("Group").ondelete("cascade").index(true),
            FieldDef::selection(
                "operation",
                SelectionSpec::Static(
                    CRUD_SELECTION.iter().map(|(code, label)| (code.to_string(), label.to_string())).collect(),
                ),
            )
            .required(true)
            .help("Which operation(s) this access applies to, a subset of 'crud'."),
            FieldDef::char("domain").help("The operations will only be allowed for records in this domain"),
            FieldDef::selection(
                "kind",
                SelectionSpec::Static(vec![
                    ("permission".into(), "Permission".into()),
                    ("restriction".into(), "Restriction".into()),
                ]),
            )
            .compute("_compute_kind")
            .compute_sudo(true)
            .help("Whether this record adds (permission) or restricts (restriction) access to the given model"),
            FieldDef::boolean("is_standard")
                .compute("_compute_is_standard")
                .compute_sudo(true)
                .help("Whether the access is defined by a module"),
            FieldDef::boolean("for_read")
                .string("Read")
                .compute(for_compute("read"))
                .depends(&["operation"])
                .compute_sudo(false)
                .inverse("_inverse_for_operations")
                .help("Whether this access record applies for operation 'read'"),
            FieldDef::boolean("for_write")
                .string("Update")
                .compute(for_compute("write"))
                .depends(&["operation"])
                .compute_sudo(false)
                .inverse("_inverse_for_operations")
                .help("Whether this access record applies for operation 'write'"),
            FieldDef::boolean("for_create")
                .string("Create")
                .compute(for_compute("create"))
                .depends(&["operation"])
                .compute_sudo(false)
                .inverse("_inverse_for_operations")
                .help("Whether this access record applies for operation 'create'"),
            FieldDef::boolean("for_unlink")
                .string("Delete")
                .compute(for_compute("unlink"))
                .depends(&["operation"])
                .compute_sudo(false)
                .inverse("_inverse_for_operations")
                .help("Whether this access record applies for operation 'unlink'"),
            FieldDef::html("note").string("Note"),
        ]
    }

    /// The methods of `IrAccess`, in the order of the Python file. The
    /// `compute_sql` callbacks (`_compute_sql_kind`, `_compute_sql_is_standard`,
    /// `_compute_sql_for`) have no `FieldDef` parameter in the port; they are
    /// ported as free functions below and are not registered.
    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_compute_kind", _compute_kind).depends(&["group_id"]),
            Method::new("_compute_is_standard", _compute_is_standard),
            Method::new("_compute_for", _compute_for),
            Method::new("_inverse_for_operations", _inverse_for_operations)
                .onchange(&["for_create", "for_read", "for_write", "for_unlink"]),
            Method::new("_check_model_name", _check_model_name).constrains(&["model_id"]),
            Method::new("_check_domain", _check_domain).constrains(&["active", "domain", "model_id"]),
            Method::new("create", create).create_multi(),
            Method::new("write", write),
            Method::new("unlink", unlink),
            Method::new("_clear_caches", _clear_caches),
            Method::new("customize", customize),
            Method::new("_get_all_access", _get_all_access).ormcache("stable", &[]),
            Method::new("_get_access_context", _get_access_context),
            Method::new("_eval_context", _eval_context).model(),
            Method::new("_make_model_access_error", _make_model_access_error).model(),
            Method::new("_get_groups_with_access", _get_groups_with_access),
            Method::new("_make_record_access_error", _make_record_access_error).model(),
            Method::new("_get_failed_accesses", _get_failed_accesses),
        ]
    }
}

/// The `compute=lambda self: self._compute_for(operation)` of the `for_*`
/// fields: a closure bound to the operation.
fn for_compute(operation: &'static str) -> MethodSpec {
    MethodSpec::Closure(Arc::new(
        move |recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx| -> BoxedMethod<'_> {
            Box::pin(async move {
                compute_for(recs, operation).await?;
                Ok(Ret::None)
            })
        },
    ))
}

/// The classes of this unit file, for `models::all()` (ir_access.py order:
/// the `AccessInfo` named tuple is not a model and is not registered).
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(IrAccess)]
}

//
// The compute_sql callbacks (`compute_sql=...` of the `kind`, `is_standard`
// and `for_*` fields). The port's `FieldDef` has no `compute_sql` parameter
// (see the status file); the bodies are kept for the correspondence.
//

/// `_compute_sql_kind(self, table)` (ir_access.py:133).
#[allow(dead_code)]
fn compute_sql_kind(table: &TableSQL) -> OdooResult<SQL> {
    SQL::format(
        "CASE WHEN %s IS NULL THEN %s ELSE %s END",
        [
            SqlArg::Sql(table.get("group_id")?),
            SqlArg::Value(v!("restriction")),
            SqlArg::Value(v!("permission")),
        ],
    )
}

/// `_compute_sql_is_standard(self, table)` (ir_access.py:147).
#[allow(dead_code)]
fn compute_sql_is_standard(table: &TableSQL) -> OdooResult<SQL> {
    let model_name = table.model().map(|model| model.model_name().to_string()).unwrap_or_default();
    SQL::format(
        " EXISTS (\n                    SELECT\n                    FROM ir_model_data d\n                    WHERE d.model = %s AND d.res_id = %s AND d.module NOT IN %s\n                )\n            ",
        [
            SqlArg::Value(v!(model_name)),
            SqlArg::Sql(table.id()?),
            SqlArg::Value(Value::Tuple(vec![
                v!("__export__"),
                v!("__custom__"),
                v!("studio_customization"),
            ])),
        ],
    )
}

/// `_compute_sql_for(self, table, operation)` (ir_access.py:165).
#[allow(dead_code)]
fn compute_sql_for(table: &TableSQL, operation: &str) -> OdooResult<SQL> {
    let Some(codes) = in_selection_of(operation) else {
        return Err(OdooError::internal(format!("KeyError: {operation:?}")));
    };
    SQL::format(
        "%s IN %s",
        [
            SqlArg::Sql(table.get("operation")?),
            SqlArg::Value(Value::Tuple(codes.iter().map(|code| Value::from(*code)).collect())),
        ],
    )
}

//
// The pure helpers of the compute methods and of `create`.
//

/// `''.join(('c' if for_create else '', 'r' if for_read else '', 'u' if
/// for_write else '', 'd' if for_unlink else ''))` -- the raw code, without
/// the `or 'r'` fallback of `_inverse_for_operations`.
fn join_operation(for_create: bool, for_read: bool, for_write: bool, for_unlink: bool) -> String {
    let mut operation = String::new();
    if for_create {
        operation.push('c');
    }
    if for_read {
        operation.push('r');
    }
    if for_write {
        operation.push('u');
    }
    if for_unlink {
        operation.push('d');
    }
    operation
}

/// `with_operation(vals)` (ir_access.py:219): fill `operation` from the
/// `for_*` flags when it is missing and at least one flag is set.
fn with_operation(vals: &mut Object) {
    if vals.contains_key("operation") {
        return;
    }
    let flag = |key: &str| vals.get(key).map_or(false, Value::is_truthy);
    let operation = join_operation(flag("for_create"), flag("for_read"), flag("for_write"), flag("for_unlink"));
    if !operation.is_empty() {
        vals.insert("operation".to_string(), Value::from(operation));
    }
}

// ---------------------------------------------------------------------------
// The registered methods (docs/ORM_DESIGN.md §5).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_compute_kind(self)` (ir_access.py:129): whether the record adds
    /// (permission) or restricts (restriction) access.
    pub async fn _compute_kind(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for access in recs.iter() {
            let kind = if access.get("group_id").await?.is_truthy() { "permission" } else { "restriction" };
            access.set("kind", kind).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_is_standard(self)` (ir_access.py:139): whether the access is
    /// defined by a module -- it has an external id that is not an export or
    /// a customization.
    pub async fn _compute_is_standard(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let xids = recs.get_external_ids().await?;
        let mut by_id: HashMap<Id, Vec<String>> = HashMap::new();
        for (id, refs) in xids {
            by_id.insert(id, refs);
        }
        for access in recs.iter() {
            let refs = by_id.get(&access.id()?).cloned().unwrap_or_default();
            let is_standard = refs.iter().any(|xid| {
                !xid.starts_with("__export__") && !xid.starts_with("__custom__") && !xid.starts_with("studio_customization")
            });
            access.set("is_standard", is_standard).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_for(self, operation)` (ir_access.py:158): whether the
    /// combined code of each access includes the given operation.
    pub async fn _compute_for(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operation: String = p.get("operation", String::new())?;
        p.done()?;
        compute_for(recs, &operation).await?;
        Ok(Ret::None)
    }
}

/// The body of `_compute_for` (ir_access.py:158), shared with the `for_*`
/// field closures.
async fn compute_for(recs: &Records, operation: &str) -> OdooResult<()> {
    let Some(codes) = in_selection_of(operation) else {
        // Python: `operations = IN_SELECTION[operation]` -- a `KeyError`.
        return Err(OdooError::internal(format!("KeyError: {operation:?}")));
    };
    let field_name = format!("for_{operation}");
    for access in recs.iter() {
        let value = codes.contains(&access.get("operation").await?.as_str().unwrap_or_default());
        access.set(&field_name, value).await?;
    }
    Ok(())
}

odoo_orm::method! {
    /// `_inverse_for_operations(self)` (ir_access.py:170): rebuild the
    /// combined code from the `for_*` flags.
    pub async fn _inverse_for_operations(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for access in recs.iter() {
            let operation = join_operation(
                access.get("for_create").await?.is_truthy(),
                access.get("for_read").await?.is_truthy(),
                access.get("for_write").await?.is_truthy(),
                access.get("for_unlink").await?.is_truthy(),
            );
            // Python: `... or 'r'`
            let operation = if operation.is_empty() { "r".to_string() } else { operation };
            access.set("operation", operation).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_check_model_name(self)` (ir_access.py:180): don't allow rules on
    /// rules records (this model).
    pub async fn _check_model_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for access in recs.iter() {
            let model_name = access.recs("model_id").await?.get("model").await?;
            let domain = access.get("domain").await?;
            if model_name == v!("ir.access") && domain.is_truthy() {
                return Err(OdooError::validation(
                    "Accesses with domain can not be applied on model Access itself.",
                ));
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_check_domain(self)` (ir_access.py:186): validate the domain of every
    /// active access. When validating an access' domain, 'access' conditions
    /// are not evaluated (`skip_access`), as those involve other ir.access
    /// domains, which should are validated separately.
    pub async fn _check_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let mut eval_context = eval_context_object(recs).await?;
        for access in recs.iter() {
            let active = access.get("active").await?;
            let domain_text = access.get("domain").await?;
            if !active.is_truthy() || !domain_text.is_truthy() {
                continue;
            }
            let domain_text = domain_text.to_string();
            let model_name = access.recs("model_id").await?.get("model").await?.to_string();
            let model = recs.model(&model_name).sudo(true);
            let outcome: OdooResult<()> = async {
                let evaluated =
                    odoo_tools::safe_eval::safe_eval(&domain_text, Some(&mut eval_context), "eval", None)?;
                let domain = Domain::new(&evaluated)?;
                let mapped = domain.map_conditions(&mut skip_to_access);
                mapped.validate(&model).await?;
                Ok(())
            }
            .await;
            if let Err(error) = outcome {
                return Err(OdooError::validation(format!("Invalid domain {domain_text}: {error}")));
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `create(self, vals_list)` (ir_access.py:218, `@api.model_create_multi`):
    /// fill the `operation` code from the `for_*` flags, process the pending
    /// recomputations, then invalidate the access caches.
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list: Value = p.get("vals_list", v!([]))?;
        p.done()?;
        // the multi form is a list of dicts; a single dict is accepted too
        let mut vals_list: Vec<Object> = match &vals_list {
            Value::Object(object) => vec![object.clone()],
            Value::Array(items) | Value::Tuple(items) => items
                .iter()
                .map(|item| {
                    item.as_object()
                        .cloned()
                        .ok_or_else(|| OdooError::internal("create() expects a dict or a list of dicts"))
                })
                .collect::<OdooResult<Vec<_>>>()?,
            _ => return Err(OdooError::internal("create() expects a dict or a list of dicts")),
        };
        for vals in &mut vals_list {
            with_operation(vals);
        }
        // process all pending recomputations with current access rights
        recs.env().recompute_all().await?;
        let result = cx
            .call_super(
                recs,
                &[Value::from_vec(vals_list.into_iter().map(Value::Object).collect::<Vec<Value>>())],
                kwargs,
            )
            .await?;
        clear_caches(recs).await?;
        Ok(result)
    }
}

odoo_orm::method! {
    /// `write(self, vals)` (ir_access.py:236): process the pending
    /// recomputations, then invalidate the access caches when some record was
    /// written.
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // process all pending recomputations with current access rights
        recs.env().recompute_all().await?;
        let result = cx.call_super(recs, args, kwargs).await?;
        // Python: `if any(self._ids)`
        if recs.ids().iter().any(Id::is_truthy) {
            clear_caches(recs).await?;
        }
        Ok(result)
    }
}

odoo_orm::method! {
    /// `unlink(self)` (ir_access.py:244): process the pending recomputations,
    /// then invalidate the access caches.
    pub async fn unlink(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // process all pending recomputations with current access rights
        recs.env().recompute_all().await?;
        let result = cx.call_super(recs, args, kwargs).await?;
        clear_caches(recs).await?;
        Ok(result)
    }
}

odoo_orm::method! {
    /// `_clear_caches(self)` (ir_access.py:251): invalidate all the caches
    /// related to access rights.
    pub async fn _clear_caches(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        clear_caches(recs).await?;
        Ok(Ret::None)
    }
}

/// The body of `_clear_caches` (ir_access.py:251), shared with
/// `create` / `write` / `unlink`.
async fn clear_caches(recs: &Records) -> OdooResult<()> {
    recs.env().invalidate_all(true).await?;
    recs.env().transaction().invalidate_access_cache("");
    recs.env().transaction().invalidate_ormcache("stable");
    Ok(())
}

odoo_orm::method! {
    /// `customize(self)` (ir_access.py:261): customize some access. If the
    /// access comes from a module, deactivate it and edit a copy.
    pub async fn customize(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let access = if recs.get("is_standard").await?.is_truthy() {
            let copy = match recs.call("copy", &[], &Object::new()).await? {
                Ret::Records(copy) => copy,
                _ => return Err(OdooError::internal("copy() did not return a recordset")),
            };
            recs.set("active", false).await?;
            copy
        } else {
            recs.clone()
        };
        Ok(Ret::Value(v!({
            "type": "ir.actions.act_window",
            "view_mode": "form",
            "res_model": "ir.access",
            "res_id": access.id()?.to_value(),
        })))
    }
}

odoo_orm::method! {
    /// `_get_all_access(self)` (ir_access.py:283, `@api.ormcache(cache='stable')`):
    /// return all the active access records as `AccessInfo` objects, grouped
    /// by model name. Python returns a `frozendict` of tuples of
    /// `AccessInfo`; the registered form returns the wire shape
    /// `{model_name: [[id, group_id, operation, domain], ...]}`.
    pub async fn _get_all_access(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let all_access = get_all_access(recs).await?;
        let mut by_model = Object::new();
        for (model_name, infos) in all_access.iter() {
            let rows = infos.iter().map(access_info_value).collect::<Vec<_>>();
            by_model.insert(model_name.clone(), Value::from_vec(rows));
        }
        Ok(Ret::Value(Value::Object(by_model)))
    }
}

/// The body of `_get_all_access` (ir_access.py:283): the active access
/// records grouped by model name, with their domains pre-evaluated when
/// possible.
pub async fn get_all_access(recs: &Records) -> OdooResult<AccessInfosByModel> {
    let accesses = recs
        .sudo(true)
        .search_fetch(
            &v!([v!(["active", "=", true])]),
            Some(&["model_id", "group_id", "operation", "domain"]),
            0,
            None,
            Some("id"),
        )
        .await?;
    let su_recs = recs.sudo(true);
    let mut result = AccessInfosByModel::default();
    for access in accesses.iter() {
        let model_name = access.recs("model_id").await?.get("model").await?.to_string();
        // Python: `if model_name not in self.env.registry: continue`
        if !recs.env().contains_model(&model_name) {
            continue;
        }
        // Python: `domain = (access.domain or "").strip()`
        let raw_domain = access.get("domain").await?;
        let domain_text = if raw_domain.is_truthy() { raw_domain.to_string() } else { String::new() };
        let domain = preevaluate_domain(&domain_text, &su_recs.model(&model_name)).await;
        let info = AccessInfo {
            id: access.id()?.as_i64().unwrap_or(0),
            group_id: access.get("group_id").await?.as_i64(),
            operation: access.get("operation").await?.to_string(),
            domain,
        };
        result.push(model_name, info);
    }
    Ok(result)
}

/// The pre-evaluation of one access domain (ir_access.py:298-302):
/// `ast.literal_eval` the domain string, build the `Domain` and optimize it
/// against the model; on failure keep the raw string (Python catches the
/// `ValueError` of `literal_eval` and logs at debug level -- the port catches
/// every evaluation failure, see the status file).
async fn preevaluate_domain(domain_text: &str, model: &Records) -> AccessDomain {
    let domain_text = domain_text.trim();
    if domain_text.is_empty() {
        // Python: `Domain.TRUE`
        return AccessDomain::Domain(Domain::true_());
    }
    let evaluated: OdooResult<Domain> = async {
        let value = odoo_tools::safe_eval::const_eval(domain_text)?;
        let domain = Domain::new(&value)?;
        Ok(domain.optimize(model).await?)
    }
    .await;
    match evaluated {
        Ok(domain) => AccessDomain::Domain(domain),
        Err(error) => {
            log::debug!(
                target: "odoo.addons.base.models.ir_access",
                "_get_all_access: failed to evaluate domain: {error}",
            );
            AccessDomain::Str(domain_text.to_string())
        }
    }
}

odoo_orm::method! {
    /// `_get_access_context(self)` (ir_access.py:308): return the context
    /// values that the evaluation of the access domain depends on. Python
    /// yields one tuple; the port returns its list form.
    pub async fn _get_access_context(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let companies = recs
            .env()
            .context()
            .get("allowed_company_ids")
            .cloned()
            .unwrap_or_else(|| v!([]));
        Ok(Ret::Value(companies))
    }
}

odoo_orm::method! {
    /// `_eval_context(self)` (ir_access.py:312): returns a dictionary to use
    /// as evaluation context for access domains. Note: `company_ids` contains
    /// the ids of the activated companies by the user with the switch company
    /// menu. These companies are filtered and trusted.
    ///
    /// The `user` entry is `null`: Python puts the user recordset there, and
    /// a recordset cannot travel inside a `Value` (contract §13); domains
    /// referring to `user....` fail evaluation instead of resolving.
    pub async fn _eval_context(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Value(Value::Object(eval_context_object(recs).await?)))
    }
}

/// The body of `_eval_context` (ir_access.py:312), shared with
/// `_check_domain` and `_get_failed_accesses`.
async fn eval_context_object(recs: &Records) -> OdooResult<Object> {
    // use an empty context for 'user' to make the domain evaluation
    // independent from the context
    let company_ids = recs.env().companies().await?.int_ids()?;
    let company_id = recs.env().company().await?.id()?.as_i64().unwrap_or(0);
    Ok(Object::from_iter([
        ("user".to_string(), null),
        ("time".to_string(), odoo_tools::safe_eval::time_module()),
        ("company_ids".to_string(), Value::from_vec(company_ids)),
        ("company_id".to_string(), Value::Int(company_id)),
    ]))
}

odoo_orm::method! {
    /// `_make_model_access_error(self, model_name, operation)` (ir_access.py:326):
    /// return the exception to be raised in case of access error, if the
    /// current user has no permission at all to perform `operation` on the
    /// model. Python returns an `AccessError`; the registered form returns
    /// the message string (the caller wraps it in the error).
    pub async fn _make_model_access_error(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_name: String = p.get("model_name", String::new())?;
        let operation: String = p.get("operation", String::new())?;
        p.done()?;
        let message = make_model_access_error(recs, &model_name, &operation).await?;
        Ok(Ret::Value(Value::from(message)))
    }
}

/// The body of `_make_model_access_error` (ir_access.py:326): the message of
/// the model-access error.
pub async fn make_model_access_error(recs: &Records, model_name: &str, operation: &str) -> OdooResult<String> {
    let document_kind = ir_model_description(recs, model_name).await?;
    // Python: `ACCESS_ERROR_MESSAGE[operation]` -- a `KeyError` when unknown.
    let Some(operation_error) = access_error_message(operation, &document_kind, model_name) else {
        return Err(OdooError::internal(format!("KeyError: {operation:?}")));
    };
    let groups = get_groups_with_access(recs, model_name, operation).await?;
    let group_info = if !groups.is_empty() {
        let mut lines = Vec::with_capacity(groups.len());
        for group in groups.iter() {
            lines.push(format!("\t- {}", group.get("display_name").await?.to_string()));
        }
        format!("This operation is allowed for the following groups:\n{}", lines.join("\n"))
    } else {
        "No group currently allows this operation.".to_string()
    };
    let resolution_info = "Contact your administrator to request access if necessary.";
    Ok(format!("{operation_error}\n\n{group_info}\n\n{resolution_info}"))
}

odoo_orm::method! {
    /// `_get_groups_with_access(self, model_name, operation)` (ir_access.py:349):
    /// return the groups that provide permissions for `operation` on
    /// `model_name`.
    pub async fn _get_groups_with_access(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_name: String = p.get("model_name", String::new())?;
        let operation: String = p.get("operation", String::new())?;
        p.done()?;
        let groups = get_groups_with_access(recs, &model_name, &operation).await?;
        Ok(Ret::Records(groups))
    }
}

/// The body of `_get_groups_with_access` (ir_access.py:349). The recursion
/// (`_inherits` parents and the `groups_satisfying` walk) is boxed.
pub fn get_groups_with_access<'a>(
    recs: &'a Records,
    model_name: &'a str,
    operation: &'a str,
) -> BoxedAccessFuture<'a, Records> {
    Box::pin(async move {
        // Python: `assert operation in IN_SELECTION, f"Invalid access operation ..."`
        let Some(operations) = in_selection_of(operation) else {
            let expected = in_selection()
                .iter()
                .map(|(op, _)| format!("{op:?}"))
                .collect::<Vec<_>>()
                .join(", ");
            return Err(OdooError::internal(format!(
                "Invalid access operation {operation:?} (expected {expected})"
            )));
        };
        let groups = recs.model("res.groups").sudo(true);
        let model = recs.model(model_name);
        let mut groups = groups;
        let all_access = get_all_access(recs).await?;
        if let Some(infos) = all_access.get(model_name) {
            for access in infos {
                let Some(group_id) = access.group_id else {
                    // Python: `if not (access.group_id and access.operation in operations)`
                    continue;
                };
                if !operations.contains(&access.operation.as_str()) {
                    continue;
                }
                // extract the necessary 'access' conditions from the access' domain
                let domain_access_only = match &access.domain {
                    AccessDomain::Domain(domain) => domain.map_conditions(&mut skip_to_access),
                    AccessDomain::Str(_) => Domain::true_(),
                };
                if domain_access_only.is_false() {
                    // no group of users can satisfy this domain
                    continue;
                }
                if domain_access_only.is_true() {
                    // no 'access' conditions, add the group
                    let implied_by = groups.browse(group_id).recs("all_implied_by_ids").await?;
                    groups = groups.union_one(&implied_by)?;
                    continue;
                }
                // 'access' conditions found: for each of them, get all the user
                // groups satisfying them, logically combine them, and intersect
                // them with the groups of the access itself
                let all_groups = {
                    let definitions = set_definitions(recs).await?;
                    groups.browse(definitions.get_all_ids())
                };
                let access_groups = groups.browse(group_id).recs("all_implied_by_ids").await?;
                let satisfying =
                    groups_satisfying(&dom_tree(&domain_access_only), &model, recs, operation, &all_groups).await?;
                groups = groups.union_one(&access_groups.intersect(&satisfying)?)?;
            }
        }
        let groups = groups.with_prefetch(None);
        let mut groups = groups;
        if !model.class().inherits().is_empty() {
            // groups must also have access to all parent models
            // FIXME: does not take into account overrides of method has_access()
            for parent_model_name in model.class().inherits().keys() {
                let parent_groups = get_groups_with_access(recs, parent_model_name, operation).await?;
                groups = groups.intersect(&parent_groups)?;
            }
        }
        groups.sorted(None, false).await
    })
}

odoo_orm::method! {
    /// `_make_record_access_error(self, records, operation)` (ir_access.py:411):
    /// return the exception to be raised in case of access error. Python
    /// returns an `AccessError`; the registered form returns the message
    /// string, and the recordset travels as `(model_name, ids)`.
    pub async fn _make_record_access_error(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_name: String = p.get("model_name", String::new())?;
        let ids: Vec<i64> = p.get("ids", Vec::new())?;
        let operation: String = p.get("operation", String::new())?;
        p.done()?;
        let records = recs.model(&model_name).browse(ids);
        let message = make_record_access_error(recs, &records, &operation).await?;
        Ok(Ret::Value(Value::from(message)))
    }
}

/// The body of `_make_record_access_error` (ir_access.py:411): the message of
/// the record-access error. Python's `exception.context` payload
/// (`suggested_company`) cannot travel on an `OdooError`; the resolution text
/// keeps the information (see the status file).
pub async fn make_record_access_error(recs: &Records, records: &Records, operation: &str) -> OdooResult<String> {
    log::info!(
        target: "odoo.addons.base.models.ir_access",
        "Access Denied for operation: {operation} on record ids: {}, uid: {}, model: {}",
        Value::Tuple(records.ids().iter().take(6).map(Id::to_value).collect()).py_repr(),
        recs.env().uid(),
        records.model_name(),
    );
    // Python: self = self.with_context(self.env.user.context_get())
    let context = match recs.env().user().call("context_get", &[], &Object::new()).await? {
        Ret::Value(Value::Object(context)) => context,
        _ => return Err(OdooError::internal("res.users.context_get did not return a dict")),
    };
    let self_recs = recs.with_context(ContextReplace(context));

    let model_name = records.model_name();
    let model_description = ir_model_description(recs, model_name).await?;
    let user = self_recs.env().user();
    let user_description = format!("{} (id={})", user.get("name").await?.to_string(), self_recs.env().uid());
    // Python: `self.env._(OPERATION_NAME[operation])` -- a `KeyError` when unknown.
    let Some(operation_label) = operation_name(operation) else {
        return Err(OdooError::internal(format!("KeyError: {operation:?}")));
    };
    let operation_error = format!(
        "Uh-oh! Looks like you have stumbled upon some top-secret records.\n\n\
         Sorry, {user_description} doesn't have '{operation_label}' access to:",
    );
    let failing_model = format!("- {model_description} ({model_name})");

    let resolution_info = "If you really, really need access, perhaps you can win over your \
        friendly administrator with a batch of freshly baked cookies."
        .to_string();

    // This extended AccessError is only displayed in debug mode.
    // Note that by default, public and portal users do not have the
    // group "base.group_no_one", even if debug mode is enabled, so it is
    // relatively safe here to include the list of accesses and record names.
    let accesses = get_failed_accesses(recs, records, operation).await?;

    let records_sudo = records.slice(0, Some(6)).sudo(true);
    let mut company_related = false;
    for access in accesses.iter() {
        let domain = access.get("domain").await?;
        if domain.as_str().is_some_and(|text| text.contains("company_id")) {
            company_related = true;
        }
    }

    let mut resolution_info = resolution_info;
    if company_related {
        let suggested_company = records_sudo.get_redirect_suggested_company().await?;
        match &suggested_company {
            Some(company) if company.len() > 1 => {
                resolution_info += "\n\nNote: this might be a multi-company issue. \
                    Switching company may help - in Odoo, not in real life!";
            }
            Some(company) if user.recs("company_ids").await?.contains(company)? => {
                // Python: `context = {'suggested_company': {...}}` -- the payload
                // cannot travel on an `OdooError`; dropped (see the status file).
                let display_name = company.get("display_name").await?.to_string();
                resolution_info += &format!(
                    "\n\nThis seems to be a multi-company issue, you might be able to access the \
                     record by switching to the company: {display_name}."
                );
            }
            Some(_) => {
                resolution_info += "\n\nThis seems to be a multi-company issue, but you do not have \
                    access to the proper company to access the record anyhow.";
            }
            None => {}
        }
    }

    let message = if call_bool(&user, "has_group", &[v!("base.group_no_one")]).await?
        && call_bool(&user, "_is_internal", &[]).await?
    {
        // this extended AccessError is only displayed in debug mode
        let mut descriptions = Vec::with_capacity(records_sudo.len());
        for record in records_sudo.iter() {
            descriptions
                .push(record_description(&record, &model_description, model_name, company_related, &user).await?);
        }
        let failing_records = descriptions.iter().map(|d| format!("- {d}")).collect::<Vec<_>>().join("\n");
        let mut access_names = Vec::with_capacity(accesses.len());
        for access in accesses.iter() {
            access_names.push(format!("- {}", access.get("display_name").await?.to_string()));
        }
        let access_description = access_names.join("\n");
        let failing_rules = format!("Blame the following accesses:\n{access_description}");
        format!("{operation_error}\n{failing_records}\n\n{failing_rules}\n\n{resolution_info}")
    } else {
        format!("{operation_error}\n{failing_model}\n\n{resolution_info}")
    };

    // clean up the cache of records prefetched with display_name above
    records.invalidate_recordset(None, true).await?;
    Ok(message)
}

odoo_orm::method! {
    /// `_get_failed_accesses(self, records, operation)` (ir_access.py:496):
    /// return the access records for the given operation for the current user
    /// that fail on the given records. Can return any permission and/or
    /// restriction (since permissions are OR-ed together, the entire group
    /// succeeds or fails, while restrictions are AND-ed and can each fail
    /// independently).
    pub async fn _get_failed_accesses(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_name: String = p.get("model_name", String::new())?;
        let ids: Vec<i64> = p.get("ids", Vec::new())?;
        let operation: String = p.get("operation", String::new())?;
        p.done()?;
        let records = recs.model(&model_name).browse(ids);
        let failed = get_failed_accesses(recs, &records, &operation).await?;
        Ok(Ret::Records(failed))
    }
}

/// The body of `_get_failed_accesses` (ir_access.py:496); the recordset
/// travels as `(model_name, ids)` on the registered form.
pub async fn get_failed_accesses(recs: &Records, records: &Records, operation: &str) -> OdooResult<Records> {
    let Some(operations) = in_selection_of(operation) else {
        // Python: `operations = IN_SELECTION[operation]` -- a `KeyError`.
        return Err(OdooError::internal(format!("KeyError: {operation:?}")));
    };
    let model = records.browse(()).sudo(true).with_context(vals! {"active_test": false});
    let mut eval_context = eval_context_object(recs).await?;

    let all_access = get_all_access(recs).await?;
    let accesses: Vec<&AccessInfo> = all_access
        .get(model.model_name())
        .into_iter()
        .flatten()
        .filter(|access| operations.contains(&access.operation.as_str()))
        .collect();

    let eval_domain = |access: &AccessInfo, eval_context: &mut Object| -> OdooResult<Domain> {
        match &access.domain {
            AccessDomain::Domain(domain) => Ok(domain.clone()),
            AccessDomain::Str(domain_str) => {
                let evaluated = odoo_tools::safe_eval::safe_eval(domain_str, Some(eval_context), "eval", None)?;
                Domain::new(&evaluated)
            }
        }
    };

    // Python: `group_ids = set(self.env.user._get_group_ids())`
    let group_ids: HashSet<i64> = match recs.env().user().call("_get_group_ids", &[], &Object::new()).await? {
        Ret::Value(value) => value.to_ids().unwrap_or_default().into_iter().collect(),
        _ => return Err(OdooError::internal("res.users._get_group_ids did not return a value")),
    };

    // first check if the permissions fail for any record (aka if searching
    // on (records, permissions) filters out some of the records)
    let mut permissions = Vec::new();
    for access in &accesses {
        if let Some(group_id) = access.group_id {
            if group_ids.contains(&group_id) {
                permissions.push(eval_domain(access, &mut eval_context)?);
            }
        }
    }
    let permission_domain = Domain::or_all(permissions);
    // if all records get returned, the group accesses are not failing
    let filtered = records.with_env(model.env().clone()).filtered_domain(&permission_domain).await?;
    let group_ids: HashSet<i64> = if filtered.len() == records.len() { HashSet::new() } else { group_ids };

    // failing accesses are previously selected permissions or any failing restriction
    let mut failing_ids: Vec<i64> = Vec::new();
    for access in &accesses {
        let is_failing = match access.group_id {
            Some(group_id) => group_ids.contains(&group_id),
            None => {
                let domain = eval_domain(access, &mut eval_context)?;
                records.with_env(model.env().clone()).filtered_domain(&domain).await?.len() < records.len()
            }
        };
        if is_failing {
            failing_ids.push(access.id);
        }
    }
    // FIXME: does not take into account parent model domains (_inherits) and
    // overrides of method has_access()
    Ok(recs.sudo(true).browse(failing_ids))
}

//
// Helpers shared by the bodies above.
//

/// `self.env['ir.model']._get(model_name).name or model_name`.
async fn ir_model_description(recs: &Records, model_name: &str) -> OdooResult<String> {
    let ret = recs.model("ir.model").call("_get", &[v!(model_name)], &Object::new()).await?;
    let name = match ret {
        Ret::Records(model) if !model.is_empty() => model.get("name").await?,
        _ => null,
    };
    Ok(if name.is_truthy() { name.to_string() } else { model_name.to_string() })
}

/// The `bool` of a dynamic call (`has_group`, `_is_internal`, ...).
async fn call_bool(recs: &Records, method: &str, args: &[Value]) -> OdooResult<bool> {
    match recs.call(method, args, &Object::new()).await? {
        Ret::Value(value) => Ok(value.is_truthy()),
        _ => Err(OdooError::internal(format!("{method}() did not return a value"))),
    }
}

/// The `get_description(record)` closure of `_make_record_access_error`
/// (ir_access.py:448): if the user has access to the company of the record,
/// add this information in the description to help them to change company.
async fn record_description(
    record: &Records,
    model_description: &str,
    model_name: &str,
    company_related: bool,
    user: &Records,
) -> OdooResult<String> {
    let display_name = record.get("display_name").await?.to_string();
    let id = record.id()?.to_value().py_repr();
    if company_related && record.contains_field("company_id") {
        let company = record.recs("company_id").await?;
        if user.recs("company_ids").await?.contains(&company)? {
            let company_name = company.get("display_name").await?.to_string();
            return Ok(format!("{model_description}, {display_name} ({model_name}: {id}, company={company_name})"));
        }
    }
    Ok(format!("{model_description}, {display_name} ({model_name}: {id})"))
}

/// `res.groups._get_group_definitions` from its registered data form
/// (`{group_id: {"refs": [...], "supersets": [...], "disjoints": [...]}}`):
/// rebuild the `SetDefinitions`.
pub fn set_definitions_from_value(value: &Value) -> OdooResult<SetDefinitions> {
    let object = value
        .as_object()
        .ok_or_else(|| OdooError::internal("res.groups._get_group_definitions did not return a dict"))?;
    let mut entries: Vec<(i64, Object)> = Vec::with_capacity(object.len());
    for (key, info) in object {
        let group_id: i64 = key
            .parse()
            .map_err(|_| OdooError::internal(format!("res.groups._get_group_definitions: bad key {key:?}")))?;
        let info = info
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal(format!("res.groups._get_group_definitions: bad entry {key:?}")))?;
        entries.push((group_id, info));
    }
    SetDefinitions::new(&entries.into_iter().collect())
}

/// `self._get_group_definitions()` -- the dynamic call returns the data dict;
/// rebuild the `SetDefinitions` from it.
async fn set_definitions(recs: &Records) -> OdooResult<SetDefinitions> {
    let value = match recs.call("_get_group_definitions", &[], &Object::new()).await? {
        Ret::Value(value) => value,
        _ => return Err(OdooError::internal("res.groups._get_group_definitions did not return a value")),
    };
    set_definitions_from_value(&value)
}

/// `skip_access(condition)` (ir_access.py:192): when validating an access'
/// domain, don't evaluate 'access' conditions, as those involve other
/// ir.access domains, which should are validated separately.
fn skip_to_access(condition: &DomainCondition) -> Domain {
    let (field_expr, operator, value) = condition_triple(condition);
    if operator == "access" {
        // Python: `Domain(condition.field_expr, '!=', False)`
        return Domain::leaf(&Value::from(field_expr), &v!("!="), &v!(false))
            .expect("Domain(field_expr, '!=', False) is a valid condition");
    }
    if matches!(operator.as_str(), "any" | "not any" | "any!" | "not any!")
        && matches!(value, Value::Array(_) | Value::Tuple(_))
    {
        // Python: `Domain(condition.value).map_conditions(skip_access)` -- a
        // `Domain()` failure (internal operators in the subdomain list) cannot
        // travel out of the sync mapping; the condition is kept unmapped and
        // the failure surfaces at `validate()` (see the status file).
        if let Ok(subdomain) = Domain::new(&value) {
            let subdomain = subdomain.map_conditions(&mut skip_to_access);
            // Python: `Domain(condition.field_expr, condition.operator, subdomain)`
            return Domain::condition(field_expr, operator, CondValue::Domain(Box::new(subdomain)));
        }
    }
    Domain::from(condition.clone())
}

/// The `(field_expr, operator, value)` of a condition: the port's
/// `DomainCondition` fields are crate-private, so the condition is read
/// through its legacy triple (`Domain::from(condition).iter_legacy()`, the
/// single item a condition yields).
fn condition_triple(condition: &DomainCondition) -> (String, String, Value) {
    let legacy = Domain::from(condition.clone()).iter_legacy();
    let parts = legacy.first().and_then(Value::as_slice).unwrap_or_default().to_vec();
    let field_expr = parts.first().map(Value::to_string).unwrap_or_default();
    let operator = parts.get(1).map(Value::to_string).unwrap_or_default();
    let value = parts.get(2).cloned().unwrap_or(null);
    (field_expr, operator, value)
}

/// The tree of a domain, read from its legacy (polish notation) list form --
/// the port's `Domain` AST internals (`NaryDomain::children`, ...) are
/// crate-private (see the status file).
#[derive(Debug)]
enum DomTree {
    True,
    False,
    /// `(field_expr, operator, value)`.
    Cond(String, String, Value),
    Not(Box<DomTree>),
    And(Vec<DomTree>),
    Or(Vec<DomTree>),
    /// Python: `not hasattr(domain, 'OPERATOR')` -- a custom domain.
    Custom,
}

fn dom_tree(domain: &Domain) -> DomTree {
    let items = domain.iter_legacy();
    let mut position = 0;
    parse_dom_tree(&items, &mut position)
}

fn parse_dom_tree(items: &[Value], position: &mut usize) -> DomTree {
    let Some(item) = items.get(*position) else {
        return DomTree::True;
    };
    *position += 1;
    match item {
        Value::Str(text) => match text.as_str() {
            "&" => {
                let left = parse_dom_tree(items, position);
                let right = parse_dom_tree(items, position);
                DomTree::And(vec![left, right])
            }
            "|" => {
                let left = parse_dom_tree(items, position);
                let right = parse_dom_tree(items, position);
                DomTree::Or(vec![left, right])
            }
            "!" => {
                let child = parse_dom_tree(items, position);
                DomTree::Not(Box::new(child))
            }
            // Python: `yield self` -- the custom domain object itself.
            _ => DomTree::Custom,
        },
        parts => {
            let Some(parts) = parts.as_slice().filter(|parts| parts.len() == 3) else {
                return DomTree::True;
            };
            // the legacy forms of Domain.TRUE / Domain.FALSE
            if parts[0].py_eq(&v!(1)) && parts[1].as_str() == Some("=") && parts[2].py_eq(&v!(1)) {
                return DomTree::True;
            }
            if parts[0].py_eq(&v!(0)) && parts[1].as_str() == Some("=") && parts[2].py_eq(&v!(1)) {
                return DomTree::False;
            }
            DomTree::Cond(parts[0].to_string(), parts[1].to_string(), parts[2].clone())
        }
    }
}

/// The `groups_satisfying(domain)` closure of `_get_groups_with_access`
/// (ir_access.py:380): for each 'access' condition, get all the user groups
/// satisfying them, logically combine them.
fn groups_satisfying<'a>(
    tree: &'a DomTree,
    model: &'a Records,
    ir_access: &'a Records,
    operation: &'a str,
    all_groups: &'a Records,
) -> BoxedAccessFuture<'a, Records> {
    Box::pin(async move {
        match tree {
            DomTree::True => Ok(all_groups.clone()),
            DomTree::False => Ok(all_groups.browse(())),
            DomTree::Custom => {
                // Python: `if not hasattr(domain, 'OPERATOR'): return all_groups`
                Ok(all_groups.clone())
            }
            DomTree::Cond(field_expr, operator, value) => {
                debug_assert_eq!(operator, "access", "groups_satisfying expects 'access' conditions only");
                let comodel = model
                    .class()
                    .get_field(field_expr)?
                    .comodel()
                    .unwrap_or_default()
                    .to_string();
                get_groups_with_access(ir_access, &comodel, &value.to_string()).await
            }
            DomTree::Not(child) => {
                let child_groups = groups_satisfying(child, model, ir_access, operation, all_groups).await?;
                Ok(all_groups.difference(&child_groups)?)
            }
            DomTree::And(children) => {
                let mut g = all_groups.clone();
                for child in children {
                    g = g.intersect(&groups_satisfying(child, model, ir_access, operation, all_groups).await?)?;
                }
                Ok(g)
            }
            DomTree::Or(children) => {
                // Python: `groups.browse().union(map(groups_satisfying, domain.children))`
                let mut g = all_groups.browse(());
                for child in children {
                    g = g.union_one(&groups_satisfying(child, model, ir_access, operation, all_groups).await?)?;
                }
                Ok(g)
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::environments::Environment;
    use odoo_orm::registry::Registry;

    /// A registry with a res.partner class (for the domain pre-evaluation).
    fn partner_registry(name: &str) -> Arc<Registry> {
        let mut registry = Registry::init(name, Vec::new());
        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        class.fields.insert("id".into(), FieldDef::id());
        class.fields.insert("name".into(), FieldDef::char("name"));
        registry.set_model("res.partner", Arc::new(class));
        Arc::new(registry)
    }

    fn partner_recs(name: &str) -> Records {
        let env = Environment::detached(partner_registry(name));
        env.model("res.partner")
    }

    #[test]
    fn test_crud_selection_table() {
        // ir_access.py:16 -- 15 combined codes
        assert_eq!(CRUD_SELECTION.len(), 15);
        assert_eq!(CRUD_SELECTION[0], ("crud", "Create, Read, Update, Delete"));
        assert_eq!(CRUD_SELECTION[11], ("c", "Create"));
        assert_eq!(CRUD_SELECTION[14], ("d", "Delete"));
    }

    #[test]
    fn test_in_selection_table() {
        // ir_access.py:34 -- the codes containing each letter of 'crud'
        let read = in_selection_of("read").unwrap();
        for code in ["crud", "cru", "crd", "rud", "cr", "ru", "rd", "r"] {
            assert!(read.contains(&code), "{code} in read");
        }
        assert_eq!(read.len(), 8);
        assert!(!read.contains(&"cu"));
        assert!(!read.contains(&"d"));
        let write = in_selection_of("write").unwrap();
        assert!(write.contains(&"crud") && write.contains(&"u") && write.contains(&"rud"));
        assert!(!write.contains(&"cr"));
        let create = in_selection_of("create").unwrap();
        assert!(create.contains(&"crud") && create.contains(&"c") && create.contains(&"cd"));
        assert!(!create.contains(&"r"));
        let unlink = in_selection_of("unlink").unwrap();
        assert!(unlink.contains(&"crud") && unlink.contains(&"d") && unlink.contains(&"rd"));
        assert!(!unlink.contains(&"ru"));
        // an unknown operation is a KeyError
        assert!(in_selection_of("drop").is_none());
        assert!(in_selection_of("").is_none());
    }

    #[test]
    fn test_operation_name_and_access_error_message() {
        // ir_access.py:41 / :48
        assert_eq!(operation_name("unlink"), Some("delete"));
        assert_eq!(operation_name("read"), Some("read"));
        assert_eq!(operation_name("drop"), None);
        assert_eq!(
            access_error_message("read", "Partners", "res.partner").unwrap(),
            "You are not allowed to access 'Partners' (res.partner) records.",
        );
        assert_eq!(
            access_error_message("unlink", "Partners", "res.partner").unwrap(),
            "You are not allowed to delete 'Partners' (res.partner) records.",
        );
        assert_eq!(access_error_message("drop", "x", "y"), None);
    }

    #[test]
    fn test_join_operation() {
        // the raw join of the flags
        assert_eq!(join_operation(true, true, true, true), "crud");
        assert_eq!(join_operation(false, false, false, false), "");
        assert_eq!(join_operation(true, false, false, true), "cd");
        assert_eq!(join_operation(false, true, false, false), "r");
        assert_eq!(join_operation(false, false, true, false), "u");
    }

    #[test]
    fn test_with_operation() {
        // create() (ir_access.py:219): fill 'operation' from the for_* flags
        let mut vals = vals! {"for_create": true, "for_write": true};
        with_operation(&mut vals);
        assert_eq!(vals.get("operation"), Some(&v!("cu")));

        let mut vals = vals! {"operation": "r", "for_create": true};
        with_operation(&mut vals);
        assert_eq!(vals.get("operation"), Some(&v!("r")), "an explicit operation is kept");

        let mut vals = vals! {"name": "x"};
        with_operation(&mut vals);
        assert!(!vals.contains_key("operation"), "no flag set: no operation");

        let mut vals = vals! {"for_unlink": true, "for_read": true};
        with_operation(&mut vals);
        assert_eq!(vals.get("operation"), Some(&v!("rd")));
    }

    #[test]
    fn test_inverse_for_operations_fallback() {
        // _inverse_for_operations (ir_access.py:170): `... or 'r'`
        let operation = join_operation(true, true, true, true);
        let operation = if operation.is_empty() { "r".to_string() } else { operation };
        assert_eq!(operation, "crud");
        let operation = join_operation(false, false, false, false);
        let operation = if operation.is_empty() { "r".to_string() } else { operation };
        assert_eq!(operation, "r");
    }

    #[test]
    fn test_compute_for_membership() {
        // _compute_for (ir_access.py:158): `access.operation in operations`
        let applies = |operation: &str, target: &str| {
            in_selection_of(target).map(|codes| codes.contains(&operation)).unwrap_or(false)
        };
        assert!(applies("crud", "read"));
        assert!(applies("cu", "write"));
        assert!(!applies("cu", "read"));
        assert!(!applies("r", "unlink"));
        assert!(!applies("", "read"));
    }

    #[tokio::test]
    async fn test_skip_to_access_mapping() {
        // ir_access.py:192 -- plain conditions are kept
        let domain = Domain::new_internal(&v!([v!(["a", "=", "x"])])).unwrap();
        let mapped = domain.map_conditions(&mut skip_to_access);
        assert_eq!(
            Value::from_vec(mapped.iter_legacy()),
            Value::from_vec(vec![v!(["a", "=", "x"])]),
        );

        // an 'access' condition becomes `!= False`
        let domain = Domain::new_internal(&v!([v!(["company_id", "access", "read"])])).unwrap();
        let mapped = domain.map_conditions(&mut skip_to_access);
        let legacy = mapped.iter_legacy();
        let triple = legacy.first().unwrap().as_slice().unwrap();
        assert_eq!(triple[0], v!("company_id"));
        assert_eq!(triple[1], v!("!="));
        assert_eq!(triple[2], v!(false));

        // a subdomain in an 'any' condition is mapped recursively
        let domain = Domain::new_internal(&v!([v!([
            "order_id",
            "any",
            v!([v!(["company_id", "access", "read"])]),
        ])]))
        .unwrap();
        let mapped = domain.map_conditions(&mut skip_to_access);
        let legacy = mapped.iter_legacy();
        let triple = legacy.first().unwrap().as_slice().unwrap();
        assert_eq!(triple[0], v!("order_id"));
        assert_eq!(triple[1], v!("any"));
        let sub = triple[2].as_slice().unwrap();
        let sub_triple = sub.first().unwrap().as_slice().unwrap();
        assert_eq!(sub_triple[1], v!("!="));
        assert_eq!(sub_triple[2], v!(false));

        // a logical combination keeps its structure
        let domain = Domain::condition("company_id", "access", CondValue::from_value(v!("read")))
            .or_(Domain::condition("user_id", "=", CondValue::from_value(v!(1))));
        let mapped = domain.map_conditions(&mut skip_to_access);
        let legacy = mapped.iter_legacy();
        assert_eq!(legacy[0], v!("|"));
        let left = legacy[1].as_slice().unwrap();
        assert_eq!(left[1], v!("!="));
        let right = legacy[2].as_slice().unwrap();
        assert_eq!(right[1], v!("="));
    }

    #[test]
    fn test_dom_tree_parse() {
        // the legacy form is read into a tree
        let domain = Domain::condition("a", "=", CondValue::from_value(v!(1)))
            .and_(Domain::condition("b", "!=", CondValue::from_value(v!(2))));
        match dom_tree(&domain) {
            DomTree::And(children) => {
                assert_eq!(children.len(), 2);
                assert!(matches!(&children[0], DomTree::Cond(field, op, _) if field == "a" && op == "="));
                assert!(matches!(&children[1], DomTree::Cond(field, op, _) if field == "b" && op == "!="));
            }
            other => panic!("expected an AND tree, got {other:?}"),
        }
        // TRUE / FALSE leaves
        assert!(matches!(dom_tree(&Domain::true_()), DomTree::True));
        assert!(matches!(dom_tree(&Domain::false_()), DomTree::False));
        // a NOT -- on a dotted field (a plain '=' inverts into '!=', like
        // Python's DomainCondition.__invert__)
        let domain = Domain::condition("partner_id.name", "=", CondValue::from_value(v!(1))).not();
        match dom_tree(&domain) {
            DomTree::Not(child) => {
                assert!(matches!(&*child, DomTree::Cond(field, op, _) if field == "partner_id.name" && op == "="))
            }
            other => panic!("expected a NOT tree, got {other:?}"),
        }
        // a plain '=' inverts (Python: DomainCondition.__invert__)
        let domain = Domain::condition("a", "=", CondValue::from_value(v!(1))).not();
        match dom_tree(&domain) {
            DomTree::Cond(field, op, _) => {
                assert_eq!((field.as_str(), op.as_str()), ("a", "!="));
            }
            other => panic!("expected a condition, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn test_preevaluate_domain() {
        // ir_access.py:298 -- a valid literal is evaluated and optimized (the
        // BASIC optimization normalizes '=' into 'in', like Python's
        // @operator_optimization(['=', '!=']))
        let partner = partner_recs("ir_access_preevaluate");
        let domain = preevaluate_domain("[('name', '=', 'x')]", &partner).await;
        match domain {
            AccessDomain::Domain(domain) => assert_eq!(
                Value::from_vec(domain.iter_legacy()),
                Value::from_vec(vec![v!(["name", "in", v!(["x"])])]),
            ),
            other => panic!("expected a pre-evaluated domain, got {other:?}"),
        }
        // a string that is not a literal is kept (Python catches ValueError)
        let domain = preevaluate_domain("this is not a literal", &partner).await;
        match domain {
            AccessDomain::Str(text) => assert_eq!(text, "this is not a literal"),
            other => panic!("expected the raw string, got {other:?}"),
        }
        // an empty domain is TRUE
        let domain = preevaluate_domain("   ", &partner).await;
        assert!(matches!(domain, AccessDomain::Domain(d) if d.is_true()));
    }

    #[test]
    fn test_access_info_wire_shape() {
        // the registered form of _get_all_access: [id, group_id, operation, domain]
        let info = AccessInfo {
            id: 7,
            group_id: None,
            operation: "crud".to_string(),
            domain: AccessDomain::Str("[('name', '=', 'x')]".to_string()),
        };
        assert_eq!(access_info_value(&info), v!([7, false, "crud", "[('name', '=', 'x')]"]));
        let info = AccessInfo {
            id: 9,
            group_id: Some(3),
            operation: "r".to_string(),
            domain: AccessDomain::Domain(Domain::new_internal(&v!([v!(["company_id", "!=", false])])).unwrap()),
        };
        assert_eq!(
            access_info_value(&info),
            v!([9, 3, "r", v!([v!(["company_id", "!=", false])])])
        );
    }

    #[test]
    fn test_compute_sql_helpers() {
        // the compute_sql bodies (not carried by FieldDef, kept for the
        // correspondence)
        let registry = partner_registry("ir_access_compute_sql");
        let env = Environment::null_cursor(registry);
        let partner = env.model("res.partner");
        let query = odoo_orm::query::Query::from_table(
            "res_partner",
            odoo_tools::sql::SQL::identifier("res_partner").unwrap(),
        )
        .unwrap();
        let table = odoo_orm::query::TableSQL::new("r".to_string(), Some(partner), query);
        let sql = compute_sql_kind(&table).unwrap();
        assert!(sql.sql_tuple().0.contains("CASE WHEN"));
        assert!(sql.sql_tuple().0.contains("group_id"));
        let sql = compute_sql_is_standard(&table).unwrap();
        assert!(sql.sql_tuple().0.contains("ir_model_data"));
        let sql = compute_sql_for(&table, "read").unwrap();
        assert!(sql.sql_tuple().0.contains("IN"));
        // an unknown operation is a KeyError
        assert!(compute_sql_for(&table, "drop").is_err());
    }

    #[test]
    fn test_registered_methods_match_the_python_file() {
        let ir_access = IrAccess;
        let names: Vec<&str> = ir_access.methods().iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_compute_kind",
                "_compute_is_standard",
                "_compute_for",
                "_inverse_for_operations",
                "_check_model_name",
                "_check_domain",
                "create",
                "write",
                "unlink",
                "_clear_caches",
                "customize",
                "_get_all_access",
                "_get_access_context",
                "_eval_context",
                "_make_model_access_error",
                "_get_groups_with_access",
                "_make_record_access_error",
                "_get_failed_accesses",
            ]
        );
        // the ormcache of _get_all_access (ir_access.py:282)
        let methods = ir_access.methods();
        let get_all = methods.iter().find(|m| m.name == "_get_all_access").unwrap();
        assert!(get_all.flags.ormcache.is_some());
        // the constrains of _check_domain (ir_access.py:185)
        let check = methods.iter().find(|m| m.name == "_check_domain").unwrap();
        assert!(!check.flags.constrains.is_empty());
    }

    #[test]
    fn test_fields_match_the_python_file() {
        let fields = IrAccess.fields();
        let names: Vec<String> = fields.iter().map(|f| f.name.clone()).collect();
        assert_eq!(
            names,
            vec![
                "name",
                "active",
                "model_id",
                "group_id",
                "operation",
                "domain",
                "kind",
                "is_standard",
                "for_read",
                "for_write",
                "for_create",
                "for_unlink",
                "note",
            ]
        );
        // the compute_sudo of the computed fields (ir_access.py:85, :91)
        let kind = fields.iter().find(|f| f.name == "kind").unwrap();
        assert_eq!(kind.compute_sudo, Some(true));
        let for_read = fields.iter().find(|f| f.name == "for_read").unwrap();
        assert_eq!(for_read.compute_sudo, Some(false));
    }
}
