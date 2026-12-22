//! Port of `odoo/addons/base/models/ir_model.py` (unit base-ir-model), the
//! reflection models: `IrModelInherit` (Python lines 1651-1733),
//! `IrModelConstraint` (2087-2234) and `IrModelRelation` (2237-2300).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use odoo::prelude::*;
use odoo_tools::misc::OrderedSet;
use odoo_tools::sql::{self, CursorSqlExt, SqlArg, SQL};
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::{Method, Params, Ret};

// The `method!` macro is exported at the crate root of `odoo_orm`.
use odoo_orm::method;
use odoo_orm::model_class::SqlConstraint;
use odoo_orm::prelude::*;
use odoo_orm::table_objects::TableObjectKind;

use super::{
    get_id, ir_model_fields_get_ids, model_name_of, opt_i64, post_init_mark_modified, upsert_en,
    LOGGER,
};

/// The key of a reflected inheritance: `(model_id, parent_id,
/// parent_field_id)` (Python: the tuple item of `module_mapping`).
type InheritKey = (Option<i64>, Option<i64>, Option<i64>);

// ---------------------------------------------------------------------------
// IrModelInherit (ir_model.py:1651-1733)
// ---------------------------------------------------------------------------

/// `ir.model.inherit`.
pub struct IrModelInherit;

