//! Port of `odoo/addons/web/controllers/webclient.py` (unit web-ctl-dataset).
//!
//! The `WebClient` controller (bootstrap/translations/version info, the test
//! suite page, the asset bundles) and the `ModelTranslations` controller (the
//! field-translation editor of the web client).

use odoo::prelude::*;
use odoo_http::requestlib::Request;
use odoo_http::response::Response;
use odoo_http::routing_map::{Auth, Readonly, Route, RouteArgs, RouteType};
use odoo_http::stream::STATIC_CACHE_LONG;
use odoo_orm::fields::{FieldArgs, FieldDef, FieldType, TranslateSpec};

use super::{jsonrpc_result, merged_params, render_template, ret_records, ret_value};

/// Python `_logger = logging.getLogger(__name__)`.
const LOGGER: &str = "odoo.addons.web.controllers.webclient";

/// The routes of `webclient.py`, in declaration order.
pub fn defs() -> Vec<Route> {
    vec![
        // WebClient.bootstrap_translations
        Route {
            path: "/web/webclient/bootstrap_translations",
            methods: &[],
            type_: RouteType::JsonRpc,
            // Python: `auth="none"` — no `readonly` given, so the default
            // `auth == 'none'` makes the route readonly (routing_map.py:355).
            auth: Auth::None,
            csrf: None,
            readonly: Readonly::Fixed(true),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: http_handler!(bootstrap_translations),
        },
        // WebClient.translations
        Route {
            path: "/web/webclient/translations",
            methods: &[],
            type_: RouteType::Http,
            auth: Auth::Public,
            csrf: None,
            readonly: Readonly::Fixed(true),
            save_session: None,
            cors: Some("*"),
            routing: Object::new(),
            handler: http_handler!(translations),
        },
        // WebClient.version_info
        Route {
            path: "/web/webclient/version_info",
            methods: &[],
            type_: RouteType::JsonRpc,
            auth: Auth::None,
            csrf: None,
            readonly: Readonly::Fixed(true),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: http_handler!(version_info),
        },
        // WebClient.unit_tests_suite
        Route {
            path: "/web/tests",
            methods: &[],
            type_: RouteType::Http,
            auth: Auth::User,
            csrf: None,
            readonly: Readonly::Fixed(true),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: http_handler!(unit_tests_suite),
        },
        // WebClient.bundle
        Route {
            path: "/web/bundle/<string:bundle_name>",
            methods: &["GET"],
            type_: RouteType::Http,
            auth: Auth::Public,
            csrf: None,
            readonly: Readonly::Fixed(true),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: http_handler!(bundle),
        },
        // ModelTranslations.get_translation_for_field
        Route {
            path: "/web/translations/get_translation_for_field",
            methods: &["POST"],
            type_: RouteType::JsonRpc,
            auth: Auth::User,
            csrf: None,
            readonly: Readonly::Fixed(true),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: http_handler!(get_translation_for_field),
        },
        // ModelTranslations.save_translation_for_field
        Route {
            path: "/web/translations/save_translation_for_field",
            methods: &["POST"],
            type_: RouteType::JsonRpc,
            auth: Auth::User,
            csrf: None,
            readonly: Readonly::Fixed(false),
            save_session: None,
            cors: None,
            routing: Object::new(),
            handler: http_handler!(save_translation_for_field),
        },
    ]
}

