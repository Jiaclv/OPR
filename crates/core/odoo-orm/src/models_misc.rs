//! Port of `odoo/orm/models.py` lines 552-709, 1299-1314, 5190-5239 and
//! 5284-5342 — the miscellany of `BaseModel`: the decorator-method
//! collections (`_constraint_methods` / `_ondelete_methods` /
//! `_onchange_methods`), `__ensure_xml_id`, `_validate_fields`,
//! `_get_external_ids` / `get_external_id`, `is_transient`, `action_archive` /
//! `action_unarchive`, `_register_hook` / `_unregister_hook`,
//! `_get_redirect_suggested_company` and `_can_return_content`
//! (unit: orm-records).
//!
//! The lines 118-159 (`parse_read_group_spec`, `raise_on_invalid_object_name`,
//! `fix_import_export_id_paths`, `to_record_ids`) belong to the read-group and
//! import/export units; the port keeps them there (see the status file).
//!
//! The parameter warnings of `_constraint_methods` / `_onchange_methods`
//! (models.py:569-612) are ported in `decorators.rs` (`check_constrains`,
//! `check_onchange`); the registry composition runs them when it fills the
//! `ModelClass` maps this module reads.

use indexmap::IndexMap;
use odoo::prelude::*;
use odoo_tools::sql::SQL;

use crate::fields::FieldType;
use crate::identifiers::Id;
use crate::method::{Method, Params, Ret};
use crate::model_class::{MethodName, ModelClass};
use crate::records::Records;

/// `_has_cycle(field_name=None)` (models.py:5127-5188): return whether the
/// records in ``recs`` are in a loop by following the relationship of
/// ``field_name`` — the parent field by default. The method does not use
/// EXCLUSIVE LOCK for the sake of performance, so loops may still be created
/// by concurrent transactions. The active flag and the record rules are
/// ignored: the check is a direct recursive SQL query with cycle detection.
pub async fn has_cycle(recs: &Records, field_name: Option<&str>) -> OdooResult<bool> {
    let class = recs.class();
    let field_name = field_name
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| class.parent_name())
        .to_string();
    let Some(field) = class.field(&field_name) else {
        return Err(OdooError::internal(format!("Invalid field_name: {field_name:?}")));
    };
    if !(matches!(field.ty, FieldType::Many2many | FieldType::Many2one)
        && field.comodel() == Some(recs.model_name())
        && field.store == Some(true))
    {
        return Err(OdooError::internal(format!(
            "Field must be a many2one or many2many relation on itself: {field_name:?}"
        )));
    }
    // Python: `if not self.ids or not self[field_name]: return False`
    if recs.is_empty() || recs.recs(&field_name).await?.is_empty() {
        return Ok(false);
    }
    recs.flush_model(Some(&[field_name.as_str()])).await?;
    let (relation, column1, column2) = if field.ty == FieldType::Many2many {
        let crate::fields::FieldArgs::Many2many { relation, column1, column2, .. } = &field.args else {
            return Err(OdooError::internal(format!("Field {field_name:?} has no many2many arguments")));
        };
        (
            relation.clone().unwrap_or_default(),
            column1.clone().unwrap_or_default(),
            column2.clone().unwrap_or_default(),
        )
    } else {
        (class.table(), "id".to_string(), field_name.clone())
    };
    let identifier = |name: &str| SQL::identifier(name).map(|sql| sql.sql_tuple().0);
    let sql = format!(
        "WITH RECURSIVE __reachability AS (\
         SELECT {col1} AS source, {col2} AS destination FROM {rel} WHERE {col1} IN %s AND {col2} IS NOT NULL\
         UNION \
         SELECT r.source, t.{col2} FROM __reachability r \
         JOIN {rel} t ON r.destination = t.{col1} AND t.{col2} IS NOT NULL\
         ) \
         SELECT 1 FROM __reachability WHERE source = destination LIMIT 1",
        rel = identifier(&relation)?,
        col1 = identifier(&column1)?,
        col2 = identifier(&column2)?,
    );
    let cr = recs.env().cr();
    cr.execute(&sql, &[Value::Tuple(recs.ids().iter().map(Id::to_value).collect())]).await?;
    Ok(cr.fetchone().await?.is_some())
}

