//! Port of the calling convention of the ORM
//! (docs/ORM_DESIGN.md §5; Rust only — there is no Python file for it).
//!
//! Python methods are called by name on recordsets, and `super()` walks the
//! MRO of the model class. The Rust port gives every method — BaseModel's and
//! an addon's — the same shape, [`MethodFn`], so that the RPC layer, the field
//! machinery and `super()` all call methods the same way:
//!
//! - a method is a [`Method`]: a name, a function pointer, and the metadata
//!   the `api` decorators carry ([`crate::decorators::MethodFlags`]);
//! - the implementations of one name form a [`crate::model_class::MethodChain`]
//!   (Python's MRO for that name), and [`MethodCtx`] is the position in the
//!   chain: `cx.call_super(...)` runs the next implementation with the same
//!   arguments;
//! - [`Params`] binds the positional and keyword arguments like Python does;
//! - methods are written with the [`method!`] macro, which wraps an `async fn`
//!   body in the boxed [`MethodFn`] form and nothing else.

use std::collections::HashSet;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use odoo::prelude::*;

use crate::decorators::MethodFlags;
use crate::model_class::MethodChain;
use crate::records::Records;

/// The boxed future a method call resolves to.
pub type BoxedMethod<'a> = Pin<Box<dyn Future<Output = OdooResult<Ret>> + Send + 'a>>;

/// The shape of every ported model method (contract §5). The arguments are
/// always `self`, the positional arguments, the keyword arguments, and the
/// position in the method chain (for `super()`).
pub type MethodFn = for<'a> fn(&'a Records, &'a [Value], &'a Object, &'a mut MethodCtx) -> BoxedMethod<'a>;

/// A model method: its name, its implementation, and the metadata the `api`
/// decorators set on it (contract §5).
#[derive(Clone)]
pub struct Method {
    /// The method name, as called by `recs.call(name, ...)`.
    pub name: &'static str,
    /// The implementation.
    pub func: MethodFn,
    /// The decorator metadata (`@api.model`, `@api.depends`, ...).
    pub flags: MethodFlags,
}

impl Method {
    /// `Method::new(name, func)`: a method without decorator metadata; add it
    /// with the builder methods (`depends`, `constrains`, ...).
    pub fn new(name: &'static str, func: MethodFn) -> Method {
        Method { name, func, flags: MethodFlags::default() }
    }

