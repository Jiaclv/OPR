//! Port of the declarations of the composed model classes
//! (docs/ORM_DESIGN.md §3; Rust only — there is no Python file for them).
//!
//! Python builds, for each model name, a "registry class" with a metaclass:
//! fields become descriptors, `super()` walks an MRO built from module load
//! order, and class attributes (`_table`, `_order`, `_rec_name`, ...) have
//! default values filled by `model_classes.py::_init_model_class_attributes`.
//! The Rust port keeps those products in a plain struct, [`ModelClass`], whose
//! accessors implement the same default-value rules. The composition itself
//! (merging `ModelDef`s into a `ModelClass`) is unit orm-registry
//! (`model_classes.rs`).

use std::sync::Arc;

use indexmap::IndexMap;

use odoo::prelude::*;

use crate::fields::FieldDef;
use crate::method::Method;

/// The name of a method as registered on a model (`MethodName` of the
/// contract §3): the key into [`ModelClass::methods`] and the element of the
/// onchange/constraint field maps.
pub type MethodName = &'static str;

/// The implementations of one method, most-derived first; the last one is the
/// BaseModel implementation. This is Python's MRO for one method name
/// (`super()` walks it with [`crate::method::MethodCtx::call_super`]).
#[derive(Clone)]
pub struct MethodChain(pub Arc<[Arc<Method>]>);

impl MethodChain {
    /// Build a chain out of the method definitions, keeping the given order
    /// (the model's own methods first, the base ones last).
    pub fn from_methods(methods: impl IntoIterator<Item = Method>) -> MethodChain {
        MethodChain(methods.into_iter().map(|m| Arc::new(m)).collect())
    }

    /// The number of implementations in the chain.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Whether the chain is empty (Python: the method does not exist, and the
    /// dispatcher raises `AttributeError` for it).
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The implementation at ``index`` (0 = most derived).
    pub fn get(&self, index: usize) -> Option<&Arc<Method>> {
        self.0.get(index)
    }
}

/// One SQL constraint of a model: the Python `_sql_constraints` tuple
/// `(name, definition, message)`, also spelled `models.Constraint` in Odoo 20.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SqlConstraint {
    /// The name of the constraint (PostgreSQL constraint name).
    pub name: String,
    /// The SQL definition of the constraint (`CHECK (...)`...).
    pub definition: String,
    /// The error message shown to the user when the constraint is violated.
    pub message: String,
}

impl SqlConstraint {
    /// `(name, definition, message)`.
    pub fn new(name: impl Into<String>, definition: impl Into<String>, message: impl Into<String>) -> SqlConstraint {
        SqlConstraint { name: name.into(), definition: definition.into(), message: message.into() }
    }
}

