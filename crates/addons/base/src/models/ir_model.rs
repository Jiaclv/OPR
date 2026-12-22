//! Port of `odoo/addons/base/models/ir_model.py` (unit base-ir-model):
//! the module-level helpers (Python lines 54-203), the `Base` and `Unknown`
//! abstract models (211-223), `IrModel` (226-566) and, in the
//! [`reflect`] submodule, `IrModelInherit` (1651-1733), `IrModelConstraint`
//! (2087-2234) and `IrModelRelation` (2237-2300). The other parts of the
//! Python file belong to the units base-ir-model-fields (IrModelFields,
//! IrModelFieldsSelection) and base-ir-model-data (IrModelData).

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, LazyLock};

use odoo::prelude::*;
use odoo::sql_db::Cursor;
use odoo_tools::constants::IN_MAX;
use odoo_tools::misc::split_every;
use odoo_tools::sql::{self, CursorSqlExt, SqlArg, SQL};
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{ClosureFn, FieldDef, MethodSpec, SelectionSpec};
use odoo_orm::method::{Method, MethodCtx, Params, Ret};
use odoo_orm::model_class::SqlConstraint;
use odoo_orm::prelude::*;

#[path = "ir_model/reflect.rs"]
pub mod reflect;

/// `_logger = logging.getLogger(__name__)`.
const LOGGER: &str = "odoo.addons.base.models.ir_model";

/// Messages are declared in extenso so they are properly exported in
/// translation terms (ir_model.py:30); the port keeps the English texts.
pub static ACCESS_ERROR_HEADER: [(&str, &str); 4] = [
    ("read", "You are not allowed to access '%(document_kind)s' (%(document_model)s) records."),
    ("write", "You are not allowed to modify '%(document_kind)s' (%(document_model)s) records."),
    ("create", "You are not allowed to create '%(document_kind)s' (%(document_model)s) records."),
    ("unlink", "You are not allowed to delete '%(document_kind)s' (%(document_model)s) records."),
];

/// `ACCESS_ERROR_GROUPS` (ir_model.py:36).
pub const ACCESS_ERROR_GROUPS: &str =
    "This operation is allowed for the following groups:\n%(groups_list)s";
/// `ACCESS_ERROR_NOGROUP` (ir_model.py:37).
pub const ACCESS_ERROR_NOGROUP: &str = "No group currently allows this operation.";
/// `ACCESS_ERROR_RESOLUTION` (ir_model.py:38).
pub const ACCESS_ERROR_RESOLUTION: &str =
    "Contact your administrator to request access if necessary.";

/// `MODULE_UNINSTALL_FLAG` (ir_model.py:42): kept for backward compatibility
/// only; use 'force_delete' explicitly in your code to add/detect it.
pub const MODULE_UNINSTALL_FLAG: &str = "force_delete";

/// `RE_ORDER_FIELDS` (ir_model.py:43): extracts the field names of an `_order`
/// clause.
static RE_ORDER_FIELDS: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r#"(?i)"?(\w+)"?\s*(?:asc|desc)?"#).unwrap());

/// The `_fold_name` class default (`models.py:484`). The port's `ModelMeta`
/// does not carry `_fold_name` yet; `_reflect_model_params` uses the default.
pub const DEFAULT_FOLD_NAME: &str = "fold";

/// `SAFE_EVAL_BASE` (ir_model.py:46): the base environment for doing a
/// safe_eval.
pub fn safe_eval_base() -> Object {
    use odoo_tools::safe_eval::{dateutil_module, datetime_module, time_module};
    let mut base = Object::new();
    // Python: the BinaryBytes class; the port's eval environment only carries
    // `Value`s, so a binary value stands in
    base.insert("BinaryBytes".to_string(), Value::binary(Vec::<u8>::new()));
    base.insert("datetime".to_string(), datetime_module());
    base.insert("dateutil".to_string(), dateutil_module());
    base.insert("time".to_string(), time_module());
    base
}

// ---------------------------------------------------------------------------
// Module-level helper functions (ir_model.py:54-203).
// ---------------------------------------------------------------------------

/// `make_compute(text, deps)` (ir_model.py:54): return a compute function from
/// its code body and dependencies.
///
/// Deviation: Python returns a decorated function whose `_depends` the field
/// machinery reads; the port returns the compute closure *together with* the
/// parsed dependencies (`FieldDef::depends` carries them separately). The
/// closure body is a `todo!` for now: it would have to run `safe_eval` with
/// `self` bound, and a `Records` cannot be carried by a `Value`.
pub fn make_compute(text: impl Into<String>, deps: &str) -> (MethodSpec, Vec<String>) {
    let deps = if deps.is_empty() {
        Vec::new()
    } else {
        deps.split(',').map(|arg| arg.trim().to_string()).collect()
    };
    let text: Arc<String> = Arc::new(text.into());
    let func: ClosureFn = Arc::new(move |recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx| {
        let text = Arc::clone(&text);
        let _self = recs.clone();
        Box::pin(async move {
            let mut context = safe_eval_base();
            // Python: SAFE_EVAL_BASE | {'self': self} -- a `Records` cannot be
            // carried by a `Value`, so the body cannot be evaluated yet
            context.insert("self".to_string(), null);
            let _ = (&text, &context);
            todo!(
                "TODO(port): ir_model.py:57 compute bodies need `self` inside safe_eval, \
                 but a Records cannot be carried by a Value"
            );
        })
    });
    (MethodSpec::Closure(func), deps)
}

/// `mark_modified(records, fnames)` (ir_model.py:62): mark the given fields as
/// modified on records.
pub async fn mark_modified(records: &Records, fnames: &[String]) -> OdooResult<()> {
    // protect all modified fields, to avoid them being recomputed
    let mut fields = Vec::with_capacity(fnames.len());
    for fname in fnames {
        fields.push(records.class().get_field(fname)?.clone());
    }
    let what = vec![(fields, records.clone())];
    let names: Vec<&str> = fnames.iter().map(String::as_str).collect();
    records.env().protecting(what, || records.modified(&names, false, false)).await
}

/// `model_xmlid(module, model_name)` (ir_model.py:70): return the XML id of
/// the given model.
pub fn model_xmlid(module: &str, model_name: &str) -> String {
    format!("{}.model_{}", module, model_name.replace('.', "_"))
}

/// `field_xmlid(module, model_name, field_name)` (ir_model.py:75): return the
/// XML id of the given field.
pub fn field_xmlid(module: &str, model_name: &str, field_name: &str) -> String {
    format!("{}.field_{}__{}", module, model_name.replace('.', "_"), field_name)
}

/// `selection_xmlid(module, model_name, field_name, value)` (ir_model.py:80):
/// return the XML id of the given selection.
pub fn selection_xmlid(module: &str, model_name: &str, field_name: &str, value: &str) -> String {
    let xmodel = model_name.replace('.', "_");
    let xvalue = value.replace('.', "_").replace(' ', "_").to_lowercase();
    format!("{}.selection__{}__{}__{}", module, xmodel, field_name, xvalue)
}

