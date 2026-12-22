//! Port of `odoo/orm/models.py` lines 6494-6532 — the onchange machinery of
//! `BaseModel`: `_has_onchange`, `_apply_onchange_methods`, `onchange` and
//! `_get_placeholder_filename` (unit: orm-access).
//!
//! The `onchange()` method itself moved to the `web` module in Odoo 17 (the
//! spec parsing, the snapshot and the return value are built there); the
//! `BaseModel` keeps the method-collection entry points this module ports.
//! The map of onchange methods (`_onchange_methods`) lives on the composed
//! class, read through [`crate::models_misc::onchange_methods`].

use std::sync::Arc;

use odoo::prelude::*;

use crate::fields::FieldDef;
use crate::method::{Method, MethodCtx, Params, Ret};
use crate::records::Records;

/// `field.base_field` (fields.py:905): the base field of an inherited field
/// (the delegate model's field the chain mirrors), or the field itself. The
/// port resolves it by walking the `_inherits` delegation: an inherited field
/// carries `related = "{parent_fname}.{name}"` and its base field is the same
/// field name on the delegate model, recursively.
///
/// (`FieldDef` belongs to another unit, so this walks instead of being a
/// method on it; the walk mirrors what Python stores on
/// `field.inherited_field` at setup.)
fn base_field_key(registry: &crate::registry::Registry, mut field: FieldDef) -> crate::fields::FieldKey {
    while field.inherited {
        let Some(related) = &field.related else { break };
        let Some((parent_fname, _)) = related.split_once('.') else { break };
        let Ok(class) = registry.get_model(&field.model_name) else { break };
        let Some(parent_model) = class.inherits().get(parent_fname) else { break };
        let Ok(parent_class) = registry.get_model(parent_model) else { break };
        let Ok(parent_field) = parent_class.get_field(&field.name) else { break };
        field = parent_field.clone();
    }
    crate::fields::field_key(&field.model_name, &field.name)
}

impl Records {
    /// `_has_onchange(field, other_fields)` (models.py:6494): return whether
    /// ``field`` should trigger an onchange event in the presence of
    /// ``other_fields``.
    pub fn has_onchange(&self, field: &FieldDef, other_fields: &[&FieldDef]) -> OdooResult<bool> {
        if crate::models_misc::onchange_methods(self.class()).contains_key(&field.name) {
            return Ok(true);
        }
        // Python: `any(dep in other_fields for dep in
        // self.pool.get_dependent_fields(field.base_field))` — the dependent
        // fields come from the registry's trigger trees (the trigger keys are
        // (model, field) pairs, the port's stand-in for field identity).
        let registry = self.env().registry();
        let base = base_field_key(registry, field.clone());
        let dependent_fields = registry.get_dependent_fields(&base)?;
        Ok(other_fields.iter().any(|other| {
            let other_key = crate::fields::field_key(&other.model_name, &other.name);
            dependent_fields.contains(&other_key)
        }))
    }