/// The class-level attributes of a model: the `_name` / `_inherit` /
/// `_inherits` / ... declarations a `ModelDef` carries (contract §4).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModelMeta {
    /// `_name`; `None` means a pure extension (`_inherit` without `_name`).
    pub name: Option<String>,
    /// `_inherit`: the models this definition inherits (a single string in
    /// Python becomes a one-element list).
    pub inherit: Vec<String>,
    /// `_inherits`: composition-based inheritance, `(comodel, field)` pairs
    /// (`{'parent_model': 'm2o_field'}` in Python).
    pub inherits: Vec<(String, String)>,
    /// `_parent_store`: whether to compute the `parent_path` field and keep an
    /// indexed storage of the tree structure.
    ///
    /// Deviation from the contract §4, which types it `Option<String>`: the
    /// Python attribute `_parent_store` is a boolean; the *name* of the parent
    /// field is `_parent_name` (default `parent_id`, see
    /// [`ModelClass::parent_name`]).
    pub parent_store: bool,
    /// `_description`: the model's informal name; `None` means "not given",
    /// [`ModelClass::description`] falls back to the model name.
    pub description: Option<String>,
    /// `_table`: the SQL table name; `None` means "auto"
    /// ([`ModelClass::table`]: the model name with `'.' -> '_'`).
    pub table: Option<String>,
    /// `_order`: the default order field for search results; `None` means
    /// "auto" ([`ModelClass::order`]: `'id'`).
    pub order: Option<String>,
    /// `_rec_name`: the field to use for labeling records; `None` means
    /// "auto" ([`ModelClass::rec_name`]: `'name'` when the model has it).
    pub rec_name: Option<String>,
    /// `models.AbstractModel` (`_abstract`).
    pub abstract_: bool,
    /// `models.TransientModel` (`_transient`).
    pub transient: bool,
    /// `_log_access`: whether the `create_uid`/`create_date`/`write_uid`/
    /// `write_date` columns are maintained. Default `true`.
    pub log_access: bool,
    /// `_auto`: whether a database table should be created. Default `true`.
    pub auto: bool,
    /// `_allow_sudo_commands` (models.py:499, default `True`): whether the
    /// x2many fields may write the comodel as superuser. `None` means
    /// "unset" (the extension metas), the accessor applies the default.
    pub allow_sudo_commands: Option<bool>,
    /// `_check_company_auto` (models.py:493, default `False`): whether
    /// `write()` and `_create()` check the consistency of the company fields.
    /// `None` means "unset" (the extension metas), like
    /// [`ModelMeta::allow_sudo_commands`].
    pub check_company_auto: Option<bool>,
    /// `_rec_names_search` (models.py:469, default `()`): the fields to
    /// consider in `name_search`; empty means `_rec_name` only. `None` means
    /// "unset" (the extension metas).
    pub rec_names_search: Option<Vec<String>>,
    /// `_explanation` (models.py:430): the model's verbose explanation of the
    /// purpose it serves; `None` when unset.
    pub explanation: Option<String>,
    /// `_fold_name` (models.py:484, default `'fold'`): the field that
    /// determines folded groups in kanban views. `None` means "unset".
    pub fold_name: Option<String>,
    /// `_table_sql` (models.py:531): an explicit SQL table expression
    /// replacing the identifier of `_table` in the queries — e.g. the
    /// `SQL('(0)')` of the table-less `account.root`; `None` when unset.
    pub table_sql: Option<String>,
    /// `_clear_cache_name` (models.py:486, default `''`): the registry cache
    /// `create()` / `write()` / `unlink()` invalidate. `None` means "unset"
    /// (the extension metas and the plain models); a `CachedModel` subclass
    /// gets `'stable'` from its registered spec
    /// ([`crate::models_cached::CLEAR_CACHE_NAME`]).
    pub clear_cache_name: Option<String>,
    /// `_clear_cache_on_fields` (models.py:487): the fields of `write()` that
    /// trigger that invalidation. `None` means "unset"; `Some(None)` means all
    /// fields (the `BaseModel` default), `Some(Some(fields))` the listed ones.
    pub clear_cache_on_fields: Option<Option<Vec<String>>>,
    /// The SQL constraints (`_sql_constraints`, the old-style declarations).
    pub sql_constraints: Vec<SqlConstraint>,
    /// The `models.Index` / `models.UniqueIndex` objects declared on the class
    /// (table_objects.py:150, 221), in declaration order — `_setup` step 7
    /// collects them with the constraints into `_table_objects`.
    pub indexes: Vec<crate::table_objects::TableObject>,
}

impl ModelMeta {
    /// `ModelMeta::new("sale.order")`: the meta of a regular (non-abstract,
    /// non-transient) model defining ``name``, with the Python class-attribute
    /// defaults (`_log_access = True`, `_auto = True`, `_order = 'id'`, ...).
    pub fn new(name: impl Into<String>) -> ModelMeta {
        ModelMeta {
            name: Some(name.into()),
            inherit: Vec::new(),
            inherits: Vec::new(),
            parent_store: false,
            description: None,
            table: None,
            order: None,
            rec_name: None,
            abstract_: false,
            transient: false,
            log_access: true,
            auto: true,
            allow_sudo_commands: None,
            check_company_auto: Some(false),
            rec_names_search: Some(Vec::new()),
            explanation: None,
            fold_name: None,
            table_sql: None,
            clear_cache_name: None,
            clear_cache_on_fields: None,
            sql_constraints: Vec::new(),
            indexes: Vec::new(),
        }
    }

    /// The meta of a pure extension: `_inherit` without `_name`.
    pub fn extending(inherit: &[&str]) -> ModelMeta {
        let mut meta = ModelMeta::default();
        // An extension does not carry the defaults of a defining class; they
        // are all resolved on the composed class (contract §4: field order and
        // attributes come from the definition it extends).
        meta.inherit = inherit.iter().map(|s| s.to_string()).collect();
        meta
    }

