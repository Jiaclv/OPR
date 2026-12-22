//! Port of the compute/inverse methods of `IrUiView`, first part
//! (`odoo/addons/base/models/ir_ui_view.py`): `_compute_arch` (L223),
//! `_inverse_arch` (L261), `_compute_arch_base` (L283), `_inverse_arch_base`
//! (L288), `reset_arch` (L293), `_compute_model_data_id` (L310),
//! `_search_model_data_id` (L319), `_compute_model_id` (L328),
//! `_inverse_compute_model_id` (L332), `_compute_invalid_locators` (L337),
//! `_compute_xml_id` (L411), `_compute_defaults` (L577) and
//! `_compute_warning_info` (L586).

use std::collections::{HashMap, VecDeque};
use std::sync::LazyLock;

use odoo::prelude::*;
use odoo_orm::domains::operators::NEGATIVE_CONDITION_OPERATORS;
use odoo_orm::domains::{CondValue, Domain};
use odoo_orm::prelude::*;
use odoo_tools::xml_utils::tree::{XmlNode, XmlTree};

use super::inherit::{
    apply_inheritance_specs_sync, field_or_null, get_combined_arch_string, locate_node_xml, view_info,
};
use super::validate::{id_value, validate_xml_encoding};

/// The `%(xmlid)s`-style references of an `arch_fs` value
/// (ir_ui_view.py:230): `(?P<prefix>[^%])%\((?P<xmlid>.*?)\)[ds]`.
static EXTERNAL_ID_RE: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"(?<prefix>[^%])%\((?<xmlid>.*?)\)[ds]").unwrap());

/// The `resolve_external_ids` closure of `_compute_arch` (ir_ui_view.py:224):
/// replace `%(xml_id)s` / `%(xml_id)d` references by the matching res_id.
async fn resolve_external_ids(recs: &Records, arch_fs: &str, view_xml_id: &str) -> OdooResult<String> {
    let mut result = String::with_capacity(arch_fs.len());
    let mut last = 0;
    for caps in EXTERNAL_ID_RE.captures_iter(arch_fs) {
        let whole = caps.get(0).expect("group 0");
        result.push_str(&arch_fs[last..whole.start()]);
        let mut xmlid = caps["xmlid"].to_string();
        if !xmlid.contains('.') {
            let module = view_xml_id.split('.').next().unwrap_or_default();
            xmlid = format!("{module}.{xmlid}");
        }
        let res_id = recs
            .model("ir.model.data")
            .call("_xmlid_to_res_id", &[Value::from(xmlid.as_str())], &Object::new())
            .await?;
        let res_id = match res_id {
            Ret::Value(value) => value
                .to_i64()
                .map(|id| id.to_string())
                .unwrap_or_else(|| value.to_string()),
            _ => String::new(),
        };
        result.push_str(&caps["prefix"]);
        result.push_str(&res_id);
        last = whole.end();
    }
    result.push_str(&arch_fs[last..]);
    Ok(result)
}