/// `query_insert(cr, table, rows)` (ir_model.py:87): insert rows in a table.
/// ``rows`` is a list of dicts, all with the same set of keys. Return the ids
/// of the new rows.
pub async fn query_insert(cr: &Cursor, table: &str, rows: &[Object]) -> OdooResult<Vec<Value>> {
    let Some(first) = rows.first() else {
        // Python: `rows[0]` raises IndexError on an empty list
        return Err(OdooError::internal("query_insert: rows is empty"));
    };
    let cols: Vec<String> = first.keys().cloned().collect();
    let mut ids = Vec::new();
    // for srows in split_every(IN_MAX, rows, list)
    for srows in split_every(IN_MAX as usize, rows.to_vec()) {
        // each row is one parameter: a tuple of values, rendered like
        // psycopg2 renders a tuple `(v1, v2, ...)`
        let row_args: Vec<SqlArg> = srows
            .iter()
            .map(|row| {
                SqlArg::Value(Value::Tuple(
                    cols.iter().map(|col| row.get(col).cloned().unwrap_or_else(|| null)).collect(),
                ))
            })
            .collect();
        let query = SQL::format(
            "INSERT INTO %s (%s) VALUES %s RETURNING id",
            [
                SqlArg::Sql(SQL::identifier(table)?),
                SqlArg::Sql(SQL::new(",")?.join(
                    cols.iter()
                        .map(|col| Ok(SqlArg::Sql(SQL::identifier(col)?)))
                        .collect::<OdooResult<Vec<_>>>()?,
                )?),
                SqlArg::Sql(SQL::new(",")?.join(row_args)?),
            ],
        )?;
        cr.execute_sql(&query).await?;
        ids.extend(cr.fetchall().await?.into_iter().filter_map(|row| row.into_iter().next()));
    }
    Ok(ids)
}

/// `query_update(cr, table, values, selectors)` (ir_model.py:110): update the
/// table with the given values (dict), and use the columns in ``selectors`` to
/// select the rows to update. Return the ids of the updated rows.
pub async fn query_update(
    cr: &Cursor,
    table: &str,
    values: &Object,
    selectors: &[String],
) -> OdooResult<Vec<Value>> {
    let set_terms: Vec<SqlArg> = values
        .iter()
        .filter(|(key, _)| !selectors.iter().any(|selector| selector == *key))
        .map(|(key, val)| {
            Ok(SqlArg::Sql(SQL::format(
                "%s = %s",
                [SqlArg::Sql(SQL::identifier(key)?), SqlArg::Value(val.clone())],
            )?))
        })
        .collect::<OdooResult<Vec<_>>>()?;
    let where_terms: Vec<SqlArg> = selectors
        .iter()
        .map(|key| {
            Ok(SqlArg::Sql(SQL::format(
                "%s = %s",
                [
                    SqlArg::Sql(SQL::identifier(key)?),
                    SqlArg::Value(values.get(key).cloned().unwrap_or_else(|| null)),
                ],
            )?))
        })
        .collect::<OdooResult<Vec<_>>>()?;
    let query = SQL::format(
        "UPDATE %s SET %s WHERE %s RETURNING id",
        [
            SqlArg::Sql(SQL::identifier(table)?),
            SqlArg::Sql(SQL::new(",")?.join(set_terms)?),
            SqlArg::Sql(SQL::new(" AND ")?.join(where_terms)?),
        ],
    )?;
    cr.execute_sql(&query).await?;
    Ok(cr.fetchall().await?.into_iter().filter_map(|row| row.into_iter().next()).collect())
}

/// `select_en(model, fnames, model_names)` (ir_model.py:131): select the given
/// columns from the given model's table, with the given WHERE clause.
/// Translated fields are returned in 'en_US'.
pub async fn select_en(
    model: &Records,
    fnames: &[&str],
    model_names: &[String],
) -> OdooResult<Vec<Vec<Value>>> {
    if model_names.is_empty() {
        return Ok(Vec::new());
    }
    let mut col_args: Vec<SqlArg> = Vec::with_capacity(fnames.len());
    for fname in fnames {
        let field = model.class().get_field(fname)?;
        if field.is_translated() {
            let json = SQL::format("%s->>'en_US'", [SqlArg::Sql(SQL::identifier(fname)?)])?;
            col_args.push(SqlArg::Sql(json));
        } else {
            col_args.push(SqlArg::Sql(SQL::identifier(fname)?));
        }
    }
    let cols = SQL::new(", ")?.join(col_args)?;
    let query = SQL::format(
        "SELECT %s FROM %s WHERE model IN %s",
        [
            SqlArg::Sql(cols),
            SqlArg::Sql(SQL::identifier(&model.class().table())?),
            SqlArg::Value(Value::Tuple(
                model_names.iter().map(|name| Value::from(name.as_str())).collect(),
            )),
        ],
    )?;
    model.env().execute_query(&query).await
}

/// `upsert_en(model, fnames, rows, conflict)` (ir_model.py:150): insert or
/// update the table with the given rows.
///
/// - ``model``: recordset of the model to query
/// - ``fnames``: list of column names
/// - ``rows``: list of tuples, where each tuple value corresponds to a column
///   name
/// - ``conflict``: list of column names to put into the ON CONFLICT clause
///
/// Return the ids of the inserted or updated rows.
pub async fn upsert_en(
    model: &Records,
    fnames: &[&str],
    rows: &[Vec<Value>],
    conflict: &[&str],
) -> OdooResult<Vec<Value>> {
    // for translated fields, we can actually erase the json value, as
    // translations will be reloaded after this (the Python `jsonify` wrapper;
    // `None` values pass through)
    let mut translated = Vec::with_capacity(fnames.len());
    for fname in fnames {
        translated.push(model.class().get_field(fname)?.is_translated());
    }
    let mut values: Vec<Value> = Vec::with_capacity(rows.len());
    for row in rows {
        let mut tuple = Vec::with_capacity(row.len());
        for (value, &is_translated) in row.iter().zip(&translated) {
            if is_translated && !value.is_null() {
                let mut json = Object::new();
                json.insert("en_US".to_string(), value.clone());
                tuple.push(Value::Object(json));
            } else {
                tuple.push(value.clone());
            }
        }
        values.push(Value::Tuple(tuple));
    }
    let table = model.class().table();
    let identifier_args =
        |names: &[&str]| -> OdooResult<Vec<SqlArg>> {
            names.iter().map(|fname| Ok(SqlArg::Sql(SQL::identifier(fname)?))).collect()
        };
    let cols_sql = SQL::new(", ")?.join(identifier_args(fnames)?)?;
    let values_sql = SQL::new(", ")?.join(values.into_iter().map(SqlArg::Value))?;
    let conflict_sql = SQL::new(", ")?.join(identifier_args(conflict)?)?;
    let excluded_args: Vec<SqlArg> = fnames
        .iter()
        .enumerate()
        .map(|(index, fname)| -> OdooResult<SqlArg> {
            let new = || -> OdooResult<SQL> {
                SQL::format("EXCLUDED.%s", [SqlArg::Sql(SQL::identifier(fname)?)])
            };
            if translated[index] {
                // the source text changed: existing translations were
                // made for a source that no longer exists, drop them so
                // they get reloaded fresh instead of being kept as if
                // they still applied to the current source
                let old = SQL::identifier_sub(&table, fname)?;
                Ok(SqlArg::Sql(SQL::format(
                    r#"CASE
                        WHEN %s ->> 'en_US' IS DISTINCT FROM %s ->> 'en_US'
                            THEN %s
                        ELSE COALESCE(%s, '{}'::jsonb) || %s
                       END"#,
                    [
                        SqlArg::Sql(old.clone()),
                        SqlArg::Sql(new()?),
                        SqlArg::Sql(new()?),
                        SqlArg::Sql(old),
                        SqlArg::Sql(new()?),
                    ],
                )?))
            } else {
                Ok(SqlArg::Sql(new()?))
            }
        })
        .collect::<OdooResult<Vec<_>>>()?;
    let excluded_sql = SQL::new(", ")?.join(excluded_args)?;
    let query = SQL::format(
        r#"
        INSERT INTO %s (%s) VALUES %s
        ON CONFLICT (%s) DO UPDATE SET (%s) = (%s)
        RETURNING id
        "#,
        [
            SqlArg::Sql(SQL::identifier(&table)?),
            SqlArg::Sql(cols_sql.clone()),
            SqlArg::Sql(values_sql),
            SqlArg::Sql(conflict_sql),
            SqlArg::Sql(cols_sql),
            SqlArg::Sql(excluded_sql),
        ],
    )?;
    Ok(model.env().execute_query(&query).await?.into_iter().filter_map(|row| row.into_iter().next()).collect())
}