/// The Python `@classmethod is_transient` (models.py:5232): whether the model
/// is transient. The port keeps it on the composed class —
/// [`ModelClass::is_transient`] — which is what callers use.

/// `_constraint_methods` (models.py:552): the methods implementing Python
/// constraints (`@api.constrains`). Python walks the model class and memoizes
/// the list; the port's registry composition fills
/// [`ModelClass::constraint_methods`] (field -> methods, keyed by the first
/// constrained field), and this returns the distinct method names.
pub fn constraint_methods(class: &ModelClass) -> Vec<MethodName> {
    let mut methods = Vec::new();
    for names in class.constraint_methods.values() {
        for name in names {
            if !methods.contains(name) {
                methods.push(name);
            }
        }
    }
    methods
}

/// `_ondelete_methods` (models.py:581): the methods implementing checks before
/// unlinking (`@api.ondelete`), as the `(model, method)` pairs the registry
/// composition stores on [`ModelClass::ondelete_methods`].
pub fn ondelete_methods(class: &ModelClass) -> Vec<(String, MethodName)> {
    class.ondelete_methods.values().cloned().collect()
}

/// `_onchange_methods` (models.py:593): the map from field names to onchange
/// methods (`@api.onchange`). The `change_default` user-onchange of
/// models.py:614-623 is not ported (see the status file); the rest is exactly
/// the map the registry composition fills on [`ModelClass::onchange_methods`].
pub fn onchange_methods(class: &ModelClass) -> &IndexMap<String, Vec<MethodName>> {
    &class.onchange_methods
}

impl Records {
    /// `__ensure_xml_id(skip=False)` (models.py:632): create missing external
    /// ids for the records in ``self``, and return the pairs
    /// `(record, xmlid)` — the generator of Python becomes a `Vec`. A skipped
    /// call pairs every record with `None`.
    pub async fn ensure_xml_id(&self, skip: bool) -> OdooResult<Vec<(Records, Option<String>)>> {
        if skip {
            return Ok(self.iter().map(|record| (record, None)).collect());
        }
        if self.is_empty() {
            return Ok(Vec::new());
        }
        // Python raises when the table is not an ordinary one (models.py:644)
        if !crate::registry_init::_is_an_ordinary_table(self).await? {
            return Err(OdooError::internal(format!(
                "You can not export the column ID of model {}, because the table {} is not an ordinary table.",
                self.model_name(),
                self.class().table(),
            )));
        }

        let modname = "__export__";

        let cr = self.env().cr();
        cr.execute(
            "SELECT res_id, module, name FROM ir_model_data WHERE model = %s AND res_id IN %s",
            &[Value::from(self.model_name()), Value::Tuple(self.ids().iter().map(Id::to_value).collect())],
        )
        .await?;
        let mut xids: indexmap::IndexMap<Id, (String, String)> = indexmap::IndexMap::new();
        for row in cr.fetchall().await? {
            let res_id = row.first().and_then(Value::as_i64).map(Id::Db);
            let module = row.get(1).and_then(Value::as_str).unwrap_or_default().to_string();
            let name = row.get(2).and_then(Value::as_str).unwrap_or_default().to_string();
            if let Some(res_id) = res_id {
                xids.insert(res_id, (module, name));
        }
        }
        let to_xid = |xids: &indexmap::IndexMap<Id, (String, String)>, record_id: &Id| -> Option<String> {
            xids.get(record_id).map(|(module, name)| {
                if module.is_empty() {
                    name.clone()
                } else {
                    format!("{module}.{name}")
                }
            })
        };

        // create missing xml ids
        let xids_for_filter = xids.clone();
        let missing = self
            .filtered(|record| {
                let xids = xids_for_filter.clone();
                Box::pin(async move { Ok(!xids.contains_key(&record.id()?)) })
            })
            .await?;
        if missing.is_empty() {
            let mut pairs = Vec::with_capacity(self.len());
            for record in self.iter() {
                let id = record.id()?;
                pairs.push((record, to_xid(&xids, &id)));
            }
            return Ok(pairs);
        }

        for record in missing.iter() {
            let id = record.id()?;
            xids.insert(
                id.clone(),
                (
                    modname.to_string(),
                    format!(
                        "{}_{}_{}",
                        self.class().table(),
                        id.as_i64().unwrap_or_default(),
                        &uuid::Uuid::new_v4().simple().to_string()[..8]
                    ),
                ),
            );
        }

        // Python bulk-loads the missing xml ids with a COPY FROM (io.StringIO,
        // psycopg2); the port has no COPY support, the same rows go through a
        // regular multi-row INSERT
        let mut rows: Vec<Value> = Vec::with_capacity(missing.len());
        let mut placeholders: Vec<String> = Vec::with_capacity(missing.len());
        for record in missing.iter() {
            let id = record.id()?;
            let (module, name) = xids.get(&id).cloned().unwrap_or_default();
            rows.push(Value::Tuple(vec![
                Value::from(module),
                Value::from(self.model_name()),
                Value::from(name),
                id.to_value(),
            ]));
            placeholders.push("(%s, %s, %s, %s)".to_string());
        }
        cr.execute(
            &format!("INSERT INTO ir_model_data (module, model, name, res_id) VALUES {}", placeholders.join(", ")),
            &rows,
        )
        .await?;
        self.env()
            .model("ir.model.data")
            .invalidate_model(Some(&["module", "model", "name", "res_id"]), false)
            .await?;

        let mut pairs = Vec::with_capacity(self.len());
        for record in self.iter() {
            let id = record.id()?;
            pairs.push((record, to_xid(&xids, &id)));
        }
        Ok(pairs)
    }