odoo_orm::method! {
    /// `_compute_arch(self)` (ir_ui_view.py:223): the value of `arch` -- the
    /// file arch when dev-xml mode reads it, else the translated `arch_db`.
    pub async fn _compute_arch(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;

        let lang = recs.env().lang().await?.unwrap_or_else(|| "en_US".to_string());
        for view in recs.iter() {
            let mut arch_fs: Option<String> = None;
            let read_file = recs
                .env()
                .context()
                .get("read_arch_from_file")
                .map(Value::is_truthy)
                .unwrap_or(false)
                || (odoo::config::config().dev_mode.iter().any(|mode| mode == "xml")
                    && !view.get("arch_updated").await?.is_truthy());
            let arch_fs_field = field_or_null(&view, "arch_fs").await;
            let xml_id = field_or_null(&view, "xml_id").await;
            let key = field_or_null(&view, "key").await;
            if read_file && arch_fs_field.is_truthy() && (xml_id.is_truthy() || key.is_truthy()) {
                let xml_id = if xml_id.is_truthy() { xml_id.to_string() } else { key.to_string() };
                // reading the file will raise an OSError if it is unreadable
                let path = odoo_tools::misc::file_path(arch_fs_field.as_str().unwrap_or_default(), &[], &[], false);
                match path.and_then(|path| {
                    super::module_level::get_view_arch_from_file(&path.to_string_lossy(), &xml_id)
                }) {
                    Ok(Some(file_arch)) => arch_fs = Some(file_arch),
                    Ok(None) => {}
                    Err(_) => {
                        // Python: _logger.warning("View %s: Full path [%s]
                        // cannot be found.", xml_id, view.arch_fs)
                        odoo::logging::Logger::new("odoo.addons.base.models.ir_ui_view").warning(
                            format!("View {}: Full path [{}] cannot be found.", xml_id, arch_fs_field),
                        );
                        // Python sets arch_fs = False
                    }
                }

                // replace %(xml_id)s, %(xml_id)d, %%(xml_id)s, %%(xml_id)d by the res_id
                if let Some(arch_fs_text) = arch_fs.as_mut() {
                    *arch_fs_text =
                        resolve_external_ids(recs, arch_fs_text, &xml_id).await?.replace("%%", "%");
                    // Python: translation_dictionary =
                    // StoredTranslations._get_translation_dictionary(field_arch_db,
                    // view.with_env(env_en).arch_db, {lang: view.with_env(env_lang).arch_db})
                    // then field_arch_db.translate(...) -- the translation
                    // machinery (tools/translate.py) lives in the modules crate.
                    //
                    // The with_context-derived environments of the Python code
                    // (env_en, env_lang) only feed that step.
                    todo!("TODO(port): ir_ui_view.py:252 uses StoredTranslations._get_translation_dictionary and Field.translate (unit modules-translate)");
                }
            }
            let arch_db = view.get("arch_db").await?;
            // Python: view.arch = arch_fs or view.arch_db
            view.set("arch", arch_fs.map(Value::from).unwrap_or(arch_db)).await?;
        }
        let _ = lang; // used by the translation step (see the todo above)
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_inverse_arch(self)` (ir_ui_view.py:261): write the `arch` value back
    /// to `arch_db` (and `arch_fs` when installing from a data file).
    pub async fn _inverse_arch(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for view in recs.iter() {
            let arch = view.get("arch").await?;
            if let Value::Str(_) = arch {
                validate_xml_encoding(&arch.to_string())?;
            }
            // (Python mutates this dict with `arch_fs` / `arch_updated` in the
            // install_filename branch -- a todo! below for now)
            let data = vals! {"arch_db": arch.clone()};
            if recs.env().context().contains_key("install_filename") {
                // we store the relative path to the resource instead of the
                // absolute path, if found (it will be missing e.g. when
                // importing data-only modules using base_import_module)
                //
                // Python: path_info = get_resource_from_path(
                //     self.env.context['install_filename']); if path_info:
                //     data['arch_fs'] = '/'.join(path_info[0:2]);
                //     data['arch_updated'] = False
                todo!("TODO(port): ir_ui_view.py:268 uses odoo.modules.module.get_resource_from_path (unit modules-loading)");
            }
            view.write(data).await?;
            // the xml_translate will clean the arch_db when write (e.g.
            // ('<div>') -> ('<div></div>')); view.arch should be reassigned here
            let arch_db = view.get("arch_db").await?;
            view.set("arch", arch_db).await?;
        }
        // the field 'arch' depends on the context and has been implicitly
        // modified in all languages; the invalidation below ensures that the
        // field does not keep an old value in another environment
        recs.invalidate_recordset(Some(&["arch"]), true).await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_arch_base(self)` (ir_ui_view.py:283): 'arch_base' is the same
    /// as 'arch' without translation.
    pub async fn _compute_arch_base(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let without_lang = recs.with_context(vals! {"lang": null});
        for (view, view_wo_lang) in recs.iter().zip(without_lang.iter()) {
            let arch = view_wo_lang.get("arch").await?;
            view.set("arch_base", arch).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_inverse_arch_base(self)` (ir_ui_view.py:288): write `arch_base` back
    /// into the untranslated `arch`.
    pub async fn _inverse_arch_base(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let without_lang = recs.with_context(vals! {"lang": null});
        for (view, view_wo_lang) in recs.iter().zip(without_lang.iter()) {
            let arch_base = view.get("arch_base").await?;
            if let Value::Str(_) = arch_base {
                super::validate::validate_xml_encoding(&arch_base.to_string())?;
            }
            view_wo_lang.set("arch", arch_base).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `reset_arch(self, mode='soft')` (ir_ui_view.py:293): reset the view
    /// arch to its previous arch (soft) or its XML file arch if exists (hard).
    pub async fn reset_arch(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mode: String = p.get("mode", "soft".to_string())?;
        p.done()?;
        for view in recs.iter() {
            let mut arch = null;
            let mut write_dict = vals! {};
            if mode == "soft" {
                arch = view.get("arch_prev").await?;
                write_dict = vals! {"arch_db": arch.clone()};
            } else if mode == "hard" && view.get("arch_fs").await?.is_truthy() {
                let view_no_lang = view.with_context(vals! {"read_arch_from_file": true, "lang": null});
                arch = view_no_lang.get("arch").await?;
                write_dict = vals! {"arch_db": arch.clone(), "arch_prev": null, "arch_updated": null};
            }
            if arch.is_truthy() {
                // Don't save current arch in previous since we reset, this
                // arch is probably broken
                view.with_context(vals! {"no_save_prev": true, "lang": null})
                    .write(write_dict)
                    .await?;
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_model_data_id(self)` (ir_ui_view.py:310): the first
    /// `ir.model.data` record corresponding to each view of ``self``.
    pub async fn _compute_model_data_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for view in recs.iter() {
            view.set("model_data_id", null).await?;
        }
        let ids = Value::Tuple(recs.ids().iter().map(id_value).collect());
        let domain = v!([v!(["model", "=", "ir.ui.view"]), v!(["res_id", "in", ids])]);
        let data = recs
            .model("ir.model.data")
            .sudo(true)
            .call(
                "search_read",
                &[domain, v!(["res_id"])],
                &vals! {"order": "id desc"},
            )
            .await?;
        let Ret::Value(data) = data else {
            return Err(OdooError::internal("search_read did not return a value"));
        };
        for row in data.as_slice().unwrap_or_default() {
            let res_id = row.get("res_id").and_then(Value::to_i64).unwrap_or_default();
            let id = row.get("id").cloned().unwrap_or(null);
            let view = recs.browse([Id::Db(res_id)]);
            view.set("model_data_id", id).await?;
        }
        Ok(Ret::None)
    }
}

/// `_search_model_data_id(operator, value)` (ir_ui_view.py:319), the
/// free-function form returning the `Domain`. The Python method returns a
/// domain list whose leaf value is a Query subselect (an SQL object); such a
/// value cannot travel through the `Value`-based calling convention, so the
/// registered form is a `todo!()` wrapper.
pub async fn search_model_data_id_domain(recs: &Records, operator: &str, value: &Value) -> OdooResult<Domain> {
    // Python returns NotImplemented for the negative operators, leaving the
    // decision to the search machinery of the ORM; the port reports it.
    if NEGATIVE_CONDITION_OPERATORS.contains_key(operator) {
        return Err(OdooError::internal(format!(
            "_search_model_data_id does not support the {operator:?} operator (Python returns NotImplemented)"
        )));
    }
    let name = if matches!(value, Value::Str(_)) { "name" } else { "id" };
    let domain = Domain::condition("model", "=", CondValue::from_value(v!("ir.ui.view")))
        .and_(Domain::condition(name, operator, CondValue::from_value(value.clone())));
    let query = recs
        .model("ir.model.data")
        .sudo(true)
        ._search(&domain, 0, None, None, true, false)
        .await?;
    let subselect = query.subselect(&[query.table().get("res_id")?])?;
    Ok(Domain::condition("id", "in", CondValue::from(subselect)))
}

odoo_orm::method! {
    /// `_search_model_data_id(self, operator, value)` (ir_ui_view.py:319):
    /// the returned domain carries a Query subselect; the query travels as a
    /// token (`Query::to_token`), which `Domain::new_internal` recognizes as
    /// the leaf value of the `('id', 'in', token)` condition.
    pub async fn _search_model_data_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let value: Value = p.get("value", null)?;
        p.done()?;
        // Python returns NotImplemented for the negative operators, leaving the
        // decision to the search machinery of the ORM; the port reports it.
        if NEGATIVE_CONDITION_OPERATORS.contains_key(operator.as_str()) {
            return Err(OdooError::internal(format!(
                "_search_model_data_id does not support the {operator:?} operator (Python returns NotImplemented)"
            )));
        }
        let name = if matches!(value, Value::Str(_)) { "name" } else { "id" };
        let domain = Domain::condition("model", "=", CondValue::from_value(v!("ir.ui.view")))
            .and_(Domain::condition(name, operator, CondValue::from_value(value)));
        let query = recs
            .model("ir.model.data")
            .sudo(true)
            ._search(&domain, 0, None, None, true, false)
            .await?;
        // Python: return [('id', 'in', query)] — the query travels as a token
        let triple = Value::from_vec([v!("id"), v!("in"), query.to_token()]);
        Ok(Ret::Value(Value::from_vec([triple])))
    }
}

/// A `Ret` holding a recordset (or an id value) as a many2one cache value.
fn ret_to_id(ret: Ret) -> Value {
    match ret {
        Ret::Records(records) => records.ids().first().map(id_value).unwrap_or(null),
        Ret::Value(value) => value,
        Ret::None => null,
    }
}

odoo_orm::method! {
    /// `_compute_model_id(self)` (ir_ui_view.py:328): the `ir.model` record
    /// of the view's model.
    pub async fn _compute_model_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for record in recs.iter() {
            let model = record.get("model").await?;
            let ir_model = recs
                .model("ir.model")
                .call("_get", &[model], &Object::new())
                .await?;
            record.set("model_id", ret_to_id(ir_model)).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_inverse_compute_model_id(self)` (ir_ui_view.py:332): write the
    /// model name of `model_id` back into `model`.
    pub async fn _inverse_compute_model_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for record in recs.iter() {
            let model_id = record.recs("model_id").await?;
            let model = if model_id.is_empty() {
                null
            } else {
                model_id.get("model").await?
            };
            record.set("model", model).await?;
        }
        Ok(Ret::None)
    }
}

/// The `assess_locator` closure of `_compute_invalid_locators`
/// (ir_ui_view.py:338): a spec is an invalid locator when it cannot be
/// located in the source arch. Python reports `spec.sourceline`; the ported
/// XML trees carry no source positions, so the field stays `null`.
fn assess_locator<'d>(source: &XmlNode<'d>, spec: &XmlNode<'d>) -> Option<Value> {
    // suppress(ValidationError) -- syntax errors; a `None` from locate_node
    // means: invalid expression -- ok syntax, but cannot be anchored to the
    // parent view.
    let located = locate_node_xml(source, spec).ok().flatten();
    if located.is_none() {
        let mut attrib = Object::new();
        for (name, value) in spec.attrib() {
            attrib.insert(name, Value::from(value));
        }
        let tag = spec.tag().unwrap_or_default();
        return Some(v!({"tag": tag, "attrib": attrib, "sourceline": null}));
    }
    None
}

odoo_orm::method! {
    /// `_compute_invalid_locators(self)` (ir_ui_view.py:337): the inheritance
    /// specs of the view that cannot be located in its parent arch.
    pub async fn _compute_invalid_locators(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for view in recs.iter() {
            view.set("invalid_locators", v!([])).await?;
        }
        for view in recs.iter() {
            let inherit_id = view.get("inherit_id").await?;
            let arch = view.get("arch").await?;
            if !inherit_id.is_truthy() || !arch.is_truthy() {
                continue;
            }
            // When an arch above the current one is invalid, we don't want to
            // raise; instead, we want to continue using the form view. This
            // can happen when an invalid xpath has been forcibly written
            // without checking, via SQL or during the upgrade process.
            let tree_cut_off = match view.ids().first() {
                Some(Id::Db(id)) => Value::from(*id),
                _ => null,
            };
            let source = match get_combined_arch_string(
                &view.with_context(vals! {"ir_ui_view_tree_cut_off_view": tree_cut_off}),
            )
            .await
            {
                Ok(source) => source,
                Err(_) => {
                    // Flagging the field as not empty and with custom
                    // information. We don't do anything with the object, but
                    // the information may give some clues for debugging. For
                    // display purposes in Form view, the field needs not be
                    // falsy.
                    view.set(
                        "invalid_locators",
                        Value::from_vec(vec![v!({"broken_hierarchy": true})]),
                    )
                    .await?;
                    continue;
                }
            };

            let info = view_info(&view).await;
            let invalid_locators = match invalid_locators_core(&view, &info, &source, &arch.to_string()) {
                Ok(locators) => locators,
                Err(_) => continue, // a broken arch cannot be assessed
            };
            view.set("invalid_locators", Value::from_vec(invalid_locators)).await?;
        }
        Ok(Ret::None)
    }
}

/// The synchronous core of `_compute_invalid_locators` (ir_ui_view.py:371-409):
/// walk the spec nodes of the inheriting arch against the combined source.
fn invalid_locators_core(
    view: &Records,
    info: &super::inherit::ViewInfo,
    source: &str,
    arch: &str,
) -> OdooResult<Vec<Value>> {
    let mut invalid_locators: Vec<Value> = Vec::new();
    let source_tree = XmlTree::parse_str(source)?;
    let source_root = source_tree
        .root_element()
        .ok_or_else(|| OdooError::internal("empty combined arch in _compute_invalid_locators"))?;
    let specs_tree = XmlTree::parse_str(arch)?;
    let Some(specs_root) = specs_tree.root_element() else {
        return Ok(invalid_locators);
    };
    let mut specs: VecDeque<XmlNode<'_>> = VecDeque::from([specs_root]);
    while let Some(spec) = specs.pop_front() {
        if spec.is_comment() {
            continue;
        }
        if spec.tag().as_deref() == Some("data") {
            specs.extend(spec.element_children());
            continue;
        }

        if let Some(invalid) = assess_locator(&source_root, &spec) {
            invalid_locators.push(invalid);
        } else {
            let position = spec.get("position").map(str::to_string);
            let mode = spec.get("mode").map(str::to_string);
            for sub_spec in spec.element_children() {
                let sub_position = sub_spec.get("position").map(str::to_string);
                if sub_position.as_deref() == Some("move")
                    && !(position.as_deref() == Some("replace") && mode.as_deref() == Some("inner"))
                {
                    if let Some(invalid) = assess_locator(&source_root, &sub_spec) {
                        invalid_locators.push(invalid);
                    }
                } else if sub_position.is_some() {
                    let mut attrib = Object::new();
                    for (name, value) in sub_spec.attrib() {
                        attrib.insert(name, Value::from(value));
                    }
                    let tag = sub_spec.tag().unwrap_or_default();
                    invalid_locators.push(v!({"tag": tag, "attrib": attrib, "sourceline": null}));
                }
            }

            // Since subsequent xpaths may be dependent on previous xpaths, we
            // apply the spec. ValueError is raised for: invalid mode
            // attribute, invalid attributes attribute, invalid position,
            // <attribute> with 'add' or 'remove' containing text, invalid
            // separator for python expressions in attributes -- none of them is
            // this function's business.
            if apply_inheritance_specs_sync(view, info, &source_root, &spec, None).is_err() {
                // pass -- only interested in locating invalid locators
            }
        }
    }
    Ok(invalid_locators)
}

odoo_orm::method! {
    /// `_compute_xml_id(self)` (ir_ui_view.py:411): the first external id of
    /// each view.
    pub async fn _compute_xml_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let mut xml_ids: HashMap<i64, Vec<String>> = HashMap::new();
        let ids = Value::Tuple(recs.ids().iter().map(id_value).collect());
        let domain = v!([v!(["model", "=", "ir.ui.view"]), v!(["res_id", "in", ids])]);
        let data = recs
            .model("ir.model.data")
            .sudo(true)
            .call(
                "search_read",
                &[domain, v!(["module", "name", "res_id"])],
                &Object::new(),
            )
            .await?;
        let Ret::Value(data) = data else {
            return Err(OdooError::internal("search_read did not return a value"));
        };
        for row in data.as_slice().unwrap_or_default() {
            let res_id = row.get("res_id").and_then(Value::to_i64).unwrap_or_default();
            let module = row.get("module").cloned().unwrap_or(null);
            let name = row.get("name").cloned().unwrap_or(null);
            xml_ids.entry(res_id).or_default().push(format!("{module}.{name}"));
        }
        for view in recs.iter() {
            let id = match view.ids().first() {
                Some(Id::Db(id)) => *id,
                _ => continue,
            };
            let xml_id = xml_ids.get(&id).and_then(|ids| ids.first()).cloned().unwrap_or_default();
            view.set("xml_id", xml_id).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_defaults(self, values)` (ir_ui_view.py:577): the mode
    /// defaults of a create/write values dict. Python mutates and returns the
    /// dict; the port returns the updated copy.
    pub async fn _compute_defaults(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let values: Object = p.get("values", Object::new())?;
        p.done()?;
        let mut values = values;
        if values.contains_key("inherit_id") {
            // Do not automatically change the mode if the view already has an
            // inherit_id, and the user change it to another.
            let inherit_id = values.get("inherit_id").cloned().unwrap_or(null);
            let all_views_without_inherit = {
                let mut all = true;
                for view in recs.iter() {
                    if view.get("inherit_id").await?.is_truthy() {
                        all = false;
                        break;
                    }
                }
                all
            };
            if !inherit_id.is_truthy() || all_views_without_inherit {
                let default_mode = if inherit_id.is_truthy() { "extension" } else { "primary" };
                values.entry("mode".to_string()).or_insert_with(|| Value::from(default_mode));
            }
        }
        Ok(Ret::Value(Value::Object(values)))
    }
}

odoo_orm::method! {
    /// `_compute_warning_info(self)` (ir_ui_view.py:586): the rendering error
    /// of the view, if any, as a string.
    pub async fn _compute_warning_info(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for view in recs.iter() {
            view.set("warning_info", v!("")).await?;
            let outcome = compute_warning(&view).await;
            if let Err(e) = outcome {
                view.set("warning_info", Value::from(e.to_string())).await?;
            }
        }
        Ok(Ret::None)
    }
}

/// The body of the `try` block of `_compute_warning_info`: validate the
/// inheritance, combine the archs, then postprocess (unless qweb).
///
/// The postprocessing half is `ir_ui_view_2::postprocess::_postprocess_view`
/// (wired, taking the combined arch tree); a registered method cannot hold the
/// non-Send `XmlNode` across its awaits (the `method!` contract returns
/// `+ Send` futures -- the same gap every "receives an lxml element" wrapper
/// documents), so the postprocess call stays on the free-function side until
/// odoo-orm exposes a public `block_on` bridge like its private
/// `registry.rs::block_on_registry`.
async fn compute_warning(view: &Records) -> OdooResult<()> {
    let info = view_info(view).await;
    if view.get("inherit_id").await?.is_truthy() {
        let arch = view.get("arch").await?;
        let view_arch = XmlTree::parse_str(&arch.to_string())?;
        super::validate::valid_inheritance(&info, &view_arch)?;
    }
    let combined_arch =
        crate::models::ir_ui_view::inherit::get_combined_arch_string(view).await?;
    if view.get("type").await? != v!("qweb") {
        // Python: view._postprocess_view(combined_arch, view.model,
        // is_compute_warning_info=True) -- `_postprocess_view` is defined at
        // line 1460 and is fully wired (with the NameManager). The walk holds
        // the non-Send `XmlNode` across awaits and this registered method must
        // return a `+ Send` future (the lxml-boundary gap; a public odoo-orm
        // block_on bridge is the missing piece), so the group-inconsistency
        // warnings are not collected from here yet -- see the unit status.
        let _ = combined_arch;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_external_id_re_matches_the_python_pattern() {
        // (?P<prefix>[^%])%\((?P<xmlid>.*?)\)[ds] -- the prefix is the single
        // character right before `%(`
        let caps = EXTERNAL_ID_RE.captures("x %(base.some)d y").expect("matches");
        assert_eq!(&caps["prefix"], " ");
        assert_eq!(&caps["xmlid"], "base.some");
        // the trailing letter must be d or s
        assert!(EXTERNAL_ID_RE.captures("x %(base.some)f y").is_none());
        // a %%-escaped reference is not matched (the prefix cannot be %)
        assert!(EXTERNAL_ID_RE.captures("x %%(base.some)s").is_none());
    }
}
