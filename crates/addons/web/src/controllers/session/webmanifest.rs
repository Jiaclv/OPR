//! Port of `odoo/addons/web/controllers/webmanifest.py` (unit web-ctl-session).
//!
//! The `WebManifest` controller: the PWA manifest, the service worker, the
//! offline page and the scoped-app pages/icons/manifests. `Manifest.for_addon`
//! is `odoo_modules::module::manifest_for_addon` and `mimetypes.guess_type`
//! is the `mime_guess` crate (the closest database to the stdlib mimetypes).

use std::io::Read as _;

use odoo::prelude::*;
use odoo_http::requestlib::{url_encode, Request};
use odoo_http::root;
use odoo_http::routing_map::{Auth, Readonly, Route, RouteArgs, RouteType};
use odoo_orm::identifiers::Id;
use odoo_orm::records::Records;

use super::{
    make_json_response_with_headers, make_response_with_headers, render_template, required_string,
    ret_records, ret_value,
};
use super::utils::unquote;

/// `mimetypes.guess_type(filename)[0]`: the mimetype from the filename
/// extension, `None` when unknown (`mime_guess::from_path(..).first_raw()` —
/// the empty string is the port's `None`, the callers apply the Python
/// `or 'image/png'` fallback around it).
fn guess_type(filename: &str) -> String {
    mime_guess::from_path(filename)
        .first_raw()
        .unwrap_or_default()
        .to_string()
}