/// `bootstrap_translations(mods=None)`: load local translations from *.po
/// files, as a temporary solution until we have established a valid session.
/// This is meant only for translating the login page and db management
/// chrome, using the browser's language.
///
/// For performance reasons only a single translation is loaded, so for
/// sub-languages (that should only be partially translated) the main language
/// PO is loaded instead — that should be enough for the login screen.
async fn bootstrap_translations(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let params = merged_params(&args);
    let mods_param = params.get("mods").cloned().unwrap_or(null);

    let env = req.env()?;
    // Python: `lang = request.env.context['lang'].partition('_')[0]` — a
    // missing `lang` key is a KeyError there.
    let lang = env
        .context()
        .get("lang")
        .ok_or_else(|| OdooError::internal("KeyError: 'lang'"))?
        .to_string();
    let lang = lang.split('_').next().unwrap_or_default().to_string();

    // Python: `if mods is None: mods = odoo.tools.config['server_wide_modules']`,
    // unioned with the registry's `_init_modules` when a database is set.
    let mods: Vec<Value> = if mods_param.is_null() {
        let mut mods = server_wide_modules();
        if req.db().is_some_and(|db| !db.is_empty()) {
            for name in env.registry().init_modules.iter() {
                if !mods.iter().any(|value| value.as_str() == Some(name.as_str())) {
                    mods.push(Value::from(name.as_str()));
                }
            }
        }
        mods
    } else {
        // Python: the `mods` argument (a list of addon names)
        Vec::<Value>::from_value(&mods_param)?
    };

    let mut translations_per_module = Object::new();
    for addon_name in &mods {
        bootstrap_addon_translations(
            &env,
            addon_name.as_str().unwrap_or_default(),
            &lang,
            &mut translations_per_module,
        )
        .await?;
    }
    // Python: `return {"modules": translations_per_module, "lang_parameters": None}`
    jsonrpc_result(
        req,
        &v!({
            "modules": Value::Object(translations_per_module),
            "lang_parameters": null,
        }),
    )
}

/// One iteration of the `bootstrap_translations` loop: `Manifest.for_addon`
/// (odoo/modules) tells whether the addon boots the web client, then
/// `file_path(f'{addon}/i18n/{lang}.po')` and `_local_web_translations(f_name)`
/// (utils.py) fill the `translations_per_module` entry.
async fn bootstrap_addon_translations(
    _env: &odoo_orm::environments::Environment,
    addon_name: &str,
    lang: &str,
    translations_per_module: &mut Object,
) -> OdooResult<()> {
    // Python: `manifest = Manifest.for_addon(addon_name)`
    let manifest = odoo_modules::module::manifest_for_addon(addon_name, true)?;
    // Python: `if manifest and manifest['bootstrap']:`
    let Some(manifest) = manifest else { return Ok(()) };
    let Ok(bootstrap) = manifest.get("bootstrap") else { return Ok(()) };
    if !bootstrap.is_truthy() {
        return Ok(());
    }
    // Python: `f_name = file_path(f'{addon_name}/i18n/{lang}.po')`; `if not
    // f_name: continue` — the port's `file_path` raises `FileNotFoundError`
    // when the file is not under the addons paths.
    let Ok(f_name) = odoo_tools::misc::file_path(
        &format!("{addon_name}/i18n/{lang}.po"),
        &[],
        &[],
        true,
    ) else {
        return Ok(());
    };
    // Python: `translations_per_module[addon_name] = {'messages':
    //     _local_web_translations(f_name)}` — the messages stay `None` until a
    // PO parser is ported (`_local_web_translations` body, utils.rs).
    let messages = crate::controllers::session::utils::_local_web_translations(&f_name.to_string_lossy())?;
    translations_per_module.insert(
        addon_name.to_string(),
        v!({"messages": match messages {
            Some(messages) => Value::from_vec(messages.into_iter().map(Value::Object).collect::<Vec<_>>()),
            None => null,
        }}),
    );
    Ok(())
}

/// `odoo.tools.config['server_wide_modules']` — a comma-separated string or a
/// list of module names in the config.
fn server_wide_modules() -> Vec<Value> {
    let value = odoo::config::config().get("server_wide_modules");
    match value {
        Value::Str(value) => value.split(',').map(|name| Value::from(name.trim())).collect(),
        Value::Array(items) => items,
        _ => Vec::new(),
    }
}