    /// `_validate_fields(field_names, excluded_names=())` (models.py:1299):
    /// invoke the constraint methods for which at least one field name is in
    /// ``field_names`` and none is in ``excluded_names``.
    pub async fn validate_fields(&self, field_names: &[&str], excluded_names: &[&str]) -> OdooResult<()> {
        // run constrains just as sudoed computed-stored fields
        let records = self.sudo(true);
        let methods = constraint_methods(self.class());
        if methods.is_empty() {
            return Ok(());
        }
        for check in methods {
            let Some(chain) = self.class().method_chain(check) else { continue };
            let Some(method) = chain.get(0) else { continue };
            let constrains = &method.flags.constrains;
            if field_names.iter().any(|name| constrains.iter().any(|c| c == name))
                && !excluded_names.iter().any(|name| constrains.iter().any(|c| c == name))
            {
                records.call(check, &[], &Object::new()).await?;
            }
        }
        Ok(())
    }

    /// `_get_external_ids()` (models.py:5190): retrieve the external ID(s) of
    /// any database record, as `(id, [xmlid, ...])` pairs in recordset order
    /// (Python returns a dict keyed by the record ids).
    pub async fn get_external_ids(&self) -> OdooResult<Vec<(Id, Vec<String>)>> {
        // the domain matches the external ids of the records of this model
        let origin_ids = self.origin_ids();
        let domain = v!([
            v!(["model", "=", self.model_name()]),
            v!(["res_id", "in", Value::from_vec(origin_ids.iter().map(Id::to_value))]),
        ]);
        let ir_model_data = self.model("ir.model.data").sudo(true);
        let kwargs = vals! {"order": "id"};
        let fields = Value::from_vec([v!("module"), v!("name"), v!("res_id")]);
        let ret = ir_model_data.call("search_read", &[domain, fields], &kwargs).await?;
        let Ret::Value(rows) = ret else {
            return Err(OdooError::internal("_get_external_ids: search_read did not return a value"));
        };
        let mut result = std::collections::HashMap::new();
        for row in rows.as_slice().unwrap_or_default() {
            let module = row.get("module").and_then(Value::as_str).unwrap_or_default();
            let name = row.get("name").and_then(Value::as_str).unwrap_or_default();
            let res_id = row.get("res_id").and_then(Value::as_i64);
            if let Some(res_id) = res_id {
                result
                    .entry(Id::Db(res_id))
                    .or_insert_with(Vec::new)
                    .push(format!("{module}.{name}"));
            }
        }
        // Python: `{record.id: result[record._origin.id] for record in self}` —
        // the values come from the origin record, the keys are the record ids
        // (possibly new ids)
        let mut pairs = Vec::with_capacity(self.len());
        for record in self.iter() {
            let id = record.id()?;
            let origin_id = match record.ids().first() {
                Some(id) => match id.origin() {
                    Some(origin) => Id::Db(origin),
                    None => id.clone(),
                },
                None => continue,
            };
            let xmlids = result.get(&origin_id).cloned().unwrap_or_default();
            pairs.push((id, xmlids));
        }
        Ok(pairs)
    }