// ---------------------------------------------------------------------------
// Small shared helpers of this unit.
// ---------------------------------------------------------------------------

/// Python `capitalize(name)`: the field label shown in the write() error.
fn capitalize(name: &str) -> String {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// `[('field', 'in', values)]` as a domain value.
pub(crate) fn in_domain(field: &str, values: &[Value]) -> Value {
    Value::from(vec![Value::from(vec![
        Value::from(field),
        Value::from("in"),
        Value::from(values.to_vec()),
    ])])
}

/// `[('field', '=', value)]` as a domain value.
pub(crate) fn eq_domain(field: &str, value: &Value) -> Value {
    Value::from(vec![Value::from(vec![
        Value::from(field),
        Value::from("="),
        value.clone(),
    ])])
}

/// `Option<i64>` as a value (`None` becomes `NULL`).
pub(crate) fn opt_i64(value: Option<i64>) -> Value {
    value.map(Value::from).unwrap_or_else(|| null)
}

/// The ids of a recordset as values (the shape x2many writes accept).
pub(crate) fn ids_value(recs: &Records) -> OdooResult<Value> {
    Ok(Value::from(recs.int_ids()?.into_iter().map(Value::from).collect::<Vec<_>>()))
}

/// The body of `_get_id` (ir_model.py:339): the id of the model ``name``, or
/// `None`. Called directly by this unit to bypass the ormcache wrapper, whose
/// dispatch is not wired yet (unit orm-core).
pub(crate) async fn get_id(recs: &Records, name: &str) -> OdooResult<Option<Value>> {
    let cr = recs.env().cr();
    cr.execute("SELECT id FROM ir_model WHERE model=%s", &[Value::from(name)]).await?;
    Ok(cr.fetchone().await?.and_then(|row| row.into_iter().next()))
}

/// `self.pool.post_init(mark_modified, self.browse(ids), fnames)`
/// (ir_model.py:525).
pub(crate) fn post_init_mark_modified(recs: &Records, ids: &[Value], fnames: &[String]) {
    let ids: Vec<Id> = ids.iter().filter_map(|v| v.as_i64()).map(Id::Db).collect();
    let records = recs.browse(ids);
    let fnames = fnames.to_vec();
    recs.env().registry().post_init(Arc::new(move || {
        let records = records.clone();
        let fnames = fnames.clone();
        Box::pin(async move { mark_modified(&records, &fnames).await })
    }));
}

/// `ir.model.fields._get_ids(model_name)` (ir_model.py:987, unit
/// base-ir-model-fields): the field names of a model mapped to their ids.
pub(crate) async fn ir_model_fields_get_ids(recs: &Records, model_name: &str) -> OdooResult<Object> {
    match recs
        .model("ir.model.fields")
        .call("_get_ids", &[Value::from(model_name)], &Object::new())
        .await?
    {
        Ret::Value(value) => Ok(Object::from_value(&value)?),
        _ => Err(OdooError::internal(
            "ir.model.fields._get_ids did not return a mapping",
        )),
    }
}

/// The name (`model` column) of the `ir.model` row with the given id.
pub(crate) async fn model_name_of(recs: &Records, model_id: Option<i64>) -> OdooResult<String> {
    let Some(model_id) = model_id else {
        // Python: `IrModel.browse(None)` fails its assertion
        return Err(OdooError::internal("ir.model.browse(None)"));
    };
    let record = recs.model("ir.model").browse(vec![Id::Db(model_id)]);
    Ok(record.get("model").await?.to_string())
}

/// The module that last extended the given model (Python `model._module`): the
/// module of the most derived model definition, the last one in load order.
pub(crate) fn class_module(recs: &Records, model_name: &str) -> Option<String> {
    let registry = recs.env().registry();
    let compositions = registry.models_meta();
    compositions.get(model_name).and_then(|composition| composition.modules().pop())
}

// ---------------------------------------------------------------------------
// IMPORTANT: this must be the first model declared in the module
// (ir_model.py:211)
// ---------------------------------------------------------------------------

/// The base model, which is implicitly inherited by all models (`base`, an
/// `AbstractModel`).
pub struct Base;

impl ModelDef for Base {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("base").abstract_().description("Base")
    }
}

/// Abstract model used as a substitute for relational fields with an unknown
/// comodel (`_unknown`, an `AbstractModel`).
pub struct Unknown;

impl ModelDef for Unknown {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("_unknown").abstract_().description("Unknown")
    }
}

// ---------------------------------------------------------------------------
// IrModel (ir_model.py:226-566)
// ---------------------------------------------------------------------------

/// `ir.model`.
pub struct IrModel;