    /// Set `_table`.
    pub fn table(mut self, table: impl Into<String>) -> ModelMeta {
        self.table = Some(table.into());
        self
    }

    /// Set `_order`.
    pub fn order(mut self, order: impl Into<String>) -> ModelMeta {
        self.order = Some(order.into());
        self
    }

    /// Set `_description`.
    pub fn description(mut self, description: impl Into<String>) -> ModelMeta {
        self.description = Some(description.into());
        self
    }

    /// Set `_rec_name`.
    pub fn rec_name(mut self, rec_name: impl Into<String>) -> ModelMeta {
        self.rec_name = Some(rec_name.into());
        self
    }

    /// Set `_inherits`, from `(comodel, field)` pairs.
    pub fn inherits(mut self, inherits: &[(&str, &str)]) -> ModelMeta {
        self.inherits = inherits.iter().map(|(c, f)| (c.to_string(), f.to_string())).collect();
        self
    }

    /// `_parent_store = True`.
    pub fn parent_store(mut self) -> ModelMeta {
        self.parent_store = true;
        self
    }

    /// `models.AbstractModel`.
    pub fn abstract_(mut self) -> ModelMeta {
        self.abstract_ = true;
        self
    }

    /// `models.TransientModel`.
    pub fn transient(mut self) -> ModelMeta {
        self.transient = true;
        self
    }

    /// Set `_log_access`.
    pub fn log_access(mut self, log_access: bool) -> ModelMeta {
        self.log_access = log_access;
        self
    }

    /// Set `_auto`.
    pub fn auto(mut self, auto: bool) -> ModelMeta {
        self.auto = auto;
        self
    }

    /// Set `_allow_sudo_commands`.
    pub fn allow_sudo_commands(mut self, allow: bool) -> ModelMeta {
        self.allow_sudo_commands = Some(allow);
        self
    }

    /// Set `_check_company_auto`.
    pub fn check_company_auto(mut self, check: bool) -> ModelMeta {
        self.check_company_auto = Some(check);
        self
    }

    /// Set `_clear_cache_name` (`'default'` on `mail.message.subtype`).
    pub fn clear_cache_name(mut self, cache_name: impl Into<String>) -> ModelMeta {
        self.clear_cache_name = Some(cache_name.into());
        self
    }

    /// Set `_clear_cache_on_fields` to the given fields: `write()` invalidates
    /// the cache of [`ModelMeta::clear_cache_name`] when one of them is written.
    pub fn clear_cache_on_fields(mut self, field_names: &[&str]) -> ModelMeta {
        self.clear_cache_on_fields = Some(Some(field_names.iter().map(|name| name.to_string()).collect()));
        self
    }

    /// Set `_rec_names_search`.
    pub fn rec_names_search(mut self, field_names: &[&str]) -> ModelMeta {
        self.rec_names_search = Some(field_names.iter().map(|name| name.to_string()).collect());
        self
    }

    /// Set `_explanation`.
    pub fn explanation(mut self, explanation: impl Into<String>) -> ModelMeta {
        self.explanation = Some(explanation.into());
        self
    }

    /// Set `_fold_name`.
    pub fn fold_name(mut self, fold_name: impl Into<String>) -> ModelMeta {
        self.fold_name = Some(fold_name.into());
        self
    }

    /// `_table_sql = SQL(...)`: the SQL table expression of the model,
    /// instead of the identifier of its table.
    pub fn table_sql(mut self, sql: impl Into<String>) -> ModelMeta {
        self.table_sql = Some(sql.into());
        self
    }

    /// Add one SQL constraint.
    pub fn sql_constraint(mut self, constraint: SqlConstraint) -> ModelMeta {
        self.sql_constraints.push(constraint);
        self
    }

    /// Declare one `models.Index` / `models.UniqueIndex` on the class
    /// (`TableObject::index`, `TableObject::unique_index`), as a class
    /// attribute like `_active_idx = models.Index(...)`.
    pub fn index(mut self, index: crate::table_objects::TableObject) -> ModelMeta {
        self.indexes.push(index);
        self
    }
}