    /// `get_external_id()` (models.py:5211): retrieve the external ID of any
    /// database record — the first one when several exist, `""` when there is
    /// none (to be usable as a function field).
    pub async fn get_external_id(&self) -> OdooResult<Vec<(Id, String)>> {
        let results = self.get_external_ids().await?;
        Ok(results
            .into_iter()
            .map(|(id, xmlids)| (id, xmlids.into_iter().next().unwrap_or_default()))
            .collect())
    }

    /// `action_archive()` (models.py:5284): set the active field to `False` on
    /// the active records of ``self``.
    pub async fn action_archive(&self) -> OdooResult<()> {
        let field_name = self.active_name()?;
        let field_name = field_name.as_str();
        let active_recs = self
            .filtered(|rec| {
                let field_name = field_name.to_string();
                Box::pin(async move { Ok(rec.get(&field_name).await?.is_truthy()) })
            })
            .await?;
        active_recs.set(field_name, false).await?;
        Ok(())
    }

    /// `action_unarchive()` (models.py:5295): set the active field to `True`
    /// on the inactive records of ``self``.
    pub async fn action_unarchive(&self) -> OdooResult<()> {
        let field_name = self.active_name()?;
        let field_name = field_name.as_str();
        let inactive_recs = self
            .filtered(|rec| {
                let field_name = field_name.to_string();
                Box::pin(async move { Ok(!rec.get(&field_name).await?.is_truthy()) })
            })
            .await?;
        inactive_recs.set(field_name, true).await?;
        Ok(())
    }

    /// `_get_redirect_suggested_company()` (models.py:5312): return the
    /// suggested company to be set on the context in case of a URL
    /// redirection to the record — `None` stands for Python's `False`.
    pub async fn get_redirect_suggested_company(&self) -> OdooResult<Option<Records>> {
        if self.contains_field("company_id") {
            return Ok(Some(self.recs("company_id").await?));
        } else if self.contains_field("company_ids") {
            let companies = self.recs("company_ids").await?;
            let user_companies = self.env().user().recs("company_ids").await?;
            // Python: `(self.company_ids & self.env.user.company_ids)[:1]`
            let both = companies.intersect(&user_companies)?;
            return Ok(Some(both.slice(0, Some(1))));
        }
        Ok(None)
    }

    /// `_can_return_content(field_name=None, access_token=None)`
    /// (models.py:5328): determine whether one can export a file or an image
    /// from a field of record ``self``, even if ``self`` is not accessible to
    /// the current user. The base implementation always refuses; addons
    /// override it.
    pub fn can_return_content(&self, field_name: Option<&str>, access_token: Option<&str>) -> OdooResult<bool> {
        let _ = (field_name, access_token);
        self.ensure_one()?;
        Ok(false)
    }

    /// `_register_hook()` (models.py:5306): stuff to do right after the
    /// registry is built. The base implementation does nothing.
    pub fn register_hook(&self) -> OdooResult<()> {
        Ok(())
    }

    /// `_unregister_hook()` (models.py:5309): clean up what
    /// [`Records::register_hook`] has done. The base implementation does
    /// nothing.
    pub fn unregister_hook(&self) -> OdooResult<()> {
        Ok(())
    }

    /// `_active_name` of the model, as `action_archive` / `action_unarchive`
    /// read it; the Python `assert` on a missing field becomes an error.
    fn active_name(&self) -> OdooResult<String> {
        self.class().active_name().map(str::to_string).ok_or_else(|| {
            OdooError::internal(format!("No 'active' field on model {}", self.model_name()))
        })
    }
}