/// `_get_shortcuts()`: the manifest shortcuts, one per installed module that
/// has a menu root with an `ir.model.data` record.
async fn _get_shortcuts() -> OdooResult<Vec<Object>> {
    let request = root::request();
    let env = request.env()?;
    let module_names = ["mail", "crm", "project", "project_todo"];
    let module_names_value = Value::from_vec(module_names.iter().map(|name| Value::from(*name)).collect::<Vec<_>>());
    let searched: OdooResult<Records> = super::records_search(
        &env.model("ir.module.module"),
        v!([
            v!(["state", "=", "installed"]),
            v!(["name", "in", module_names_value.clone()]),
        ]),
        0,
        None,
        None,
    )
    .await;
    let module_ids = match searched {
        Ok(module_ids) => module_ids,
        // except AccessError: return []
        Err(e) if matches!(e, OdooError::AccessError(_)) => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    // `.sorted(key=lambda r: module_names.index(r["name"]))` — `index`
    // raises a `ValueError` for a name outside the list (cannot happen after
    // the `name in module_names` search leaf, the error keeps the shape).
    let mut order: Vec<(usize, Id)> = Vec::with_capacity(module_ids.len());
    for (position, record) in module_ids.iter().enumerate() {
        let name = record.get("name").await?;
        let name = name.as_str().ok_or_else(|| OdooError::internal("module name is not a string"))?;
        let index = module_names
            .iter()
            .position(|module_name| *module_name == name)
            .ok_or_else(|| OdooError::internal(format!("ValueError: {name:?} is not in list")))?;
        order.push((index, module_ids.ids()[position].clone()));
    }
    order.sort_by_key(|(index, _)| *index);
    let module_ids = module_ids.browse(order.into_iter().map(|(_, id)| id).collect::<Vec<_>>());

    let menu_roots = ret_records(env.model("ir.ui.menu").call("get_user_roots", &[], &Object::new()).await?)?;
    let menu_root_ids: Vec<Value> = menu_roots.ids().iter().map(Id::to_value).collect();
    let datas = super::records_search(
        &env.model("ir.model.data").sudo(true),
        v!([
            v!(["model", "=", "ir.ui.menu"]),
            v!(["res_id", "in", Value::from_vec(menu_root_ids)]),
            v!(["module", "in", module_names_value]),
        ]),
        0,
        None,
        None,
    )
    .await?;

    let mut shortcuts: Vec<Object> = Vec::new();
    for module in module_ids.iter() {
        let module_name = module.get("name").await?;
        // data = datas.filtered(lambda res: res.module == module.name)
        let data = super::records_filtered(&datas, |res| {
            let module_name = module_name.clone();
            Box::pin(async move { Ok(res.get("module").await?.py_eq(&module_name)) })
        })
        .await?;
        if !data.is_empty() {
            // '/odoo?menu_id=%s' % data.mapped('res_id')[0]
            let menu_id = super::records_mapped(&data, "res_id")
                .await?
                .into_iter()
                .next()
                .ok_or_else(|| OdooError::internal("IndexError: list index out of range"))?;
            let icon = module.get("icon").await?;
            // 'type': mimetypes.guess_type(module.icon)[0] or 'image/png'
            let mimetype = guess_type(&icon.to_string());
            let mimetype = if mimetype.is_empty() { "image/png".to_string() } else { mimetype };
            shortcuts.push(vals! {
                "name": module.get("display_name").await?,
                "url": format!("/odoo?menu_id={menu_id}"),
                "description": module.get("summary").await?,
                "icons": v!([v!({
                    "sizes": "100x100",
                    "src": icon,
                    "type": mimetype,
                })]),
            });
        }
    }
    Ok(shortcuts)
}

/// `_get_webmanifest()`: the manifest of the backend web application.
async fn _get_webmanifest() -> OdooResult<Object> {
    let request = root::request();
    let env = request.env()?;
    let web_app_name = ret_value(
        env.model("ir.config_parameter")
            .sudo(true)
            .call("get_str", &[Value::from("web.web_app_name")], &Object::new())
            .await?,
    )?;
    let web_app_name = if web_app_name.is_truthy() { web_app_name.to_string() } else { "Odoo".to_string() };
    let mut manifest = vals! {
        "name": web_app_name,
        "scope": "/odoo",
        "start_url": "/odoo",
        "display": "standalone",
        "background_color": "#714B67",
        "theme_color": "#714B67",
        "prefer_related_applications": false,
    };
    let icon_sizes = ["192x192", "512x512"];
    let icons: Vec<Value> = icon_sizes
        .iter()
        .map(|size| {
            v!({
                "src": format!("/web/static/img/odoo-icon-{size}.png"),
                "sizes": *size,
                "type": "image/png",
            })
        })
        .collect();
    manifest.insert("icons".into(), Value::from(icons));
    manifest.insert("shortcuts".into(), Value::from_vec(_get_shortcuts().await?));
    if _has_share_target() {
        manifest.insert(
            "share_target".into(),
            v!({
                "action": "/odoo?share_target=trigger",
                "method": "POST",
                "enctype": "multipart/form-data",
                "params": v!({
                    "title": "title",
                    "text": "text",
                    "url": "url",
                    "files": v!([
                        v!({"name": "externalMedia", "accept": v!(["image/*", "video/*", "application/*"])}),
                    ]),
                })
            }),
        );
    }
    Ok(manifest)
}

/// `WebManifest.webmanifest()` — `/web/manifest.webmanifest` (`type='http'`,
/// `auth='public'`, `methods=['GET']`, `readonly=True`).
///
/// Returns a WebManifest describing the metadata associated with a web application.
/// Using this metadata, user agents can provide developers with means to create user
/// experiences that are more comparable to that of a native application.
async fn webmanifest(req: &Request, _args: RouteArgs) -> OdooResult<odoo_http::response::Response> {
    let manifest = _get_webmanifest().await?;
    make_json_response_with_headers(req, &Value::Object(manifest), &[("Content-Type", "application/manifest+json")]).await
}

/// `WebManifest.service_worker()` — `/web/service-worker.js` (`type='http'`,
/// `auth='public'`, `methods=['GET']`, `readonly=True`).
async fn service_worker(req: &Request, _args: RouteArgs) -> OdooResult<odoo_http::response::Response> {
    let content = _get_service_worker_content()?;
    make_response_with_headers(
        req,
        content,
        &[("Content-Type", "text/javascript"), ("Service-Worker-Allowed", "/odoo")],
        200,
    )
    .await
}

/// `_get_service_worker_content()`: returns a ServiceWorker javascript file
/// scoped for the backend (aka. '/odoo').
fn _get_service_worker_content() -> OdooResult<String> {
    let mut t_file = odoo_tools::misc::file_open("web/static/src/service_worker.js", "r", &[], &[])?;
    let mut body = String::new();
    t_file.read_to_string(&mut body)?;
    Ok(body)
}

/// `_icon_path()`.
fn _icon_path() -> &'static str {
    "web/static/img/odoo-icon-192x192.png"
}

