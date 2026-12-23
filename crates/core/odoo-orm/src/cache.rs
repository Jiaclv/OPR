//! Port of `odoo/orm/cache.py` (unit: orm-core): the `ormcache` /
//! `ormcache_counter` decorators of the model methods, whose results the
//! registry caches across requests, keyed by expressions referring to the
//! signature of the decorated method:
//!
//! ```python
//! @ormcache('model_name', 'mode')
//! def _compute_domain(self, model_name, mode="read"): ...
//! ```
//!
//! Methods implementing this decorator should never return a Recordset,
//! because the underlying cursor will eventually be closed and raise a
//! `psycopg2.InterfaceError`.
//!
//! Port notes (see the status file):
//! - `determine_key` builds a lambda from the method signature and evaluates
//!   it with `unsafe_eval`; Rust has no runtime evaluation over the ORM, so
//!   [`KeyResolver`] parses every key expression with the Python-subset
//!   interpreter of `odoo_tools::safe_eval`, resolves the `self`-rooted
//!   chains itself (`self.env.company.id`, `self.id`,
//!   `frozenset(self.env.companies.ids)`,
//!   `self._get_view_cache_key(view_id, view_type, **options)`, ...) and
//!   evaluates what remains against the call arguments: keyword arguments by
//!   name, then positional arguments in the order the expressions name their
//!   parameters. The port's methods carry no signature, so a parameter the
//!   call omits gets a marker where Python would use the parameter default.
//! - `method` in the key tuple is the method name (Python: the bound method
//!   object, which the key cannot carry).
//! - the signal/threading machinery of `log_ormcache_stats` is dropped;
//!   the function logs the current stats directly.
//! - `get_cache_size` estimates the size of a cached `Value` (Python walks
//!   the object graph with `sys.getsizeof`).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Instant;

use odoo::prelude::*;
use odoo::sql_db::Cursor;
use odoo_tools::safe_eval::ast::{CodeObj, Comprehension, EvalMode, Expr, FormattedValue, JStrPart, Keyword};
use odoo_tools::safe_eval::eval::Interpreter;
use odoo_tools::safe_eval::evaluation::compile_codeobj;
use odoo_tools::safe_eval::PyError;

use crate::decorators::OrmcacheSpec;
use crate::environments::cache::{CacheKey, CacheLayer};
use crate::environments::{Environment, Transaction};
use crate::identifiers::Id;
use crate::method::{Method, MethodCtx, MethodFn, Ret};
use crate::model_class::MethodChain;
use crate::records::Records;

/// Statistic counters for cache entries (`ormcache_counter`, cache.py:28).
#[derive(Clone, Debug, Default)]
pub struct OrmcacheCounter {
    /// Cache hits.
    pub hit: u64,
    /// Cache misses.
    pub miss: u64,
    /// Errors computing a cache key.
    pub err: u64,
    /// Time spent generating values (seconds).
    pub gen_time: f64,
    /// The name of the cache the entries live in.
    pub cache_name: String,
    /// Hits that are the first of this transaction for the key.
    pub tx_hit: u64,
    /// Misses that are the first of this transaction for the key.
    pub tx_miss: u64,
    /// Transaction key errors.
    pub tx_err: u64,
}

impl OrmcacheCounter {
    /// `counter.ratio`: `100.0 * self.hit / (self.hit + self.miss or 1)`.
    pub fn ratio(&self) -> f64 {
        100.0 * self.hit as f64 / (self.hit + self.miss).max(1) as f64
    }

    /// `counter.tx_ratio`.
    pub fn tx_ratio(&self) -> f64 {
        100.0 * self.tx_hit as f64 / (self.tx_hit + self.tx_miss).max(1) as f64
    }

    /// `counter.tx_calls`.
    pub fn tx_calls(&self) -> u64 {
        self.tx_hit + self.tx_miss
    }
}

