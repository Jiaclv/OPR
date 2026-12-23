//! Port of `odoo/orm/fields.py` — the base class part (unit: orm-core).
//!
//! Python represents a field as a descriptor class per type (`fields.Char`,
//! `fields.Many2one`, ...) subclassing `Field`: the constructor stores its
//! keyword arguments, and `__set_name__` / `_setup_attrs__` resolve them into
//! attributes, with per-type defaults and derivations (a computed field is
//! not stored by default, a related field is readonly, ...).
//!
//! The Rust port has no subclassing and no descriptors: a field is a
//! [`FieldDef`] — the common parameters of the Python base class, plus a
//! [`FieldArgs`] with the type-specific parameters (the constructor arguments
//! of each `fields_*.py` class) and a [`FieldType`] tag. The per-type
//! constructors are `FieldDef::char(...)`, `FieldDef::many2one(...)`, ...;
//! the rest of the Python constructor keyword arguments are chained setters.
//!
//! The per-type conversions (`convert_to_cache`, `update_db`, ...) live in
//! `fields_numeric.rs` / `fields_textual.rs` / ... (units orm-fields-1 and
//! orm-fields-2); the dispatching signatures are declared here and are
//! `todo!()`.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use odoo::prelude::*;
use odoo::sql_db::{BoxFuture, Cursor};

use crate::identifiers::Id;
use crate::method::{BoxedMethod, MethodCtx, Ret};
use crate::model_class::ModelClass;
use crate::records::Records;
use crate::registry::Registry;

/// The identity of a composed field within a registry: `(model name, field
/// name)` — the stand-in for Python's field-object identity (dict keys,
/// `Collector` keys, cache keys). Within one registry, a model has exactly
/// one field object per name.
pub type FieldKey = (String, String);

/// The key of a field in the structures that Python keys by field identity.
pub fn field_key(model_name: &str, field_name: &str) -> FieldKey {
    (model_name.to_string(), field_name.to_string())
}

/// The future a field closure resolves to.
pub type BoxedFieldFuture<'a, T> = Pin<Box<dyn Future<Output = OdooResult<T>> + Send + 'a>>;

/// The shape of a field closure standing for a Python lambda
/// (`compute=lambda self: ...`, `search=lambda self, operator, value: ...`):
/// the same calling convention as [`crate::method::MethodFn`], as a shared
/// closure.
pub type ClosureFn = Arc<dyn for<'a> Fn(&'a Records, &'a [Value], &'a Object, &'a mut MethodCtx) -> BoxedMethod<'a> + Send + Sync>;

/// The shape of a `default` closure: `default=lambda model: value`.
pub type DefaultFn = Arc<dyn for<'a> Fn(&'a Records) -> BoxedFieldFuture<'a, Value> + Send + Sync>;

/// A field method reference: the equivalent of `compute='_compute_x'` and
/// `compute=lambda self: ...` (contract §8). A [`MethodSpec::Static`] holds a
/// constant result, which is how Python sees `default=3` after
/// `_setup_attrs__` wrapped it into `lambda model: 3`.
#[derive(Clone)]
pub enum MethodSpec {
    /// The name of a model method, resolved on the model's method chain.
    Name(&'static str),
    /// A constant result (Python `default=3`).
    Static(Value),
    /// A closure with the full calling convention (Python `compute=lambda
    /// self: ...`).
    Closure(ClosureFn),
    /// A default closure: `default=lambda model: value`.
    Default(DefaultFn),
}

impl MethodSpec {
    /// The method name, when the spec is a name.
    pub fn as_name(&self) -> Option<&'static str> {
        match self {
            MethodSpec::Name(name) => Some(name),
            _ => None,
        }
    }
}

impl From<&'static str> for MethodSpec {
    fn from(name: &'static str) -> MethodSpec {
        MethodSpec::Name(name)
    }
}

impl From<Value> for MethodSpec {
    fn from(value: Value) -> MethodSpec {
        MethodSpec::Static(value)
    }
}

impl From<DefaultFn> for MethodSpec {
    fn from(func: DefaultFn) -> MethodSpec {
        MethodSpec::Default(func)
    }
}

/// The `groups` parameter: `'base.group_user'` (a csv list of group xml ids)
/// or a set expression / method.
#[derive(Clone)]
pub enum GroupsSpec {
    /// A csv list of group xml ids (Python `groups='base.group_user,...'`).
    XmlIds(String),
    /// A method or closure computing the groups.
    Method(MethodSpec),
}

impl From<&'static str> for GroupsSpec {
    fn from(xmlids: &'static str) -> GroupsSpec {
        GroupsSpec::XmlIds(xmlids.to_string())
    }
}

impl From<String> for GroupsSpec {
    fn from(xmlids: String) -> GroupsSpec {
        GroupsSpec::XmlIds(xmlids)
    }
}

/// The `index` parameter (fields.py:107): whether the field is indexed in
/// database, and the kind of index. `None`/`False` means no index.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IndexSpec {
    /// `None` or `False`: no index (default).
    #[default]
    None,
    /// `True` or `"btree"`: standard index.
    BTree,
    /// `"btree_not_null"`: BTREE index without NULL values.
    BTreeNotNull,
    /// `"trigram"`: GIN index with trigrams (full-text search).
    Trigram,
}

impl From<bool> for IndexSpec {
    fn from(index: bool) -> IndexSpec {
        if index {
            IndexSpec::BTree
        } else {
            IndexSpec::None
        }
    }
}

/// The `translate` parameter of the string fields: `True`/`False`, or a
/// callable such that `translate(callback, value)` translates `value`.
#[derive(Clone)]
pub enum TranslateSpec {
    /// `translate=True` / `False`.
    Bool(bool),
    /// `translate=callable`.
    Callable(ClosureFn),
}

/// The `digits` parameter of `Float`: a pair `(total, decimal)` or a string
/// referencing a `decimal.precision` record name. The falsy forms (`0`,
/// `False`) mean a NUMERIC field with no fixed precision
/// (`fields_numeric.py:129`).
#[derive(Clone, Debug, PartialEq)]
pub enum FloatDigits {
    /// A `(total, decimal)` pair.
    Pair(i64, i64),
    /// A `decimal.precision` record name.
    PrecisionName(String),
    /// The falsy forms (`0`, `False`): NUMERIC without fixed precision.
    NoPrecision,
}

/// The `min_display_digits` parameter of `Float`: an int or a
/// `decimal.precision` record name.
#[derive(Clone, Debug, PartialEq)]
pub enum MinDisplayDigits {
    Int(i64),
    PrecisionName(String),
}

/// The `selection` parameter of `Selection`: a static list of `(value,
/// label)` pairs or the name of a model method returning it. Python also
/// accepts a callable; the port takes the closure forms through
/// [`SelectionSpec::Method`] naming a method (a bare closure would not be
/// serializable in the model description).
#[derive(Clone, Debug, PartialEq)]
pub enum SelectionSpec {
    /// `selection=[("draft", "Draft"), ...]`.
    Static(Vec<(String, String)>),
    /// `selection='_get_selection'` or `selection=lambda model: ...` (the
    /// lambda is given as a method to call).
    Method(&'static str),
}

/// The `domain` parameter of the relational fields: a static domain, an
/// expression evaluated with `safe_eval` against the record (a string
/// domain), or a callable from the model to the domain (contract §8).
#[derive(Clone, Default)]
pub enum DomainSpec {
    /// No domain (Python `domain=[]`).
    #[default]
    None,
    /// A static domain (a list of leaves, or a `Domain`-shaped value).
    Static(Value),
    /// A string domain, evaluated against the record with `safe_eval`
    /// (client-side expression).
    Expr(String),
    /// A callable `model -> domain`.
    Callable(ClosureFn),
}

/// The `sanitize` parameter of `Html`: a boolean, or the shortcut
/// `'email_outgoing'` (`fields_textual.py:628`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SanitizeSpec {
    Bool(bool),
    EmailOutgoing,
}

/// The type-specific parameters of a field: the constructor arguments each
/// `fields_*.py` class accepts beyond the base ones (contract §8).
#[derive(Clone, Default)]
pub enum FieldArgs {
    /// No type-specific parameter.
    #[default]
    None,
    /// `Float(digits=..., min_display_digits=...)`.
    Float {
        digits: Option<FloatDigits>,
        min_display_digits: Option<MinDisplayDigits>,
    },
    /// `Monetary(currency_field=...)`.
    Monetary {
        currency_field: Option<String>,
    },
    /// `Char(translate=..., trim=..., size=...)`.
    Char {
        translate: Option<TranslateSpec>,
        trim: Option<bool>,
        size: Option<i64>,
    },
    /// `Text(translate=...)`.
    Text {
        translate: Option<TranslateSpec>,
    },
    /// `Html(translate=..., sanitize=..., ...)`.
    Html {
        translate: Option<TranslateSpec>,
        sanitize: Option<SanitizeSpec>,
        sanitize_overridable: Option<bool>,
        sanitize_tags: Option<bool>,
        sanitize_attributes: Option<bool>,
        sanitize_style: Option<bool>,
        sanitize_form: Option<bool>,
        sanitize_conditional_comments: Option<bool>,
        sanitize_output_method: Option<String>,
        strip_style: Option<bool>,
        strip_classes: Option<bool>,
    },
    /// `Selection(selection=..., selection_add=..., order_by_key=...,
    /// validate=..., ondelete=...)`.
    Selection {
        selection: Option<SelectionSpec>,
        selection_add: Option<Vec<(String, Option<String>)>>,
        order_by_key: Option<bool>,
        validate: Option<bool>,
        /// `{value: policy}` — what to do when a value is deleted.
        ondelete: Option<Vec<(String, String)>>,
    },
    /// `Date()` — no extra parameter.
    Date,
    /// `Datetime()` — no extra parameter.
    Datetime,
    /// `Json()` — no extra parameter.
    Json,
    /// `Boolean()` — no extra parameter.
    Boolean,
    /// `Integer()` — no extra parameter.
    Integer,
    /// `Id()` — no extra parameter.
    Id,
    /// `Reference()` — no extra parameter.
    Reference,
    /// `Many2one(comodel_name=..., ondelete=..., delegate=..., ...)`.
    Many2one {
        comodel: Option<String>,
        ondelete: Option<String>,
        delegate: Option<bool>,
        domain: DomainSpec,
        context: Option<Object>,
        check_company: Option<bool>,
        bypass_search_access: Option<bool>,
    },
    /// `One2many(comodel_name=..., inverse_name=...)`.
    One2many {
        comodel: Option<String>,
        inverse_name: Option<String>,
        domain: DomainSpec,
        context: Option<Object>,
        check_company: Option<bool>,
        bypass_search_access: Option<bool>,
    },
    /// `Many2many(comodel_name=..., relation=..., column1=..., column2=...,
    /// ondelete=...)`.
    Many2many {
        comodel: Option<String>,
        relation: Option<String>,
        column1: Option<String>,
        column2: Option<String>,
        ondelete: Option<String>,
        domain: DomainSpec,
        context: Option<Object>,
        check_company: Option<bool>,
        bypass_search_access: Option<bool>,
    },
    /// `Many2oneReference(model_field=...)`.
    Many2oneReference {
        model_field: Option<String>,
    },
    /// `Binary(attachment=...)` — Python's class attribute default is `True`.
    Binary {
        attachment: Option<bool>,
    },
    /// `Image(attachment=..., max_width=..., max_height=...,
    /// verify_resolution=...)`.
    Image {
        attachment: Option<bool>,
        max_width: Option<i64>,
        max_height: Option<i64>,
        verify_resolution: Option<bool>,
    },
    /// `Properties(definition=...)` — `"field.record"` pointing to the
    /// definition; `definition_record` / `definition_record_field` are derived
    /// from it by [`FieldDef::setup_attrs`], as in Python.
    Properties {
        definition: Option<String>,
    },
    /// `PropertiesDefinition()` — no extra parameter.
    PropertiesDefinition,
}

impl FieldArgs {
    /// The parameter names valid for ``ty`` (Python: the class attributes of
    /// the per-type `Field` subclass — `hasattr(field, key)`).
    pub fn valid_keys(ty: &FieldType) -> &'static [&'static str] {
        match ty {
            FieldType::Float => &["digits", "min_display_digits"],
            FieldType::Monetary => &["currency_field"],
            FieldType::Char => &["translate", "trim", "size"],
            FieldType::Text => &["translate"],
            FieldType::Html => &[
                "translate", "sanitize", "sanitize_overridable", "sanitize_tags", "sanitize_attributes",
                "sanitize_style", "sanitize_form", "sanitize_conditional_comments", "sanitize_output_method",
                "strip_style", "strip_classes",
            ],
            FieldType::Selection => &["selection", "selection_add", "order_by_key", "ondelete"],
            FieldType::Many2one => &[
                "comodel_name", "ondelete", "delegate", "domain", "context", "check_company",
                "bypass_search_access",
            ],
            FieldType::One2many => &[
                "comodel_name", "inverse_name", "domain", "context", "check_company", "bypass_search_access",
            ],
            FieldType::Many2many => &[
                "comodel_name", "relation", "column1", "column2", "ondelete", "domain", "context",
                "check_company", "bypass_search_access",
            ],
            FieldType::Many2oneReference => &["model_field"],
            // Reference extends Selection in Python: the selection parameter
            // holds the possible models
            FieldType::Reference => &["selection", "selection_add", "order_by_key", "ondelete"],
            FieldType::Binary => &["attachment"],
            FieldType::Image => &["attachment", "max_width", "max_height", "verify_resolution"],
            FieldType::Properties => &["definition"],
            _ => &[],
        }
    }

    /// The comodel of a relational field (`comodel_name`), `None` for the
    /// other types.
    pub fn comodel(&self) -> Option<&str> {
        match self {
            FieldArgs::Many2one { comodel, .. }
            | FieldArgs::One2many { comodel, .. }
            | FieldArgs::Many2many { comodel, .. } => comodel.as_deref(),
            _ => None,
        }
    }
}

