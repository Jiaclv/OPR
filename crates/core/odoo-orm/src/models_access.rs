//! Port of `odoo/orm/models.py` lines 199-225 and 3445-3658 — the access
//! checks of `BaseModel`: `get_public_method`, `check_access`, `has_access`,
//! `_filtered_access`, `__check_access_fill_cache`, `_check_access`,
//! `_access_domain` and `_make_access_error_message` (unit: orm-access).
//!
//! The access checks read the permissions of the current user from the
//! `ir.access` model (`base/models/ir_access.py`, a base addon): the calls
//! run through the dynamic dispatcher (`env.try_model("ir.access").call(..)`)
//! like every model-to-model call, with the wire shapes documented at the
//! call sites. The control flow around them — the superuser bypass, the
//! read-access cache of the transaction (`env._access_cache`), the batched
//! cache filling and the filtering — is ported in full.
//!
//! The `IN_SELECTION` table the operation argument is checked against is
//! reproduced from the base addon (it is a plain constant, and the assert on
//! it runs before any base-addon model is needed).

use std::collections::HashMap;
use std::sync::Arc;

use once_cell::sync::Lazy;
use odoo::prelude::*;
use odoo_tools::safe_eval::_UNSAFE_ATTRIBUTES;

use crate::domains::{CondValue, Domain, NaryDomain};
use crate::environments::{AccessContext, CacheKey};
use crate::fields::BoxedFieldFuture;
use crate::identifiers::Id;
use crate::method::{Method, Params, Ret};
use crate::records::Records;

/// `CRUD_SELECTION` (base/models/ir_access.py:16): the combined-operation
/// codes of the `ir.access` `operation` selection. The model itself is a
/// base addon; the port reproduces the constant the access domains are keyed
/// with.
pub static CRUD_SELECTION: Lazy<Vec<(&'static str, &'static str)>> = Lazy::new(|| {
    vec![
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
    ]
});

/// `IN_SELECTION` (base/models/ir_access.py:34): for each of the four access
/// operations, the combined codes that include it (Python builds frozensets;
/// the port keeps the code list in `CRUD_SELECTION` order — membership only).
pub static IN_SELECTION: Lazy<Vec<(&'static str, Vec<&'static str>)>> = Lazy::new(|| {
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
});

/// The combined codes an operation maps to in [`IN_SELECTION`], or `None`
/// when the operation is invalid (Python asserts and raises).
fn in_selection(operation: &str) -> Option<&'static Vec<&'static str>> {
    IN_SELECTION.iter().find(|(op, _)| *op == operation).map(|(_, codes)| codes)
}

/// `get_public_method(model, name)` (models.py:199): get the public method
/// ``name`` of the model, raising when it does not exist or is not
/// accessible. Accessible methods are public (in the sense that Python
/// defined it: not prefixed with `_`) and are not decorated with
/// `@api.private`.
///
/// Module-level in Python (not a method of `BaseModel`); the canonical port
/// of the RPC-layer check — `odoo-service/src/model.rs` carries a local copy
/// that the integrator replaces with this one.
pub fn get_public_method(model: &Records, name: &str) -> OdooResult<Arc<Method>> {
    // Python: `assert isinstance(model, BaseModel)` — the type system.
    let e = format!(
        "Private methods (such as '{}.{}') cannot be called remotely.",
        model.model_name(),
        name,
    );
    // Python: `if name.startswith('_') or name in _UNSAFE_ATTRIBUTES: raise AccessError(e)`
    if name.starts_with('_') || _UNSAFE_ATTRIBUTES.contains(&name) {
        return Err(OdooError::access(e));
    }
    // Python: `method = getattr(cls, name, None)`; a method that does not
    // exist raises `AttributeError("The method '<model>.<name>' does not exist")`
    let chain = match model.class().method_chain(name) {
        Some(chain) if !chain.is_empty() => Arc::clone(chain),
        _ => {
            return Err(OdooError::internal(format!(
                "The method '{}.{}' does not exist",
                model.model_name(),
                name,
            )));
        }
    };
    // Python: `if method == getattr(model, name, None)` — classmethods and
    // staticmethods cannot be called remotely; dropped (the port's calling
    // convention has no classmethod/staticmethod distinction).
    // Python: walk the MRO and refuse any `_api_private` implementation —
    // the port walks the whole method chain of the name.
    for method in chain.0.iter() {
        if method.flags.private_ {
            return Err(OdooError::access(e));
        }
    }
    // Python: `return method` — the most-derived implementation.
    Ok(Arc::clone(chain.get(0).expect("non-empty chain")))
}

impl Records {
    //
    // The read-access cache of the transaction
    // (`env._access_cache[self._name]`, environments.py:215).
    //