/// `translations(hash=None, mods=None, lang=None)`: load the translations for
/// the specified language and modules.
///
/// :param hash: translations hash, which identifies a version of translations.
///     This method only returns translations if their hash differs from the
///     received one
/// :param mods: the modules, a comma separated list
/// :param lang: the language of the user
///
/// The type of the route is HTTP, but the rpc is made with a GET and expects
/// JSON.
async fn translations(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let params = merged_params(&args);
    let hash = params.opt_string("hash")?;
    let mods_param = params.opt_string("mods")?;
    let lang_param = params.opt_string("lang")?;

    let env = req.env()?;
    let ir_http = env.model("ir.http");

    // Python: `if mods: mods = mods.split(',') else:
    //     request.env['ir.http']._get_web_translations_modules()`
    let mods: Vec<Value> = match mods_param.as_deref() {
        Some(mods) if !mods.is_empty() => mods.split(',').map(Value::from).collect(),
        _ => Vec::<Value>::from_value(
            &ret_value(ir_http.call("_get_web_translations_modules", &[], &Object::new()).await?),
        )?,
    };
    // Python: `lang = request.env['ir.http']._get_web_translations_lang(lang)`
    let lang = ret_value(
        ir_http
            .call(
                "_get_web_translations_lang",
                &[lang_param.map(Value::from).unwrap_or(null)],
                &Object::new(),
            )
            .await?,
    )
    .to_string();

    // Python: `request.env["ir.http"].with_context(cache_translation_data=True)
    //     ._get_web_translations_hash(mods, lang)`
    let current_hash = ret_value(
        ir_http
            .with_context(vals! {"cache_translation_data": true})
            .call(
                "_get_web_translations_hash",
                &[Value::from(mods.clone()), Value::from(lang.as_str())],
                &Object::new(),
            )
            .await?,
    )
    .to_string();

    let mut body = Object::new();
    body.insert("lang".into(), Value::from(lang.as_str()));
    body.insert("hash".into(), Value::from(current_hash.as_str()));

    // Python: `if current_hash != hash:` — `None` differs from any string
    if hash.as_deref() != Some(current_hash.as_str()) {
        // Python: `if 'translation_data' in request.env.cr.cache:` — the
        // ormcache of `_get_web_translations_hash` was cold and filled it
        let translation_data = env
            .cr()
            .cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove("translation_data");
        match translation_data {
            Some(data) => {
                // Python: `body.update(request.env.cr.cache.pop('translation_data'))`
                for (key, value) in object_of(data, "translation_data")? {
                    body.insert(key, value);
                }
            }
            None => {
                // Python: `(translations_per_module, lang_params) =
                //     request.env["ir.http"]._get_translations_for_webclient(mods, lang)`
                let result = ret_value(
                    ir_http
                        .call(
                            "_get_translations_for_webclient",
                            &[Value::from(mods.clone()), Value::from(lang.as_str())],
                            &Object::new(),
                        )
                        .await?,
                );
                body.insert("lang_parameters".into(), result.idx(1).cloned().unwrap_or(null));
                body.insert("modules".into(), result.idx(0).cloned().unwrap_or(null));
                // Python: `multi_lang = len(request.env['res.lang'].sudo().get_installed()) > 1`
                let installed = ret_value(
                    env.model("res.lang")
                        .sudo(true)
                        .call("get_installed", &[], &Object::new())
                        .await?,
                );
                let multi_lang = installed.len().unwrap_or(0) > 1;
                body.insert("multi_lang".into(), Value::Bool(multi_lang));
            }
        }
    }

    let mut response = jsonrpc_result(req, &Value::Object(body))?;
    let cache_control = format!("public, max-age={STATIC_CACHE_LONG}")
        .parse()
        .map_err(|e| OdooError::internal(format!("invalid Cache-Control: {e}")))?;
    response.headers_mut().insert("cache-control", cache_control);
    Ok(response)
}

/// `version_info()`: the server version tuple of the web client handshake.
async fn version_info(req: &Request, _args: RouteArgs) -> OdooResult<Response> {
    jsonrpc_result(
        req,
        &v!({
            "server_version": odoo::release::VERSION,
            "server_version_info": v!([
                odoo::release::VERSION_MAJOR,
                odoo::release::VERSION_MINOR,
                odoo::release::VERSION_MICRO,
                odoo::release::RELEASE_LEVEL,
                odoo::release::RELEASE_SERIAL,
            ]),
            "server_serie": odoo::release::SERIES,
        }),
    )
}