/// The type of a field (`FieldType` of the contract §8; Python: the `type`
/// class attribute of each `fields_*.py` class).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FieldType {
    /// `fields.Id` (Python `type = 'integer'`, like Integer).
    Id,
    /// `fields.Json` (`'json'`).
    Json,
    /// `fields.Boolean` (`'boolean'`).
    Boolean,
    /// `fields.Integer` (`'integer'`).
    Integer,
    /// `fields.Float` (`'float'`).
    Float,
    /// `fields.Monetary` (`'monetary'`).
    Monetary,
    /// `fields.Char` (`'char'`).
    Char,
    /// `fields.Text` (`'text'`).
    Text,
    /// `fields.Html` (`'html'`).
    Html,
    /// `fields.Selection` (`'selection'`).
    Selection,
    /// `fields.Date` (`'date'`).
    Date,
    /// `fields.Datetime` (`'datetime'`).
    Datetime,
    /// `fields.Many2one` (`'many2one'`).
    Many2one,
    /// `fields.Many2many` (`'many2many'`).
    Many2many,
    /// `fields.One2many` (`'one2many'`).
    One2many,
    /// `fields.Many2oneReference` (`'many2one_reference'`).
    Many2oneReference,
    /// `fields.Reference` (`'reference'`).
    Reference,
    /// `fields.Properties` (`'properties'`).
    Properties,
    /// `fields.PropertiesDefinition` (`'properties_definition'`).
    PropertiesDefinition,
    /// `fields.Binary` (`'binary'`).
    Binary,
    /// `fields.Image` (`'binary'` in Python — Image extends Binary with no
    /// own type string; the port keeps a distinct variant, see the status
    /// file).
    Image,
}

impl FieldType {
    /// The Python type string (`field.type`), as `fields_get` exposes it.
    pub fn python_name(&self) -> &'static str {
        match self {
            FieldType::Id | FieldType::Integer => "integer",
            FieldType::Json => "json",
            FieldType::Boolean => "boolean",
            FieldType::Float => "float",
            FieldType::Monetary => "monetary",
            FieldType::Char => "char",
            FieldType::Text => "text",
            FieldType::Html => "html",
            FieldType::Selection => "selection",
            FieldType::Date => "date",
            FieldType::Datetime => "datetime",
            FieldType::Many2one => "many2one",
            FieldType::Many2many => "many2many",
            FieldType::One2many => "one2many",
            FieldType::Many2oneReference => "many2one_reference",
            FieldType::Reference => "reference",
            FieldType::Properties => "properties",
            FieldType::PropertiesDefinition => "properties_definition",
            FieldType::Binary | FieldType::Image => "binary",
        }
    }

    /// Whether the field is a relational one (Python `field.relational`).
    pub fn is_relational(&self) -> bool {
        matches!(self, FieldType::Many2one | FieldType::Many2many | FieldType::One2many)
    }
}

/// A database column type: the Python `_column_type` tuple `(ident, spec)` —
/// e.g. `("int4", "int4")`, `("varchar", "varchar(64)")`, `("float8",
/// "double precision")`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColumnType {
    /// The PostgreSQL type identifier (`udt_name`).
    pub ident: String,
    /// The SQL type specification used in `CREATE COLUMN`.
    pub spec: String,
}

impl ColumnType {
    /// `(ident, spec)`.
    pub fn new(ident: &str, spec: &str) -> ColumnType {
        ColumnType { ident: ident.to_string(), spec: spec.to_string() }
    }
}

/// The parameters the base `Field` class accepts (Python: the class
/// attributes of `orm/fields.py::Field`, recognized by `hasattr`). The
/// per-type parameters live in [`FieldArgs::valid_keys`].
const BASE_FIELD_PARAMETERS: &[&str] = &[
    "name", "model_name", "string", "help", "compute", "compute_sudo", "related_sudo", "precompute", "compute_sql",
    "group_expand", "tracking", "inverse", "search", "related", "company_dependent", "default", "store", "index", "manual", "copy",
    "recursive", "depends", "depends_context", "aggregator", "groups", "prefetch", "exportable",
    "export_string_translation", "default_export_compatible", "required", "readonly", "group_operator",
    "sortable", "lazy", "validate", "deprecated",
];

/// The shape of a `compute_sql` closure: `compute_sql=lambda model, table: SQL`
/// (Python's `Callable[[BaseModel, TableSQL], SQL]`, fields.py:299).
pub type ComputeSqlFn = Arc<dyn for<'a> Fn(&'a Records, &'a crate::query::TableSQL) -> BoxedFieldFuture<'a, odoo_tools::sql::SQL> + Send + Sync>;

/// `compute_sql=...`: what produces the SQL of the field in queries (searches,
/// orders, group-bys) for a computed field without a column — fields.py:299.
#[derive(Clone)]
pub enum ComputeSqlSpec {
    /// The name of a model method, called with the table alias, that returns
    /// the SQL text: `_compute_sql_x(alias) -> SQL`.
    Name(&'static str),
    /// A typed closure receiving the records and the table (Python's
    /// callable form): it can join tables through the query.
    Closure(ComputeSqlFn),
}

impl From<&'static str> for ComputeSqlSpec {
    fn from(name: &'static str) -> ComputeSqlSpec {
        ComputeSqlSpec::Name(name)
    }
}

impl From<ComputeSqlFn> for ComputeSqlSpec {
    fn from(closure: ComputeSqlFn) -> ComputeSqlSpec {
        ComputeSqlSpec::Closure(closure)
    }
}

/// The shape of a `group_expand` closure: `group_expand=lambda records,
/// groups, domain: ...` (Python's `Callable[[BaseModel, ModelType,
/// DomainType], ModelType]`, fields.py:317).
pub type GroupExpandFn = Arc<
    dyn for<'a> Fn(&'a Records, GroupValues, &'a crate::domains::Domain) -> BoxedFieldFuture<'a, ExpandedGroups>
        + Send
        + Sync,
>;

/// The `values` argument of a `group_expand`: for a relational field the
/// recordset of the comodel built from the groups found, for the other
/// fields the list of their values (web/models/models.py:1226-1233).
#[derive(Clone, Debug)]
pub enum GroupValues {
    /// `self.env[field.comodel_name].browse(value.id for value in values)`.
    Records(Records),
    /// `[group_value for group_value, *__ in groups if group_value]`.
    Values(Vec<Value>),
}

/// What a `group_expand` returns: the groups to display for the field — a
/// recordset of the comodel for a relational field, a list of values
/// otherwise (fields.py:321-325).
#[derive(Clone, Debug)]
pub enum ExpandedGroups {
    /// A recordset of the comodel.
    Records(Records),
    /// A list of group values.
    Values(Vec<Value>),
}

/// `group_expand=...` (fields.py:317): what expands the result of
/// `_read_group` with the empty groups in `formatted_read_group`.
#[derive(Clone)]
pub enum GroupExpandSpec {
    /// `group_expand=False` (the default): no expansion.
    Off,
    /// `group_expand=True` on a selection field: `Selection._default_group_expand`
    /// (fields_selection.py:93, 215), a group per selection option in
    /// definition order.
    SelectionDefault,
    /// The name of a model method. Python calls `_expand_xxx(records, groups,
    /// domain)` with the groups as a recordset; through the calling
    /// convention (contract §13) the method receives the ids of the groups
    /// and the legacy domain terms, and returns the ids (or a recordset) for
    /// a relational field, the values otherwise.
    Name(&'static str),
    /// A typed closure (Python's callable form): it receives the groups
    /// themselves.
    Closure(GroupExpandFn),
}

impl From<bool> for GroupExpandSpec {
    fn from(flag: bool) -> GroupExpandSpec {
        if flag {
            GroupExpandSpec::SelectionDefault
        } else {
            GroupExpandSpec::Off
        }
    }
}

impl From<&'static str> for GroupExpandSpec {
    fn from(name: &'static str) -> GroupExpandSpec {
        GroupExpandSpec::Name(name)
    }
}

impl From<GroupExpandFn> for GroupExpandSpec {
    fn from(closure: GroupExpandFn) -> GroupExpandSpec {
        GroupExpandSpec::Closure(closure)
    }
}

/// The `tracking` field parameter of `mail.track.mixin`
/// (mail/models/mail_track_mixin.py:41, 437): the mixin extends
/// `_valid_field_parameter` with `'tracking'`; `True` tracks the field with
/// the default sequence (100), an integer gives the tracking sequence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackingSpec {
    /// `tracking=False` (the default): not tracked.
    Off,
    /// `tracking=True`: tracked with the default sequence.
    Tracked,
    /// `tracking=<int>`: the tracking sequence.
    Sequence(i64),
}

impl From<bool> for TrackingSpec {
    fn from(flag: bool) -> TrackingSpec {
        if flag {
            TrackingSpec::Tracked
        } else {
            TrackingSpec::Off
        }
    }
}

impl From<i64> for TrackingSpec {
    fn from(sequence: i64) -> TrackingSpec {
        TrackingSpec::Sequence(sequence)
    }
}

/// `Field.determine_group_expand(records, values, domain)` (fields.py:2117):
/// `determine(self.group_expand, records, values, domain)`.
pub async fn determine_group_expand(
    field: &FieldDef,
    recs: &Records,
    values: GroupValues,
    domain: &crate::domains::Domain,
) -> OdooResult<ExpandedGroups> {
    let no_expansion = || OdooError::internal(format!("Field {} has no group_expand", field.display_name()));
    match field.group_expand.as_ref() {
        None | Some(GroupExpandSpec::Off) => Err(no_expansion()),
        Some(GroupExpandSpec::SelectionDefault) => Ok(ExpandedGroups::Values(
            crate::fields_selection::selection_default_group_expand(field, recs)
                .await?
                .into_iter()
                .map(Value::from)
                .collect(),
        )),
        Some(GroupExpandSpec::Closure(closure)) => closure(recs, values, domain).await,
        Some(GroupExpandSpec::Name(name)) => {
            // the groups travel as their ids, the domain as its legacy terms
            let groups = match values {
                GroupValues::Records(groups) => {
                    Value::from_vec(groups.ids().iter().map(Id::to_value).collect::<Vec<Value>>())
                }
                GroupValues::Values(groups) => Value::from_vec(groups),
            };
            let domain = Value::from_vec(domain.iter_legacy());
            let relational = field.ty.is_relational();
            match recs.call(name, &[groups, domain], &Object::new()).await? {
                Ret::Records(groups) => Ok(ExpandedGroups::Records(groups)),
                Ret::Value(value) if relational => {
                    // a list of ids of the comodel
                    let ids = Vec::<Value>::from_value(&value)?
                        .iter()
                        .map(Id::from_value)
                        .collect::<OdooResult<Vec<_>>>()?;
                    let comodel = field.comodel().unwrap_or_default();
                    Ok(ExpandedGroups::Records(recs.model(comodel).browse(ids)))
                }
                Ret::Value(value) => Ok(ExpandedGroups::Values(Vec::<Value>::from_value(&value)?)),
                Ret::None => Err(no_expansion()),
            }
        }
    }
}

/// A field definition: the Python `Field` base class as data (contract §8).
#[derive(Clone)]
pub struct FieldDef {
    /// The attribute name of the field on the model (`name`, set by
    /// [`FieldDef::setup_attrs`]).
    pub name: String,
    /// The name of the model of this field (`model_name`).
    pub model_name: String,
    /// The field type (`ty`; Python: the class of the field).
    pub ty: FieldType,
    /// The label seen by users (`string`; `None` = capitalize the name).
    pub string: Option<String>,
    /// The tooltip seen by users (`help`).
    pub help: Option<String>,
    /// `compute(recs)` computes the field on `recs` (`compute`).
    pub compute: Option<MethodSpec>,
    /// Whether the field is recomputed as superuser (`compute_sudo`, derived
    /// for computed/related fields by [`FieldDef::setup_attrs`]).
    pub compute_sudo: Option<bool>,
    /// The `related_sudo` parameter: when set, it becomes `compute_sudo` on a
    /// related field (fields.py:482). Python does not keep it as an attribute
    /// (the model's `_valid_field_parameter` accepts it); the port stores it
    /// for the derivation.
    pub related_sudo: Option<bool>,
    /// `inverse(recs)` inverses the field on `recs` (`inverse`).
    pub inverse: Option<MethodSpec>,
    /// `search(recs, operator, value)` searches on self (`search`).
    pub search: Option<MethodSpec>,