    /// `_access_context` (environments.py:210 + ir_access.py:308): the context
    /// values the access caches depend on — the uid and the allowed company
    /// ids. (`ir.access._get_access_context()` is a base-addon method; the
    /// port reproduces its single yield,
    /// `tuple(env.context.get('allowed_company_ids', ()))`.)
    fn access_context(&self) -> AccessContext {
        let companies = self
            .env()
            .context()
            .get("allowed_company_ids")
            .and_then(Value::as_slice)
            .map(<[Value]>::to_vec)
            .unwrap_or_default();
        CacheKey::of(&Value::from_vec([Value::from(self.env().uid()), Value::from_vec(companies)]))
    }

    /// The read-access cache of this model (`env._access_cache[self._name]`):
    /// a copy of it. Python's dict is shared; the transaction data sits
    /// behind a lock, so mutations go back through
    /// [`Records::set_access_cache`].
    fn access_cache(&self) -> OdooResult<HashMap<Id, bool>> {
        let key = self.access_context();
        let mut data = self.env().transaction().lock();
        Ok(data
            .access_read
            .entry(key)
            .or_default()
            .get(self.model_name())
            .cloned()
            .unwrap_or_default())
    }

    /// Write the read-access cache of this model back
    /// (`env._access_cache[self._name] = cache` in effect).
    fn set_access_cache(&self, cache: HashMap<Id, bool>) {
        let key = self.access_context();
        let mut data = self.env().transaction().lock();
        data.access_read.entry(key).or_default().insert(self.model_name().to_string(), cache);
    }

    //
    // The access checks (models.py:3445-3658).
    //

    /// `check_access(operation)` (models.py:3445): verify that the current
    /// user is allowed to perform ``operation`` on all the records in
    /// ``self``. The method raises an `AccessError` if the operation is
    /// forbidden on the model in general, or on any record in ``self``.
    ///
    /// In particular, when ``self`` is empty, the method checks whether the
    /// current user has some permission to perform ``operation`` on the model
    /// in general (e.g. `records.browse().check_access(operation)`).
    pub async fn check_access(&self, operation: &str) -> OdooResult<()> {
        if self.has_access(operation).await? {
            return Ok(());
        }
        let inaccessible = self.difference(&self.filtered_access(operation).await?)?;
        let domain = self.access_domain(operation).await?;
        // Python: `raise inaccessible._make_access_error_message(operation, domain)`
        Err(inaccessible.make_access_error_message(operation, &domain).await?)
    }

    /// `has_access(operation)` (models.py:3466): return whether the current
    /// user is allowed to perform ``operation`` on all the records in
    /// ``self``. The method is fully consistent with
    /// [`Records::check_access`] but returns a boolean instead.
    pub async fn has_access(&self, operation: &str) -> OdooResult<bool> {
        if self.env().su() {
            return Ok(true);
        }

        let origin = self.origin();

        // check the records for read access
        if operation == "read" && !origin.is_empty() {
            let mut access = self.access_cache()?;
            // Python: `all(map(access.get, origin._ids))` — a missing entry is
            // falsy like `False`.
            if origin.ids().iter().all(|id| access.get(id).copied().unwrap_or(false)) {
                return Ok(true);
            }
            let domain = self.access_domain(operation).await?;
            origin.check_access_fill_cache(&mut access, &domain).await?;
            self.set_access_cache(access.clone());
            // Python: `all(map(access.__getitem__, origin._ids))` — the fill
            // guarantees every id is present; a missing one counts as `False`.
            return Ok(origin.ids().iter().all(|id| access.get(id).copied().unwrap_or(false)));
        }

        // resolve the 'access' operator if just checking model access
        // so that a rule `('order_id', 'access', 'read')` may become false
        if origin.is_empty() {
            let mut access = self.access_cache()?;
            if operation == "read" {
                // Python: `if isinstance(result := access.get(0), bool): return result`
                if let Some(result) = access.get(&Id::Db(0)).copied() {
                    return Ok(result);
                }
            }
            let domain = self.access_domain(operation).await?;
            let sudoed = self.sudo(true);
            let domain = optimize_access_conditions(&domain, &sudoed).await?;
            let result = !domain.is_false();
            if operation == "read" {
                access.insert(Id::Db(0), result);
                self.set_access_cache(access);
            }
            return Ok(result);
        }

        // check the records for other access
        let domain = self.access_domain(operation).await?;
        if domain.is_false() {
            return Ok(false);
        }
        if domain.is_true() {
            return Ok(true);
        }
        let filtered = origin
            .sudo(true)
            .with_context(vals! {"active_test": false})
            .filtered_domain(&domain)
            .await?;
        // Python: `origin == origin.sudo()...filtered_domain(domain)` —
        // recordset equality compares the ids as sets, whatever the
        // environment (the port's `PartialEq` is stricter, so the ids are
        // compared through `py_cmp`).
        Ok(matches!(origin.py_cmp(&filtered)?, Some(std::cmp::Ordering::Equal)))
    }