    /// `_apply_onchange_methods(field_name, result, excluded_methods=())`
    /// (models.py:6503): apply the onchange method(s) (not in
    /// ``excluded_methods``) for field ``field_name`` on ``self``. Value
    /// assignments are applied on ``self``, while warning messages are put in
    /// dictionary ``result`` — under the `'warnings'` key, which Python
    /// holds a *set* of `(title, message, type)` triples; the port keeps an
    /// array of `[title, message, type]` triples, de-duplicated like the set.
    pub async fn apply_onchange_methods(
        &self,
        field_name: &str,
        result: &mut Object,
        excluded_methods: &[&str],
    ) -> OdooResult<()> {
        for method_name in crate::models_misc::onchange_methods(self.class())
            .get(field_name)
            .map(Vec::as_slice)
            .unwrap_or(&[])
        {
            if excluded_methods.contains(method_name) {
                continue;
            }
            // Python: `res = method(self)` — the onchange function collected
            // on the class is called directly; the port runs the
            // most-derived implementation registered under that name.
            let Some(chain) = self.class().method_chain(method_name) else { continue };
            let Some(method) = chain.get(0) else { continue };
            let func = method.func;
            let mut cx = MethodCtx::new(Arc::clone(chain), 0);
            let ret = func(self, &[], &Object::new(), &mut cx).await?;
            // Python: `if not res: continue` — no result, or an empty dict
            let Ret::Value(res) = ret else { continue };
            if !res.is_truthy() {
                continue;
            }
            if let Some(value) = res.get("value").filter(|value| value.is_truthy()) {
                if let Some(values) = value.as_object() {
                    for (key, val) in values {
                        if self.contains_field(key) && key != "id" {
                            self.set(key, val.clone()).await?;
                        }
                    }
                }
            }
            if let Some(warning) = res.get("warning").filter(|warning| warning.is_truthy()) {
                // Python: `(res['warning'].get('title') or _("Warning"),
                //          res['warning'].get('message') or "",
                //          res['warning'].get('type') or "")`
                let title = warning
                    .get("title")
                    .filter(|title| title.is_truthy())
                    .map(Value::to_string)
                    .unwrap_or_else(|| "Warning".to_string());
                let message = warning
                    .get("message")
                    .filter(|message| message.is_truthy())
                    .map(Value::to_string)
                    .unwrap_or_default();
                let type_ = warning
                    .get("type")
                    .filter(|type_| type_.is_truthy())
                    .map(Value::to_string)
                    .unwrap_or_default();
                // Python: `result['warnings'].add((title, message, type))` —
                // a missing key is Python's KeyError.
                let entry = v!([title, message, type_]);
                let Some(Value::Array(warnings)) = result.get_mut("warnings") else {
                    return Err(OdooError::internal("KeyError: 'warnings'"));
                };
                if !warnings.iter().any(|warning| warning.py_eq(&entry)) {
                    warnings.push(entry);
                }
            }
        }
        Ok(())
    }

    /// `onchange(values, field_names, fields_spec)` (models.py:6524).
    pub async fn onchange(&self, values: &Object, field_names: &[String], fields_spec: &Object) -> OdooResult<Object> {
        let _ = (values, field_names, fields_spec);
        // Python: `raise NotImplementedError("onchange() is implemented in module 'web'")`
        Err(OdooError::internal("onchange() is implemented in module 'web'"))
    }

    /// `_get_placeholder_filename(field)` (models.py:6527): returns the
    /// filename of the placeholder to use, set on web/static/img by default,
    /// or the complete path to access it (eg: module/path/to/image.png).
    /// The base implementation returns `False`.
    pub fn get_placeholder_filename(&self, field: &str) -> OdooResult<bool> {
        let _ = (self, field);
        Ok(false)
    }
}

// ---------------------------------------------------------------------------
// The registered methods (docs/ORM_DESIGN.md §5).
// ---------------------------------------------------------------------------

crate::method! {
    /// `_has_onchange(field, other_fields)` (models.py:6494): the fields are
    /// passed as field names (the RPC and the field machinery name them).
    pub async fn _has_onchange(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field: String = p.get("field", String::new())?;
        let other_fields: Vec<String> = p.get("other_fields", Vec::new())?;
        p.done()?;
        let field = recs.class().get_field(&field)?;
        let other = other_fields
            .iter()
            .map(|name| recs.class().get_field(name))
            .collect::<OdooResult<Vec<_>>>()?;
        let has = recs.has_onchange(field, &other)?;
        Ok(Ret::Value(Value::from(has)))
    }

    /// `_apply_onchange_methods(field_name, result, excluded_methods=())`
    /// (models.py:6503). The ``result`` dict is mutated in place, like in
    /// Python; the registered form takes and returns it as a value.
    pub async fn _apply_onchange_methods(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field_name: String = p.get("field_name", String::new())?;
        let mut result: Object = p.get("result", Object::new())?;
        let excluded_methods: Vec<String> = p.get("excluded_methods", Vec::new())?;
        p.done()?;
        let excluded = excluded_methods.iter().map(String::as_str).collect::<Vec<_>>();
        recs.apply_onchange_methods(&field_name, &mut result, &excluded).await?;
        Ok(Ret::Value(Value::Object(result)))
    }

    /// `onchange(values, field_names, fields_spec)` (models.py:6524).
    pub async fn onchange(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let values: Object = p.get("values", Object::new())?;
        let field_names: Vec<String> = p.get("field_names", Vec::new())?;
        let fields_spec: Object = p.get("fields_spec", Object::new())?;
        p.done()?;
        // Python: `raise NotImplementedError("onchange() is implemented in module 'web'")`
        recs.onchange(&values, &field_names, &fields_spec).await?;
        unreachable!("onchange() always raises")
    }

    /// `_get_placeholder_filename(field)` (models.py:6527): `False` on the
    /// base model.
    pub async fn _get_placeholder_filename(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field: String = p.get("field", String::new())?;
        p.done()?;
        let filename = recs.get_placeholder_filename(&field)?;
        Ok(Ret::Value(Value::from(filename)))
    }
}

