//! Port of the template-cache methods of `IrUiView`, first part
//! (`odoo/addons/base/models/ir_ui_view.py`): `_raise_error` (L1138),
//! `_get_cached_template_prefetched_keys` (L1149),
//! `_get_template_minimal_cache_keys` (L1152), `_get_cached_template_info`
//! (L1157), `_get_template_view` (L1197), `_get_template_domain` (L1204),
//! `_get_template_order` (L1208), `_fetch_template_views` (L1212),
//! `_clear_preload_views_cache_if_needed` (L1272) and `_preload_views` (L1277).

use std::collections::HashSet;

use odoo::prelude::*;
use odoo_orm::domains::{CondValue, Domain};
use odoo_orm::prelude::*;

odoo_orm::method! {
    /// `_raise_error(self, error)` (ir_ui_view.py:1138): raise the error a
    /// template lookup produced (`(kind, value)` tuples).
    pub async fn _raise_error(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let error: Value = p.get("error", null)?;
        p.done()?;
        let _ = recs; // Python: self.env._(...) -- the port keeps the English text
        let kind = error.idx(0).map(Value::to_string).unwrap_or_default();
        let value = error.idx(1).cloned().unwrap_or(null);
        match kind.as_str() {
            "missing_template" => {
                Err(OdooError::missing(format!("Template not found: '{value}'")))
            }
            "missing_external" => {
                Err(OdooError::missing(format!("External ID can not be loaded: {value}")))
            }
            "syntax" => {
                // Python raises SyntaxError
                Err(OdooError::internal(value.to_string()))
            }
            _ => Err(OdooError::internal(format!("Unknown template error kind: {kind}"))),
        }
    }
}

odoo_orm::method! {
    /// `_get_cached_template_prefetched_keys(self)` (ir_ui_view.py:1149).
    pub async fn _get_cached_template_prefetched_keys(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Value(v!(["id", "key", "active", "type"])))
    }
}

odoo_orm::method! {
    /// `_get_template_minimal_cache_keys(self)` (ir_ui_view.py:1152): the
    /// minimal cache key of a template lookup (a one-element tuple in Python).
    pub async fn _get_template_minimal_cache_keys(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: bool(self.env.context.get('active_test', True))
        let active_test = recs.env().context().get("active_test").map(Value::is_truthy).unwrap_or(true);
        Ok(Ret::Value(Value::Tuple(vec![Value::from(active_test)])))
    }
}

odoo_orm::method! {
    /// `_get_cached_template_info(self, id_or_xmlid, *, _view=None)`
    /// (ir_ui_view.py:1157): return cached template data for ``id_or_xmlid``.
    ///
    /// ``_view`` may be provided as a shortcut to avoid resolving
    /// ``id_or_xmlid`` again. Passing an empty recordset means the template is
    /// known to be missing and results in `info['error']` being a missing
    /// error. Deviation: the port carries the *id* of the view instead of a
    /// recordset, which cannot travel through the calling convention.
    pub async fn _get_cached_template_info(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let id_or_xmlid: Value = p.get("id_or_xmlid", null)?;
        let view_id: Option<i64> = p.opt("_view")?;
        p.done()?;

        let mut error = v!(false);
        let view = if let Some(view_id) = view_id {
            Some(recs.browse([Id::Db(view_id)]))
        } else if matches!(id_or_xmlid, Value::Int(_)) {
            let candidate = recs.model("ir.ui.view").sudo(true).browse(
                id_or_xmlid.to_i64().map(Id::Db).into_iter().collect::<Vec<_>>(),
            );
            // reading a field of a record that does not exist raises
            // MissingError; the template is then known to be missing
            match candidate.get("key").await {
                Ok(_) => Some(candidate),
                Err(e) if matches!(e, OdooError::MissingError(_)) => None,
                Err(e) => return Err(e),
            }
        } else {
            let preload = recs
                .sudo(true)
                .call("_preload_views", &[Value::from_vec(vec![id_or_xmlid.clone()])], &Object::new())
                .await?;
            let Ret::Value(preload) = preload else {
                return Err(OdooError::internal("_preload_views did not return a value"));
            };
            // the batch is keyed by the string form of the reference (Python
            // keys the dict with the raw int/str)
            let key = id_or_xmlid.to_string();
            match preload.get(&key).and_then(Value::as_object) {
                Some(info) => {
                    let ref_ = info.get("ref").cloned().unwrap_or(null);
                    error = info.get("error").cloned().unwrap_or(null);
                    ref_.to_i64().map(|id| recs.browse([Id::Db(id)]))
                }
                None => {
                    error = v!(["syntax", "Error compiling template"]);
                    None
                }
            }
        };
        let view = view.filter(|view| !view.is_empty());

        let mut info = Object::new();
        for field in ["id", "key", "active", "type"] {
            let value = match &view {
                Some(view) => view.get(field).await?,
                None => null,
            };
            info.insert(field.to_string(), value);
        }
        if view.is_none() && !error.is_truthy() {
            error = v!(["missing_template", id_or_xmlid]);
        }
        info.insert("error".to_string(), error);
        Ok(Ret::Value(Value::Object(info)))
    }
}