    /// `_filtered_access(operation)` (models.py:3508): return the subset of
    /// ``self`` for which the current user is allowed to perform
    /// ``operation``. The method is fully equivalent to
    /// `self.filtered(lambda record: record.has_access(operation))`.
    pub async fn filtered_access(&self, operation: &str) -> OdooResult<Records> {
        if self.env().su() || self.is_empty() {
            // su or empty
            return Ok(self.clone());
        }

        let origin = self.origin();
        let origin_is_self = self.ids().iter().all(Id::is_truthy);

        if operation == "read" && !origin.is_empty() {
            let mut access = self.access_cache()?;
            if origin.ids().iter().all(|id| access.get(id).copied().unwrap_or(false)) {
                return Ok(self.clone());
            }
            let domain = self.access_domain(operation).await?;
            origin.check_access_fill_cache(&mut access, &domain).await?;
            self.set_access_cache(access.clone());
            if domain.is_true() {
                return Ok(self.clone());
            }
            if domain.is_false() {
                return Ok(self.browse(()));
            }
            if !origin_is_self {
                // we have some new ids: Python
                // `not (id_ := rec._origin.id) or access.get(id_)` — new
                // records (no origin id) are always accessible
                return self
                    .filtered(|rec| {
                        let access = access.clone();
                        Box::pin(async move {
                            Ok(match rec.ids().first().and_then(Id::origin) {
                                None | Some(0) => true,
                                Some(id_) => access.get(&Id::Db(id_)).copied().unwrap_or(false),
                            })
                        })
                    })
                    .await;
            }
            return self
                .filtered(|rec| {
                    let access = access.clone();
                    Box::pin(async move {
                        Ok(rec
                            .ids()
                            .first()
                            .map(|id| access.get(id).copied().unwrap_or(false))
                            .unwrap_or(false))
                    })
                })
                .await;
        }

        let domain = self.access_domain(operation).await?;
        if domain.is_false() {
            return Ok(self.browse(()));
        }
        if origin.is_empty() || domain.is_true() {
            return Ok(self.clone());
        }
        let accessible = origin
            .sudo(true)
            .with_context(vals! {"active_test": false})
            .filtered_domain(&domain)
            .await?
            .with_env(self.env().clone());
        if !origin_is_self {
            // we have some new ids: Python `{False, *accessible._ids}` — the
            // port stands Python's `False` for the new ids without origin
            // (`None`).
            let mut accessible_ids: std::collections::HashSet<Option<i64>> =
                accessible.ids().iter().map(Id::as_i64).collect();
            accessible_ids.insert(None);
            return self
                .filtered(|rec| {
                    let accessible_ids = accessible_ids.clone();
                    Box::pin(async move {
                        Ok(accessible_ids.contains(&rec.ids().first().and_then(Id::origin)))
                    })
                })
                .await;
        }
        Ok(accessible)
    }

    /// `__check_access_fill_cache(access, domain)` (models.py:3544): fill the
    /// access cache for the records of ``self``.
    pub(crate) async fn check_access_fill_cache(
        &self,
        access: &mut HashMap<Id, bool>,
        domain: &Domain,
    ) -> OdooResult<()> {
        // Select records: we get unknown ids and recheck forbidden ids.
        // Python chains the prefetch ids in; the port keeps no separate
        // prefetch sequence on recordsets (see `models_recordset.rs`), so the
        // ids to check are the recordset's own ids.
        let ids_to_check: Vec<Id> = {
            let mut seen = std::collections::HashSet::new();
            self.ids()
                .iter()
                .filter(|id| !access.get(*id).copied().unwrap_or(false))
                .filter(|id| seen.insert((*id).clone()))
                .cloned()
                .collect()
        };
        let mut records = self.browse(ids_to_check).sudo(true).with_context(vals! {"active_test": false});

        // Check access
        let accessible = match records.filtered_domain(domain).await {
            Ok(accessible) => accessible,
            Err(err) if matches!(err, OdooError::MissingError(_)) => {
                // Python: `existing = records.exists()`; the missing ids that
                // intersect the initial ones re-raise the error, the others
                // are dropped from the check.
                let existing = records.exists().await?;
                let existing_ids: std::collections::HashSet<Id> = existing.ids().iter().cloned().collect();
                let initial_ids: std::collections::HashSet<Id> = self.ids().iter().cloned().collect();
                let intersects = records
                    .ids()
                    .iter()
                    .any(|id| !existing_ids.contains(id) && initial_ids.contains(id));
                if intersects {
                    return Err(err);
                }
                // Python: `records = existing; accessible = records.filtered_domain(domain)`
                records = existing;
                records.filtered_domain(domain).await?
            }
            Err(err) => return Err(err),
        };

        // Update the cache
        if accessible.len() == records.len() {
            // Python: `access.update(dict.fromkeys(records._ids, True))`
            for id in records.ids() {
                access.insert(id.clone(), true);
            }
        } else {
            let accessible_ids: std::collections::HashSet<&Id> = accessible.ids().iter().collect();
            for id in records.ids() {
                access.insert(id.clone(), accessible_ids.contains(id));
            }
        }
        Ok(())
    }