    /// The SQL producer of the field (`compute_sql`, fields.py:299): a
    /// computed field that also has an SQL representation in queries.
    pub compute_sql: Option<ComputeSqlSpec>,
    /// What expands the groups of the field in `formatted_read_group`
    /// (`group_expand`, fields.py:317).
    pub group_expand: Option<GroupExpandSpec>,
    /// Whether `mail.track.mixin` tracks the field (`tracking`, a field
    /// parameter the mail addon adds).
    pub tracking: Option<TrackingSpec>,
    /// A sequence of field names (`related`).
    pub related: Option<String>,
    /// The default value or callable (`default`).
    pub default: Option<MethodSpec>,
    /// The explicit field dependencies (`depends=...`; Python stores it in
    /// `_depends`, and `get_depends` gives it priority over the compute
    /// method's `@api.depends`).
    pub depends: Option<Vec<String>>,
    /// The explicit context key dependencies (`depends_context=...`; Python
    /// `_depends_context`).
    pub depends_context: Option<Vec<String>>,
    /// Whether the field is stored in database (`store`).
    pub store: Option<bool>,
    /// Whether the field is readonly (`readonly`).
    pub readonly: Option<bool>,
    /// Whether the value of the field is required (`required`).
    pub required: Option<bool>,
    /// Whether the field is copied by `copy()` (`copy`).
    pub copy: Option<bool>,
    /// Whether the field is indexed in database, and how (`index`).
    pub index: Option<IndexSpec>,
    /// The default aggregate function used by the webclient
    /// (`group_operator`).
    pub group_operator: Option<String>,
    /// Whether the field is sortable in the UI (`sortable`).
    pub sortable: Option<bool>,
    /// Whether the field is exported (`exportable`).
    pub exportable: Option<bool>,
    /// Whether the field is prefetched (`prefetch`).
    pub prefetch: Option<bool>,
    /// Whether the field is computed before creation (`precompute`).
    pub precompute: Option<bool>,
    /// Whether the field has recursive dependencies (`recursive`).
    pub recursive: Option<bool>,
    /// Whether the field is lazy (`lazy`).
    pub lazy: Option<bool>,
    /// Whether the field is validated upon write (`validate`, Selection).
    pub validate: Option<bool>,
    /// The operator for aggregating values (`aggregator`).
    pub aggregator: Option<String>,
    /// Whether the field is company-dependent (`company_dependent`).
    pub company_dependent: bool,
    /// Whether a search on the field may run in superuser mode
    /// (`allow_sudo_search`: a parameter only `ir.attachment` and
    /// `mail.message` accept through `_valid_field_parameter`, read by
    /// `ir_attachment.allow_sudo_search(model, field_expr_or_order)`).
    pub allow_sudo_search: bool,
    /// Who can see the field (`groups`).
    pub groups: Option<GroupsSpec>,
    /// The field is deprecated (`deprecated`).
    pub deprecated: bool,
    /// The field is a custom field (`manual`).
    pub manual: bool,
    /// Whether the field is inherited through `_inherits` (Python
    /// `inherited`, set by `_add_inherited_fields`, unit orm-registry).
    pub inherited: bool,
    /// The type-specific parameters (`args`).
    pub args: FieldArgs,
}

impl FieldDef {
    //
    // The per-type constructors (`fields.Char(...)`, `fields.Many2one(...)`).
    //

    /// `fields.Id()`: the implicit `id` field — stored, readonly, not
    /// prefetched (fields_misc.py:94).
    pub fn id() -> FieldDef {
        let mut field = FieldDef::new(FieldType::Id, "id");
        field.string = Some("ID".to_string());
        field.store = Some(true);
        field.readonly = Some(true);
        field.prefetch = Some(false);
        field
    }

    /// `fields.Boolean(name)`.
    pub fn boolean(name: &str) -> FieldDef {
        FieldDef::new(FieldType::Boolean, name)
    }

    /// `fields.Integer(name)`.
    pub fn integer(name: &str) -> FieldDef {
        FieldDef::new(FieldType::Integer, name)
    }

    /// `fields.Float(name)`.
    pub fn float(name: &str) -> FieldDef {
        FieldDef::new(FieldType::Float, name)
    }

    /// `fields.Monetary(name, currency_field=...)`.
    pub fn monetary(name: &str, currency_field: &str) -> FieldDef {
        let mut field = FieldDef::new(FieldType::Monetary, name);
        field.args = FieldArgs::Monetary { currency_field: Some(currency_field.to_string()) };
        field
    }

    /// `fields.Char(name)`.
    pub fn char(name: &str) -> FieldDef {
        let mut field = FieldDef::new(FieldType::Char, name);
        field.args = FieldArgs::Char { translate: None, trim: None, size: None };
        field
    }

    /// `fields.Text(name)`.
    pub fn text(name: &str) -> FieldDef {
        let mut field = FieldDef::new(FieldType::Text, name);
        field.args = FieldArgs::Text { translate: None };
        field
    }

    /// `fields.Html(name)`.
    pub fn html(name: &str) -> FieldDef {
        let mut field = FieldDef::new(FieldType::Html, name);
        field.args = FieldArgs::Html {
            translate: None,
            sanitize: None,
            sanitize_overridable: None,
            sanitize_tags: None,
            sanitize_attributes: None,
            sanitize_style: None,
            sanitize_form: None,
            sanitize_conditional_comments: None,
            sanitize_output_method: None,
            strip_style: None,
            strip_classes: None,
        };
        field
    }

    /// `fields.Selection(name, selection)`.
    pub fn selection(name: &str, selection: impl Into<SelectionSpec>) -> FieldDef {
        let mut field = FieldDef::new(FieldType::Selection, name);
        field.args = FieldArgs::Selection {
            selection: Some(selection.into()),
            selection_add: None,
            order_by_key: None,
            validate: None,
            ondelete: None,
        };
        field
    }

    /// `fields.Date(name)`.
    pub fn date(name: &str) -> FieldDef {
        FieldDef::new(FieldType::Date, name)
    }

    /// `fields.Datetime(name)`.
    pub fn datetime(name: &str) -> FieldDef {
        FieldDef::new(FieldType::Datetime, name)
    }

    /// `fields.Json(name)`.
    pub fn json(name: &str) -> FieldDef {
        FieldDef::new(FieldType::Json, name)
    }

    /// `fields.Many2one(name, comodel_name)`.
    pub fn many2one(name: &str, comodel: &str) -> FieldDef {
        let mut field = FieldDef::new(FieldType::Many2one, name);
        field.args = FieldArgs::Many2one {
            comodel: Some(comodel.to_string()),
            ondelete: None,
            delegate: None,
            domain: DomainSpec::None,
            context: None,
            check_company: None,
            bypass_search_access: None,
        };
        field
    }

    /// `fields.One2many(name, comodel_name, inverse_name)`.
    pub fn one2many(name: &str, comodel: &str, inverse_name: &str) -> FieldDef {
        let mut field = FieldDef::new(FieldType::One2many, name);
        field.args = FieldArgs::One2many {
            comodel: Some(comodel.to_string()),
            inverse_name: Some(inverse_name.to_string()),
            domain: DomainSpec::None,
            context: None,
            check_company: None,
            bypass_search_access: None,
        };
        field
    }

    /// `fields.Many2many(name, comodel_name, relation, column1, column2)`.
    pub fn many2many(name: &str, comodel: &str, relation: &str, column1: &str, column2: &str) -> FieldDef {
        let mut field = FieldDef::new(FieldType::Many2many, name);
        field.args = FieldArgs::Many2many {
            comodel: Some(comodel.to_string()),
            relation: Some(relation.to_string()),
            column1: Some(column1.to_string()),
            column2: Some(column2.to_string()),
            ondelete: None,
            domain: DomainSpec::None,
            context: None,
            check_company: None,
            bypass_search_access: None,
        };
        field
    }

    /// `fields.Many2oneReference(name)`.
    pub fn many2one_reference(name: &str) -> FieldDef {
        let mut field = FieldDef::new(FieldType::Many2oneReference, name);
        field.args = FieldArgs::Many2oneReference { model_field: None };
        field
    }

    /// `fields.Reference(name, selection)`: the selection holds the possible
    /// models — `Reference` extends `Selection` and needs it
    /// (`Reference.convert_to_cache` validates the model against it).
    pub fn reference(name: &str, selection: impl Into<SelectionSpec>) -> FieldDef {
        let mut field = FieldDef::new(FieldType::Reference, name);
        field.args = FieldArgs::Selection {
            selection: Some(selection.into()),
            selection_add: None,
            order_by_key: None,
            validate: None,
            ondelete: None,
        };
        field
    }

    /// `fields.Binary(name)`.
    pub fn binary(name: &str) -> FieldDef {
        let mut field = FieldDef::new(FieldType::Binary, name);
        field.args = FieldArgs::Binary { attachment: None };
        field
    }

    /// `fields.Image(name)`.
    pub fn image(name: &str) -> FieldDef {
        let mut field = FieldDef::new(FieldType::Image, name);
        field.args = FieldArgs::Image {
            attachment: None,
            max_width: None,
            max_height: None,
            verify_resolution: None,
        };
        field
    }

    /// `fields.Properties(name)`.
    pub fn properties(name: &str) -> FieldDef {
        let mut field = FieldDef::new(FieldType::Properties, name);
        field.args = FieldArgs::Properties { definition: None };
        field
    }

    /// `fields.PropertiesDefinition(name)`.
    pub fn properties_definition(name: &str) -> FieldDef {
        FieldDef::new(FieldType::PropertiesDefinition, name)
    }

    /// The common constructor: a field of ``ty`` named ``name``, with the
    /// Python class-attribute defaults left unset (`None`) so that
    /// [`FieldDef::setup_attrs`] can derive them.
    fn new(ty: FieldType, name: &str) -> FieldDef {
        FieldDef {
            name: name.to_string(),
            model_name: String::new(),
            ty,
            string: None,
            help: None,
            compute: None,
            compute_sudo: None,
            related_sudo: None,
            inverse: None,
            search: None,
            compute_sql: None,
            group_expand: None,
            tracking: None,
            related: None,
            default: None,
            depends: None,
            depends_context: None,
            store: None,
            readonly: None,
            required: None,
            copy: None,
            index: None,
            group_operator: None,
            sortable: None,
            exportable: None,
            prefetch: None,
            precompute: None,
            recursive: None,
            lazy: None,
            validate: None,
            aggregator: None,
            company_dependent: false,
            allow_sudo_search: false,
            groups: None,
            deprecated: false,
            manual: false,
            inherited: false,
            args: FieldArgs::None,
        }
    }

    //
    // Chained setters — the keyword arguments of the Python constructors.
    //

    /// `string=...`: the label seen by users.
    pub fn string(mut self, string: impl Into<String>) -> FieldDef {
        self.string = Some(string.into());
        self
    }

    /// `help=...`: the tooltip seen by users.
    pub fn help(mut self, help: impl Into<String>) -> FieldDef {
        self.help = Some(help.into());
        self
    }

    /// `compute=...`: the name of a compute method (or a closure).
    pub fn compute(mut self, compute: impl Into<MethodSpec>) -> FieldDef {
        self.compute = Some(compute.into());
        self
    }

    /// `inverse=...`: the name of the inverse method (or a closure).
    pub fn inverse(mut self, inverse: impl Into<MethodSpec>) -> FieldDef {
        self.inverse = Some(inverse.into());
        self
    }

    /// `search=...`: the name of the search method (or a closure).
    pub fn search(mut self, search: impl Into<MethodSpec>) -> FieldDef {
        self.search = Some(search.into());
        self
    }

    /// `compute_sql=...`: the method (or closure) producing the SQL of the
    /// field in queries.
    pub fn compute_sql(mut self, compute_sql: impl Into<ComputeSqlSpec>) -> FieldDef {
        self.compute_sql = Some(compute_sql.into());
        self
    }

    /// Python's `self.compute_sql` once the field is set up: the explicit
    /// `compute_sql=` parameter, or the SQL the setup gives to a related field
    /// that is not stored (`_compute_sql_related`, fields.py:689).
    pub fn has_compute_sql(&self) -> bool {
        self.compute_sql.is_some() || (self.related.is_some() && self.store == Some(false))
    }

    /// `group_expand=...`: what expands the groups of the field in
    /// `formatted_read_group` — `true` (the selection default), the name of a
    /// model method or a closure.
    pub fn group_expand(mut self, group_expand: impl Into<GroupExpandSpec>) -> FieldDef {
        self.group_expand = Some(group_expand.into());
        self
    }

    /// Python's `bool(self.group_expand)` (fields.py:1110).
    pub fn has_group_expand(&self) -> bool {
        matches!(&self.group_expand, Some(spec) if !matches!(spec, GroupExpandSpec::Off))
    }

    /// `tracking=...`: whether `mail.track.mixin` tracks the field — `true`
    /// (the default sequence) or the tracking sequence.
    pub fn tracking(mut self, tracking: impl Into<TrackingSpec>) -> FieldDef {
        self.tracking = Some(tracking.into());
        self
    }

    /// Python's truthiness of the `tracking` attribute
    /// (mail_track_mixin.py:210, `getattr(field, 'tracking', None)`).
    pub fn has_tracking(&self) -> bool {
        matches!(self.tracking, Some(TrackingSpec::Tracked | TrackingSpec::Sequence(_)))
    }

    /// `related=...`: a dot-separated sequence of field names.
    pub fn related(mut self, related: impl Into<String>) -> FieldDef {
        self.related = Some(related.into());
        self
    }

    /// `default=...`: a static value, a method name or a closure.
    pub fn default(mut self, default: impl Into<MethodSpec>) -> FieldDef {
        self.default = Some(default.into());
        self
    }