/// `WebManifest.offline()` — `/odoo/offline` (`type='http'`, `auth='public'`,
/// `methods=['GET']`, `readonly=True`).
///
/// Returns the offline page delivered by the service worker
async fn offline(req: &Request, _args: RouteArgs) -> OdooResult<odoo_http::response::Response> {
    let mut f = odoo_tools::misc::file_open(_icon_path(), "rb", &[], &[])?;
    let mut icon = Vec::new();
    f.read_to_end(&mut icon)?;
    // `request.render('web.webclient_offline', {'odoo_icon': icon})` — the
    // Python `BinaryBytes` is the port's binary value.
    render_template(req, "web.webclient_offline", Some(vals! {"odoo_icon": Value::binary(icon)})).await
}

/// `WebManifest.scoped_app(app_id, path='', app_name='')` — `/scoped_app`
/// (`type='http'`, `auth='public'`, `methods=['GET']`).
///
/// Returns the app shortcut page to install the app given in parameters
async fn scoped_app(req: &Request, args: RouteArgs) -> OdooResult<odoo_http::response::Response> {
    let params = &args.kwargs;
    let app_id = required_string(params, "app_id", "scoped_app")?;
    let path_param = params.get("path").and_then(Value::as_str).unwrap_or("");
    let app_name_param = params.get("app_name").and_then(Value::as_str).unwrap_or("");
    let app_name = if app_name_param.is_empty() {
        _get_scoped_app_name(&app_id).await?
    } else {
        unquote(app_name_param)
    };
    let path = format!("/{}", unquote(path_param));
    let mut query = Object::new();
    query.insert("app_id".into(), Value::from(app_id.clone()));
    query.insert("path".into(), Value::from(path.clone()));
    query.insert("app_name".into(), Value::from(app_name.clone()));
    let scoped_app_values = vals! {
        "app_id": app_id,
        "apple_touch_icon": "/web/static/img/odoo-icon-ios.png",
        "app_name": app_name,
        "path": path,
        "safe_manifest_url": format!("/web/manifest.scoped_app_manifest?{}", url_encode(&query)),
    };
    render_template(req, "web.webclient_scoped_app", Some(scoped_app_values)).await
}