    /// `_check_access(operation)` (models.py:3578, deprecated: "Since 20.0,
    /// use Model._access_domain instead"): return `None` if the current user
    /// has permission to perform ``operation`` on the records ``self``.
    /// Otherwise, return the forbidden records and the security domain —
    /// Python returns `(records, function)` where the function creates the
    /// corresponding exception; the port cannot return a callable, so the
    /// caller builds the error with
    /// [`Records::make_access_error_message`]`(operation, &domain)`.
    pub async fn check_access_deprecated(&self, operation: &str) -> OdooResult<Option<(Records, Domain)>> {
        let domain = self.access_domain(operation).await?;
        if domain.is_false() {
            return Ok(Some((self.clone(), domain)));
        }

        let origin = self.origin();
        // Python: `if origin and domain and ...` — a domain is falsy only
        // when it is TRUE (models.py:362, `__bool__`).
        if !origin.is_empty() && !domain.is_true() {
            let filtered = origin
                .sudo(true)
                .with_context(vals! {"active_test": false})
                .filtered_domain(&domain)
                .await?;
            let forbidden = origin.difference(&filtered)?;
            if !forbidden.is_empty() {
                return Ok(Some((forbidden, domain)));
            }
        }
        Ok(None)
    }

    /// `_access_domain(operation)` (models.py:3605): get the security domain
    /// for the given operation — the domain that determines on which records
    /// of this model the current user is allowed to perform ``operation``.
    /// The domain comes from the permissions and restrictions that apply to
    /// the current user.
    ///
    /// Python caches the result with `@api.ormcache('operation',
    /// 'self.env._access_context')` — the registered method carries the same
    /// flags; the dispatcher's ormcache wrapper (orm/cache.py) owns the
    /// caching.
    pub fn access_domain<'a>(&'a self, operation: &'a str) -> BoxedFieldFuture<'a, Domain> {
        // Box::pin cuts the async cycle: the access domain of a parent model
        // (an `_inherits` parent) recurses into `access_domain` again.
        Box::pin(self.access_domain_inner(operation))
    }