    /// `depends=...`: explicit field dependencies.
    pub fn depends(mut self, depends: &[&'static str]) -> FieldDef {
        self.depends = Some(depends.iter().map(|s| s.to_string()).collect());
        self
    }

    /// `depends_context=...`: explicit context key dependencies.
    pub fn depends_context(mut self, depends_context: &[&'static str]) -> FieldDef {
        self.depends_context = Some(depends_context.iter().map(|s| s.to_string()).collect());
        self
    }

    /// `compute_sudo=...`: recompute the field as superuser.
    pub fn compute_sudo(mut self, compute_sudo: bool) -> FieldDef {
        self.compute_sudo = Some(compute_sudo);
        self
    }

    /// `related_sudo=...`: `compute_sudo` on a related field.
    pub fn related_sudo(mut self, related_sudo: bool) -> FieldDef {
        self.related_sudo = Some(related_sudo);
        self
    }

    /// `store=...`: whether the field is stored in database.
    pub fn store(mut self, store: bool) -> FieldDef {
        self.store = Some(store);
        self
    }

    /// `readonly=...`: whether the field is readonly.
    pub fn readonly(mut self, readonly: bool) -> FieldDef {
        self.readonly = Some(readonly);
        self
    }

    /// `required=...`: whether the value of the field is required.
    pub fn required(mut self, required: bool) -> FieldDef {
        self.required = Some(required);
        self
    }

    /// `copy=...`: whether the field is copied by `copy()`.
    pub fn copy(mut self, copy: bool) -> FieldDef {
        self.copy = Some(copy);
        self
    }

    /// `index=...`: whether the field is indexed in database, and how.
    pub fn index(mut self, index: impl Into<IndexSpec>) -> FieldDef {
        self.index = Some(index.into());
        self
    }

    /// `group_operator=...`: the default aggregate function.
    pub fn group_operator(mut self, group_operator: impl Into<String>) -> FieldDef {
        self.group_operator = Some(group_operator.into());
        self
    }

    /// `sortable=...`: whether the field is sortable in the UI.
    pub fn sortable(mut self, sortable: bool) -> FieldDef {
        self.sortable = Some(sortable);
        self
    }

    /// `exportable=...`: whether the field is exported.
    pub fn exportable(mut self, exportable: bool) -> FieldDef {
        self.exportable = Some(exportable);
        self
    }

    /// `prefetch=...`: whether the field is prefetched.
    pub fn prefetch(mut self, prefetch: bool) -> FieldDef {
        self.prefetch = Some(prefetch);
        self
    }

    /// `precompute=...`: whether the field is computed before creation.
    pub fn precompute(mut self, precompute: bool) -> FieldDef {
        self.precompute = Some(precompute);
        self
    }

    /// `recursive=...`: whether the field has recursive dependencies.
    pub fn recursive(mut self, recursive: bool) -> FieldDef {
        self.recursive = Some(recursive);
        self
    }

    /// `lazy=...`.
    pub fn lazy(mut self, lazy: bool) -> FieldDef {
        self.lazy = Some(lazy);
        self
    }

    /// `validate=...`: whether the field is validated upon write (Selection).
    pub fn validate(mut self, validate: bool) -> FieldDef {
        self.validate = Some(validate);
        self
    }

    /// `aggregator=...`: the operator for aggregating values.
    pub fn aggregator(mut self, aggregator: impl Into<String>) -> FieldDef {
        self.aggregator = Some(aggregator.into());
        self
    }

    /// `company_dependent=True`.
    pub fn company_dependent(mut self) -> FieldDef {
        self.company_dependent = true;
        self
    }

    /// `allow_sudo_search=True` (ir.attachment and mail.message only).
    pub fn allow_sudo_search(mut self) -> FieldDef {
        self.allow_sudo_search = true;
        self
    }

    /// `groups=...`: who can see the field.
    pub fn groups(mut self, groups: impl Into<GroupsSpec>) -> FieldDef {
        self.groups = Some(groups.into());
        self
    }

    /// `deprecated=True`.
    pub fn deprecated(mut self) -> FieldDef {
        self.deprecated = true;
        self
    }

    /// `manual=True`: the field is a custom field.
    pub fn manual(mut self) -> FieldDef {
        self.manual = true;
        self
    }

    //
    // Type-specific chained setters (applied to `args`).
    //

    /// `digits=...` (Float).
    pub fn digits(mut self, digits: impl Into<FloatDigits>) -> FieldDef {
        match &mut self.args {
            FieldArgs::Float { digits: slot, .. } => *slot = Some(digits.into()),
            FieldArgs::None => {
                self.args = FieldArgs::Float { digits: Some(digits.into()), min_display_digits: None };
            }
            _ => log::warn!("field {}: digits is not a parameter of type {}", self.name, self.ty.python_name()),
        }
        self
    }

    /// `min_display_digits=...` (Float). Python's constructor turns a
    /// sentinel `digits` into `False` when only `min_display_digits` is
    /// given: the port stores the falsy form `FloatDigits::NoPrecision`, so
    /// the field becomes a NUMERIC column without fixed precision.
    pub fn min_display_digits(mut self, digits: impl Into<MinDisplayDigits>) -> FieldDef {
        match &mut self.args {
            FieldArgs::Float { digits: digits_slot, min_display_digits: slot } => {
                if digits_slot.is_none() {
                    *digits_slot = Some(FloatDigits::NoPrecision);
                }
                *slot = Some(digits.into());
            }
            FieldArgs::None => {
                self.args =
                    FieldArgs::Float { digits: Some(FloatDigits::NoPrecision), min_display_digits: Some(digits.into()) };
            }
            _ => log::warn!("field {}: min_display_digits is not a parameter of type {}", self.name, self.ty.python_name()),
        }
        self
    }

    /// `currency_field=...` (Monetary).
    pub fn currency_field(mut self, currency_field: &str) -> FieldDef {
        if let FieldArgs::Monetary { currency_field: slot } = &mut self.args {
            *slot = Some(currency_field.to_string());
        } else {
            self.args = FieldArgs::Monetary { currency_field: Some(currency_field.to_string()) };
        }
        self
    }

    /// `translate=...` (Char, Text, Html).
    pub fn translate(mut self, translate: impl Into<TranslateSpec>) -> FieldDef {
        let slot = match &mut self.args {
            FieldArgs::Char { translate, .. } | FieldArgs::Text { translate } | FieldArgs::Html { translate, .. } => translate,
            _ => {
                log::warn!("field {}: translate is not a parameter of type {}", self.name, self.ty.python_name());
                return self;
            }
        };
        *slot = Some(translate.into());
        self
    }

    /// `trim=...` (Char).
    pub fn trim(mut self, trim: bool) -> FieldDef {
        if let FieldArgs::Char { trim: slot, .. } = &mut self.args {
            *slot = Some(trim);
        }
        self
    }

    /// `size=...` (Char).
    pub fn size(mut self, size: i64) -> FieldDef {
        if let FieldArgs::Char { size: slot, .. } = &mut self.args {
            *slot = Some(size);
        }
        self
    }

    /// `sanitize=...` (Html).
    pub fn sanitize(mut self, sanitize: impl Into<SanitizeSpec>) -> FieldDef {
        if let FieldArgs::Html { sanitize: slot, .. } = &mut self.args {
            *slot = Some(sanitize.into());
        }
        self
    }

    /// `sanitize_*=...` / `strip_*=...` / `sanitize_output_method=...` (Html),
    /// set by parameter name.
    pub fn html_option(mut self, name: &str, value: bool) -> FieldDef {
        if let FieldArgs::Html {
            sanitize_overridable,
            sanitize_tags,
            sanitize_attributes,
            sanitize_style,
            sanitize_form,
            sanitize_conditional_comments,
            strip_style,
            strip_classes,
            ..
        } = &mut self.args
        {
            let slot = match name {
                "sanitize_overridable" => sanitize_overridable,
                "sanitize_tags" => sanitize_tags,
                "sanitize_attributes" => sanitize_attributes,
                "sanitize_style" => sanitize_style,
                "sanitize_form" => sanitize_form,
                "sanitize_conditional_comments" => sanitize_conditional_comments,
                "strip_style" => strip_style,
                "strip_classes" => strip_classes,
                _ => {
                    log::warn!("field {}: unknown html option {name:?}", self.name);
                    return self;
                }
            };
            *slot = Some(value);
        }
        self
    }

    /// `sanitize_output_method=...` (Html).
    pub fn sanitize_output_method(mut self, method: &str) -> FieldDef {
        if let FieldArgs::Html { sanitize_output_method: slot, .. } = &mut self.args {
            *slot = Some(method.to_string());
        }
        self
    }

    /// `selection_add=...` (Selection): extend the selection of an inherited
    /// field.
    pub fn selection_add(mut self, selection_add: Vec<(String, Option<String>)>) -> FieldDef {
        if let FieldArgs::Selection { selection_add: slot, .. } = &mut self.args {
            *slot = Some(selection_add);
        }
        self
    }

    /// `order_by_key=...` (Selection).
    pub fn order_by_key(mut self, order_by_key: bool) -> FieldDef {
        if let FieldArgs::Selection { order_by_key: slot, .. } = &mut self.args {
            *slot = Some(order_by_key);
        }
        self
    }

    /// `ondelete=...`: the deletion policy of a `Many2one` / `Many2many`
    /// comodel link, or the `{value: policy}` of a `Selection`.
    pub fn ondelete(mut self, ondelete: &str) -> FieldDef {
        match &mut self.args {
            FieldArgs::Many2one { ondelete: slot, .. }
            | FieldArgs::Many2many { ondelete: slot, .. } => *slot = Some(ondelete.to_string()),
            _ => {
                log::warn!("field {}: ondelete is not a parameter of type {}", self.name, self.ty.python_name());
            }
        }
        self
    }

    /// The `ondelete` of a `Selection`: `{value: policy}`.
    pub fn selection_ondelete(mut self, ondelete: Vec<(String, String)>) -> FieldDef {
        if let FieldArgs::Selection { ondelete: slot, .. } = &mut self.args {
            *slot = Some(ondelete);
        }
        self
    }

    /// `domain=...` (relational fields).
    pub fn domain(mut self, domain: impl Into<DomainSpec>) -> FieldDef {
        let new_domain = domain.into();
        match &mut self.args {
            FieldArgs::Many2one { domain, .. }
            | FieldArgs::One2many { domain, .. }
            | FieldArgs::Many2many { domain, .. } => *domain = new_domain,
            _ => log::warn!("field {}: domain is not a parameter of type {}", self.name, self.ty.python_name()),
        }
        self
    }

    /// `context=...` (relational fields).
    pub fn context(mut self, context: Object) -> FieldDef {
        match &mut self.args {
            FieldArgs::Many2one { context: slot, .. }
            | FieldArgs::One2many { context: slot, .. }
            | FieldArgs::Many2many { context: slot, .. } => *slot = Some(context),
            _ => log::warn!("field {}: context is not a parameter of type {}", self.name, self.ty.python_name()),
        }
        self
    }

    /// `check_company=...` (relational fields).
    pub fn check_company(mut self, check_company: bool) -> FieldDef {
        match &mut self.args {
            FieldArgs::Many2one { check_company: slot, .. }
            | FieldArgs::One2many { check_company: slot, .. }
            | FieldArgs::Many2many { check_company: slot, .. } => *slot = Some(check_company),
            _ => log::warn!("field {}: check_company is not a parameter of type {}", self.name, self.ty.python_name()),
        }
        self
    }

    /// `bypass_search_access=...` (relational fields).
    pub fn bypass_search_access(mut self, bypass: bool) -> FieldDef {
        match &mut self.args {
            FieldArgs::Many2one { bypass_search_access: slot, .. }
            | FieldArgs::One2many { bypass_search_access: slot, .. }
            | FieldArgs::Many2many { bypass_search_access: slot, .. } => *slot = Some(bypass),
            _ => log::warn!("field {}: bypass_search_access is not a parameter of type {}", self.name, self.ty.python_name()),
        }
        self
    }

    /// `delegate=True` (Many2one): the field implements `_inherits` delegation.
    pub fn delegate(mut self) -> FieldDef {
        if let FieldArgs::Many2one { delegate, .. } = &mut self.args {
            *delegate = Some(true);
        }
        self
    }

    /// `inverse_name=...` (One2many).
    pub fn inverse_name(mut self, inverse_name: &str) -> FieldDef {
        if let FieldArgs::One2many { inverse_name: slot, .. } = &mut self.args {
            *slot = Some(inverse_name.to_string());
        }
        self
    }

    /// `relation=...` (Many2many).
    pub fn relation(mut self, relation: &str) -> FieldDef {
        if let FieldArgs::Many2many { relation: slot, .. } = &mut self.args {
            *slot = Some(relation.to_string());
        }
        self
    }

    /// `column1=...` (Many2many).
    pub fn column1(mut self, column1: &str) -> FieldDef {
        if let FieldArgs::Many2many { column1: slot, .. } = &mut self.args {
            *slot = Some(column1.to_string());
        }
        self
    }

    /// `column2=...` (Many2many).
    pub fn column2(mut self, column2: &str) -> FieldDef {
        if let FieldArgs::Many2many { column2: slot, .. } = &mut self.args {
            *slot = Some(column2.to_string());
        }
        self
    }

    /// `attachment=...` (Binary, Image): store the value in `ir.attachment`.
    pub fn attachment(mut self, attachment: bool) -> FieldDef {
        match &mut self.args {
            FieldArgs::Binary { attachment: slot } => *slot = Some(attachment),
            FieldArgs::Image { attachment: slot, .. } => *slot = Some(attachment),
            _ => {}
        }
        self
    }

    /// `max_width=...` / `max_height=...` (Image), by parameter name.
    pub fn image_option(mut self, name: &str, value: i64) -> FieldDef {
        if let FieldArgs::Image { max_width, max_height, verify_resolution: _, .. } = &mut self.args {
            let slot = match name {
                "max_width" => max_width,
                "max_height" => max_height,
                _ => {
                    log::warn!("field {}: unknown image option {name:?}", self.name);
                    return self;
                }
            };
            *slot = Some(value);
        }
        self
    }

    /// `verify_resolution=False` (Image).
    pub fn verify_resolution(mut self, verify_resolution: bool) -> FieldDef {
        if let FieldArgs::Image { verify_resolution: slot, .. } = &mut self.args {
            *slot = Some(verify_resolution);
        }
        self
    }

    /// `model_field=...` (Many2oneReference).
    pub fn model_field(mut self, model_field: &str) -> FieldDef {
        if let FieldArgs::Many2oneReference { model_field: slot } = &mut self.args {
            *slot = Some(model_field.to_string());
        }
        self
    }

    /// `definition=...` (Properties).
    pub fn definition(mut self, definition: &str) -> FieldDef {
        if let FieldArgs::Properties { definition: slot } = &mut self.args {
            *slot = Some(definition.to_string());
        }
        self
    }

    //
    // Base field setup — the common part of `Field.__set_name__` /
    // `_get_attrs` / `_setup_attrs__` (fields.py:440-547).
    //

    /// `_setup_attrs__(model_class, name)`: initialize the field parameter
    /// attributes — the derivations that do not depend on other models.
    ///
    /// The merging of field overrides (`_base_fields__` in Python) is done by
    /// the registry composition (unit orm-registry), which calls this after
    /// applying the earlier definitions' parameters.
    pub fn setup_attrs(&mut self, model_name: &str, name: &str) {
        self.model_name = model_name.to_string();
        self.name = name.to_string();

        if name == "state" {
            // by default, `state` fields should be reset on copy
            if self.copy.is_none() {
                self.copy = Some(false);
            }
        }

        if self.compute_sql.is_some() {
            if self.compute.is_none() {
                log::warn!("compute_sql attribute makes sense only if {} is a computed field", self.display_name());
            }
            if self.compute_sudo.is_none() {
                log::warn!("compute_sql requires an explicit compute_sudo parameter on {}", self.display_name());
            }
        }

        if self.related.is_some() {
            if self.compute.is_some() {
                log::warn!("Field {}.{} is both compute and related. Set one of them to None.", model_name, name);
                self.compute = None;
            }
            // by default, related fields are not stored, computed in
            // superuser mode, not copied and readonly
            if self.store.is_none() {
                self.store = Some(false);
            }
            if self.compute_sudo.is_none() {
                self.compute_sudo = Some(self.related_sudo.unwrap_or(true));
            }
            if self.copy.is_none() {
                self.copy = Some(false);
            }
            if self.readonly.is_none() {
                self.readonly = Some(true);
            }
        } else if self.compute.is_some() {
            // by default, computed fields are not stored, computed in
            // superuser mode if stored, not copied (unless stored and
            // explicitly not readonly), and readonly (unless inversible)
            let store = self.store.unwrap_or(false);
            if self.store.is_none() {
                self.store = Some(false);
            }
            if self.compute_sudo.is_none() {
                self.compute_sudo = Some(store);
            }
            if !(store && self.readonly == Some(false)) && self.copy.is_none() {
                self.copy = Some(false);
            }
            if self.readonly.is_none() {
                self.readonly = Some(self.inverse.is_none());
            }
        } else if self.store.is_none() {
            // Python: `Field.store` is True by default (fields.py:289); only
            // the computed and related fields default to False above. The
            // flag is made concrete here, so that "stored" reads the same
            // everywhere (`store == Some(true)` and `store.unwrap_or(true)`).
            self.store = Some(true);
        }

        if self.precompute == Some(true) {
            if self.compute.is_none() && self.related.is_none() {
                log::warn!("precompute attribute doesn't make any sense on non computed field {model_name}.{name}");
                self.precompute = Some(false);
            } else if self.store != Some(true) {
                log::warn!("precompute attribute has no impact on non stored field {model_name}.{name}");
                self.precompute = Some(false);
            }
        }

        if self.company_dependent {
            if self.required == Some(true) {
                log::warn!("company_dependent field {model_name}.{name} cannot be required");
            }
            if self.copy.is_none() {
                self.copy = Some(false);
            }
            // speed up search and on delete
            if self.index.is_none() {
                self.index = Some(IndexSpec::BTreeNotNull);
            }
            // Python sets the prefetch group 'company_dependent'; the port
            // only keeps the boolean part of the prefetch (see the status
            // file)
            if self.prefetch.is_none() {
                self.prefetch = Some(true);
            }
            if self.depends_context.is_none() {
                self.depends_context = Some(vec!["company".to_string()]);
            }
        }

        // `_depends` / `_depends_context` are already the stored form.

        // prefetch only stored, column, non-manual fields; the class default
        // is True (Python `prefetch: bool | str = True`)
        if self.prefetch.is_none() {
            self.prefetch = Some(true);
        }
        if self.store != Some(true) || self.column_type().is_none() || self.manual {
            self.prefetch = Some(false);
        }

        if self.string.is_none() && self.related.is_none() {
            // related fields get their string from their parent field
            self.string = Some(py_title(&field_string_stem(name).replace('_', " ")));
        }

        // fields_numeric.py: the class default aggregator of Integer / Float /
        // Monetary is 'sum'; Integer._get_attrs (fields_numeric.py:25) gives
        // sequence fields no aggregator
        if self.aggregator.is_none() {
            match self.ty {
                FieldType::Integer if self.name == "sequence" => {}
                FieldType::Integer | FieldType::Float | FieldType::Monetary => {
                    self.aggregator = Some("sum".to_string());
                }
                _ => {}
            }
        }

        // fields_textual.py BaseString.setup_related (fields_textual.py:50):
        // a translated stored related field is not computed correctly in all
        // languages
        if self.related.is_some() && self.store == Some(true) && self.is_translated() {
            log::warn!(
                "Translated stored related field ({}) will not be computed correctly in all languages",
                self.display_name()
            );
        }

        // fields_textual.py Html._get_attrs (fields_textual.py:623): the
        // 'email_outgoing' sanitize shortcut, and the html_translate rule
        if let FieldArgs::Html {
            translate,
            sanitize,
            sanitize_tags,
            sanitize_attributes,
            sanitize_conditional_comments,
            sanitize_output_method,
            ..
        } = &mut self.args
        {
            if *sanitize == Some(SanitizeSpec::EmailOutgoing) {
                // Shortcut for common sanitize options: outgoing and incoming
                // emails should not be sanitized with the same options.
                *sanitize = Some(SanitizeSpec::Bool(true));
                if sanitize_tags.is_none() {
                    *sanitize_tags = Some(false);
                }
                if sanitize_attributes.is_none() {
                    *sanitize_attributes = Some(false);
                }
                if sanitize_conditional_comments.is_none() {
                    *sanitize_conditional_comments = Some(false);
                }
                if sanitize_output_method.is_none() {
                    *sanitize_output_method = Some("html".to_string());
                }
            } else if matches!(translate, Some(TranslateSpec::Bool(true))) && sanitize.map_or(true, |s| s == SanitizeSpec::Bool(true)) {
                // Translated sanitized html fields must use html_translate or
                // a callable (odoo.tools.translate is not ported yet): the
                // port keeps whole-value translation and warns
                log::warn!(
                    "field {model_name}.{name}: translated sanitized html fields must use html_translate, which is not ported yet; keeping whole-value translation"
                );
            }
        }
    }

    /// Whether the parameter name is valid for this field (Python:
    /// `model._valid_field_parameter(field, name)` combined with the
    /// per-type `hasattr(field, key)` checks): a base parameter, a
    /// type-specific parameter, or `related_sudo`.
    pub fn valid_field_parameter(&self, name: &str) -> bool {
        BASE_FIELD_PARAMETERS.contains(&name) || FieldArgs::valid_keys(&self.ty).contains(&name)
    }

    /// Whether `@constrains` accepts the field: stored, with an inverse, or
    /// inherited (models.py:573).
    pub fn is_writeable_for_constrains(&self) -> bool {
        self.store == Some(true) || self.inverse.is_some() || self.inherited
    }

    /// The comodel of a relational field (`comodel_name`).
    pub fn comodel(&self) -> Option<&str> {
        self.args.comodel()
    }

    /// Whether the field is translated (Python `field.translate` truthy) —
    /// the `translate` parameter of the string fields.
    pub fn is_translated(&self) -> bool {
        match &self.args {
            FieldArgs::Char { translate, .. } | FieldArgs::Text { translate } | FieldArgs::Html { translate, .. } => {
                match translate {
                    Some(TranslateSpec::Bool(true)) | Some(TranslateSpec::Callable(_)) => true,
                    _ => false,
                }
            }
            _ => false,
        }
    }

    /// `column_type` (fields.py:889): the database column type of the field,
    /// `None` when the field has no column (non-stored relational fields,
    /// attached binaries...). Company-dependent and translated fields are
    /// stored as jsonb.
    pub fn column_type(&self) -> Option<ColumnType> {
        if self.company_dependent || self.is_translated() {
            return Some(ColumnType::new("jsonb", "jsonb"));
        }
        match &self.ty {
            FieldType::Id | FieldType::Integer | FieldType::Many2one | FieldType::Many2oneReference => {
                Some(ColumnType::new("int4", "int4"))
            }
            FieldType::Float => match self.float_digits() {
                // FLOAT8 is the default when there is no precision
                Some(_) => Some(ColumnType::new("numeric", "numeric")),
                None => Some(ColumnType::new("float8", "double precision")),
            },
            FieldType::Monetary => Some(ColumnType::new("numeric", "numeric")),
            FieldType::Char => {
                let spec = match self.char_size() {
                    Some(size) if size > 0 => format!("varchar({size})"),
                    _ => "varchar".to_string(),
                };
                Some(ColumnType::new("varchar", &spec))
            }
            FieldType::Text | FieldType::Html => Some(ColumnType::new("text", "text")),
            FieldType::Selection => Some(ColumnType::new("varchar", "varchar")),
            FieldType::Date => Some(ColumnType::new("date", "date")),
            FieldType::Datetime => Some(ColumnType::new("timestamp", "timestamp")),
            FieldType::Boolean => Some(ColumnType::new("bool", "bool")),
            FieldType::Json => Some(ColumnType::new("jsonb", "jsonb")),
            FieldType::Reference => Some(ColumnType::new("varchar", "varchar")),
            FieldType::Binary | FieldType::Image => {
                let attachment = match &self.args {
                    FieldArgs::Binary { attachment } | FieldArgs::Image { attachment, .. } => {
                        attachment.unwrap_or(true)
                    }
                    _ => true,
                };
                if attachment {
                    None
                } else {
                    Some(ColumnType::new("bytea", "bytea"))
                }
            }
            FieldType::Properties | FieldType::PropertiesDefinition => Some(ColumnType::new("jsonb", "jsonb")),
            FieldType::One2many | FieldType::Many2many => None,
        }
    }

    /// The `digits` parameter of a Float, if any.
    fn float_digits(&self) -> Option<&FloatDigits> {
        match &self.args {
            FieldArgs::Float { digits, .. } => digits.as_ref(),
            _ => None,
        }
    }

    /// The `size` parameter of a Char, if any.
    fn char_size(&self) -> Option<i64> {
        match &self.args {
            FieldArgs::Char { size, .. } => *size,
            _ => None,
        }
    }

    //
    // Dependencies (fields.py:599).
    //

    /// `get_depends(model)`: the field's dependencies and cache dependencies.
    ///
    /// The Python ``model`` argument (a recordset) is replaced by the
    /// composed class and the registry, which is what the port needs to walk
    /// the related chain and to resolve the compute methods.
    pub fn get_depends(&self, class: &ModelClass, registry: &Registry) -> OdooResult<(Vec<String>, Vec<String>)> {
        // fields_textual.py BaseString.get_depends (fields_textual.py:55):
        // translated stored fields cannot depend on context
        let translated_stored = self.is_translated() && self.store == Some(true);
        let mut result = self.get_depends_base(class, registry)?;
        if translated_stored {
            if !result.1.is_empty() {
                log::warn!("Translated stored fields ({}) cannot depend on context", self.display_name());
            }
            result.1 = Vec::new();
        }
        // fields_textual.py Char.get_depends (fields_textual.py:560):
        // display_name may depend on context['lang'] (`test_lp1071710`)
        result.1 = crate::fields_textual::char_get_depends(self, class, result.1);
        Ok(result)
    }

    /// The base `Field.get_depends` (fields.py:599).
    fn get_depends_base(&self, class: &ModelClass, registry: &Registry) -> OdooResult<(Vec<String>, Vec<String>)> {
        // the parameter 'depends' has priority over 'depends' on compute
        if let Some(depends) = &self.depends {
            return Ok((depends.clone(), self.depends_context.clone().unwrap_or_default()));
        }

        if let Some(related) = &self.related {
            let depends_context = match &self.depends_context {
                Some(depends_context) => depends_context.clone(),
                None => {
                    // the context dependencies of the fields along the chain
                    let mut depends_context = Vec::new();
                    let mut model_name = self.model_name.clone();
                    for field_name in related.split('.') {
                        let field_class = registry.get_model(&model_name)?;
                        let field = field_class
                            .field(field_name)
                            .ok_or_else(|| {
                                OdooError::internal(format!(
                                    "Field {field_name} referenced in related field definition {} does not exist.",
                                    self.display_name(),
                                ))
                            })?;
                        depends_context.extend(field.get_depends(&field_class, registry)?.1);
                        match field.comodel() {
                            Some(comodel) => model_name = comodel.to_string(),
                            None => break,
                        }
                    }
                    unique_strings(depends_context)
                }
            };
            return Ok((vec![related.clone()], depends_context));
        }

        // the dependencies of the compute methods
        let mut depends = Vec::new();
        let mut depends_context = self.depends_context.clone().unwrap_or_default();
        if let Some(compute) = &self.compute {
            match compute {
                // Python: `funcs = resolve_mro(model, self.compute, callable)`
                // — all the implementations of the method, most-derived
                // first; collect depends and depends_context from each
                MethodSpec::Name(name) => {
                    if let Some(chain) = class.method_chain(name) {
                        for index in 0..chain.len() {
                            let method = chain.get(index).expect("index in range");
                            depends.extend(method.flags.depends.iter().cloned());
                            depends_context.extend(method.flags.depends_context.iter().cloned());
                        }
                    }
                }
                MethodSpec::Closure(_) | MethodSpec::Default(_) | MethodSpec::Static(_) => {}
            }
        }
        Ok((depends, unique_strings(depends_context)))
    }

    /// `str(field)`: `model.field`, or the class name when unnamed.
    pub fn display_name(&self) -> String {
        if self.name.is_empty() {
            return format!("odoo_orm::fields::{}", self.ty.python_name());
        }
        format!("{}.{}", self.model_name, self.name)
    }

    //
    // Value conversions — dispatched per type to fields_numeric.rs /
    // fields_textual.rs / ... (units orm-fields-1/2); the base `Field`
    // implementations (the `super()` of the per-type overrides) are the free
    // functions `base_convert_*` below.
    //

    /// `convert_to_column(value, record, values=None, validate=True)`: convert
    /// to the SQL column format.
    pub async fn convert_to_column(&self, value: &Value, recs: &Records, validate: bool) -> OdooResult<Value> {
        match self.ty {
            FieldType::Id => crate::fields_misc::id_convert_to_column(self, value, recs).await,
            FieldType::Boolean => crate::fields_misc::boolean_convert_to_column(self, value, recs).await,
            FieldType::Integer | FieldType::Many2oneReference => {
                crate::fields_numeric::integer_convert_to_column(self, value, recs).await
            }
            FieldType::Float => crate::fields_numeric::float_convert_to_column(self, value, recs).await,
            // Monetary inherits the Float conversion (`self._digits` is None)
            FieldType::Monetary => crate::fields_numeric::float_convert_to_column(self, value, recs).await,
            FieldType::Json => crate::fields_misc::json_convert_to_column(self, value, recs, validate).await,
            FieldType::Char | FieldType::Text | FieldType::Html => {
                crate::fields_textual::base_string_convert_to_column(self, value, recs, validate).await
            }
            FieldType::Selection => crate::fields_selection::selection_convert_to_column(self, value, recs, validate).await,
            FieldType::Date => crate::fields_temporal::date_convert_to_column(self, value, recs, validate).await,
            FieldType::Datetime => crate::fields_temporal::datetime_convert_to_column(self, value, recs, validate).await,
            FieldType::Reference => crate::fields_reference::reference_convert_to_column(self, value, recs).await,
            // unit orm-fields-2: Many2one has its own conversion; the x2many
            // fields have no column, so a column write is refused (Python
            // never calls this on them); Binary/Image/Properties definitions
            // convert to jsonb/bytea parameters
            FieldType::Many2one | FieldType::One2many | FieldType::Many2many => {
                crate::fields_relational::convert_to_column(self, value, recs, validate).await
            }
            FieldType::Binary | FieldType::Image => {
                crate::fields_binary::convert_to_column(self, value, recs, validate).await
            }
            FieldType::Properties | FieldType::PropertiesDefinition => {
                crate::fields_properties::convert_to_column(self, value, recs, validate).await
            }
        }
    }

    /// `convert_to_cache(value, records, validate=True)`: convert to the
    /// cache format.
    pub async fn convert_to_cache(&self, value: &Value, recs: &Records, validate: bool) -> OdooResult<Value> {
        match self.ty {
            FieldType::Boolean => crate::fields_misc::boolean_convert_to_cache(self, value, recs, validate).await,
            FieldType::Integer | FieldType::Many2oneReference => {
                crate::fields_numeric::integer_convert_to_cache(self, value, recs, validate).await
            }
            FieldType::Float => crate::fields_numeric::float_convert_to_cache(self, value, recs, validate).await,
            FieldType::Monetary => crate::fields_numeric::monetary_convert_to_cache(self, value, recs, validate).await,
            FieldType::Json => crate::fields_misc::json_convert_to_cache(self, value, recs, validate).await,
            FieldType::Char | FieldType::Text | FieldType::Html => {
                crate::fields_textual::base_string_convert_to_cache(self, value, recs, validate).await
            }
            FieldType::Selection => crate::fields_selection::selection_convert_to_cache(self, value, recs, validate).await,
            FieldType::Date => crate::fields_temporal::date_convert_to_cache(self, value, recs, validate).await,
            FieldType::Datetime => crate::fields_temporal::datetime_convert_to_cache(self, value, recs, validate).await,
            FieldType::Reference => crate::fields_reference::reference_convert_to_cache(self, value, recs, validate).await,
            FieldType::Id => base_convert_to_cache(self, value, recs, validate).await,
            // unit orm-fields-2
            FieldType::Many2one | FieldType::One2many | FieldType::Many2many => {
                crate::fields_relational::convert_to_cache(self, value, recs, validate).await
            }
            FieldType::Binary | FieldType::Image => {
                crate::fields_binary::convert_to_cache(self, value, recs, validate).await
            }
            FieldType::Properties | FieldType::PropertiesDefinition => {
                crate::fields_properties::convert_to_cache(self, value, recs, validate).await
            }
        }
    }

    /// `convert_to_record(value, record)`: convert from the cache format to
    /// the record format.
    pub async fn convert_to_record(&self, value: &Value, recs: &Records) -> OdooResult<Value> {
        match self.ty {
            FieldType::Integer => crate::fields_numeric::integer_convert_to_record(self, value, recs).await,
            FieldType::Float => crate::fields_numeric::float_convert_to_record(self, value, recs).await,
            FieldType::Monetary => crate::fields_numeric::monetary_convert_to_record(self, value, recs).await,
            FieldType::Json => crate::fields_misc::json_convert_to_record(self, value, recs).await,
            FieldType::Char | FieldType::Text | FieldType::Html => {
                crate::fields_textual::base_string_convert_to_record(self, value, recs).await
            }
            FieldType::Reference => crate::fields_reference::reference_convert_to_record(self, value, recs).await,
            // unit orm-fields-2 (see convert_to_column)
            FieldType::Many2one | FieldType::One2many | FieldType::Many2many => {
                crate::fields_relational::convert_to_record(self, value, recs).await
            }
            FieldType::Binary | FieldType::Image => {
                crate::fields_binary::convert_to_record(self, value, recs).await
            }
            FieldType::Properties | FieldType::PropertiesDefinition => {
                crate::fields_properties::convert_to_record(self, value, recs).await
            }
            // Many2oneReference inherits the Integer conversion
            // (`value or 0`); the other types inherit the base conversion
            _ => base_convert_to_record(self, value, recs).await,
        }
    }

    /// `sql_column_type` (fields.py:899): the column type used for casting
    /// into the field's type — `SQL.identifier(ident)` of its column type.
    pub fn sql_column_type(&self) -> OdooResult<odoo_tools::sql::SQL> {
        let ident = self
            .column_type()
            .map(|column_type| column_type.ident)
            .ok_or_else(|| OdooError::internal(format!("{} has no column type", self.display_name())))?;
        odoo_tools::sql::SQL::identifier(&ident)
    }

    /// `get_company_dependent_fallback(records)` (fields.py:914): the value a
    /// company-dependent field takes when the record has no value for the
    /// company — the model default of `ir.default` for the current company,
    /// in the record format.
    pub async fn get_company_dependent_fallback(&self, records: &Records) -> OdooResult<Value> {
        assert!(
            self.company_dependent,
            "get_company_dependent_fallback() on a field that is not company-dependent"
        );
        // Python: records.env['ir.default'].with_user(SUPERUSER_ID)
        //        .with_company(records.env.company)._get_model_defaults(records._name).get(self.name)
        let company = records.env().company().await?;
        let defaults = records
            .env()
            .try_model("ir.default")?
            .sudo(true)
            .with_company(&company)
            .await?
            .call("_get_model_defaults", &[Value::from(self.model_name.as_str())], &Object::new())
            .await?;
        let fallback = match defaults {
            Ret::Value(defaults) => defaults.get(self.name.as_str()).cloned().unwrap_or(Value::Null),
            _ => Value::Null,
        };
        let fallback = self.convert_to_cache(&fallback, records, false).await?;
        self.convert_to_record(&fallback, records).await
    }

    /// `convert_to_write(value, record)`: convert from any format to the
    /// format of `write()`.
    pub async fn convert_to_write(&self, value: &Value, recs: &Records) -> OdooResult<Value> {
        match self.ty {
            FieldType::Monetary => crate::fields_numeric::monetary_convert_to_write(self, value, recs).await,
            FieldType::Char | FieldType::Text | FieldType::Html => {
                crate::fields_textual::base_string_convert_to_write(self, value, recs).await
            }
            // unit orm-fields-2 (see convert_to_column)
            FieldType::Many2one | FieldType::One2many | FieldType::Many2many => {
                crate::fields_relational::convert_to_write(self, value, recs).await
            }
            FieldType::Binary | FieldType::Image => {
                crate::fields_binary::convert_to_write(self, value, recs).await
            }
            FieldType::Properties | FieldType::PropertiesDefinition => {
                crate::fields_properties::convert_to_write(self, value, recs).await
            }
            _ => {
                // base Field.convert_to_write (fields.py:1206)
                let cache_value = self.convert_to_cache(value, recs, false).await?;
                let record_value = self.convert_to_record(&cache_value, recs).await?;
                self.convert_to_read(&record_value, recs, true).await
            }
        }
    }

    /// `convert_to_read(value, record, use_display_name=True)`: convert to
    /// the format readable by the client.
    pub async fn convert_to_read(&self, value: &Value, recs: &Records, use_name_get: bool) -> OdooResult<Value> {
        match self.ty {
            FieldType::Integer => crate::fields_numeric::integer_convert_to_read(self, value, recs, use_name_get).await,
            FieldType::Monetary => crate::fields_numeric::monetary_convert_to_read(self, value, recs, use_name_get).await,
            FieldType::Reference => crate::fields_reference::reference_convert_to_read(self, value, recs, use_name_get).await,
            // unit orm-fields-2 (see convert_to_column)
            FieldType::Many2one | FieldType::One2many | FieldType::Many2many => {
                crate::fields_relational::convert_to_read(self, value, recs, use_name_get).await
            }
            FieldType::Binary | FieldType::Image => {
                crate::fields_binary::convert_to_read(self, value, recs, use_name_get).await
            }
            FieldType::Properties | FieldType::PropertiesDefinition => {
                crate::fields_properties::convert_to_read(self, value, recs, use_name_get).await
            }
            _ => base_convert_to_read(self, value, recs, use_name_get).await,
        }
    }

    /// `convert_to_export(value, record)`: convert to the export format.
    pub async fn convert_to_export(&self, value: &Value, recs: &Records) -> OdooResult<Value> {
        match self.ty {
            FieldType::Integer | FieldType::Many2oneReference => {
                crate::fields_numeric::integer_convert_to_export(self, value, recs).await
            }
            FieldType::Float => crate::fields_numeric::float_convert_to_export(self, value, recs).await,
            FieldType::Monetary => crate::fields_numeric::monetary_convert_to_export(self, value, recs).await,
            FieldType::Boolean => crate::fields_misc::boolean_convert_to_export(self, value, recs).await,
            FieldType::Json => crate::fields_misc::json_convert_to_export(self, value, recs).await,
            FieldType::Selection => crate::fields_selection::selection_convert_to_export(self, value, recs).await,
            FieldType::Date => crate::fields_temporal::date_convert_to_export(self, value, recs).await,
            FieldType::Datetime => crate::fields_temporal::datetime_convert_to_export(self, value, recs).await,
            FieldType::Reference => crate::fields_reference::reference_convert_to_export(self, value, recs).await,
            // unit orm-fields-2 (see convert_to_column)
            FieldType::Many2one | FieldType::One2many | FieldType::Many2many => {
                crate::fields_relational::convert_to_export(self, value, recs).await
            }
            FieldType::Binary | FieldType::Image => {
                crate::fields_binary::convert_to_export(self, value, recs).await
            }
            FieldType::Properties | FieldType::PropertiesDefinition => {
                crate::fields_properties::convert_to_export(self, value, recs).await
            }
            _ => base_convert_to_export(self, value, recs).await,
        }
    }

    /// `convert_to_display_name(value, record)`: convert to a suitable
    /// display name.
    pub async fn convert_to_display_name(&self, value: &Value, recs: &Records) -> OdooResult<Value> {
        match self.ty {
            FieldType::Date => crate::fields_temporal::date_convert_to_display_name(self, value, recs).await,
            FieldType::Datetime => crate::fields_temporal::datetime_convert_to_display_name(self, value, recs).await,
            FieldType::Reference => crate::fields_reference::reference_convert_to_display_name(self, value, recs).await,
            // unit orm-fields-2: only the relational fields override it —
            // Many2one gives the comodel display name, the x2many fields
            // refuse (Python raises NotImplementedError); the other types
            // inherit the base conversion
            FieldType::Many2one | FieldType::One2many | FieldType::Many2many => {
                crate::fields_relational::convert_to_display_name(self, value, recs).await
            }
            _ => base_convert_to_display_name(self, value, recs).await,
        }
    }

    /// `update_db(model, columns)`: update the schema of the model to
    /// implement this field; returns whether the schema changed.
    pub async fn update_db(&self, model: &Records, columns: &Object) -> OdooResult<bool> {
        let column = columns.get(&self.name).cloned();
        // Id.update_db: pass — this column is created with the table
        if self.ty == FieldType::Id {
            return crate::fields_misc::id_update_db(self, model, columns).await;
        }
        // create/update the column (fields.py:1246); the index is managed by
        // registry.check_indexes()
        let mut changed = match self.ty {
            FieldType::Char | FieldType::Text | FieldType::Html => {
                // base Field.update_db_column + Char.update_db_column +
                // BaseString._convert_db_column
                crate::fields_textual::base_string_update_db_column(self, model, column.as_ref()).await?
            }
            // Binary.update_db (fields_binary.py:56): attached binaries have
            // no column — initialize the records with the default; the
            // column binaries fall through to the base machinery. The
            // Properties fields have no per-type update_db in Python (jsonb
            // columns): base machinery as well.
            FieldType::Binary | FieldType::Image if crate::fields_binary::is_attachment(self) => {
                crate::fields_binary::update_db(self, model, columns).await?
            }
            // the relational overrides (fields_relational.py:293/:964/:1374)
            FieldType::Many2one | FieldType::One2many | FieldType::Many2many => {
                crate::fields_relational::update_db(self, model, columns).await?
            }
            FieldType::Properties | FieldType::PropertiesDefinition => {
                self.update_db_column_generic(model, column.as_ref()).await?
            }
            _ => self.update_db_column_generic(model, column.as_ref()).await?,
        };
        changed = self.update_db_null_handling(model, column.as_ref(), changed).await?;
        Ok(changed)
    }

    /// The tail of `Field.update_db` (fields.py:1248-1279): the initialization
    /// of the values of a new column, and the NOT NULL constraint. The
    /// relational `update_db` overrides call it too (they only wrap the
    /// column machinery in Python).
    pub(crate) async fn update_db_null_handling(
        &self,
        model: &Records,
        column: Option<&Value>,
        mut changed: bool,
    ) -> OdooResult<bool> {
        // initialization of values and null handling (fields.py:1248)
        let has_notnull = column
            .and_then(Value::as_object)
            .map(|c| c.get("is_nullable").and_then(Value::as_str) == Some("NO"))
            .unwrap_or(false);
        // Python: `if not column or (self.required and not has_notnull):
        // self._init_column_data(model)` — the value initialization of a new
        // column (fields.py:1299) is not ported yet (no `init_storage`
        // parameter on `FieldDef`, and the default/compute fill needs the
        // insert machinery)
        if column.is_none() || (self.required == Some(true) && !has_notnull) {
            todo!("TODO(port): fields.py:1253 calls Field._init_column_data (fields.py:1299, the value initialization of a new column) — not ported yet")
        }
        if self.required == Some(true) && !has_notnull {
            // _init_column_data may delay computations in post-init phase
            // (fields.py:1256): the NOT NULL constraint is added in the
            // registry's post-init phase, after the values are initialized.
            // At that time the model's fields may have been reset, so the
            // field is re-read from the class.
            let env = model.env().clone();
            let model_name = model.model_name().to_string();
            let name = self.name.clone();
            model.env().registry().post_init(Arc::new(move || {
                let env = env.clone();
                let model_name = model_name.clone();
                let name = name.clone();
                Box::pin(async move {
                    let model = env.model(&model_name);
                    let field = model.class().get_field(&name)?;
                    if field.required != Some(true) || field.store != Some(true) {
                        return Ok(());
                    }
                    if field.compute.is_some() {
                        let query = crate::query::Query::new(Some(&model.sudo(true)), None, None)?;
                        let sql_field = query.table().get_field_sql(&field.name).await?;
                        query.add_where(odoo_tools::sql::SQL::format(
                            "%s IS NULL",
                            [odoo_tools::sql::SqlArg::Sql(sql_field)],
                        )?)?;
                        let rows = env.execute_query(&query.select(&[])?).await?;
                        let ids = rows
                            .iter()
                            .map(|row| {
                                row[0].to_i64().ok_or_else(|| {
                                    OdooError::internal("non-integer id in the NULL records query")
                                })
                            })
                            .collect::<OdooResult<Vec<i64>>>()?;
                        env.add_to_compute(&field_key(model.model_name(), &field.name), &model.browse(ids))?;
                    }
                    // flush the values before adding the NOT NULL constraint
                    model.flush_model(Some(&[field.name.as_str()])).await?;
                    let table = model.class().table();
                    let cr = env.cr();
                    let key = format!("add_not_null:{table}:{}", field.name);
                    let table_for_fn = table.clone();
                    let column_for_fn = field.name.clone();
                    env.registry()
                        .post_constraint(
                            &cr,
                            Arc::new(move |cr: Cursor| {
                                let table = table_for_fn.clone();
                                let column = column_for_fn.clone();
                                Box::pin(async move { odoo_tools::sql::set_not_null(&cr, &table, &column).await })
                                    as BoxFuture<'static, OdooResult<()>>
                            }),
                            &key,
                        )
                        .await
                }) as BoxFuture<'static, OdooResult<()>>
            }));
            changed = true;
        } else if self.required != Some(true) && has_notnull {
            odoo_tools::sql::drop_not_null(model.env().cr(), &model.class().table(), &self.name).await?;
            changed = true;
        }
        Ok(changed)
    }

    /// The generic `Field.update_db_column` (fields.py:1281) plus the base
    /// `_convert_db_column` (fields.py:1295): create the column when missing,
    /// convert it when the database type differs.
    pub(crate) async fn update_db_column_generic(&self, model: &Records, column: Option<&Value>) -> OdooResult<bool> {
        let column_type = self.column_type().ok_or_else(|| {
            OdooError::internal(format!("override missing of update_db for {}", self.ty.python_name()))
        })?;
        let table = model.class().table();
        match column {
            None => {
                // the column does not exist, create it
                odoo_tools::sql::create_column(
                    model.env().cr(),
                    &table,
                    &self.name,
                    odoo_tools::sql::StrOrSql::from(column_type.spec.clone()),
                    self.string.as_deref(),
                )
                .await?;
                Ok(true)
            }
            Some(column) => {
                if column.get("udt_name").and_then(Value::as_str) == Some(column_type.ident.as_str()) {
                    return Ok(false);
                }
                // base Field._convert_db_column: convert the column to the
                // type of the field
                odoo_tools::sql::convert_column(
                    model.env().cr(),
                    &table,
                    &self.name,
                    odoo_tools::sql::StrOrSql::from(column_type.spec.clone()),
                )
                .await?;
                Ok(true)
            }
        }
    }
}

/// The shape of an `expression_getter` result (fields.py:1558): a callable
/// `record -> value`.
pub type ExpressionGetter = Arc<dyn for<'a> Fn(&'a Records) -> BoxedFieldFuture<'a, Value> + Send + Sync>;

/// The base `Field.convert_to_column` (fields.py:1121).
pub async fn base_convert_to_column(_field: &FieldDef, value: &Value, _recs: &Records) -> OdooResult<Value> {
    if value.is_null() || matches!(value, Value::Bool(false)) {
        return Ok(Value::Null);
    }
    if let Some(s) = value.as_str() {
        return Ok(Value::Str(s.to_string()));
    }
    if let Some(bytes) = value.as_binary() {
        return String::from_utf8(bytes.to_vec())
            .map(Value::Str)
            .map_err(|_| OdooError::internal("'utf-8' codec can't decode the bytes value"));
    }
    Ok(Value::Str(value.to_string()))
}

/// The base `Field.convert_to_cache` (fields.py:1186): the value as is.
pub async fn base_convert_to_cache(_field: &FieldDef, value: &Value, _recs: &Records, _validate: bool) -> OdooResult<Value> {
    Ok(value.clone())
}

/// The base `Field.convert_to_record` (fields.py:1188): `False` when the
/// value is `None`.
pub async fn base_convert_to_record(_field: &FieldDef, value: &Value, _recs: &Records) -> OdooResult<Value> {
    if value.is_null() {
        Ok(Value::Bool(false))
    } else {
        Ok(value.clone())
    }
}

/// The base `Field.convert_to_read` (fields.py:1195): `False` when the value
/// is `None`.
pub async fn base_convert_to_read(_field: &FieldDef, value: &Value, _recs: &Records, _use_name_get: bool) -> OdooResult<Value> {
    if value.is_null() {
        Ok(Value::Bool(false))
    } else {
        Ok(value.clone())
    }
}

/// The base `Field.convert_to_export` (fields.py:1214): `''` when the value
/// is falsy.
pub async fn base_convert_to_export(_field: &FieldDef, value: &Value, _recs: &Records) -> OdooResult<Value> {
    if !value.is_truthy() {
        Ok(Value::Str(String::new()))
    } else {
        Ok(value.clone())
    }
}

/// The base `Field.convert_to_display_name` (fields.py:1220): `str(value)`
/// when the value is truthy, else `False`.
pub async fn base_convert_to_display_name(_field: &FieldDef, value: &Value, _recs: &Records) -> OdooResult<Value> {
    if !value.is_truthy() {
        Ok(Value::Bool(false))
    } else {
        Ok(Value::Str(value.to_string()))
    }
}

impl std::fmt::Debug for FieldDef {
    /// `repr(field)`: `"model.field"` (Python `__repr__` is `repr(str(self))`).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "'{}'", self.display_name())
    }
}

