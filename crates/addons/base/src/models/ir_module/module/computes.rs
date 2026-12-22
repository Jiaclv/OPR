//! Port of `odoo/addons/base/models/ir_module.py` -- the compute methods of `IrModuleModule` (`_get_desc`,
//! `_get_latest_version`, `_get_views`, `_get_icon_image`) and the
//! `get_module_info` classmethod wrapper
//! (unit base-ir-module, submodule of [`super`]).

use super::*;

// ---------------------------------------------------------------------------
// Compute methods (ir_module.py:172-278).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `get_module_info(name)` (ir_module.py:172, classmethod): the manifest
    /// of the addon ``name``, or an empty mapping.
    pub(super) async fn get_module_info_method(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let name: Value = p.get("name", null)?;
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(Value::Object(get_module_info(&name)?)))
    }
}

odoo_orm::method! {
    /// `_get_desc(self)` (ir_module.py:182, `@api.depends('name',
    /// 'description')`): compute the HTML description of the modules, from
    /// their `static/description/index.html` file or from the RST
    /// description of the manifest.
    pub(super) async fn _get_desc(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for module in recs.iter() {
            let name = module.get("name").await?;
            if !name.is_truthy() {
                module.set("description_html", Value::Bool(false)).await?;
                continue;
            }
            let name = name.to_string();
            let path = format!("{name}/static/description/index.html");
            let desc_file = odoo_tools::misc::file_open(&path, "r", &[], &[]);
            match desc_file {
                Ok(mut desc_file) => {
                    let mut doc = String::new();
                    desc_file.read_to_string(&mut doc).map_err(|e| {
                        OdooError::internal(format!("cannot read {path}: {e}"))
                    })?;
                    module.set("description_html", apply_description_images(&name, &doc)?).await?;
                }
                Err(err) => {
                    // Python catches FileNotFoundError only; the port's
                    // `file_open` reports it with the "File not found"
                    // message (see tools/paths.rs).
                    if !err.to_string().contains("File not found") {
                        return Err(err);
                    }
                    let raw_description = {
                        let description = module.get("description").await?;
                        if description.is_truthy() { description.to_string() } else { String::new() }
                    };
                    let output = match publish_string(&raw_description, &name) {
                        Ok(output) => output,
                        Err(err) => {
                            log::warn!(
                                target: LOGGER,
                                "Failed to render module description for {}: {}. Falling back to raw description.",
                                name,
                                err,
                            );
                            format!("<pre><code>{}</code></pre>", html_escape(&raw_description))
                        }
                    };
                    module.set("description_html", apply_description_images(&name, &output)?).await?;
                }
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_get_latest_version(self)` (ir_module.py:218, `@api.depends('name')`).
    pub(super) async fn _get_latest_version(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // default_version = modules.adapt_version('1.0')
        let default_version = odoo_orm::addon::adapt_version("1.0")?;
        for module in recs.iter() {
            let name = module.get("name").await?;
            let info = get_module_info(&name)?;
            let version = info
                .get("version")
                .filter(|value| value.is_truthy())
                .map(Value::to_string)
                .unwrap_or(default_version.clone());
            module.set("installed_version", Value::from(version)).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_get_views(self)` (ir_module.py:224, `@api.depends('name',
    /// 'state')`): the views / reports / menus defined by the installed
    /// modules, one human-readable line each.
    pub(super) async fn _get_views(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let ir_model_data = recs.model("ir.model.data").with_context(vals! {"active_test": true});
        let dmodels = Value::Tuple(vec![
            v!("ir.ui.view"),
            v!("ir.actions.report"),
            v!("ir.ui.menu"),
        ]);
        for module in recs.iter() {
            // Skip uninstalled modules below, no data to find anyway.
            let state = module.get("state").await?.to_string();
            if !matches!(state.as_str(), "installed" | "to upgrade" | "to remove") {
                module.set("views_by_module", v!("")).await?;
                module.set("reports_by_module", v!("")).await?;
                module.set("menus_by_module", v!("")).await?;
                continue;
            }
            // then, search and group ir.model.data records
            let module_name = module.get("name").await?.to_string();
            let imd_domain = v!([
                v!(["module", "=", module_name]),
                v!(["model", "in", dmodels.clone()]),
                v!(["res_id", "!=", false]),
            ]);
            let datas = ir_model_data.sudo(true).search(&imd_domain, 0, None, None).await?;
            // imd_models: {model: [res_id, ...]} in the ir.model.data order
            let mut imd_models: std::collections::HashMap<String, Vec<Id>> = HashMap::new();
            for data in datas.iter() {
                let model = data.get("model").await?.to_string();
                let res_id = data.get("res_id").await?;
                imd_models.entry(model).or_default().push(Id::from_value(&res_id)?);
            }
            // as this method is called before the module update, some xmlid
            // may be invalid at this stage; explictly filter records before
            // reading them (Python `browse(...).exists()`)
            async fn browse_existing(recs: &Records, model: &str, ids: Vec<Id>) -> OdooResult<Records> {
                let records = recs.model(model).browse(ids);
                match records.call("exists", &[], &Object::new()).await? {
                    Ret::Records(records) => Ok(records),
                    _ => Err(OdooError::internal("exists() did not return a recordset")),
                }
            }
            // format_view(v) = '%s%s (%s)' % (v.inherit_id and '* INHERIT ' or '', v.name, v.type)
            let views = browse_existing(recs, "ir.ui.view", imd_models.get("ir.ui.view").cloned().unwrap_or_default()).await?;
            let mut view_lines = Vec::new();
            for view in views.iter() {
                let inherit = view.recs("inherit_id").await?;
                let prefix = if !inherit.is_empty() { "* INHERIT " } else { "" };
                let name = view.get("name").await?.to_string();
                let view_type = view.get("type").await?.to_string();
                view_lines.push(format!("{prefix}{name} ({view_type})"));
            }
            view_lines.sort();
            module.set("views_by_module", Value::from(view_lines.join("\n"))).await?;

            let reports = browse_existing(recs, "ir.actions.report", imd_models.get("ir.actions.report").cloned().unwrap_or_default()).await?;
            let mut report_lines = Vec::new();
            for report in reports.iter() {
                report_lines.push(report.get("name").await?.to_string());
            }
            report_lines.sort();
            module.set("reports_by_module", Value::from(report_lines.join("\n"))).await?;

            let menus = browse_existing(recs, "ir.ui.menu", imd_models.get("ir.ui.menu").cloned().unwrap_or_default()).await?;
            let mut menu_lines = Vec::new();
            for menu in menus.iter() {
                menu_lines.push(menu.get("complete_name").await?.to_string());
            }
            menu_lines.sort();
            module.set("menus_by_module", Value::from(menu_lines.join("\n"))).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_get_icon_image(self)` (ir_module.py:256, `@api.depends('icon')`).
    pub(super) async fn _get_icon_image(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.set("icon_image", v!("")).await?;
        recs.set("icon_flag", v!("")).await?;
        for module in recs.iter() {
            // Python: `if not module.id: continue` -- new records have no id
            if matches!(module.id()?, Id::New(_)) {
                continue;
            }
            let name = module.get("name").await?;
            let manifest = get_module_info(&name)?;
            let icon = module.get("icon").await?;
            let path = if icon.is_truthy() {
                icon.to_string()
            } else if !manifest.is_empty() {
                manifest.get("icon").map(Value::to_string).unwrap_or_default()
            } else {
                // Python: path = Manifest.for_addon('base').icon
                get_module_info(&v!("base"))?
                    .get("icon")
                    .map(Value::to_string)
                    .unwrap_or_default()
            };
            // path = path.removeprefix("/")
            let path = path.strip_prefix('/').unwrap_or(&path).to_string();
            if !path.is_empty() {
                match odoo_tools::misc::file_open(
                    &path,
                    "rb",
                    &[".png", ".svg", ".gif", ".jpeg", ".jpg"],
                    &[],
                ) {
                    Ok(mut file) => {
                        let mut bytes = Vec::new();
                        file.read_to_end(&mut bytes).map_err(|e| {
                            OdooError::internal(format!("cannot read {path}: {e}"))
                        })?;
                        module.set("icon_image", Value::binary(bytes)).await?;
                    }
                    // Python catches OSError; the port's file_open reports
                    // every failure as an internal error (see the status file)
                    Err(_) => {
                        module.set("icon_image", Value::Bool(false)).await?;
                    }
                }
            }
            let countries = manifest.get("countries").cloned().unwrap_or(Value::Array(Vec::new()));
            let country_codes = countries.as_array().cloned().unwrap_or_default();
            // country_code = len(countries) == 1 and countries[0]
            let country_code = if country_codes.len() == 1 {
                country_codes.first().and_then(Value::as_str).map(str::to_string)
            } else {
                None
            };
            // module.icon_flag = get_flag(country_code.upper()) if country_code else ''
            let flag = match &country_code {
                Some(code) => Value::from(odoo_tools::business_data::get_flag(&code.to_uppercase())),
                None => v!(""),
            };
            module.set("icon_flag", flag).await?;
        }
        Ok(Ret::None)
    }
}