/// `WebManifest.scoped_app_icon_png(app_id, add_padding=False)` —
/// `/scoped_app_icon_png` (`type='http'`, `auth='public'`, `methods=['GET']`).
///
/// Returns an app icon created with a fixed size in PNG. It is required for Safari PWAs
async fn scoped_app_icon_png(req: &Request, args: RouteArgs) -> OdooResult<odoo_http::response::Response> {
    let params = &args.kwargs;
    let app_id = required_string(params, "app_id", "scoped_app_icon_png")?;
    let add_padding = params.get("add_padding").cloned().unwrap_or(Value::Bool(false)).is_truthy();
    // To begin, we take the first icon available for the app
    let app_icon = _get_scoped_app_icons(&app_id)?
        .into_iter()
        .next()
        .ok_or_else(|| OdooError::internal("IndexError: list index out of range"))?;
    let app_icon_type = app_icon.get("type").and_then(Value::as_str).unwrap_or_default().to_string();
    let icon_src: String;
    if app_icon_type == "image/svg+xml" {
        // We don't handle SVG images here, let's look for the module icon if possible
        // manifest = modules.Manifest.for_addon(app_id, display_warning=False)
        // add_padding = True
        // if manifest and manifest['icon']: icon_src = manifest['icon']
        // else: icon_src = f"/{self._icon_path()}"
        let manifest = odoo_modules::module::manifest_for_addon(&app_id, false)?;
        let manifest_icon = match &manifest {
            Some(manifest) => manifest.get("icon").ok().filter(|icon| icon.is_truthy()),
            None => None,
        };
        icon_src = match manifest_icon {
            Some(icon) => icon.to_string(),
            None => format!("/{}", _icon_path()),
        };
        // Python: `add_padding = True` — the value is unused afterwards (the
        // SVG branch always generates the PNG below); the binding is dropped.
    } else {
        icon_src = app_icon.get("src").and_then(Value::as_str).unwrap_or_default().to_string();
        if !add_padding {
            // A valid icon is explicitly provided, we can use it directly
            return req.redirect(&icon_src, 303, true).await;
        }
    }

    // Now that we have the image source, we can generate a PNG image
    let mut file = odoo_tools::misc::file_open(icon_src.strip_prefix('/').unwrap_or(&icon_src), "rb", &[], &[])?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    // image_process(file.read(), size=(180, 180), expand=True, colorize=(255, 255, 255), padding=16)
    let image = odoo_tools::image::image_process(&bytes, (180, 180), false, 0, true, "", Some(Some([255, 255, 255])), "", 16)?;
    // a `None` image makes an empty body (`make_response(None)` in Python)
    make_response_with_headers(req, image.unwrap_or_default(), &[("Content-Type", "image/png")], 200).await
}

/// `WebManifest.scoped_app_manifest(app_id, path, app_name='')` —
/// `/web/manifest.scoped_app_manifest` (`type='http'`, `auth='public'`,
/// `methods=['GET']`).
///
/// Returns a WebManifest dedicated to the scope of the given app. A custom scope and start
/// url are set to make sure no other installed PWA can overlap the scope (e.g. /odoo)
async fn scoped_app_manifest(req: &Request, args: RouteArgs) -> OdooResult<odoo_http::response::Response> {
    let params = &args.kwargs;
    let app_id = required_string(params, "app_id", "scoped_app_manifest")?;
    let path_param = required_string(params, "path", "scoped_app_manifest")?;
    let app_name_param = params.get("app_name").and_then(Value::as_str).unwrap_or("");
    let path = unquote(&path_param);
    let app_name = if app_name_param.is_empty() {
        _get_scoped_app_name(&app_id).await?
    } else {
        unquote(app_name_param)
    };
    let mut webmanifest = Object::new();
    webmanifest.insert("icons".into(), Value::from_vec(_get_scoped_app_icons(&app_id)?));
    webmanifest.insert("name".into(), Value::from(app_name));
    webmanifest.insert("scope".into(), Value::from(path.clone()));
    webmanifest.insert("start_url".into(), Value::from(path));
    webmanifest.insert("display".into(), Value::from("standalone"));
    webmanifest.insert("background_color".into(), Value::from("#714B67"));
    webmanifest.insert("theme_color".into(), Value::from("#714B67"));
    webmanifest.insert("prefer_related_applications".into(), Value::Bool(false));
    webmanifest.insert("shortcuts".into(), Value::from_vec(_get_scoped_app_shortcuts(&app_id)));
    make_json_response_with_headers(req, &Value::Object(webmanifest), &[("Content-Type", "application/manifest+json")]).await
}

/// `_get_scoped_app_shortcuts(app_id)`.
fn _get_scoped_app_shortcuts(app_id: &str) -> Vec<Object> {
    let _ = app_id;
    Vec::new()
}