odoo_orm::method! {
    /// `_get_template_view(self, id_or_xmlid, raise_if_not_found=True)`
    /// (ir_ui_view.py:1197).
    pub async fn _get_template_view(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let id_or_xmlid: Value = p.get("id_or_xmlid", null)?;
        let raise_if_not_found: bool = p.get("raise_if_not_found", true)?;
        p.done()?;
        let info = recs.call("_get_cached_template_info", &[id_or_xmlid], &Object::new()).await?;
        let Ret::Value(info) = info else {
            return Err(OdooError::internal("_get_cached_template_info did not return a value"));
        };
        let error = info.get("error").cloned().unwrap_or(null);
        if error.is_truthy() && raise_if_not_found {
            recs.call("_raise_error", &[error], &Object::new()).await?;
        }
        let id = info.get("id").cloned().unwrap_or(null);
        let view = recs.model("ir.ui.view").browse(id.to_i64().map(Id::Db).into_iter().collect::<Vec<_>>());
        Ok(view.into())
    }
}

/// `_get_template_domain(xmlids)` (ir_ui_view.py:1204), the free-function form.
pub(crate) fn get_template_domain(xmlids: &[Value]) -> Domain {
    Domain::condition("key", "in", CondValue::from_value(Value::from_vec(xmlids.to_vec())))
}

odoo_orm::method! {
    /// `_get_template_domain(self, xmlids)` (ir_ui_view.py:1204).
    pub async fn _get_template_domain(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let xmlids: Vec<Value> = p.get("xmlids", Vec::new())?;
        p.done()?;
        let domain = get_template_domain(&xmlids);
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }
}

odoo_orm::method! {
    /// `_get_template_order(self)` (ir_ui_view.py:1208).
    pub async fn _get_template_order(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Value(v!("priority, id")))
    }
}

