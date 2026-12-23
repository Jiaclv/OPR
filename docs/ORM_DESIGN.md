# ORM design: the contract between the ORM and every model

`odoo/orm/*.py` and the `models.Model` classes of the addons are dynamic Python: a
metaclass builds registry classes from `_name` / `_inherit` declarations, field
attributes become columns, `super()` walks an MRO built from module load order, and
`self.field` hides cache, prefetch, compute and flush. Rust has none of that
machinery, so this document fixes, once, how the Rust port represents it. Every
unit that ports ORM code or a model must follow it; if something here turns out
unworkable, change *this file* first, then the code.

## 1. What maps to what

| Python | Rust |
|---|---|
| `class Foo(models.Model)` with `_name = 'foo'` | a unit struct `Foo` implementing `ModelDef` (`§4`) |
| `class Bar(models.Model)` with `_inherit = 'foo'` (no `_name`) | another `ModelDef` whose `meta.inherit` names `"foo"` (`§4`) |
| the registry class for a model (metaclass product) | `ModelClass`: fields, method chains, inherits — composed by `Registry` (`§3`) |
| `self` (recordset) | `recs: &Records` (`§6`) |
| method call `obj.method(args)` | `obj.call("method", &args, &kwargs).await` (`§5`) |
| `super().method(args)` | `cx.call_super(recs, args, kwargs).await` (`§5`) |
| `self.field` (read) | `recs.get("field").await?` / `recs.recs("field").await?` for relations |
| `self.field = value` (write to cache) | `recs.set("field", value).await?` |
| `self.env` | `recs.env()` |
| `self.env['other.model']` | `recs.model("other.model")` |
| `self.env.cr.execute(q, params)` | `recs.env().cr().execute(q, &params).await?` |
| `self.env.user`, `.company`, `.lang` | `recs.env().user()`, `.company()`, `.lang()` (`§7`) |
| `fields.Char(string=..., compute=...)` | an entry in `ModelDef::fields()`: `FieldDef::char("name").string(..).compute("..")` (`§8`) |
| `@api.depends('a', 'b.c')` | `Method::new("_compute_x", f).depends(&["a", "b.c"])` (`§5`) |
| dynamic values (dicts, lists, scalars) | `odoo::Value`, literals `v!` / `vals!` |
| search domains | `odoo_domain::domains::Domain` |
| SQL building | `odoo_tools::sql::SQL`, `odoo_domain::query::Query` |

## 2. Crate and module layout

