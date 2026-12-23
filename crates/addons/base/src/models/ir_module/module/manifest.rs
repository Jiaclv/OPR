//! Port of `odoo/addons/base/models/ir_module.py` -- the manifest bookkeeping methods of
//! `IrModuleModule` (`update_list`, the `_update_*` family, the
//! translations loaders and the name/id lookups)
//! (unit base-ir-module, submodule of [`super`]).

use super::*;

// ---------------------------------------------------------------------------
// Manifest bookkeeping (ir_module.py:772-1041).
// ---------------------------------------------------------------------------

/// The manifest data of an [`odoo_modules::module::AddonManifest`] as the
/// mapping `get_values_from_terp_values` reads (Python: the `Manifest`
/// mapping itself; the derived keys go through the properties).
fn manifest_terp_object(addon: &odoo_modules::module::AddonManifest) -> Object {
    [
        "description", "name", "author", "maintainer", "contributors", "website", "license",
        "sequence", "application", "auto_install", "icon", "summary", "url", "live_test_url",
        "iap_paid_service",
    ]
    .iter()
    .filter_map(|key| addon.get(key).ok().map(|value| (key.to_string(), value)))
    .collect()
}

odoo_orm::method! {
    /// `get_values_from_terp(terp)` (ir_module.py:772, `@staticmethod`): the
    /// body lives in [`get_values_from_terp_values`].
    pub(super) async fn get_values_from_terp(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let terp: Object = p.get("terp", Object::new())?;
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(Value::Object(get_values_from_terp_values(&terp))))
    }
}

odoo_orm::method! {
    /// `create(self, vals_list)` (ir_module.py:792, `@api.model_create_multi`):
    /// also record the module in `ir.model.data` (`module_<name>`).
    pub(super) async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _vals_list: Vec<Value> = p.get("vals_list", Vec::new())?;
        p.done()?;
        let modules = cx.call_super(recs, args, kwargs).await?;
        let Ret::Records(modules) = modules else {
            return Err(OdooError::internal("super().create() did not return a recordset"));
        };
        let mut module_metadata_list = Vec::new();
        for module in modules.iter() {
            let name = module.get("name").await?.to_string();
            module_metadata_list.push(vals! {
                "name": format!("module_{name}"),
                "model": "ir.module.module",
                "module": "base",
                "res_id": module.id()?.to_value(),
                "noupdate": true,
            });
        }
        recs.model("ir.model.data").create(module_metadata_list).await?;
        Ok(Ret::Records(modules))
    }
}

odoo_orm::method! {
    /// `update_list(self)` (ir_module.py:807, `@api.model`): update the list
    /// of available packages. Returns `[updated, added]`.
    pub(super) async fn update_list(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let mut res = [0i64, 0i64]; // [update, add]

        let default_version = odoo_orm::addon::adapt_version("1.0")?;
        let known_mods = recs
            .with_context(vals! {
                "lang": Value::Bool(false),
                "module_memo_category": Value::object(),
                "module_memo_country": Value::object(),
            })
            .search(&v!([]), 0, None, None)
            .await?;
        let mut known_mods_names: HashMap<String, Records> = HashMap::new();
        for module in known_mods.iter() {
            let name = module.get("name").await?.to_string();
            known_mods_names.insert(name, module);
        }

        // iterate through detected modules and update/create them in db
        // Python: `for manifest in modules.Manifest.all_addon_manifests():` --
        // the manifests live in the odoo-modules crate; the loop below keeps
        // the exact body (an empty list makes it a no-op until the unit
        // lands... the todo makes the gap explicit instead).
        let manifests = all_addon_manifests()?;
        for manifest in &manifests {
            let manifest_name = manifest.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
            let existing = known_mods_names.get(&manifest_name).cloned();
            // terp = self.get_module_info(manifest) -- a manifest mapping
            // travels through unchanged (the isinstance branch)
            let terp = manifest.clone();
            let values = get_values_from_terp_values(&terp);
            let installable = terp.get("installable").map(Value::is_truthy).unwrap_or(true);

            let module: Records = match existing {
                Some(module) => {
                    let mut updated_values = Object::new();
                    for (key, value) in &values {
                        let old = module.get(key).await?;
                        if (old.is_truthy() || value.is_truthy()) && !value.py_eq(&old) {
                            updated_values.insert(key.clone(), value.clone());
                        }
                    }
                    if installable && module.get("state").await?.to_string() == "uninstallable" {
                        updated_values.insert("state".to_string(), v!("uninstalled"));
                    }
                    let latest_version = module.get("latest_version").await?;
                    let current_version = if latest_version.is_truthy() {
                        latest_version.to_string()
                    } else {
                        default_version.clone()
                    };
                    let terp_version = terp
                        .get("version")
                        .and_then(Value::as_str)
                        .map(str::to_string)
                        .unwrap_or_else(|| default_version.clone());
                    if odoo_tools::parse_version(&terp_version) > odoo_tools::parse_version(&current_version) {
                        res[0] += 1;
                    }
                    if !updated_values.is_empty() {
                        module.write(updated_values).await?;
                    }
                    module
                }
                None => {
                    if manifest.is_empty() || terp.is_empty() {
                        continue;
                    }
                    let state = if installable { "uninstalled" } else { "uninstallable" };
                    let mut vals = Object::new();
                    vals.insert("name".to_string(), Value::from(manifest_name.as_str()));
                    vals.insert("state".to_string(), Value::from(state));
                    for (key, value) in &values {
                        vals.insert(key.clone(), value.clone());
                    }
                    let module = recs.create(vec![vals]).await?;
                    res[1] += 1;
                    module
                }
            };
            module.call("_update_from_terp", &[Value::Object(terp.clone())], &Object::new()).await?;
        }

        Ok(Ret::Value(v!([res[0], res[1]])))
    }
}