odoo_orm::method! {
    /// `_fetch_template_views(self, ids_or_xmlids)` (ir_ui_view.py:1212):
    /// return the views corresponding to the given ids or XML ids.
    ///
    /// Deviation: Python returns `{id_or_xmlid: view | Exception}`; a
    /// recordset cannot be a `Value`, so the port returns
    /// `{id_or_xmlid: {'id': id-or-null, 'error': error-or-false}}`.
    pub async fn _fetch_template_views(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let refs: Vec<Value> = p.get("ids_or_xmlids", Vec::new())?;
        p.done()?;

        let ir_ui_view = recs
            .model("ir.ui.view")
            .sudo(true)
            .with_context(vals! {"load_all_views": true, "raise_if_not_found": true});

        // Python: partition(lambda v: isinstance(v, int), ids_or_xmlids)
        let (ids, xmlids): (Vec<Value>, Vec<Value>) =
            odoo_tools::misc::partition(|value| matches!(value, Value::Int(_)), refs.clone());
        let ids: Vec<i64> = ids.iter().filter_map(Value::to_i64).collect();

        // search view in ir.ui.view
        let mut view_by_id: std::collections::HashMap<String, Value> = std::collections::HashMap::new();
        let field_names: Vec<&str> = ir_ui_view
            .class()
            .fields
            .values()
            .filter(|f| f.prefetch == Some(true))
            .map(|f| f.name.as_str())
            .collect();
        let views = if !xmlids.is_empty() {
            let domain = Domain::condition("id", "in", CondValue::from_value(Value::from_vec(
                ids.iter().map(|id| Value::from(*id)).collect::<Vec<_>>(),
            )))
            .or_(get_template_domain(&xmlids));
            let domain = Value::from_vec(domain.iter_legacy());
            let order = match recs.call("_get_template_order", &[], &Object::new()).await? {
                Ret::Value(order) => order.to_string(),
                _ => String::new(),
            };
            ir_ui_view
                .search_fetch(&domain, Some(field_names.as_slice()), 0, None, Some(&order))
                .await?
        } else {
            ir_ui_view.browse(ids.iter().copied().map(Id::Db).collect::<Vec<_>>())
        };

        let mut seen_keys: HashSet<String> = HashSet::new();
        for view in views.iter() {
            let key = match view.get("key").await {
                Ok(key) => key,
                // a missing view record cannot serve as a template
                Err(e) if matches!(e, OdooError::MissingError(_)) => continue,
                Err(e) => return Err(e),
            };
            let key_str = key.as_str().unwrap_or_default().to_string();
            if seen_keys.contains(&key_str) {
                // keeps views according to their priority order
                continue;
            }
            let view_id = view_by_key(&view);
            if let Some(Id::Db(id)) = view.ids().first() {
                view_by_id.insert(id.to_string(), v!({"id": *id, "error": null}));
            }
            if key.is_truthy() {
                seen_keys.insert(key_str.clone());
                view_by_id.insert(key_str, v!({"id": view_id, "error": null}));
            }
        }

        // search missing view from xmlid in ir.model.data
        let missing_xmlid_views: Vec<&Value> = xmlids
            .iter()
            .filter(|xmlid| xmlid.as_str().map(|s| s.contains('.')).unwrap_or(false))
            .filter(|xmlid| {
                xmlid.as_str().map(|s| !view_by_id.contains_key(s)).unwrap_or(false)
            })
            .collect();
        if !missing_xmlid_views.is_empty() {
            let mut branches = Vec::new();
            for xmlid in &missing_xmlid_views {
                let xmlid = xmlid.as_str().unwrap_or_default();
                // Python: xmlid.split('.', 1)
                let Some((module, name)) = xmlid.split_once('.') else { continue };
                branches.push(
                    Domain::condition("model", "=", CondValue::from_value(v!("ir.ui.view")))
                        .and_(Domain::condition("module", "=", CondValue::from_value(Value::from(module))))
                        .and_(Domain::condition("name", "=", CondValue::from_value(Value::from(name)))),
                );
            }
            let domain = odoo_orm::domains::Domain::or_all(branches);
            let domain = Value::from_vec(domain.iter_legacy());
            let model_data = recs.model("ir.model.data").sudo(true).call("search", &[domain], &Object::new()).await?;
            let Ret::Records(model_data) = model_data else {
                return Err(OdooError::internal("ir.model.data search did not return records"));
            };
            for data in model_data.iter() {
                let res_id = data.get("res_id").await?;
                let view = ir_ui_view.browse(res_id.to_i64().map(Id::Db).into_iter().collect::<Vec<_>>());
                let view = view.exists().await?;
                if !view.is_empty() {
                    if let Some(Id::Db(id)) = view.ids().first() {
                        view_by_id.insert(id.to_string(), v!({"id": *id, "error": null}));
                    }
                    let module = data.get("module").await?;
                    let name = data.get("name").await?;
                    let xmlid = format!("{module}.{name}");
                    let view_id = match view.ids().first() {
                        Some(Id::Db(id)) => *id,
                        _ => 0,
                    };
                    view_by_id.insert(xmlid, v!({"id": view_id, "error": null}));
                    let key = view.get("key").await?;
                    if key.is_truthy() {
                        view_by_id.insert(
                            key.as_str().unwrap_or_default().to_string(),
                            v!({"id": view_id, "error": null}),
                        );
                    }
                }
            }
        }

        // push information in cache
        for (key, info) in &view_by_id {
            let view_id = info.get("id").and_then(Value::to_i64);
            recs.call(
                "_get_cached_template_info",
                &[Value::from(key.as_str())],
                &vals! {"_view": view_id.map(|id| Value::from(id)).unwrap_or(null)},
            )
            .await?;
        }

        // create data and errors
        for reference in &refs {
            let key = reference.to_string();
            if !view_by_id.contains_key(&key) {
                // push information in cache for missing records
                let info = recs
                    .call(
                        "_get_cached_template_info",
                        &[reference.clone()],
                        &vals! {"_view": null},
                    )
                    .await?;
                let Ret::Value(info) = info else {
                    continue;
                };
                let error = info.get("error").cloned().unwrap_or(null);
                view_by_id.insert(key, v!({"id": null, "error": error}));
            }
        }
        Ok(Ret::Value(Value::from_pairs(
            view_by_id.into_iter().map(|(k, v)| (k, v)),
        )))
    }
}