    /// `@api.depends(*args)`: field dependencies of a compute method.
    pub fn depends(self, args: &[&'static str]) -> Method {
        Method { flags: self.flags.depends(args), ..self }
    }

    /// `@api.depends_context(*args)`: context key dependencies.
    pub fn depends_context(self, args: &[&'static str]) -> Method {
        Method { flags: self.flags.depends_context(args), ..self }
    }

    /// `@api.onchange(*args)`: onchange method for the given fields.
    pub fn onchange(self, args: &[&'static str]) -> Method {
        Method { flags: self.flags.onchange(args), ..self }
    }

    /// `@api.constrains(*args)`: constraint checker on the given fields.
    pub fn constrains(self, args: &[&'static str]) -> Method {
        Method { flags: self.flags.constrains(args), ..self }
    }

    /// `@api.ondelete(at_uninstall)`: unlink check.
    pub fn ondelete(self, at_uninstall: bool) -> Method {
        Method { flags: self.flags.ondelete(at_uninstall), ..self }
    }

    /// `@api.autovacuum`: run by the daily vacuum cron job (the method must be
    /// private; pass `self.name.starts_with('_')` as the flag).
    pub fn autovacuum(self, is_private: bool) -> Method {
        Method { flags: self.flags.autovacuum(is_private), ..self }
    }

    /// `@api.model`: callable on an empty recordset.
    pub fn model(self) -> Method {
        Method { flags: self.flags.model(), ..self }
    }

    /// `@api.model_create_multi`: `create()` accepts a list of dicts.
    pub fn create_multi(self) -> Method {
        Method { flags: self.flags.create_multi(), ..self }
    }

    /// `@api.private`: not callable through RPC.
    pub fn private(self) -> Method {
        Method { flags: self.flags.private(), ..self }
    }

    /// `@api.readonly`: the cursor may be readonly for the call.
    pub fn readonly(self) -> Method {
        Method { flags: self.flags.readonly(), ..self }
    }

    /// `ormcache(*keys, cache='default')`: cached in the registry across
    /// requests.
    pub fn ormcache(self, cache_name: &str, keys: &[&'static str]) -> Method {
        Method { flags: self.flags.ormcache(cache_name, keys), ..self }
    }

    /// `@api.returns('model')` / `@api.returns(None)`: return type advertised
    /// to RPC.
    pub fn returns(self, model: Option<&'static str>) -> Method {
        Method { flags: self.flags.returns(model), ..self }
    }
}

/// What a method returns. Python methods return anything; this covers the
/// three shapes they actually use. RPC serialises [`Ret::Records`] as a list
/// of ids (contract §5).
#[derive(Debug)]
pub enum Ret {
    /// The method returned nothing (`None`).
    None,
    /// A dynamic value (`dict`, list, scalar, ids...).
    Value(Value),
    /// A recordset (serialized by RPC as a list of ids).
    Records(Records),
}

impl From<()> for Ret {
    fn from(_: ()) -> Ret {
        Ret::None
    }
}

impl From<Value> for Ret {
    fn from(value: Value) -> Ret {
        Ret::Value(value)
    }
}

impl From<Records> for Ret {
    fn from(recs: Records) -> Ret {
        Ret::Records(recs)
    }
}

impl From<Option<Value>> for Ret {
    fn from(value: Option<Value>) -> Ret {
        Ret::Value(value.unwrap_or_else(|| null))
    }
}

/// Where we are in a method chain, so that `super()` knows what to call
/// (contract §5). The dispatcher creates one at index 0 of the chain;
/// [`MethodCtx::call_super`] runs the next implementation with the same
/// arguments, positioned after itself.
pub struct MethodCtx {
    /// The implementations of the method, most-derived first (the chain of
    /// the model the call started from).
    chain: Arc<MethodChain>,
    /// The index of the implementation currently running.
    index: usize,
}

impl MethodCtx {
    /// The context of a call to the implementation at ``index`` of ``chain``.
    pub fn new(chain: Arc<MethodChain>, index: usize) -> MethodCtx {
        MethodCtx { chain, index }
    }

    /// The index of the running implementation.
    pub fn index(&self) -> usize {
        self.index
    }

    /// The name of the method being called (the chain it belongs to).
    pub fn method_name(&self) -> &str {
        self.chain.0[self.index].name
    }

    /// Whether the running implementation is the last one of the chain
    /// (Python: calling `super()` from `object`).
    pub fn is_last(&self) -> bool {
        self.index + 1 >= self.chain.len()
    }

    /// `super().method(args, **kwargs)`: run the next implementation of the
    /// chain with the same arguments, positioned after this one.
    ///
    /// Python raises `AttributeError` when there is no next implementation;
    /// the port raises the equivalent internal error.
    pub async fn call_super(
        &mut self,
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
    ) -> OdooResult<Ret> {
        let next = self.index + 1;
        let func = match self.chain.get(next) {
            Some(method) => method.func,
            None => {
                return Err(OdooError::internal(format!(
                    "no super implementation of method {:?} (already at the last one of the chain)",
                    self.method_name(),
                )));
            }
        };
        let mut super_ctx = MethodCtx::new(Arc::clone(&self.chain), next);
        func(recs, args, kwargs, &mut super_ctx).await
    }
}

/// The positional and keyword arguments of a method call, bound like Python
/// (contract §5): ``get(name, default)`` takes the value by keyword when
/// present, else the next positional argument; ``opt(name)`` is the optional
/// variant; ``remaining()`` yields what is left (for `*args` / `**kwargs`);
/// ``done()`` raises a `TypeError`-like error when unexpected arguments
/// remain.
pub struct Params<'a> {
    /// The positional arguments not consumed yet.
    args: &'a [Value],
    /// The keyword arguments of the call.
    kwargs: &'a Object,
    /// The index of the next positional argument.
    pos: usize,
    /// The keyword arguments already consumed.
    used: HashSet<&'a str>,
}

impl<'a> Params<'a> {
    /// `Params::new(args, kwargs)`.
    pub fn new(args: &'a [Value], kwargs: &'a Object) -> Params<'a> {
        Params { args, kwargs, pos: 0, used: HashSet::new() }
    }

    /// The value of parameter ``name``: by keyword when present, else the next
    /// positional argument, else ``default``. A value of another type is a
    /// `TypeError`-like error, as in Python.
    pub fn get<T: FromValue>(&mut self, name: &str, default: T) -> OdooResult<T> {
        // find the key in the kwargs: the consumed keys are stored with the
        // lifetime of `kwargs`
        let match_key = self.kwargs.iter().find(|(key, _)| key.as_str() == name).map(|(key, _)| key.as_str());
        if let Some(value) = match_key.and_then(|key| self.kwargs.get(key)) {
            self.used.insert(match_key.expect("key found above"));
            T::from_value(value)
        } else if self.pos < self.args.len() {
            let value = &self.args[self.pos];
            self.pos += 1;
            T::from_value(value)
        } else {
            Ok(default)
        }
    }

    /// The optional value of parameter ``name``: by keyword when present, else
    /// the next positional argument, else `None` (Python's parameter without
    /// default, bound to `None`).
    pub fn opt<T: FromValue>(&mut self, name: &str) -> OdooResult<Option<T>> {
        let match_key = self.kwargs.iter().find(|(key, _)| key.as_str() == name).map(|(key, _)| key.as_str());
        if let Some(value) = match_key.and_then(|key| self.kwargs.get(key)) {
            self.used.insert(match_key.expect("key found above"));
            if value.is_null() {
                return Ok(None);
            }
            return T::from_value(value).map(Some);
        }
        if self.pos < self.args.len() {
            let value = &self.args[self.pos];
            self.pos += 1;
            return if value.is_null() { Ok(None) } else { T::from_value(value).map(Some) };
        }
        Ok(None)
    }

    /// The arguments that remain unconsumed, for the `*args` / `**kwargs`
    /// tail of a method; marks them as consumed, so that a later
    /// [`Params::done`] passes.
    pub fn remaining(&mut self) -> (Vec<Value>, Object) {
        let args = self.args[self.pos..].to_vec();
        self.pos = self.args.len();
        let mut kwargs = Object::new();
        for (key, value) in self.kwargs {
            if !self.used.contains(key.as_str()) {
                kwargs.insert(key.clone(), value.clone());
                self.used.insert(key.as_str());
            }
        }
        (args, kwargs)
    }

    /// Raise a `TypeError`-like error when unexpected arguments remain
    /// (positional arguments not consumed, keyword arguments unknown to the
    /// method).
    pub fn done(&self) -> OdooResult<()> {
        let mut unexpected = Vec::new();
        let positional_count = self.args.len().saturating_sub(self.pos);
        if positional_count > 0 {
            unexpected.push(format!(
                "{} positional argument{} ({})",
                positional_count,
                if positional_count > 1 { "s" } else { "" },
                self.args[self.pos..]
                    .iter()
                    .map(|v| v.py_repr())
                    .collect::<Vec<_>>()
                    .join(", "),
            ));
        }
        let mut unknown = Vec::new();
        for key in self.kwargs.keys() {
            if !self.used.contains(key.as_str()) {
                unknown.push(key.clone());
            }
        }
        if !unknown.is_empty() {
            unexpected.push(format!(
                "keyword argument{} {}",
                if unknown.len() > 1 { "s" } else { "" },
                unknown
                    .iter()
                    .map(|k| Value::from(k.as_str()).py_repr())
                    .collect::<Vec<_>>()
                    .join(", "),
            ));
        }
        if unexpected.is_empty() {
            Ok(())
        } else {
            Err(OdooError::internal(format!(
                "got unexpected argument(s): {}",
                unexpected.join(", ")
            )))
        }
    }
}

/// Wrap an `async fn` with the calling-convention signature into the boxed
/// [`MethodFn`] form the registration expects, and nothing else (contract §5):
///
/// ```ignore
/// method! {
///     /// Validate the order before posting.  (docstring, English)
///     async fn action_post(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
///         -> OdooResult<Ret>
///     {
///         // ... the body of the Python method ...
///         Ok(Ret::None)
///     }
/// }
/// ```
///
/// The generated item is a function with the same name taking
/// `&Records, &[Value], &Object, &mut MethodCtx` by reference and returning
/// `BoxedMethod`, which coerces to a `MethodFn` where `Method::new` expects
/// one. The signature is matched literally: a method that deviates from the
/// calling convention is a macro-matching error, not a silent type change.
#[macro_export]
macro_rules! method {
    (
        $(
            $(#[$meta:meta])*
            $vis:vis async fn $name:ident (
                $recs:ident : & Records , $args:ident : & [ Value ] ,
                $kwargs:ident : & Object , $cx:ident : & mut MethodCtx $(,)?
            ) -> odoo :: OdooResult < odoo :: value :: Ret > $body:block
        )*
    ) => {
        $(
            $(#[$meta])*
            $vis fn $name<'a>(
                $recs: &'a $crate::records::Records, $args: &'a [odoo::Value],
                $kwargs: &'a odoo::Object, $cx: &'a mut $crate::method::MethodCtx,
            ) -> $crate::method::BoxedMethod<'a> {
                Box::pin(async move { $body })
            }
        )*
    };
    (
        $(
            $(#[$meta:meta])*
            $vis:vis async fn $name:ident (
                $recs:ident : & Records , $args:ident : & [ Value ] ,
                $kwargs:ident : & Object , $cx:ident : & mut MethodCtx $(,)?
            ) -> $crate :: OdooResult < $crate :: method :: Ret > $body:block
        )*
    ) => {
        $(
            $(#[$meta])*
            $vis fn $name<'a>(
                $recs: &'a $crate::records::Records, $args: &'a [odoo::Value],
                $kwargs: &'a odoo::Object, $cx: &'a mut $crate::method::MethodCtx,
            ) -> $crate::method::BoxedMethod<'a> {
                Box::pin(async move { $body })
            }
        )*
    };
    (
        $(
            $(#[$meta:meta])*
            $vis:vis async fn $name:ident (
                $recs:ident : & Records , $args:ident : & [ Value ] ,
                $kwargs:ident : & Object , $cx:ident : & mut MethodCtx $(,)?
            ) -> OdooResult < Ret > $body:block
        )*
    ) => {
        $(
            $(#[$meta])*
            $vis fn $name<'a>(
                $recs: &'a $crate::records::Records, $args: &'a [odoo::Value],
                $kwargs: &'a odoo::Object, $cx: &'a mut $crate::method::MethodCtx,
            ) -> $crate::method::BoxedMethod<'a> {
                Box::pin(async move { $body })
            }
        )*
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::environments::Environment;
    use crate::fields::FieldDef;
    use crate::identifiers::Id;
    use crate::model_class::{ModelClass, ModelMeta};
    use crate::registry::Registry;

    /// A minimal registry/model/env to call methods on (no database involved).
    fn test_env_and_class() -> (Environment, Arc<ModelClass>) {
        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        class.fields.insert("id".into(), FieldDef::id());
        class.fields.insert("name".into(), FieldDef::char("name").string("Name"));
        let registry = Registry::init("test_db", Vec::new());
        let env = Environment::detached(Arc::new(registry));
        (env, Arc::new(class))
    }

    // The methods under test, written with `method!` like a ported model.

    method! {
        /// The base implementation, standing for the BaseModel method.
        async fn base_test(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let mut p = Params::new(args, kwargs);
            let greeting: String = p.get("greeting", "hello".to_string())?;
            let count: i64 = p.get("count", 1)?;
            p.done()?;
            Ok(Ret::Value(v!({"base": true, "greeting": greeting, "count": count, "model": recs.model_name()})))
        }
    }

    method! {
        /// The derived implementation, calling `super()` like a Python override:
        /// it consumes its own keyword, and passes the rest through.
        async fn derived_test(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let mut p = Params::new(args, kwargs);
            let suffix: Option<String> = p.opt("suffix")?;
            let _rest = p.remaining();
            let base = cx.call_super(recs, args, kwargs).await?;
            let Ret::Value(mut result) = base else {
                return Err(OdooError::internal("base_test did not return a value"));
            };
            result.insert("derived", v!(true));
            if let Some(suffix) = suffix {
                result.insert("suffix", Value::from(suffix));
            }
            Ok(Ret::Value(result))
        }
    }

    method! {
        /// A method without `super()` that validates extra arguments.
        async fn strict_test(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let mut p = Params::new(args, kwargs);
            let flag: bool = p.get("flag", false)?;
            p.done()?;
            Ok(Ret::Value(Value::from(flag)))
        }
    }

    fn test_chain() -> Arc<MethodChain> {
        // most-derived first, like the model classes of a registry
        Arc::new(MethodChain::from_methods(vec![
            Method::new("base_test", derived_test),
            Method::new("base_test", base_test),
        ]))
    }

    async fn call(
        recs: &Records,
        chain: &Arc<MethodChain>,
        args: &[Value],
        kwargs: &Object,
    ) -> OdooResult<Ret> {
        let func = chain.get(0).expect("non-empty chain").func;
        let mut cx = MethodCtx::new(Arc::clone(chain), 0);
        func(recs, args, kwargs, &mut cx).await
    }

    #[tokio::test]
    async fn test_params_positional_and_keyword_binding() {
        let (env, class) = test_env_and_class();
        let recs = Records::new(env, class, ());
        let chain = test_chain();

        // keyword arguments
        let ret = call(&recs, &chain, &[], &vals! {"greeting": "hi", "count": 3}).await.unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value.get("greeting").and_then(Value::as_str), Some("hi"));
        assert_eq!(value.get("count").and_then(Value::as_i64), Some(3));
        assert_eq!(value.get("model").and_then(Value::as_str), Some("res.partner"));

        // positional arguments, in the declared order (greeting, then count)
        let ret = call(&recs, &chain, &[v!("bonjour"), v!(7)], &Object::new()).await.unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value.get("greeting").and_then(Value::as_str), Some("bonjour"));
        assert_eq!(value.get("count").and_then(Value::as_i64), Some(7));

        // mixed: the keyword-bound parameter does not consume a positional;
        // the next positional goes to the next parameter (Python raises
        // "got multiple values" here — see the Deviations in the status file)
        let ret = call(&recs, &chain, &[v!(1)], &vals! {"greeting": "kw"}).await.unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value.get("greeting").and_then(Value::as_str), Some("kw"));
        assert_eq!(value.get("count").and_then(Value::as_i64), Some(1));

        // defaults
        let ret = call(&recs, &chain, &[], &Object::new()).await.unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value.get("greeting").and_then(Value::as_str), Some("hello"));
        assert_eq!(value.get("count").and_then(Value::as_i64), Some(1));
    }