/// The base methods of this module, for [`crate::models::base_model_methods`].
pub fn base_methods() -> Vec<Method> {
    vec![
        Method::new("_has_onchange", _has_onchange),
        Method::new("_apply_onchange_methods", _apply_onchange_methods),
        Method::new("onchange", onchange),
        Method::new("_get_placeholder_filename", _get_placeholder_filename),
    ]
}

#[cfg(test)]
mod tests {
use super::*;
use crate::environments::Environment;
use crate::identifiers::{Id, NewId};
use crate::model_class::{MethodChain, ModelClass, ModelMeta};
use crate::registry::Registry;
use std::sync::Arc;

    /// Set the field up on its model, like the registry composition does.
    fn defined(model: &str, field: FieldDef) -> FieldDef {
        let name = field.name.clone();
        let mut field = field;
        field.setup_attrs(model, &name);
        field
    }

    crate::method! {
        /// An onchange method returning a value for `name` and a warning.
        pub async fn _onchange_name(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let _ = (args, kwargs);
            Ok(Ret::Value(v!({
                "value": v!({"upper": "NAME"}),
                "warning": v!({"title": "Careful", "message": "name changed", "type": "warning"}),
            })))
        }

        /// An onchange method returning only a full warning (no value).
        pub async fn _onchange_warn_full(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let _ = (args, kwargs);
            Ok(Ret::Value(v!({
                "warning": v!({"title": "Careful", "message": "name changed", "type": "warning"}),
            })))
        }

        /// An onchange method returning nothing (Python `None`).
        pub async fn _onchange_silent(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let _ = (args, kwargs);
            Ok(Ret::None)
        }

        /// An onchange method returning an empty dict (Python falsy result).
        pub async fn _onchange_empty(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let _ = (args, kwargs);
            Ok(Ret::Value(v!({})))
        }

        /// An onchange method with only a warning without title/type.
        pub async fn _onchange_warn_only(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let _ = (args, kwargs);
            Ok(Ret::Value(v!({"warning": v!({"message": "beware"})})))
        }

        /// An onchange method returning a value holding a non-field key and
        /// `id` (both skipped by `_apply_onchange_methods`).
        pub async fn _onchange_skip_keys(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let _ = (args, kwargs);
            Ok(Ret::Value(v!({"value": v!({"id": 1, "unknown_field": "x"})})))
        }
    }

    /// A registry with `res.partner(id, name, upper, mirror)` and the onchange
    /// methods registered on `name` / `upper`. `mirror` computes from `name`
    /// (the dependency is registered the way `_setup_models` does it).
    fn test_env() -> (Environment, Arc<ModelClass>) {
        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        class.fields.insert("id".into(), defined("res.partner", FieldDef::id()));
        class.fields.insert("name".into(), defined("res.partner", FieldDef::char("name")));
        class.fields.insert("upper".into(), defined("res.partner", FieldDef::char("upper")));
        class.fields.insert("mirror".into(), defined("res.partner", FieldDef::char("mirror")));
        class.onchange_methods.insert("name".into(), vec!["_onchange_name"]);
        class.onchange_methods.insert("upper".into(), vec!["_onchange_silent", "_onchange_empty"]);
        class.onchange_methods.insert("no_warning".into(), vec!["_onchange_warn_only"]);
        class.onchange_methods.insert("skip".into(), vec!["_onchange_skip_keys"]);
        class.onchange_methods.insert("warn".into(), vec!["_onchange_warn_full"]);
        let mut registry = Registry::init("test_onchange", Vec::new());
        // `mirror` depends on `name` (the `field_depends` entry the setup
        // computes from the compute method's `@api.depends`)
        registry
            .field_depends
            .insert(crate::fields::field_key("res.partner", "mirror"), vec!["name".to_string()]);
        // the method chains: the base ones plus the onchange methods
        let mut chains: indexmap::IndexMap<String, Vec<Method>> = indexmap::IndexMap::new();
        for method in crate::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        let funcs: Vec<(&str, crate::method::MethodFn)> = vec![
            ("_onchange_name", _onchange_name),
            ("_onchange_warn_full", _onchange_warn_full),
            ("_onchange_silent", _onchange_silent),
            ("_onchange_empty", _onchange_empty),
            ("_onchange_warn_only", _onchange_warn_only),
            ("_onchange_skip_keys", _onchange_skip_keys),
        ];
        for (name, func) in funcs {
            chains
                .entry(name.to_string())
                .or_default()
                .push(Method::new(name, func).onchange(&["name"]));
        }
        for (name, methods) in chains {
            class.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
        }
        registry.set_model("res.partner", Arc::new(class.clone()));
        (Environment::detached(Arc::new(registry)), Arc::new(class))
    }

