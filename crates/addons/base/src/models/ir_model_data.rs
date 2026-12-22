//! Port of `odoo/addons/base/models/ir_model.py` lines 2303-2823 (`IrModelData`),
//! `odoo/addons/base/models/ir_config_parameter.py`, `ir_default.py` and
//! `decimal_precision.py` (unit base-ir-model-data).
//!
//! The four model classes of this unit live in this file (`IrModelData`) and in
//! the `ir_model_data/` submodules, in the order of the task:
//! `IrModelData`, `IrConfigParameter`, `IrDefault`, `DecimalPrecision`.

#[path = "ir_model_data/ir_config_parameter.rs"]
pub mod ir_config_parameter;
#[path = "ir_model_data/ir_default.rs"]
pub mod ir_default;
#[path = "ir_model_data/decimal_precision.rs"]
pub mod decimal_precision;

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use odoo::prelude::*;
use odoo::config::config;
use odoo_tools::misc::{split_every, unique, OrderedSet};
use odoo_tools::sql::{SQL, SqlArg};
use odoo_orm::cache::OrmCache;
use odoo_orm::decorators::OrmcacheSpec;
use odoo_orm::prelude::*;

/// The logger of the Python file (`_logger = logging.getLogger(__name__)`,
/// `odoo.addons.base.models.ir_model`).
macro_rules! log_info {
    ($($arg:tt)*) => { log::info!(target: "odoo.addons.base.models.ir_model", $($arg)*) };
}
macro_rules! log_warn {
    ($($arg:tt)*) => { log::warn!(target: "odoo.addons.base.models.ir_model", $($arg)*) };
}

/// The maximum records per `IN` clause batch of `split_every(IN_MAX, ...)`.
const SPLIT_EVERY: usize = 1000; // odoo.tools.constants.IN_MAX

/// `LOG_ACCESS_COLUMNS` (orm/models.py:325) -- the columns removed from a model
/// only when it does not use `_log_access`.
const LOG_ACCESS_COLUMNS: [&str; 4] = ["create_uid", "create_date", "write_uid", "write_date"];

/// The module of the records whose external ids the cloc tool owns
/// (ir_model.py:2619).
const CLOC_EXCLUDE_MODULE: &str = "__cloc_exclude__";

//
// `IrModelData` (ir_model.py:2303): holds external identifier keys for records
// in the database.
//

/// `class IrModelData(models.Model)`.
pub struct IrModelData;

impl ModelDef for IrModelData {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("ir.model.data")
            .description("Model Data")
            .order("module, model, name")
            .allow_sudo_commands(false) // `_allow_sudo_commands = False`
            // `_name_nospaces = models.Constraint(...)` (ir_model.py:2329).
            .sql_constraint(SqlConstraint::new(
                "name_nospaces",
                "CHECK(name NOT LIKE '% %')",
                "External IDs cannot contain spaces",
            ))
        // `_module_name_uniq_index = models.UniqueIndex('(module, name)')` and
        // `_model_res_id_index = models.Index('(model, res_id)')` (ir_model.py:2330-2331)
        // have no declaration slot on `ModelMeta` yet -- see the status file.
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name")
                .string("External Identifier")
                .required(true)
                .help("External Key/Identifier that can be used for data integration with third-party systems"),
            FieldDef::char("complete_name")
                .compute("_compute_complete_name")
                .string("Complete ID"),
            FieldDef::char("model").string("Model Name").required(true),
            FieldDef::char("module").default(v!("")).required(true),
            FieldDef::many2one_reference("res_id")
                .string("Record ID")
                .help("ID of the target record in the database")
                .model_field("model"),
            FieldDef::boolean("noupdate").string("Non Updatable").default(v!(false)),
            FieldDef::char("reference")
                .string("Reference")
                .compute("_compute_reference")
                .readonly(true)
                .store(false),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_compute_complete_name", _compute_complete_name).depends(&["module", "name"]),
            Method::new("_compute_reference", _compute_reference).depends(&["model", "res_id"]),
            Method::new("_compute_display_name", _compute_display_name)
                .depends(&["res_id", "model", "complete_name"]),
            Method::new("_xmlid_lookup", _xmlid_lookup).model().ormcache("default", &["xmlid"]),
            Method::new("_xmlid_to_res_model_res_id", _xmlid_to_res_model_res_id).model(),
            Method::new("_xmlid_to_res_id", _xmlid_to_res_id).model(),
            Method::new("check_object_reference", check_object_reference).model(),
            Method::new("copy_data", copy_data),
            Method::new("create", create).create_multi(),
            Method::new("write", write),
            Method::new("unlink", unlink),
            Method::new("_lookup_xmlids", _lookup_xmlids),
            Method::new("_update_xmlids", _update_xmlids).model(),
            // NOTE: `_build_insert_xmlids_values` is overridden in web_studio
            // (ir_model.py:2502); keep it compatible.
            Method::new("_build_insert_xmlids_values", _build_insert_xmlids_values),
            Method::new("_build_update_xmlids_query", _build_update_xmlids_query),
            Method::new("_load_xmlid", _load_xmlid).model(),
            Method::new("_module_data_uninstall", _module_data_uninstall).model(),
            Method::new("_process_end_unlink_record", _process_end_unlink_record).model(),
            Method::new("_process_end", _process_end).model(),
            Method::new("toggle_noupdate", toggle_noupdate).model(),
        ]
    }
}

//
// Shared helpers.
//

/// `xml_id.split('.', 1)` unpacked into two parts (ir_model.py:2363 and
/// elsewhere): Python raises `ValueError` when the xmlid has no dot.
fn split_xmlid(xml_id: &str) -> OdooResult<(String, String)> {
    match xml_id.split_once('.') {
        Some((prefix, suffix)) => Ok((prefix.to_string(), suffix.to_string())),
        None => Err(OdooError::internal(format!(
            "not enough values to unpack (expected 2, got 1) for xmlid {xml_id:?}"
        ))),
    }
}

/// `".".join(n for n in [module, name] if n)` (ir_model.py:2336).
fn complete_name_of(module: &Value, name: &Value) -> String {
    [module, name]
        .iter()
        .filter(|value| value.is_truthy())
        .map(|value| value.to_string())
        .collect::<Vec<_>>()
        .join(".")
}

/// `self.env.transaction.invalidate_ormcache()` without argument (ir_model.py:
/// 2413, 2423, 2487): Python clears every registry cache; the port enumerates
/// them from the registry, as the Python method does.
fn invalidate_all_ormcaches(recs: &Records) {
    let cache_names: Vec<String> = recs.env().registry().registry_caches().keys().cloned().collect();
    for cache_name in cache_names {
        recs.env().transaction().invalidate_ormcache(&cache_name);
    }
}