/// One composed model: what the Python metaclass produces for a model name
/// (contract §3). The registry composes the [`crate::addon::ModelDef`]
/// descriptions into one of these per model name.
#[derive(Clone)]
pub struct ModelClass {
    /// `_name`.
    pub name: String,
    /// The class attributes (description, order, rec_name, ...).
    pub meta: ModelMeta,
    /// Modules that define or extend the model, in load order.
    pub modules: Vec<String>,
    /// The fields, in registry order.
    pub fields: IndexMap<String, FieldDef>,
    /// The methods, name -> implementations.
    pub methods: IndexMap<String, Arc<MethodChain>>,
    /// `_inherits`: delegation, comodel -> field.
    pub inherits: IndexMap<String, String>,
    /// `@api.onchange` methods, field -> methods (`_onchange_methods`).
    pub onchange_methods: IndexMap<String, Vec<MethodName>>,
    /// `@api.constrains` methods, field -> methods (`_constraint_methods`,
    /// keyed by their first field).
    pub constraint_methods: IndexMap<String, Vec<MethodName>>,
    /// `@api.ondelete` methods (`_ondelete_methods`), kept in the shape of the
    /// contract §3: field -> (model name the method is registered on, method).
    pub ondelete_methods: IndexMap<String, (String, MethodName)>,
    /// `_parent_name`: the many2one field used as parent field; `None` means
    /// the default (`parent_id`, see [`ModelClass::parent_name`]).
    pub parent_name: Option<String>,
}

impl ModelClass {
    /// An empty class for ``name`` with the given meta — what a registry
    /// starts from before composing definitions into it. The `_inherits`
    /// declarations of the meta seed the delegation map (Python:
    /// `_init_model_class_attributes` merges the `_inherits` of every
    /// defining class; a single-meta class keeps it as declared).
    pub fn new(name: impl Into<String>, meta: ModelMeta) -> ModelClass {
        let mut inherits = IndexMap::new();
        for (comodel, field) in &meta.inherits {
            inherits.insert(comodel.clone(), field.clone());
        }
        ModelClass {
            name: name.into(),
            meta,
            modules: Vec::new(),
            fields: IndexMap::new(),
            methods: IndexMap::new(),
            inherits,
            onchange_methods: IndexMap::new(),
            constraint_methods: IndexMap::new(),
            ondelete_methods: IndexMap::new(),
            parent_name: None,
        }
    }

    //
    // Accessors, with the default-value rules of `models.py` class attributes
    // and `model_classes.py::_init_model_class_attributes`.
    //

    /// `self._fields[name]`: the field with the given name, or `None`
    /// (Python `Mapping.get`).
    pub fn field(&self, name: &str) -> Option<&FieldDef> {
        self.fields.get(name)
    }

    /// `self._fields[name]`, with Python's `KeyError` for a missing field.
    pub fn get_field(&self, name: &str) -> OdooResult<&FieldDef> {
        self.field(name).ok_or_else(|| {
            OdooError::internal(format!("model {:?} has no field {:?}", self.name, name))
        })
    }

    /// `cls.method`: the method chain for ``name``, or `None` when the model
    /// has no such method (the dispatcher then raises, like Python's
    /// `AttributeError`).
    pub fn method_chain(&self, name: &str) -> Option<&Arc<MethodChain>> {
        self.methods.get(name)
    }

    /// `_inherits`: the delegation map (comodel -> field). Python copies it
    /// down to every extension (`_check_inherits`).
    pub fn inherits(&self) -> &IndexMap<String, String> {
        &self.inherits
    }

    /// `_table`: the SQL table name; when not declared, the model name with
    /// every `'.'` replaced by `'_'` (`_init_model_class_attributes`).
    pub fn table(&self) -> String {
        match &self.meta.table {
            Some(table) => table.clone(),
            None => self.name.replace('.', "_"),
        }
    }

    /// `_table_sql` (models.py:531): the SQL object representing the table in
    /// the queries — the explicit `_table_sql` of the class, or
    /// `SQL.identifier(self._table)`.
    pub fn table_sql(&self) -> OdooResult<odoo_tools::sql::SQL> {
        match &self.meta.table_sql {
            Some(sql) => odoo_tools::sql::SQL::new(sql),
            None => odoo_tools::sql::SQL::identifier(&self.table()),
        }
    }

    /// `_order`: the default order for search results, `'id'` when not
    /// declared (Python class attribute default).
    pub fn order(&self) -> &str {
        match &self.meta.order {
            Some(order) if !order.is_empty() => order,
            _ => "id",
        }
    }

