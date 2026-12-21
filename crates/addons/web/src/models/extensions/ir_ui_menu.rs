//! Port of `odoo/addons/web/models/ir_ui_menu.py` (unit web-extensions).

use std::sync::Arc;
use std::sync::OnceLock;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::method::Method;
use odoo_orm::prelude::*;

/// `ir.ui.menu` extension (`models.Model`, `_inherit = "ir.ui.menu"`).
pub struct IrUiMenu;

impl ModelDef for IrUiMenu {
    fn module(&self) -> &'static str {
        "web"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.ui.menu"])
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("load_web_menus", load_web_menus)]
    }
}

odoo_orm::method! {
    /// `load_web_menus(self, debug)` (ir_ui_menu.py:12): loads all menu items
    /// (all applications and their sub-menus) and processes them to be used
    /// by the webclient. Mainly, it associates with each application (top
    /// level menu) the action of its first child menu that is associated with
    /// an action (recursively), i.e. with the action to execute when the
    /// opening the app.
    ///
    /// :return: the menus (including the images in Base64)
    async fn load_web_menus(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let debug: bool = p.get("debug", false)?;
        p.done()?;

        // menus = self.load_menus(debug)
        let menus = match recs.call("load_menus", &[v!(debug)], &Object::new()).await? {
            Ret::Value(menus) => menus,
            _ => return Err(OdooError::internal("load_menus() did not return a value")),
        };
        let menus = menus
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("load_menus() did not return a dict"))?;
        Ok(Ret::Value(Value::Object(build_web_menus(&menus)?)))
    }
}

/// The regex of the Python source, `re.sub(r'\s/g', "", ...)`: the pattern is
/// a whitespace character followed by the literal `/g` (a JS idiom that
/// survived the port to Python in Odoo), replicated as-is.
fn whitespace_slash_g() -> &'static regex::Regex {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    RE.get_or_init(|| regex::Regex::new(r"\s/g").expect(r"\s/g is a valid regex"))
}