    async fn access_domain_inner(&self, operation: &str) -> OdooResult<Domain> {
        let Some(operations) = in_selection(operation) else {
            // Python: `assert operation in IN_SELECTION, ...`
            let expected = IN_SELECTION
                .iter()
                .map(|(op, _)| format!("{op:?}"))
                .collect::<Vec<_>>()
                .join(", ");
            return Err(OdooError::internal(format!(
                "Invalid access operation {operation:?} (expected {expected})"
            )));
        };
        let _ = operations;

        // collect permissions and restrictions
        let mut permissions: Vec<Domain> = Vec::new();
        let mut restrictions: Vec<Domain> = Vec::new();

        // add access for parent models as restrictions. Python gates this on
        // `self._check_inherits_access`, which defaults to `True` on
        // BaseModel (models.py:463) and is not overridden in the port's data.
        for (parent_model_name, parent_field_name) in self.class().inherits() {
            let domain = self.model(parent_model_name).access_domain(operation).await?;
            if domain.is_false() {
                return Ok(Domain::false_());
            }
            // Python: `Domain(parent_field_name, 'any', domain)`
            restrictions.push(Domain::condition(
                parent_field_name.clone(),
                "any",
                CondValue::Domain(Box::new(domain)),
            ));
        }

        // Python: `IrAccess = self.env['ir.access']` — a dynamic model lookup
        // (`KeyError` when the base addon did not build the model); its
        // methods run through the dispatcher like every model-to-model call.
        let ir_access = self.env().try_model("ir.access")?;

        // Python: `group_ids = {*self.env.user._get_group_ids(), False}` —
        // False is included to catch global rules (the port stands `None` for
        // it); the `res.users` method is called dynamically and returns the
        // group ids as a list.
        let user_group_ids = match self.env().user().call("_get_group_ids", &[], &Object::new()).await? {
            Ret::Value(value) => value,
            _ => return Err(OdooError::internal("res.users._get_group_ids did not return a value")),
        };
        let mut group_ids: std::collections::HashSet<Option<i64>> = user_group_ids
            .as_slice()
            .map(|ids| ids.iter().map(|id| id.as_i64()).collect())
            .unwrap_or_default();
        group_ids.insert(None);

        // some domains have been pre-evaluated, evaluate only if needed
        // (Python: `eval_context = None`, built on the first string domain)
        let mut eval_context: Option<Object> = None;
        // Python: `for access in IrAccess._get_all_access().get(self._name, ())`
        // — the wire shape of `_get_all_access` is
        // `{model_name: [[id, group_id, operation, domain], ...]}`; `group_id`
        // travels as `false` when unset, and `domain` as the legacy list of
        // the pre-evaluated `Domain`, or as the raw string Python kept when
        // the pre-evaluation failed.
        let all_access = match ir_access.call("_get_all_access", &[], &Object::new()).await? {
            Ret::Value(value) => value,
            _ => return Err(OdooError::internal("ir.access._get_all_access did not return a value")),
        };
        let malformed = || OdooError::internal("ir.access._get_all_access: malformed access info");
        let accesses = all_access.as_object().and_then(|by_model| by_model.get(self.model_name()));
        for access in accesses.and_then(Value::as_slice).unwrap_or(&[]) {
            let parts = access.as_slice().ok_or_else(malformed)?;
            let [id, group_value, operation_value, domain_value] = parts else {
                return Err(malformed());
            };
            let _ = id;
            // Python: `access.group_id` — `false` (unset) stands for Python's
            // `False`, an `Int` for a real group id.
            let group_id = match group_value {
                Value::Bool(false) | Value::Null => None,
                value => Some(value.as_i64().ok_or_else(malformed)?),
            };
            let operation = operation_value.as_str().ok_or_else(malformed)?;
            if !operations.contains(&operation) || !group_ids.contains(&group_id) {
                continue;
            }
            // Python: `domain = access.domain; if not isinstance(domain, Domain): ...`
            let domain = match domain_value {
                Value::Array(_) => Domain::new(domain_value)?,
                Value::Str(domain_str) => {
                    if eval_context.is_none() {
                        // Python: `eval_context = IrAccess._eval_context()`
                        eval_context = Some(match ir_access.call("_eval_context", &[], &Object::new()).await? {
                            Ret::Value(Value::Object(context)) => context,
                            _ => return Err(malformed()),
                        });
                    }
                    let evaluated = odoo_tools::safe_eval::safe_eval(domain_str, eval_context.as_mut(), "eval", None)?;
                    Domain::new(&evaluated)?
                }
                other => {
                    return Err(OdooError::internal(format!(
                        "ir.access._get_all_access: unsupported domain {}",
                        other.py_repr()
                    )))
                }
            };
            // Python: `if access.group_id: permissions.append(domain) else: restrictions.append(domain)`
            if matches!(group_id, Some(id) if id != 0) {
                permissions.push(domain);
            } else {
                restrictions.push(domain);
            }
        }
        // Python: `return Domain.OR(permissions) & Domain.AND(restrictions)`
        Ok(Domain::or_all(permissions).and_(Domain::and_all(restrictions)))
    }

    /// `_make_access_error_message(operation, domain)` (models.py:3651):
    /// create the access error for the given operation.
    ///
    /// Python *returns* the `AccessError` object; the port returns it as the
    /// error value the callers raise. The message is built by the `ir.access`
    /// model of the base addon, called dynamically: the methods return the
    /// message string, the port wraps it in `OdooError::access`. (Python's
    /// `_make_record_access_error` passes the recordset; over the wire the
    /// call carries `(model_name, ids, operation)`, and the `context`
    /// attribute Python attaches to the exception is not carried — see the
    /// porting status.)
    pub async fn make_access_error_message(&self, operation: &str, domain: &Domain) -> OdooResult<OdooError> {
        let ir_access = self.env().try_model("ir.access")?;
        let message = if domain.is_false() {
            // Python: `self.env['ir.access']._make_model_access_error(self._name, operation)`
            let args = [Value::from(self.model_name()), Value::from(operation)];
            match ir_access.call("_make_model_access_error", &args, &Object::new()).await? {
                Ret::Value(message) => message,
                _ => return Err(OdooError::internal("ir.access._make_model_access_error did not return a message")),
            }
        } else {
            // Python: `self.env['ir.access']._make_record_access_error(self, operation)`
            let ids = self.ids().iter().map(Id::to_value).collect::<Vec<_>>();
            let args = [Value::from(self.model_name()), Value::from_vec(ids), Value::from(operation)];
            match ir_access.call("_make_record_access_error", &args, &Object::new()).await? {
                Ret::Value(message) => message,
                _ => return Err(OdooError::internal("ir.access._make_record_access_error did not return a message")),
            }
        };
        Ok(match message {
            Value::Str(message) => OdooError::access(message),
            other => {
                return Err(OdooError::internal(format!(
                    "ir.access did not return an access error message: {}",
                    other.py_repr()
                )))
            }
        })
    }
}