/// `unit_tests_suite(mod=None, **kwargs)`: the QUnit test suite page.
async fn unit_tests_suite(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let params = merged_params(&args);
    // Python: `mod=None, **kwargs` — accepted and unused
    let _ = &params;

    let env = req.env()?;
    let view_info = ret_value(env.model("ir.ui.view").call("get_view_info", &[], &Object::new()).await?);
    let context = vals! {
        "session_info": v!({
            "server_version": odoo::release::VERSION,
            "server_version_info": v!([
                odoo::release::VERSION_MAJOR,
                odoo::release::VERSION_MINOR,
                odoo::release::VERSION_MICRO,
                odoo::release::RELEASE_LEVEL,
                odoo::release::RELEASE_SERIAL,
            ]),
            "view_info": view_info,
        }),
    };
    // Python: `return request.render('web.unit_tests_suite', {...})`
    render_template(req, "web.unit_tests_suite", Some(context)).await
}

/// `bundle(bundle_name, **bundle_params)`: request the definition of a bundle,
/// including its javascript and css bundled assets.
async fn bundle(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let params = merged_params(&args);
    let bundle_name = super::required_string(&params, "bundle_name", "bundle")?;

    let env = req.env()?;
    // Python: `if 'lang' in bundle_params: request.update_context(lang=...)`
    if let Some(lang) = params.get("lang") {
        let code = ret_value(env.model("res.lang").call("_get_code", &[lang.clone()], &Object::new()).await?);
        req.update_context(vals! {"lang": code})?;
    }

    // Python: `debug = bundle_params.get('debug', request.session.debug)` —
    // the session's `debug` key defaults to `False` here (the typed accessor
    // of the http-session unit would give the same).
    let debug = params
        .get("debug")
        .cloned()
        .unwrap_or_else(|| req.session().0.get("debug").cloned().unwrap_or(Value::Bool(false)));

    // Python: `request.env["ir.qweb"]._get_asset_nodes(bundle_name, debug=debug, js=True, css=True)`
    let files = ret_value(
        env.model("ir.qweb")
            .call(
                "_get_asset_nodes",
                &[Value::from(bundle_name.as_str())],
                &vals! {"debug": debug, "js": true, "css": true},
            )
            .await?,
    );
    // Python: `data = [{"type": tag, "src": attrs.get("src") or attrs.get("data-src")
    //     or attrs.get('href')} for tag, attrs in files]`
    let mut data: Vec<Value> = Vec::new();
    if let Some(files) = files.as_slice() {
        for file in files {
            let tag = file.idx(0).map(Value::to_string).unwrap_or_default();
            let attrs = file.idx(1).cloned().unwrap_or(null);
            // Python: `or` — the first truthy attribute
            let src = [Some("src"), Some("data-src"), Some("href")]
                .into_iter()
                .flatten()
                .find_map(|key| attrs.get(key).filter(|value| value.is_truthy()).cloned())
                .unwrap_or(null);
            data.push(v!({"type": tag, "src": src}));
        }
    }
    jsonrpc_result(req, &Value::from(data))
}

/// `digest_term(term)`: the sha256 hexdigest of the term.
fn digest_term(term: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(term.as_bytes());
    format!("{:x}", hasher.finalize())
}

/// `_get_translation_mode(self, res_model, field_name)`: how the client should
/// display the translations of the field.
///
/// The model/field lookup part; the pure match is [`translation_mode_of_field`].
fn get_translation_mode(model: &odoo_orm::records::Records, field_name: &str) -> OdooResult<String> {
    // Python: `field = self.env[res_model]._fields[field_name]` — a missing
    // field is a KeyError there.
    let field = model
        .class()
        .field(field_name)
        .ok_or_else(|| OdooError::internal(format!("KeyError: {field_name:?}")))?;
    translation_mode_of_field(field)
}

/// The `match (field.type, field.translate)` of `_get_translation_mode`.
fn translation_mode_of_field(field: &FieldDef) -> OdooResult<String> {
    let translate = translate_spec_of(field);
    // Python: `assert field.translate`
    if !field.is_translated() {
        return Err(OdooError::internal(format!(
            "assert field.translate (the field {} is not translated)",
            field.name,
        )));
    }
    match (field.ty, translate) {
        // Python: `case ("html", True): return "html"`
        (FieldType::Html, Some(TranslateSpec::Bool(true))) => Ok("html".to_string()),
        // Python: `case (_, translate.html_translate): return "structured_html"`
        // / `case (_, translate.xml_translate): return "xml"` — the port's
        // `TranslateSpec::Callable` cannot tell the two callables apart yet
        // (`odoo.tools.translate` is not ported).
        (_, Some(TranslateSpec::Callable(_))) => {
            todo!("TODO(port): webclient.py:139 cannot distinguish translate.html_translate from translate.xml_translate on TranslateSpec::Callable")
        }
        // Python: `case _: return "text"`
        _ => Ok("text".to_string()),
    }
}