/// The loop of `load_web_menus` (ir_ui_menu.py:23-87), as a pure function of
/// the `load_menus()` result. Python keys `web_menus` with the menu ids (or
/// `'root'`); the port keys with the same ids as strings (the result is
/// JSON-shaped).
fn build_web_menus(menus: &Object) -> OdooResult<Object> {
    let mut web_menus = Object::new();
    for menu in menus.values() {
        // `if not menu['id']`: the special root menu case
        let menu = menu
            .as_object()
            .ok_or_else(|| OdooError::internal("load_web_menus: a menu of load_menus() is not a dict"))?;
        let id = menu.get("id").cloned().unwrap_or(v!(false));
        if !id.is_truthy() {
            let mut root = Object::new();
            root.insert("id".to_string(), v!("root"));
            root.insert("name".to_string(), menu.get("name").cloned().unwrap_or(null));
            root.insert("children".to_string(), menu.get("children").cloned().unwrap_or(null));
            root.insert("appID".to_string(), v!(false));
            root.insert("xmlid".to_string(), v!(""));
            root.insert("actionID".to_string(), v!(false));
            root.insert("actionModel".to_string(), v!(false));
            root.insert("actionPath".to_string(), v!(false));
            root.insert("webIcon".to_string(), null);
            root.insert("webIconData".to_string(), null);
            root.insert("webIconDataMimetype".to_string(), null);
            root.insert("backgroundImage".to_string(), menu.get("backgroundImage").cloned().unwrap_or(null));
            web_menus.insert("root".to_string(), Value::Object(root));
            continue;
        }

        let mut action_id = menu.get("action_id").cloned().unwrap_or(v!(false));
        let mut action_model = menu.get("action_model").cloned().unwrap_or(v!(false));
        let mut action_path = menu.get("action_path").cloned().unwrap_or(v!(false));
        let mut web_icon = menu.get("web_icon").cloned().unwrap_or(v!(false));
        let mut web_icon_data = menu.get("web_icon_data").cloned().unwrap_or(v!(false));

        // `if menu['id'] == menu['app_id']`: it's an app, take the action of
        // the first (sub)child having one defined
        let app_id = menu.get("app_id").cloned().unwrap_or(v!(false));
        if id.py_eq(&app_id) {
            // child = menu
            // while child and not action_id:
            //     action_id = child['action_id']; ...
            //     child = menus[child['children'][0]] if child['children'] else False
            let mut child_id = Some(id.clone());
            while let Some(current_id) = child_id {
                let current = menus
                    .get(&current_id.to_string())
                    .and_then(Value::as_object)
                    .ok_or_else(|| OdooError::internal(format!(
                        "load_web_menus: child menu {current_id} is not in the menus dict"
                    )))?;
                if action_id.is_truthy() {
                    break;
                }
                action_id = current.get("action_id").cloned().unwrap_or(v!(false));
                action_model = current.get("action_model").cloned().unwrap_or(v!(false));
                action_path = current.get("action_path").cloned().unwrap_or(v!(false));
                // child = menus[child['children'][0]] if child['children'] else False
                child_id = current
                    .get("children")
                    .and_then(Value::as_slice)
                    .and_then(|children| children.first())
                    .cloned();
            }

            // webIcon = menu.get('web_icon', ''); webIconlist = webIcon and webIcon.split(',')
            let web_icon_str = menu.get("web_icon").and_then(Value::as_str).unwrap_or("");
            let web_icon_list: Vec<&str> = if web_icon_str.is_empty() {
                Vec::new()
            } else {
                web_icon_str.split(',').collect()
            };
            let mut icon: Option<String> = None;
            let mut color: Option<String> = None;
            let mut background_color: Option<String> = None;
            if !web_icon_list.is_empty() {
                if web_icon_list.len() >= 2 {
                    icon = Some(web_icon_list[0].to_string());
                    color = Some(web_icon_list[1].to_string());
                }
                if web_icon_list.len() == 3 {
                    background_color = Some(web_icon_list[2].to_string());
                }
            }

            if menu.get("web_icon_data").is_some_and(Value::is_truthy) {
                let mimetype = menu.get("web_icon_data_mimetype").cloned().unwrap_or(null);
                let data = menu.get("web_icon_data").cloned().unwrap_or(null);
                let data_uri = format!("data:{};base64,{}", mimetype, data);
                web_icon_data = Value::from(whitespace_slash_g().replace_all(&data_uri, "").to_string());
            } else if background_color.is_some() {
                // Could split in three parts?
                web_icon = Value::from(
                    [
                        icon.clone().unwrap_or_default(),
                        color.clone().unwrap_or_default(),
                        background_color.clone().expect("checked above"),
                    ]
                    .join(","),
                );
            } else {
                web_icon_data = v!("/web/static/img/default_icon_app.png");
            }
        }

        let key = id.to_string();
        let mut entry = Object::new();
        entry.insert("id".to_string(), id);
        entry.insert("name".to_string(), menu.get("name").cloned().unwrap_or(null));
        entry.insert("children".to_string(), menu.get("children").cloned().unwrap_or(null));
        entry.insert("appID".to_string(), menu.get("app_id").cloned().unwrap_or(null));
        entry.insert("xmlid".to_string(), menu.get("xmlid").cloned().unwrap_or(null));
        entry.insert("actionID".to_string(), action_id);
        entry.insert("actionModel".to_string(), action_model);
        entry.insert("actionPath".to_string(), action_path);
        entry.insert("webIcon".to_string(), web_icon);
        entry.insert("webIconData".to_string(), web_icon_data);
        entry.insert(
            "webIconDataMimetype".to_string(),
            menu.get("web_icon_data_mimetype").cloned().unwrap_or(null),
        );
        web_menus.insert(key, Value::Object(entry));
    }
    Ok(web_menus)
}