/// `domain.map_conditions(lambda cond: cond.optimize_dynamic(self.sudo())
/// if cond.operator == 'access' else cond)` (models.py:3492): the port's
/// `Domain::map_conditions` is synchronous while `optimize_dynamic` is async,
/// so the same traversal is spelled out here.
fn optimize_access_conditions<'a>(domain: &'a Domain, model: &'a Records) -> BoxedFieldFuture<'a, Domain> {
    // Box::pin cuts the async cycle: the walk recurses into itself.
    Box::pin(optimize_access_conditions_inner(domain, model))
}

async fn optimize_access_conditions_inner(domain: &Domain, model: &Records) -> OdooResult<Domain> {
    match domain {
        Domain::Condition(condition) if condition.operator == "access" => {
            Domain::from(condition.clone()).optimize_dynamic(model).await
        }
        Domain::Bool(_) | Domain::Custom(_) | Domain::Condition(_) => Ok(domain.clone()),
        Domain::Not(not) => Ok(Domain::not_of(optimize_access_conditions(&not.child, model).await?)),
        Domain::Nary(nary) => {
            let mut children = Vec::with_capacity(nary.children.len());
            for child in &nary.children {
                children.push(optimize_access_conditions(child, model).await?);
            }
            Ok(NaryDomain::apply(nary.kind, children))
        }
    }
}

// ---------------------------------------------------------------------------
// The registered methods (docs/ORM_DESIGN.md §5).
// ---------------------------------------------------------------------------

crate::method! {
    /// `check_access(operation)` (models.py:3445).
    pub async fn check_access(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operation: String = p.get("operation", String::new())?;
        p.done()?;
        recs.check_access(&operation).await?;
        Ok(Ret::None)
    }

    /// `has_access(operation)` (models.py:3466).
    pub async fn has_access(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operation: String = p.get("operation", String::new())?;
        p.done()?;
        let allowed = recs.has_access(&operation).await?;
        Ok(Ret::Value(Value::from(allowed)))
    }

    /// `_filtered_access(operation)` (models.py:3508).
    pub async fn _filtered_access(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operation: String = p.get("operation", String::new())?;
        p.done()?;
        let accessible = recs.filtered_access(&operation).await?;
        Ok(Ret::Records(accessible))
    }

    /// `_check_access(operation)` (models.py:3578, deprecated). Python
    /// returns `(records, function)` or `None`; the port cannot return a
    /// callable, so the serializable form is `null` for `None`, else
    /// `[forbidden_ids, domain]` — the domain the caller builds the error
    /// with (`_make_access_error_message`).
    pub async fn _check_access(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operation: String = p.get("operation", String::new())?;
        p.done()?;
        Ok(match recs.check_access_deprecated(&operation).await? {
            None => Ret::Value(Value::Bool(false)),
            Some((forbidden, domain)) => {
                let ids = forbidden.origin_ids().iter().map(Id::to_value).collect::<Vec<_>>();
                Ret::Value(v!([Value::from_vec(ids), Value::from_vec(domain.iter_legacy())]))
            }
        })
    }

    /// `_access_domain(operation)` (models.py:3605): Python returns a
    /// `Domain` — a list subclass — so the port returns its legacy list form.
    pub async fn _access_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operation: String = p.get("operation", String::new())?;
        p.done()?;
        let domain = recs.access_domain(&operation).await?;
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }

    /// `_make_access_error_message(operation, domain)` (models.py:3651):
    /// Python returns the `AccessError` object; the port cannot return an
    /// exception, so the registered form *raises* it (the callers all do
    /// `raise self._make_access_error_message(...)`).
    pub async fn _make_access_error_message(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operation: String = p.get("operation", String::new())?;
        let domain: Vec<Value> = p.get("domain", Vec::new())?;
        p.done()?;
        let domain = Domain::and_values(&v!(domain))?;
        Err(recs.make_access_error_message(&operation, &domain).await?)
    }
}