/// The id of a view recordset as an i64 (0 when it has no database id).
fn view_by_key(view: &Records) -> i64 {
    match view.ids().first() {
        Some(Id::Db(id)) => *id,
        _ => 0,
    }
}

odoo_orm::method! {
    /// `_clear_preload_views_cache_if_needed(self)` (ir_ui_view.py:1272):
    /// invalidate the local cache when the orm cache is cleared.
    pub async fn _clear_preload_views_cache_if_needed(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let _ = recs;
        // Python: self.env.cr.cache.pop('_compile_batch_', None) -- the ported
        // Cursor exposes no `cache` accessor yet
        todo!("TODO(port): ir_ui_view.py:1275 uses Cursor.cache (request-scoped cache dict, no accessor on the ported Cursor yet)");
        #[allow(unreachable_code)]
        {
            Ok(Ret::None)
        }
    }
}

odoo_orm::method! {
    /// `_preload_views(self, refs)` (ir_ui_view.py:1277): pre-resolve the
    /// given ids or XML ids into the request-scoped compile batch.
    pub async fn _preload_views(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let refs: Vec<Value> = p.get("refs", Vec::new())?;
        p.done()?;
        let _ = &refs;
        recs.call("_clear_preload_views_cache_if_needed", &[], &Object::new()).await?;

        // Python: context = {k: self.env.context.get(k)
        //                    for k in self.env['ir.qweb']._get_template_cache_keys()}
        let keys = recs.model("ir.qweb").call("_get_template_cache_keys", &[], &Object::new()).await?;
        let Ret::Value(keys) = keys else {
            return Err(OdooError::internal("_get_template_cache_keys did not return a value"));
        };
        let mut context = Object::new();
        for key in keys.as_slice().unwrap_or_default() {
            if let Some(name) = key.as_str() {
                context.insert(name.to_string(), recs.env().context().get(name).cloned().unwrap_or(null));
            }
        }
        let cache_key = Value::Tuple(context.values().cloned().collect());

        // Python: compile_batch = self.env.cr.cache.setdefault(
        //     '_compile_batch_', {}).setdefault(cache_key, {}) -- the ported
        // Cursor exposes no `cache` accessor yet
        let _ = cache_key;
        todo!("TODO(port): ir_ui_view.py:1289 uses Cursor.cache (request-scoped cache dict, no accessor on the ported Cursor yet)");
        #[allow(unreachable_code)]
        {
            let _ = refs;
            Ok(Ret::Value(Value::Object(Object::new())))
        }
    }
}