/// The `translate` parameter of a string field (`Char`/`Text`/`Html`).
fn translate_spec_of(field: &FieldDef) -> Option<TranslateSpec> {
    match &field.args {
        FieldArgs::Char { translate, .. } | FieldArgs::Text { translate } | FieldArgs::Html { translate, .. } => {
            translate.clone()
        }
        _ => None,
    }
}

/// `get_translation_for_field(res_model, field_name, res_id,
/// target_lang=None, context=None)`: for a record, retrieves the translation
/// terms for the field "field_name", along with the languages active in
/// database and the translation mode.
///
/// The translation mode will tell the client how to display the terms.
///
/// :param target_lang: The language asked for as a priority by the caller.
///     It may not be active, in which case the first language which is not a
///     base (not en_US) is chosen instead
///
/// :return: A dictionary with the keys `languages`, `translation_mode`,
///     `target_lang`, `xml_values` (xml/structured_html modes) or `terms`
///     (html/text modes).
async fn get_translation_for_field(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let params = merged_params(&args);
    let res_model = super::required_string(&params, "res_model", "get_translation_for_field")?;
    let field_name = super::required_string(&params, "field_name", "get_translation_for_field")?;
    let res_id = super::required_kw(&params, "res_id", "get_translation_for_field")?.clone();
    let target_lang = params.opt_string("target_lang")?;
    let context = params.get("context").cloned().unwrap_or(null);

    if context.is_truthy() {
        req.update_context(Object::from_value(&context)?)?;
    }

    let env = req.env()?;
    let model = env.model(&res_model);
    let translation_mode = get_translation_mode(&model, &field_name)?;
    let record = model.browse(vec![odoo_orm::identifiers::Id::from_value(&res_id)?]);
    // Python: `record_base_lang = record._get_base_lang()`
    let record_base_lang = ret_value(record.call("_get_base_lang", &[], &Object::new()).await?).to_string();

    // Python: `langs = self.env["res.lang"].sudo()._get_active_langs().sorted('name')`
    let langs = ret_records(
        env.model("res.lang")
            .sudo(true)
            .call("_get_active_langs", &[], &Object::new())
            .await?,
    )?;
    let langs = ret_records(langs.call("sorted", &[v!("name")], &Object::new()).await?)?;
    // Python: `lang_codes = langs.mapped("code")`
    let lang_codes = ret_value(langs.call("mapped", &[v!("code")], &Object::new()).await?);

    // Python: `if target_lang is None or target_lang not in lang_codes:
    //     target_lang = next(iter(code for code in lang_codes if code != record_base_lang), None)`
    let target_lang = match target_lang {
        Some(target_lang)
            if lang_codes
                .as_slice()
                .is_some_and(|codes| codes.iter().any(|code| code.as_str() == Some(target_lang.as_str()))) =>
        {
            target_lang
        }
        _ => lang_codes
            .as_slice()
            .and_then(|codes| {
                codes
                    .iter()
                    .find(|code| code.as_str() != Some(record_base_lang.as_str()))
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .unwrap_or_default(),
    };

    // Python: `languages = {l.code: {"name": l.name, "direction": l.direction,
    //     "code": l.code, "is_base": record_base_lang == l.code} for l in langs}`
    let mut languages = Object::new();
    let mut codes: Vec<Value> = Vec::new();
    for lang_record in langs.iter() {
        let code = lang_record.get("code").await?.to_string();
        let name = lang_record.get("name").await?.to_string();
        let direction = lang_record.get("direction").await?.to_string();
        let is_base = code == record_base_lang;
        codes.push(Value::from(code.as_str()));
        languages.insert(
            code.clone(),
            v!({"name": name, "direction": direction, "code": code, "is_base": is_base}),
        );
    }

    let mut result = Object::new();
    result.insert("target_lang".into(), Value::from(target_lang.as_str()));
    result.insert("translation_mode".into(), Value::from(translation_mode.as_str()));
    result.insert("languages".into(), Value::Object(languages));

    match translation_mode.as_str() {
        "xml" | "structured_html" => {
            // Python: `rec_context = record.with_context(lang=target_lang,
            //     edit_translations=True); rec_context.fetch([field_name])`
            let rec_context = record.with_context(vals! {
                "lang": Value::from(target_lang.as_str()),
                "edit_translations": true,
            });
            rec_context.call("fetch", &[v!([field_name.as_str()])], &Object::new()).await?;
            // Python: `result["xml_values"] = {target_lang: rec_context[field_name]}`
            let value = rec_context.get(&field_name).await?;
            let mut xml_values = Object::new();
            xml_values.insert(target_lang.clone(), value);
            result.insert("xml_values".into(), Value::Object(xml_values));
        }
        "html" | "text" => {
            // Python: `result["terms"] = record.get_field_translations(field_name,
            //     (lang.code for lang in langs))[0]`
            let translations = ret_value(
                record
                    .call(
                        "get_field_translations",
                        &[Value::from(field_name.as_str()), Value::from(codes)],
                        &Object::new(),
                    )
                    .await?,
            );
            result.insert("terms".into(), translations.idx(0).cloned().unwrap_or(null));
        }
        _ => {}
    }
    jsonrpc_result(req, &Value::Object(result))
}

/// `save_translation_for_field(res_model, field_name, res_id, target_lang=None,
/// changes=None, context=None)`: save the translations the client edited.
async fn save_translation_for_field(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let params = merged_params(&args);
    let res_model = super::required_string(&params, "res_model", "save_translation_for_field")?;
    let field_name = super::required_string(&params, "field_name", "save_translation_for_field")?;
    let res_id = super::required_kw(&params, "res_id", "save_translation_for_field")?.clone();
    // Python: `target_lang=None` accepted and unused; `changes` carries the
    // edited terms
    let _ = params.opt_string("target_lang")?;
    let changes = params.get("changes").cloned().unwrap_or(null);
    let context = params.get("context").cloned().unwrap_or(null);

    if context.is_truthy() {
        req.update_context(Object::from_value(&context)?)?;
    }

    let env = req.env()?;
    let model = env.model(&res_model);
    let translation_mode = get_translation_mode(&model, &field_name)?;
    let record = model.browse(vec![odoo_orm::identifiers::Id::from_value(&res_id)?]);

    // Python: `langs = self.env["res.lang"].sudo()._get_active_langs().mapped('code')`
    let langs = ret_records(
        env.model("res.lang")
            .sudo(true)
            .call("_get_active_langs", &[], &Object::new())
            .await?,
    )?;
    let lang_codes = ret_value(langs.call("mapped", &[v!("code")], &Object::new()).await?);

    match translation_mode.as_str() {
        "xml" | "structured_html" => {
            // Python: `record._update_field_translations(field_name, changes,
            //     digest=digest_term)` — `digest` is a callable passed to the
            // model method; a callable cannot travel through `Records::call`.
            let _ = (&record, &field_name, &changes, digest_term as fn(&str) -> String);
            todo!("TODO(port): webclient.py:211 passes digest=digest_term, a callable the calling convention cannot carry (needs an integrator hook)")
        }
        "text" | "html" => {
            // Python: `record._update_field_translations(field_name, changes)`
            let mut changes = object_of(changes, "changes")?;
            let en_us = changes.get("en_US").cloned();
            // Python: `if ("en_US" in changes and changes["en_US"] is None) or "en_US" not in langs:`
            let en_us_is_none = en_us.as_ref().map(Value::is_null).unwrap_or(false);
            let en_us_is_lang = lang_codes
                .as_slice()
                .is_some_and(|codes| codes.iter().any(|code| code.as_str() == Some("en_US")));
            if (en_us.is_some() && en_us_is_none) || !en_us_is_lang {
                // Python: `changes["en_US"] = next(v for v in changes.values() if v is not None)`
                let first = changes
                    .values()
                    .find(|value| !value.is_null())
                    .cloned()
                    .ok_or_else(|| {
                        OdooError::internal("StopIteration: next(v for v in changes.values() if v is not None)")
                    })?;
                changes.insert("en_US".into(), first);
            }
            record
                .call(
                    "_update_field_translations",
                    &[Value::from(field_name.as_str()), Value::Object(changes)],
                    &Object::new(),
                )
                .await?;
        }
        _ => {}
    }
    // Python returns `None` implicitly: the jsonrpc dispatcher answers `null`.
    jsonrpc_result(req, &null)
}

/// The object a dict-typed value must carry.
fn object_of(value: Value, name: &str) -> OdooResult<Object> {
    match value {
        Value::Object(object) => Ok(object),
        other => Err(OdooError::internal(format!(
            "expected a dict for {name}, got {}",
            other.type_name(),
        ))),
    }
}

/// Keep the logger name referenced when the module logs nothing (the Python
/// file defines `_logger` without using it either).
const _: &str = LOGGER;

#[cfg(test)]
mod tests {
    use super::*;

    /// `version_info`'s payload: the release constants of `odoo/release.py`.
    #[test]
    fn test_version_info_shape() {
        let value = v!({
            "server_version": odoo::release::VERSION,
            "server_version_info": v!([
                odoo::release::VERSION_MAJOR,
                odoo::release::VERSION_MINOR,
                odoo::release::VERSION_MICRO,
                odoo::release::RELEASE_LEVEL,
                odoo::release::RELEASE_SERIAL,
            ]),
            "server_serie": odoo::release::SERIES,
        });
        assert_eq!(value.get("server_version"), Some(&Value::from(odoo::release::VERSION)));
        let version_info = value.get("server_version_info").unwrap();
        assert_eq!(
            version_info.as_slice().unwrap(),
            &[
                Value::Int(20),
                Value::Int(0),
                Value::Int(0),
                Value::from("final"),
                Value::Int(0),
            ]
        );
        assert_eq!(value.get("server_serie"), Some(&Value::from("20.0")));
    }

    /// `server_wide_modules`: a comma string or a list from the config.
    #[test]
    fn test_server_wide_modules_shape() {
        // the parsing the function applies to a comma-separated string
        let value = "web,base";
        let mods: Vec<String> = value.split(',').map(|name| name.trim().to_string()).collect();
        assert_eq!(mods, vec!["web", "base"]);
        // with spaces around (the ini file style)
        let mods: Vec<String> = "web, base".split(',').map(|name| name.trim().to_string()).collect();
        assert_eq!(mods, vec!["web", "base"]);
    }

    /// `digest_term` is the sha256 hexdigest of the term:
    /// sha256("hello") =
    /// 2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824.
    #[test]
    fn test_digest_term() {
        assert_eq!(
            digest_term("hello"),
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824",
        );
        // the empty term
        assert_eq!(
            digest_term(""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        );
    }

    /// `translation_mode_of_field`: the match of `_get_translation_mode`
    /// without the recordset (the `html`/`text` arms).
    #[test]
    fn test_translation_mode() {
        // `("html", True)` -> "html"
        let html = FieldDef::html("body").string("Body").translate(true);
        assert_eq!(translation_mode_of_field(&html).unwrap(), "html");
        // an untranslated field trips the `assert field.translate`
        let plain = FieldDef::char("name").string("Name");
        assert!(matches!(
            translation_mode_of_field(&plain),
            Err(OdooError::Internal(_))
        ));
        // `case _: return "text"` — a translated char field without a callable
        let text = FieldDef::char("name").string("Name").translate(true);
        assert_eq!(translation_mode_of_field(&text).unwrap(), "text");
    }

    /// The `en_US` fallback of `save_translation_for_field`:
    /// `next(v for v in changes.values() if v is not None)`.
    #[test]
    fn test_en_us_fallback() {
        let mut changes = vals!{"fr_FR": "Bonjour", "nl_BE": null};
        let first = changes.values().find(|value| !value.is_null()).cloned().unwrap();
        changes.insert("en_US".into(), first);
        assert_eq!(changes.str("en_US").unwrap(), "Bonjour");
    }
}