// ---------------------------------------------------------------------------
// The registered methods (docs/ORM_DESIGN.md §5).
// ---------------------------------------------------------------------------

crate::method! {
    /// `__ensure_xml_id(skip=False)` (models.py:632): create missing external
    /// ids for ``self`` and pair the records with their xml ids. The port
    /// returns the pairs as `[[id, xmlid|null], ...]` — ids serialized as the
    /// record ids (`int_ids`), like the RPC layer does for recordsets.
    #[allow(non_snake_case)]
    pub async fn __ensure_xml_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let skip: bool = p.get("skip", false)?;
        p.done()?;
        let pairs = recs.ensure_xml_id(skip).await?;
        let rows = pairs
            .into_iter()
            .map(|(record, xmlid)| {
                let id = record.id().map(|id| id.to_value()).unwrap_or(Value::Null);
                v!([id, xmlid.map(Value::from).unwrap_or(Value::Null)])
            })
            .collect::<Vec<_>>();
        Ok(Ret::Value(Value::from_vec(rows)))
    }

    /// `_validate_fields(field_names, excluded_names=())` (models.py:1299).
    pub async fn _validate_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field_names: Vec<String> = p.get("field_names", Vec::new())?;
        let excluded_names: Vec<String> = p.get("excluded_names", Vec::new())?;
        p.done()?;
        let field_names = field_names.iter().map(String::as_str).collect::<Vec<_>>();
        let excluded_names = excluded_names.iter().map(String::as_str).collect::<Vec<_>>();
        recs.validate_fields(&field_names, &excluded_names).await?;
        Ok(Ret::None)
    }

    /// `_has_cycle(field_name=None)` (models.py:5127): whether the records are
    /// in a loop by following the relationship of the field — the parent field
    /// by default.
    pub async fn _has_cycle(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field_name: Option<String> = p.opt("field_name")?;
        p.done()?;
        Ok(Ret::Value(Value::from(has_cycle(recs, field_name.as_deref()).await?)))
    }

    /// `_get_external_ids()` (models.py:5190): the dict
    /// `{id: [xmlid, ...]}`, keyed by the string form of the record ids.
    pub async fn _get_external_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let pairs = recs.get_external_ids().await?;
        let mut result = Object::new();
        for (id, xmlids) in pairs {
            let key = match &id {
                Id::Db(db_id) => db_id.to_string(),
                Id::New(new_id) => format!("{new_id}"),
            };
            result.insert(key, Value::from_vec(xmlids));
        }
        Ok(Ret::Value(Value::Object(result)))
    }

    /// `get_external_id()` (models.py:5211): the dict `{id: xmlid}` — an empty
    /// string when a record has no external id.
    pub async fn get_external_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let pairs = recs.get_external_id().await?;
        let mut result = Object::new();
        for (id, xmlid) in pairs {
            let key = match &id {
                Id::Db(db_id) => db_id.to_string(),
                Id::New(new_id) => format!("{new_id}"),
            };
            result.insert(key, Value::from(xmlid));
        }
        Ok(Ret::Value(Value::Object(result)))
    }

    /// `action_archive()` (models.py:5284).
    pub async fn action_archive(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.action_archive().await?;
        Ok(Ret::None)
    }

    /// `action_unarchive()` (models.py:5295).
    pub async fn action_unarchive(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.action_unarchive().await?;
        Ok(Ret::None)
    }

    /// `_register_hook()` (models.py:5306).
    pub async fn _register_hook(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.register_hook()?;
        Ok(Ret::None)
    }

    /// `_unregister_hook()` (models.py:5309).
    pub async fn _unregister_hook(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.unregister_hook()?;
        Ok(Ret::None)
    }

    /// `_get_redirect_suggested_company()` (models.py:5312): the suggested
    /// company, or `False` in Python — `null` in the port.
    pub async fn _get_redirect_suggested_company(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        match recs.get_redirect_suggested_company().await? {
            Some(company) => Ok(Ret::Records(company)),
            None => Ok(Ret::Value(Value::Bool(false))),
        }
    }

    /// `_can_return_content(field_name=None, access_token=None)` (models.py:5328).
    pub async fn _can_return_content(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field_name: Option<String> = p.opt("field_name")?;
        let access_token: Option<String> = p.opt("access_token")?;
        p.done()?;
        let allowed = recs.can_return_content(field_name.as_deref(), access_token.as_deref())?;
        Ok(Ret::Value(Value::from(allowed)))
    }
}