impl ModelDef for IrModel {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("ir.model")
            .description("Model")
            .order("model")
            .sql_constraint(SqlConstraint::new(
                "obj_name_uniq", // `_obj_name_uniq` (ir_model.py:329)
                "UNIQUE (model)",
                "Each model must have a unique name.",
            ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").string("Model Description").translate(true).required(true),
            FieldDef::char("model").default(v!("x_")).required(true),
            FieldDef::char("order").string("Order").default(v!("id")).required(true).help(
                "SQL expression for ordering records in the model; e.g. \"x_sequence asc, id desc\"",
            ),
            FieldDef::text("info").string("Information"),
            FieldDef::text("explanation")
                .string("Explanation")
                .help("Verbose description of what is this model for"),
            FieldDef::one2many("field_id", "ir.model.fields", "model_id")
                .string("Fields")
                .required(true)
                .copy(true)
                .default("_default_field_id"),
            // `relation`/`column1`/`column2` are unset in Python (a computed
            // many2many is not stored; the setup clears them)
            FieldDef::many2many("inherited_model_ids", "ir.model", "", "", "")
                .compute("_inherited_models")
                .string("Inherited models")
                .help("The list of models that extends the current model."),
            FieldDef::selection(
                "state",
                SelectionSpec::Static(vec![
                    ("manual".to_string(), "Custom".to_string()),
                    ("base".to_string(), "Base".to_string()),
                ]),
            )
            .string("Type")
            .default(v!("manual"))
            .readonly(true),
            FieldDef::one2many("access_ids", "ir.access", "model_id").string("Access"),
            FieldDef::boolean("abstract").string("Abstract Model"),
            FieldDef::boolean("transient").string("Transient Model"),
            FieldDef::char("modules").compute("_in_modules").string("In Apps").help(
                "List of modules in which the object is defined or inherited",
            ),
            // Python gives no inverse name (a computed one2many is virtual);
            // the port takes the natural inverse field of `ir.ui.view`
            FieldDef::one2many("view_ids", "ir.ui.view", "model")
                .compute("_view_ids")
                .string("Views"),
            FieldDef::integer("count")
                .compute("_compute_count")
                .string("Count (Incl. Archived)")
                .help("Total number of records in this model"),
            FieldDef::char("fold_name").string("Fold Field").help(
                "In a Kanban view where columns are records of this model, the value of this \
                 (boolean) field determines which column should be folded by default.",
            ),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_default_field_id", _default_field_id),
            Method::new("_inherited_models", _inherited_models).depends(&[]),
            Method::new("_in_modules", _in_modules).depends(&[]),
            Method::new("_view_ids", _view_ids).depends(&[]),
            Method::new("_compute_count", _compute_count).depends(&[]),
            Method::new("_check_model_name", _check_model_name).constrains(&["model"]),
            Method::new("_check_order", _check_order).constrains(&["order", "field_id"]),
            Method::new("_check_fold_name", _check_fold_name).constrains(&["fold_name"]),
            Method::new("_get", _get),
            Method::new("_get_id", _get_id).ormcache("stable", &["name"]),
            Method::new("_drop_table", _drop_table),
            Method::new("_unlink_if_manual", _unlink_if_manual).ondelete(false),
            Method::new("_unlink_related_attachments", _unlink_related_attachments).ondelete(false),
            Method::new("unlink", unlink),
            Method::new("write", write),
            Method::new("create", create).create_multi(),
            Method::new("name_create", name_create).model(),
            Method::new("_reflect_model_params", _reflect_model_params),
            Method::new("_reflect_models", _reflect_models),
            Method::new("_instanciate_attrs", _instanciate_attrs).model(),
            Method::new("_is_manual_name", _is_manual_name).model(),
            Method::new("_check_manual_name", _check_manual_name).model(),
        ]
    }
}

// ---------------------------------------------------------------------------
// The methods of IrModel (docs/ORM_DESIGN.md §5).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_default_field_id(self)` (ir_model.py:233): the default commands of
    /// the `field_id` one2many.
    pub async fn _default_field_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        if recs.env().context().get("install_mode").map(Value::is_truthy).unwrap_or(false) {
            return Ok(Ret::Value(v!([]))); // no default field when importing
        }
        let mut field_vals = Object::new();
        field_vals.insert("name".to_string(), v!("x_name"));
        field_vals.insert("field_description".to_string(), v!("Name"));
        field_vals.insert("ttype".to_string(), v!("char"));
        field_vals.insert("copied".to_string(), v!(true));
        // Command.create({'name': 'x_name', ...}) → (0, 0, vals)
        let command = Value::Tuple(vec![
            Value::Int(Command::Create.code()),
            Value::Int(0),
            Value::Object(field_vals),
        ]);
        Ok(Ret::Value(Value::Array(vec![command])))
    }
}