impl ModelDef for IrModelInherit {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("ir.model.inherit")
            .description("Model Inheritance Tree")
            .log_access(false)
            .sql_constraint(SqlConstraint::new(
                "uniq", // `_uniq` (ir_model.py:1660)
                "UNIQUE(model_id, parent_id)",
                "Models inherits from another only once",
            ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2one("model_id", "ir.model").required(true).ondelete("cascade"),
            FieldDef::many2one("parent_id", "ir.model").required(true).ondelete("cascade"),
            // in case of inherits
            FieldDef::many2one("parent_field_id", "ir.model.fields").ondelete("cascade"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("_reflect_inherits", _reflect_inherits)]
    }
}

method! {
    /// `_reflect_inherits(model_names)` (ir_model.py:1662): reflect the given
    /// models' inherits (_inherit and _inherits).
    pub async fn _reflect_inherits(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_names: Vec<String> = p.get("model_names", Vec::new())?;
        p.done()?;
        // Python: `module_mapping = defaultdict(OrderedSet)`
        let mut module_mapping: std::collections::BTreeMap<InheritKey, OrderedSet<String>> =
            Default::default();
        for model_name in &model_names {
            let get_field_id = ir_model_fields_get_ids(recs, model_name).await?;
            let model_id = get_id(recs, model_name).await?.and_then(|id| id.as_i64());
            if !recs.env().contains_model(model_name) {
                // Python: `self.env[model_name]` raises KeyError
                return Err(OdooError::internal(format!("KeyError: {model_name:?}")));
            }
            // Python walks `reversed(type(model).mro())`, one iteration per
            // model definition class: the port walks the model's definitions
            // least-derived first, the same order.
            let defs: Vec<Arc<dyn ModelDef>> = {
                let compositions = recs.env().registry().models_meta();
                compositions
                    .get(model_name)
                    .map(|composition| composition.defs.clone())
                    .unwrap_or_default()
            };
            for def in defs.iter().rev() {
                let meta = def.meta();
                let mut items: Vec<InheritKey> = Vec::new();
                for parent_name in &meta.inherit {
                    if parent_name == "base" || parent_name == model_name {
                        continue;
                    }
                    let parent_id = get_id(recs, parent_name).await?.and_then(|id| id.as_i64());
                    items.push((model_id, parent_id, None));
                }
                for (parent_name, field) in &meta.inherits {
                    let parent_id = get_id(recs, parent_name).await?.and_then(|id| id.as_i64());
                    let field_id = get_field_id.get(field).and_then(|id| id.as_i64());
                    items.push((model_id, parent_id, field_id));
                }
                for item in items {
                    module_mapping
                        .entry(item)
                        .or_insert_with(|| OrderedSet::new(Vec::new()))
                        .add(def.module().to_string());
                }
            }
        }
        if module_mapping.is_empty() {
            return Ok(Ret::None);
        }

        let cr = recs.env().cr();
        cr.execute(
            r#"
                SELECT i.id, i.model_id, i.parent_id, i.parent_field_id
                  FROM ir_model_inherit i
                  JOIN ir_model m
                    ON m.id = i.model_id
                 WHERE m.model IN %s
            "#,
            &[Value::Tuple(
                model_names.iter().map(|name| Value::from(name.as_str())).collect(),
            )],
        )
        .await?;
        let mut inh_ids: HashMap<InheritKey, Value> = HashMap::new();
        let mut existing: HashMap<(Option<i64>, Option<i64>), Option<i64>> = HashMap::new();
        for row in cr.fetchall().await? {
            let iid = row.first().cloned().unwrap_or_else(|| null);
            let model_id = row.get(1).and_then(Value::as_i64);
            let parent_id = row.get(2).and_then(Value::as_i64);
            let parent_field_id = row.get(3).and_then(Value::as_i64);
            inh_ids.insert((model_id, parent_id, parent_field_id), iid);
            existing.insert((model_id, parent_id), parent_field_id);
        }

        let cols = ["model_id", "parent_id", "parent_field_id"];
        let rows: Vec<InheritKey> = module_mapping
            .keys()
            .filter(|item| existing.get(&(item.0, item.1)).map_or(true, |pf| *pf != item.2))
            .copied()
            .collect();
        if !rows.is_empty() {
            let row_values: Vec<Vec<Value>> = rows
                .iter()
                .map(|(model_id, parent_id, parent_field_id)| {
                    vec![opt_i64(*model_id), opt_i64(*parent_id), opt_i64(*parent_field_id)]
                })
                .collect();
            let ids = upsert_en(recs, &cols, &row_values, &["model_id", "parent_id"]).await?;
            for (item, id) in rows.iter().zip(&ids) {
                inh_ids.insert(*item, id.clone());
            }
            // self.pool.post_init(mark_modified, self.browse(ids), cols[1:])
            post_init_mark_modified(recs, &ids, &cols[1..].iter().map(|col| col.to_string()).collect::<Vec<_>>());
        }

        // update their XML id
        let mut browse_ids: Vec<Id> = Vec::new();
        for (model_id, parent_id, _) in module_mapping.keys() {
            for id in [model_id, parent_id] {
                if let Some(id) = id {
                    browse_ids.push(Id::Db(*id));
                }
            }
        }
        let ir_model = recs.model("ir.model").browse(browse_ids);
        ir_model.fetch(Some(&["model"])).await?;
        let mut data_list: Vec<(String, Records)> = Vec::new();
        for ((model_id, parent_id, parent_field_id), modules) in &module_mapping {
            let model_name = model_name_of(recs, *model_id).await?.replace('.', "_");
            let parent_name = model_name_of(recs, *parent_id).await?.replace('.', "_");
            let record_id = inh_ids
                .get(&(*model_id, *parent_id, *parent_field_id))
                .and_then(|id| id.as_i64());
            let Some(record_id) = record_id else {
                // Python: `inh_ids[key]` raises KeyError
                return Err(OdooError::internal(
                    "ir.model.inherit._reflect_inherits: reflected inheritance id not found",
                ));
            };
            for module in modules.iter() {
                data_list.push((
                    format!("{module}.model_inherit__{model_name}__{parent_name}"),
                    recs.browse(vec![Id::Db(record_id)]),
                ));
            }
        }
        let _ = data_list; // consumed by ir.model.data._update_xmlids
        todo!(
            "TODO(port): ir_model.py:1733 uses ir.model.data._update_xmlids(data_list) \
             (unit base-ir-model-data)"
        );
    }
}

// ---------------------------------------------------------------------------
// IrModelConstraint (ir_model.py:2087-2234)
// ---------------------------------------------------------------------------

/// `ir.model.constraint`: this model tracks PostgreSQL indexes, foreign keys
/// and constraints used by Odoo models.
pub struct IrModelConstraint;

impl ModelDef for IrModelConstraint {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("ir.model.constraint")
            .description("Model Constraint")
            .sql_constraint(SqlConstraint::new(
                "module_name_uniq", // `_module_name_uniq` (ir_model.py:2108)
                "UNIQUE (name, module)",
                "Constraints with the same name are unique per module.",
            ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // Python gives `copy=lambda c: f'{c.name}_name'`, which the port's
            // `FieldDef::copy` (a boolean) cannot express; the default stands in
            FieldDef::char("name")
                .string("Constraint")
                .required(true)
                .index(true)
                .readonly(true)
                .help("PostgreSQL constraint or foreign key name."),
            FieldDef::char("definition")
                .help("PostgreSQL constraint definition")
                .readonly(true),
            FieldDef::char("message")
                .help("Error message returned when the constraint is violated.")
                .translate(true),
            FieldDef::many2one("model", "ir.model")
                .required(true)
                .ondelete("cascade")
                .index(true)
                .readonly(true),
            FieldDef::many2one("module", "ir.module.module")
                .required(true)
                .index(true)
                .ondelete("cascade")
                .readonly(true),
            FieldDef::char("type")
                .string("Constraint Type")
                .required(true)
                .size(1)
                .readonly(true)
                .help("Type of the constraint: `f` for a foreign key, `u` for other constraints."),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("unlink", constraint_unlink),
            Method::new("_reflect_constraint", _reflect_constraint),
            Method::new("_reflect_constraints", _reflect_constraints),
            Method::new("_reflect_table_object", _reflect_table_object),
        ]
    }
}

method! {
    /// `unlink(self)` (ir_model.py:2111) of `ir.model.constraint`.
    pub async fn constraint_unlink(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.check_access("unlink").await?;
        let ids_set: HashSet<i64> = HashSet::from_iter(recs.int_ids()?);
        for data in recs.sorted(Some("id"), true).await?.iter() {
            let name = data.get("name").await?.to_string();
            let data_model = data.recs("model").await?;
            let data_model_name = if data_model.is_empty() {
                // Python would crash on a missing ir.model row (False.replace)
                String::new()
            } else {
                data_model.get("model").await?.to_string()
            };
            let table = if recs.env().contains_model(&data_model_name) {
                recs.env().model(&data_model_name).class().table()
            } else {
                data_model_name.replace('.', "_")
            };

            // double-check we are really going to delete all the owners of this schema element
            let rows = recs.env().execute_query(&SQL::format(
                "SELECT id from ir_model_constraint where name=%s",
                [SqlArg::Value(Value::from(&name))],
            )?)
            .await?;
            let external_ids: HashSet<i64> = rows
                .into_iter()
                .filter_map(|row| row.into_iter().next().and_then(|id| id.as_i64()))
                .collect();
            if external_ids.iter().any(|id| !ids_set.contains(id)) {
                // as installed modules have defined this element we must not delete it!
                continue;
            }

            let typ = data.get("type").await?.to_string();
            if typ == "f" || typ == "u" {
                // test if FK exists on this table
                // Since type='u' means any "other" constraint, to avoid issues we limit to
                // 'c' -> check, 'u' -> unique, 'x' -> exclude constraints, effective leaving
                // out 'p' -> primary key and 'f' -> foreign key, constraints.
                // For 'f', it could be on a related m2m table, in which case we ignore it.
                // See: https://www.postgresql.org/docs/9.5/catalog-pg-constraint.html
                let hname = sql::make_identifier(&name);
                let contypes = if typ == "u" {
                    Value::Tuple(vec![v!("c"), v!("u"), v!("x")])
                } else {
                    Value::Tuple(vec![Value::from(&typ)])
                };
                let exists = recs.env().execute_query(&SQL::format(
                    r#"""
                    SELECT
                    FROM pg_constraint cs
                    JOIN pg_class cl
                    ON (cs.conrelid = cl.oid)
                    WHERE cs.contype IN %s AND cs.conname = %s AND cl.relname = %s
                    AND cl.relnamespace = current_schema::regnamespace
                    "#,
                    [
                        SqlArg::Value(contypes),
                        SqlArg::Value(Value::from(&hname)),
                        SqlArg::Value(Value::from(&table)),
                    ],
                )?)
                .await?;
                if !exists.is_empty() {
                    let drop = SQL::format(
                        "ALTER TABLE %s DROP CONSTRAINT %s",
                        [
                            SqlArg::Sql(SQL::identifier(&table)?),
                            SqlArg::Sql(SQL::identifier(&hname)?),
                        ],
                    )?;
                    recs.env().execute_query(&drop).await?;
                    log::info!(target: LOGGER, "Dropped CONSTRAINT {}@{}", name, data_model_name);
                }
            }

            if typ == "i" {
                let hname = sql::make_identifier(&name);
                // drop index if it exists
                let drop = SQL::format(
                    "DROP INDEX IF EXISTS %s",
                    [SqlArg::Sql(SQL::identifier(&hname)?)],
                )?;
                recs.env().execute_query(&drop).await?;
                log::info!(target: LOGGER, "Dropped INDEX {}@{}", name, data_model_name);
            }
        }
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `_reflect_constraint(model, conname, type, definition, module, message=None)`
    /// (ir_model.py:2164): reflect the given constraint, and return its
    /// corresponding record. The reflection makes it possible to remove a
    /// constraint when its corresponding module is uninstalled. ``type`` is
    /// either 'f', 'i', or 'u' depending on the constraint being a foreign key
    /// or not. Deviation: Python passes the model class; the port passes the
    /// model name.
    pub async fn _reflect_constraint(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_name: String = p.get("model", String::new())?;
        let conname: String = p.get("conname", String::new())?;
        let r#type: String = p.get("type", String::new())?;
        let definition: String = p.get("definition", String::new())?;
        let module: String = p.get("module", String::new())?;
        let message: Option<String> = p.opt("message")?;
        p.done()?;
        let record = reflect_constraint(
            recs,
            &model_name,
            &conname,
            &r#type,
            &definition,
            &module,
            message.as_deref(),
        )
        .await?;
        Ok(match record {
            Some(record) => Ret::Records(record),
            None => Ret::None,
        })
    }
}

/// The body of `_reflect_constraint` (ir_model.py:2164).
pub(crate) async fn reflect_constraint(
    recs: &Records,
    model_name: &str,
    conname: &str,
    r#type: &str,
    definition: &str,
    module: &str,
    message: Option<&str>,
) -> OdooResult<Option<Records>> {
    if module.is_empty() {
        // no need to save constraints for custom models as they're not part
        // of any module
        return Ok(None);
    }
    if !matches!(r#type, "f" | "u" | "i") {
        // assert type in ('f', 'u', 'i')
        return Err(OdooError::internal("ir.model.constraint._reflect_constraint: bad type"));
    }
    let env = recs.env();
    let rows = env
        .execute_query_dict(&SQL::format(
            r#"SELECT c.id, type, definition, message->'en_US' as message
            FROM ir_model_constraint c, ir_module_module m
            WHERE c.module = m.id AND c.name = %s AND m.name = %s
            "#,
            [SqlArg::Value(Value::from(conname)), SqlArg::Value(Value::from(module))],
        )?)
        .await?;
    if rows.is_empty() {
        let mut message_json = Object::new();
        message_json.insert("en_US".to_string(), message.map(Value::from).unwrap_or_else(|| null));
        let query = SQL::format(
            r#"""
                INSERT INTO ir_model_constraint
                    (name, create_date, write_date, create_uid, write_uid, module, model, type, definition, message)
                VALUES (%s,
                        now() AT TIME ZONE 'UTC',
                        now() AT TIME ZONE 'UTC',
                        %s, %s,
                        (SELECT id FROM ir_module_module WHERE name=%s),
                        (SELECT id FROM ir_model WHERE model=%s),
                        %s, %s, %s)
                RETURNING id
                "#,
            [
                SqlArg::Value(Value::from(conname)),
                SqlArg::Value(Value::Int(env.uid())),
                SqlArg::Value(Value::Int(env.uid())),
                SqlArg::Value(Value::from(module)),
                SqlArg::Value(Value::from(model_name)),
                SqlArg::Value(Value::from(r#type)),
                SqlArg::Value(Value::from(definition)),
                SqlArg::Value(Value::Object(message_json)),
            ],
        )?;
        let ids = env.execute_query(&query).await?;
        // Python: `[[cons_id]] = self.env.execute_query(...)`
        if ids.len() != 1 || ids[0].len() != 1 {
            return Err(OdooError::internal(
                "ir.model.constraint._reflect_constraint: expected exactly one row with one column",
            ));
        }
        let cons_id = ids[0][0].as_i64().ok_or_else(|| {
            OdooError::internal("ir.model.constraint._reflect_constraint: id is not an integer")
        })?;
        return Ok(Some(recs.browse(vec![Id::Db(cons_id)])));
    }
    let mut cons = rows.into_iter().next().unwrap_or_default();
    let cons_id = cons
        .get("id")
        .and_then(Value::as_i64)
        .ok_or_else(|| OdooError::internal("ir.model.constraint._reflect_constraint: no id"))?;
    cons.swap_remove("id");
    let mut expected = Object::new();
    expected.insert("type".to_string(), Value::from(r#type));
    expected.insert("definition".to_string(), Value::from(definition));
    expected.insert("message".to_string(), message.map(Value::from).unwrap_or_else(|| null));
    let differs = cons.len() != expected.len()
        || expected
            .iter()
            .any(|(key, value)| cons.get(key).map(|got| !got.py_eq(value)).unwrap_or(true));
    if differs {
        let mut message_json = Object::new();
        message_json.insert("en_US".to_string(), message.map(Value::from).unwrap_or_else(|| null));
        env.cr()
            .execute(
                r#"""
                UPDATE ir_model_constraint
                SET write_date=now() AT TIME ZONE 'UTC',
                    write_uid = %s, type = %s, definition = %s, message = %s
                WHERE id = %s"#,
                &[
                    Value::Int(env.uid()),
                    Value::from(r#type),
                    Value::from(definition),
                    Value::Object(message_json),
                    Value::Int(cons_id),
                ],
            )
            .await?;
    }
    Ok(Some(recs.browse(vec![Id::Db(cons_id)])))
}

method! {
    /// `_reflect_constraints(model_names)` (ir_model.py:2210): reflect the
    /// table objects of the given models.
    pub async fn _reflect_constraints(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_names: Vec<String> = p.get("model_names", Vec::new())?;
        p.done()?;
        let mut data_list: Vec<(String, Records)> = Vec::new();
        for model_name in &model_names {
            data_list.extend(reflect_table_object(recs, model_name).await?);
        }
        let _ = data_list; // consumed by ir.model.data._update_xmlids
        todo!(
            "TODO(port): ir_model.py:2215 uses ir.model.data._update_xmlids(data_list) \
             (unit base-ir-model-data)"
        );
    }
}

method! {
    /// `_reflect_table_object(model)` (ir_model.py:2217): reflect the
    /// `_table_objects` of the given model. Deviation: Python passes the model
    /// class; the port passes the model name.
    pub async fn _reflect_table_object(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_name: String = p.get("model", String::new())?;
        p.done()?;
        let data_list = reflect_table_object(recs, &model_name).await?;
        let data_list: Vec<Value> = data_list
            .into_iter()
            .map(|(xml_id, record)| {
                let mut data = Object::new();
                data.insert("xml_id".to_string(), Value::from(xml_id));
                data.insert("record".to_string(), record.id().map(|id| id.to_value()).unwrap_or_else(|_| null));
                Value::Object(data)
            })
            .collect();
        Ok(Ret::Value(Value::Array(data_list)))
    }
}

/// The body of `_reflect_table_object` (ir_model.py:2217): the `(xml_id,
/// record)` pairs of the model's table objects.
pub(crate) async fn reflect_table_object(
    recs: &Records,
    model_name: &str,
) -> OdooResult<Vec<(String, Records)>> {
    let registry = Arc::clone(recs.env().registry());
    let table = registry.get_model(model_name)?.table();
    // The table objects and, for each of them, the module declaring it (Python
    // reads `cons._module`; the composition machinery of the port does not fill
    // `TableObject.module` yet, so the module is looked up in the definitions:
    // the most derived definition declaring the constraint wins, which is the
    // first one in `defs`, and `collect_table_objects` inserts in the same
    // order).
    let mut objects: Vec<(String, odoo_orm::table_objects::TableObject)> = Vec::new();
    let mut modules: Vec<(String, String)> = Vec::new(); // (constraint db name, module)
    {
        let compositions = registry.models_meta();
        if let Some(composition) = compositions.get(model_name) {
            objects = composition
                .table_objects
                .iter()
                .map(|(name, object)| (name.clone(), object.clone()))
                .collect();
            for def in &composition.defs {
                for constraint in &def.meta().sql_constraints {
                    let name = sql::make_identifier(&format!("{table}_{}", constraint.name));
                    modules.push((name, def.module().to_string()));
                }
            }
        }
    }
    let mut data_list = Vec::new();
    for (conname, cons) in &objects {
        let module =
            modules.iter().find(|(name, _)| name == conname).map(|(_, module)| module.clone());
        if conname.is_empty() || module.as_deref().map(str::is_empty).unwrap_or(true) {
            log::warn!(target: LOGGER, "Missing module or constraint name for {cons}");
            continue;
        }
        let definition = cons.get_definition();
        let message = cons.message.as_str();
        let message = if message.is_empty() { None } else { Some(message) };
        let typ = match cons.kind {
            TableObjectKind::Index { .. } => "i",
            TableObjectKind::Constraint { .. } => "u",
        };
        let record = reflect_constraint(
            recs,
            model_name,
            conname,
            typ,
            &definition,
            module.as_deref().unwrap_or_default(),
            message,
        )
        .await?;
        let xml_id = format!("{}.constraint_{}", module.as_deref().unwrap_or_default(), conname);
        if let Some(record) = record {
            data_list.push((xml_id, record));
        }
    }
    Ok(data_list)
}

// ---------------------------------------------------------------------------
// IrModelRelation (ir_model.py:2237-2300)
// ---------------------------------------------------------------------------

/// `ir.model.relation`: this model tracks PostgreSQL tables used to implement
/// Odoo many2many relations.
pub struct IrModelRelation;

impl ModelDef for IrModelRelation {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("ir.model.relation").description("Relation Model")
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name")
                .string("Relation Name")
                .required(true)
                .index(true)
                .help("PostgreSQL table name implementing a many2many relation."),
            FieldDef::many2one("model", "ir.model").required(true).index(true).ondelete("cascade"),
            FieldDef::many2one("module", "ir.module.module")
                .required(true)
                .index(true)
                .ondelete("cascade"),
            FieldDef::datetime("write_date"),
            FieldDef::datetime("create_date"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_module_data_uninstall", _module_data_uninstall),
            Method::new("_reflect_relation", _reflect_relation),
        ]
    }
}

method! {
    /// `_module_data_uninstall(self)` (ir_model.py:2253): delete PostgreSQL
    /// many2many relations tracked by this model.
    pub async fn _module_data_uninstall(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        if !recs.env().is_system().await? {
            return Err(OdooError::access(
                "Administrator access is required to uninstall a module",
            ));
        }

        let ids_set: HashSet<i64> = HashSet::from_iter(recs.int_ids()?);
        let mut to_drop: OrderedSet<String> = OrderedSet::new(Vec::new());
        for data in recs.sorted(Some("id"), true).await?.iter() {
            let name = data.get("name").await?.to_string();

            // double-check we are really going to delete all the owners of this schema element
            let cr = recs.env().cr();
            cr.execute(
                "SELECT id from ir_model_relation where name = %s",
                &[Value::from(&name)],
            )
            .await?;
            let external_ids: HashSet<i64> = cr
                .fetchall()
                .await?
                .into_iter()
                .filter_map(|row| row.into_iter().next().and_then(|id| id.as_i64()))
                .collect();
            if !external_ids.iter().all(|id| ids_set.contains(id)) {
                // as installed modules have defined this element we must not delete it!
                continue;
            }

            if sql::table_exists(cr, &name).await? {
                to_drop.add(name);
            }
        }

        recs.unlink().await?;

        // drop m2m relation tables
        for table in to_drop {
            let drop = SQL::format(
                "DROP TABLE %s CASCADE",
                [SqlArg::Sql(SQL::identifier(&table)?)],
            )?;
            recs.env().cr().execute_sql(&drop).await?;
            log::info!(target: LOGGER, "Dropped table {table}");
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_reflect_relation(model, table, module)` (ir_model.py:2282): reflect
    /// the table of a many2many field for the given model, to make it possible
    /// to delete it later when the module is uninstalled. Deviation: Python
    /// passes the model class; the port passes the model name.
    pub async fn _reflect_relation(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_name: String = p.get("model", String::new())?;
        let table: String = p.get("table", String::new())?;
        let module: String = p.get("module", String::new())?;
        p.done()?;
        recs.env().invalidate_all(true).await?;
        let cr = recs.env().cr();
        let query = " SELECT 1 FROM ir_model_relation r, ir_module_module m
                    WHERE r.module=m.id AND r.name=%s AND m.name=%s ";
        cr.execute(query, &[Value::from(&table), Value::from(&module)]).await?;
        if cr.rowcount().await == 0 {
            let query = r#" INSERT INTO ir_model_relation
                            (name, create_date, write_date, create_uid, write_uid, module, model)
                        VALUES (%s,
                                now() AT TIME ZONE 'UTC',
                                now() AT TIME ZONE 'UTC',
                                %s, %s,
                                (SELECT id FROM ir_module_module WHERE name=%s),
                                (SELECT id FROM ir_model WHERE model=%s)) "#;
            cr.execute(
                query,
                &[
                    Value::from(&table),
                    Value::Int(recs.env().uid()),
                    Value::Int(recs.env().uid()),
                    Value::from(&module),
                    Value::from(&model_name),
                ],
            )
            .await?;
        }
        Ok(Ret::None)
    }
}