impl From<(i64, i64)> for FloatDigits {
    fn from(pair: (i64, i64)) -> FloatDigits {
        FloatDigits::Pair(pair.0, pair.1)
    }
}

impl From<&str> for FloatDigits {
    fn from(name: &str) -> FloatDigits {
        FloatDigits::PrecisionName(name.to_string())
    }
}

impl From<String> for FloatDigits {
    fn from(name: String) -> FloatDigits {
        FloatDigits::PrecisionName(name)
    }
}

impl From<bool> for FloatDigits {
    /// Python accepts the falsy forms `0` and `False` for a NUMERIC field
    /// without fixed precision.
    fn from(falsy: bool) -> FloatDigits {
        if falsy {
            FloatDigits::NoPrecision
        } else {
            FloatDigits::NoPrecision
        }
    }
}

impl From<i64> for MinDisplayDigits {
    fn from(digits: i64) -> MinDisplayDigits {
        MinDisplayDigits::Int(digits)
    }
}

impl From<&str> for MinDisplayDigits {
    fn from(name: &str) -> MinDisplayDigits {
        MinDisplayDigits::PrecisionName(name.to_string())
    }
}

impl From<bool> for TranslateSpec {
    fn from(translate: bool) -> TranslateSpec {
        TranslateSpec::Bool(translate)
    }
}