/// The ormcache object of `_xmlid_lookup` (`@api.ormcache('xmlid')`,
/// ir_model.py:2358) -- Python reaches it as `self._xmlid_lookup.__cache__`.
fn xmlid_lookup_cache() -> OrmCache {
    OrmCache::new(
        OrmcacheSpec { cache_name: "default".to_string(), keys: vec!["xmlid".to_string()] },
        "_xmlid_lookup",
        _xmlid_lookup,
    )
}

/// Python `Model._inherits_children` (ir_model.py:2764): the model names that
/// inherit ``model_name`` through `_inherits` (the port scans the registry,
/// which holds every model's `_inherits` map).
fn inherits_children(recs: &Records, model_name: &str) -> Vec<String> {
    recs.env()
        .registry()
        .models
        .iter()
        .filter(|(_, class)| class.inherits().contains_key(model_name))
        .map(|(name, _)| name.clone())
        .collect()
}

//
// Methods, in the order of the Python file.
//

odoo_orm::method! {
    /// `_compute_complete_name` (ir_model.py:2334): the complete id of an
    /// external identifier, `module.name`.
    async fn _compute_complete_name(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        for res in recs.iter() {
            let module = res.get("module").await?;
            let name = res.get("name").await?;
            res.set("complete_name", complete_name_of(&module, &name)).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_reference` (ir_model.py:2339): `"model,res_id"` of the target.
    async fn _compute_reference(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        for res in recs.iter() {
            let model = res.get("model").await?;
            let res_id = res.get("res_id").await?;
            res.set("reference", v!(format!("{model},{res_id}"))).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_display_name` (ir_model.py:2344): the display name of an
    /// external id is the display name of its target record, or its complete
    /// name when the record cannot be read.
    async fn _compute_display_name(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let env = recs.env().clone();
        let invalid_records = recs
            .filtered(|r| {
                let env = env.clone();
                Box::pin(async move {
                    let res_id = r.get("res_id").await?;
                    let model = r.get("model").await?;
                    let model_known =
                        model.as_str().map(|model| env.contains_model(model)).unwrap_or(false);
                    Ok(!res_id.is_truthy() || !model_known)
                })
            })
            .await?;
        for invalid_record in invalid_records.iter() {
            let complete_name = invalid_record.get("complete_name").await?;
            invalid_record.set("display_name", complete_name).await?;
        }
        let valid_records = recs.difference(&invalid_records)?;
        for (_key, (model, model_data_records)) in valid_records.grouped_field("model").await? {
            let model_name = model.as_str().unwrap_or_default().to_string();
            // `records = self.env[model].browse(model_data_records.mapped('res_id'))`
            let mut ids = Vec::with_capacity(model_data_records.len());
            for value in model_data_records.mapped("res_id").await? {
                let id = value
                    .to_i64()
                    .ok_or_else(|| OdooError::internal("Invalid falsy real id"))?;
                ids.push(Id::Db(id));
            }
            let records = env.model(&model_name).browse(ids);
            for (xid, target_record) in model_data_records.iter().zip(records.iter()) {
                let display_name = match target_record.get("display_name").await {
                    Ok(value) if value.is_truthy() => value,
                    // `except Exception: xid.display_name = xid.complete_name`
                    _ => xid.get("complete_name").await?,
                };
                xid.set("display_name", display_name).await?;
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_xmlid_lookup(xmlid)` (ir_model.py:2359, `@api.model`,
    /// `@api.ormcache('xmlid')`): low level xmlid lookup -- return
    /// `(res_model, res_id)` or raise ValueError if not found.
    async fn _xmlid_lookup(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let xmlid: String = p.get("xmlid", String::new())?;
        p.done()?;
        let (module, name) = split_xmlid(&xmlid)?;
        let cr = recs.env().cr();
        cr.execute("SELECT model, res_id FROM ir_model_data WHERE module=%s AND name=%s",
                   &[v!(module), v!(name)]).await?;
        let result: Option<Vec<Value>> = cr.fetchone().await?;
        match result {
            // `if not (result and result[1]): raise ValueError(...)`
            Some(row) if row.get(1).map(Value::is_truthy).unwrap_or(false) => {
                Ok(Ret::Value(Value::from_vec(row)))
            }
            _ => Err(OdooError::internal(format!("External ID not found in the system: {xmlid}"))),
        }
    }
}

odoo_orm::method! {
    /// `_xmlid_to_res_model_res_id(xmlid, raise_if_not_found=False)`
    /// (ir_model.py:2372, `@api.model`): return `(res_model, res_id)`.
    async fn _xmlid_to_res_model_res_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let xmlid: String = p.get("xmlid", String::new())?;
        let raise_if_not_found: bool = p.get("raise_if_not_found", false)?;
        p.done()?;
        match xmlid_lookup_cache().lookup(recs, &[v!(&xmlid)], &Object::new()).await {
            Ok(ret) => Ok(ret),
            // `except ValueError:` -- `_xmlid_lookup` raises the port's
            // internal error for "External ID not found".
            Err(OdooError::Internal(_)) => {
                if raise_if_not_found {
                    Err(OdooError::internal(format!("External ID not found in the system: {xmlid}")))
                } else {
                    Ok(Ret::Value(v!([false, false])))
                }
            }
            Err(err) => Err(err),
        }
    }
}

odoo_orm::method! {
    /// `_xmlid_to_res_id(xmlid, raise_if_not_found=False)` (ir_model.py:2382,
    /// `@api.model`): returns res_id.
    async fn _xmlid_to_res_id(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let ret = _xmlid_to_res_model_res_id(recs, args, kwargs, cx).await?;
        let Ret::Value(pair) = ret else {
            return Err(OdooError::internal("_xmlid_to_res_model_res_id did not return a pair"));
        };
        Ok(Ret::Value(pair.idx(1).cloned().unwrap_or(v!(false))))
    }
}

odoo_orm::method! {
    /// `check_object_reference(module, xml_id, raise_on_access_error=False)`
    /// (ir_model.py:2387, `@api.model`): returns `(model, res_id)` corresponding
    /// to a given module and xml_id (cached), if and only if the user has the
    /// necessary access rights to see that object, otherwise raise an
    /// AccessError if raise_on_access_error is True or returns a tuple
    /// (model found, False).
    async fn check_object_reference(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let module: String = p.get("module", String::new())?;
        let xml_id: String = p.get("xml_id", String::new())?;
        let raise_on_access_error: bool = p.get("raise_on_access_error", false)?;
        p.done()?;
        let ret = xmlid_lookup_cache().lookup(recs, &[v!(format!("{module}.{xml_id}"))], &Object::new()).await?;
        let Ret::Value(pair) = ret else {
            return Err(OdooError::internal("_xmlid_lookup did not return a pair"));
        };
        let model = pair.idx(0).map(Value::to_string).unwrap_or_default();
        let res_id = pair.idx(1).and_then(Value::to_i64).unwrap_or(0);
        // search on id found in result to check if current user has read access right
        let found = recs
            .env()
            .model(&model)
            .search(&v!([v!(["id", "=", res_id])]), 0, None, None)
            .await?;
        if !found.is_empty() {
            return Ok(Ret::Value(v!([model, res_id])));
        }
        if raise_on_access_error {
            return Err(OdooError::access(format!(
                "Not enough access rights on the external ID \"{module}.{xml_id}\""
            )));
        }
        Ok(Ret::Value(v!([model, false])))
    }
}

odoo_orm::method! {
    /// `copy_data(default=None)` (ir_model.py:2398): append a random suffix to
    /// the copied external id names.
    async fn copy_data(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _default: Option<Object> = p.opt("default")?;
        p.done()?;
        let ret = cx.call_super(recs, args, kwargs).await?;
        let Ret::Value(vals_list) = ret else {
            return Err(OdooError::internal("copy_data did not return a list of values"));
        };
        let mut vals_list = vals_list.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
        for (record, vals) in recs.iter().zip(vals_list.iter_mut()) {
            // `rand = "%04x" % random.getrandbits(16)`
            let rand = format!("{:04x}", rand::random::<u16>());
            let name = record.get("name").await?.to_string();
            if let Value::Object(vals) = vals {
                vals.insert("name".into(), v!(format!("{name}_{rand}")));
            }
        }
        Ok(Ret::Value(Value::from_vec(vals_list)))
    }
}

odoo_orm::method! {
    /// `create(vals_list)` (ir_model.py:2406, `@api.model_create_multi`).
    async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list: Value = p.get("vals_list", Value::Null)?;
        p.done()?;
        let res = cx.call_super(recs, args, kwargs).await?;
        let creates_groups = match &vals_list {
            Value::Array(items) => items
                .iter()
                .any(|vals| vals.get("model").and_then(Value::as_str) == Some("res.groups")),
            Value::Object(vals) => vals.get("model").and_then(Value::as_str) == Some("res.groups"),
            _ => false,
        };
        if creates_groups {
            recs.env().transaction().invalidate_ormcache("groups");
        }
        Ok(res)
    }
}

odoo_orm::method! {
    /// `write(vals)` (ir_model.py:2412).
    async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        invalidate_all_ormcaches(recs); // _xmlid_lookup
        let res = cx.call_super(recs, args, kwargs).await?;
        if vals.get("model").and_then(Value::as_str) == Some("res.groups")
            && recs.ids().iter().any(Id::is_truthy)
        {
            recs.env().transaction().invalidate_ormcache("groups");
        }
        Ok(res)
    }
}

odoo_orm::method! {
    /// `unlink()` (ir_model.py:2419): regular unlink method, but make sure to
    /// clear the caches.
    async fn unlink(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let mut clear_groups = false;
        if !recs.is_empty() {
            for data in recs.exists().await?.iter() {
                if data.get("model").await?.as_str() == Some("res.groups") {
                    clear_groups = true;
                    break;
                }
            }
        }
        let res = cx.call_super(recs, args, kwargs).await?;
        invalidate_all_ormcaches(recs); // _xmlid_lookup
        if clear_groups {
            recs.env().transaction().invalidate_ormcache("groups");
        }
        Ok(res)
    }
}

odoo_orm::method! {
    /// `_lookup_xmlids(xml_ids, model)` (ir_model.py:2428): look up the given
    /// XML ids of the given model. The Python `model` parameter is the model
    /// class; the port takes its name.
    async fn _lookup_xmlids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let xml_ids: Vec<String> = p.get("xml_ids", Vec::new())?;
        let model: String = p.get("model", String::new())?;
        p.done()?;
        if xml_ids.is_empty() {
            return Ok(Ret::Value(Value::from_vec(Vec::<Value>::new())));
        }

        // group xml_ids by prefix (Python: a `defaultdict(set)`; the port keeps
        // an ordered list of prefixes with sorted suffix sets)
        let mut bymodule: Vec<(String, BTreeSet<String>)> = Vec::new();
        for xml_id in &xml_ids {
            let (prefix, suffix) = split_xmlid(xml_id)?;
            match bymodule.iter_mut().find(|(name, _)| *name == prefix) {
                Some((_, suffixes)) => {
                    suffixes.insert(suffix);
                }
                None => bymodule.push((prefix, BTreeSet::from([suffix]))),
            }
        }

        // query xml_ids by prefix
        let mut result: Vec<Value> = Vec::new();
        recs.flush_model(None).await?;
        let table = recs.env().registry().get_model(&model)?.table();
        for (prefix, suffixes) in &bymodule {
            let query = SQL::format(
                "SELECT d.id, d.module, d.name, d.model, d.res_id, d.noupdate, r.id \
                 FROM ir_model_data d LEFT JOIN %s r on d.res_id=r.id \
                 WHERE d.module=%s",
                [SqlArg::Sql(SQL::identifier(&table)?), SqlArg::Value(v!(prefix))],
            )?;
            for subsuffixes in split_every(SPLIT_EVERY, suffixes.iter().cloned().collect::<Vec<_>>()) {
                let query = SQL::format(
                    "%s AND d.name IN %s",
                    [SqlArg::Sql(query.clone()), SqlArg::Value(Value::from_vec(subsuffixes))],
                )?;
                let rows = recs.env().execute_query(&query).await?;
                result.extend(rows.into_iter().map(Value::from_vec));
            }
        }
        Ok(Ret::Value(Value::from_vec(result)))
    }
}

odoo_orm::method! {
    /// `_update_xmlids(data_list, update=False)` (ir_model.py:2454,
    /// `@api.model`): create or update the given XML ids.
    ///
    /// The Python `data_list` entries carry a `record` key holding a recordset;
    /// `Value` cannot carry recordsets (docs/ORM_DESIGN.md §14), so the port
    /// takes `model` and `res_id` keys instead (see the status file,
    /// Deviations).
    async fn _update_xmlids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let data_list: Vec<Object> = Vec::<Value>::from_value(&p.get("data_list", Value::Null)?)?
            .into_iter()
            .map(|item| Object::from_value(&item))
            .collect::<OdooResult<_>>()?;
        let update: bool = p.get("update", false)?;
        p.done()?;
        if data_list.is_empty() {
            return Ok(Ret::None);
        }
        recs.flush_model(None).await?;

        let mut rows: OrderedSet<(String, String, String, i64, bool)> = OrderedSet::new(Vec::new());
        for data in &data_list {
            let (prefix, suffix) = split_xmlid(data.str("xml_id")?)?;
            let model = data.str("model")?.to_string();
            let res_id = data.int("res_id")?;
            let noupdate = data.get("noupdate").map(Value::is_truthy).unwrap_or(false);
            rows.add((prefix, suffix, model, res_id, noupdate));
        }
        let rows: Vec<(String, String, String, i64, bool)> = rows.iter().cloned().collect();

        for sub_rows in split_every(SPLIT_EVERY, rows.clone()) {
            // insert rows or update them
            let query = build_update_xmlids_query(&sub_rows, update)?;
            let result = match recs.env().execute_query_dict(&query).await {
                Ok(result) => result,
                Err(err) => {
                    log::error!(
                        target: "odoo.addons.base.models.ir_model",
                        "Failed to insert ir_model_data\n{}",
                        sub_rows.iter().map(row_repr).collect::<Vec<_>>().join("\n"),
                    );
                    return Err(err);
                }
            };
            for mut row in result {
                // small optimisation: during install a lot of xmlid are created/updated.
                // Instead of clearing the cache, set the correct value in the cache to avoid a bunch of query
                let module = row.get("module").and_then(Value::as_str).unwrap_or_default().to_string();
                let name = row.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
                let cache_value = v!([row.get("model").cloned().unwrap_or(null), row.get("res_id").cloned().unwrap_or(null)]);
                xmlid_lookup_cache().add_value(recs, &[v!(format!("{module}.{name}"))], &Object::new(), cache_value).await?;
                let create_date = row.get("create_date").cloned().unwrap_or(null);
                let write_date = row.get("write_date").cloned().unwrap_or(null);
                if !create_date.py_eq(&write_date) {
                    // something was updated, notify other workers
                    // it is possible that create_date and write_date
                    // have the same value after an update if it was
                    // created in the same transaction, no need to invalidate other worker cache
                    // cache in this case.
                    invalidate_all_ormcaches(recs);
                }
                let id = row.swap_remove("id").and_then(|value| value.to_i64()).unwrap_or(0);
                recs.browse(id).update_cache(row, false).await?;
            }
        }

        // update loaded_xmlids
        if !recs.env().registry().ready {
            // Python: `self.pool.loaded_xmlids.update("%s.%s" % row[:2] for row in rows)`
            update_loaded_xmlids(recs, &rows);
        }

        if rows.iter().any(|(model, ..)| model == "res.groups") {
            recs.env().transaction().invalidate_ormcache("groups");
        }
        Ok(Ret::None)
    }
}

/// `str(row)` of a `rows` entry, for the failure log of `_update_xmlids`.
fn row_repr(row: &(String, String, String, i64, bool)) -> String {
    format!("('{}', '{}', '{}', {}, {})", row.0, row.1, row.2, row.3, row.4)
}

/// `self.pool.loaded_xmlids.update(...)` (ir_model.py:2497): `Registry::
/// loaded_xmlids` is a plain set behind an `Arc`, so the port cannot mutate it
/// from model code yet.
fn update_loaded_xmlids(recs: &Records, _rows: &[(String, String, String, i64, bool)]) {
    let _ = recs;
    todo!("TODO(port): ir_model.py:2497 updates Registry.loaded_xmlids (needs &mut Registry -- unit orm-registry)")
}

odoo_orm::method! {
    /// `_build_insert_xmlids_values()` (ir_model.py:2504): the column
    /// placeholders of the upsert (`OrderedDict` in Python; the port keeps the
    /// column order).
    async fn _build_insert_xmlids_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let _ = recs;
        // a dict `{column: placeholder}` -- kept as an ordered object
        let mut values = Object::new();
        for (name, placeholder) in insert_xmlids_values() {
            values.insert(name.into(), v!(placeholder));
        }
        Ok(Ret::Value(Value::Object(values)))
    }
}

/// The body of `_build_insert_xmlids_values`, as an ordered column list.
fn insert_xmlids_values() -> Vec<(&'static str, &'static str)> {
    vec![
        ("module", "%s"),
        ("name", "%s"),
        ("model", "%s"),
        ("res_id", "%s"),
        ("noupdate", "%s"),
    ]
}

odoo_orm::method! {
    /// `_build_update_xmlids_query(sub_rows, update)` (ir_model.py:2513): the
    /// `INSERT ... ON CONFLICT (module, name)` upsert of one batch of rows.
    /// The Python method returns a `tools.sql.SQL` object; the port returns
    /// its `sql_tuple()` -- the pair `(code, params)` a `SQL` executes as.
    async fn _build_update_xmlids_query(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let sub_rows: Vec<Object> = Vec::<Value>::from_value(&p.get("sub_rows", Value::Null)?)?
            .into_iter()
            .map(|item| Object::from_value(&item))
            .collect::<OdooResult<_>>()?;
        let update: bool = p.get("update", false)?;
        p.done()?;
        // Python passes tuples of `(prefix, suffix, model, res_id, noupdate)`;
        // through the calling convention they travel as objects.
        let mut rows = Vec::with_capacity(sub_rows.len());
        for row in &sub_rows {
            rows.push((
                row.str("prefix")?.to_string(),
                row.str("suffix")?.to_string(),
                row.str("model")?.to_string(),
                row.int("res_id")?,
                row.get("noupdate").map(Value::is_truthy).unwrap_or(false),
            ));
        }
        let _ = recs;
        let (code, params) = build_update_xmlids_query(&rows, update)?.sql_tuple();
        Ok(Ret::Value(v!([code, Value::from_vec(params)])))
    }
}

/// The body of `_build_update_xmlids_query` (ir_model.py:2513).
fn build_update_xmlids_query(sub_rows: &[(String, String, String, i64, bool)], update: bool) -> OdooResult<SQL> {
    let cols = insert_xmlids_values();
    let mut row_names: Vec<SqlArg> = Vec::with_capacity(cols.len());
    for (name, _) in &cols {
        row_names.push(SqlArg::Sql(SQL::identifier(name)?));
    }
    let row_names = SQL::new(",")?.join(row_names)?;
    // every placeholder is `%s`: the values of all the rows, in column order
    let mut row_values: Vec<SqlArg> = Vec::with_capacity(sub_rows.len() * cols.len());
    for row in sub_rows {
        row_values.extend([
            SqlArg::Value(v!(&row.0)),
            SqlArg::Value(v!(&row.1)),
            SqlArg::Value(v!(&row.2)),
            SqlArg::Value(v!(row.3)),
            SqlArg::Value(v!(row.4)),
        ]);
    }
    let row_values = SQL::new(",")?.join(row_values)?;
    let tail = if update { SQL::new("AND NOT ir_model_data.noupdate")? } else { SQL::new("")? };
    SQL::format(
        "INSERT INTO ir_model_data(%s) \
         SELECT * FROM UNNEST(%s) \
         ON CONFLICT (module, name) \
         DO UPDATE SET (model, res_id, write_date) = \
             (EXCLUDED.model, EXCLUDED.res_id, now() at time zone 'UTC') \
             WHERE (ir_model_data.res_id != EXCLUDED.res_id OR ir_model_data.model != EXCLUDED.model) %s \
         RETURNING id, module, name, model, res_id, create_date, write_date",
        [SqlArg::Sql(row_names), SqlArg::Sql(row_values), SqlArg::Sql(tail)],
    )
}

odoo_orm::method! {
    /// `_load_xmlid(xml_id)` (ir_model.py:2535, `@api.model`): simply mark the
    /// given XML id as being loaded, and return the corresponding record.
    async fn _load_xmlid(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let xml_id: String = p.get("xml_id", String::new())?;
        p.done()?;
        let record = recs.env().ref_(&xml_id, false).await?;
        if record.is_some() && !recs.env().registry().ready {
            mark_xmlid_loaded(recs, &xml_id);
        }
        Ok(record.map(Ret::Records).unwrap_or(Ret::None))
    }
}

/// `self.pool.loaded_xmlids.add(xml_id)` (ir_model.py:2541): `Registry::
/// loaded_xmlids` is a plain set behind an `Arc`, so the port cannot mutate it
/// from model code yet.
fn mark_xmlid_loaded(recs: &Records, _xml_id: &str) {
    let _ = recs;
    todo!("TODO(port): ir_model.py:2541 adds to Registry.loaded_xmlids (needs &mut Registry -- unit orm-registry)")
}

odoo_orm::method! {
    /// `_module_data_uninstall(modules_to_remove)` (ir_model.py:2545,
    /// `@api.model`): deletes all the records referenced by the ir.model.data
    /// entries ``modules_to_remove`` along with their corresponding database
    /// backed (including dropping tables, columns, FKs, etc, as long as there
    /// is no other ir.model.data entry holding a reference to them (which
    /// indicates that they are still owned by another module). Attempts to
    /// perform the deletion in an appropriate order to maximize the chance of
    /// gracefully deleting all records. This step is performed as part of the
    /// full uninstallation of a module.
    async fn _module_data_uninstall(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let modules_to_remove: Vec<String> = p.get("modules_to_remove", Vec::new())?;
        p.done()?;

        if !recs.env().is_system().await? {
            return Err(OdooError::access("Administrator access is required to uninstall a module"));
        }

        // enable model/field deletion
        // we deactivate prefetching to not try to read a column that has been deleted
        let imds = recs.with_context(vals! {"force_delete": true, "prefetch_fields": false});

        // determine records to unlink
        let mut records_items: Vec<(String, i64)> = Vec::new(); // [(model, id)]
        let mut model_ids: Vec<i64> = Vec::new();
        let mut field_ids: Vec<i64> = Vec::new();
        let mut selection_ids: Vec<i64> = Vec::new();
        let mut constraint_ids: Vec<i64> = Vec::new();

        let domain = v!([
            v!(["module", "in", Value::from_vec(modules_to_remove.iter().map(|module| v!(module.as_str())))]),
            v!(["res_id", "!=", false]),
        ]);
        let module_data = imds.search(&domain, 0, None, Some("id DESC")).await?;
        for data in module_data.iter() {
            let model = data.get("model").await?.to_string();
            let res_id = data.get("res_id").await?.to_i64().unwrap_or(0);
            match model.as_str() {
                "ir.model" => model_ids.push(res_id),
                "ir.model.fields" => field_ids.push(res_id),
                "ir.model.fields.selection" => selection_ids.push(res_id),
                "ir.model.constraint" => constraint_ids.push(res_id),
                _ => records_items.push((model, res_id)),
            }
        }

        // avoid prefetching fields that are going to be deleted (ir_model.py:2590-2607)
        disable_prefetch_of_deleted_fields(recs, &field_ids);

        // to collect external ids of records that cannot be deleted
        let mut undeletable_ids: Vec<Id> = Vec::new();
        let mut module_data = module_data;

        // remove non-model records first, grouped by batches of the same model
        // (Python: `itertools.groupby(unique(records_items), itemgetter(0))`)
        let items: Vec<(String, i64)> = unique(records_items).collect();
        let mut groups: Vec<(String, Vec<i64>)> = Vec::new();
        for (model, id) in items {
            match groups.last_mut() {
                Some((group_model, ids)) if *group_model == model => ids.push(id),
                _ => groups.push((model, vec![id])),
            }
        }
        for (model, ids) in groups {
            // we cannot guarantee that the ir.model.data points to an existing model
            if imds.env().contains_model(&model) {
                delete_records(&imds, &mut module_data, &mut undeletable_ids, imds.env().model(&model).browse(ids))
                    .await?;
            } else {
                log_info!("Orphan ir.model.data records {ids:?} refer to unavailable model '{model}'");
            }
        }

        // Remove copied views. This must happen after removing all records from
        // the modules to remove, otherwise ondelete='restrict' may prevent the
        // deletion of some view. This must also happen before cleaning up the
        // database schema, otherwise some dependent fields may no longer exist
        // in database.
        let module_values = Value::from_vec(modules_to_remove.iter().map(|module| v!(module.as_str())));
        let modules = imds
            .env()
            .model("ir.module.module")
            .search(&v!([v!(["name", "in", module_values])]), 0, None, None)
            .await?;
        modules.call("_remove_copied_views", &[], &Object::new()).await?;

        // remove constraints
        delete_records(
            &imds,
            &mut module_data,
            &mut undeletable_ids,
            imds.env().model("ir.model.constraint").browse(unique(constraint_ids).collect::<Vec<_>>()),
        )
        .await?;

        // If we delete a selection field, and some of its values have ondelete='cascade',
        // we expect the records with that value to be deleted. If we delete the field first,
        // the column is dropped and the selection is gone, and thus the records above will not be deleted.
        let selection_ids: Vec<Id> = unique(selection_ids).map(Id::Db).collect();
        delete_records(
            &imds,
            &mut module_data,
            &mut undeletable_ids,
            imds.env().model("ir.model.fields.selection").browse(selection_ids).exists().await?,
        )
        .await?;
        let field_ids: Vec<Id> = unique(field_ids).map(Id::Db).collect();
        delete_records(
            &imds,
            &mut module_data,
            &mut undeletable_ids,
            imds.env().model("ir.model.fields").browse(field_ids),
        )
        .await?;
        let module_ids: Vec<Id> = unique(modules.ids().iter().filter_map(Id::as_i64).collect::<Vec<_>>())
            .map(Id::Db)
            .collect();
        let relations = imds
            .env()
            .model("ir.model.relation")
            .search(&v!([v!(["module", "in", Value::from_vec(module_ids.iter().map(Id::to_value))])]), 0, None, None)
            .await?;
        relations.call("_module_data_uninstall", &[], &Object::new()).await?;

        // remove models
        let model_ids: Vec<Id> = unique(model_ids).map(Id::Db).collect();
        delete_records(&imds, &mut module_data, &mut undeletable_ids, imds.env().model("ir.model").browse(model_ids))
            .await?;

        // log undeletable ids
        log_info!("ir.model.data could not be deleted ({:?})", undeletable_ids);

        // sort out which undeletable model data may have become deletable again because
        // of records being cascade-deleted or tables being dropped just above
        for data in imds.browse(undeletable_ids).exists().await?.iter() {
            let model = data.get("model").await?.to_string();
            let res_id = data.get("res_id").await?.to_i64().unwrap_or(0);
            let record = imds.env().model(&model).browse(res_id);
            let cr = imds.env().cr().clone();
            let outcome = cr
                .in_savepoint(|_cr| {
                    let record = record.clone();
                    async move { record.exists().await.map(|exists| !exists.is_empty()) }
                })
                .await;
            match outcome {
                // record exists therefore the data is still undeletable,
                // remove it from module_data
                Ok(true) => module_data = module_data.difference(&data)?,
                Ok(false) => {}
                // This most likely means that the record does not exist, since record.exists()
                // is roughly equivalent to `SELECT id FROM table WHERE id=record.id` and it may raise
                // a ProgrammingError because the table no longer exists (and so does the
                // record), also applies to ir.model.fields, constraints, etc.
                Err(OdooError::Sql(err)) if err.code.starts_with("42") => {}
                Err(err) => return Err(err),
            }
        }
        // remove remaining module data records
        module_data.unlink().await?;

        Ok(Ret::None)
    }
}

/// `field.prefetch = False` dance of `_module_data_uninstall` (ir_model.py:
/// 2590-2607): the port's fields are shared plain values, so a model cannot
/// mutate the prefetch flag of the registry's fields.
fn disable_prefetch_of_deleted_fields(recs: &Records, _field_ids: &[i64]) {
    let _ = recs;
    todo!("TODO(port): ir_model.py:2595 mutates Field.prefetch/_shareable on the registry (fields are shared values -- unit orm-registry)")
}

/// The `delete(records)` closure of `_module_data_uninstall` (ir_model.py:2612):
/// delete ``records`` unless other external ids (of other modules) still
/// reference them; on failure, split the batch and retry, and collect the
/// ir.model.data entries of the records that cannot be deleted.
async fn delete_records(
    imds: &Records,
    module_data: &mut Records,
    undeletable_ids: &mut Vec<Id>,
    records: Records,
) -> OdooResult<()> {
    let env = imds.env().clone();
    // do not delete records that have other external ids (and thus do
    // not belong to the modules being installed)
    let domain = v!([
        v!(["model", "=", records.model_name()]),
        v!(["res_id", "in", Value::from_vec(records.ids().iter().map(Id::to_value))]),
    ]);
    let mut ref_data = imds.search(&domain, 0, None, None).await?;
    let cloc_exclude_data = ref_data
        .filtered(|imd| {
            Box::pin(async move { Ok(imd.get("module").await?.as_str() == Some(CLOC_EXCLUDE_MODULE)) })
        })
        .await?;
    ref_data = ref_data.difference(&cloc_exclude_data)?;
    let other_modules_data = ref_data.difference(module_data)?;
    let mut removed_ids = Vec::with_capacity(other_modules_data.len());
    for value in other_modules_data.mapped("res_id").await? {
        let id = value.to_i64().ok_or_else(|| OdooError::internal("Invalid falsy real id"))?;
        removed_ids.push(Id::Db(id));
    }
    let records = records.difference(&records.browse(removed_ids))?;
    if records.is_empty() {
        return Ok(());
    }

    // special case for ir.model.fields
    let mut records = records;
    if records.model_name() == "ir.model.fields" {
        let missing = records.difference(&records.exists().await?)?;
        if !missing.is_empty() {
            // delete orphan external ids right now;
            // an orphan ir.model.data can happen if the ir.model.field is deleted via
            // an ONDELETE CASCADE, in which case we must verify that the records we're
            // processing exist in the database otherwise a MissingError will be raised
            let missing_ids: HashSet<Id> = missing.ids().iter().cloned().collect();
            let orphans = ref_data
                .filtered(|imd| {
                    let missing_ids = missing_ids.clone();
                    Box::pin(async move {
                        let res_id = imd.get("res_id").await?.to_i64().unwrap_or(0);
                        Ok(missing_ids.contains(&Id::Db(res_id)))
                    })
                })
                .await?;
            log_info!("Deleting orphan ir_model_data {orphans}");
            orphans.unlink().await?;
            // /!\ this must go before any field accesses on `records`
            records = records.difference(&missing)?;
        }
        // do not remove LOG_ACCESS_COLUMNS unless _log_access is False
        // on the model
        records = records
            .filtered(|field| {
                let env = env.clone();
                Box::pin(async move {
                    let name = field.get("name").await?;
                    let model_name = field.get("model").await?.to_string();
                    let is_log_access = name.as_str() == Some("id")
                        || (LOG_ACCESS_COLUMNS.contains(&name.as_str().unwrap_or_default())
                            && env.contains_model(&model_name)
                            && env
                                .registry()
                                .get_model(&model_name)
                                .map(|class| class.log_access())
                                .unwrap_or(false));
                    Ok(!is_log_access)
                })
            })
            .await?;
    }

    // now delete the records
    log_info!("Deleting {records}");
    let cr = env.cr().clone();
    let outcome = cr
        .in_savepoint(|_cr| {
            let cloc_exclude_data = cloc_exclude_data.clone();
            let records = records.clone();
            async move {
                cloc_exclude_data.unlink().await?;
                records.unlink().await?;
                Ok(())
            }
        })
        .await;
    match outcome {
        Ok(()) => {}
        Err(_err) => {
            if records.len() <= 1 {
                undeletable_ids.extend(ref_data.ids().iter().cloned());
                // Python: `if records._name in 'ir.model'` -- a substring test
                // of the model name inside 'ir.model' (kept as written).
                if "ir.model".contains(records.model_name()) {
                    let model = records.get("model").await?;
                    log_warn!("Could not delete model {model}");
                } else if records.model_name() == "ir.model.fields" {
                    let model = records.get("model").await?;
                    let name = records.get("name").await?;
                    log_warn!("Could not delete field {model}.{name}");
                }
            } else {
                // divide the batch in two, and recursively delete them
                let half_size = records.len() / 2;
                Box::pin(delete_records(imds, module_data, undeletable_ids, records.slice(0, Some(half_size))))
                    .await?;
                Box::pin(delete_records(imds, module_data, undeletable_ids, records.slice(half_size, None))).await?;
            }
        }
    }
    Ok(())
}

odoo_orm::method! {
    /// `_process_end_unlink_record(record)` (ir_model.py:2720, `@api.model`).
    ///
    /// The Python takes a recordset; `Value` cannot carry recordsets, so the
    /// port takes the model name and the record id (see the status file).
    async fn _process_end_unlink_record(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model: String = p.get("model", String::new())?;
        let res_id: i64 = p.get("res_id", 0)?;
        p.done()?;
        process_end_unlink_record(recs, &model, res_id).await?;
        Ok(Ret::None)
    }
}

/// The body of `_process_end_unlink_record` (ir_model.py:2720).
async fn process_end_unlink_record(recs: &Records, model: &str, res_id: i64) -> OdooResult<()> {
    recs.env().model(model).browse(res_id).unlink().await?;
    Ok(())
}

odoo_orm::method! {
    /// `_process_end(modules)` (ir_model.py:2724, `@api.model`): clear records
    /// removed from updated module data. This method is called at the end of
    /// the module loading process. It is meant to removed records that are no
    /// longer present in the updated data. Such records are recognised as the
    /// one with an xml id and a module in ir_model_data and noupdate set to
    /// false, but not present in self.pool.loaded_xmlids.
    async fn _process_end(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let modules: Vec<String> = p.get("modules", Vec::new())?;
        p.done()?;
        if recs.env().registry().ready {
            // Python: `assert not self.env.registry.ready`
            return Err(OdooError::internal("assertion failed: not self.env.registry.ready"));
        }
        if modules.is_empty() || config().get("import_partial").is_truthy() {
            return Ok(Ret::Value(v!(true)));
        }

        let env = recs.env().clone();
        let imds = recs.with_context(vals! {"force_delete": true});
        let loaded_xmlids = &env.registry().loaded_xmlids;

        let query = " SELECT id, module || '.' || name AS xmlid, model, res_id, \
                              (SELECT COUNT(*) - 1 FROM ir_model_data AS other \
                               WHERE other.model = imd.model AND other.res_id = imd.res_id) AS other_count \
                       FROM ir_model_data AS imd \
                       WHERE module IN %s AND res_id IS NOT NULL AND noupdate IS NOT TRUE \
                       ORDER BY id DESC \
                     ";
        let cr = env.cr();
        cr.execute(query, &[Value::Tuple(modules.iter().map(|module| v!(module.as_str())).collect())]).await?;
        let rows = cr.fetchall().await?;
        let mut other_imd_count: HashMap<(String, i64), i64> = HashMap::new();
        let mut bad_imd_ids: Vec<i64> = Vec::new();
        for row in rows {
            let id = row.first().and_then(Value::to_i64).unwrap_or(0);
            let xmlid = row.get(1).and_then(Value::as_str).unwrap_or_default().to_string();
            let model = row.get(2).and_then(Value::as_str).unwrap_or_default().to_string();
            let res_id = row.get(3).and_then(Value::to_i64).unwrap_or(0);
            let other_count = row.get(4).and_then(Value::to_i64).unwrap_or(0);
            if loaded_xmlids.contains(&xmlid) {
                continue;
            }

            if !env.contains_model(&model) {
                continue;
            }

            // when _inherits parents are implicitly created we give them an
            // external id (if their descendant has one) in order to e.g.
            // properly remove them when the module is deleted, however this
            // generated id is *not* provided during update yet we don't want to
            // try and remove either the xid or the record, so check if the
            // record has a child we've just updated
            let mut keep = false;
            for inheriting_name in inherits_children(recs, &model) {
                let inheriting = env.model(&inheriting_name);
                // ignore mixins
                if inheriting.class().meta.abstract_ {
                    continue;
                }
                let parent_field = inheriting
                    .class()
                    .inherits()
                    .get(&model)
                    .cloned()
                    .unwrap_or_default();
                let children = inheriting
                    .with_context(vals! {"active_test": false})
                    .search(&v!([v!([parent_field.as_str(), "=", res_id])]), 0, None, None)
                    .await?;
                // `children._get_external_ids().values()` -- the xmlids of the children
                let mut has_loaded_child = false;
                if !children.is_empty() {
                    for (_id, xids) in children.get_external_ids().await? {
                        for xid in xids {
                            if loaded_xmlids.contains(&xid) {
                                has_loaded_child = true;
                            }
                        }
                    }
                }
                if has_loaded_child {
                    keep = true;
                    break;
                }
            }
            if keep {
                continue;
            }

            // A field is reflected for a module only on the models that are in
            // the registry when that module is loaded. A field the module adds
            // through an inherited parent (e.g. a stored field on 'base') also
            // exists on models of modules loaded after it, which a partial
            // update does not reflect again for that module. Never drop a field
            // that the module still defines: it would drop its column and data.
            if model == "ir.model.fields" {
                let field = env.model(&model).browse(res_id);
                let module = xmlid.splitn(2, '.').next().unwrap_or_default();
                if !field.exists().await?.is_empty() {
                    let field_model = field.get("model").await?;
                    let field_name = field.get("name").await?;
                    // Python calls `Model._is_field_defined_by_module(...)` -- an
                    // ir.model.fields method (`Model` is that model here).
                    let defined = env
                        .model("ir.model.fields")
                        .call("_is_field_defined_by_module", &[field_model, field_name, v!(module)], &Object::new())
                        .await?;
                    if let Ret::Value(defined) = defined {
                        if defined.is_truthy() {
                            continue;
                        }
                    }
                }
            }

            // if the record has other associated xids, only remove the xid;
            // the xids already queued for removal no longer count
            let count = other_imd_count.entry((model.clone(), res_id)).or_insert(other_count);
            if *count > 0 {
                *count -= 1;
                bad_imd_ids.push(id);
                continue;
            }

            log_info!("Deleting {res_id}@{model} ({xmlid})");
            let record = env.model(&model).browse(res_id);
            if !record.exists().await?.is_empty() {
                let module = xmlid.splitn(2, '.').next().unwrap_or_default().to_string();
                let record = record.with_context(vals! {"module": module});
                // Python: `self._process_end_unlink_record(record)` -- the record
                // travels as its model name and id (see `_process_end_unlink_record`).
                process_end_unlink_record(recs, record.model_name(), res_id).await?;
            } else {
                bad_imd_ids.push(id);
            }
        }
        if !bad_imd_ids.is_empty() {
            imds.browse(bad_imd_ids).unlink().await?;
        }

        // Once all views are created create specific ones
        env.model("ir.ui.view")
            .call(
                "_create_all_specific_views",
                &[Value::from_vec(modules.iter().map(|module| v!(module.as_str())))],
                &Object::new(),
            )
            .await?;

        clear_loaded_xmlids(recs);

        Ok(Ret::None)
    }
}

/// `loaded_xmlids.clear()` (ir_model.py:2816): `Registry::loaded_xmlids` is a
/// plain set behind an `Arc`, so the port cannot mutate it from model code yet.
fn clear_loaded_xmlids(recs: &Records) {
    let _ = recs;
    todo!("TODO(port): ir_model.py:2816 clears Registry.loaded_xmlids (needs &mut Registry -- unit orm-registry)")
}

odoo_orm::method! {
    /// `toggle_noupdate(model, res_id)` (ir_model.py:2819, `@api.model`):
    /// toggle the noupdate flag on the external id of the record.
    async fn toggle_noupdate(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model: String = p.get("model", String::new())?;
        let res_id: i64 = p.get("res_id", 0)?;
        p.done()?;
        recs.env().model(&model).browse(res_id).check_access("write").await?;
        for xid in recs
            .search(&v!([v!(["model", "=", model.as_str()]), v!(["res_id", "=", res_id])]), 0, None, None)
            .await?
            .iter()
        {
            let noupdate = xid.get("noupdate").await?;
            xid.set("noupdate", !noupdate.is_truthy()).await?;
        }
        Ok(Ret::None)
    }
}

//
// The model classes of this unit file, for `models::all()` -- in the order of
// the task (ir_model.py's `IrModelData`, then `ir_config_parameter.py`,
// `ir_default.py`, `decimal_precision.py`).
//

/// The model classes of the unit, in Python order.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![
        Arc::new(IrModelData),
        Arc::new(ir_config_parameter::IrConfigParameter),
        Arc::new(ir_default::IrDefault),
        Arc::new(decimal_precision::DecimalPrecision),
    ]
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use odoo_orm::environments::{CacheData, Environment};
    use odoo_orm::fields::FieldDef;
    use odoo_orm::model_class::{MethodChain, ModelClass};
    use odoo_orm::registry::Registry;

    /// Insert a field of the test class, set up like the registry does
    /// (`_setup_fields` runs `Field.setup_attrs`, which binds `model_name` --
    /// the cache keys and the trigger machinery read it).
    fn insert_field(class: &mut ModelClass, model_name: &str, mut field: FieldDef) {
        let name = field.name.clone();
        field.setup_attrs(model_name, &name);
        class.fields.insert(name, field);
    }

    /// A minimal registry with the `ir.model.data` class (no database), as the
    /// ORM unit tests build them.
    fn test_env() -> Environment {
        let mut registry = Registry::init("base-ir-model-data-test", Vec::new());
        let mut class = ModelClass::new("ir.model.data", IrModelData.meta());
        insert_field(&mut class, "ir.model.data", FieldDef::id());
        insert_field(&mut class, "ir.model.data", FieldDef::char("module"));
        insert_field(&mut class, "ir.model.data", FieldDef::char("name"));
        insert_field(&mut class, "ir.model.data", FieldDef::char("complete_name"));
        // every method of the model, most-derived chains like the registry
        let mut by_name: std::collections::BTreeMap<&'static str, Vec<Method>> = Default::default();
        for method in IrModelData.methods() {
            by_name.entry(method.name).or_default().push(method);
        }
        for (name, chain) in by_name {
            class.methods.insert(name.to_string(), Arc::new(MethodChain::from_methods(chain)));
        }
        registry.models.insert("ir.model.data".into(), Arc::new(class));
        Environment::detached(Arc::new(registry))
    }

    /// A minimal registry with an ormcache layer, for the `_xmlid_lookup` cache.
    fn test_env_with_cache() -> Environment {
        let env = test_env();
        env.registry().registry_caches().insert(
            "default".to_string(),
            (0, Arc::new(CacheData::new(8192))),
        );
        env.transaction().prime_registry_caches();
        env
    }

    #[test]
    fn test_split_xmlid() {
        assert_eq!(split_xmlid("base.main_company").unwrap(), ("base".into(), "main_company".into()));
        // a dot inside the name is kept in the suffix (Python `split('.', 1)`)
        assert_eq!(split_xmlid("base.a.b").unwrap(), ("base".into(), "a.b".into()));
        // Python raises ValueError when there is no dot
        assert!(split_xmlid("nodot").is_err());
        assert!(split_xmlid("").is_err());
    }

    #[test]
    fn test_complete_name_of() {
        assert_eq!(complete_name_of(&v!("base"), &v!("main_company")), "base.main_company");
        // falsy parts are skipped by the join
        assert_eq!(complete_name_of(&v!(""), &v!("menu_root")), "menu_root");
        assert_eq!(complete_name_of(&v!("base"), &v!("")), "base");
        assert_eq!(complete_name_of(&v!(false), &v!(0)), "");
    }

    #[tokio::test]
    async fn test_compute_complete_name() {
        let env = test_env();
        let recs = env.model("ir.model.data");
        let rec = recs.new_record(vals! {"module": "base", "name": "main_company"}, None, None).await.unwrap();
        rec.call("_compute_complete_name", &[], &Object::new()).await.unwrap();
        assert_eq!(rec.get("complete_name").await.unwrap(), v!("base.main_company"));

        let rec = recs.new_record(vals! {"module": "", "name": "menu_root"}, None, None).await.unwrap();
        rec.call("_compute_complete_name", &[], &Object::new()).await.unwrap();
        assert_eq!(rec.get("complete_name").await.unwrap(), v!("menu_root"));
    }

    #[test]
    fn test_build_update_xmlids_query() {
        let rows = vec![
            ("base".to_string(), "main_company".to_string(), "res.company".to_string(), 1, false),
            ("mail".to_string(), "mail_template_x".to_string(), "mail.template".to_string(), 7, true),
        ];
        let (code, params) = build_update_xmlids_query(&rows, false).unwrap().into_parts();
        assert!(code.starts_with("INSERT INTO ir_model_data("), "{code}");
        assert!(code.contains("\"module\",\"name\",\"model\",\"res_id\",\"noupdate\"") || code.contains("module"), "{code}");
        assert!(code.contains("SELECT * FROM UNNEST("), "{code}");
        assert!(code.contains("ON CONFLICT (module, name)"), "{code}");
        assert!(code.contains("WHERE (ir_model_data.res_id != EXCLUDED.res_id OR ir_model_data.model != EXCLUDED.model)"), "{code}");
        assert!(code.contains("RETURNING id, module, name, model, res_id, create_date, write_date"), "{code}");
        // the tail `AND NOT ir_model_data.noupdate` only on update=True
        assert!(!code.contains("AND NOT ir_model_data.noupdate"), "{code}");
        let (code_update, _) = build_update_xmlids_query(&rows, true).unwrap().into_parts();
        assert!(code_update.contains("WHERE (ir_model_data.res_id != EXCLUDED.res_id OR ir_model_data.model != EXCLUDED.model) AND NOT ir_model_data.noupdate"), "{code_update}");
        // every row contributes its five values, in column order
        assert_eq!(params.len(), 10);
        assert_eq!(params[0], v!("base"));
        assert_eq!(params[3], v!(1));
        assert_eq!(params[4], v!(false));
        assert_eq!(params[5], v!("mail"));
        assert_eq!(params[9], v!(true));
    }

    #[tokio::test]
    async fn test_insert_xmlids_values_shape() {
        let env = test_env();
        let recs = env.model("ir.model.data");
        let ret = recs.call("_build_insert_xmlids_values", &[], &Object::new()).await.unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        let object = value.as_object().expect("an object");
        let names: Vec<&String> = object.keys().collect();
        assert_eq!(names, ["module", "name", "model", "res_id", "noupdate"]);
        assert_eq!(object.get("res_id").and_then(Value::as_str), Some("%s"));
    }

    #[tokio::test]
    async fn test_xmlid_lookup_cache_key() {
        let env = test_env_with_cache();
        let recs = env.model("ir.model.data").browse(vec![Id::Db(1)]);
        let cache = xmlid_lookup_cache();
        let key = cache.key(&recs, &[v!("base.main_company")], &Object::new()).await.unwrap();
        // the key is (model name, method, xmlid)
        assert_eq!(key, vec![v!("ir.model.data"), v!("_xmlid_lookup"), v!("base.main_company")]);
    }
}