    #[tokio::test]
    async fn test_params_extra_arguments_error() {
        let (env, class) = test_env_and_class();
        let recs = Records::new(env, class, ());
        let chain = Arc::new(MethodChain::from_methods(vec![Method::new("strict_test", strict_test)]));

        // an unexpected keyword argument
        let err = call(&recs, &chain, &[], &vals! {"flag": true, "extra": 1}).await.unwrap_err();
        assert!(err.to_string().contains("unexpected argument"), "{err}");
        assert!(err.to_string().contains("'extra'"), "{err}");

        // too many positional arguments
        let err = call(&recs, &chain, &[v!(true), v!(2)], &Object::new()).await.unwrap_err();
        assert!(err.to_string().contains("1 positional argument"), "{err}");
        assert!(err.to_string().contains("2"), "{err}");

        // remaining() marks the unconsumed arguments as consumed
        let kwargs = vals! {"flag": true, "other": "x"};
        let args = [v!(1), v!(2), v!(3)];
        let mut p = Params::new(&args, &kwargs);
        let flag: bool = p.get("flag", false).unwrap();
        assert!(flag);
        let (rest_args, rest_kwargs) = p.remaining();
        assert_eq!(rest_args, vec![v!(1), v!(2), v!(3)]); // "flag" was bound by keyword
        assert_eq!(rest_kwargs.get("other").and_then(Value::as_str), Some("x"));
        assert!(p.done().is_ok());
    }