impl From<bool> for SanitizeSpec {
    fn from(sanitize: bool) -> SanitizeSpec {
        SanitizeSpec::Bool(sanitize)
    }
}

impl From<&str> for SanitizeSpec {
    /// The `'email_outgoing'` shortcut (fields_textual.py:628).
    fn from(s: &str) -> SanitizeSpec {
        if s == "email_outgoing" {
            SanitizeSpec::EmailOutgoing
        } else {
            panic!("unknown sanitize shortcut {s:?}")
        }
    }
}

impl From<Value> for DomainSpec {
    fn from(domain: Value) -> DomainSpec {
        DomainSpec::Static(domain)
    }
}

impl From<&str> for DomainSpec {
    fn from(expr: &str) -> DomainSpec {
        DomainSpec::Expr(expr.to_string())
    }
}

impl From<String> for DomainSpec {
    fn from(expr: String) -> DomainSpec {
        DomainSpec::Expr(expr)
    }
}

/// The stem a field label is built from (fields.py:541): `x_ids` -> `x`,
/// `x_id` -> `x`, else the name.
fn field_string_stem(name: &str) -> &str {
    if let Some(stem) = name.strip_suffix("_ids") {
        stem
    } else if let Some(stem) = name.strip_suffix("_id") {
        stem
    } else {
        name
    }
}