    /// `_description`: the model's informal name, defaulting to `_name`
    /// (`model_cls._description = model_cls._name` in
    /// `_init_model_class_attributes`, overridden by the first defining
    /// class that declares one).
    pub fn description(&self) -> &str {
        match &self.meta.description {
            Some(description) if !description.is_empty() => description,
            _ => &self.name,
        }
    }

    /// `_rec_name`: the field to use for labeling records. When not declared,
    /// `'name'` if the model has such a field, `None` otherwise (the rule
    /// `_compute_display_name` applies to an empty `_rec_name`).
    pub fn rec_name(&self) -> Option<&str> {
        match &self.meta.rec_name {
            Some(rec_name) if !rec_name.is_empty() => Some(rec_name),
            _ if self.fields.contains_key("name") => Some("name"),
            _ => None,
        }
    }

    /// `_parent_name`: the many2one field used as parent field, `'parent_id'`
    /// when not declared (Python class attribute default).
    pub fn parent_name(&self) -> &str {
        match &self.parent_name {
            Some(parent_name) if !parent_name.is_empty() => parent_name,
            _ => "parent_id",
        }
    }

    /// `_active_name`: the field to use for active records (models.py:480).
    /// Python resolves it during the model setup (model_classes.py:476-485):
    /// `'active'` when the model has such a field, `'x_active'` otherwise,
    /// and `None` when it has neither (the model then refuses
    /// `action_archive` / `action_unarchive`). An explicit `_active_name` on
    /// the Python class has no equivalent in the port (see the status file).
    pub fn active_name(&self) -> Option<&str> {
        if self.fields.contains_key("active") {
            Some("active")
        } else if self.fields.contains_key("x_active") {
            Some("x_active")
        } else {
            None
        }
    }

    /// Whether the model is *abstract* (`_abstract`).
    pub fn is_abstract(&self) -> bool {
        self.meta.abstract_
    }

    /// Whether the model is *transient* (`_transient`).
    pub fn is_transient(&self) -> bool {
        self.meta.transient
    }

    /// Whether the `create_uid`/`create_date`/... columns are maintained
    /// (`_log_access`).
    pub fn log_access(&self) -> bool {
        self.meta.log_access
    }

    /// Whether a database table should be created (`_auto`).
    pub fn is_auto(&self) -> bool {
        self.meta.auto
    }

    /// Whether the x2many fields may write the comodel as superuser
    /// (`_allow_sudo_commands`, models.py:499; the default is `True`).
    pub fn allow_sudo_commands(&self) -> bool {
        self.meta.allow_sudo_commands.unwrap_or(true)
    }

    /// Whether `write()` / `_create()` check the company fields
    /// (`_check_company_auto`; the default is `False`).
    pub fn check_company_auto(&self) -> bool {
        self.meta.check_company_auto.unwrap_or(false)
    }

    /// `_rec_names_search` (models.py:469; the default is the empty tuple:
    /// `_search_display_name` then searches `_rec_name` only).
    pub fn rec_names_search(&self) -> &[String] {
        self.meta.rec_names_search.as_deref().unwrap_or(&[])
    }

    /// `_explanation` (models.py:430): `None` when the model declares none.
    pub fn explanation(&self) -> Option<&str> {
        self.meta.explanation.as_deref()
    }