    /// A new record (assignments go to the cache through `set`).
    fn new_record(env: &Environment, class: &Arc<ModelClass>) -> Records {
        let recs = Records::new(env.clone(), Arc::clone(class), ());
        recs.browse(vec![Id::New(NewId::new())])
    }

    #[test]
    fn test_has_onchange_registered_field() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), ());
        // `name` has onchange methods registered: true
        let field = class.get_field("name").unwrap();
        assert!(recs.has_onchange(field, &[]).unwrap());
    }

    /// A field without onchange methods triggers an onchange iff one of the
    /// fields depending on it (the registry's trigger trees) is in
    /// `other_fields` (fields.py:6500).
    #[test]
    fn test_has_onchange_dependent_fields() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), ());
        let id_field = class.get_field("id").unwrap();
        let name = class.get_field("name").unwrap();
        let mirror = class.get_field("mirror").unwrap();
        // nothing depends on `id`, and it has no onchange methods registered
        assert!(!recs.has_onchange(id_field, &[name]).unwrap());
        // `mirror` computes from `name`: modifying `name` triggers an onchange
        // on `mirror`
        assert!(recs.has_onchange(name, &[mirror]).unwrap());
        // `name` has onchange methods of its own registered (`field.name in
        // self._onchange_methods_`): true whatever the other fields
        assert!(recs.has_onchange(name, &[]).unwrap());
        // `mirror` has no onchange method and nothing depends on it
        assert!(!recs.has_onchange(mirror, &[name]).unwrap());
    }

    #[tokio::test]
    async fn test_apply_onchange_methods_warning_shape() {
        let (env, class) = test_env();
        let record = new_record(&env, &class);
        let mut result = vals! {"warnings": v!([])};
        record.apply_onchange_methods("warn", &mut result, &[]).await.unwrap();
        // the warning of `_onchange_warn_full`, as a [title, message, type]
        // triple
        let warnings = result.get("warnings").unwrap().as_slice().unwrap();
        assert_eq!(warnings.len(), 1);
        let items = warnings[0].as_slice().unwrap();
        assert_eq!(items[0], v!("Careful"));
        assert_eq!(items[1], v!("name changed"));
        assert_eq!(items[2], v!("warning"));
    }

    #[tokio::test]
    async fn test_apply_onchange_methods_deduplicates_warnings() {
        let (env, class) = test_env();
        let record = new_record(&env, &class);
        let mut result = vals! {"warnings": v!([])};
        // the same warning twice (a set in Python): kept once
        record.apply_onchange_methods("warn", &mut result, &[]).await.unwrap();
        record.apply_onchange_methods("warn", &mut result, &[]).await.unwrap();
        let warnings = result.get("warnings").unwrap().as_slice().unwrap();
        assert_eq!(warnings.len(), 1);
    }

    #[tokio::test]
    async fn test_apply_onchange_methods_default_warning_title() {
        let (env, class) = test_env();
        let record = new_record(&env, &class);
        let mut result = vals! {"warnings": v!([])};
        record.apply_onchange_methods("no_warning", &mut result, &[]).await.unwrap();
        let warnings = result.get("warnings").unwrap().as_slice().unwrap();
        assert_eq!(warnings.len(), 1);
        let items = warnings[0].as_slice().unwrap();
        // no title: the default "Warning"; no type: ""
        assert_eq!(items[0], v!("Warning"));
        assert_eq!(items[1], v!("beware"));
        assert_eq!(items[2], v!(""));
    }

    #[tokio::test]
    async fn test_apply_onchange_methods_silent_and_empty_results() {
        let (env, class) = test_env();
        let record = new_record(&env, &class);
        let mut result = vals! {"warnings": v!([])};
        // `None` and `{}` results are skipped (Python `if not res: continue`)
        record.apply_onchange_methods("upper", &mut result, &[]).await.unwrap();
        assert!(result.get("warnings").unwrap().as_slice().unwrap().is_empty());
    }

    #[tokio::test]
    async fn test_apply_onchange_methods_skips_id_and_unknown_keys() {
        let (env, class) = test_env();
        let record = new_record(&env, &class);
        let mut result = vals! {"warnings": v!([])};
        // `id` and unknown keys in `value` are skipped without error
        record.apply_onchange_methods("skip", &mut result, &[]).await.unwrap();
    }

    /// The value assignment of an onchange method writes through `set` — the
    /// new-record branch protects the fields computed by the same method
    /// (`Registry::field_computed`, unit orm-registry) and writes the cache.
    #[tokio::test]
    async fn test_apply_onchange_methods_value_assignment_writes_the_cache() {
        let (env, class) = test_env();
        let record = new_record(&env, &class);
        let mut result = vals! {"warnings": v!([])};
        record.apply_onchange_methods("name", &mut result, &[]).await.unwrap();
        // `_onchange_name` assigned `upper = "NAME"` through `set`
        let upper = record.class().get_field("upper").unwrap();
        assert_eq!(env.cache().get(&record, upper).await.unwrap(), v!("NAME"));
    }

    #[tokio::test]
    async fn test_apply_onchange_methods_excluded_and_missing_field() {
        let (env, class) = test_env();
        let record = new_record(&env, &class);
        let mut result = vals! {"warnings": v!([])};
        // the method is excluded: nothing runs
        record.apply_onchange_methods("name", &mut result, &["_onchange_name"]).await.unwrap();
        assert!(result.get("warnings").unwrap().as_slice().unwrap().is_empty());
        // a field without onchange methods: nothing runs
        record.apply_onchange_methods("upper", &mut result, &[]).await.unwrap();
        assert!(result.get("warnings").unwrap().as_slice().unwrap().is_empty());
        // a field unknown to the onchange map: nothing runs
        record.apply_onchange_methods("unknown", &mut result, &[]).await.unwrap();
    }

    #[tokio::test]
    async fn test_apply_onchange_methods_requires_warnings_key() {
        let (env, class) = test_env();
        let record = new_record(&env, &class);
        // Python: `result['warnings'].add(...)` — a missing key is a KeyError
        let mut result = Object::new();
        let err = record.apply_onchange_methods("warn", &mut result, &[]).await.unwrap_err();
        assert!(err.to_string().contains("KeyError: 'warnings'"), "{err}");
    }

    #[tokio::test]
    async fn test_onchange_not_implemented_and_placeholder() {
        let (env, class) = test_env();
        let record = new_record(&env, &class);
        // Python: `raise NotImplementedError("onchange() is implemented in module 'web'")`
        let err = record.onchange(&Object::new(), &[], &Object::new()).await.unwrap_err();
        assert_eq!(err.to_string(), "onchange() is implemented in module 'web'");
        assert_eq!(err.exception_type(), "RuntimeError");
        // the registered form
        let kwargs = vals! {"values": v!({}), "field_names": v!(["name"]), "fields_spec": v!({})};
        let err = record.call("onchange", &[], &kwargs).await.unwrap_err();
        assert!(err.to_string().contains("implemented in module 'web'"), "{err}");

        // `_get_placeholder_filename`: the base model has no placeholder
        assert_eq!(record.get_placeholder_filename("image").unwrap(), false);
        let ret = record.call("_get_placeholder_filename", &[v!("image")], &Object::new()).await.unwrap();
        let Ret::Value(filename) = ret else { panic!("expected a value") };
        assert_eq!(filename, Value::Bool(false));
    }

    #[test]
    fn test_base_methods_registered() {
        let methods = super::base_methods();
        let names: Vec<_> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec!["_has_onchange", "_apply_onchange_methods", "onchange", "_get_placeholder_filename"]
        );
    }

    /// The registered `_has_onchange` resolves the field names.
    #[tokio::test]
    async fn test_has_onchange_registered_form() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), ());
        let ret = recs
            .call("_has_onchange", &[v!("name"), v!([])], &Object::new())
            .await
            .unwrap();
        let Ret::Value(has) = ret else { panic!("expected a value") };
        assert!(has.is_truthy());
        // an unknown field name is the ValueError of `self._fields[name]`
        let err = recs
            .call("_has_onchange", &[v!("nope"), v!([])], &Object::new())
            .await
            .unwrap_err();
        assert!(err.to_string().contains("has no field"), "{err}");
    }
}