/// Statistic counters dictionary, maps (dbname, method name) to counter
/// (`_COUNTERS`, cache.py:55).
static COUNTERS: OnceLock<Mutex<HashMap<(String, &'static str), OrmcacheCounter>>> = OnceLock::new();

fn counters() -> MutexGuard<'static, HashMap<(String, &'static str), OrmcacheCounter>> {
    COUNTERS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The counter of one method, created on demand (Python: a defaultdict).
fn counter_for(db_name: &str, method_name: &'static str) -> (String, &'static str) {
    let key = (db_name.to_string(), method_name);
    let mut counters = counters();
    counters.entry(key.clone()).or_default();
    key
}

/// LRU cache decorator for model methods (`ormcache`, cache.py:59): bound to
/// one method, it looks the call up in the transaction's ormcache layer named
/// by the spec, and calls the method on a miss.
pub struct OrmCache {
    /// The name of the registry cache the results go into
    /// (`ormcache(cache=...)`, one of `registry._REGISTRY_CACHES`).
    pub cache_name: String,
    /// The key expressions (`ormcache(*args)`).
    pub keys: Vec<String>,
    /// The decorated method (`self.method`), bound at construction.
    method: MethodFn,
    /// The name of the decorated method (the counters key, Python: the
    /// function object).
    pub method_name: &'static str,
    /// A single-method chain, for calling the method with the calling
    /// convention (`super()` correctly reports "no super implementation",
    /// like Python where the ormcache wrapper hides the MRO).
    chain: Arc<MethodChain>,
}

impl OrmCache {
    /// `ormcache(*args, cache='default')` bound to a method (`__call__`):
    /// build the cache object for one method from its spec.
    pub fn new(spec: OrmcacheSpec, method_name: &'static str, method: MethodFn) -> OrmCache {
        // Python: `assert not hasattr(self, 'method')` — one ormcache per
        // method; the port binds the method at construction, so the assertion
        // holds by construction.
        OrmCache {
            cache_name: spec.cache_name,
            keys: spec.keys,
            method,
            method_name,
            chain: Arc::new(MethodChain::from_methods(vec![Method::new(method_name, method)])),
        }
    }

    /// The cache object of a registered method — Python's
    /// `self.<method>.__cache__`: the ormcache spec of its most-derived
    /// definition. An error when the method is not registered or not
    /// ormcache'd (Python: `AttributeError: '__cache__'`).
    pub fn of_method(recs: &Records, name: &str) -> OdooResult<OrmCache> {
        let missing = || OdooError::internal(format!("{:?} object has no attribute {name:?}", recs.model_name()));
        let chain = recs.class().method_chain(name).ok_or_else(missing)?;
        let first = chain.get(0).ok_or_else(missing)?;
        let spec = first.flags.ormcache.clone().ok_or_else(|| {
            OdooError::internal(format!("method {name:?} of model {:?} has no attribute '__cache__'", recs.model_name()))
        })?;
        Ok(OrmCache::new(spec, first.name, first.func))
    }

    /// The bound method, for the dispatcher.
    pub fn method(&self) -> MethodFn {
        self.method
    }

    /// `determine_key()` + `self.key(*args, **kwargs)`: the cache key of a
    /// call — the tuple `('self._name', method, *key_expressions)` (cache.py:136).
    ///
    /// The expressions are evaluated against the call, like the lambda Python
    /// builds from the method signature: keyword arguments by name, then
    /// positional arguments in the order the expressions name their
    /// parameters; the `self`-rooted chains are resolved by the ORM (see
    /// [`KeyResolver`]).
    pub async fn key(&self, recs: &Records, args: &[Value], kwargs: &Object) -> OdooResult<Vec<Value>> {
        let mut key = Vec::with_capacity(self.keys.len() + 2);
        key.push(Value::from(recs.model_name()));
        key.push(Value::from(self.method_name));

        // the locals of Python's lambda: `method`, then the parameters
        let mut context = Object::new();
        context.insert("method".to_string(), Value::from(self.method_name));
        let mut expressions = Vec::with_capacity(self.keys.len());
        let mut params: Vec<String> = Vec::new();
        for (expression_index, expression) in self.keys.iter().enumerate() {
            let parsed = parse_expression(expression);
            let code = match parsed.as_ref() {
                Ok(code) => code.clone(),
                Err(error) => {
                    return Err(OdooError::internal(format!(
                        "invalid ormcache key expression {expression:?} of method {:?}: {error}",
                        self.method_name,
                    )));
                }
            };
            let Some(parsed) = code.expression else {
                return Err(OdooError::internal(format!(
                    "ormcache key expression {expression:?} of method {:?} is not an expression",
                    self.method_name,
                )));
            };
            let mut parts = Vec::new();
            let rewritten = rewrite_expression(parsed, expression_index, &mut parts, &mut params);
            expressions.push((expression.as_str(), rewritten, parts));
        }
        for (index, name) in params.iter().enumerate() {
            // avoid using positional arguments when a keyword argument has the same name
            if kwargs.contains_key(name) {
                continue;
            }
            let value = match args.get(index) {
                Some(value) => value.clone(),
                // Python: the parameter keeps its default; the port's methods
                // carry no signature, so the key gets a marker instead
                None => default_marker(name),
            };
            context.insert(name.clone(), value);
        }
        for (name, value) in kwargs.iter() {
            context.insert(name.clone(), value.clone());
        }

        let mut resolver = KeyResolver { recs: recs.clone(), context, source: String::new() };
        for (expression_index, (source, rewritten, parts)) in expressions.into_iter().enumerate() {
            resolver.source = source.to_string();
            resolver.resolve_parts(expression_index, parts, source).await?;
            key.push(resolver.eval(&rewritten)?);
        }
        Ok(key)
    }

    /// The transaction layer the entries live in (`model.env.transaction.
    /// ormcaches__[self.cache_name]`); a missing layer is an error (Python
    /// raises through the `TypeError` of a closed transaction).
    fn layer(&self, recs: &Records) -> OdooResult<Arc<Mutex<CacheLayer>>> {
        let transaction = recs.env().transaction();
        let layer = transaction.lock().ormcaches.get(self.cache_name.as_str()).cloned();
        match layer {
            Some(layer) => Ok(layer),
            None => Err(OdooError::internal(format!(
                "no ormcache layer named {:?} on the transaction",
                self.cache_name,
            ))),
        }
    }

    /// The counter of this call (cache.py:107).
    fn counter_key(&self, recs: &Records) -> (String, &'static str) {
        counter_for(&recs.env().registry().db_name, self.method_name)
    }

    /// The transaction bookkeeping of the first lookups (`tx_lookups`,
    /// cache.py:151): the set of keys already looked up on this cursor, kept
    /// in `cr.cache['_ormcache_lookups']`.
    fn register_tx_lookup(&self, recs: &Records, key: &CacheKey) -> bool {
        let cr_cache = recs.env().cr().cache.clone();
        let mut cache = cr_cache.lock().expect("cr cache lock");
        let lookups = cache
            .entry("_ormcache_lookups".to_string())
            .or_insert_with(|| Value::Array(Vec::new()));
        let tx_key = Value::from(key.as_str());
        let first = !lookups.as_array().is_some_and(|items| items.iter().any(|item| item.py_eq(&tx_key)));
        if first {
            if let Some(items) = lookups.as_array_mut() {
                items.push(tx_key);
            }
        }
        first
    }

    /// `lookup(*args, **kwargs)` (cache.py:140): return the cached value, or
    /// call the method on a miss and cache the result.
    pub async fn lookup(&self, recs: &Records, args: &[Value], kwargs: &Object) -> OdooResult<Ret> {
        let layer = self.layer(recs)?;
        let key = self.key(recs, args, kwargs).await?;
        let key_cache = CacheKey::of(&Value::Array(key.clone()));
        let counter_key = self.counter_key(recs);
        let tx_first_lookup = self.register_tx_lookup(recs, &key_cache);

        {
            let mut counters = counters();
            let counter = counters.get_mut(&counter_key).expect("counter created above");
            counter.cache_name.clone_from(&self.cache_name);
        }

        let cached = layer.lock().expect("cache layer lock").get(&key_cache);
        let value = match cached {
            Some(value) => {
                let mut counters = counters();
                let counter = counters.get_mut(&counter_key).expect("counter created above");
                counter.hit += 1;
                counter.tx_hit += u64::from(tx_first_lookup);
                // Python returns the cached object itself: a cached `None`
                // is `None` again, not a null value
                return Ok(match value {
                    Value::Null => Ret::None,
                    value => Ret::Value(value),
                });
            }
            None => {
                {
                    let mut counters = counters();
                    let counter = counters.get_mut(&counter_key).expect("counter created above");
                    counter.miss += 1;
                    counter.tx_miss += u64::from(tx_first_lookup);
                }
                let start = Instant::now();
                let mut ctx = MethodCtx::new(Arc::clone(&self.chain), 0);
                let value = (self.method)(recs, args, kwargs, &mut ctx).await?;
                let mut counters = counters();
                counters
                    .get_mut(&counter_key)
                    .expect("counter created above")
                    .gen_time += start.elapsed().as_secs_f64();
                value
            }
        };

        // cache the value — only when it is a plain value; Python caches
        // whatever the method returns and relies on the discipline of never
        // returning a recordset; the port refuses recordsets explicitly
        let cached_value = match &value {
            Ret::None => null,
            Ret::Value(value) => value.clone(),
            Ret::Records(_) => {
                return Err(OdooError::internal(format!(
                    "ormcache method {:?} returned a recordset; cached methods must return plain values",
                    self.method_name,
                )));
            }
        };
        layer.lock().expect("cache layer lock").set(key_cache, cached_value);
        Ok(value)
    }

    /// `get_value(*args, cache_default=None, **kwargs)` (cache.py:96): return
    /// the cached result of the call, or ``default`` if it is not in the
    /// cache. Unlike [`OrmCache::lookup`], this never computes it.
    pub async fn get_value(
        &self,
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        default: Value,
    ) -> OdooResult<Value> {
        let layer = self.layer(recs)?;
        let key = self.key(recs, args, kwargs).await?;
        let key_cache = CacheKey::of(&Value::Array(key.clone()));
        let counter_key = self.counter_key(recs);
        let tx_first_lookup = self.register_tx_lookup(recs, &key_cache);

        {
            let mut counters = counters();
            let counter = counters.get_mut(&counter_key).expect("counter created above");
            counter.cache_name.clone_from(&self.cache_name);
        }

        let cached = { layer.lock().expect("cache layer lock").get(&key_cache) };
        match cached {
            Some(value) => {
                let mut counters = counters();
                let counter = counters.get_mut(&counter_key).expect("counter created above");
                counter.hit += 1;
                counter.tx_hit += u64::from(tx_first_lookup);
                Ok(value)
            }
            None => {
                let mut counters = counters();
                let counter = counters.get_mut(&counter_key).expect("counter created above");
                counter.miss += 1;
                counter.tx_miss += u64::from(tx_first_lookup);
                Ok(default)
            }
        }
    }

    /// `add_value(*args, cache_value=None, **kwargs)` (cache.py:90): store a
    /// value in the cache without calling the method.
    pub async fn add_value(
        &self,
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        cache_value: Value,
    ) -> OdooResult<()> {
        let layer = self.layer(recs)?;
        let key = self.key(recs, args, kwargs).await?;
        layer
            .lock()
            .expect("cache layer lock")
            .set(CacheKey::of(&Value::Array(key)), cache_value);
        Ok(())
    }

    /// `set`: the value goes in the transaction's layer, like `add_value`
    /// with the key already computed (used by the tests and by code that
    /// caches a value computed elsewhere).
    pub fn set(&self, recs: &Records, key: Vec<Value>, cache_value: Value) -> OdooResult<()> {
        let layer = self.layer(recs)?;
        layer
            .lock()
            .expect("cache layer lock")
            .set(CacheKey::of(&Value::Array(key)), cache_value);
        Ok(())
    }

    /// `invalidate`: clear this cache for the transaction (the dispatcher and
    /// `transaction.invalidate_ormcache` clear whole caches by name).
    pub fn invalidate(&self, transaction: &Transaction) {
        transaction.invalidate_ormcache(&self.cache_name);
    }

    /// `clear`: drop every entry of this cache on the transaction — the
    /// layer of `cache_name` is replaced by an empty one, like
    /// `transaction.invalidate_ormcache` does for the named subsets.
    pub fn clear(&self, transaction: &Transaction) {
        transaction.invalidate_ormcache(&self.cache_name);
    }
}

// ---------------------------------------------------------------------------
// Key expressions (`determine_key`, cache.py:127)
// ---------------------------------------------------------------------------

/// The pseudo-filename of the key expressions in error reports.
const KEY_FILENAME: &str = "<ormcache key>";

/// A key expression parsed once per distinct source: Python evaluates the
/// lambda built by `determine_key` once, at decoration time.
type ParsedExpression = Result<CodeObj, String>;
static PARSED: OnceLock<Mutex<HashMap<String, Arc<ParsedExpression>>>> = OnceLock::new();

fn parse_expression(expression: &str) -> Arc<ParsedExpression> {
    PARSED
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .entry(expression.to_string())
        .or_insert_with(|| {
            Arc::new(
                compile_codeobj(expression, KEY_FILENAME, EvalMode::Eval).map_err(|error| error.repr()),
            )
        })
        .clone()
}

/// The key part of a parameter the call omitted (Python: its default value).
fn default_marker(name: &str) -> Value {
    let mut marker = Object::new();
    marker.insert("__odoo_ormcache_default__".to_string(), Value::from(name));
    Value::Object(marker)
}

/// One step of a `self`-rooted chain, outermost first.
#[derive(Debug, Clone)]
enum ChainStep {
    /// `.name`
    Attr(String),
    /// `.name(args, key=value, **kwargs)`
    Call { name: String, args: Vec<Expr>, keywords: Vec<Keyword> },
    /// `[index]`
    Subscript(Box<Expr>),
}

/// A part of a key expression the ORM resolves itself; the expression is left
/// as a placeholder name standing for the part's value.
#[derive(Debug)]
enum Part {
    /// A `self`-rooted chain.
    Chain(Vec<ChainStep>),
    /// `frozenset(x)` / `set(x)`: Python hashes them regardless of the order
    /// of their elements.
    Set(Box<Expr>),
}

fn placeholder(expression_index: usize, part_index: usize) -> Expr {
    Expr::Name(placeholder_name(expression_index, part_index))
}

fn placeholder_name(expression_index: usize, part_index: usize) -> String {
    format!("__ormcache_part_{expression_index}_{part_index}")
}

fn is_parameter(name: &str) -> bool {
    name != "self" && name != "method" && odoo_tools::safe_eval::builtins::lookup_builtin(name).is_none()
}

/// Rewrite one key expression: every part the ORM resolves becomes a
/// placeholder recorded in `parts` (the parts of a nesting come before the
/// part that contains them, so they resolve innermost first), and the
/// parameters the expression reads are collected in `params`, in order of
/// first occurrence (the order the positional arguments bind in).
fn rewrite_expression(expr: Expr, expression_index: usize, parts: &mut Vec<Part>, params: &mut Vec<String>) -> Expr {
    // `frozenset(x)` / `set(x)`
    if let Expr::Call { func, args, keywords } = &expr {
        if let (Expr::Name(name), [argument], []) = (&**func, args.as_slice(), keywords.as_slice()) {
            if name == "frozenset" || name == "set" {
                let argument = rewrite_expression(argument.clone(), expression_index, parts, params);
                parts.push(Part::Set(Box::new(argument)));
                return placeholder(expression_index, parts.len() - 1);
            }
        }
    }

    // a `self`-rooted chain
    let mut steps = Vec::new();
    let root = collect_steps(expr, &mut steps);
    if matches!(&root, Expr::Name(name) if name == "self") {
        // the nested expressions of the call and subscript steps first
        for step in &mut steps {
            match step {
                ChainStep::Call { args, keywords, .. } => {
                    for argument in args.iter_mut() {
                        *argument = rewrite_expression(
                            std::mem::replace(argument, Expr::Constant(Value::Null)),
                            expression_index,
                            parts,
                            params,
                        );
                    }
                    for keyword in keywords.iter_mut() {
                        keyword.value = rewrite_expression(
                            std::mem::replace(&mut keyword.value, Expr::Constant(Value::Null)),
                            expression_index,
                            parts,
                            params,
                        );
                    }
                }
                ChainStep::Subscript(slice) => {
                    *slice = Box::new(rewrite_expression(
                        std::mem::replace(&mut **slice, Expr::Constant(Value::Null)),
                        expression_index,
                        parts,
                        params,
                    ));
                }
                ChainStep::Attr(_) => {}
            }
        }
        parts.push(Part::Chain(steps));
        return placeholder(expression_index, parts.len() - 1);
    }

    let expr = rebuild(root, steps);
    if let Expr::Name(name) = &expr {
        if is_parameter(name) && !params.contains(name) {
            params.push(name.clone());
        }
    }
    map_children(expr, &mut |child| rewrite_expression(child, expression_index, parts, params))
}

/// Split an expression into its outermost chain steps and the expression they
/// are applied to: `self.env.user.name` -> `[Attr(env), Attr(user), Attr(name)]`
/// and `self`.
fn collect_steps(expr: Expr, steps: &mut Vec<ChainStep>) -> Expr {
    match expr {
        Expr::Attribute { value, attr } => {
            steps.push(ChainStep::Attr(attr));
            collect_steps(*value, steps)
        }
        // `obj.name(...)`: the call is the step; a plain call `expr(...)` ends
        // the chain
        Expr::Call { func, args, keywords } => match *func {
            Expr::Attribute { value, attr } => {
                steps.push(ChainStep::Call { name: attr, args, keywords });
                collect_steps(*value, steps)
            }
            func => Expr::Call { func: Box::new(func), args, keywords },
        },
        Expr::Subscript { value, slice } => {
            steps.push(ChainStep::Subscript(slice));
            collect_steps(*value, steps)
        }
        other => other,
    }
}

/// The inverse of [`collect_steps`]: apply the steps to the expression.
fn rebuild(inner: Expr, steps: Vec<ChainStep>) -> Expr {
    steps.into_iter().fold(inner, |inner, step| match step {
        ChainStep::Attr(attr) => Expr::Attribute { value: Box::new(inner), attr },
        ChainStep::Call { name, args, keywords } => Expr::Call {
            func: Box::new(Expr::Attribute { value: Box::new(inner), attr: name }),
            args,
            keywords,
        },
        ChainStep::Subscript(slice) => Expr::Subscript { value: Box::new(inner), slice },
    })
}

/// Apply `f` to the direct sub-expressions of `expr`.
fn map_children(expr: Expr, f: &mut dyn FnMut(Expr) -> Expr) -> Expr {
    fn all(items: Vec<Expr>, f: &mut dyn FnMut(Expr) -> Expr) -> Vec<Expr> {
        items.into_iter().map(|item| f(item)).collect()
    }
    fn opt(item: Option<Box<Expr>>, f: &mut dyn FnMut(Expr) -> Expr) -> Option<Box<Expr>> {
        item.map(|item| Box::new(f(*item)))
    }
    fn comprehension(generators: Vec<Comprehension>, f: &mut dyn FnMut(Expr) -> Expr) -> Vec<Comprehension> {
        generators
            .into_iter()
            .map(|generator| Comprehension {
                target: generator.target,
                iter: f(generator.iter),
                ifs: all(generator.ifs, f),
            })
            .collect()
    }
    match expr {
        Expr::Constant(value) => Expr::Constant(value),
        Expr::Name(name) => Expr::Name(name),
        Expr::Tuple(items) => Expr::Tuple(all(items, f)),
        Expr::List(items) => Expr::List(all(items, f)),
        Expr::Set(items) => Expr::Set(all(items, f)),
        Expr::Dict { keys, values } => Expr::Dict {
            keys: keys.into_iter().map(|key| key.map(&mut *f)).collect(),
            values: all(values, f),
        },
        Expr::BinOp { left, op, right, inplace } => Expr::BinOp {
            left: Box::new(f(*left)),
            op,
            right: Box::new(f(*right)),
            inplace,
        },
        Expr::UnaryOp { op, operand } => Expr::UnaryOp { op, operand: Box::new(f(*operand)) },
        Expr::BoolOp { op, values } => Expr::BoolOp { op, values: all(values, f) },
        Expr::Compare { left, ops, comparators } => Expr::Compare {
            left: Box::new(f(*left)),
            ops,
            comparators: all(comparators, f),
        },
        Expr::IfExp { test, body, orelse } => Expr::IfExp {
            test: Box::new(f(*test)),
            body: Box::new(f(*body)),
            orelse: Box::new(f(*orelse)),
        },
        Expr::Lambda { params, body } => Expr::Lambda { params, body: Box::new(f(*body)) },
        Expr::Call { func, args, keywords } => Expr::Call {
            func: Box::new(f(*func)),
            args: all(args, f),
            keywords: keywords
                .into_iter()
                .map(|keyword| Keyword { name: keyword.name, value: f(keyword.value) })
                .collect(),
        },
        Expr::Starred(inner) => Expr::Starred(Box::new(f(*inner))),
        Expr::Attribute { value, attr } => Expr::Attribute { value: Box::new(f(*value)), attr },
        Expr::Subscript { value, slice } => Expr::Subscript { value: Box::new(f(*value)), slice: Box::new(f(*slice)) },
        Expr::Slice { lower, upper, step } => Expr::Slice { lower: opt(lower, f), upper: opt(upper, f), step: opt(step, f) },
        Expr::ListComp { elt, generators } => Expr::ListComp { elt: Box::new(f(*elt)), generators: comprehension(generators, f) },
        Expr::SetComp { elt, generators } => Expr::SetComp { elt: Box::new(f(*elt)), generators: comprehension(generators, f) },
        Expr::GeneratorExp { elt, generators } => Expr::GeneratorExp { elt: Box::new(f(*elt)), generators: comprehension(generators, f) },
        Expr::DictComp { key, value, generators } => Expr::DictComp {
            key: Box::new(f(*key)),
            value: Box::new(f(*value)),
            generators: comprehension(generators, f),
        },
        Expr::JoinedStr { parts } => Expr::JoinedStr {
            parts: parts
                .into_iter()
                .map(|part| match part {
                    JStrPart::Literal(text) => JStrPart::Literal(text),
                    JStrPart::Value(value) => JStrPart::Value(FormattedValue {
                        value: f(value.value),
                        conversion: value.conversion,
                        spec: value.spec,
                    }),
                })
                .collect(),
        },
        Expr::NamedExpr { target, value } => Expr::NamedExpr { target: Box::new(f(*target)), value: Box::new(f(*value)) },
        Expr::Yield(inner) => Expr::Yield(opt(inner, f)),
        Expr::Await(inner) => Expr::Await(Box::new(f(*inner))),
    }
}

/// `frozenset(iterable)` / `set(iterable)` with the elements in a canonical
/// order: Python hashes and compares them regardless of order, the port keys
/// the cache on the JSON of the values.
fn canonical_set(value: &Value) -> OdooResult<Value> {
    let items = value.as_slice().ok_or_else(|| {
        OdooError::internal(format!("'{}' object is not iterable (ormcache key expression)", Value::type_name(value)))
    })?;
    let mut unique: Vec<Value> = Vec::new();
    for item in items {
        if !unique.iter().any(|kept| kept.py_eq(item)) {
            unique.push(item.clone());
        }
    }
    unique.sort_by(|a, b| a.to_json().to_string().cmp(&b.to_json().to_string()));
    Ok(Value::from_vec(unique))
}

/// What a `self`-rooted chain resolves to while the ORM walks it.
#[derive(Clone)]
enum HostNode {
    Recs(Records),
    Env(Environment),
    Cursor(Cursor),
    Registry(Arc<crate::registry::Registry>),
}

enum HostStep {
    /// The chain goes on with another host object.
    Host(HostNode),
    /// The chain reached a plain value: the rest of the expression is left to the interpreter.
    Value(Value),
}

/// The host side of the key expressions: resolves the `self`-rooted chains
/// and evaluates the rewritten expressions over the call's arguments.
struct KeyResolver {
    /// The records the cached method is called on (`self`).
    recs: Records,
    /// The locals of Python's lambda: `method`, the parameters, then the
    /// values of the resolved parts.
    context: Object,
    /// The key expression being resolved (error reports).
    source: String,
}

impl KeyResolver {
    /// The value of a rewritten expression over the current context
    /// (`unsafe_eval` over the lambda's locals).
    fn eval(&self, expression: &Expr) -> OdooResult<Value> {
        let code = CodeObj {
            mode: EvalMode::Eval,
            body: Vec::new(),
            expression: Some(expression.clone()),
            filename: KEY_FILENAME.to_string(),
            names: Vec::new(),
            lines: Vec::new(),
            source: self.source.clone(),
        };
        let mut interpreter = Interpreter::new(self.context.clone(), self.source.clone(), KEY_FILENAME.to_string());
        interpreter.run(&code).map_err(PyError::into_odoo)
    }

    /// Resolve the parts of one key expression, innermost first, and bind
    /// each one's value to its placeholder.
    async fn resolve_parts(&mut self, expression_index: usize, parts: Vec<Part>, source: &str) -> OdooResult<()> {
        for (index, part) in parts.into_iter().enumerate() {
            let value = match part {
                Part::Set(argument) => canonical_set(&self.eval(&argument)?)?,
                Part::Chain(steps) => {
                    let mut node = Some(HostNode::Recs(self.recs.clone()));
                    let mut expression: Option<Expr> = None;
                    // the steps are stored outermost first: apply them from
                    // the innermost one (the last) outward
                    let mut position = steps.len();
                    while position > 0 && expression.is_none() {
                        position -= 1;
                        let current = node.take().expect("a node before the chain reaches a value");
                        // Box::pin cuts the async cycle: a chain step may call
                        // an ormcache'd method (`self.env.lang` calls
                        // `res.lang._lang_get`), whose lookup computes a key
                        match Box::pin(self.step(current, &steps[position])).await? {
                            HostStep::Host(next) => node = Some(next),
                            HostStep::Value(value) => {
                                self.context.insert(placeholder_name(expression_index, index), value);
                                // the steps still to apply are the outer ones
                                // (lower indices): the interpreter evaluates
                                // them on the plain value
                                expression = Some(rebuild(
                                    placeholder(expression_index, index),
                                    steps[..position].to_vec(),
                                ));
                            }
                        }
                    }
                    match (expression, node) {
                        (Some(expression), _) => self.eval(&expression)?,
                        // the whole chain resolved to a host object
                        (None, Some(HostNode::Recs(_))) => {
                            return Err(OdooError::internal(format!(
                                "ormcache key expression {source:?} resolves to a recordset; cache keys are plain values"
                            )));
                        }
                        (None, Some(_)) => {
                            return Err(OdooError::internal(format!(
                                "ormcache key expression {source:?} resolves to an object that cannot be a cache key"
                            )));
                        }
                        (None, None) => {
                            return Err(OdooError::internal(format!(
                                "ormcache key expression {source:?} did not resolve"
                            )));
                        }
                    }
                }
            };
            self.context.insert(placeholder_name(expression_index, index), value);
        }
        Ok(())
    }

    /// One chain step applied to the node the previous steps resolved to.
    async fn step(&self, node: HostNode, step: &ChainStep) -> OdooResult<HostStep> {
        match step {
            ChainStep::Attr(name) => self.attribute(node, name).await,
            ChainStep::Call { name, args, keywords } => {
                let HostNode::Recs(recs) = node else {
                    return Err(OdooError::internal(format!(
                        "ormcache key expression {:?} calls {name:?} on an object that has no methods",
                        self.source
                    )));
                };
                let mut call_args = Vec::with_capacity(args.len());
                for argument in args {
                    call_args.push(self.eval(argument)?);
                }
                let mut call_kwargs = Object::new();
                for keyword in keywords {
                    let value = self.eval(&keyword.value)?;
                    match &keyword.name {
                        Some(name) => {
                            call_kwargs.insert(name.clone(), value);
                        }
                        // `**kwargs` of the expression
                        None => match value {
                            Value::Object(object) => {
                                for (name, value) in object.iter() {
                                    call_kwargs.insert(name.clone(), value.clone());
                                }
                            }
                            other => {
                                return Err(OdooError::internal(format!(
                                    "ormcache key expression {:?} expands a {} value with **",
                                    self.source,
                                    Value::type_name(&other)
                                )));
                            }
                        },
                    }
                }
                match recs.call(name, &call_args, &call_kwargs).await? {
                    Ret::Value(value) => Ok(HostStep::Value(value)),
                    Ret::None => Ok(HostStep::Value(null)),
                    Ret::Records(recs) => Ok(HostStep::Host(HostNode::Recs(recs))),
                }
            }
            ChainStep::Subscript(slice) => {
                let index = self.eval(slice)?;
                match node {
                    // `self.env[model_name]`
                    HostNode::Env(env) => match index.as_str() {
                        Some(model_name) => Ok(HostStep::Host(HostNode::Recs(env.model(model_name)))),
                        None => Err(OdooError::internal(format!(
                            "model name must be a string, got {} (ormcache key expression {:?})",
                            Value::type_name(&index),
                            self.source
                        ))),
                    },
                    _ => Err(OdooError::internal(format!(
                        "ormcache key expression {:?} subscripts an object the port cannot index",
                        self.source
                    ))),
                }
            }
        }
    }

    /// `node.name`: the attributes of the ORM objects a key expression may read.
    async fn attribute(&self, node: HostNode, name: &str) -> OdooResult<HostStep> {
        let unknown = |object: &str| {
            OdooError::internal(format!("'{object}' object has no attribute {name:?} (ormcache key expression {:?})", self.source))
        };
        match node {
            HostNode::Recs(recs) => match name {
                "_name" => Ok(HostStep::Value(Value::from(recs.model_name()))),
                // Python: `self.id` is None on an empty recordset
                "id" => Ok(HostStep::Value(if recs.is_empty() { null } else { recs.id()?.to_value() })),
                "ids" | "_ids" => Ok(HostStep::Value(Value::from_vec(
                    recs.ids().iter().map(Id::to_value).collect::<Vec<Value>>(),
                ))),
                "env" => Ok(HostStep::Host(HostNode::Env(recs.env().clone()))),
                name => Ok(HostStep::Value(recs.get(name).await?)),
            },
            HostNode::Env(env) => match name {
                "uid" => Ok(HostStep::Value(Value::from(env.uid()))),
                "su" => Ok(HostStep::Value(Value::from(env.su()))),
                "lang" => Ok(HostStep::Value(env.lang().await?.map(Value::from).unwrap_or(null))),
                "context" => Ok(HostStep::Value(Value::Object(env.context().clone()))),
                "cr" => Ok(HostStep::Host(HostNode::Cursor(env.cr().clone()))),
                "company" => Ok(HostStep::Host(HostNode::Recs(env.company().await?))),
                "companies" => Ok(HostStep::Host(HostNode::Recs(env.companies().await?))),
                "user" => Ok(HostStep::Host(HostNode::Recs(env.user()))),
                "website" => Ok(HostStep::Host(HostNode::Recs(env.website()))),
                "registry" => Ok(HostStep::Host(HostNode::Registry(Arc::clone(env.registry())))),
                _ => Err(unknown("odoo.api.Environment")),
            },
            HostNode::Cursor(cr) => match name {
                "dbname" => Ok(HostStep::Value(Value::from(cr.dbname()))),
                _ => Err(unknown("odoo.sql_db.Cursor")),
            },
            HostNode::Registry(registry) => match name {
                "db_name" => Ok(HostStep::Value(Value::from(registry.db_name.as_str()))),
                _ => Err(unknown("odoo.orm.registry.Registry")),
            },
        }
    }
}

/// `get_cache_key_counter(bound_method, *args, **kwargs)` (cache.py:328):
/// return the cache layer name, the cache key and the stat counter for the
/// given call. Used for testing only.
pub async fn get_cache_key_counter(
    recs: &Records,
    ormcache: &OrmCache,
    args: &[Value],
    kwargs: &Object,
) -> OdooResult<(String, Vec<Value>, OrmcacheCounter)> {
    let key = ormcache.key(recs, args, kwargs).await?;
    let counter_key = ormcache.counter_key(recs);
    let counter = counters().get(&counter_key).cloned().unwrap_or_default();
    Ok((ormcache.cache_name.clone(), key, counter))
}

/// `log_ormcache_stats(sig=None, frame=None)` (cache.py:184): log statistics
/// of ormcache usage by database, cache and method.
///
/// Python collects the data in a thread triggered by `SIGUSR1`/`SIGUSR2`;
/// Rust has no signal handlers here, so the function logs the current stats
/// directly.
pub fn log_ormcache_stats() {
    let mut log_msgs = vec!["Caches stats:".to_string()];
    // {dbname: {method: counter}} — collected into owned data (the counters
    // map is behind a global mutex)
    let mut by_db: HashMap<String, Vec<(&'static str, OrmcacheCounter)>> = HashMap::new();
    for ((db_name, method), counter) in counters().iter() {
        by_db
            .entry(db_name.clone())
            .or_default()
            .push((method, counter.clone()));
    }

    // browse the values in cache (Python: Registry.registries.snapshot)
    for (db_name, registry) in crate::registry::Registry::all() {
        log_msgs.push(format!("Database {db_name}:"));
        let caches = registry.registry_caches();
        for (cache_name, (_seq, cache)) in caches.iter() {
            log_msgs.push(format!(" * {cache_name}: {}/{}", cache.len(), cache.count()));
        }
        if let Some(stats) = by_db.get(db_name.as_str()) {
            log_msgs.push("Details:".to_string());
            log_msgs.push(format!(
                "{:>25},{:>7},{:>6},{:>6},{:>6},{:>13},{:>10},{:>13},{:>8}  Method",
                "Cache Name", "Entry", "Hit", "Miss", "Err", "Gen Time [s]", "Hit Ratio", "TX Hit Ratio", "TX Call"
            ));
            let mut stats = stats.clone();
            // sort by -gen_time then method name (Python: `-sz_entries_sum`)
            stats.sort_by(|(a_method, a_counter), (b_method, b_counter)| {
                b_counter
                    .gen_time
                    .partial_cmp(&a_counter.gen_time)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then(a_method.cmp(b_method))
            });
            for (method, counter) in stats {
                log_msgs.push(format!(
                    "{:>25},{:>7},{:>6},{:>6},{:>6},{:>13.3},{:>9.1}%,{:>12.1}%,{:>8}  {}",
                    counter.cache_name,
                    cache_entries_for(&db_name, method),
                    counter.hit,
                    counter.miss,
                    counter.err,
                    counter.gen_time,
                    counter.ratio(),
                    counter.tx_ratio(),
                    counter.tx_calls(),
                    method,
                ));
            }
        }
    }
    log::info!("{}", log_msgs.join("\n"));
}

/// The number of entries a method has in the caches of one database
/// (Python: the `StatsLine.nb_entries`, cache.py:230).
fn cache_entries_for(db_name: &str, method: &'static str) -> usize {
    let mut entries = 0;
    for (name, registry) in crate::registry::Registry::all() {
        if name.as_str() != db_name {
            continue;
        }
        let caches = registry.registry_caches();
        for (_seq, cache) in caches.values() {
            // the cache keys are `[model_name, method_name, ...]`
            for key in cache.iter() {
                if let Some(parts) = parse_key_parts(&key) {
                    if parts.get(1).and_then(Value::as_str) == Some(method) {
                        entries += 1;
                    }
                }
            }
        }
    }
    entries
}

/// Parse the stored canonical key back into its value parts (the keys are
/// JSON; see `CacheKey::of`).
fn parse_key_parts(key: &CacheKey) -> Option<Vec<Value>> {
    let json: serde_json::Value = serde_json::from_str(key.as_str()).ok()?;
    Value::from_json(json).as_slice().map(<[Value]>::to_vec)
}

/// `get_cache_size(obj)` (cache.py:339): estimate the size of a cached value.
///
/// Python walks the object graph with `sys.getsizeof`; the port estimates the
/// size of the canonical JSON of the `Value` (a lower bound for scalars, a
/// reasonable estimate for mappings and lists). Object values are refused
/// with an error log like Python does for BaseModel/Environment (`'<obj> is
/// cached by <method>'`): they must not be cached.
pub fn get_cache_size(value: &Value, cache_info: &str) -> u64 {
    if matches!(value, Value::Object(_)) {
        log::error!("{cache_info} cached an object value; cached methods must return plain values");
    }
    serde_json::to_string(&value.to_json()).map(|s| s.len() as u64).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fields::FieldDef;
    use crate::model_class::{ModelClass, ModelMeta};
    use crate::registry::Registry;
    use std::sync::Arc;

    // `method!` is exported at the crate root; import it under the module
    // name of this scope.
    use crate::method;

    fn test_env() -> (Environment, Arc<Registry>) {
        test_env_in("test_db")
    }

    /// The same fixture on a caller-chosen database name: the ormcache
    /// counters are keyed by db name, so parallel tests must not share them.
    /// `res.partner` carries the two methods the key expressions of the
    /// tests call on `self`; `res.lang._lang_get` validates `env.lang`.
    fn test_env_in(db_name: &str) -> (Environment, Arc<Registry>) {
        let mut registry = Registry::init(db_name, Vec::new());
        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        class.fields.insert("id".into(), FieldDef::id());
        class.fields.insert("name".into(), FieldDef::char("name"));
        class.methods.insert(
            "_current_website".into(),
            Arc::new(MethodChain::from_methods(vec![Method::new("_current_website", current_website)])),
        );
        class.methods.insert(
            "_get_view_cache_key".into(),
            Arc::new(MethodChain::from_methods(vec![Method::new("_get_view_cache_key", get_view_cache_key)])),
        );
        class.methods.insert(
            "cached".into(),
            Arc::new(MethodChain::from_methods(vec![Method::new("cached", cached_none).ormcache("default", &["greeting"])])),
        );
        registry.models.insert("res.partner".into(), Arc::new(class));
        let mut lang = ModelClass::new("res.lang", ModelMeta::new("res.lang"));
        lang.methods.insert(
            "_lang_get".into(),
            Arc::new(MethodChain::from_methods(vec![Method::new("_lang_get", lang_get)])),
        );
        registry.models.insert("res.lang".into(), Arc::new(lang));
        for model in ["res.company", "res.users", "res.website"] {
            let mut stub = ModelClass::new(model, ModelMeta::new(model));
            stub.fields.insert("id".into(), FieldDef::id());
            registry.models.insert(model.to_string(), Arc::new(stub));
        }
        // a seeded registry cache, as `setup_signaling` would create
        registry.registry_caches().insert(
            "default".to_string(),
            (0, Arc::new(crate::environments::CacheData::new(8192))),
        );
        let registry = Arc::new(registry);
        (Environment::detached(Arc::clone(&registry)), registry)
    }

    // The cached method: `_compute_domain(self, model_name, mode='read')`.
    method! {
        /// A stand-in for an ormcache'd model method.
        async fn compute_domain_test(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let mut p = crate::method::Params::new(args, kwargs);
            let model_name: String = p.get("model_name", String::new())?;
            let mode: String = p.get("mode", "read".to_string())?;
            p.done()?;
            Ok(Ret::Value(v!({"model": model_name, "mode": mode, "computed_for": recs.model_name()})))
        }
    }

    method! {
        /// `self._current_website()` (website_website.py) stand-in: a fixed record.
        async fn current_website(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Ok(Ret::Records(recs.env().model("res.website").browse(vec![Id::Db(3)])))
        }
    }

    method! {
        /// `_get_view_cache_key(view_id, view_type, **options)` stand-in: the
        /// arguments echoed back as a mapping.
        async fn get_view_cache_key(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Ok(Ret::Value(v!({"args": Value::Array(args.to_vec()), "kwargs": Value::Object(kwargs.clone())})))
        }
    }

    method! {
        /// `res.lang._lang_get(lang)` stand-in: every language is active.
        async fn lang_get(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx) -> OdooResult<Ret> {
            Ok(Ret::Value(Value::Bool(true)))
        }
    }

    method! {
        /// An ormcache'd method returning None.
        async fn cached_none(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx) -> OdooResult<Ret> {
            Ok(Ret::None)
        }
    }

    fn ormcache() -> OrmCache {
        OrmCache::new(
            crate::decorators::OrmcacheSpec {
                cache_name: "default".to_string(),
                keys: vec!["model_name".to_string(), "mode".to_string()],
            },
            "compute_domain_test",
            compute_domain_test,
        )
    }

    #[tokio::test]
    async fn test_ormcache_key_and_lookup() {
        let (env, _registry) = test_env();
        let recs = env.model("res.partner").browse(vec![Id::Db(1)]);
        let cache = ormcache();
        // prime the transaction's ormcache layer
        env.transaction().prime_registry_caches();

        // the key: [model name, method name, model_name arg, mode arg]
        let key = cache.key(&recs, &[v!("res.company"), v!("read")], &Object::new()).await.unwrap();
        assert_eq!(key, vec![v!("res.partner"), v!("compute_domain_test"), v!("res.company"), v!("read")]);
        // keyword arguments win over positional
        let key = cache
            .key(&recs, &[v!("ignored")], &vals! {"model_name": "res.users", "mode": "write"})
            .await
            .unwrap();
        assert_eq!(key[2], v!("res.users"));
        assert_eq!(key[3], v!("write"));
        // an omitted parameter gets the marker instead of Python's default
        let key = cache.key(&recs, &[v!("res.company")], &Object::new()).await.unwrap();
        assert_eq!(key[2], v!("res.company"));
        assert_eq!(key[3], default_marker("mode"));

        // first lookup: a miss, then the method runs and the result is cached
        let (_, _, before) =
            get_cache_key_counter(&recs, &cache, &[v!("res.company"), v!("read")], &Object::new()).await.unwrap();
        let ret = cache.lookup(&recs, &[v!("res.company"), v!("read")], &Object::new()).await.unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value.get("mode").and_then(Value::as_str), Some("read"));

        // second lookup: a hit with the cached value
        let ret = cache.lookup(&recs, &[v!("res.company"), v!("read")], &Object::new()).await.unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value.get("mode").and_then(Value::as_str), Some("read"));

        // get_value returns the cached value without computing
        let value = cache
            .get_value(&recs, &[v!("res.company"), v!("read")], &Object::new(), null)
            .await
            .unwrap();
        assert_eq!(value.get("model").and_then(Value::as_str), Some("res.company"));
        // a different key misses and falls back on the default
        let value = cache
            .get_value(&recs, &[v!("res.company"), v!("write")], &Object::new(), v!("nope"))
            .await
            .unwrap();
        assert_eq!(value, v!("nope"));

        // add_value stores without computing
        cache
            .add_value(&recs, &[v!("res.company"), v!("write")], &Object::new(), v!("cached"))
            .await
            .unwrap();
        assert_eq!(
            cache.get_value(&recs, &[v!("res.company"), v!("write")], &Object::new(), null).await.unwrap(),
            v!("cached")
        );

        // the counters, as deltas over the test (the global counters are
        // shared by every test on the same db name): two hits, two misses,
        // one cached generation
        let (name, key, counter) = get_cache_key_counter(
            &recs,
            &cache,
            &[v!("res.company"), v!("read")],
            &Object::new(),
        )
        .await
        .unwrap();
        assert_eq!(name, "default");
        assert_eq!(key[0], v!("res.partner"));
        // hits: lookup#2, get_value(read), get_value(cached write);
        // misses: lookup#1, get_value(missing write)
        assert_eq!(counter.hit - before.hit, 3);
        assert_eq!(counter.miss - before.miss, 2);
        assert!(counter.gen_time >= before.gen_time);
        let delta_ratio = 100.0 * (counter.hit - before.hit) as f64
            / (counter.hit - before.hit + counter.miss - before.miss).max(1) as f64;
        assert!((delta_ratio - 60.0).abs() < 0.01, "{}", delta_ratio);

        // invalidate/clear: the layer is emptied
        cache.invalidate(env.transaction());
        assert_eq!(
            cache.get_value(&recs, &[v!("res.company"), v!("read")], &Object::new(), v!("gone")).await.unwrap(),
            v!("gone")
        );
        let direct_key = cache.key(&recs, &[v!("res.company"), v!("read")], &Object::new()).await.unwrap();
        cache.set(&recs, direct_key, v!("direct")).unwrap();
        assert_eq!(
            cache.get_value(&recs, &[v!("res.company"), v!("read")], &Object::new(), null).await.unwrap(),
            v!("direct")
        );
        cache.clear(env.transaction());
    }

    #[tokio::test]
    async fn test_ormcache_transaction_layering() {
        // a value cached before save_state is visible after (parent layers);
        // a value cached inside the savepoint disappears on restore.
        // A separate db name keeps the global counters disjoint from
        // `test_ormcache_key_and_lookup` (they run in parallel).
        let (env, _registry) = test_env_in("layer_db");
        let recs = env.model("res.partner").browse(vec![Id::Db(1)]);
        let cache = ormcache();
        env.transaction().prime_registry_caches();

        cache
            .add_value(&recs, &[v!("x"), v!("read")], &Object::new(), v!("before"))
            .await
            .unwrap();
        env.transaction().save_state().await.unwrap();
        assert_eq!(
            cache.get_value(&recs, &[v!("x"), v!("read")], &Object::new(), null).await.unwrap(),
            v!("before")
        );
        cache
            .add_value(&recs, &[v!("x"), v!("read")], &Object::new(), v!("inside"))
            .await
            .unwrap();
        assert_eq!(
            cache.get_value(&recs, &[v!("x"), v!("read")], &Object::new(), null).await.unwrap(),
            v!("inside")
        );
        env.transaction().restore_state().await.unwrap();
        // Python: `_wrote__` is false, so restore_state *pushes* the inner
        // layer's data into the saved parent before wrapping it — the visible
        // value after restore is the inner one.
        assert_eq!(
            cache.get_value(&recs, &[v!("x"), v!("read")], &Object::new(), null).await.unwrap(),
            v!("inside")
        );
    }

    #[test]
    fn test_counter_ratios_and_stats() {
        let mut counter = OrmcacheCounter::default();
        counter.cache_name = "default".into();
        assert_eq!(counter.ratio(), 0.0);
        assert_eq!(counter.tx_calls(), 0);
        counter.hit = 3;
        counter.miss = 1;
        counter.tx_hit = 1;
        counter.tx_miss = 2;
        assert!((counter.ratio() - 75.0).abs() < 0.01);
        assert!((counter.tx_ratio() - 100.0 / 3.0).abs() < 0.01);
        assert_eq!(counter.tx_calls(), 3);
        // get_cache_size estimates from the canonical JSON
        assert!(get_cache_size(&v!("hello"), "test") > 0);
        assert!(get_cache_size(&v!({"a": 1, "b": v!([1, 2])}), "test") > get_cache_size(&v!(1), "test"));
        // log_ormcache_stats runs without entries
        log_ormcache_stats();
    }

    /// A cache object with the given key expressions.
    fn cache_with(keys: &[&str]) -> OrmCache {
        OrmCache::new(
            crate::decorators::OrmcacheSpec {
                cache_name: "default".to_string(),
                keys: keys.iter().map(|key| key.to_string()).collect(),
            },
            "compute_domain_test",
            compute_domain_test,
        )
    }

    #[tokio::test]
    async fn test_key_expression_evaluation() {
        let (env, _registry) = test_env_in("key_db");
        let ctx_env = env.derived(None, Some(vals! {"lang": "fr_FR"}), None).unwrap();
        let recs = ctx_env.model("res.partner").browse(vec![Id::Db(1)]);
        let cache = cache_with(&["self._name", "self.env.cr.dbname", "self.env.lang", "mode"]);
        let key = cache.key(&recs, &[], &vals! {"mode": "read"}).await.unwrap();
        // the key always starts with (self._name, method), like Python's
        // `values = ['self._name', 'method', *self.args]` (cache.py:136)
        assert_eq!(key[0], v!("res.partner"));
        assert_eq!(key[1], v!("compute_domain_test"));
        assert_eq!(key[2], v!("res.partner")); // the self._name expression
        assert_eq!(key[3], v!("key_db")); // self.env.cr.dbname
        assert_eq!(key[4], v!("fr_FR")); // self.env.lang (validated by res.lang._lang_get)
        assert_eq!(key[5], v!("read")); // the mode argument

        // positional arguments bind in the order the expressions name them,
        // inside wrappers too, like the lambda's parameters
        let cache = cache_with(&["frozenset(modules)", "lang"]);
        let key = cache
            .key(&recs, &[v!(["web", "base", "web"]), v!("en_US")], &Object::new())
            .await
            .unwrap();
        assert_eq!(key[2], v!(["base", "web"])); // deduplicated and sorted
        assert_eq!(key[3], v!("en_US"));

        // a parameter the call omits keeps a marker where Python would keep
        // the parameter's default
        let cache = cache_with(&["company_id"]);
        let key = cache.key(&recs, &[], &Object::new()).await.unwrap();
        assert_eq!(key[2], default_marker("company_id"));
    }

    /// The `self`-rooted chains the Python source uses in its key
    /// expressions (`self.env.uid`, `self.env.company.id`, `self.id`,
    /// `self._ids`, `self.env.context.get(...)`, `self.env.user.<method>()`,
    /// `self._current_website().id`, `self._get_view_cache_key(view_id,
    /// view_type, **options)`, `frozenset(...)`, `isinstance(...) and ...`).
    #[tokio::test]
    async fn test_key_expressions_resolve_self_chains() {
        let (env, _registry) = test_env_in("chain_db");
        let ctx_env = env
            .derived(None, Some(vals! {"allowed_company_ids": v!([7]), "debug": 1, "lang": "en_US"}), None)
            .unwrap();
        let recs = ctx_env.model("res.partner").browse(vec![Id::Db(1), Id::Db(2)]);
        let cache = cache_with(&[
            "self.env.uid",
            "self.env.su",
            "self.env.company.id",
            "self._ids",
            "self.env.context.get('debug') or None",
            "self.env.registry.db_name",
            "self._current_website().id",
            "self._get_view_cache_key(view_id, view_type, **options)",
            "frozenset(self._ids)",
            "isinstance(id_or_xmlid, str) and self._get_view_cache_key(view_id, view_type, **options)",
            "self.env['res.users']._ids",
        ]);
        let kwargs = vals! {
            "view_id": 5,
            "view_type": "form",
            "options": v!({"engine": "qweb"}),
            "id_or_xmlid": "module.view",
        };
        let key = cache.key(&recs, &[], &kwargs).await.unwrap();
        assert_eq!(key[2], v!(1)); // self.env.uid (the superuser)
        assert_eq!(key[3], v!(true)); // self.env.su
        assert_eq!(key[4], v!(7)); // self.env.company.id
        assert_eq!(key[5], v!([1, 2])); // self._ids
        assert_eq!(key[6], v!(1)); // context.get('debug') or None
        assert_eq!(key[7], v!("chain_db")); // self.env.registry.db_name
        assert_eq!(key[8], v!(3)); // self._current_website().id
        // the method call receives its positional arguments and the expanded **options
        assert_eq!(
            key[9],
            v!({"args": v!([5, "form"]), "kwargs": v!({"engine": "qweb"})})
        );
        assert_eq!(key[10], v!([1, 2])); // frozenset(self._ids)
        // `isinstance('module.view', str)` is true: the `and` returns the call's result
        assert_eq!(key[11], key[9]);
        assert_eq!(key[12], v!([])); // an empty recordset on the stub model
        // the arguments the expressions read are bound by name, even in a nested call
        let (cache_name, _, _) =
            get_cache_key_counter(&recs, &cache, &[], &Object::new()).await.unwrap();
        assert_eq!(cache_name, "default");

        // `self.id`: the id of a singleton, None on an empty recordset
        let cache = cache_with(&["self.id"]);
        let single = ctx_env.model("res.partner").browse(vec![Id::Db(9)]);
        assert_eq!(cache.key(&single, &[], &Object::new()).await.unwrap()[2], v!(9));
        let empty = ctx_env.model("res.partner").browse(Vec::<Id>::new());
        assert_eq!(cache.key(&empty, &[], &Object::new()).await.unwrap()[2], Value::Null);

        // a field of the records: `self.name` is read like `rec.field`
        let cache = cache_with(&["self.name"]);
        let name_field = single.class().get_field("name").unwrap();
        ctx_env.cache().set(&single, name_field, v!("Joe"), false).await.unwrap();
        assert_eq!(cache.key(&single, &[], &Object::new()).await.unwrap()[2], v!("Joe"));
        // a field the model does not have
        let cache = cache_with(&["self.no_such_field"]);
        assert!(cache.key(&single, &[], &Object::new()).await.is_err());
    }

    #[tokio::test]
    async fn test_key_expression_errors() {
        let (env, _registry) = test_env_in("error_db");
        let recs = env.model("res.partner").browse(vec![Id::Db(1)]);
        // a syntax error in the expression (Python: the eval of determine_key fails)
        let cache = cache_with(&["self.env["]);
        let err = cache.key(&recs, &[], &Object::new()).await.unwrap_err();
        assert!(err.to_string().contains("invalid ormcache key expression"), "{err}");
        // an attribute the Environment does not have
        let cache = cache_with(&["self.env.nope"]);
        let err = cache.key(&recs, &[], &Object::new()).await.unwrap_err();
        assert!(err.to_string().contains("has no attribute \"nope\""), "{err}");
        // a chain that resolves to a recordset cannot be a cache key
        let cache = cache_with(&["self.env.user"]);
        let err = cache.key(&recs, &[], &Object::new()).await.unwrap_err();
        assert!(err.to_string().contains("resolves to a recordset"), "{err}");
        // a method the model does not have
        let cache = cache_with(&["self._no_such_method()"]);
        let err = cache.key(&recs, &[], &Object::new()).await.unwrap_err();
        assert!(err.to_string().contains("has no attribute"), "{err}");
    }

    #[tokio::test]
    async fn test_of_method_and_dispatch_share_the_cache() {
        // the dispatcher and `self.<method>.__cache__` read and write the
        // same entries
        let (env, _registry) = test_env_in("of_method_db");
        let recs = env.model("res.partner").browse(vec![Id::Db(1)]);
        env.transaction().prime_registry_caches();

        // not registered / not ormcache'd
        let err = OrmCache::of_method(&recs, "nope").err().expect("not registered");
        assert!(err.to_string().contains("has no attribute"), "{err}");
        let err = OrmCache::of_method(&recs, "_current_website").err().expect("not ormcache'd");
        assert!(err.to_string().contains("__cache__"), "{err}");

        let cache = OrmCache::of_method(&recs, "cached").unwrap();
        assert_eq!(cache.cache_name, "default");
        assert_eq!(cache.keys, vec!["greeting".to_string()]);
        // a miss before the call
        assert_eq!(cache.get_value(&recs, &[], &vals! {"greeting": "hi"}, null).await.unwrap(), Value::Null);
        // the dispatcher caches what the method returns (None), and a hit
        // returns None again
        let ret = recs.call("cached", &[], &vals! {"greeting": "hi"}).await.unwrap();
        assert!(matches!(ret, Ret::None));
        let ret = recs.call("cached", &[], &vals! {"greeting": "hi"}).await.unwrap();
        assert!(matches!(ret, Ret::None));
        // a value stored through the cache object is what the call returns
        cache.add_value(&recs, &[], &vals! {"greeting": "hi"}, v!("stored")).await.unwrap();
        let ret = recs.call("cached", &[], &vals! {"greeting": "hi"}).await.unwrap();
        let Ret::Value(value) = ret else { panic!("expected the stored value") };
        assert_eq!(value, v!("stored"));
        // another key computes again
        let ret = recs.call("cached", &[], &vals! {"greeting": "yo"}).await.unwrap();
        assert!(matches!(ret, Ret::None));
    }
}