/// The base methods of this module, for [`crate::models::base_model_methods`].
pub fn base_methods() -> Vec<Method> {
    vec![
        Method::new("__ensure_xml_id", __ensure_xml_id),
        Method::new("_validate_fields", _validate_fields),
        Method::new("_has_cycle", _has_cycle),
        Method::new("_get_external_ids", _get_external_ids),
        Method::new("get_external_id", get_external_id),
        Method::new("action_archive", action_archive),
        Method::new("action_unarchive", action_unarchive),
        Method::new("_register_hook", _register_hook),
        Method::new("_unregister_hook", _unregister_hook),
        Method::new("_get_redirect_suggested_company", _get_redirect_suggested_company),
        Method::new("_can_return_content", _can_return_content),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::environments::Environment;
    use crate::fields::FieldDef;
    use crate::method::MethodCtx;
    use crate::model_class::{MethodChain, ModelClass, ModelMeta};
    use crate::registry::Registry;
    use std::sync::Arc;

    fn dummy<'a>(_recs: &'a Records, _args: &'a [Value], _kwargs: &'a Object, _cx: &'a mut MethodCtx)
        -> crate::method::BoxedMethod<'a>
    {
        Box::pin(async { Ok(Ret::None) })
    }

    /// Set the field up on its model (`Field._setup_attrs__`), like the
    /// registry composition does — notably the `model_name` the cache keys
    /// are built with.
    fn defined(model: &str, field: FieldDef) -> FieldDef {
        let name = field.name.clone();
        let mut field = field;
        field.setup_attrs(model, &name);
        field
    }

    /// A registry with `res.partner(active, name)`, one constrains method on
    /// `name`, an onchange method, and an ondelete method, plus the base
    /// method chains.
    fn test_env() -> (Environment, Arc<ModelClass>) {
        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        class.fields.insert("id".into(), defined("res.partner", FieldDef::id()));
        class.fields
            .insert("active".into(), defined("res.partner", FieldDef::boolean("active").store(true)));
        class.fields.insert("name".into(), defined("res.partner", FieldDef::char("name")));
        class.constraint_methods.insert("name".into(), vec!["_check_name"]);
        class.onchange_methods.insert("name".into(), vec!["_onchange_name"]);
        class
            .ondelete_methods
            .insert("active".into(), ("res.partner".to_string(), "_ondelete_partner"));
        let mut registry = Registry::init("test_db", Vec::new());
        registry.set_model("res.partner", Arc::new(class.clone()));
        // the method chains: the base ones plus the decorator methods
        let mut chains: indexmap::IndexMap<String, Vec<Method>> = indexmap::IndexMap::new();
        for method in crate::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        chains
            .entry("_check_name".to_string())
            .or_default()
            .push(Method::new("_check_name", dummy).constrains(&["name"]));
        chains
            .entry("_onchange_name".to_string())
            .or_default()
            .push(Method::new("_onchange_name", dummy).onchange(&["name"]));
        chains
            .entry("_ondelete_partner".to_string())
            .or_default()
            .push(Method::new("_ondelete_partner", dummy).ondelete(false));
        for (name, methods) in chains {
            class.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
        }
        registry.set_model("res.partner", Arc::new(class.clone()));
        (Environment::detached(Arc::new(registry)), Arc::new(class))
    }

    #[test]
    fn test_decorator_method_collections() {
        let (_, class) = test_env();
        // _constraint_methods: the distinct methods, whatever the key field
        assert_eq!(constraint_methods(&class), vec!["_check_name"]);
        // _ondelete_methods: the (model, method) pairs
        assert_eq!(
            ondelete_methods(&class),
            vec![("res.partner".to_string(), "_ondelete_partner")]
        );
        // _onchange_methods: the map field -> methods
        assert_eq!(
            onchange_methods(&class).get("name").map(Vec::as_slice),
            Some(&["_onchange_name"][..])
        );
    }

    /// `_has_cycle` (models.py:5127): the field checks, the early returns and
    /// the recursive query (no loop on the null cursor).
    #[tokio::test]
    async fn test_has_cycle() {
        let (env, _class) = test_env();
        let recs = env.model("res.partner").browse(vec![Id::Db(1)]);
        let err = has_cycle(&recs, Some("nope")).await.unwrap_err();
        assert!(err.to_string().contains("Invalid field_name"), "{err}");
        // the default field is the parent field, `parent_id` — missing here
        let err = has_cycle(&recs, None).await.unwrap_err();
        assert!(err.to_string().contains("Invalid field_name"), "{err}");
        // a field that is not a relation on itself (checked on an empty
        // recordset too, like Python)
        let err = has_cycle(&recs, Some("name")).await.unwrap_err();
        assert!(err.to_string().contains("many2one or many2many relation on itself"), "{err}");

        // a self many2one: an empty recordset is never in a loop, without
        // values neither, and with a cached parent the recursive query runs
        let mut registry = Registry::init("cycle_db", Vec::new());
        let mut tree = ModelClass::new("res.partner.category", ModelMeta::new("res.partner.category"));
        tree.fields.insert("id".into(), defined("res.partner.category", FieldDef::id()));
        tree.fields.insert(
            "parent_id".into(),
            defined("res.partner.category", FieldDef::many2one("parent_id", "res.partner.category").store(true)),
        );
        let mut chains: indexmap::IndexMap<String, Vec<Method>> = indexmap::IndexMap::new();
        for method in crate::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for (name, methods) in chains {
            tree.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
        }
        registry.set_model("res.partner.category", Arc::new(tree));
        let env = Environment::null_cursor(Arc::new(registry));
        let none = env.model("res.partner.category").browse(Vec::<Id>::new());
        assert!(!has_cycle(&none, None).await.unwrap());
        let cats = env.model("res.partner.category").browse(vec![Id::Db(1), Id::Db(2)]);
        // the parents are in the cache: record 1 points to 2, record 2 to none
        let parent_id = cats.class().get_field("parent_id").unwrap();
        let mut records = cats.iter();
        let first = records.next().expect("a first record");
        let second = records.next().expect("a second record");
        env.cache().set(&first, parent_id, v!(2), false).await.unwrap();
        env.cache().set(&second, parent_id, v!(false), false).await.unwrap();
        // no loop on the null cursor (the query selects nothing)
        assert!(!has_cycle(&cats, None).await.unwrap());
        assert!(!has_cycle(&cats, Some("parent_id")).await.unwrap());
        // through the calling convention
        let ret = cats.call("_has_cycle", &[], &Object::new()).await.unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value, Value::Bool(false));
    }

    #[tokio::test]
    async fn test_validate_fields_runs_matching_constrains() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1)]);
        // the constraint of `name` runs when `name` is modified
        recs.validate_fields(&["name"], &[]).await.unwrap();
        // ... not when another field is modified
        recs.validate_fields(&["active"], &[]).await.unwrap();
        // ... and not when it is excluded
        recs.validate_fields(&["name", "active"], &["name"]).await.unwrap();
        // the registered form
        let kwargs = vals! {"field_names": v!(["name"]), "excluded_names": v!([])};
        recs.call("_validate_fields", &[], &kwargs).await.unwrap();
        let kwargs = vals! {"field_names": v!(["name"]), "excluded_names": v!(["name"])};
        recs.call("_validate_fields", &[], &kwargs).await.unwrap();
    }

    #[tokio::test]
    async fn test_hooks_and_can_return_content() {
        let (env, class) = test_env();
        let recs = Records::new(env.clone(), Arc::clone(&class), vec![Id::Db(1)]);
        recs.register_hook().unwrap();
        recs.unregister_hook().unwrap();
        recs.call("_register_hook", &[], &Object::new()).await.unwrap();
        recs.call("_unregister_hook", &[], &Object::new()).await.unwrap();
        // _can_return_content: base implementation refuses, and requires a singleton
        assert_eq!(recs.can_return_content(Some("image"), None).unwrap(), false);
        let multi = Records::new(env, class, vec![Id::Db(1), Id::Db(2)]);
        assert!(multi.can_return_content(None, None).is_err());
        let kwargs = vals! {"field_name": "image", "access_token": "tok"};
        let ret = recs.call("_can_return_content", &[], &kwargs).await.unwrap();
        assert!(matches!(ret, Ret::Value(Value::Bool(false))));
    }

    /// `action_archive` first filters the active records — the field read on a
    /// real record fetches from the database (fields.py:1876, unit orm-read),
    /// which fails on the connection-less cursor, through the inherent
    /// method and the registered one.
    #[tokio::test]
    #[should_panic(expected = "Cursor already closed")]
    async fn test_action_archive_fetches_active() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1)]);
        recs.action_archive().await.unwrap();
    }

    #[tokio::test]
    #[should_panic(expected = "Cursor already closed")]
    async fn test_action_unarchive_fetches_active() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1)]);
        recs.action_unarchive().await.unwrap();
    }

    #[tokio::test]
    #[should_panic(expected = "Cursor already closed")]
    async fn test_action_archive_registered_fetches_active() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1)]);
        recs.call("action_archive", &[], &Object::new()).await.unwrap();
    }

    #[tokio::test]
    async fn test_action_archive_requires_active_field() {
        // a model without an active field refuses archiving (Python assert):
        // the base methods are installed, so the registered form works too
        let mut registry = Registry::init("test_db2", Vec::new());
        let mut class = ModelClass::new("res.city", ModelMeta::new("res.city"));
        class.fields.insert("id".into(), defined("res.city", FieldDef::id()));
        class.fields.insert("name".into(), defined("res.city", FieldDef::char("name")));
        let mut chains: indexmap::IndexMap<String, Vec<Method>> = indexmap::IndexMap::new();
        for method in crate::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for (name, methods) in chains {
            class.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
        }
        let class = Arc::new(class);
        registry.set_model("res.city", Arc::clone(&class));
        let env = Environment::detached(Arc::new(registry));
        let recs = Records::new(env, class, vec![Id::Db(1)]);
        let err = recs.action_archive().await.unwrap_err();
        assert!(err.to_string().contains("No 'active' field"), "{err}");
        // the registered form too
        let err = recs.call("action_archive", &[], &Object::new()).await.unwrap_err();
        assert!(err.to_string().contains("No 'active' field"), "{err}");
    }

    #[tokio::test]
    async fn test_ensure_xml_id() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1), Id::Db(2)]);
        // skip: pairs of (record, None)
        let pairs = recs.ensure_xml_id(true).await.unwrap();
        assert_eq!(pairs.len(), 2);
        assert!(pairs.iter().all(|(_, xmlid)| xmlid.is_none()));
        assert_eq!(pairs[0].0.ids(), &[Id::Db(1)]);
        // the registered form serializes to [id, null]
        let ret = recs.call("__ensure_xml_id", &[], &vals! {"skip": true}).await.unwrap();
        let Ret::Value(Value::Array(rows)) = ret else { panic!("expected a value") };
        assert_eq!(rows.len(), 2);
        // empty recordset: no pairs
        let empty = recs.browse(());
        assert!(empty.ensure_xml_id(false).await.unwrap().is_empty());
    }

    /// The ordinary-table check runs before anything else (models.py:644):
    /// without a database the `pg_class` lookup itself errors — the refusal
    /// path proper needs PostgreSQL.
    #[tokio::test]
    async fn test_ensure_xml_id_needs_an_ordinary_table() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1), Id::Db(2)]);
        // the ordinary-table lookup runs before the export machinery
        assert!(recs.ensure_xml_id(false).await.is_err());
        // the registered form too
        assert!(recs.call("__ensure_xml_id", &[], &Object::new()).await.is_err());
    }
}