/// The base methods of this module, for [`crate::models::base_model_methods`].
pub fn base_methods() -> Vec<Method> {
    vec![
        Method::new("check_access", check_access).private(),
        Method::new("has_access", has_access),
        Method::new("_filtered_access", _filtered_access),
        Method::new("_check_access", _check_access),
        // Python: `@api.model @api.ormcache('operation', 'self.env._access_context')`
        Method::new("_access_domain", _access_domain)
            .model()
            .ormcache("default", &["operation", "self.env._access_context"]),
        Method::new("_make_access_error_message", _make_access_error_message),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::environments::Environment;
    use crate::fields::FieldDef;
    use crate::method::{BoxedMethod, MethodCtx, MethodFn};
    use crate::model_class::{MethodChain, ModelClass, ModelMeta};
    use crate::registry::Registry;

    /// A method body for the test chains; it never runs.
    fn dummy<'a>(_recs: &'a Records, _args: &'a [Value], _kwargs: &'a Object, _cx: &'a mut MethodCtx)
        -> BoxedMethod<'a>
    {
        Box::pin(async { Ok(Ret::None) })
    }
    const DUMMY: MethodFn = dummy;

    /// A registry with a res.partner class carrying public/private methods.
    fn test_registry(name: &str) -> Arc<Registry> {
        let mut registry = Registry::init(name, Vec::new());
        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        class.fields.insert("id".into(), FieldDef::id());
        // the base method chains, so the registered forms resolve
        let mut chains: indexmap::IndexMap<String, Vec<Method>> = indexmap::IndexMap::new();
        for method in crate::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for (name, methods) in chains {
            class.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
        }
        class.methods.insert(
            "public_plain".into(),
            Arc::new(MethodChain::from_methods(vec![Method::new("public_plain", DUMMY)])),
        );
        class.methods.insert(
            "public_model".into(),
            Arc::new(MethodChain::from_methods(vec![Method::new("public_model", DUMMY).model()])),
        );
        class.methods.insert(
            "_private".into(),
            Arc::new(MethodChain::from_methods(vec![Method::new("_private", DUMMY)])),
        );
        // a chain whose base implementation is private, like an `@api.private`
        // method reached through the MRO
        class.methods.insert(
            "mixed".into(),
            Arc::new(MethodChain::from_methods(vec![
                Method::new("mixed", DUMMY),
                Method::new("mixed", DUMMY).private(),
            ])),
        );
        registry.set_model("res.partner", Arc::new(class));
        Arc::new(registry)
    }

    fn unwrap_err<T>(result: OdooResult<T>) -> OdooError {
        match result {
            Ok(_) => panic!("expected an error"),
            Err(err) => err,
        }
    }

    #[test]
    fn test_in_selection_table() {
        // the codes that include each letter of 'crud' (ir_access.py:34)
        let read = in_selection("read").unwrap();
        for code in ["crud", "cru", "crd", "rud", "cr", "ru", "rd", "r"] {
            assert!(read.contains(&code), "{code} in read");
        }
        assert_eq!(read.len(), 8);
        assert_eq!(in_selection("create").unwrap().len(), 8);
        assert_eq!(in_selection("unlink").unwrap().len(), 8);
        assert_eq!(in_selection("write").unwrap().len(), 8);
        assert!(in_selection("write").unwrap().contains(&"u"));
        // an invalid operation is refused
        assert!(in_selection("drop").is_none());
        assert!(in_selection("").is_none());
    }

    #[test]
    fn test_get_public_method() {
        let env = Environment::detached(test_registry("test_access_gpm"));
        let recs = env.model("res.partner").browse(vec![1_i64, 2]);
        // public methods pass, with their flags
        let method = get_public_method(&recs, "public_plain").unwrap();
        assert!(!method.flags.model);
        let method = get_public_method(&recs, "public_model").unwrap();
        assert!(method.flags.model);

        // private methods and unsafe attribute names are refused
        let err = unwrap_err(get_public_method(&recs, "_private"));
        assert_eq!(
            err.to_string(),
            "Private methods (such as 'res.partner._private') cannot be called remotely.",
        );
        let err = unwrap_err(get_public_method(&recs, "mro"));
        assert_eq!(
            err.to_string(),
            "Private methods (such as 'res.partner.mro') cannot be called remotely.",
        );
        // a private implementation anywhere in the chain is refused
        let err = unwrap_err(get_public_method(&recs, "mixed"));
        assert!(err.to_string().contains("cannot be called remotely"), "{err}");

        // unknown methods
        let err = unwrap_err(get_public_method(&recs, "nope"));
        assert_eq!(err.to_string(), "The method 'res.partner.nope' does not exist");
    }

    #[tokio::test]
    async fn test_check_access_and_has_access_su() {
        // the detached environment is in superuser mode: everything allowed
        let env = Environment::detached(test_registry("test_access_su"));
        let recs = env.model("res.partner").browse(vec![1_i64]);
        recs.check_access("read").await.unwrap();
        recs.check_access("unlink").await.unwrap();
        assert!(recs.has_access("write").await.unwrap());
        // on an empty recordset too
        assert!(recs.browse(()).has_access("read").await.unwrap());
        // in su the check short-circuits before the operation assert, like
        // Python's `if self.env.su: return True`
        assert!(recs.browse(()).has_access("drop").await.unwrap());
        // the assert on the operation lives in `_access_domain` and refuses
        // the unknown operation outside su — needs ir.access (tested below)

        // the registered forms
        let ret = recs.call("check_access", &[v!("read")], &Object::new()).await.unwrap();
        assert!(matches!(ret, Ret::None));
        let ret = recs.call("has_access", &[v!("read")], &Object::new()).await.unwrap();
        let Ret::Value(allowed) = ret else { panic!("expected a value") };
        assert!(allowed.is_truthy());
    }

    #[tokio::test]
    async fn test_filtered_access_su_or_empty() {
        let env = Environment::detached(test_registry("test_access_filtered"));
        let recs = env.model("res.partner").browse(vec![1_i64, 2]);
        // su: the recordset as is
        let filtered = recs.filtered_access("read").await.unwrap();
        assert_eq!(filtered.ids(), recs.ids());
        // not su but empty: the recordset as is
        let env = Environment::detached_as(test_registry("test_access_filtered2"), 2, false);
        let empty = env.model("res.partner");
        let filtered = empty.filtered_access("read").await.unwrap();
        assert!(filtered.is_empty());
        // ... and through the registered form
        let ret = empty.call("_filtered_access", &[v!("read")], &Object::new()).await.unwrap();
        let Ret::Records(filtered) = ret else { panic!("expected a recordset") };
        assert!(filtered.is_empty());
    }

    /// Without su, the model access path needs the base-addon `ir.access`
    /// model: the dynamic lookup fails like Python's `KeyError`.
    #[tokio::test]
    async fn test_has_access_needs_ir_access() {
        let env = Environment::detached_as(test_registry("test_access_nosu"), 2, false);
        let empty = env.model("res.partner");
        let err = empty.has_access("read").await.unwrap_err();
        assert!(err.to_string().contains("ir.access"), "{err}");
    }

    /// `_make_access_error_message` builds the error with the base-addon
    /// `ir.access` model: the dynamic lookup fails like Python's `KeyError`.
    #[tokio::test]
    async fn test_make_access_error_message_needs_ir_access() {
        let env = Environment::detached(test_registry("test_access_msg"));
        let recs = env.model("res.partner").browse(vec![1_i64]);
        let err = recs.make_access_error_message("read", &Domain::false_()).await.unwrap_err();
        assert!(err.to_string().contains("ir.access"), "{err}");
    }

    /// `_check_access` on a forbidden (FALSE) domain returns the recordset
    /// and the domain — but computing the domain needs `ir.access`: the
    /// dynamic lookup fails like Python's `KeyError`.
    #[tokio::test]
    async fn test_check_access_deprecated_needs_ir_access() {
        let env = Environment::detached(test_registry("test_access_deprecated"));
        let recs = env.model("res.partner").browse(vec![1_i64]);
        let err = recs.check_access_deprecated("read").await.unwrap_err();
        assert!(err.to_string().contains("ir.access"), "{err}");
    }

    #[tokio::test]
    async fn test_access_cache_roundtrip() {
        // the read-access cache of the transaction, keyed by access context
        let registry = test_registry("test_access_cache");
        let env = Environment::detached(Arc::clone(&registry));
        let recs = env.model("res.partner").browse(vec![1_i64, 2]);
        let mut cache = recs.access_cache().unwrap();
        assert!(cache.is_empty());
        cache.insert(Id::Db(1), true);
        cache.insert(Id::Db(2), false);
        recs.set_access_cache(cache);
        // readable back, through another environment of the same transaction
        // with the same context (a derived one shares the transaction)
        let other = env.model("res.partner");
        let cache = other.access_cache().unwrap();
        assert_eq!(cache.get(&Id::Db(1)), Some(&true));
        assert_eq!(cache.get(&Id::Db(2)), Some(&false));
        // a different context (uid) sees a different cache
        let other_env = Environment::detached_as(Arc::clone(&registry), 3, false);
        // note: a detached environment has its own transaction, so its cache
        // is empty
        assert!(other_env.model("res.partner").access_cache().unwrap().is_empty());
    }
}