    #[tokio::test]
    async fn test_call_super_walks_the_chain() {
        let (env, class) = test_env_and_class();
        let recs = Records::new(env.clone(), class, vec![Id::Db(1)]);
        let chain = test_chain();

        // the derived implementation calls the base one through call_super
        let ret = call(&recs, &chain, &[], &vals! {"greeting": "hey"}).await.unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value.get("base").map(Value::is_truthy), Some(true));
        assert_eq!(value.get("derived").map(Value::is_truthy), Some(true));
        assert_eq!(value.get("greeting").and_then(Value::as_str), Some("hey"));

        // the suffix keyword is consumed by the derived method only, so the
        // base call sees it as an unexpected argument
        let err = call(&recs, &chain, &[], &vals! {"suffix": "!"}).await.unwrap_err();
        assert!(err.to_string().contains("'suffix'"), "{err}");

        // calling the base implementation directly (index 1) has no super left
        let func = chain.get(1).unwrap().func;
        let mut cx = MethodCtx::new(Arc::clone(&chain), 1);
        let err = func(&recs, &[], &Object::new(), &mut cx).await.unwrap();
        let Ret::Value(value) = err else { panic!("expected a value") };
        assert_eq!(value.get("derived"), None);
        assert!(cx.is_last());
        let err = cx.call_super(&recs, &[], &Object::new()).await.unwrap_err();
        assert!(err.to_string().contains("no super implementation"), "{err}");
    }

    #[tokio::test]
    async fn test_ret_conversions() {
        let (env, class) = test_env_and_class();
        let recs = Records::new(env, class, ());
        assert!(matches!(Ret::from(()), Ret::None));
        assert!(matches!(Ret::from(v!(1)), Ret::Value(_)));
        assert!(matches!(Ret::from(recs.clone()), Ret::Records(_)));
        assert!(matches!(Ret::from(None::<Value>), Ret::Value(Value::Null)));
        assert!(matches!(Ret::from(Some(v!("x"))), Ret::Value(Value::Str(_))));
    }
}
