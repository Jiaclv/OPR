//! Port of `odoo/addons/base/models/ir_module.py` -- the lifecycle / flow methods of `IrModuleModule`: the
//! install / upgrade / uninstall flows, the dependency walks and the
//! immediate-operation machinery
//! (unit base-ir-module, submodule of [`super`]).

use super::*;

// ---------------------------------------------------------------------------
// The lifecycle / flow methods (ir_module.py:340-770).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_unlink_except_installed(self)` (ir_module.py:341,
    /// `@api.ondelete(at_uninstall=False)`).
    pub(super) async fn _unlink_except_installed(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for module in recs.iter() {
            let state = module.get("state").await?.to_string();
            if matches!(state.as_str(), "installed" | "to upgrade" | "to remove" | "to install") {
                return Err(OdooError::user(
                    "You are trying to remove a module that is installed or will be installed.",
                ));
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_get_modules_to_load_domain(self)` (ir_module.py:346): domain to
    /// retrieve the modules that should be loaded by the registry.
    pub(super) async fn _get_modules_to_load_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(v!([v!(["state", "=", "installed"])])))
    }
}

odoo_orm::method! {
    /// `check_external_dependencies(self, module_name, newstate='to install')`
    /// (ir_module.py:350): verify the external dependencies of the manifest;
    /// the message text is [`external_dependency_message`].
    pub(super) async fn check_external_dependencies(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let module_name: String = p.get("module_name", String::new())?;
        let newstate: String = p.get("newstate", "to install".to_string())?;
        p.done()?;
        let _ = recs;
        // Python: manifest = modules.Manifest.for_addon(module_name); if not
        // manifest: return; try: manifest.check_manifest_dependencies() except
        // MissingDependency as e: ... -- the manifest lives in odoo-modules.
        let _ = external_dependency_message(&module_name, "", &newstate, None);
        todo!("TODO(port): ir_module.py:351 uses odoo.modules.Manifest.for_addon + check_manifest_dependencies (unit modules-graph)")
    }
}

odoo_orm::method! {
    /// `_state_update(self, newstate, states_to_update, level=100)`
    /// (ir_module.py:377): update the state of ``self`` and of the
    /// dependencies that require it; the level counter is the recursion guard
    /// against dependency cycles.
    pub(super) async fn _state_update(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let newstate: String = p.get("newstate", String::new())?;
        let states_to_update: Vec<String> = p.get("states_to_update", Vec::new())?;
        let level: i64 = p.get("level", 100)?;
        p.done()?;
        if level < 1 {
            return Err(OdooError::user("Recursion error in modules dependencies!"));
        }
        for module in recs.iter() {
            let state = module.get("state").await?.to_string();
            if !states_to_update.iter().any(|s| s == &state) {
                continue;
            }
            // determine dependency modules to update/others
            let mut update_mods = recs.browse(());
            let mut ready_mods = recs.browse(());
            for dep in module.recs("dependencies_id").await?.iter() {
                let dep_state = dep.get("state").await?.to_string();
                if dep_state == "unknown" {
                    let module_name = module.get("name").await?.to_string();
                    let dep_name = dep.get("name").await?.to_string();
                    return Err(OdooError::user(format!(
                        "You try to install module \"{module_name}\" that depends on module \"{dep_name}\".\n\
                         But the latter module is not available in your system."
                    )));
                }
                let depend_id = dep.recs("depend_id").await?;
                if depend_id.get("state").await?.py_eq(&Value::from(newstate.as_str())) {
                    ready_mods = ready_mods.concat_one(&depend_id)?;
                } else {
                    update_mods = update_mods.concat_one(&depend_id)?;
                }
            }
            let _ = ready_mods; // Python builds it but never reads it
            // update dependency modules that require it
            update_mods
                .call(
                    "_state_update",
                    &[Value::from(newstate.as_str()), strings_value(&states_to_update)],
                    &vals! {"level": level - 1},
                )
                .await?;
            if states_to_update.iter().any(|s| s == &state) {
                // check dependencies and update module itself
                let module_name = module.get("name").await?.to_string();
                recs
                    .call(
                        "check_external_dependencies",
                        &[Value::from(module_name.as_str()), Value::from(newstate.as_str())],
                        &Object::new(),
                    )
                    .await?;
                module.write(vals! {"state": newstate.as_str()}).await?;
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `button_install(self)` (ir_module.py:407): schedule the installation
    /// of ``self`` and of every auto-installable module that becomes
    /// installable, then check the exclusions.
    pub(super) async fn button_install(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let company_countries = recs
            .model("res.company")
            .search(&v!([]), 0, None, None)
            .await?
            .recs("country_id")
            .await?;
        // domain to select auto-installable (but not yet installed) modules
        let auto_domain = v!([v!(["state", "=", "uninstalled"]), v!(["auto_install", "=", true])]);

        // determine whether an auto-install module must be installed:
        //  - all its dependencies are installed or to be installed,
        //  - at least one dependency is 'to install'
        //  - if the module is country specific, at least one company is in one of the countries
        const INSTALL_STATES: [&str; 3] = ["installed", "to install", "to upgrade"];

        // modules = self
        let mut modules = recs.clone();
        while !modules.is_empty() {
            // Mark the given modules and their dependencies to be installed.
            modules
                .call("_state_update", &[v!("to install"), v!([v!(["uninstalled"])])], &Object::new())
                .await?;

            // Determine which auto-installable modules must be installed.
            if odoo::config::config().get("skip_auto_install").is_truthy() {
                modules = recs.browse(());
            } else {
                let candidates = recs.search(&auto_domain, 0, None, None).await?;
                modules = candidates
                    .filtered(|module| {
                        let company_countries = company_countries.clone();
                        Box::pin(async move {
                            // states = {dep.state for dep in module.dependencies_id
                            //           if dep.auto_install_required}
                            let mut states: HashSet<String> = HashSet::new();
                            for dep in module.recs("dependencies_id").await?.iter() {
                                if dep.get("auto_install_required").await?.is_truthy() {
                                    states.insert(dep.get("state").await?.to_string());
                                }
                            }
                            let all_installed = states.iter().all(|s| INSTALL_STATES.contains(&s.as_str()));
                            let one_to_install = states.contains("to install");
                            // `module.country_ids & company_countries` -- truthy
                            // when the intersection is not empty
                            let countries = module.recs("country_ids").await?;
                            let country_ok = countries.is_empty()
                                || !countries.intersect(&company_countries)?.is_empty();
                            Ok(all_installed && one_to_install && country_ok)
                        })
                    })
                    .await?;
            }
        }

        // the modules that are installed/to install/to upgrade
        let install_mods = recs
            .search(
                &v!([v!(["state", "in", v!(["installed", "to install", "to upgrade"])])]),
                0,
                None,
                None,
            )
            .await?;

        // check individual exclusions
        let install_names: HashSet<String> = install_mods
            .mapped("name")
            .await?
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        for module in install_mods.iter() {
            for exclusion in module.recs("exclusion_ids").await?.iter() {
                let exclusion_name = exclusion.get("name").await?.to_string();
                if install_names.contains(&exclusion_name) {
                    let module_name = module.get("shortdesc").await?.to_string();
                    let incompatible = exclusion.recs("exclusion_id").await?.get("shortdesc").await?.to_string();
                    return Err(OdooError::user(format!(
                        "Modules \"{module_name}\" and \"{incompatible}\" are incompatible."
                    )));
                }
            }
        }

        // check category exclusions
        // closure(module): the module and its transitive dependencies
        async fn closure(_recs: &Records, module: &Records) -> OdooResult<Records> {
            let mut todo = module.clone();
            let mut result = module.clone();
            while !todo.is_empty() {
                result = result.union_one(&todo)?;
                todo = todo.recs("dependencies_id").await?.recs("depend_id").await?;
            }
            Ok(result)
        }

        let exclusives = recs
            .model("ir.module.category")
            .search(&v!([v!(["exclusive", "=", true])]), 0, None, None)
            .await?;
        for category in exclusives.iter() {
            // retrieve installed modules in category and sub-categories
            let category_ids = category.ids().iter().map(Id::to_value).collect::<Vec<_>>();
            let categories = category
                .search(&v!([v!(["id", "child_of", Value::from_vec(category_ids)])]), 0, None, None)
                .await?;
            let modules = install_mods
                .filtered(|module| {
                    let categories = categories.clone();
                    Box::pin(async move {
                        let category_id = module.recs("category_id").await?;
                        Ok(categories.contains(&category_id)?)
                    })
                })
                .await?;
            // the installation is valid if all installed modules in categories
            // belong to the transitive dependencies of one of them
            if !modules.is_empty() {
                let mut any_valid = false;
                for module in modules.iter() {
                    let closure = closure(recs, &module).await?;
                    // Python: `modules <= closure(module)`
                    let comparable = !matches!(modules.py_cmp(&closure)?, None | Some(Ordering::Greater));
                    any_valid = any_valid || comparable;
                }
                if !any_valid {
                    // labels = dict(self.fields_get(['state'])['state']['selection'])
                    let fields = recs.call("fields_get", &[v!(["state"])], &Object::new()).await?;
                    let selection = fields
                        .into_value()?
                        .get("state")
                        .and_then(|state| state.get("selection"))
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    let label_of = |state: &str| -> String {
                        for pair in &selection {
                            if pair.idx(0).and_then(Value::as_str) == Some(state) {
                                return pair.idx(1).map(Value::to_string).unwrap_or_default();
                            }
                        }
                        state.to_string()
                    };
                    let category_name = category.get("name").await?.to_string();
                    let mut module_list = String::new();
                    for module in modules.iter() {
                        let shortdesc = module.get("shortdesc").await?.to_string();
                        let state = module.get("state").await?.to_string();
                        module_list.push_str(&format!("\n- {shortdesc} ({})", label_of(&state)));
                    }
                    return Err(OdooError::user(format!(
                        "You are trying to install incompatible modules in category \"{category_name}\":{module_list}"
                    )));
                }
            }
        }

        // return dict(ACTION_DICT, name=_('Install'))
        let mut action = action_dict();
        action.insert("name".to_string(), v!("Install"));
        Ok(Ret::Value(Value::Object(action)))
    }
}

odoo_orm::method! {
    /// `button_immediate_install(self)` (ir_module.py:476): installs the
    /// selected module(s) immediately and fully, returns the next res.config
    /// action to execute.
    pub(super) async fn button_immediate_install(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        log::info!(target: LOGGER, "User #{} triggered module installation", recs.env().uid());
        // We use here the request object (which is thread-local) as a kind of
        // "global" env because the env is not usable in the following use case.
        // When installing a Chart of Account, I would like to send the
        // allowed companies to configure it on the correct company.
        // Otherwise, the SUPERUSER won't be aware of that and will try to
        // configure the CoA on his own company, which makes no sense.
        if let Some(request) = odoo_http::root::request_opt() {
            let companies = recs.env().companies().await?;
            let ids = Value::from_vec(companies.ids().iter().map(Id::to_value).collect::<Vec<_>>());
            // Python: `request.allowed_company_ids = self.env.companies.ids` --
            // the port stores it in the request context, the modern spelling
            // of the same thing (see the status file).
            request.update_context(vals! {"allowed_company_ids": ids})?;
        }
        // Python: self._button_immediate_function(self.env.registry[self._name].button_install)
        let (function, chain) = registry_method_fn(recs, "button_install")?;
        Ok(_button_immediate_function_impl(recs, function, chain).await?)
    }
}

odoo_orm::method! {
    /// `button_reset_state(self)` (ir_module.py:496, `@api.model`): reset the
    /// transient state for all modules in case the module operation is
    /// stopped in an unexpected way.
    pub(super) async fn button_reset_state(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs
            .search(&v!([v!(["state", "=", "to install"])]), 0, None, None)
            .await?
            .set("state", v!("uninstalled"))
            .await?;
        recs
            .search(&v!([v!(["state", "in", v!(["to upgrade", "to remove"])])]), 0, None, None)
            .await?
            .set("state", v!("installed"))
            .await?;
        Ok(Ret::Value(v!(true)))
    }
}

odoo_orm::method! {
    /// `check_module_update(self)` (ir_module.py:503, `@api.model`).
    pub(super) async fn check_module_update(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let count = recs
            .sudo(true)
            .search_count(
                &v!([v!(["state", "in", v!(["to install", "to upgrade", "to remove"])])]),
                Some(1),
            )
            .await?;
        Ok(Ret::Value(Value::from(count != 0)))
    }
}

odoo_orm::method! {
    /// `module_uninstall(self)` (ir_module.py:507): perform the various steps
    /// required to uninstall a module completely including the deletion of
    /// all database structures created by the module: tables, columns,
    /// constraints, etc.
    pub(super) async fn module_uninstall(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let modules_to_remove = recs.mapped("name").await?;
        recs
            .model("ir.model.data")
            .call("_module_data_uninstall", &[Value::from_vec(modules_to_remove)], &Object::new())
            .await?;
        // we deactivate prefetching to not try to read a column that has been deleted
        recs
            .with_context(vals! {"prefetch_fields": false})
            .write(vals! {"state": "uninstalled", "latest_version": Value::Bool(false)})
            .await?;
        Ok(Ret::Value(v!(true)))
    }
}

odoo_orm::method! {
    /// `_remove_copied_views(self)` (ir_module.py:518): remove the copies of
    /// the views installed by the modules in `self` (those copies have no
    /// external id, `key` is used instead).
    pub(super) async fn _remove_copied_views(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: Domain.OR(Domain('key', '=like', m.name + '.%') for m in self)
        // -- the legacy prefix form: one '|' per leaf pair.
        let mut leaves: Vec<Value> = Vec::new();
        for module in recs.iter() {
            let name = module.get("name").await?.to_string();
            leaves.push(v!(["key", "=like", format!("{name}.%")]));
        }
        if leaves.is_empty() {
            // Domain.OR() over an empty generator matches nothing; unlink
            // nothing, like the Python does.
            return Ok(Ret::None);
        }
        let mut items = vec![Value::from("|"); leaves.len() - 1];
        items.extend(leaves);
        let domain = Value::from_vec(items);
        let orphans = recs
            .model("ir.ui.view")
            .with_context(vals! {"active_test": false, "force_delete": true})
            .search(&domain, 0, None, None)
            .await?;
        orphans.unlink().await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `downstream_dependencies(self, known_deps=None,
    /// exclude_states=('uninstalled', 'uninstallable', 'to remove'))`
    /// (ir_module.py:531): return the modules that directly or indirectly
    /// depend on the modules in `self`, and that satisfy the
    /// `exclude_states` filter. The `known_deps` recordset travels as ids
    /// (the RPC convention of the dynamic calls); the typed helper
    /// [`downstream_dependencies`] does the work.
    pub(super) async fn downstream_dependencies_method(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let known_deps_ids: Option<Vec<i64>> = p.opt("known_deps")?;
        let exclude_states: Vec<String> = p.get(
            "exclude_states",
            vec!["uninstalled".to_string(), "uninstallable".to_string(), "to remove".to_string()],
        )?;
        p.done()?;
        let known_deps = known_deps_ids.map(|ids| recs.browse(ids));
        let result = downstream_dependencies(recs, known_deps.as_ref(), &exclude_states).await?;
        Ok(Ret::Records(result))
    }
}

/// `downstream_dependencies(self, known_deps=None, exclude_states=...)`
/// (ir_module.py:531): the typed entry point.
pub async fn downstream_dependencies(
    recs: &Records,
    known_deps: Option<&Records>,
    exclude_states: &[String],
) -> OdooResult<Records> {
    if recs.is_empty() {
        return Ok(recs.clone());
    }
    recs.flush_model(Some(&["name", "state"])).await?;
    recs.model("ir.module.module.dependency").flush_model(Some(&["module_id", "name"])).await?;
    let known_deps = match known_deps {
        Some(known_deps) => known_deps.clone(),
        None => recs.browse(()),
    };
    let query = " SELECT DISTINCT m.id \
                \n FROM ir_module_module_dependency d \
                \n JOIN ir_module_module m ON (d.module_id=m.id) \
                \n WHERE \
                \n     d.name IN (SELECT name from ir_module_module where id in %s) AND \
                \n     m.state NOT IN %s AND \
                \n     m.id NOT IN %s ";
    // Python: tuple(known_deps.ids or self.ids)
    let not_in = if known_deps.is_empty() { ids_tuple(recs)? } else { ids_tuple(&known_deps)? };
    let params = [
        ids_tuple(recs)?,
        Value::Tuple(exclude_states.iter().map(|s| Value::from(s.as_str())).collect()),
        not_in,
    ];
    let cr = recs.env().cr();
    cr.execute(query, &params).await?;
    let new_dep_ids: Vec<Id> = cr
        .fetchall()
        .await?
        .iter()
        .filter_map(|row| row.first().and_then(Value::as_i64).map(Id::Db))
        .collect();
    let new_deps = recs.browse(new_dep_ids);
    let missing_mods = new_deps.difference(&known_deps)?;
    let mut known_deps = known_deps.union_one(&new_deps)?;
    if !missing_mods.is_empty() {
        // async recursion: the recursive call is boxed
        let more = Box::pin(downstream_dependencies(&missing_mods, Some(&known_deps), exclude_states)).await?;
        known_deps = known_deps.union_one(&more)?;
    }
    Ok(known_deps)
}

odoo_orm::method! {
    /// `upstream_dependencies(self, known_deps=None,
    /// exclude_states=('installed', 'uninstallable', 'to remove'))`
    /// (ir_module.py:556): return the dependency tree of the modules in
    /// `self`, that satisfy the `exclude_states` filter. The deprecated
    /// `known_deps` parameter has no caller in the port (the DeprecationWarning
    /// is dropped, see the status file); the typed helper
    /// [`upstream_dependencies`] does the work.
    pub(super) async fn upstream_dependencies_method(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let known_deps: Option<Vec<i64>> = p.opt("known_deps")?;
        let exclude_states: Vec<String> = p.get(
            "exclude_states",
            vec!["installed".to_string(), "uninstallable".to_string(), "to remove".to_string()],
        )?;
        p.done()?;
        if known_deps.is_some() {
            log::warn!(target: LOGGER, "The `known_deps` parameter is deprecated since Odoo 20.");
        }
        let result = upstream_dependencies(recs, &exclude_states).await?;
        Ok(Ret::Records(result))
    }
}

/// `upstream_dependencies(self, exclude_states=...)` (ir_module.py:556): the
/// typed entry point (the recursive CTE of the Python source, verbatim).
pub async fn upstream_dependencies(recs: &Records, exclude_states: &[String]) -> OdooResult<Records> {
    if recs.is_empty() {
        return Ok(recs.clone());
    }
    recs.flush_model(Some(&["name", "state"])).await?;
    recs.model("ir.module.module.dependency").flush_model(Some(&["module_id", "name"])).await?;
    let mut params = Object::new();
    params.insert("ids".to_string(), Value::from_vec(recs.ids().iter().map(Id::to_value).collect::<Vec<_>>()));
    params.insert("states".to_string(), strings_value(exclude_states));
    let sql = SQL::format_named(
        r#"
            WITH RECURSIVE dependencies AS (
                SELECT m.id
                FROM ir_module_module_dependency d
                JOIN ir_module_module m ON (d.name = m.name)
                WHERE d.module_id = any(%(ids)s) AND m.state != all(%(states)s)
            UNION
                SELECT m.id
                FROM dependencies
                JOIN ir_module_module_dependency d ON (d.module_id = dependencies.id)
                JOIN ir_module_module m ON (d.name = m.name)
                WHERE m.state != all(%(states)s)
            )
            SELECT id FROM dependencies WHERE id != any(%(ids)s)
            "#,
        &params,
    )?;
    let rows = recs.env().execute_query(&sql).await?;
    let ids: Vec<Id> = rows
        .iter()
        .filter_map(|row| row.first().and_then(Value::as_i64).map(Id::Db))
        .collect();
    Ok(recs.browse(ids))
}

odoo_orm::method! {
    /// `next(self)` (ir_module.py:592): return the action linked to an
    /// ir.actions.todo if there exists one that should be executed.
    /// Otherwise, redirect to /web.
    pub(super) async fn next(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let todos = recs.model("ir.actions.todo");
        log::info!(target: LOGGER, "getting next {}", todos);
        let active_todo = todos.search(&v!([v!(["state", "=", "open"])]), 0, Some(1), None).await?;
        if !active_todo.is_empty() {
            log::info!(target: LOGGER, "next action is \"{}\"", active_todo.get("name").await?);
            let action = active_todo.call("action_launch", &[], &Object::new()).await?;
            return Ok(Ret::Value(action.into_value()?));
        }
        Ok(Ret::Value(v!({
            "type": "ir.actions.act_url",
            "target": "self",
            "url": "/odoo",
        })))
    }
}

odoo_orm::method! {
    /// `_button_immediate_function(self, function)` (ir_module.py:609). The
    /// Python passes the method object of the registry class; the registered
    /// form takes the method *name* and resolves it (the in-file callers pass
    /// the `MethodFn` directly, see [`_button_immediate_function_impl`]).
    pub(super) async fn _button_immediate_function(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let function: String = p.get("function", String::new())?;
        p.done()?;
        let (function, chain) = registry_method_fn(recs, &function)?;
        Ok(_button_immediate_function_impl(recs, function, chain).await?)
    }
}

/// `_button_immediate_function(self, function)` (ir_module.py:609): the typed
/// entry point taking the method to run.
pub async fn _button_immediate_function_impl(
    recs: &Records,
    function: MethodFn,
    chain: Arc<MethodChain>,
) -> OdooResult<Ret> {
    if !recs.env().registry().ready {
        return Err(OdooError::user(
            "The method _button_immediate_install cannot be called on init or non loaded registries. \
             Please use button_install instead.",
        ));
    }

    // Python: `if modules.module.current_test: raise RuntimeError("Module
    // operations inside tests are not transactional and thus forbidden. ...")`
    // -- see [`module_current_test`].
    if module_current_test() {
        return Err(OdooError::internal(
            "Module operations inside tests are not transactional and thus forbidden.\n\
             If you really need to perform module operations to test a specific behavior, it \
             is best to write it as a standalone script, and ask the runbot/metastorm team \
             for help.",
        ));
    }

    let cr = recs.env().cr();
    cr.execute("SET LOCAL lock_timeout = '3s'", &[]).await?;

    // raise error if database is updating for module operations
    // acquire the shared-lock for the current transaction only
    if let Err(err) = cr
        .execute("SELECT pg_advisory_xact_lock_shared(hashtext('registry_loading')) NOWAIT", &[])
        .await
    {
        cr.rollback().await?;
        // raise error if another transaction is trying to schedule module
        // operations concurrently (the second statement of the same try)
        if is_operational_error(&err) {
            return Err(OdooError::user(
                "Odoo is currently processing another module operation.\n\
                 Please try again later or contact your system administrator.",
            ));
        }
        return Err(err);
    }
    if let Err(err) = cr.execute("LOCK ir_module_module IN EXCLUSIVE MODE", &[]).await {
        cr.rollback().await?;
        if is_operational_error(&err) {
            return Err(OdooError::user(
                "Odoo is currently processing another module operation.\n\
                 Please try again later or contact your system administrator.",
            ));
        }
        return Err(err);
    }

    // This is done because the installation/uninstallation/upgrade can modify
    // a currently running cron job and prevent it from finishing, and since
    // the ir_cron table is locked during execution, the lock won't be
    // released until timeout.
    if let Err(err) = cr.execute("SELECT FROM ir_cron FOR UPDATE", &[]).await {
        cr.rollback().await?;
        if is_operational_error(&err) {
            return Err(OdooError::user(
                "Odoo is currently processing a scheduled action.\n\
                 Module operations are not possible at this time, \
                 please try again later or contact your system administrator.",
            ));
        }
        return Err(err);
    }
    let mut cx = MethodCtx::new(chain, 0);
    let _result = function(recs, &[], &Object::new(), &mut cx).await?;

    cr.commit().await?;
    // Python: modules.registry.Registry.new(self.env.cr.dbname, update_module=True)
    // -- the port's `new_registry` derives update_module from the module states
    // in the database (see the status file).
    odoo_orm::registry::Registry::new_registry(
        cr.dbname().to_string(),
        Vec::new(),
        Vec::new(),
        Vec::new(),
        None,
        15,
    )
    .await?;
    cr.rollback().await?;
    // Python asserts that the env is bound to the transaction's registry and
    // updates `request.registry` -- the port's environments are immutable
    // snapshots; the request re-reads the registries map (see the status file).

    // pylint: disable=next-method-called
    let config = recs.model("ir.module.module").call("next", &[], &Object::new()).await?;
    let config = match config {
        Ret::Value(config) if config.is_truthy() => config,
        _ => Value::object(), // Python: `or {}`
    };
    let action_type = config.get("type").and_then(Value::as_str);
    if action_type != Some("ir.actions.act_window_close") {
        return Ok(Ret::Value(config));
    }

    // reload the client; open the first available root menu
    let menu = recs
        .model("ir.ui.menu")
        .search(&v!([v!(["parent_id", "=", false])]), 0, Some(1), None)
        .await?;
    let menu_id = menu.ids().first().map(Id::to_value).unwrap_or(Value::Bool(false));
    Ok(Ret::Value(v!({
        "type": "ir.actions.client",
        "tag": "reload",
        "params": v!({"menu_id": menu_id}),
    })))
}

odoo_orm::method! {
    /// `button_immediate_uninstall(self)` (ir_module.py:668): uninstall the
    /// selected module(s) immediately and fully, returns the next res.config
    /// action to execute.
    pub(super) async fn button_immediate_uninstall(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        log::info!(target: LOGGER, "User #{} triggered module uninstallation", recs.env().uid());
        let (function, chain) = registry_method_fn(recs, "button_uninstall")?;
        Ok(_button_immediate_function_impl(recs, function, chain).await?)
    }
}

odoo_orm::method! {
    /// `button_uninstall(self)` (ir_module.py:677).
    pub(super) async fn button_uninstall(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let names: HashSet<String> = recs
            .mapped("name")
            .await?
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        let server_wide: HashSet<String> = odoo::config::config().server_wide_modules.iter().cloned().collect();
        let forced: HashSet<&str> = FORCED_MODULES.into_iter().collect();
        // Python: set(self.mapped('name')) & (set(server_wide_modules) |
        // set(odoo.modules.loading._FORCED_MODULES)) -- a set; the port sorts
        // the result for a deterministic message.
        let mut un_installable_modules: Vec<&str> = names
            .iter()
            .map(String::as_str)
            .filter(|name| server_wide.contains(*name) || forced.contains(*name))
            .collect();
        un_installable_modules.sort_unstable();
        if !un_installable_modules.is_empty() {
            return Err(OdooError::user(format!(
                "Those modules cannot be uninstalled: {}",
                un_installable_modules.join(", ")
            )));
        }
        for module in recs.iter() {
            let state = module.get("state").await?.to_string();
            if state != "installed" && state != "to upgrade" {
                return Err(OdooError::user(
                    "One or more of the selected modules have already been uninstalled, if you \
                     believe this to be an error, you may try again later or contact support.",
                ));
            }
        }
        let deps = downstream_dependencies(recs, None, &["uninstalled".to_string(), "uninstallable".to_string(), "to remove".to_string()]).await?;
        let modules = recs.concat_one(&deps)?;
        modules.write(vals! {"state": "to remove"}).await?;
        let mut action = action_dict();
        action.insert("name".to_string(), v!("Uninstall"));
        Ok(Ret::Value(Value::Object(action)))
    }
}

odoo_orm::method! {
    /// `button_uninstall_wizard(self)` (ir_module.py:693): launch the wizard
    /// to uninstall the given module.
    pub(super) async fn button_uninstall_wizard(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let ids = Value::from_vec(recs.ids().iter().map(Id::to_value).collect::<Vec<_>>());
        Ok(Ret::Value(v!({
            "type": "ir.actions.act_window",
            "target": "new",
            "name": "Uninstall module",
            "view_mode": "form",
            "res_model": "base.module.uninstall",
            "context": v!({"default_module_ids": ids}),
        })))
    }
}

odoo_orm::method! {
    /// `button_immediate_upgrade(self)` (ir_module.py:705): upgrade the
    /// selected module(s) immediately and fully, return the next res.config
    /// action to execute.
    pub(super) async fn button_immediate_upgrade(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let (function, chain) = registry_method_fn(recs, "button_upgrade")?;
        Ok(_button_immediate_function_impl(recs, function, chain).await?)
    }
}

odoo_orm::method! {
    /// `button_upgrade(self)` (ir_module.py:713): schedule the upgrade of the
    /// modules in ``self`` and of everything that depends on them.
    pub(super) async fn button_upgrade(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        if recs.is_empty() {
            return Ok(Ret::None);
        }
        let dependency = recs.model("ir.module.module.dependency");
        recs.call("update_list", &[], &Object::new()).await?;

        let mut todo: Vec<Records> = recs.iter().collect();
        let names: HashSet<String> = recs
            .mapped("name")
            .await?
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_string)
            .collect();
        if names.contains("base") {
            // If an installed module is only present in the dependency graph through
            // a new, uninstalled dependency, it will not have been selected yet.
            // An update of 'base' should also update these modules, and as a consequence,
            // install the new dependency.
            let selected_ids = Value::from_vec(recs.ids().iter().map(Id::to_value).collect::<Vec<_>>());
            let extra = recs
                .search(
                    &v!([
                        v!(["state", "=", "installed"]),
                        v!(["name", "!=", "studio_customization"]),
                        v!(["id", "not in", selected_ids]),
                    ]),
                    0,
                    None,
                    None,
                )
                .await?;
            for module in extra.iter() {
                todo.push(module);
            }
        }
        let mut i = 0;
        while i < todo.len() {
            let module = todo[i].clone();
            i += 1;
            let state = module.get("state").await?.to_string();
            if state != "installed" && state != "to upgrade" {
                let name = module.get("name").await?.to_string();
                return Err(OdooError::user(format!(
                    "Cannot upgrade module \u{201c}{name}\u{201d}. It is not installed."
                )));
            }
            let name = module.get("name").await?.to_string();
            // Python: `if self.get_module_info(module.name).get("installable", True):`
            let installable = get_module_info(&Value::from(name.as_str()))?
                .get("installable")
                .map(Value::is_truthy)
                .unwrap_or(true);
            if installable {
                recs
                    .call(
                        "check_external_dependencies",
                        &[Value::from(name.as_str()), v!("to upgrade")],
                        &Object::new(),
                    )
                    .await?;
            }
            let deps = dependency.search(&v!([v!(["name", "=", name])]), 0, None, None).await?;
            for dep in deps.iter() {
                let dep_module = dep.recs("module_id").await?;
                if dep_module.is_empty() {
                    continue;
                }
                let dep_state = dep_module.get("state").await?.to_string();
                let in_todo = todo.iter().any(|t| t == &dep_module);
                let dep_name = dep_module.get("name").await?.to_string();
                if dep_state == "installed" && !in_todo && dep_name != "studio_customization" {
                    todo.push(dep_module);
                }
            }
        }

        let mut to_upgrade_modules = recs.browse(todo.iter().flat_map(|module| module.ids().iter().cloned()).collect::<Vec<Id>>());
        // skip imported modules since they cannot be upgraded;
        // the column 'imported' is defined in base_import_module, hence the SQL
        if odoo_tools::sql::column_exists(recs.env().cr(), "ir_module_module", "imported").await? {
            let sql = SQL::format(
                "SELECT id \
               \n  FROM ir_module_module \
               \n WHERE imported IS NOT TRUE AND id IN %s \
               ",
                [SqlArg::Value(ids_tuple(&to_upgrade_modules)?)],
            )?;
            let rows = recs.env().execute_query(&sql).await?;
            let ids: Vec<Id> = rows
                .iter()
                .filter_map(|row| row.first().and_then(Value::as_i64).map(Id::Db))
                .collect();
            to_upgrade_modules = recs.browse(ids);
        }
        to_upgrade_modules.set("state", v!("to upgrade")).await?;

        let mut to_install: Vec<i64> = Vec::new();
        for module in to_upgrade_modules.iter() {
            let name = module.get("name").await?.to_string();
            let installable = get_module_info(&Value::from(name.as_str()))?
                .get("installable")
                .map(Value::is_truthy)
                .unwrap_or(true);
            if !installable {
                continue;
            }
            for dep in module.recs("dependencies_id").await?.iter() {
                let dep_name = dep.get("name").await?.to_string();
                let dep_state = dep.get("state").await?.to_string();
                if dep_state == "unknown" {
                    return Err(OdooError::user(format!(
                        "You try to upgrade the module {name} that depends on the module: {dep_name}.\n\
                         But this module is not available in your system."
                    )));
                }
                if dep_state == "uninstalled" {
                    let found = recs.search(&v!([v!(["name", "=", dep_name.as_str()])]), 0, None, None).await?;
                    to_install.extend(found.int_ids()?);
                }
            }
        }

        recs.browse(to_install).call("button_install", &[], &Object::new()).await?;
        let mut action = action_dict();
        action.insert("name".to_string(), v!("Apply Schedule Upgrade"));
        Ok(Ret::Value(Value::Object(action)))
    }
}