odoo_orm::method! {
    /// `_inherited_models(self)` (ir_model.py:259), `@api.depends()`.
    pub async fn _inherited_models(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.set("inherited_model_ids", Value::from(false)).await?;
        for model in recs.iter() {
            let model_name = model.get("model").await?.to_string();
            if recs.env().contains_model(&model_name) {
                let records = recs.env().model(&model_name);
                let parents: Vec<Value> = records
                    .class()
                    .inherits()
                    .keys()
                    .map(|parent| Value::from(parent.as_str()))
                    .collect();
                let matching = recs.search(&in_domain("model", &parents), 0, None, None).await?;
                model.set("inherited_model_ids", ids_value(&matching)?).await?;
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_in_modules(self)` (ir_model.py:267), `@api.depends()`.
    pub async fn _in_modules(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let installed_modules = recs
            .model("ir.module.module")
            .search(&eq_domain("state", &v!("installed")), 0, None, None)
            .await?;
        let installed_names: BTreeSet<String> = installed_modules
            .mapped("name")
            .await?
            .into_iter()
            .map(|name| name.to_string())
            .collect();
        // models.Model._get_external_ids(self): the ORM implementation, not the
        // ir.model.data override
        let xml_ids = recs.get_external_ids().await?;
        let mut xml_ids_by_id: HashMap<Id, Vec<String>> = HashMap::new();
        for (id, names) in xml_ids {
            xml_ids_by_id.insert(id, names);
        }
        for model in recs.iter() {
            let id = model.id()?;
            let module_names: BTreeSet<String> = xml_ids_by_id
                .get(&id)
                .map(|xml_ids| {
                    xml_ids
                        .iter()
                        .map(|xml_id| xml_id.split('.').next().unwrap_or_default().to_string())
                        .collect()
                })
                .unwrap_or_default();
            let common: Vec<String> = installed_names.intersection(&module_names).cloned().collect();
            model.set("modules", Value::from(common.join(", "))).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_view_ids(self)` (ir_model.py:276), `@api.depends()`.
    pub async fn _view_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for model in recs.iter() {
            let model_name = model.get("model").await?.to_string();
            let views = recs
                .model("ir.ui.view")
                .search(&eq_domain("model", &Value::from(model_name)), 0, None, None)
                .await?;
            model.set("view_ids", ids_value(&views)?).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_count(self)` (ir_model.py:281), `@api.depends()`.
    pub async fn _compute_count(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.set("count", Value::from(0)).await?;
        for model in recs.iter() {
            let model_name = model.get("model").await?.to_string();
            if recs.env().contains_model(&model_name) {
                let records = recs.env().model(&model_name);
                if !records.class().is_abstract() && records.class().is_auto() {
                    let query = SQL::format(
                        "SELECT COUNT(*) FROM %s",
                        [SqlArg::Sql(SQL::identifier(&records.class().table())?)],
                    )?;
                    let rows = recs.env().execute_query(&query).await?;
                    // Python: `[[count]] = self.env.execute_query(...)`
                    if rows.len() != 1 || rows[0].len() != 1 {
                        return Err(OdooError::internal(
                            "ir.model._compute_count: expected exactly one row with one column",
                        ));
                    }
                    model.set("count", rows[0][0].clone()).await?;
                }
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_check_model_name(self)` (ir_model.py:290), `@api.constrains('model')`.
    pub async fn _check_model_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for model in recs.iter() {
            if model.get("state").await? == v!("manual") {
                check_manual_name(&model.get("model").await?.to_string())?;
            }
            if !odoo_orm::utils::check_object_name(&model.get("model").await?.to_string()) {
                return Err(OdooError::validation(
                    "The model name can only contain lowercase characters, digits, underscores and dots.",
                ));
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_check_order(self)` (ir_model.py:298), `@api.constrains('order', 'field_id')`.
    pub async fn _check_order(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for model in recs.iter() {
            let order = model.get("order").await?.to_string();
            // regex check for the whole clause ('is it valid sql?')
            if let Err(e) = model._check_qorder(&order) {
                if e.is_user_error() {
                    return Err(OdooError::validation(e.to_string()));
                }
                return Err(e);
            }
            // add MAGIC_COLUMNS to 'stored_fields' in case 'model' has not been
            // initialized yet, or 'field_id' is not up-to-date in cache
            let field_id = model.recs("field_id").await?;
            let stored = field_id.filtered_field("store").await?;
            let mut stored_fields: BTreeSet<String> = stored
                .mapped("name")
                .await?
                .into_iter()
                .map(|name| name.to_string())
                .collect();
            for column in odoo_orm::models_write::MAGIC_COLUMNS {
                stored_fields.insert(column.to_string());
            }
            let model_name = model.get("model").await?.to_string();
            if recs.env().contains_model(&model_name) {
                // add fields inherited from models specified via code if they are already loaded
                let class = recs.env().registry().get_model(&model_name)?;
                for (fname, field) in class.fields.iter() {
                    // Python: `fval.inherited and fval.base_field.store`; the
                    // port has no `base_field`, the default of `store` stands in
                    if field.inherited && field.store != Some(false) {
                        stored_fields.insert(fname.clone());
                    }
                }
            }
            let order_fields: Vec<String> =
                RE_ORDER_FIELDS.captures_iter(&order).map(|captures| captures[1].to_string()).collect();
            for field in order_fields {
                if !stored_fields.contains(&field) {
                    return Err(OdooError::validation(format!(
                        "Unable to order by {field}: fields used for ordering must be present on the model and stored."
                    )));
                }
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_check_fold_name(self)` (ir_model.py:323), `@api.constrains('fold_name')`.
    pub async fn _check_fold_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for model in recs.iter() {
            let fold_name = model.get("fold_name").await?;
            if fold_name.is_truthy() {
                let field_id = model.recs("field_id").await?;
                let names: Vec<String> =
                    field_id.mapped("name").await?.into_iter().map(|name| name.to_string()).collect();
                if !names.contains(&fold_name.to_string()) {
                    return Err(OdooError::validation(
                        "The value of 'Fold Field' should be a field name of the model.",
                    ));
                }
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_get(name)` (ir_model.py:331): return the (sudoed) `ir.model` record
    /// with the given name. The result may be an empty recordset if the model
    /// is not found.
    pub async fn _get(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let name: Option<String> = p.opt("name")?;
        p.done()?;
        let model_id = match name.filter(|name| !name.is_empty()) {
            Some(name) => get_id(recs, &name).await?,
            None => None,
        };
        let ids: Vec<Id> = model_id.and_then(|id| id.as_i64()).map(Id::Db).into_iter().collect();
        Ok(Ret::Records(recs.sudo(true).browse(ids)))
    }
}

odoo_orm::method! {
    /// `_get_id(name)` (ir_model.py:338), `@api.ormcache('name', cache='stable')`.
    pub async fn _get_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let name: String = p.get("name", String::new())?;
        p.done()?;
        Ok(Ret::Value(get_id(recs, &name).await?.unwrap_or_else(|| null)))
    }
}

odoo_orm::method! {
    /// `_drop_table(self)` (ir_model.py:344).
    pub async fn _drop_table(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for model in recs.iter() {
            let model_name = model.get("model").await?.to_string();
            if recs.env().contains_model(&model_name) {
                let current_model = recs.env().model(&model_name);
                if current_model.class().is_abstract() {
                    continue;
                }
                let table = current_model.class().table();
                match sql::table_kind(recs.env().cr(), &table).await? {
                    Some(sql::TableKind::View) => {
                        let query =
                            SQL::format("DROP VIEW %s", [SqlArg::Sql(SQL::identifier(&table)?)])?;
                        recs.env().cr().execute_sql(&query).await?;
                    }
                    Some(sql::TableKind::Regular) => {
                        let query = SQL::format(
                            "DROP TABLE %s CASCADE",
                            [SqlArg::Sql(SQL::identifier(&table)?)],
                        )?;
                        recs.env().cr().execute_sql(&query).await?;
                    }
                    Some(kind) => {
                        log::warn!(
                            target: LOGGER,
                            "Unable to drop table {table:?} of model {model_name:?}: unmanaged or unknown table type {kind:?}"
                        );
                    }
                    None => {}
                }
            } else {
                log::warn!(
                    target: LOGGER,
                    "The model {model_name} could not be dropped because it did not exist in the registry."
                );
            }
        }
        Ok(Ret::Value(v!(true)))
    }
}

odoo_orm::method! {
    /// `_unlink_if_manual(self)` (ir_model.py:366), `@api.ondelete(at_uninstall=False)`.
    pub async fn _unlink_if_manual(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        if recs.env().context().get("force_delete").map(Value::is_truthy).unwrap_or(false) {
            return Ok(Ret::None);
        }
        // Prevent manual deletion of module tables
        for model in recs.iter() {
            if model.get("state").await? != v!("manual") {
                let name = model.get("name").await?;
                return Err(OdooError::user(format!(
                    "Model \u{201c}{name}\u{201d} contains module data and cannot be removed."
                )));
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_unlink_related_attachments(self)` (ir_model.py:375),
    /// `@api.ondelete(at_uninstall=False)`: delete attachment associated with
    /// the models being deleted.
    pub async fn _unlink_related_attachments(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let models = Value::Tuple(recs.mapped("model").await?.into_iter().collect());
        // Get files attached solely to the models being deleted (and none other)
        let fname_rows = recs.env().execute_query(&SQL::format(
            r#"
            SELECT DISTINCT store_fname
            FROM ir_attachment
            WHERE res_model IN %s AND store_fname IS NOT NULL
            EXCEPT
            SELECT store_fname
            FROM ir_attachment
            WHERE res_model NOT IN %s
            "#,
            [SqlArg::Value(models.clone()), SqlArg::Value(models.clone())],
        )?)
        .await?;
        recs.env()
            .execute_query(&SQL::format(
                "DELETE FROM ir_attachment WHERE res_model IN %s",
                [SqlArg::Value(models)],
            )?)
            .await?;
        for row in fname_rows {
            let fname = row.into_iter().next().unwrap_or_else(|| null);
            recs.model("ir.attachment").call("_file_delete", &[fname], &Object::new()).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `unlink(self)` (ir_model.py:402).
    pub async fn unlink(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // prevent screwing up fields that depend on these models' fields
        let manual_models = recs
            .filtered(|model| {
                Box::pin(async move { Ok(model.get("state").await? == v!("manual")) })
            })
            .await?;
        let manual_fields = manual_models
            .recs("field_id")
            .await?
            .filtered(|field| Box::pin(async move { Ok(field.get("state").await? == v!("manual")) }))
            .await?;
        manual_fields.call("_prepare_update", &[], &Object::new()).await?;
        let other_fields = recs.difference(&manual_models)?.recs("field_id").await?;
        other_fields.call("_prepare_update", &[], &Object::new()).await?;

        // delete fields whose comodel is being removed
        let model_names = recs.mapped("model").await?;
        recs.model("ir.model.fields")
            .search(&in_domain("relation", &model_names), 0, None, None)
            .await?
            .call("unlink", &[], &Object::new())
            .await?;

        // delete ir_crons created by user
        let cron_ids: Vec<Value> = recs.int_ids()?.into_iter().map(Value::from).collect();
        let crons = recs
            .model("ir.cron")
            .with_context(vals! {"active_test": false})
            .search(&in_domain("model_id", &cron_ids), 0, None, None)
            .await?;
        if !crons.is_empty() {
            crons.call("unlink", &[], &Object::new()).await?;
        }

        // delete related ir_model_data
        let model_data = recs
            .model("ir.model.data")
            .search(&in_domain("model", &model_names), 0, None, None)
            .await?;
        if !model_data.is_empty() {
            model_data.call("unlink", &[], &Object::new()).await?;
        }

        recs.call("_drop_table", &[], &Object::new()).await?;
        let res = cx.call_super(recs, args, kwargs).await?;

        // Reload registry for normal unlink only. For module uninstall, the
        // reload is done independently in odoo.modules.loading.
        if recs.env().registry().uninstalling_modules.is_empty() {
            // setup models; this automatically removes custom model from registry
            recs.env().flush_all().await?;
            todo!(
                "TODO(port): ir_model.py:429 uses registry._setup_models__ \
                 (needs a mutable Registry from the shared Arc; unit orm-registry)"
            );
        }
        Ok(res)
    }
}

odoo_orm::method! {
    /// `write(vals)` (ir_model.py:433).
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        for unmodifiable_field in ["model", "state", "abstract", "transient"] {
            if let Some(new_value) = vals.get(unmodifiable_field) {
                for rec in recs.iter() {
                    if !rec.get(unmodifiable_field).await?.py_eq(new_value) {
                        let field = recs.class().get_field(unmodifiable_field)?;
                        let description =
                            field.string.clone().unwrap_or_else(|| capitalize(&field.name));
                        return Err(OdooError::user(format!(
                            "Field {description} cannot be modified on models."
                        )));
                    }
                }
            }
        }
        // Filter out operations 4 from field id, because the web client always
        // writes (4,id,False) even for non dirty items.
        let mut vals = vals;
        if let Some(ops) = vals.get_mut("field_id") {
            if let Some(items) = ops.as_array_mut() {
                items.retain(|op| op.idx(0).map(|code| code.as_i64()) != Some(Some(Command::Link.code())));
            }
        }
        let res = cx.call_super(recs, &[Value::Object(vals.clone())], kwargs).await?;
        if !recs.ids().iter().any(Id::is_truthy) {
            return Ok(res);
        }
        // ordering has been changed, reload registry to reflect update + signaling
        if vals.contains_key("order") || vals.contains_key("fold_name") {
            recs.env().flush_all().await?; // _setup_models__ need to fetch the updated values from the db
            // incremental setup will reload custom models
            todo!(
                "TODO(port): ir_model.py:448 uses registry._setup_models__ \
                 (needs a mutable Registry from the shared Arc; unit orm-registry)"
            );
        }
        if vals.contains_key("rule_ids") || vals.contains_key("access_ids") {
            // for env['ir.access']._get_all_access
            recs.env().transaction().invalidate_ormcache("stable");
        }
        Ok(res)
    }
}

odoo_orm::method! {
    /// `create(vals_list)` (ir_model.py:454), `@api.model_create_multi`.
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list: Value = p.get("vals_list", Value::Null)?;
        p.done()?;
        let vals_items: Vec<Value> = match &vals_list {
            // backward compatibility: `vals_list` may be a dictionary
            Value::Object(_) => vec![vals_list.clone()],
            _ => Vec::<Value>::from_value(&vals_list)?,
        };
        let res = cx.call_super(recs, args, kwargs).await?;
        let mut manual_models: Vec<Value> = Vec::new();
        for vals in &vals_items {
            let state = vals.get("state").cloned().unwrap_or_else(|| v!("manual"));
            if state == v!("manual") {
                manual_models.push(vals.get("model").cloned().unwrap_or_else(|| null));
            }
        }
        if !manual_models.is_empty() {
            // setup models; this automatically adds model in registry
            recs.env().flush_all().await?;
            // incremental setup will reload custom models, then update database
            // schema (registry._setup_models__ + registry.init_models)
            todo!(
                "TODO(port): ir_model.py:464 uses registry._setup_models__ and \
                 registry.init_models (need a mutable Registry from the shared Arc; unit orm-registry)"
            );
        }
        if let Ret::Records(created) = &res {
            if !created.is_empty() {
                // for env['ir.access']._get_all_access
                recs.env().transaction().invalidate_ormcache("stable");
            }
        }
        Ok(res)
    }
}

odoo_orm::method! {
    /// `name_create(name)` (ir_model.py:472), `@api.model`: infer the model
    /// from the name. E.g.: 'My New Model' should become 'x_my_new_model'.
    pub async fn name_create(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let name: String = p.get("name", String::new())?;
        p.done()?;
        let model = format!("x_{}", name.to_lowercase().split(' ').collect::<Vec<_>>().join("_"));
        let mut vals = Object::new();
        vals.insert("name".to_string(), Value::from(name));
        vals.insert("model".to_string(), Value::from(model));
        let ir_model = match recs.call("create", &[Value::Object(vals)], &Object::new()).await? {
            Ret::Records(records) => records,
            _ => return Err(OdooError::internal("create() did not return a recordset")),
        };
        let id = ir_model.id()?;
        let display_name = ir_model.get("display_name").await?;
        Ok(Ret::Value(Value::Tuple(vec![id.to_value(), display_name])))
    }
}

odoo_orm::method! {
    /// `_reflect_model_params(model)` (ir_model.py:481): return the values to
    /// write to the database for the given model. Deviation: Python passes the
    /// registry class; the port passes the model name (a recordset cannot
    /// travel through the dynamic call).
    pub async fn _reflect_model_params(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_name: String = p.get("model", String::new())?;
        p.done()?;
        Ok(Ret::Value(Value::Object(reflect_model_params(recs, &model_name).await?)))
    }
}

/// The body of `_reflect_model_params` (ir_model.py:481).
async fn reflect_model_params(recs: &Records, model_name: &str) -> OdooResult<Object> {
    let registry = Arc::clone(recs.env().registry());
    let class = registry.get_model(model_name)?;
    let custom = {
        let compositions = registry.models_meta();
        compositions.get(model_name).map(|c| c.custom).unwrap_or(false)
    };
    // Python collects the `_explanation` attributes of the classes in the MRO
    // and the first `__doc__`; the port's model definitions carry neither (see
    // the status file), so both stay empty.
    let explanations: Vec<String> = Vec::new();
    let mut params = Object::new();
    params.insert("model".to_string(), Value::from(model_name));
    params.insert("name".to_string(), Value::from(class.description()));
    params.insert(
        "explanation".to_string(),
        if explanations.is_empty() {
            Value::from(false)
        } else {
            Value::from(explanations.join("\n\n"))
        },
    );
    params.insert("order".to_string(), Value::from(class.order()));
    params.insert("info".to_string(), Value::from(false));
    params.insert("state".to_string(), if custom { v!("manual") } else { v!("base") });
    params.insert("abstract".to_string(), Value::from(class.is_abstract()));
    params.insert("transient".to_string(), Value::from(class.is_transient()));
    params.insert("fold_name".to_string(), v!(DEFAULT_FOLD_NAME));
    Ok(params)
}

odoo_orm::method! {
    /// `_reflect_models(model_names)` (ir_model.py:503): reflect the given models.
    pub async fn _reflect_models(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_names: Vec<String> = p.get("model_names", Vec::new())?;
        p.done()?;
        // determine expected and existing rows
        let mut expected_rows = Vec::with_capacity(model_names.len());
        for model_name in &model_names {
            expected_rows.push(reflect_model_params(recs, model_name).await?);
        }
        if expected_rows.is_empty() {
            // Python: `list(rows[0])` raises IndexError on an empty list
            return Err(OdooError::internal("ir.model._reflect_models: empty model_names"));
        }
        let mut cols: Vec<String> = vec!["model".to_string()];
        for key in expected_rows[0].keys() {
            if key != "model" && !cols.contains(key) {
                cols.push(key.clone());
            }
        }
        let expected: Vec<Vec<Value>> = expected_rows
            .iter()
            .map(|row| cols.iter().map(|col| row.get(col).cloned().unwrap_or_else(|| null)).collect())
            .collect();

        let mut model_ids: Vec<(String, Value)> = Vec::new();
        let mut existing: HashMap<String, Vec<Value>> = HashMap::new();
        let mut fnames: Vec<&str> = vec!["id"];
        fnames.extend(cols.iter().map(String::as_str));
        for row in select_en(recs, &fnames, &model_names).await? {
            let name = row[1].to_string();
            model_ids.push((name.clone(), row[0].clone()));
            existing.insert(name, row[1..].to_vec());
        }

        // create or update rows
        let rows: Vec<Vec<Value>> = expected
            .iter()
            .filter(|row| {
                existing
                    .get(&row[0].to_string())
                    .map(|old| old.len() != row.len() || old.iter().zip(row.iter()).any(|(a, b)| !a.py_eq(b)))
                    .unwrap_or(true)
            })
            .cloned()
            .collect();
        if !rows.is_empty() {
            let col_refs: Vec<&str> = cols.iter().map(String::as_str).collect();
            let ids = upsert_en(recs, &col_refs, &rows, &["model"]).await?;
            for (row, id) in rows.iter().zip(&ids) {
                model_ids.push((row[0].to_string(), id.clone()));
            }
            // self.pool.post_init(mark_modified, self.browse(ids), cols[1:])
            let modified_fnames = cols[1..].to_vec();
            let modified_ids: Vec<Value> = ids.clone();
            let recs_for_post_init = recs.clone();
            recs.env().registry().post_init(Arc::new(move || {
                let ids = modified_ids.clone();
                let fnames = modified_fnames.clone();
                let recs = recs_for_post_init.clone();
                Box::pin(async move {
                    let records = recs.browse(
                        ids.iter().filter_map(|id| id.as_i64()).map(Id::Db).collect::<Vec<_>>(),
                    );
                    mark_modified(&records, &fnames).await
                })
            }));
        }

        // update their XML id
        let module = recs.env().context().opt_str("module")?.map(str::to_string);
        let Some(module) = module.filter(|module| !module.is_empty()) else {
            return Ok(Ret::None);
        };
        let mut data_list: Vec<(String, Records)> = Vec::new();
        for (model_name, model_id) in &model_ids {
            // model._module is the name of the module that last extended model
            if class_module(recs, model_name).as_deref() == Some(module.as_str()) {
                let xml_id = model_xmlid(&module, model_name);
                let record = recs.browse(
                    model_id.as_i64().map(Id::Db).into_iter().collect::<Vec<_>>(),
                );
                data_list.push((xml_id, record));
            }
        }
        let _ = data_list; // consumed by ir.model.data._update_xmlids
        todo!(
            "TODO(port): ir_model.py:540 uses ir.model.data._update_xmlids(data_list) \
             (unit base-ir-model-data)"
        );
    }
}

odoo_orm::method! {
    /// `_instanciate_attrs(model_data)` (ir_model.py:542), `@api.model`:
    /// return the attributes to instanciate a custom model definition class
    /// corresponding to ``model_data``.
    pub async fn _instanciate_attrs(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_data: Object = p.get("model_data", Object::new())?;
        p.done()?;
        let value = |key: &str| model_data.get(key).cloned().unwrap_or_else(|| null);
        let mut attrs = Object::new();
        attrs.insert("_name".to_string(), value("model"));
        attrs.insert("_description".to_string(), value("name"));
        attrs.insert("_module".to_string(), Value::from(false));
        attrs.insert("_custom".to_string(), Value::from(true));
        attrs.insert("_abstract".to_string(), Value::from(value("abstract").is_truthy()));
        attrs.insert("_transient".to_string(), Value::from(value("transient").is_truthy()));
        attrs.insert("_order".to_string(), value("order"));
        attrs.insert("_fold_name".to_string(), value("fold_name"));
        attrs.insert("__doc__".to_string(), value("info"));
        Ok(Ret::Value(Value::Object(attrs)))
    }
}

odoo_orm::method! {
    /// `_is_manual_name(name)` (ir_model.py:559), `@api.model`.
    pub async fn _is_manual_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let name: String = p.get("name", String::new())?;
        p.done()?;
        Ok(Ret::Value(Value::from(is_manual_name(&name))))
    }
}

/// The body of `_is_manual_name` (ir_model.py:559).
fn is_manual_name(name: &str) -> bool {
    name.starts_with("x_")
}

odoo_orm::method! {
    /// `_check_manual_name(name)` (ir_model.py:563), `@api.model`.
    pub async fn _check_manual_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let name: String = p.get("name", String::new())?;
        p.done()?;
        check_manual_name(&name)?;
        Ok(Ret::None)
    }
}

/// The body of `_check_manual_name` (ir_model.py:563).
fn check_manual_name(name: &str) -> OdooResult<()> {
    if !is_manual_name(name) {
        return Err(OdooError::validation("The model name must start with 'x_'."));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// The model classes of this unit file, for `models::all()`.
// ---------------------------------------------------------------------------

/// The classes of this unit, in the order of the Python file (`Base` must be
/// the first model declared in the module).
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![
        Arc::new(Base),
        Arc::new(Unknown),
        Arc::new(IrModel),
        Arc::new(reflect::IrModelInherit),
        Arc::new(reflect::IrModelConstraint),
        Arc::new(reflect::IrModelRelation),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::environments::Environment;
    use odoo_orm::model_class::MethodChain;
    use odoo_orm::registry::Registry;

    #[test]
    fn test_model_xmlid() {
        assert_eq!(model_xmlid("base", "res.partner"), "base.model_res_partner");
    }

    #[test]
    fn test_field_xmlid() {
        assert_eq!(field_xmlid("base", "res.partner", "name"), "base.field_res_partner__name");
    }

    #[test]
    fn test_selection_xmlid() {
        assert_eq!(
            selection_xmlid("base", "res.partner", "state", "draft"),
            "base.selection__res_partner__state__draft"
        );
        // the model, field and value names are sanitized
        assert_eq!(
            selection_xmlid("base", "a.b", "f", "x.y z"),
            "base.selection__a_b__f__x_y_z"
        );
    }

    #[test]
    fn test_re_order_fields() {
        let order = "x_sequence asc, id desc, name";
        let fields: Vec<String> =
            RE_ORDER_FIELDS.captures_iter(order).map(|c| c[1].to_string()).collect();
        assert_eq!(fields, vec!["x_sequence", "id", "name"]);
        // quoted names and mixed case directions
        let order = "\"name\" ASC";
        let fields: Vec<String> =
            RE_ORDER_FIELDS.captures_iter(order).map(|c| c[1].to_string()).collect();
        assert_eq!(fields, vec!["name"]);
    }

    #[test]
    fn test_is_manual_name_and_check() {
        assert!(is_manual_name("x_my_model"));
        assert!(!is_manual_name("res.partner"));
        assert!(check_manual_name("x_my_model").is_ok());
        let err = check_manual_name("res.partner").unwrap_err();
        assert_eq!(err.exception_type(), "ValidationError");
        assert!(err.to_string().contains("must start with 'x_'"), "{err}");
    }

    #[test]
    fn test_make_compute_parses_dependencies() {
        let (_compute, deps) = make_compute("self.count = 1", "a , b,c");
        assert_eq!(deps, vec!["a", "b", "c"]);
        let (_compute, deps) = make_compute("pass", "");
        assert!(deps.is_empty());
    }

    #[test]
    fn test_safe_eval_base() {
        let base = safe_eval_base();
        assert!(base.contains_key("BinaryBytes"));
        assert!(base.contains_key("datetime"));
        assert!(base.contains_key("dateutil"));
        assert!(base.contains_key("time"));
    }

    #[tokio::test]
    async fn test_query_insert_sql() {
        let cr = Cursor::null("test_db");
        let mut row = Object::new();
        row.insert("model".to_string(), v!("x_test"));
        row.insert("name".to_string(), v!("Test"));
        let ids = query_insert(&cr, "ir_model", &[row.clone(), row]).await.unwrap();
        // a null cursor selects nothing
        assert!(ids.is_empty());
        let query = cr.last_query().await.unwrap();
        assert!(
            query.contains(
                "INSERT INTO \"ir_model\" (\"model\",\"name\") VALUES ('x_test', 'Test'),('x_test', 'Test') RETURNING id"
            ),
            "{query}"
        );
    }

    #[tokio::test]
    async fn test_query_insert_splits_at_in_max() {
        let cr = Cursor::null("test_db");
        let rows: Vec<Object> = (0..(IN_MAX + 5))
            .map(|i| {
                let mut row = Object::new();
                row.insert("model".to_string(), Value::from(format!("x_{i}")));
                row
            })
            .collect();
        query_insert(&cr, "ir_model", &rows).await.unwrap();
        let query = cr.last_query().await.unwrap();
        // the last batch holds the 5 remaining rows
        assert!(query.contains("VALUES ('x_1000'),('x_1001'),('x_1002'),('x_1003'),('x_1004')"), "{query}");
    }

    #[tokio::test]
    async fn test_query_update_sql() {
        let cr = Cursor::null("test_db");
        let mut values = Object::new();
        values.insert("name".to_string(), v!("Test"));
        values.insert("id".to_string(), v!(1));
        let ids = query_update(&cr, "ir_model", &values, &["id".to_string()]).await.unwrap();
        assert!(ids.is_empty());
        let query = cr.last_query().await.unwrap();
        assert_eq!(query, "UPDATE \"ir_model\" SET \"name\" = 'Test' WHERE \"id\" = 1 RETURNING id");
    }

    /// A minimal registry with the `ir.model` class of this unit, so that the
    /// methods dispatch through the chain like in production.
    fn ir_model_recs() -> (Environment, Records) {
        let mut registry = Registry::init("test_db_ir_model", Vec::new());
        let mut class = ModelClass::new("ir.model", IrModel.meta());
        class.fields.insert("model".into(), FieldDef::char("model"));
        class.fields.insert("name".into(), FieldDef::char("name"));
        class.fields.insert("state".into(), FieldDef::selection(
            "state",
            SelectionSpec::Static(vec![
                ("manual".to_string(), "Custom".to_string()),
                ("base".to_string(), "Base".to_string()),
            ]),
        ));
        class.fields.insert("fold_name".into(), FieldDef::char("fold_name"));
        let mut by_name: std::collections::BTreeMap<&'static str, Vec<Method>> = Default::default();
        for method in IrModel.methods() {
            by_name.entry(method.name).or_default().push(method);
        }
        for (name, chain) in by_name {
            class.methods.insert(name.to_string(), Arc::new(MethodChain::from_methods(chain)));
        }
        registry.set_model("ir.model", Arc::new(class));
        let env = Environment::detached(Arc::new(registry));
        let class = env.registry().get_model("ir.model").unwrap();
        (env.clone(), Records::new(env, class, ()))
    }

    #[tokio::test]
    async fn test_instanciate_attrs() {
        let (_env, recs) = ir_model_recs();
        let mut model_data = Object::new();
        model_data.insert("model".to_string(), v!("x_test"));
        model_data.insert("name".to_string(), v!("Test"));
        model_data.insert("order".to_string(), v!("id"));
        model_data.insert("abstract".to_string(), v!(false));
        model_data.insert("transient".to_string(), v!(false));
        model_data.insert("fold_name".to_string(), v!("fold"));
        model_data.insert("info".to_string(), v!("docs"));
        let ret = recs
            .call("_instanciate_attrs", &[Value::Object(model_data)], &Object::new())
            .await
            .unwrap();
        let Ret::Value(attrs) = ret else { panic!("expected a value") };
        assert_eq!(attrs.get("_name").and_then(Value::as_str), Some("x_test"));
        assert_eq!(attrs.get("_description").and_then(Value::as_str), Some("Test"));
        assert_eq!(attrs.get("_custom").map(Value::is_truthy), Some(true));
        assert_eq!(attrs.get("_module").map(Value::is_truthy), Some(false));
        assert_eq!(attrs.get("_abstract").map(Value::is_truthy), Some(false));
        assert_eq!(attrs.get("_order").and_then(Value::as_str), Some("id"));
        assert_eq!(attrs.get("__doc__").and_then(Value::as_str), Some("docs"));
    }

    #[tokio::test]
    async fn test_default_field_id_commands() {
        let (_env, recs) = ir_model_recs();
        let ret = recs.call("_default_field_id", &[], &Object::new()).await.unwrap();
        let Ret::Value(commands) = ret else { panic!("expected a value") };
        let commands = commands.as_array().unwrap();
        assert_eq!(commands.len(), 1);
        let command = commands[0].as_slice().unwrap();
        assert_eq!(command[0].as_i64(), Some(Command::Create.code()));
        let vals = command[2].as_object().unwrap();
        assert_eq!(vals.get("name").and_then(Value::as_str), Some("x_name"));
        assert_eq!(vals.get("ttype").and_then(Value::as_str), Some("char"));

        // no default field when importing
        let recs = recs.with_context(vals! {"install_mode": true});
        let ret = recs.call("_default_field_id", &[], &Object::new()).await.unwrap();
        let Ret::Value(commands) = ret else { panic!("expected a value") };
        assert!(commands.as_array().unwrap().is_empty());
    }
}