/// Python `str.title()`: capitalize the first letter of each word (a word
/// follows any non-letter), lowercase the rest.
fn py_title(s: &str) -> String {
    // the field labels replace the underscores by spaces before titling
    // (fields.py:542: `.replace('_', ' ').title()`)
    let mut result = String::with_capacity(s.len());
    let mut capitalize_next = true;
    for c in s.chars() {
        if c.is_alphabetic() {
            if capitalize_next {
                result.extend(c.to_uppercase());
                capitalize_next = false;
            } else {
                result.extend(c.to_lowercase());
            }
        } else {
            capitalize_next = true;
            result.push(c);
        }
    }
    result
}

/// Keep the first occurrence of each string, preserving the order.
fn unique_strings(items: Vec<String>) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    items.into_iter().filter(|s| seen.insert(s.clone())).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::method::{Method, MethodFn, Ret};
    use crate::model_class::ModelMeta;

    fn dummy<'a>(_recs: &'a Records, _args: &'a [Value], _kwargs: &'a Object, _cx: &'a mut MethodCtx) -> BoxedMethod<'a> {
        Box::pin(async { Ok(Ret::None) })
    }
    const DUMMY: MethodFn = dummy;

    fn method(name: &'static str, depends: &[&'static str]) -> Method {
        Method::new(name, DUMMY).depends(depends)
    }

    /// A registry with `res.partner(name)` and `sale.order(partner_id)`.
    fn test_registry() -> Arc<Registry> {
        let mut registry = Registry::init("test_db", Vec::new());

        let mut partner = crate::model_class::ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        partner.fields.insert("id".into(), FieldDef::id());
        partner.fields.insert("name".into(), FieldDef::char("name"));

        let mut order = crate::model_class::ModelClass::new("sale.order", ModelMeta::new("sale.order"));
        order.fields.insert("id".into(), FieldDef::id());
        order.fields.insert("partner_id".into(), FieldDef::many2one("partner_id", "res.partner"));

        registry.set_model("res.partner", Arc::new(partner));
        registry.set_model("sale.order", Arc::new(order));
        Arc::new(registry)
    }

    #[test]
    fn test_type_names() {
        assert_eq!(FieldDef::char("x").ty.python_name(), "char");
        assert_eq!(FieldDef::many2one("x", "y").ty.python_name(), "many2one");
        assert_eq!(FieldDef::image("x").ty.python_name(), "binary");
        assert_eq!(FieldDef::integer("x").ty.python_name(), "integer");
        assert_eq!(FieldDef::id().ty.python_name(), "integer");
        assert!(FieldDef::many2many("x", "y", "a", "b", "c").ty.is_relational());
        assert!(!FieldDef::many2one_reference("x").ty.is_relational());
    }

    #[test]
    fn test_string_defaults() {
        // string defaults to the capitalized name (fields.py:537)
        let mut field = FieldDef::char("name");
        field.setup_attrs("res.partner", "name");
        assert_eq!(field.string.as_deref(), Some("Name"));
        let mut field = FieldDef::char("display_name");
        field.setup_attrs("res.partner", "display_name");
        assert_eq!(field.string.as_deref(), Some("Display Name"));
        // x2many suffixes are stripped
        let mut field = FieldDef::one2many("line_ids", "sale.order.line", "order_id");
        field.setup_attrs("sale.order", "line_ids");
        assert_eq!(field.string.as_deref(), Some("Line"));
        let mut field = FieldDef::many2one("partner_id", "res.partner");
        field.setup_attrs("sale.order", "partner_id");
        assert_eq!(field.string.as_deref(), Some("Partner"));
        // an explicit string wins
        let mut field = FieldDef::char("name").string("Customer Name");
        field.setup_attrs("res.partner", "name");
        assert_eq!(field.string.as_deref(), Some("Customer Name"));
        // related fields get their string from the parent field
        let mut field = FieldDef::char("partner_vat").related("partner_id.vat");
        field.setup_attrs("sale.order", "partner_vat");
        assert_eq!(field.string, None);
        // name/model_name are set
        assert_eq!((field.name.as_str(), field.model_name.as_str()), ("partner_vat", "sale.order"));
    }

    #[test]
    fn test_computed_field_derivations() {
        // a computed field: not stored, compute_sudo false, readonly (no
        // inverse), not copied
        let mut field = FieldDef::integer("total").compute("_compute_total");
        field.setup_attrs("sale.order", "total");
        assert_eq!(field.store, Some(false));
        assert_eq!(field.compute_sudo, Some(false));
        assert_eq!(field.readonly, Some(true));
        assert_eq!(field.copy, Some(false));
        assert_eq!(field.prefetch, Some(false)); // not stored -> no prefetch

        // stored computed field: compute_sudo true, still readonly
        let mut field = FieldDef::integer("total").compute("_compute_total").store(true);
        field.setup_attrs("sale.order", "total");
        assert_eq!(field.compute_sudo, Some(true));
        assert_eq!(field.readonly, Some(true));
        assert_eq!(field.prefetch, Some(true));

        // stored and explicitly not readonly: copied, readonly false
        let mut field = FieldDef::integer("total").compute("_compute_total").store(true).readonly(false);
        field.setup_attrs("sale.order", "total");
        assert_eq!(field.copy, None); // left at the Python class default (True)
        assert_eq!(field.readonly, Some(false));

        // with an inverse: readonly false
        let mut field = FieldDef::integer("total").compute("_c").inverse("_inverse_total");
        field.setup_attrs("sale.order", "total");
        assert_eq!(field.readonly, Some(false));

        // precompute only makes sense on a stored computed field
        let mut field = FieldDef::char("name").precompute(true);
        field.setup_attrs("res.partner", "name");
        assert_eq!(field.precompute, Some(false));
        let mut field = FieldDef::char("name").compute("_c").precompute(true);
        field.setup_attrs("res.partner", "name");
        assert_eq!(field.precompute, Some(false));
        let mut field = FieldDef::char("name").compute("_c").store(true).precompute(true);
        field.setup_attrs("res.partner", "name");
        assert_eq!(field.precompute, Some(true));
    }

    #[test]
    fn test_related_field_derivations() {
        // by default, related fields are not stored, computed in superuser
        // mode, not copied and readonly
        let mut field = FieldDef::char("partner_vat").related("partner_id.vat");
        field.setup_attrs("sale.order", "partner_vat");
        assert_eq!(field.store, Some(false));
        assert_eq!(field.compute_sudo, Some(true));
        assert_eq!(field.copy, Some(false));
        assert_eq!(field.readonly, Some(true));
        // an explicit related_sudo wins over the default
        let mut field = FieldDef::char("x").related("partner_id.vat").related_sudo(false);
        field.setup_attrs("sale.order", "x");
        assert_eq!(field.compute_sudo, Some(false));
        // compute is dropped with a warning when both are given
        let mut field = FieldDef::char("x").related("partner_id.vat").compute("_compute_x");
        field.setup_attrs("sale.order", "x");
        assert!(field.compute.is_none());
    }

    #[test]
    fn test_company_dependent_and_state() {
        // company_dependent: not copied, indexed, depends on context company
        let mut field = FieldDef::char("credit_limit").company_dependent();
        field.setup_attrs("res.partner", "credit_limit");
        assert_eq!(field.copy, Some(false));
        assert_eq!(field.index, Some(IndexSpec::BTreeNotNull));
        assert_eq!(field.depends_context, Some(vec!["company".to_string()]));
        // stored as jsonb
        let column = field.column_type().unwrap();
        assert_eq!((column.ident.as_str(), column.spec.as_str()), ("jsonb", "jsonb"));

        // `state` fields are not copied by default
        let mut field = FieldDef::selection("state", SelectionSpec::Static(vec![("draft".into(), "Draft".into())]));
        field.setup_attrs("sale.order", "state");
        assert_eq!(field.copy, Some(false));
        // an explicit copy wins
        let mut field = FieldDef::selection("state", SelectionSpec::Static(vec![])).copy(true);
        field.setup_attrs("sale.order", "state");
        assert_eq!(field.copy, Some(true));
    }

    #[test]
    fn test_column_types() {
        let column = |field: &FieldDef| {
            let c = field.column_type().expect("has a column");
            (c.ident, c.spec)
        };
        assert_eq!(column(&FieldDef::boolean("active")), ("bool".into(), "bool".into()));
        assert_eq!(column(&FieldDef::integer("qty")), ("int4".into(), "int4".into()));
        assert_eq!(column(&FieldDef::float("rate")), ("float8".into(), "double precision".into()));
        assert_eq!(column(&FieldDef::float("rate").digits((16, 3))), ("numeric".into(), "numeric".into()));
        assert_eq!(column(&FieldDef::monetary("amount", "currency_id")), ("numeric".into(), "numeric".into()));
        assert_eq!(column(&FieldDef::char("name")), ("varchar".into(), "varchar".into()));
        assert_eq!(column(&FieldDef::char("ref").size(16)), ("varchar".into(), "varchar(16)".into()));
        assert_eq!(column(&FieldDef::text("note")), ("text".into(), "text".into()));
        assert_eq!(column(&FieldDef::html("body")), ("text".into(), "text".into()));
        assert_eq!(column(&FieldDef::selection("state", SelectionSpec::Static(vec![]))), ("varchar".into(), "varchar".into()));
        assert_eq!(column(&FieldDef::date("d")), ("date".into(), "date".into()));
        assert_eq!(column(&FieldDef::datetime("dt")), ("timestamp".into(), "timestamp".into()));
        assert_eq!(column(&FieldDef::json("data")), ("jsonb".into(), "jsonb".into()));
        assert_eq!(column(&FieldDef::many2one("p", "res.partner")), ("int4".into(), "int4".into()));
        assert_eq!(
            column(&FieldDef::reference("r", SelectionSpec::Static(vec![]))),
            ("varchar".into(), "varchar".into())
        );
        assert_eq!(column(&FieldDef::properties("x")), ("jsonb".into(), "jsonb".into()));
        // no column for x2many fields
        assert_eq!(FieldDef::one2many("line_ids", "m", "f").column_type(), None);
        assert_eq!(FieldDef::many2many("tag_ids", "m", "a", "b", "c").column_type(), None);
        // binaries default to attachment storage: no column
        assert_eq!(FieldDef::binary("data").column_type(), None);
        assert_eq!(column(&FieldDef::binary("data").attachment(false)), ("bytea".into(), "bytea".into()));
        // translated strings are stored as jsonb
        assert_eq!(
            column(&FieldDef::char("name").translate(TranslateSpec::Bool(true))),
            ("jsonb".into(), "jsonb".into())
        );
    }

    #[test]
    fn test_valid_field_parameter() {
        // base parameters are valid everywhere
        let field = FieldDef::char("name");
        for name in ["string", "help", "compute", "store", "readonly", "required", "copy", "related", "default", "depends", "groups", "prefetch"] {
            assert!(field.valid_field_parameter(name), "{name}");
        }
        assert!(field.valid_field_parameter("related_sudo"));
        // type-specific parameters only on their type
        assert!(!field.valid_field_parameter("digits"));
        assert!(!field.valid_field_parameter("comodel_name"));
        assert!(FieldDef::float("rate").valid_field_parameter("digits"));
        assert!(FieldDef::float("rate").valid_field_parameter("min_display_digits"));
        assert!(FieldDef::monetary("amount", "c").valid_field_parameter("currency_field"));
        assert!(FieldDef::char("c").valid_field_parameter("translate"));
        assert!(FieldDef::char("c").valid_field_parameter("size"));
        assert!(FieldDef::selection("s", SelectionSpec::Static(vec![])).valid_field_parameter("selection_add"));
        assert!(FieldDef::many2one("p", "res.partner").valid_field_parameter("comodel_name"));
        assert!(FieldDef::many2one("p", "res.partner").valid_field_parameter("ondelete"));
        assert!(FieldDef::many2one("p", "res.partner").valid_field_parameter("delegate"));
        assert!(FieldDef::many2one("p", "res.partner").valid_field_parameter("domain"));
        assert!(FieldDef::one2many("l", "m", "f").valid_field_parameter("inverse_name"));
        assert!(FieldDef::many2many("t", "m", "a", "b", "c").valid_field_parameter("relation"));
        assert!(FieldDef::many2one_reference("r").valid_field_parameter("model_field"));
        assert!(FieldDef::binary("b").valid_field_parameter("attachment"));
        assert!(FieldDef::image("i").valid_field_parameter("max_width"));
        assert!(FieldDef::properties("p").valid_field_parameter("definition"));
        // nonsense is refused
        assert!(!field.valid_field_parameter("nonsense"));
        assert!(!FieldDef::date("d").valid_field_parameter("digits"));
    }

    #[tokio::test]
    async fn test_get_depends() {
        let registry = test_registry();
        let mut class = crate::model_class::ModelClass::new("sale.order", ModelMeta::new("sale.order"));
        let mut partner_field = FieldDef::many2one("partner_id", "res.partner");
        partner_field.setup_attrs("sale.order", "partner_id");
        class.fields.insert("id".into(), FieldDef::id());
        class.fields.insert("partner_id".into(), partner_field);
        class.methods.insert(
            "_compute_amount".into(),
            Arc::new(crate::model_class::MethodChain::from_methods(vec![
                method("_compute_amount", &["order_line.price_subtotal"]),
                method("_compute_amount", &["order_line"]),
            ])),
        );
        let class = Arc::new(class);

        // explicit depends win over the compute method's
        let mut field = FieldDef::float("amount").compute("_compute_amount").depends(&["currency_id"]);
        field.setup_attrs("sale.order", "amount");
        let (depends, depends_context) = field.get_depends(&class, &registry).unwrap();
        assert_eq!(depends, vec!["currency_id"]);
        assert!(depends_context.is_empty());

        // otherwise the compute method chain provides them (most-derived
        // first, every implementation)
        let mut field = FieldDef::float("amount").compute("_compute_amount").depends_context(&["company"]);
        field.setup_attrs("sale.order", "amount");
        let (depends, depends_context) = field.get_depends(&class, &registry).unwrap();
        assert_eq!(depends, vec!["order_line.price_subtotal", "order_line"]);
        assert_eq!(depends_context, vec!["company"]);

        // a related field: the related path, plus the context dependencies
        // of the fields along the chain
        let mut field = FieldDef::char("partner_name").related("partner_id.name");
        field.setup_attrs("sale.order", "partner_name");
        let (depends, _depends_context) = field.get_depends(&class, &registry).unwrap();
        assert_eq!(depends, vec!["partner_id.name"]);
        // an explicit depends_context wins over the chain walk
        let mut field = FieldDef::char("partner_name").related("partner_id.name").depends_context(&["lang"]);
        field.setup_attrs("sale.order", "partner_name");
        let (_depends, depends_context) = field.get_depends(&class, &registry).unwrap();
        assert_eq!(depends_context, vec!["lang"]);
        // no compute and no related: no dependencies
        let mut field = FieldDef::char("x");
        field.setup_attrs("sale.order", "x");
        let (depends, depends_context) = field.get_depends(&class, &registry).unwrap();
        assert!(depends.is_empty() && depends_context.is_empty());
    }
}