`crates/core/odoo-orm` (lib `odoo_orm`) depends on `odoo` and `odoo-tools`. It holds
all of `odoo/orm/`: one Rust module per Python file, and where a Python file is
split between several units, one flat module per part named `<file>_<part>` (so that
each unit's scratch crate can compile its files alone):

| Rust module | Python file | Content |
|---|---|---|
| `identifiers` | `orm/identifiers.py` | `NewId`, `Id` |
| `types` | `orm/types.py` | type aliases |
| `utils` | `orm/utils.py` | `check_object_name`, `check_pg_name`, `parse_field_expr`, `expand_ids`, `Prefetch` |
| `commands` | `orm/commands.py` | `Command` constants (0-6) and helpers |
| `domains` | `orm/domains.py` | `Domain`: normalisation, validation, optimisation, `Domain::and_` / `or_`, leaf-to-SQL |
| `query` | `orm/query.py` | `Query`, `TableSQL` |
| `decorators` | `orm/decorators.py` | the data the decorators carry: `MethodFlags` and its builders |
| `environments` | `orm/environments.py` | `Environment`, `Transaction`, `Cache`, `CacheLayer` |
| `cache` | `orm/cache.py` | registry-level `ormcache` |
| `model_class` | — (Rust only) | declares `ModelClass`, `MethodChain`, `MethodName` |
| `model_classes` | `orm/model_classes.py` | composing `ModelDef`s into a `ModelClass` |
| `registry` | `orm/registry.py` (first part) | the `Registry` type: mapping over models, sequences, ormcache |
| `registry_setup`, `registry_init` | `orm/registry.py` (split) | `Registry::new`, setup of models and fields, trigger trees, `init_models`, schema checks, signaling |
| `models` | `orm/models.py` (first part) | `BaseModel` attributes, `_valid_field_parameter`, `Model` / `AbstractModel` |
| `models_<part>` (18 modules, `§6`) | `orm/models.py` (split) | the methods of `BaseModel` |
| `models_transient`, `models_cached` | `orm/models_transient.py`, `orm/models_cached.py` | their additions |
| `table_objects` | `orm/table_objects.py` | `TableObject`, `Constraint`, `Index` |
| `fields` | `orm/fields.py` (base class) | `FieldDef`, `FieldType`, `FieldArgs`, the builders and the common parameters |
| `fields_numeric`, `fields_textual`, `fields_temporal`, `fields_misc`, `fields_selection`, `fields_reference`, `fields_relational`, `fields_binary`, `fields_properties` | `orm/fields_*.py` | per-type parameters and conversions (`impl FieldDef`) |
| `method` | — (Rust only) | the calling convention: `Method`, `MethodFn`, `Ret`, `MethodCtx`, `Params`, `method!` |
| `records` | — (Rust only) | the `Records` type and its basic operations |
| `addon` | `odoo/modules/module.py` (metadata part) | `AddonDef`, `Manifest` (`§10`) |

## 3. The registry side

```rust
/// A record id: an integer in the database, or the identity of a record that does
/// not exist yet (the Python class NewId).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Id { Db(i64), New(NewId) }

/// One composed model: what the Python metaclass produces for a model name.
pub struct ModelClass {
    pub name: String,                       // _name
    pub meta: ModelMeta,                    // description, order, rec_name, ... (§4)
    pub modules: Vec<String>,               // modules that define or extend it, load order
    pub fields: IndexMap<String, FieldDef>, // in registry order
    pub methods: IndexMap<String, Arc<MethodChain>>, // name -> implementations
    pub inherits: IndexMap<String, String>, // comodel -> field (delegation, _inherits)
    pub onchange_methods: IndexMap<String, Vec<MethodName>>,   // field -> methods
    pub constraint_methods: IndexMap<String, Vec<MethodName>>, // field -> methods
    pub ondelete_methods: IndexMap<String, (String, MethodName)>,
    pub parent_name: Option<String>,        // _parent_store
}

/// The implementations of one method, most-derived first; the last one is the
/// BaseModel implementation. This is Python's MRO for one method name.
pub struct MethodChain(pub Arc<[Arc<Method>]>);

pub struct Registry {
    pub db_name: String,
    pub modules: Vec<String>,                        // installed, in dependency order
    pub models: IndexMap<String, Arc<ModelClass>>,   // by _name
    // + cache invalidation sequences, trigger trees, ormcache (§9)
}
```

`Registry` is a `Mapping`: `registry.models["res.partner"]`. It is shared by every
`Environment` of a request; it is never mutated after `Registry::new` finishes
except through the sequence counters used for cross-worker invalidation.

## 4. What an addon implements: `ModelDef`

Each Python model class becomes one zero-sized struct. The struct carries no data:
`ModelDef` only *describes* the class; the registry composes the descriptions.

```rust
pub struct ModelMeta {
    pub name: Option<String>,            // _name; None => pure extension (_inherit without _name)
    pub inherit: Vec<String>,            // _inherit
    pub inherits: Vec<(String, String)>, // _inherits: (comodel, field)
    pub parent_store: Option<String>,    // _parent_store
    pub description: Option<String>,     // _description
    pub table: Option<String>,           // _table (auto: name with '.' -> '_')
    pub order: Option<String>,           // _order
    pub rec_name: Option<String>,        // _rec_name
    pub abstract_: bool,                 // models.AbstractModel
    pub transient: bool,                 // models.TransientModel
    pub log_access: bool,                // _log_access (default true)
    pub auto: bool,                      // _auto (default true)
    pub sql_constraints: Vec<SqlConstraint>,  // (name, definition, message)
}

pub trait ModelDef: Send + Sync + 'static {
    fn module(&self) -> &'static str;         // addon name, for error messages
    fn meta(&self) -> ModelMeta;
    fn fields(&self) -> Vec<FieldDef> { vec![] }
    fn methods(&self) -> Vec<Method> { vec![] }
}
```

Rules, mirroring `model_classes.py`:

- A `ModelDef` with `meta.name == Some(x)` *defines* the model `x`; several may do so
  only if they also list `x` in `inherit` (the Python `_name = _inherit = 'x'` case).
- A `ModelDef` with `meta.name == None` extends the models in `meta.inherit`, which
  must be defined by a module it depends on (`_check_model_extension`).
- Field order: BaseModel fields (`id`, `display_name`, ...), then each class's fields
  in module load order; a redefinition of a field name in a later class *updates*
  the earlier `FieldDef` parameter by parameter (`_add_inherited_fields`,
  `add_field`), never replaces it wholesale.
- `_inherits` is copied down to every extension (`_check_inherits`).

## 5. The calling convention

Every method — BaseModel's and an addon's — has the same Rust shape, because the
RPC layer, the field machinery and `super()` all call methods by name:

```rust
pub type BoxedMethod<'a> = Pin<Box<dyn Future<Output = OdooResult<Ret>> + Send + 'a>>;
pub type MethodFn = for<'a> fn(&'a Records, &'a [Value], &'a Object, &'a mut MethodCtx) -> BoxedMethod<'a>;

pub struct Method { pub name: &'static str, pub func: MethodFn, pub flags: MethodFlags }

/// What a method returns. Python methods return anything; this covers the three
/// shapes they actually use. RPC serialises Records as a list of ids.
pub enum Ret { None, Value(Value), Records(Records) }   // From<Value>, From<Records>, From<()>, ...

/// Where we are in a method chain, so that super() knows what to call.
pub struct MethodCtx { /* chain, index, method name — opaque */ }

pub struct Params<'a> { /* positional + keyword arguments */ }
```

Methods are written with the `method!` macro, which wraps an `async fn` body in the
boxed form and nothing else:

```rust
use odoo_orm::prelude::*;

method! {
    /// Validate the order before posting.  (docstring, English)
    async fn action_post(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let force: bool = p.get("force", false)?;
        p.done()?;
        recs.ensure_one()?;
        if recs.get("state").await? != v!("draft") && !force {
            return Err(OdooError::user("Only draft orders can be posted."));
        }
        cx.call_super(recs, args, kwargs).await?;
        recs.set("posted", true).await?;
        Ok(Ret::None)
    }
}
```

Registration, with the decorator metadata:

```rust
impl ModelDef for SaleOrder {
    fn module(&self) -> &'static str { "sale" }
    fn meta(&self) -> ModelMeta { ModelMeta::new("sale.order").table("sale_order").order("date_order desc") }
    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2one("partner_id", "res.partner").string("Customer").required().ondelete("set null"),
            FieldDef::monetary("amount_total", "currency_id").string("Total").store().compute("_compute_amount"),
            FieldDef::one2many("order_line", "sale.order.line", "order_id").string("Order Lines")
                .copy().depends(&["order_line.price_subtotal"]).compute("_compute_amount"),
        ]
    }
    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("action_post", action_post).readonly(),            // @api.readonly
            Method::new("_compute_amount", compute_amount).depends(&["order_line", "order_line.price_subtotal"]),
            Method::new("_check_qty", check_qty).constrains(&["qty"]),     // @api.constrains
            Method::new("_onchange_partner_id", onchange_partner).onchange(&["partner_id"]),
            Method::new("action_archive", action_archive).readonly(),
        ]
    }
}
```

`MethodFlags` (ported from `decorators.py`) and what the framework does with it:

| builder | Python decorator | effect |
|---|---|---|
| `.model()` | `@api.model` | callable on an empty recordset (`self.id` is `None`) |
| `.create_multi()` | `@api.model_create_multi` | `create()` accepts a list of dicts |
| `.readonly()` | `@api.readonly` | the cursor is readonly for the call |
| `.private()` | `@api.private` | not callable through RPC |
| `.onchange(&[fields])` | `@api.onchange` | run by `onchange()` when one of `fields` is in the spec |
| `.constrains(&[fields])` | `@api.constrains` | run by `_validate_fields()` after create/write of those fields |
| `.ondelete(field, "restrict")` | `@api.ondelete` | run when `field`'s comodel record is deleted |
| `.autovacuum()` | `@api.autovacuum` | run by the vacuum job |
| `.depends_context(&[..])` | `@api.depends_context` | its results are cached per context key |
| `.ormcache(skiparg, &keys)` | `cls.ormcache` | result cached in the registry across requests |
| `.returns("model")` / `.returns(None)` | `@api.returns` | return type advertised to RPC |

Dispatch, in one paragraph: `recs.call(name, args, kwargs)` looks up
`class.methods[name]`, takes `MethodChain`, and runs `chain[0]` with a `MethodCtx`
positioned at index 0; `cx.call_super` runs `chain[index + 1]` with the same
arguments. If a flag demands it (readonly, ormcache, private-called-from-RPC) the
dispatcher wraps the call. A method that does not exist raises
`OdooError::internal("... has no method ...")`, like Python's `AttributeError`.

`Params` binds like Python: `p.get::<T: FromValue>("name", default)` takes the value
by keyword, else the next positional argument; `p.opt("name") -> Option<T>` has no
default; `p.remaining()` yields what is left (for `*args` / `**kwargs`);
`p.done()` raises a `TypeError`-like `OdooError` when unexpected arguments remain.

## 6. The recordset side

```rust
#[derive(Clone)]
pub struct Records {
    env: Environment,
    class: Arc<ModelClass>,
    ids: Arc<[Id]>,          // Arc<[Id]>: cloning a recordset never copies the ids
}
```

Equality is Python's: same env (same transaction, uid, su, context), same model,
same ids in the same order. The operators `+ - & |` become `concat`, `sub`,
`intersect`, `union`; ordering (`__lt__` ...) compares ids, as in Python.

Every method of `BaseModel` is ported, in `models/` submodules, in the `method!`
form and registered in the base chain — because in Python every addon may override
any of them (`create`, `write`, `_search`, `name_search`, `get_view`, ...). On top of
that, `impl Records` offers thin typed wrappers for the ones Rust code calls
constantly; a wrapper is a `call` plus a conversion of `Ret`:

```rust
impl Records {
    pub fn env(&self) -> &Environment;
    pub fn model_name(&self) -> &str;
    pub fn ids(&self) -> &[Id];
    pub fn int_ids(&self) -> OdooResult<Vec<i64>>;      // NewId => MissingError, like int(NewId)
    pub fn id(&self) -> OdooResult<Id>;                 // ensure_one
    pub fn len(&self) -> usize;  pub fn is_empty(&self) -> bool;
    pub fn ensure_one(&self) -> OdooResult<()>;
    pub fn iter(&self) -> impl Iterator<Item = Records> + '_;   // `for rec in recs`
    pub fn browse(&self, ids: impl IntoIds) -> Records;        // self.browse(ids)
    pub fn model(&self, name: &str) -> Records;                // self.env[name]
    pub fn with_env(&self, env: Environment) -> Records;
    pub fn with_context(&self, ctx: impl IntoContext) -> Records;   // clears/replaces/adds keys like Python
    pub fn sudo(&self, flag: bool) -> Records;
    pub fn new(&self, values: Object) -> Records;              // self.new(vals)

    pub async fn call(&self, method: &str, args: &[Value], kwargs: &Object) -> OdooResult<Ret>;

    pub async fn get(&self, field: &str) -> OdooResult<Value>;          // rec.field
    pub async fn recs(&self, field: &str) -> OdooResult<Records>;       // rec.relational_field
    pub async fn set(&self, field: &str, value: impl Into<Value>) -> OdooResult<()>;
    pub async fn create(&self, vals: Vec<Object>) -> OdooResult<Records>;
    pub async fn write(&self, vals: Object) -> OdooResult<()>;
    pub async fn unlink(&self) -> OdooResult<()>;
    pub async fn read(&self, fields: &[&str], load: Option<&str>) -> OdooResult<Vec<Object>>;
    pub async fn search(&self, domain: &Domain, offset: i64, limit: Option<i64>, order: &str) -> OdooResult<Records>;
    pub async fn search_count(&self, domain: &Domain) -> OdooResult<i64>;
    pub async fn exists(&self) -> OdooResult<Records>;
    pub async fn mapped(&self, field: &str) -> OdooResult<Vec<Value>>;        // mapped(lambda r: r.f) / name
    pub async fn mapped_recs(&self, field: &str) -> OdooResult<Records>;
    pub async fn filtered(&self, pred: impl Fn(Records) -> BoxedPredicate<'_>) -> OdooResult<Records>;
    pub async fn filtered_domain(&self, domain: &Domain) -> OdooResult<Records>;
    pub async fn sorted(&self, key: Option<&str>, reverse: bool) -> OdooResult<Records>;
    pub async fn flush(&self, fields: Option<&[&str]>) -> OdooResult<()>;
    pub async fn invalidate_recordset(&self, fields: Option<&[&str]>);
    pub async fn check_access(&self, operation: &str) -> OdooResult<()>;   // 'read' | 'write' | 'unlink' | 'create'
}
```

`get` on a non-singleton recordset is an error, like Python; use `mapped`.
`get` of a relational field returns ids (`Int` or a list of `Int`); use `recs` to
navigate. Values written with `set` are dirty until `flush`, exactly as `rec.f = v`.

`models_*.rs`, cut along the Python file (line numbers of `orm/models.py`):

| module | ports | lines |
|---|---|---|
| `models` | class attributes, `_valid_field_parameter`, the `Model` / `AbstractModel` distinction, `__init__` | 363-520, 5358-5367, 6577-6590 |
| `models_import_export` | `fix_import_export_id_paths`, `to_record_ids`, `_export_rows`, `export_data`, `load`, `_extract_records`, `_convert_records` | 118-159, 711-1297 |
| `models_defaults` | `default_get`, `_add_missing_default_values`, `_rec_name_fallback` | 1317-1412, 1625-1674 |
| `models_search` | `search`, `search_count`, `search_fetch`, `search_read`, `_search`, `_as_query`, `_order_to_sql`, `_order_field_to_sql`, `_check_qorder`, `_field_to_sql`, `exists`, `lock_for_update`, `try_lock_for_update`, `name_search`, `_search_display_name` | 1416-1497, 1521-1622, 2380-2393, 4734-4953, 5048-5125, 5243-5282 |
| `models_display_name` | `_compute_display_name`, `name_create` | 1504-1589 |
| `models_read_group` | `parse_read_group_spec`, `read_group`, `_read_group*`, `_read_grouping_sets` | 118-129, 1677-2377 |
| `models_schema` | `_auto_init`, `init`, `_init_column`, `_table_has_rows`, `_check_removed_columns`, `_add_sql_constraints`, `_sql_error_to_message*`, `_table_sql`, `get_property_definition`, `_parent_store_compute`, `_check_parent_path` | 531-549, 2396-2645 |
| `models_fields_access` | `fields_get`, `has_field_access`, `_has_field_access`, `check_field_access`, `_check_field_access` | 2677-2795 |
| `models_translations` | `update_field_translations`, `_update_field_translations`, `get_field_translations`, `_get_stored_translations`, `_get_base_lang` | 2821-3014 |
| `models_read` | `read`, `_read_format`, `_fetch_field`, `fetch`, `_determine_fields_to_fetch`, `_fetch_query`, `get_metadata`, `get_base_url` | 2798-2819, 3016-3339 |
| `models_access` | `check_access`, `has_access`, `_filtered_access`, `__check_access_fill_cache`, `_check_access`, `_access_domain`, `_make_access_error_message`, `get_public_method` | 199-225, 3445-3658 |
| `models_write` | `unlink`, `write`, `_write`, `_write_multi`, `update` | 3660-4087, 5830-5833 |
| `models_create` | `create`, `_prepare_create_values`, `_add_precomputed_values`, `_create`, `_compute_field_value`, `_parent_store_*`, `_clean_properties`, `_load_records_*` | 4090-4732 |
| `models_copy` | `copy_data`, `copy` | 4965-5045 |
| `models_misc` | `_get_external_ids`, `get_external_id`, `__ensure_xml_id`, `is_transient`, `action_archive`, `action_unarchive`, `_register_hook`, `_unregister_hook`, `_get_redirect_suggested_company`, `_can_return_content`, `_constraint_methods`, `_ondelete_methods`, `_onchange_methods`, `_validate_fields` | 552-709, 1299-1314, 5190-5239, 5284-5342 |
| `models_recordset` | `browse`, ids, env properties, `ensure_one`, `with_*`, `_update_cache`, `_convert_to_record`, `_convert_to_write`, `mapped`, `filtered`, `grouped`, `filtered_domain`, `sorted`, `_sorted_order_to_function`, `flush_model`, `flush_recordset`, `_flush`, `new`, `_origin`, operators, `concat`, `union`, `RecordCache`, `invalidate_model`, `invalidate_recordset`, `_invalidate_cache` | 5370-5594, 5596-6275 |
| `models_recompute` | `modified`, `_modified`, `_modified_triggers`, `_recompute_*` | 6278-6488 |
| `models_onchange` | `_has_onchange`, `_apply_onchange_methods`, `onchange`, `_get_placeholder_filename` | 6494-6532 |
| `models_company` | `_check_company`, `_check_company_domain`, `check_company_domain_parent_of`, `check_companies_domain_parent_of` | 162-196, 3341-3441 |

(The line numbers are those of the Python file; a ported function keeps the name,
the argument order and the docstring of its Python original.)

## 7. Environment, transaction, cache (ported from `environments.py`)

```rust
#[derive(Clone)]
pub struct Environment(Arc<EnvironmentInner>);   // cheap to clone; identity is the Arc

impl Environment {
    pub fn new(cr: Cursor, uid: i64, context: Object, su: bool, registry: Arc<Registry>) -> OdooResult<Environment>;
    pub fn uid(&self) -> i64;  pub fn su(&self) -> bool;  pub fn context(&self) -> &Object;
    pub fn cr(&self) -> &Cursor;  pub fn transaction(&self) -> &Transaction;
    pub fn registry(&self) -> &Arc<Registry>;  pub fn cache(&self) -> &Cache;
    pub fn lang(&self) -> Option<&str>;  pub fn tz(&self) -> Option<&str>;
    pub fn user(&self) -> Records;  pub fn company(&self) -> Records;  pub fn companies(&self) -> Records;
    pub fn model(&self, name: &str) -> Records;                 // env[name]
    pub fn ref(&self, xmlid: &str) -> OdooResult<Records>;       // env.ref()
    pub async fn flush(&self) -> OdooResult<()>;  pub async fn flush_all(&self) -> OdooResult<()>;
    pub fn invalidate_all(&self);
    // to_compute bookkeeping: fields_to_compute, records_to_compute, add_to_compute, ...
    pub async fn execute_query(&self, query: &SQL) -> OdooResult<Vec<Object>>;  // execute_query_dict
}

#[derive(Clone)]
pub struct Transaction(Arc<TransactionInner>);
impl Transaction {
    pub fn new(cr: Cursor) -> Transaction;                 // installs itself as the cursor's hooks
    pub fn envs(&self) -> Vec<Environment>;
    pub fn lookup_env(&self, uid: i64, su: bool, context: &Object) -> Environment;
    pub async fn flush(&self) -> OdooResult<()>;           // flush all envs
    pub async fn commit(&self) -> OdooResult<()>;          // precommit -> flush -> cr.commit -> postcommit
    pub async fn rollback(&self) -> OdooResult<()>;
    pub async fn savepoint<F, Fut, T>(&self, body: F) -> OdooResult<T>;
    pub async fn clear(&self);  pub async fn reset(&self);
    pub fn invalidate_field_data(&self, model: &str, fields: &[&str]);
    // signaling against the registry (invalidation sequences) as in the Python file
}
```

`Cache` is the per-transaction field cache of the Python file: a `CacheLayer`
stack over a map from `(field, id)` to `Value`, with `contains`, `get`, `set`,
`update`, `remove`, `get_values`, `get_fields`, `get_records`, `get_missing_ids`,
`invalidate`, `clear`, `check`. `Transaction::savepoint` pushes and pops a layer
(the Python file uses `cursor.savepoint(flush=True)` and
`save_state` / `merge_state` / `restore_state`, which the port's `CursorHooks`
already provide in `odoo::sql_db`). The registry-level `ormcache` (`cache.py`) is a
separate structure owned by `Registry`, keyed as in Python (`skiparg`, context keys).

## 8. Fields (ported from `orm/fields*.py`)

A field is data plus conversion functions; there is no subclassing:

```rust
pub struct FieldDef {
    pub name: String,                 // attribute name on the model
    pub ty: FieldType,
    pub string: Option<String>,       // None => capitalize(name), like Python
    pub help: Option<String>,
    pub compute: Option<MethodSpec>,  // '_compute_x' or a closure; store() decides whether stored
    pub inverse: Option<MethodSpec>, pub search: Option<MethodSpec>,
    pub related: Option<String>,      // dotted path
    pub default: Option<MethodSpec>,
    pub store: Option<bool>, pub readonly: Option<bool>, pub required: Option<bool>,
    pub copy: Option<bool>, pub index: Option<IndexSpec>, pub group_operator: Option<String>,
    pub sortable: Option<bool>, pub exportable: Option<bool>, pub prefetch: Option<bool>,
    pub precompute: Option<bool>, pub recursive: Option<bool>, pub lazy: Option<bool>,
    pub validate: Option<bool>, pub aggregator: Option<String>, pub company_dependent: bool,
    pub groups: Option<GroupsSpec>,   // 'base.group_user' or a set expression / method
    pub depends_context: Vec<String>, pub deprecated: bool, pub manual: bool,
    pub args: FieldArgs,              // type-specific parameters (FieldArgs::Many2one { comodel, ondelete, domain, context, check_company })
}

pub enum FieldType { Id, Json, Boolean, Integer, Float, Monetary, Char, Text, Html, Selection, Date, Datetime,
                     Many2one, Many2many, One2many, Many2oneReference, Reference, Properties, Binary, Image }

impl FieldDef {
    // builders: FieldDef::char("name"), ::integer("qty"), ::many2one("partner_id", "res.partner"), ...
    // the Python Field API, by type:
    pub fn column_type(&self) -> Option<ColumnType>;          // None => no column
    pub fn convert_to_column(&self, value: &Value, recs: &Records) -> OdooResult<Value>;
    pub async fn convert_to_cache(&self, value: &Value, recs: &Records, validate: bool) -> OdooResult<Value>;
    pub async fn convert_to_record(&self, value: &Value, recs: &Records) -> OdooResult<Value>;
    pub fn convert_to_write(&self, value: &Value) -> OdooResult<Value>;
    pub async fn convert_to_read(&self, value: &Value, recs: &Records, use_name_get: bool) -> OdooResult<Value>;
    pub fn convert_to_export(&self, value: &Value, recs: &Records) -> OdooResult<Value>;
    pub async fn convert_to_onchange(&self, value: &Value, recs: &Records, names: &Object) -> OdooResult<Value>;
    pub fn update_db(&self, model: &Records, columns: Object) -> OdooResult<bool>;   // schema, with models/schema.rs
}
```

`MethodSpec` is `Name(&'static str)` or a boxed closure — the equivalent of
`compute='_compute_x'` and `compute=lambda self: ...`. Relational fields' `domain`
and `context` are expressions evaluated with `safe_eval` against the record, as in
Python (`fields_relational.py`: `get_domain_list`, `get_context_list`).
`fields_properties.rs` (`Properties`, `PropertiesDefinition`) and
`fields_binary.rs` (`Binary`, `Image` with the attachment machinery) are ported in
full; their `ir.attachment` / `ir.model.fields` calls go through
`recs.model("ir.attachment")`, so they need the `base` addon at run time.

## 9. Recomputation, triggers, flush

`Registry::get_field_trigger_tree`, `field_computed`, `field_inverses`,
`TriggerTree` and `Records::modified` / `_modified_triggers` / `_recompute_*` /
`_flush` keep the Python design: `modified()` marks dependent computed fields on
the affected records via the trigger tree; `_recompute_field` runs the compute
methods; `_flush` writes dirty columns to SQL through `_write_multi`. Only the
signatures become async (`§6`).

## 10. Addons and loading

```rust
pub struct Manifest {          // the keys of __manifest__.py this port uses (Default: empty)
    pub name: String, pub version: String, pub depends: Vec<String>, pub data: Vec<String>,
    pub demo: Vec<String>, pub license: Option<String>, pub application: bool,
    pub installable: bool, pub auto_install: bool, pub auto_install_requires: Vec<String>,
    pub category: Option<String>,
    pub extra: Object,          // every other key of __manifest__.py, as written there
}

pub type AddonHook = for<'a> fn(&'a Records) -> BoxedMethod<'a>;   // hook(env)

pub struct AddonHooks { pub pre_init: Option<AddonHook>, pub post_init: Option<AddonHook>, pub uninstall: Option<AddonHook> }

pub struct AddonDef {
    pub name: &'static str,
    pub manifest: Manifest,
    pub models: fn() -> Vec<Arc<dyn ModelDef>>,   // every model class of the addon
    pub hooks: AddonHooks,                        // the hooks its manifest names
}
```

An addon is a crate `crates/addons/<name>` (`odoo_addon_<name>`) that exports
`pub fn addon() -> AddonDef`. Its *controllers* are not part of `AddonDef`
(`odoo-http` sits above `odoo-orm` and cannot be named here): an addon with
controllers exports `pub fn routes() -> Vec<odoo_http::Route>` next to it
(docs/HTTP_DESIGN.md §3). The crates and the aggregator `crates/odoo-addons`
(`all() -> Vec<AddonDef>`, `routes() -> Vec<Route>`) are generated by
`porting/scripts/scaffold_addons.py` from the `__manifest__.py` files and are
never edited by hand except to add dependencies below the marker and to replace
the `models` closure (or add `routes()`) once a model or controller is ported.

`Registry::new(cr, db_name, update_module)` must not depend on `odoo-modules`
(the module loader needs the `ir.module.module` model of the `base` addon, which
needs the registry — a cycle in Python, impossible between crates). The cycle is
cut with a hook: `odoo_orm::addon::set_module_loader(Arc<dyn ModuleLoader>)` is
called once at server start; `Registry::new` and `ir.module.module`'s install /
upgrade buttons call the hook. Nothing else in the ORM may depend on a crate above
it.

## 11. Porting a model: the idioms

| Python | Rust |
|---|---|
| `for rec in self:` | `for rec in recs.iter() {` |
| `rec.partner_id.name` | `rec.recs("partner_id").await?.get("name").await?` |
| `rec.qty * rec.price` (Float fields) | `rec.get("qty").await?.to_f64()? * rec.get("price").await?.to_f64()?` |
| `rec.name = 'x'` | `rec.set("name", "x").await?;` |
| `rec.line_ids = [(5, 0, 0), (0, 0, vals)]` | `rec.set("line_ids", vals!([ [5, 0, 0], [0, 0, vals![...]] ])).await?;` |
| `line.order_id = order` | `line.set("order_id", order.ids()[0].clone()).await?;` (ids, or new ids) |
| `self.env.ref('base.main_company')` | `recs.env().ref("base.main_company").await?` |
| `self.env.user.company_id` | `recs.env().user().recs("company_id").await?` |
| `self.env.context.get('default_x')` | `recs.env().context().opt("default_x")` |
| `self.search([...], limit=1)` | `recs.search(&domain, 0, Some(1), "").await?` |
| `self.search_count(domain)` | `recs.search_count(&domain).await?` |
| `self.filtered(lambda r: r.state == 'draft')` | `recs.filtered(\|r\| Box::pin(async move { Ok(r.get("state").await? == v!("draft")) })).await?` |
| `self.mapped('partner_id')` | `recs.mapped_recs("partner_id").await?` |
| `self.env['mail.thread'].message_post(...)` | `recs.model("mail.thread").call("message_post", &[], &kwargs).await?` |
| `raise UserError(_("..."))` | `return Err(OdooError::user("..."))` (English text, no `_()`) |
| `fields.Date.today()` / `fields.Date.context_today(rec)` | `odoo_orm::fields_temporal::date_today()` / `date_context_today(&rec)` (`fields_temporal.rs`, unit orm-fields-1) |
| `_logger.info(...)` | `log::info!(target: "odoo.models.res_partner", ...)` |
| `super().method()` | `cx.call_super(recs, args, kwargs).await?` |
| `@api.depends('a.b')` | `Method::new(name, f).depends(&["a.b"])` |
| `compute='_compute_x', compute_sudo=False, compute_sql='_compute_sql_x'` | `FieldDef::char("x").compute("_compute_x").compute_sudo(false).compute_sql("_compute_sql_x")` (or a closure `ComputeSqlSpec::Closure`). The SQL method binds its table with `let mut p = Params::new(args, kwargs); let table = TableSQL::from_token(&p.get::<Value>("table", Value::Null)?)?; p.done()?;`, joins with `table.join_field("company_id").await?` / `table.get_path_sql("company_id.currency_id").await?`, and returns the SQL text or `[sql, params]` (`SQL::sql_tuple()`) |
| `group_expand=True` / `group_expand='_expand_x'` | `FieldDef::selection(..).group_expand(true)` / `.group_expand("_expand_x")` (the method receives the group ids and the legacy domain; `determine_group_expand` runs it) |
| `tracking=True` (mail) | `.tracking(true)` (default sequence) / `.tracking(3)` (the sequence) |
| `safe_eval(report.print_report_name, {'object': self})` | `odoo_orm::record_snapshot::eval_with_records(expr, &[("object", recs.clone())], extra).await?` (the attributes the expression reads are resolved beforehand) |
| `_rec_names_search = [...]`, `_explanation = '..'`, `_fold_name = '..'`, `models.Index(...)` | `ModelMeta::new(name).rec_names_search(&["x"]).explanation("..").fold_name("..").index(TableObject::index("name", "(col)"))` |
| `self._has_cycle('parent_id')` | `recs._has_cycle(Some("parent_id")).await?` |
| `return [('id', 'in', query)]` (a search method) / `return query` (`_search`) | the `Query` is not a `Value`: return it as a token — `Ok(Ret::Value(v!([["id", "in", query.to_token()]])))` / `Ok(Ret::Value(query.to_token()))`; the caller takes it back with `Query::from_token(&value)` (`Domain::new_internal` reads the token of a legacy leaf by itself, `iter_legacy` writes it back; the registered base `_search` returns the token too, and the high-level `search`/`search_fetch`/`search_count` go through a model's `_search` override when the class has one) |
| `'alias' in query._joins` | `query.has_join("alias")` (`join_kind` errors on an unknown alias) |
| `field.get_company_dependent_fallback(records)` / the company-dependent `to_sql` | `field.get_company_dependent_fallback(&recs).await?` (the `ir.default` model default of the current company, record format); `field_to_sql` produces the `COALESCE(col->(company), to_jsonb(fallback))` of fields.py:1378 itself — the `sql_company_id` context branch (an `SQL` object in the context) is still `todo!()` |
| `reg._login_failures` (`res.users._assert_can_auth`) | `recs.env().registry().login_failures(source)` / `record_login_failure(source)` / `clear_login_failures(source)` |
| `fields.X(..., allow_sudo_search=True)` (a parameter only `ir.attachment` and `mail.message` accept) | `FieldDef::allow_sudo_search()` (a builder flag, truthy across `_inherit` redefinitions); read by `odoo_addon_base::models::ir_attachment::allow_sudo_search(&class, field_expr_or_order)` (ir_attachment.py:69: magic columns pass, an unflagged field answers `false`, an unknown one is the `KeyError` of `model._fields[name]`) and `condition_values(&recs, field, &domain).await?` (the values of its `in` conditions) |
| `_clear_cache_name = 'default'`, `_clear_cache_on_fields = ('name',)` (class attributes, models.py:486) | `ModelMeta::new(name).clear_cache_name("default").clear_cache_on_fields(&["name"])` — merged like the other class attributes (the most derived definition that sets one wins); `create()` / `write()` / `unlink()` then call `transaction.invalidate_ormcache(name)` as in Python (without `_clear_cache_on_fields` every write invalidates; `''` invalidates nothing); a `cached.model` subclass keeps `'stable'` from its registered spec |
| `error = UnlinkBlockedError(message); error.context = {...}; raise error` | `return Err(OdooError::unlink_blocked(message, context))` — a `UserError` variant whose `context()` (`getattr(exc, 'context', {})`) `serialize_exception` sends to the client |
| running an async call from a sync (non-`Send`) document walk | `odoo_orm::registry::block_on(future)?` |
| a method returning an object that is no `Value` (an `odoo_http::Stream` / `Response`, an asset bundle, …) | an object token: `Ok(Ret::Value(odoo::tokens::to_token(object)))` (or `to_token_shared(Arc<dyn Any + Send + Sync>)`), taken back by the caller with `odoo::tokens::from_token::<T>(&value)` (`None` when it is no token, was swept, or is of another type); `is_token`, `token_number`, `release_token`; unused tokens are swept once 256 are live (the 32 most recent stay) — the generic twin of the `Query` token |
| an `SQL` object in a domain leaf (`[('res_id', 'in', subselect(SQL('company_id')))]`) | an SQL token: `odoo_orm::domains::sql_token::to_token(sql)` in the legacy leaf; `Domain` parses it back as a `CondValue::Sql` (`Domain::leaf`) and `iter_legacy` writes it as a token again |
| `get_lang(env, lang_code)` / `formatLang(env, value, digits, grouping, dp, currency_obj, rounding_method, rounding_unit)` / `format_date(env, value, lang_code, date_format)` / `format_datetime(env, value, tz, dt_format, lang_code)` / `format_time(..)` / `parse_date(env, value, lang_code)` | `odoo_orm::lang::get_lang(recs, lang_code).await?` (a `LangInfo`, resolved from the registry's `res.lang`) / `odoo_orm::lang::format_lang(recs, &value, 2, true, Some("dp"), Some(&currency), RoundingMethod::HalfEven, "decimals").await?` (`dp` through `decimal.precision.precision_get`, the currency record's symbol / position / decimal_places) / `odoo_orm::lang::format_date(recs, &value, lang_code, date_format).await?` / `format_datetime(recs, &value, tz, dt_format, lang_code)` (`tz` falls back on `res.users.tz`) / `format_time(..)` / `parse_date(recs, value, lang_code).await?` |
| `self.env['ir.model.data']._update(...)` | `recs.model("ir.model.data").call("_update", &args, &kwargs).await?` |

When a Python method has no natural `Ret` (a compute method returning `None`),
return `Ok(Ret::None)`. When it returns a recordset, `Ok(Ret::Records(recs))` or
`Ok(recs.into())`.

## 12. Units of work

The ORM is ported in this order; a unit is verified with `u.cmd <unit> check|test`
(`porting/scripts/make_unit_crates.ps1` lists them; the scratch crate of a unit
also compiles the units it builds on) until the crate compiles as a whole:

1. `orm-domain` — `identifiers`, `types`, `utils`, `commands`, `domains`, `query`. Needs `odoo-tools`.
2. `orm-core` — `decorators`, `method` (`Method`, `MethodFn`, `Ret`, `MethodCtx`,
   `Params`, `method!`), `records` (the `Records` type, `Id`, equality, operators),
   `model_class` (`ModelClass`, `MethodChain`), `registry` (the `Registry` type),
   `environments` (`Environment`, `Transaction`, `Cache`, `CacheLayer`), `cache`
   (`ormcache`), `table_objects`, `fields` (`FieldDef`, `FieldType`, builders, the
   common parameters), `addon` (`AddonDef`, `Manifest`, `set_module_loader`).
   Everything else compiles against this.
3. `orm-fields-1` — `fields_numeric`, `fields_textual`, `fields_temporal`,
   `fields_misc`, `fields_selection`, `fields_reference`.
4. `orm-fields-2` — `fields_relational`, `fields_binary`, `fields_properties`.
5. `orm-records` — `models`, `models_recordset`, `models_recompute`, `models_misc`.
6. `orm-crud` — `models_write`, `models_create`, `models_copy`, `models_schema`.
7. `orm-read` — `models_read`, `models_defaults`, `models_display_name`,
   `models_translations`, `models_fields_access`.
8. `orm-search` — `models_search`, `models_read_group`, `models_company`.
9. `orm-access` — `models_access`, `models_onchange`, `models_import_export`.
10. `orm-registry` — `model_classes`, `registry_setup`, `registry_init`,
    `models_transient`, `models_cached`.

A unit that needs a function of a later unit leaves `todo!("TODO(port): ...")`
at the call site (AGENTS.md rule 5) and lists it for the integrator.

## 13. Porting an addon model file

An addon crate (`crates/addons/<name>`) has, per porting unit, one file under
`src/models/` (or `src/controllers/`, §3 of `docs/HTTP_DESIGN.md`), listed by
`src/models.rs` (`all()` concatenates the `defs()` of every unit file). A unit
file is compiled on its own in the unit crate, so it must not use `super::` or
`crate::` paths to other unit files: cross-unit calls go through `recs.call(..)`
(dynamic, as RPC does) or stay `todo!("... (unit <other unit>)")`.

```rust
//! Port of `odoo/addons/base/models/decimal_precision.py` (unit base-ir-model-data).

use std::sync::Arc;

use odoo_orm::addon::{ModelDef, ModelMeta};
use odoo_orm::fields::FieldDef;
use odoo_orm::method::Method;
use odoo_orm::model_class::SqlConstraint;
use odoo_orm::prelude::*;

/// `decimal.precision` (a `models.Model`): one struct per Python class.
pub struct DecimalPrecision;

impl ModelDef for DecimalPrecision {
    fn module(&self) -> &'static str { "base" }
    fn meta(&self) -> ModelMeta {
        ModelMeta::new("decimal.precision")                       // _name
            .description("Decimal Precision")                      // _description
            .sql_constraint(SqlConstraint::new(                    // models.Constraint
                "_name_uniq", "unique (name)",
                "Only one value can be defined for each given usage!"))
    }
    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").string("Usage").required(true),
            FieldDef::integer("digits").string("Digits").required(true).default(2),
        ]
    }
    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("precision_get", precision_get).model().ormcache("stable", &["application"]),
            Method::new("_onchange_digits_warning", onchange_digits_warning).onchange(&["digits"]),
        ]
    }
}

method! {
    /// `precision_get(self, application)` — the digits of an application.
    async fn precision_get(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let application: String = p.get("application", "")?;
        p.done()?;
        recs.call("flush_model", &[v!(["name", "digits"])], &Object::new()).await?;
        // self.env.cr.execute(...) — the cursor API is §7; keep the query as written
        let digits: i64 = 2; // todo!("TODO(port): decimal_precision.py:26 cursor query")
        Ok(Ret::Value(v!(digits)))
    }
}

/// The classes of this unit file, for `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(DecimalPrecision)]
}
```

The mapping rules, on top of §11:

| Python | Rust |
|---|---|
| `class Foo(models.Model): _name = 'x'` | `pub struct Foo;` + `impl ModelDef for Foo` with `ModelMeta::new("x")` |
| `class Foo(models.AbstractModel)` / `TransientModel` | `ModelMeta::new("x").abstract_()` / `.transient()` |
| `class Foo(models.Model): _inherit = 'x'` (no `_name`) | `ModelMeta::extending(&["x"])` (`name == None`) |
| `_name = _inherit = 'x'` (redefinition) | `ModelMeta { inherit: vec!["x".into()], ..ModelMeta::new("x") }` |
| `_inherit = ['x', 'y']` | `ModelMeta::extending(&["x", "y"])` |
| `_description`, `_order`, `_rec_name`, `_table` | `.description(..)`, `.order(..)`, `.rec_name(..)`, `.table(..)` |
| `models.Constraint(name, definition, message)` | `.sql_constraint(SqlConstraint::new(name, definition, message))` |
| `x = fields.Char('Label', required=True, default=2, compute='_compute_x', store=True)` | `FieldDef::char("x").string("Label").required(true).default(2).compute("_compute_x").store(true)` |
| `default=lambda self: ...` | `.default("_default_x")` with a `method!` named `_default_x` (a `@api.model` taking no args) |
| `@api.depends('a', 'b.c')` | `Method::new(name, f).depends(&["a", "b.c"])` |
| `@api.constrains('a')` / `@api.onchange('a')` | `.constrains(&["a"])` / `.onchange(&["a"])` |
| `@api.model`, `@api.model_create_multi`, `@api.readonly`, `@api.private`, `@api.ondelete(...)`, `@api.autovacuum`, `@api.depends_context(...)`, `@api.returns(...)` | `.model()`, `.create_multi()`, `.readonly()`, `.private()`, `.ondelete(..)`, `.autovacuum()`, `.depends_context(&[..])`, `.returns(..)` (§5) |
| `@api.ormcache('application', cache='stable')` | `.ormcache("stable", &["application"])` (cache name first) |
| `_sql_constraints = [(name, def, msg)]` | `.sql_constraint(SqlConstraint::new(..))` per entry |
| a field of a type the port has no builder for yet | leave the field out and list it in the status file ("Not ported") — never invent a type |
| `self.env['other.model'].do_something(..)` | `recs.model("other.model").call("do_something", &args, &kwargs).await?` |
| `_logger = logging.getLogger(__name__)` | `log::warn!(target: "odoo.addons.base.decimal_precision", ..)` where the Python logs |
| `_(msg)`, `self.env._(msg, args)` | the English text, no translation call (the port's translations are data) |
| `UserError`, `AccessError`, `ValidationError`, `MissingError` | `OdooError::user(..)`, `::access(..)`, `::validation(..)`, `::missing(..)` |

The `defs()` of a unit file lists its classes **in the order Python would
register them** (the file order), `_inherit` extensions included. Field
attributes Python computes at import time (`selection=[...]` built by a
function, `default=` from a module constant) are written as their result.

## 14. Deliberate differences from Python

- No metaclass, no `__getattr__`, no descriptors: field access is `get` / `set` /
  `recs`, and everything dynamic goes through `call` and `odoo::Value`.
- All field access is `async`, because the first read of a field may query the
  database (prefetch).
- Model code is *described* by `ModelDef` instead of being a class; this is what
  makes `_inherit`, `super()` and RPC-by-name possible without link-time tricks.
- `Records` cannot be stored inside a `Value`; a method that must return both a
  recordset and other data returns ids (`recs.int_ids()?`), as the RPC layer does.
- Python features with no equivalent (monkey-patching a registry class, modifying
  `type(self)` attributes at run time, `_inherit` by string at run time from
  `_add_manual_models`) are ported as data only where the registry supports it
  (manual fields and models from `ir.model`), and otherwise listed as Dropped.
