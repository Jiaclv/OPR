//! Port of `odoo/addons/base/models/ir_ui_menu.py` (unit base-ir-misc).

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::LazyLock;

use base64::Engine as _;
use odoo::prelude::*;
use odoo_orm::fields_reference::reference_parse;
use odoo_orm::method; // the method! macro (crate-root #[macro_export])
use odoo_orm::prelude::*;
use odoo_orm::records::ContextReplace;

/// `MENU_ITEM_SEPARATOR` (ir_ui_menu.py:11).
const MENU_ITEM_SEPARATOR: &str = "/";
/// `NUMBER_PARENS` (ir_ui_menu.py:12).
static NUMBER_PARENS: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"\(([0-9]+)\)").expect("a valid regex"));

/// `MODEL_BY_TYPE` of `_visible_menu_ids` (ir_ui_menu.py:92): the model-name
/// field of the action models.
const MODEL_BY_TYPE: &[(&str, &str)] = &[
    ("ir.actions.act_window", "res_model"),
    ("ir.actions.report", "model"),
    ("ir.actions.server", "model_name"),
];

fn model_by_type(model_name: &str) -> Option<&'static str> {
    MODEL_BY_TYPE.iter().find(|(model, _)| *model == model_name).map(|(_, fname)| *fname)
}

// ---------------------------------------------------------------------------
// IrUiMenu (ir_ui_menu.py:15-322)
// ---------------------------------------------------------------------------

/// `ir.ui.menu` (a `models.Model`): the server-side menu tree.
pub struct IrUiMenu;

impl ModelDef for IrUiMenu {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("ir.ui.menu")
            .description("Menu")
            .order("sequence,id")
            .parent_store() // _parent_store
            .allow_sudo_commands(false) // _allow_sudo_commands
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").string("Menu").required(true).translate(true),
            FieldDef::boolean("active").default(v!(true)),
            FieldDef::integer("sequence").default(v!(10)),
            FieldDef::one2many("child_id", "ir.ui.menu", "parent_id").string("Child IDs"),
            FieldDef::many2one("parent_id", "ir.ui.menu")
                .string("Parent Menu")
                .index(true)
                .ondelete("restrict"),
            FieldDef::char("parent_path").index(true),
            FieldDef::many2many("group_ids", "res.groups", "ir_ui_menu_group_rel", "menu_id", "gid")
                .string("Groups")
                .help(
                    "If you have groups, the visibility of this menu will be based on these groups. If this field \
                     is empty, Odoo will compute visibility based on the related object's read access.",
                ),
            FieldDef::char("complete_name")
                .string("Full Path")
                .compute("_compute_complete_name")
                .recursive(true),
            FieldDef::char("web_icon").string("Web Icon File"),
            FieldDef::reference(
                "action",
                odoo_orm::fields::SelectionSpec::Static(vec![
                    ("ir.actions.report".into(), "ir.actions.report".into()),
                    ("ir.actions.act_window".into(), "ir.actions.act_window".into()),
                    ("ir.actions.act_url".into(), "ir.actions.act_url".into()),
                    ("ir.actions.server".into(), "ir.actions.server".into()),
                    ("ir.actions.client".into(), "ir.actions.client".into()),
                ]),
            ),
            FieldDef::binary("web_icon_data").string("Web Icon Image").attachment(true),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_compute_complete_name", _compute_complete_name)
                .depends(&["name", "parent_id.complete_name"]),
            Method::new("_get_full_name", _get_full_name),
            Method::new("_read_image", _read_image),
            Method::new("_visible_menu_ids", _visible_menu_ids)
                .model()
                .ormcache("default", &["frozenset(self.env.user._get_group_ids())", "debug"]),
            Method::new("_filter_visible_menus", _filter_visible_menus),
            Method::new("_compute_display_name", _compute_display_name).depends(&["parent_id"]),
            Method::new("create", create).create_multi(),
            Method::new("write", write),
            Method::new("_compute_web_icon_data", _compute_web_icon_data),
            Method::new("unlink", unlink),
            Method::new("copy", copy),
            Method::new("get_user_roots", get_user_roots).model(),
            Method::new("_load_menus_blacklist", _load_menus_blacklist),
            Method::new("load_menus_root", load_menus_root)
                .model()
                .ormcache("default", &["self.env.uid", "self.env.lang"]),
            Method::new("load_menus", load_menus)
                .model()
                .ormcache("default", &["self.env.uid", "debug", "self.env.lang"]),
            Method::new("_get_menuitems_xmlids", _get_menuitems_xmlids),
        ]
    }
}