/// The classes of this file, for `extensions::defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(IrUiMenu)]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `load_menus()` shaped result: one app (menu 1) with one submenu
    /// (menu 2) holding the action, plus the root menu.
    fn menus() -> Object {
        let parse = Value::from_json(serde_json::json!({
            "root": {"id": false, "name": "root", "children": [1]},
            "1": {
                "id": 1, "name": "App", "app_id": 1, "action_model": false,
                "action_id": false, "action_path": false,
                "web_icon": "base,myapp,1", "web_icon_data": false,
                "web_icon_data_mimetype": false, "xmlid": "base.menu_app",
                "children": [2],
            },
            "2": {
                "id": 2, "name": "Sub", "app_id": 1,
                "action_model": "ir.actions.act_window", "action_id": 5,
                "action_path": "/action-5", "web_icon": false,
                "web_icon_data": false, "web_icon_data_mimetype": false,
                "xmlid": "", "children": [],
            },
        }));
        parse.as_object().cloned().unwrap()
    }

    #[test]
    fn test_root_menu_entry() {
        let web_menus = build_web_menus(&menus()).unwrap();
        let root = web_menus.get("root").unwrap();
        assert_eq!(root.get("id").unwrap(), &v!("root"));
        assert_eq!(root.get("name").unwrap(), &v!("root"));
        assert_eq!(root.get("children").unwrap(), &v!([1]));
        assert_eq!(root.get("appID").unwrap(), &v!(false));
        assert_eq!(root.get("xmlid").unwrap(), &v!(""));
        assert_eq!(root.get("actionID").unwrap(), &v!(false));
        assert_eq!(root.get("actionModel").unwrap(), &v!(false));
        assert_eq!(root.get("actionPath").unwrap(), &v!(false));
        assert!(root.get("webIcon").unwrap().is_null());
        assert!(root.get("webIconData").unwrap().is_null());
        assert!(root.get("webIconDataMimetype").unwrap().is_null());
        assert!(root.get("backgroundImage").unwrap().is_null());
    }

    #[test]
    fn test_app_takes_the_action_of_its_first_child_with_one() {
        let web_menus = build_web_menus(&menus()).unwrap();
        // the app (menu 1) has no action of its own: it inherits the action of
        // its first (sub)child having one, recursively
        let app = web_menus.get("1").unwrap();
        assert_eq!(app.get("actionID").unwrap(), &v!(5));
        assert_eq!(app.get("actionModel").unwrap(), &v!("ir.actions.act_window"));
        assert_eq!(app.get("actionPath").unwrap(), &v!("/action-5"));
        assert_eq!(app.get("appID").unwrap(), &v!(1));
        assert_eq!(app.get("xmlid").unwrap(), &v!("base.menu_app"));
        // web_icon "base,myapp,1" split in three parts, no icon data: the
        // `elif backgroundColor is not None` branch keeps the icon
        assert_eq!(app.get("webIcon").unwrap(), &v!("base,myapp,1"));
        // falsy web_icon_data is left as it is (no default icon when the icon
        // has a background color)
        assert_eq!(app.get("webIconData").unwrap(), &v!(false));
        // the submenu keeps its own action
        let sub = web_menus.get("2").unwrap();
        assert_eq!(sub.get("actionID").unwrap(), &v!(5));
        assert_eq!(sub.get("appID").unwrap(), &v!(1));
    }

    #[test]
    fn test_app_without_action_and_without_background_color() {
        let mut app = menus();
        // no background color in the icon, and no submenu with an action
        let app_entry = app.get_mut("1").unwrap();
        app_entry.insert("web_icon".to_string(), v!("base,myapp"));
        app_entry.insert("children".to_string(), v!([]));
        let web_menus = build_web_menus(&app).unwrap();
        let app_entry = web_menus.get("1").unwrap();
        // no action found anywhere in the chain
        assert_eq!(app_entry.get("actionID").unwrap(), &v!(false));
        // icon split in two parts and no data: the default icon is used
        assert_eq!(app_entry.get("webIcon").unwrap(), &v!("base,myapp"));
        assert_eq!(app_entry.get("webIconData").unwrap(), &v!("/web/static/img/default_icon_app.png"));
    }

    #[test]
    fn test_app_icon_data_gets_the_data_uri() {
        let mut app = menus();
        let app_entry = app.get_mut("1").unwrap();
        app_entry.insert("web_icon_data".to_string(), v!("aBc+/="));
        app_entry.insert("web_icon_data_mimetype".to_string(), v!("image/png"));
        let web_menus = build_web_menus(&app).unwrap();
        let app_entry = web_menus.get("1").unwrap();
        // `data:%s;base64,%s`, then `re.sub(r'\s/g', "", ...)`: the pattern is
        // a whitespace followed by the literal '/g' — kept as-is
        assert_eq!(
            app_entry.get("webIconData").unwrap(),
            &v!("data:image/png;base64,aBc+/=")
        );
    }

    #[test]
    fn test_whitespace_slash_g_regex() {
        // the Python `r'\s/g'` removes a whitespace followed by the literal
        // "/g"; nothing else
        assert_eq!(whitespace_slash_g().replace_all("a /g b", "").to_string(), "a b");
        assert_eq!(whitespace_slash_g().replace_all("a b/g c", "").to_string(), "a b/g c");
        assert_eq!(whitespace_slash_g().replace_all("a\t/g", "").to_string(), "a");
    }
}