odoo_orm::method! {
    /// `_update_from_terp(self, terp)` (ir_module.py:843).
    pub(super) async fn _update_from_terp(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let terp: Object = p.get("terp", Object::new())?;
        p.done()?;
        let depends = terp.get("depends").cloned().unwrap_or(Value::Array(Vec::new()));
        // Python: terp.get('auto_install') -- None when absent; the port
        // normalizes falsy values to an empty requirement list (a boolean
        // `auto_install` would TypeError in the Python set()).
        let auto_install = terp.get("auto_install").cloned().unwrap_or(Value::Bool(false));
        recs
            .call("_update_dependencies", &[depends, auto_install], &Object::new())
            .await?;
        let countries = terp.get("countries").cloned().unwrap_or(Value::Array(Vec::new()));
        recs.call("_update_countries", &[countries], &Object::new()).await?;
        let excludes = terp.get("excludes").cloned().unwrap_or(Value::Array(Vec::new()));
        recs.call("_update_exclusions", &[excludes], &Object::new()).await?;
        let category = terp.get("category").cloned().unwrap_or(v!("Uncategorized"));
        recs.call("_update_category", &[category], &Object::new()).await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_update_dependencies(self, depends=None,
    /// auto_install_requirements=())` (ir_module.py:849).
    pub(super) async fn _update_dependencies(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let depends: Vec<String> = p.opt("depends")?.unwrap_or_default();
        let auto_install_requirements: Vec<String> = p.opt("auto_install_requirements")?.unwrap_or_default();
        p.done()?;
        recs.ensure_one()?;
        let auto_set: HashSet<&str> = auto_install_requirements.iter().map(String::as_str).collect();
        let deps = recs.recs("dependencies_id").await?;
        let mut existing: HashSet<String> = HashSet::new();
        for dep in deps.iter() {
            existing.insert(dep.get("name").await?.to_string());
        }
        let needed: HashSet<&str> = depends.iter().map(String::as_str).collect();
        let mut to_delete: Vec<Id> = Vec::new();
        for dep in deps.iter() {
            let name = dep.get("name").await?.to_string();
            if !needed.contains(name.as_str()) {
                to_delete.push(dep.id()?);
            } else {
                dep.set("auto_install_required", Value::from(auto_set.contains(name.as_str()))).await?;
            }
        }
        let to_create: Vec<String> = needed
            .iter()
            .filter(|name| !existing.contains(**name))
            .map(|name| (*name).to_string())
            .collect();
        if !to_create.is_empty() {
            let rec_id = recs.id()?.to_value();
            let vals_list = to_create
                .iter()
                .map(|name| {
                    vals! {
                        "module_id": rec_id.clone(),
                        "name": name.as_str(),
                        "auto_install_required": auto_set.contains(name.as_str()),
                    }
                })
                .collect();
            deps.create(vals_list).await?;
        }
        if !to_delete.is_empty() {
            deps.browse(to_delete).unlink().await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_update_countries(self, countries=())` (ir_module.py:866).
    pub(super) async fn _update_countries(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let countries: Vec<String> = p.opt("countries")?.unwrap_or_default();
        p.done()?;
        recs.ensure_one()?;
        // self.country_ids -- put countries in cache (otherwise they are read
        // one by one when writing)
        let _ = recs.recs("country_ids").await?;
        let country_recs = match recs.env().context().get("module_memo_country").cloned() {
            Some(cache) => {
                // Python mutates the memo dict in place so every module of an
                // update_list run shares it; the port's contexts are cloned
                // per environment, so the memo is populated per call (a
                // performance-only difference, see the status file).
                let mut cache = cache.as_object().cloned().unwrap_or_default();
                if cache.is_empty() {
                    let all = recs.model("res.country").search(&v!([]), 0, None, None).await?;
                    for country in all.iter() {
                        let code = country.get("code").await?.to_string();
                        cache.insert(code, country.id()?.to_value());
                    }
                }
                let mut ids = Vec::new();
                for country in &countries {
                    if let Some(id) = cache.get(&country.to_uppercase()).and_then(Value::as_i64) {
                        ids.push(Id::Db(id));
                    }
                }
                recs.model("res.country").browse(ids)
            }
            None => {
                let codes = Value::from_vec(countries.iter().map(|c| Value::from(c.to_uppercase())).collect::<Vec<_>>());
                recs.model("res.country").search(&v!([v!(["code", "in", codes])]), 0, None, None).await?
            }
        };
        let ids = Value::from_vec(country_recs.ids().iter().map(Id::to_value).collect::<Vec<_>>());
        recs.set("country_ids", ids).await?;
        recs.model("res.company").invalidate_model(Some(&["uninstalled_l10n_module_ids"]), true).await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_update_exclusions(self, excludes=None)` (ir_module.py:878).
    pub(super) async fn _update_exclusions(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let excludes: Vec<String> = p.opt("excludes")?.unwrap_or_default();
        p.done()?;
        recs.ensure_one()?;
        let exclusions = recs.recs("exclusion_ids").await?;
        let mut existing: HashSet<String> = HashSet::new();
        for exclusion in exclusions.iter() {
            existing.insert(exclusion.get("name").await?.to_string());
        }
        let needed: HashSet<&str> = excludes.iter().map(String::as_str).collect();
        let to_create: Vec<String> = needed
            .iter()
            .filter(|name| !existing.contains(**name))
            .map(|name| (*name).to_string())
            .collect();
        if !to_create.is_empty() {
            let rec_id = recs.id()?.to_value();
            let vals_list = to_create
                .iter()
                .map(|name| vals! {"module_id": rec_id.clone(), "name": name.as_str()})
                .collect();
            exclusions.create(vals_list).await?;
        }
        let stale = exclusions
            .filtered(|exclusion| {
                let needed: HashSet<String> = needed.iter().map(|name| (*name).to_string()).collect();
                Box::pin(async move {
                    let name = exclusion.get("name").await?.to_string();
                    Ok(!needed.contains(&name))
                })
            })
            .await?;
        if !stale.is_empty() {
            stale.unlink().await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_update_category(self, category='Uncategorized')` (ir_module.py:887).
    pub(super) async fn _update_category(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let category: String = p.get("category", "Uncategorized".to_string())?;
        p.done()?;
        recs.ensure_one()?;
        let mut current_category = recs.recs("category_id").await?;
        let mut seen: HashSet<i64> = HashSet::new();
        let mut current_category_path: Vec<String> = Vec::new();
        while !current_category.is_empty() {
            let name = current_category.get("name").await?.to_string();
            current_category_path.insert(0, name);
            if let Some(id) = current_category.id()?.as_i64() {
                seen.insert(id);
            }
            let parent = current_category.recs("parent_id").await?;
            if let Some(parent_id) = parent.id().ok().and_then(|id| id.as_i64()) {
                if seen.contains(&parent_id) {
                    current_category.set("parent_id", Value::Bool(false)).await?;
                    log::warn!(
                        target: LOGGER,
                        "category {} ancestry loop has been detected and fixed",
                        current_category,
                    );
                }
            }
            current_category = current_category.recs("parent_id").await?;
        }

        let categs: Vec<&str> = category.split('/').collect();
        let same = categs.len() == current_category_path.len()
            && categs.iter().zip(&current_category_path).all(|(a, b)| a == b);
        if !same {
            // Python: cat_id = modules.db.create_categories(self.env.cr,
            // categs, self.env.context.get('module_memo_category'))
            let cat_id = create_categories(&categs, recs.env().context().get("module_memo_category"))?;
            recs.write(vals! {"category_id": cat_id}).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_update_translations(self, filter_lang=None, overwrite=False)`
    /// (ir_module.py:905).
    pub(super) async fn _update_translations(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let filter_lang: Option<Value> = p.opt("filter_lang")?;
        let overwrite: bool = p.get("overwrite", false)?;
        p.done()?;
        let filter_lang: Vec<String> = match filter_lang {
            Some(langs) if langs.is_truthy() => match langs.as_array() {
                Some(items) => items.iter().map(Value::to_string).collect(),
                None => vec![langs.to_string()],
            },
            _ => {
                // langs = self.env['res.lang'].get_installed()
                let langs = recs.model("res.lang").call("get_installed", &[], &Object::new()).await?;
                let langs = langs.into_value()?;
                langs
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|entry| entry.idx(0).map(Value::to_string))
                    .collect()
            }
        };

        let update_mods = recs
            .filtered(|module| {
                Box::pin(async move {
                    let state = module.get("state").await?.to_string();
                    Ok(matches!(state.as_str(), "installed" | "to install" | "to upgrade"))
                })
            })
            .await?;
        let mut mod_dict: Vec<(String, Vec<String>)> = Vec::new();
        for module in update_mods.iter() {
            let name = module.get("name").await?.to_string();
            let deps: Vec<String> = module
                .recs("dependencies_id")
                .await?
                .mapped("name")
                .await?
                .iter()
                .map(Value::to_string)
                .collect();
            mod_dict.push((name, deps));
        }
        // Python: mod_names = topological_sort(mod_dict) -- the helper is
        // odoo_tools::misc::topological_sort over an indexmap::IndexMap, and
        // neither the base crate nor the unit crate depends on indexmap (see
        // the status file); the helper below keeps the exact call line.
        let mod_names = topological_sort(&mod_dict)?;
        recs
            .call(
                "_load_module_terms",
                &[
                    Value::from_vec(mod_names.iter().map(|name| Value::from(name.as_str())).collect::<Vec<_>>()),
                    strings_value(&filter_lang),
                    Value::from(overwrite),
                ],
                &Object::new(),
            )
            .await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_check(self)` (ir_module.py:920).
    pub(super) async fn _check(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for module in recs.iter() {
            if !module.get("description_html").await?.is_truthy() {
                log::warn!(target: LOGGER, "module {}: description is empty!", module.get("name").await?);
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_get(self, name)` (ir_module.py:925): return the (sudoed)
    /// `ir.module.module` record with the given name. The result may be an
    /// empty recordset if the module is not found.
    pub(super) async fn _get(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let name: String = p.get("name", String::new())?;
        p.done()?;
        // Python: model_id = self._get_id(name) if name else False
        let model_id = if name.is_empty() {
            None
        } else {
            match recs.call("_get_id", &[Value::from(name.as_str())], &Object::new()).await? {
                Ret::Value(value) => value.as_i64(),
                _ => None,
            }
        };
        let found = match model_id {
            Some(id) => recs.browse(Id::Db(id)),
            None => recs.browse(()),
        };
        Ok(Ret::Records(found.sudo(true)))
    }
}

odoo_orm::method! {
    /// `_get_id(self, name)` (ir_module.py:933, `@api.ormcache('name',
    /// cache='stable')`): the id of the module with this name, `False` when
    /// there is none. The ormcache wrapping of the dispatcher belongs to unit
    /// orm-core (see the status file).
    pub(super) async fn _get_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let name: String = p.get("name", String::new())?;
        p.done()?;
        recs.flush_model(Some(&["name"])).await?;
        let cr = recs.env().cr();
        cr.execute("SELECT id FROM ir_module_module WHERE name=%s", &[Value::from(name.as_str())]).await?;
        let result = cr.fetchone().await?;
        Ok(Ret::Value(
            result.and_then(|row| row.first().cloned()).unwrap_or(Value::Bool(false)),
        ))
    }
}

odoo_orm::method! {
    /// `_installed(self)` (ir_module.py:941, `@api.model`,
    /// `@api.ormcache(cache='stable')`): return the set of installed modules
    /// as a dictionary {name: id}.
    pub(super) async fn _installed(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let installed = recs.sudo(true).search(&v!([v!(["state", "=", "installed"])]), 0, None, None).await?;
        let mut result = Object::new();
        for module in installed.iter() {
            let name = module.get("name").await?.to_string();
            result.insert(name, module.id()?.to_value());
        }
        Ok(Ret::Value(Value::Object(result)))
    }
}

odoo_orm::method! {
    /// `search_panel_select_range(self, field_name, **kwargs)`
    /// (ir_module.py:949, `@api.model`): the category range for the Apps
    /// search panel.
    pub(super) async fn search_panel_select_range(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field_name: String = p.get("field_name", String::new())?;
        let (_rest_args, rest_kwargs) = p.remaining();
        let kwarg = |name: &str| rest_kwargs.get(name).cloned();
        if field_name != "category_id" {
            return cx.call_super(recs, args, kwargs).await;
        }
        let enable_counters = kwarg("enable_counters").map(|v| v.is_truthy()).unwrap_or(false);
        // Domain([
        //     ('parent_id', '=', False),
        //     '|',
        //     ('module_ids.application', '!=', False),
        //     ('child_ids.module_ids', '!=', False),
        // ])
        let mut domain = Domain::new(&v!([
            v!(["parent_id", "=", false]),
            v!("|"),
            v!(["module_ids.application", "!=", false]),
            v!(["child_ids.module_ids", "!=", false]),
        ]))?;

        let mut excluded_xmlids = vec![
            "base.module_category_website_theme",
            "base.module_category_theme",
        ];
        let has_group_no_one = recs
            .env()
            .user()
            .call("has_group", &[v!("base.group_no_one")], &Object::new())
            .await?
            .into_value()?
            .is_truthy();
        if !has_group_no_one {
            excluded_xmlids.push("base.module_category_hidden");
        }

        let mut excluded_category_ids: Vec<i64> = Vec::new();
        for excluded_xmlid in &excluded_xmlids {
            // Python: self.env.ref(excluded_xmlid, False)
            let categ = recs.env().ref_(excluded_xmlid, false).await?;
            if let Some(categ) = categ {
                if let Some(id) = categ.id()?.as_i64() {
                    excluded_category_ids.push(id);
                }
            }
        }

        if !excluded_category_ids.is_empty() {
            let ids = Value::from_vec(excluded_category_ids.iter().map(|id| Value::Int(*id)).collect::<Vec<_>>());
            domain = domain.and_(Domain::condition("id", "not in", CondValue::from_value(ids)));
        }

        let domain_value = Value::from_vec(domain.iter_legacy());
        let records = recs
            .model("ir.module.category")
            .search_read(
                Some(&domain_value),
                Some(vec!["display_name".to_string()]),
                0,
                None,
                Some("sequence"),
                Object::new(),
            )
            .await?;

        let mut values_range: Vec<Value> = Vec::new();
        for record in records.as_array().cloned().unwrap_or_default() {
            let record_id = record.get("id").cloned().unwrap_or(Value::Bool(false));
            if enable_counters {
                // Python: Domain.AND([search_domain, category_domain,
                // filter_domain, [('category_id','child_of',id),
                // ('category_id','not in',excluded)]]) -- the implicit AND of
                // list domains is their concatenation.
                let mut model_domain = Vec::new();
                for part in ["search_domain", "category_domain", "filter_domain"] {
                    if let Some(value) = kwarg(part) {
                        if let Some(items) = value.as_array() {
                            model_domain.extend(items.iter().cloned());
                        }
                    }
                }
                model_domain.push(v!(["category_id", "child_of", record_id.clone()]));
                model_domain.push(v!([
                    "category_id",
                    "not in",
                    Value::from_vec(excluded_category_ids.iter().map(|id| Value::Int(*id)).collect::<Vec<_>>()),
                ]));
                let count = recs
                    .model("ir.module.module")
                    .search_count(&Value::from_vec(model_domain), None)
                    .await?;
                let mut record = record;
                record.insert("__count".to_string(), Value::Int(count));
                values_range.push(record);
            } else {
                values_range.push(record.clone());
            }
        }

        Ok(Ret::Value(v!({
            "parent_field": "parent_id",
            "values": Value::from_vec(values_range),
        })))
    }
}

odoo_orm::method! {
    /// `_load_module_terms(self, modules, langs, overwrite=False)`
    /// (ir_module.py:999, `@api.model`): load PO files of the given modules
    /// for the given languages.
    pub(super) async fn _load_module_terms(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let modules: Vec<String> = p.get("modules", Vec::new())?;
        let langs: Vec<String> = p.get("langs", Vec::new())?;
        let overwrite: bool = p.get("overwrite", false)?;
        p.done()?;
        // load i18n files
        let mut translation_importer = TranslationImporter::new(recs.env().cr().clone(), false)?;

        for module_name in &modules {
            // Python: `if not Manifest.for_addon(module_name,
            //     display_warning=False): continue`
            if manifest_for_addon(module_name)?.is_none() {
                continue;
            }
            for lang in &langs {
                for po_path in get_po_paths(module_name, lang)? {
                    log::info!(
                        target: LOGGER,
                        "module {}: loading translation file {} for language {}",
                        module_name,
                        po_path,
                        lang,
                    );
                    translation_importer.load_file(&po_path, lang, None, None).await?;
                }
                for data_path in get_datafile_translation_path(module_name)? {
                    translation_importer
                        .load_file(&data_path, lang, None, Some(module_name))
                        .await?;
                }
                if lang != "en_US" && !translation_importer.imported_langs.contains(lang) {
                    log::info!(target: LOGGER, "module {}: no translation for language {}", module_name, lang);
                }
            }
        }

        translation_importer.save(overwrite, false).await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_load_non_installed_modules_manifest_terms(self, langs)`
    /// (ir_module.py:1019, `@api.model`): load module manifest translations
    /// for all non-installed modules.
    pub(super) async fn _load_non_installed_modules_manifest_terms(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let langs: Vec<String> = p.get("langs", Vec::new())?;
        p.done()?;
        if langs.is_empty() || (langs.len() == 1 && (langs[0] == "en_US" || langs[0] == "en")) {
            return Ok(Ret::None);
        }

        let modules = recs.search(&v!([v!(["state", "!=", "installed"])]), 0, None, None).await?;
        for module in modules.iter() {
            let name = module.get("name").await?.to_string();
            let Some(manifest) = manifest_for_addon(&name)? else {
                continue;
            };
            let mut translations_by_field = manifest_get_translations(&manifest, &langs)?;
            if translations_by_field.is_empty() {
                continue;
            }
            // the manifest also holds the en_US terms: writing only the translations
            // would let the ORM fill en_US from one of them when en_US is inactive
            let source_terms = get_values_from_terp_values(&manifest_terp_object(&manifest));
            for (field_name, translations) in translations_by_field.iter_mut() {
                if let Some(inner) = translations.as_object_mut() {
                    inner.insert(
                        "en_US".to_string(),
                        source_terms.get(field_name).cloned().unwrap_or(Value::Bool(false)),
                    );
                }
            }
            module.write(translations_by_field).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_extract_resource_attachment_translations(self, module, lang)`
    /// (ir_module.py:1040, `@api.model`): the Python method is an empty
    /// generator (`yield from ()`); the port returns an empty list.
    pub(super) async fn _extract_resource_attachment_translations(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        p.remaining();
        let _ = recs;
        Ok(Ret::Value(Value::Array(Vec::new())))
    }
}

// ---------------------------------------------------------------------------
// Tests -- the pure logic of the file (no database involved).
// ---------------------------------------------------------------------------