    /// `_fold_name` (models.py:484; the default is `'fold'`).
    pub fn fold_name(&self) -> &str {
        self.meta.fold_name.as_deref().unwrap_or("fold")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fields::FieldDef;
    use crate::method::{Method, MethodFn, Ret};

    /// A `method!`-shaped function to put in the chains below.
    fn dummy<'a>(_recs: &'a crate::records::Records, _args: &'a [Value], _kwargs: &'a Object, _cx: &'a mut crate::method::MethodCtx) -> crate::method::BoxedMethod<'a> {
        Box::pin(async { Ok(Ret::None) })
    }
    const DUMMY: MethodFn = dummy;

    fn partner_class() -> ModelClass {
        let mut class = ModelClass::new(
            "res.partner",
            ModelMeta::new("res.partner").table("res_partner").order("display_name, id").rec_name("display_name"),
        );
        class.fields.insert("id".into(), FieldDef::id());
        class.fields.insert("name".into(), FieldDef::char("name"));
        class
    }

    #[test]
    fn test_meta_defaults() {
        // ModelMeta::new carries the Python class attribute defaults
        let meta = ModelMeta::new("sale.order");
        assert_eq!(meta.name.as_deref(), Some("sale.order"));
        assert!(meta.log_access && meta.auto);
        assert!(!meta.abstract_ && !meta.transient && !meta.parent_store);
        assert_eq!(meta.inherit, Vec::<String>::new());
        // extension meta: no name, inherit listed
        let meta = ModelMeta::extending(&["mail.thread"]);
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["mail.thread".to_string()]);
        // builders
        let meta = ModelMeta::new("x")
            .table("x_table")
            .description("X")
            .rec_name("code")
            .inherits(&[("res.users", "user_id")])
            .parent_store()
            .abstract_()
            .transient()
            .log_access(false)
            .auto(false)
            .sql_constraint(SqlConstraint::new("x_name_uniq", "unique(name)", "Name must be unique"));
        assert_eq!(meta.table.as_deref(), Some("x_table"));
        assert_eq!(meta.description.as_deref(), Some("X"));
        assert_eq!(meta.rec_name.as_deref(), Some("code"));
        assert_eq!(meta.inherits, vec![("res.users".to_string(), "user_id".to_string())]);
        assert!(meta.parent_store && meta.abstract_ && meta.transient);
        assert!(!meta.log_access && !meta.auto);
        assert_eq!(meta.sql_constraints.len(), 1);
    }

    #[test]
    fn test_model_class_default_rules() {
        // table: declared
        let class = partner_class();
        assert_eq!(class.table(), "res_partner");
        // table: auto (name with '.' -> '_')
        let class = ModelClass::new("sale.order.line", ModelMeta::new("sale.order.line"));
        assert_eq!(class.table(), "sale_order_line");
        // order: declared / default 'id'
        let class = ModelClass::new("m", ModelMeta::new("m").order("date_order desc"));
        assert_eq!(class.order(), "date_order desc");
        let class = ModelClass::new("m", ModelMeta::new("m"));
        assert_eq!(class.order(), "id");
        // description: declared / default the model name
        let class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        assert_eq!(class.description(), "res.partner");
        let class = ModelClass::new("res.partner", ModelMeta::new("res.partner").description("Contact"));
        assert_eq!(class.description(), "Contact");
        // rec_name: declared / 'name' when the model has the field / None
        let class = partner_class();
        assert_eq!(class.rec_name(), Some("display_name"));
        let mut class = ModelClass::new("x", ModelMeta::new("x"));
        class.fields.insert("name".into(), FieldDef::char("name"));
        assert_eq!(class.rec_name(), Some("name"));
        let class = ModelClass::new("x", ModelMeta::new("x"));
        assert_eq!(class.rec_name(), None);
        // parent_name: default 'parent_id'
        let class = ModelClass::new("x", ModelMeta::new("x").parent_store());
        assert_eq!(class.parent_name(), "parent_id");
        assert!(class.meta.parent_store);
    }

    #[test]
    fn test_active_name() {
        // `_active_name` resolves to 'active', then 'x_active', else None
        // (model_classes.py:476-485)
        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        class.fields.insert("id".into(), FieldDef::id());
        assert_eq!(class.active_name(), None);
        class.fields.insert("x_active".into(), FieldDef::boolean("x_active"));
        assert_eq!(class.active_name(), Some("x_active"));
        class.fields.insert("active".into(), FieldDef::boolean("active"));
        assert_eq!(class.active_name(), Some("active"));
    }

    #[test]
    fn test_model_class_expresses_contract_rules() {
        // §4: a defining ModelDef, an abstract model, a delegation model
        let class = ModelClass::new(
            "mail.thread",
            ModelMeta::new("mail.thread").abstract_().inherits(&[("res.partner", "partner_id")]),
        );
        assert!(class.is_abstract());
        assert_eq!(class.inherits().get("res.partner").map(String::as_str), Some("partner_id"));
        let class = ModelClass::new("x", ModelMeta::new("x").transient());
        assert!(class.is_transient());
        // field and method access
        let mut class = partner_class();
        class.methods.insert(
            "read".into(),
            Arc::new(MethodChain::from_methods(vec![Method::new("read", DUMMY)])),
        );
        assert!(class.field("name").is_some());
        assert!(class.field("nope").is_none());
        assert!(class.get_field("nope").is_err());
        let chain = class.method_chain("read").expect("method registered");
        assert_eq!(chain.len(), 1);
        assert!(class.method_chain("write").is_none());
    }
}