/// The body of `_get_full_name` (ir_ui_menu.py:48); boxed so that the
/// recursion through `parent_id` compiles. Python reads `menu.parent_id.id`
/// on an empty parent, which is falsy -- the port walks the recordsets and
/// stops on the empty one.
fn get_full_name_value<'a>(recs: &'a Records, level: i64) -> Pin<Box<dyn Future<Output = OdooResult<Value>> + Send + 'a>> {
    Box::pin(async move {
        if level <= 0 {
            return Ok(v!("..."));
        }
        let parent = recs.recs("parent_id").await?;
        if !parent.is_empty() {
            let parent_name = get_full_name_value(&parent, level - 1).await?;
            let parent_name = if parent_name.is_truthy() { parent_name.to_string() } else { String::new() };
            let name = recs.get("name").await?;
            let name = if name.is_truthy() { name.to_string() } else { String::new() };
            Ok(v!(format!("{}{}{}", parent_name, MENU_ITEM_SEPARATOR, name)))
        } else {
            Ok(recs.get("name").await?)
        }
    })
}

method! {
    /// `_compute_complete_name(self)` (ir_ui_menu.py:44).
    async fn _compute_complete_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for menu in recs.iter() {
            let full_name = get_full_name_value(&menu, 6).await?;
            menu.set("complete_name", full_name).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_full_name(self, level=6)` (ir_ui_menu.py:48): return the full
    /// name of ``self`` (up to a certain level).
    async fn _get_full_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let level: i64 = p.get("level", 6)?;
        p.done()?;
        recs.ensure_one()?;
        Ok(Ret::Value(get_full_name_value(recs, level).await?))
    }
}

method! {
    /// `_read_image(self, path)` (ir_ui_menu.py:57): read the image file of
    /// a ``module,path`` web icon.
    async fn _read_image(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let path: Value = p
            .opt("path")?
            .ok_or_else(|| OdooError::internal("_read_image() missing 1 required positional argument: 'path'"))?;
        p.done()?;
        Ok(Ret::Value(read_image_impl(&path)?))
    }
}

/// The body of `_read_image` (ir_ui_menu.py:57). Python catches
/// `FileNotFoundError` only; the port's `file_open` reports missing files as
/// an internal error starting with "File not found", which is the mapped
/// case (documented in the status file).
fn read_image_impl(path: &Value) -> OdooResult<Value> {
    if !path.is_truthy() {
        return Ok(Value::Bool(false));
    }
    let path = path.to_string();
    // Python: path_info = path.split(','); opj(path_info[0], path_info[1])
    let Some((dir, file)) = path.split_once(',') else {
        return Err(OdooError::internal(format!("IndexError: list index out of range in {path:?}")));
    };
    let icon_path = format!("{dir}/{file}");
    match odoo_tools::misc::file_open(
        &icon_path,
        "rb",
        &[".png", ".gif", ".ico", ".jfif", ".jpeg", ".jpg", ".svg", ".webp"],
        &[],
    ) {
        Ok(mut file) => {
            use std::io::Read as _;
            let mut bytes = Vec::new();
            file.read_to_end(&mut bytes)?;
            Ok(Value::binary(bytes))
        }
        Err(err) => {
            if err.to_string().starts_with("File not found") {
                Ok(Value::Bool(false))
            } else {
                Err(err)
            }
        }
    }
}

/// The body of `_visible_menu_ids` (ir_ui_menu.py:70): the ids of the menu
/// items visible to the user.
async fn visible_menu_ids_impl(recs: &Records, debug: bool) -> OdooResult<HashSet<i64>> {
    let group_ids_value = recs.env().user().call("_get_group_ids", &[], &Object::new()).await?;
    let Ret::Value(group_ids_value) = group_ids_value else {
        return Err(OdooError::internal("res.users._get_group_ids() did not return a list"));
    };
    let mut group_ids: HashSet<i64> = group_ids_value
        .as_slice()
        .unwrap_or(&Vec::new())
        .iter()
        .filter_map(Value::to_i64)
        .collect();
    // "Technical Features" is a developer tool: it is only effective in debug
    // mode, and a light user has no technical menu at all.
    let is_regular = recs.env().user().call("_is_regular", &[], &Object::new()).await?;
    let Ret::Value(is_regular) = is_regular else {
        return Err(OdooError::internal("res.users._is_regular() did not return a bool"));
    };
    if !debug || !is_regular.is_truthy() {
        let no_one = recs
            .model("ir.model.data")
            .call("_xmlid_to_res_id", &[v!("base.group_no_one")], &vals! {"raise_if_not_found": false})
            .await?;
        if let Ret::Value(no_one) = no_one {
            if let Some(id) = no_one.to_i64() {
                group_ids.remove(&id);
            }
        }
    }

    // retrieve menus with a domain to filter out menus with groups the user
    // does not have. It will be used to determine which ones are visible
    let group_ids_value = Value::from_vec(group_ids.iter().map(|id| v!(*id)).collect::<Vec<_>>());
    let domain = Value::from_vec(vec![
        v!("|"),
        v!(["group_ids", "=", false]),
        v!(["group_ids", "in", group_ids_value]),
    ]);
    let menus = recs
        .with_context(ContextReplace(Object::new()))
        // Don't use 'any' operator in the domain to avoid ir.rule
        .search_fetch(&domain, Some(&["parent_id", "action"]), 0, None, Some("id"))
        .await?
        .sudo(true);

    // take apart menus that have an action
    let mut action_ids_by_model: HashMap<String, Vec<i64>> = HashMap::new();
    for action in menus.mapped("action").await? {
        if !action.is_truthy() {
            continue;
        }
        if let Some((model_name, action_id)) = reference_parse(&action) {
            action_ids_by_model.entry(model_name).or_default().push(action_id);
        }
    }

    let mut existing_actions: HashSet<(String, i64)> = HashSet::new();
    for (model_name, action_ids) in &action_ids_by_model {
        match model_by_type(model_name) {
            // Return existing actions and fetch model name field if exists
            None => {
                let records = recs.env().model(model_name).browse(action_ids.clone()).exists().await?;
                for action in records.iter() {
                    if let Some(id) = action.ids().first().and_then(Id::as_i64) {
                        existing_actions.insert((model_name.clone(), id));
                    }
                }
            }
            Some(model_fname) => {
                let records = recs
                    .env()
                    .model(model_name)
                    .sudo(true)
                    .with_context(vals! {"active_test": false})
                    .search_fetch(
                        &Value::from_vec(vec![v!(["id", "in", action_ids.clone()])]),
                        Some(&[model_fname]),
                        0,
                        None,
                        Some("id"),
                    )
                    .await?;
                if model_name == "ir.actions.server" {
                    // Because it is computed, `search_fetch` doesn't fill the cache for it
                    records.mapped("model_name").await?;
                }
                for action in records.iter() {
                    if let Some(id) = action.ids().first().and_then(Id::as_i64) {
                        existing_actions.insert((model_name.clone(), id));
                    }
                }
            }
        }
    }
    let menu_ids: HashSet<i64> = menus.ids().iter().filter_map(Id::as_i64).collect();
    let mut visible_ids: HashSet<i64> = HashSet::new();
    // process action menus, check whether their action is allowed
    for menu in menus.iter() {
        let action = menu.get("action").await?;
        let Some((action_model, action_id)) = reference_parse(&action) else { continue };
        if !existing_actions.contains(&(action_model.clone(), action_id)) {
            continue;
        }
        // action[model_fname] has been fetched in batch in `exists_actions`
        if let Some(model_fname) = model_by_type(&action_model) {
            let action_model_value = recs
                .env()
                .model(&action_model)
                .browse(vec![Id::Db(action_id)])
                .get(model_fname)
                .await?;
            let model_res = match action_model_value.as_str() {
                Some(model_res) if recs.env().contains_model(model_res) => {
                    Some(recs.env().model(model_res).has_access("read").await?)
                }
                _ => None,
            };
            if !model_res.unwrap_or(false) {
                continue;
            }
        }
        // make menu visible, and its folder ancestors, too
        let mut menu_id = menu.ids().first().and_then(Id::as_i64);
        let mut current = menu;
        while let Some(id) = menu_id {
            if visible_ids.contains(&id) || !menu_ids.contains(&id) {
                break;
            }
            visible_ids.insert(id);
            current = current.recs("parent_id").await?;
            menu_id = current.ids().first().and_then(Id::as_i64).filter(|_| !current.is_empty());
        }
    }

    Ok(visible_ids)
}

method! {
    /// `_visible_menu_ids(self, debug=False)` (ir_ui_menu.py:70): return the
    /// ids of the menu items visible to the user.
    async fn _visible_menu_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let debug: bool = p.get("debug", false)?;
        p.done()?;
        let visible_ids = visible_menu_ids_impl(recs, debug).await?;
        Ok(Ret::Value(Value::from_vec(visible_ids.into_iter().map(|id| v!(id)).collect::<Vec<_>>())))
    }
}

method! {
    /// `_filter_visible_menus(self)` (ir_ui_menu.py:134): filter `self` to
    /// only keep the menu items that should be visible in the menu hierarchy
    /// of the current user. Uses a cache for speeding up the computation.
    async fn _filter_visible_menus(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: request.session.debug if request else False
        let debug = odoo_http::root::request_opt().map_or(false, |request| request.session().debug().is_truthy());
        let visible_ids = recs.call("_visible_menu_ids", &[v!(debug)], &Object::new()).await?;
        let Ret::Value(visible_ids) = visible_ids else {
            return Err(OdooError::internal("_visible_menu_ids() did not return a list of ids"));
        };
        let visible: HashSet<i64> =
            visible_ids.as_slice().unwrap_or(&Vec::new()).iter().filter_map(Value::to_i64).collect();
        let filtered = recs
            .filtered(|menu| {
                let visible = visible.clone();
                Box::pin(async move {
                    Ok(menu.ids().first().and_then(Id::as_i64).is_some_and(|id| visible.contains(&id)))
                })
            })
            .await?;
        Ok(Ret::Records(filtered))
    }
}

method! {
    /// `_compute_display_name(self)` (ir_ui_menu.py:143).
    async fn _compute_display_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for menu in recs.iter() {
            let full_name = get_full_name_value(&menu, 6).await?;
            menu.set("display_name", full_name).await?;
        }
        Ok(Ret::None)
    }
}

/// The `web_icon_data` of a `web_icon` value (the body of
/// `ir.ui.menu.create` / `write`).
async fn web_icon_data_of(recs: &Records, web_icon: Value) -> OdooResult<Value> {
    let data = recs.call("_compute_web_icon_data", &[web_icon], &Object::new()).await?;
    match data {
        Ret::Value(data) => Ok(data),
        _ => Err(OdooError::internal("_compute_web_icon_data() did not return a value")),
    }
}

method! {
    /// `create(self, vals_list)` (ir_ui_menu.py:148).
    async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut new_args = args.to_vec();
        match new_args.first_mut() {
            // a single dict of values, accepted for backward compatibility
            Some(values @ Value::Object(_)) => {
                let mut values = values.clone();
                if let Value::Object(vals) = &mut values {
                    if vals.contains_key("web_icon") {
                        let web_icon = vals.get("web_icon").cloned().unwrap_or(Value::Null);
                        vals.insert("web_icon_data".into(), web_icon_data_of(recs, web_icon).await?);
                    }
                }
                new_args[0] = values;
            }
            Some(Value::Array(vals_list)) => {
                for values in vals_list.iter_mut() {
                    if let Value::Object(vals) = values {
                        if vals.contains_key("web_icon") {
                            let web_icon = vals.get("web_icon").cloned().unwrap_or(Value::Null);
                            vals.insert("web_icon_data".into(), web_icon_data_of(recs, web_icon).await?);
                        }
                    }
                }
            }
            _ => {}
        }
        cx.call_super(recs, &new_args, kwargs).await
    }
}

method! {
    /// `write(self, vals)` (ir_ui_menu.py:154).
    async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut new_args = args.to_vec();
        if let Some(vals) = new_args.first_mut().and_then(Value::as_object_mut) {
            if vals.contains_key("web_icon") {
                let web_icon = vals.get("web_icon").cloned().unwrap_or(Value::Null);
                vals.insert("web_icon_data".into(), web_icon_data_of(recs, web_icon).await?);
            }
        }
        cx.call_super(recs, &new_args, kwargs).await
    }
}

method! {
    /// `_compute_web_icon_data(self, web_icon)` (ir_ui_menu.py:159): returns
    /// the image associated to ``web_icon``.
    ///
    /// :param str web_icon: a comma-separated value string for either:
    ///
    ///   * an image icon: ``f"{module},{path}"``
    ///   * a built icon: ``f"{icon_class},{icon_color},{background_color}"``
    ///
    /// The ``web_icon_data`` computed field uses :meth:`_read_image` for
    /// image web icons, and is ``False`` for built icons.
    async fn _compute_web_icon_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let web_icon: Value = p
            .opt("web_icon")?
            .ok_or_else(|| OdooError::internal("_compute_web_icon_data() missing 1 required positional argument: 'web_icon'"))?;
        p.done()?;
        let parts = web_icon.as_str().map(|s| s.split(',').count());
        if web_icon.is_truthy() && parts == Some(2) {
            return Ok(Ret::Value(read_image_impl(&web_icon)?));
        }
        Ok(Ret::Value(Value::Bool(false)))
    }
}

method! {
    /// `unlink(self)` (ir_ui_menu.py:174): detach children and promote them
    /// to top-level, because it would be unwise to cascade-delete submenus
    /// blindly. We also can't use ondelete=set null because that is not
    /// supported when _parent_store is used (would silently corrupt it).
    /// TODO: ideally we should move them under a generic "Orphans" menu
    /// somewhere?
    async fn unlink(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let ids = Value::from_vec(recs.ids().iter().map(Id::to_value).collect::<Vec<_>>());
        let direct_children = recs
            .with_context(vals! {"active_test": false})
            .search(&Value::from_vec(vec![v!(["parent_id", "in", ids])]), 0, None, None)
            .await?;
        direct_children.write(vals! {"parent_id": false}).await?;

        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `copy(self, default=None)` (ir_ui_menu.py:184): rename the copy with a
    /// ``(n)`` suffix, like the Python source.
    async fn copy(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let ret = cx.call_super(recs, args, kwargs).await?;
        let Ret::Records(new_menus) = ret else {
            return Err(OdooError::internal("copy() did not return a recordset"));
        };
        for new_menu in new_menus.iter() {
            let name = new_menu.get("name").await?.to_string();
            if let Some(captures) = NUMBER_PARENS.captures(&name) {
                let next_num: i64 = captures[1].parse().unwrap_or(0) + 1;
                let new_name = NUMBER_PARENS.replace_all(&name, format!("({next_num})")).to_string();
                new_menu.set("name", new_name).await?;
            } else {
                new_menu.set("name", v!(format!("{name}(1)"))).await?;
            }
        }
        Ok(Ret::Records(new_menus))
    }
}

method! {
    /// `get_user_roots(self)` (ir_ui_menu.py:196): return all root menu ids
    /// visible for the user.
    async fn get_user_roots(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let roots = recs.search(&Value::from_vec(vec![v!(["parent_id", "=", false])]), 0, None, None).await?;
        let filtered = roots.call("_filter_visible_menus", &[], &Object::new()).await?;
        Ok(filtered)
    }
}

method! {
    /// `_load_menus_blacklist(self)` (ir_ui_menu.py:204): overridable
    /// blacklist of menu ids; the base implementation returns none.
    async fn _load_menus_blacklist(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Value(v!([])))
    }
}

method! {
    /// `load_menus_root(self)` (ir_ui_menu.py:209): the root node of the menu
    /// tree of the current user.
    async fn load_menus_root(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let fields: &[&str] = &["name", "sequence", "parent_id", "action", "web_icon_data"];
        let roots_ret = recs.call("get_user_roots", &[], &Object::new()).await?;
        let Ret::Records(menu_roots) = roots_ret else {
            return Err(OdooError::internal("get_user_roots() did not return a recordset"));
        };
        let menu_roots_data: Vec<Object> = if menu_roots.is_empty() {
            Vec::new()
        } else {
            menu_roots.read(Some(fields), "_classic_read").await?
        };

        let all_menu_ids = Value::from_vec(menu_roots.ids().iter().map(Id::to_value).collect::<Vec<_>>());
        let mut menu_root = vals! {
            "id": false,
            "name": "root",
            "parent_id": v!([-1, ""]),
            "children": Value::from_vec(menu_roots_data.iter().cloned().map(Value::Object).collect::<Vec<_>>()),
            "all_menu_ids": all_menu_ids,
        };

        let xmlids = menuitems_xmlids_impl(&menu_roots).await?;
        if let Some(Value::Array(children)) = menu_root.get_mut("children") {
            for menu in children.iter_mut() {
                if let Value::Object(menu) = menu {
                    let id = menu.get("id").and_then(Value::to_i64).unwrap_or_default();
                    let xmlid = xmlids.get(&id).cloned().unwrap_or_default();
                    menu.insert("xmlid".into(), v!(xmlid));
                }
            }
        }
        Ok(Ret::Value(menu_root.into()))
    }
}

method! {
    /// `load_menus(self, debug)` (ir_ui_menu.py:230): the menu tree of the
    /// current user, as a dict keyed by menu id (and ``'root'``).
    async fn load_menus(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let debug: bool = p.opt("debug")?.ok_or_else(|| {
            OdooError::internal("load_menus() missing 1 required positional argument: 'debug'")
        })?;
        p.done()?;
        // Python uses `debug` only through the ormcache key of the decorator
        let _ = debug;
        let blacklist_ret = recs.call("_load_menus_blacklist", &[], &Object::new()).await?;
        let Ret::Value(blacklisted) = blacklist_ret else {
            return Err(OdooError::internal("_load_menus_blacklist() did not return a list"));
        };
        let blacklisted_menu_ids: Vec<i64> =
            blacklisted.as_slice().unwrap_or(&Vec::new()).iter().filter_map(Value::to_i64).collect();
        let searched = recs
            .search_fetch(
                &Value::from_vec(vec![v!(["id", "not in", blacklisted_menu_ids])]),
                Some(&["name", "parent_id", "action", "web_icon"]),
                0,
                None,
                None,
            )
            .await?;
        let visible_ret = searched.call("_filter_visible_menus", &[], &Object::new()).await?;
        let Ret::Records(visible_menus) = visible_ret else {
            return Err(OdooError::internal("_filter_visible_menus() did not return a recordset"));
        };

        // {parent_id: []} / parent_id == False for root menus
        let mut children_dict: HashMap<Option<i64>, Vec<i64>> = HashMap::new();
        for menu in visible_menus.iter() {
            let parent_id = menu.get("parent_id").await?.to_id();
            let menu_id = menu.ids().first().and_then(Id::as_i64).unwrap_or_default();
            children_dict.entry(parent_id).or_default().push(menu_id);
        }

        let mut app_info: HashMap<i64, i64> = HashMap::new();
        // recursively set app ids to related children
        fn set_app_id(
            app_info: &mut HashMap<i64, i64>,
            children_dict: &HashMap<Option<i64>, Vec<i64>>,
            menu_app_id: i64,
            menu_id: i64,
        ) {
            app_info.insert(menu_id, menu_app_id);
            for child_id in children_dict.get(&Some(menu_id)).cloned().unwrap_or_default() {
                set_app_id(app_info, children_dict, menu_app_id, child_id);
            }
        }

        for root_menu_id in children_dict.get(&None).cloned().unwrap_or_default() {
            set_app_id(&mut app_info, &children_dict, root_menu_id, root_menu_id);
        }

        // Filter out menus not related to an app (+ keep root menu), it
        // happens when some parent menu are not visible for group.
        let visible_menus = visible_menus
            .filtered(|menu| {
                let app_info = app_info.clone();
                Box::pin(async move {
                    Ok(menu.ids().first().and_then(Id::as_i64).is_some_and(|id| app_info.contains_key(&id)))
                })
            })
            .await?;

        let xmlids = menuitems_xmlids_impl(&visible_menus).await?;
        let visible_ids = Value::from_vec(visible_menus.ids().iter().map(Id::to_value).collect::<Vec<_>>());
        let icon_attachments = recs
            .model("ir.attachment")
            .sudo(true)
            .search_fetch(
                &Value::from_vec(vec![
                    v!(["res_model", "=", "ir.ui.menu"]),
                    v!(["res_id", "in", visible_ids]),
                    v!(["res_field", "=", "web_icon_data"]),
                ]),
                Some(&["res_id", "raw", "mimetype"]),
                0,
                None,
                Some("res_id"),
            )
            .await?;
        let mut icon_attachments_res_id: HashMap<i64, (Value, Value)> = HashMap::new();
        for attachment in icon_attachments.iter() {
            let res_id = attachment.get("res_id").await?.to_i64().unwrap_or_default();
            let raw = attachment.get("raw").await?;
            let mimetype = attachment.get("mimetype").await?;
            icon_attachments_res_id.insert(res_id, (raw, mimetype));
        }

        let mut menus_dict = Object::new();
        let mut action_ids_by_type: HashMap<String, Vec<i64>> = HashMap::new();
        for menu in visible_menus.iter() {
            let menu_id = menu.ids().first().and_then(Id::as_i64).unwrap_or_default();
            let attachment = icon_attachments_res_id.get(&menu_id);

            let (action_model, action_id) = match reference_parse(&menu.get("action").await?) {
                Some((action_model, action_id)) => {
                    action_ids_by_type.entry(action_model.clone()).or_default().push(action_id);
                    (Value::from(action_model.as_str()), Value::from(action_id))
                }
                None => (Value::Bool(false), Value::Bool(false)),
            };

            let web_icon_data = match attachment {
                // Python: attachment.raw.to_base64()
                Some((raw, _)) => {
                    Value::from(base64::engine::general_purpose::STANDARD.encode(raw.as_binary().unwrap_or(&[])))
                }
                None => Value::Bool(false),
            };
            let web_icon_data_mimetype = attachment.map(|(_, mimetype)| mimetype.clone()).unwrap_or(Value::Bool(false));
            menus_dict.insert(
                menu_id.to_string(),
                vals! {
                    "id": menu_id,
                    "name": menu.get("name").await?,
                    "app_id": app_info.get(&menu_id).copied().unwrap_or_default(),
                    "action_model": action_model,
                    "action_id": action_id,
                    "web_icon": menu.get("web_icon").await?,
                    "web_icon_data": web_icon_data,
                    "web_icon_data_mimetype": web_icon_data_mimetype,
                    "xmlid": xmlids.get(&menu_id).cloned().unwrap_or_default(),
                }
                .into(),
            );
        }

        // prefetch action.path
        for (model_name, action_ids) in &action_ids_by_type {
            recs.env()
                .model(model_name)
                .sudo(true)
                .browse(action_ids.clone())
                .fetch(Some(&["path"]))
                .await?;
        }

        // set children + model_path
        for (menu_id, menu_value) in menus_dict.iter_mut() {
            let Some(menu_dict) = menu_value.as_object_mut() else { continue };
            let action_path = match menu_dict.get("action_model").and_then(Value::as_str) {
                Some(action_model) => {
                    let action_id = menu_dict.get("action_id").and_then(Value::to_i64).unwrap_or_default();
                    recs.env()
                        .model(action_model)
                        .sudo(true)
                        .browse(vec![Id::Db(action_id)])
                        .get("path")
                        .await?
                }
                None => Value::Bool(false),
            };
            menu_dict.insert("action_path".into(), action_path);
            let children = Value::from_vec(
                children_dict
                    .get(&menu_id.parse::<i64>().ok())
                    .cloned()
                    .unwrap_or_default()
                    .into_iter()
                    .map(|id| v!(id))
                    .collect::<Vec<_>>(),
            );
            menu_dict.insert("children".into(), children);
        }

        menus_dict.insert(
            "root".into(),
            vals! {
                "id": false,
                "name": "root",
                "children": Value::from_vec(
                    children_dict
                        .get(&None)
                        .cloned()
                        .unwrap_or_default()
                        .into_iter()
                        .map(|id| v!(id))
                        .collect::<Vec<_>>(),
                ),
            }
            .into(),
        );
        Ok(Ret::Value(menus_dict.into()))
    }
}

/// The body of `_get_menuitems_xmlids` (ir_ui_menu.py:313): the complete
/// names (xmlids) of the menu items, keyed by database id.
async fn menuitems_xmlids_impl(recs: &Records) -> OdooResult<HashMap<i64, String>> {
    let ids = Value::from_vec(recs.ids().iter().map(Id::to_value).collect::<Vec<_>>());
    let menuitems = recs
        .model("ir.model.data")
        .sudo(true)
        .search_fetch(
            &Value::from_vec(vec![v!(["res_id", "in", ids]), v!(["model", "=", "ir.ui.menu"])]),
            Some(&["res_id", "complete_name"]),
            0,
            None,
            None,
        )
        .await?;

    let mut xmlids = HashMap::new();
    for menu in menuitems.iter() {
        let res_id = menu.get("res_id").await?.to_i64().unwrap_or_default();
        let complete_name = menu.get("complete_name").await?.to_string();
        xmlids.insert(res_id, complete_name);
    }
    Ok(xmlids)
}

method! {
    /// `_get_menuitems_xmlids(self)` (ir_ui_menu.py:313): the Python dict is
    /// keyed by int ids; the port returns a dict with the ids as (JSON)
    /// string keys.
    async fn _get_menuitems_xmlids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let xmlids = menuitems_xmlids_impl(recs).await?;
        let result: Object = xmlids
            .into_iter()
            .map(|(res_id, complete_name)| (res_id.to_string(), Value::from(complete_name)))
            .collect();
        Ok(Ret::Value(result.into()))
    }
}