/// `_get_scoped_app_name(app_id)`: the name of the addon's manifest, or the
/// addon name itself.
async fn _get_scoped_app_name(app_id: &str) -> OdooResult<String> {
    // manifest = modules.Manifest.for_addon(app_id, display_warning=False)
    // if manifest: return manifest['name']
    // return app_id
    let manifest = odoo_modules::module::manifest_for_addon(app_id, false)?;
    match manifest {
        Some(manifest) => Ok(manifest.get("name")?.to_string()),
        None => Ok(app_id.to_string()),
    }
}

/// `_get_scoped_app_icons(app_id)`: the icon entry of the scoped app — the
/// addon description icon when it exists, the Odoo icon otherwise.
fn _get_scoped_app_icons(app_id: &str) -> OdooResult<Vec<Object>> {
    let icon_svg = format!("{app_id}/static/description/icon.svg");
    // try: file_path(f'{app_id}/static/description/icon.svg') ... except
    // FileNotFoundError: src = self._icon_path() — `file_path` reports the
    // not-found case with an internal error (the shape of the port's
    // `OdooError`), any other failure falls back the same way.
    let src = match odoo_tools::misc::file_path(&icon_svg, &[], &[], true) {
        Ok(_) => icon_svg,
        Err(_) => _icon_path().to_string(),
    };
    // 'type': mimetypes.guess_type(src)[0] or 'image/png'
    let mimetype = guess_type(&src);
    let mimetype = if mimetype.is_empty() { "image/png".to_string() } else { mimetype };
    Ok(vec![vals! {
        "src": format!("/{src}"),
        "sizes": "any",
        "type": mimetype,
    }])
}

/// `_has_share_target()`.
fn _has_share_target() -> bool {
    false
}

/// The routes of `webmanifest.py`, in declaration order.
pub fn defs() -> Vec<Route> {
    vec![
        // @http.route('/web/manifest.webmanifest', type='http', auth='public', methods=['GET'], readonly=True)
        Route {
            path: "/web/manifest.webmanifest",
            methods: &["GET"],
            type_: RouteType::Http,
            auth: Auth::Public,
            csrf: None,
            readonly: Readonly::Fixed(true),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: http_handler!(webmanifest),
        },
        // @http.route('/web/service-worker.js', type='http', auth='public', methods=['GET'], readonly=True)
        Route {
            path: "/web/service-worker.js",
            methods: &["GET"],
            type_: RouteType::Http,
            auth: Auth::Public,
            csrf: None,
            readonly: Readonly::Fixed(true),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: http_handler!(service_worker),
        },
        // @http.route('/odoo/offline', type='http', auth='public', methods=['GET'], readonly=True)
        Route {
            path: "/odoo/offline",
            methods: &["GET"],
            type_: RouteType::Http,
            auth: Auth::Public,
            csrf: None,
            readonly: Readonly::Fixed(true),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: http_handler!(offline),
        },
        // @http.route('/scoped_app', type='http', auth='public', methods=['GET'])
        Route {
            path: "/scoped_app",
            methods: &["GET"],
            type_: RouteType::Http,
            auth: Auth::Public,
            csrf: None,
            // the default of the decorator for auth='public'
            readonly: Readonly::Fixed(false),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: http_handler!(scoped_app),
        },
        // @http.route('/scoped_app_icon_png', type='http', auth='public', methods=['GET'])
        Route {
            path: "/scoped_app_icon_png",
            methods: &["GET"],
            type_: RouteType::Http,
            auth: Auth::Public,
            csrf: None,
            readonly: Readonly::Fixed(false),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: http_handler!(scoped_app_icon_png),
        },
        // @http.route('/web/manifest.scoped_app_manifest', type='http', auth='public', methods=['GET'])
        Route {
            path: "/web/manifest.scoped_app_manifest",
            methods: &["GET"],
            type_: RouteType::Http,
            auth: Auth::Public,
            csrf: None,
            readonly: Readonly::Fixed(false),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: http_handler!(scoped_app_manifest),
        },
    ]
}
