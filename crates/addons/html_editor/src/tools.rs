//! Port of `odoo/addons/html_editor/tools.py` (unit html_editor-tls-tools):
//! the collaboration-history divergence handling of the editor and the icon
//! search helpers.
//!
//! Cross-unit seams (kept as `todo!()` per the porting rules, see the unit
//! status file):
//! - `odoo.addons.web.icons.ICONS` — unit web-tls-icons, another crate
//!   (`odoo_addon_web::icons::ICONS` after the integration);
//! - `adapt_translated_field_value` — odoo-modules `translate/stored.rs`,
//!   unit modules-translate;
//! - `icon['tags']._translate(lang)` — `LazyGettext._translate`, same
//!   odoo-modules unit.

use std::collections::HashMap;
use std::sync::LazyLock;

use odoo::prelude::*;
use odoo_orm::environments::Environment;
use odoo_orm::records::Records;
use regex::Regex;

// logger = logging.getLogger(__name__) — the module logs one warning.
//
// The icon index and helpers below need `odoo.addons.web.icons.ICONS` (unit
// web-tls-icons, another crate) and the po-file translation machinery
// (`LazyGettext._translate`, unit modules-translate); the seams are marked
// at each use site.

/// `diverging_history_regex` (tools.py:16): the collaboration history
/// commits the odoo editor embeds in the documents it saves.
static DIVERGING_HISTORY_REGEX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"data-last-history-commits="([0-9,]+)""#).unwrap());

/// The `re.search` of [`DIVERGING_HISTORY_REGEX`]: the matched group 1 (the
/// comma-separated commit ids) with its byte offsets in the searched text.
fn history_matches(text: &str) -> Option<regex::Match<'_>> {
    DIVERGING_HISTORY_REGEX.captures(text)?.get(1)
}

/// This method must be called in a context that has write access to the
/// record as it will write to the bus.
///
/// Python mutates the `vals` dict in place; the port takes it as
/// `&mut Object` (the shape `create` / `write` hand around).
pub async fn handle_history_divergence(
    record: &Records,
    html_field_name: &str,
    vals: &mut Object,
) -> OdooResult<()> {
    // Do not handle history divergence if the field is not in the values.
    if !vals.contains_key(html_field_name) {
        return Ok(());
    }
    // Do not handle history divergence if in module installation mode.
    if record
        .env()
        .context()
        .get("install_module")
        .is_some_and(Value::is_truthy)
    {
        return Ok(());
    }

    // record._fields[html_field_name] — a missing field is the Python
    // KeyError.
    let field = record.class().fields.get(html_field_name).ok_or_else(|| {
        OdooError::internal(format!("KeyError: {html_field_name:?}"))
    })?;
    if field.is_translated() {
        // vals[html_field_name] = adapt_translated_field_value(
        //     record.env, record._fields[html_field_name], vals[html_field_name],
        //     lambda lang, v: _handle_history_divergence(
        //         record.with_context(lang=lang), html_field_name, v),
        // )
        todo!(
            "TODO(port): html_editor/tools.py:30 uses adapt_translated_field_value \
             (unit modules-translate); the ported signature takes a sync adapter \
             while _handle_history_divergence needs record reads (async), so the \
             integrator wires an async adapter variant"
        )
    }
    // vals[html_field_name] = _handle_history_divergence(record, html_field_name, vals[html_field_name])
    let incoming = vals.get(html_field_name).cloned().unwrap_or(Value::Null);
    // `_handle_history_divergence(record, .., incoming_html or '')`: a falsy
    // value becomes the empty string
    let incoming: &str = if incoming.is_truthy() {
        incoming.as_str().ok_or_else(|| {
            OdooError::internal(format!(
                "handle_history_divergence: the value of {html_field_name:?} is not a string"
            ))
        })?
    } else {
        ""
    };
    let adapted = _handle_history_divergence(record, html_field_name, incoming).await?;
    vals.insert(html_field_name.to_string(), Value::from(adapted));
    Ok(())
}

/// The inner, untranslated divergence handling (tools.py:38): notify the
/// editor collaboration channel of the incoming history, and reject the
/// write when the document was already saved from another history branch.
async fn _handle_history_divergence(
    record: &Records,
    html_field_name: &str,
    incoming_html: &str,
) -> OdooResult<String> {
    let request = odoo_http::root::request_opt();
    // channel = (request.db, 'editor_collaboration', record._name,
    //            html_field_name, record.id)
    let channel = match &request {
        Some(request) => {
            let db = match request.db() {
                Some(db) => Value::from(db.as_str()),
                // request.db is False for the requests without a database
                None => Value::Bool(false),
            };
            Some(v!([
                db,
                "editor_collaboration",
                record.model_name(),
                html_field_name,
                record.id()?.to_value()
            ]))
        }
        None => None,
    };
    // incoming_history_matches = re.search(diverging_history_regex,
    //                                      incoming_html or '')
    let hay = if incoming_html.is_empty() { "" } else { incoming_html };
    let Some(incoming_history_matches) = history_matches(hay) else {
        // When there is no incoming history id, it means that the value does
        // not comes from the odoo editor or the collaboration was not
        // activated. In project, it could come from the collaboration pad.
        // In that case, we do not handle history divergences.
        if let (Some(request), Some(channel)) = (&request, channel) {
            let bus_data = vals! {
                "model_name": record.model_name(),
                "field_name": html_field_name,
                "res_id": record.id()?.to_value(),
                "notificationName": "html_field_write",
                "notificationPayload": v!({"last_commit_id": null}),
            };
            sendone(request, &channel, bus_data).await?;
        }
        return Ok(incoming_html.to_string());
    };
    // incoming_history_ids = incoming_history_matches[1].split(',')
    let incoming_history_ids: Vec<&str> = incoming_history_matches.as_str().split(',').collect();
    // last_commit_id = incoming_history_ids[-1]
    let last_commit_id = incoming_history_ids
        .last()
        .copied()
        .unwrap_or_default();

    let bus_data = vals! {
        "model_name": record.model_name(),
        "field_name": html_field_name,
        "res_id": record.id()?.to_value(),
        "notificationName": "html_field_write",
        "notificationPayload": v!({"last_commit_id": last_commit_id}),
    };
    if let (Some(request), Some(channel)) = (&request, channel) {
        sendone(request, &channel, bus_data).await?;
    }

    if record.get(html_field_name).await?.is_truthy() {
        let server_html = record.get(html_field_name).await?;
        let server_html = server_html.as_str().unwrap_or_default();
        let server_html = if server_html.is_empty() { "" } else { server_html };
        // server_history_matches = re.search(diverging_history_regex,
        //                                    record[html_field_name] or '')
        // Do not check old documents without data-last-history-commits.
        if let Some(server_history_matches) = history_matches(server_html) {
            let server_last_history_id = server_history_matches
                .as_str()
                .split(',')
                .last()
                .unwrap_or_default();
            if !incoming_history_ids.contains(&server_last_history_id) {
                let id = record.id()?;
                // logger.warning('The document was already saved from someone
                // with a different history for model %r, field %r with id %r.',
                //                 record._name, html_field_name, record.id)
                // (the port logs through odoo::logging::Logger — the crate has
                // no direct `log` dependency)
                odoo::logging::Logger::new("odoo.addons.html_editor.tools").warning(format!(
                    "The document was already saved from someone with a different \
                     history for model {}, field {} with id {}.",
                    Value::from(record.model_name()).py_repr(),
                    Value::from(html_field_name).py_repr(),
                    id.to_value().py_repr(),
                ));
                let Some(id) = id.to_value().as_i64() else {
                    return Err(OdooError::internal(
                        "the history divergence of an unsaved record cannot be reported",
                    ));
                };
                return Err(OdooError::validation(format!(
                    "The document was already saved from someone with a different \
                     history for model \"{model}\", field \"{field}\" with id \"{id}\".",
                    model = record.model_name(),
                    field = html_field_name,
                )));
            }
        }
    }

    // Save only the latest id.
    // incoming_html[0:start(1)] + last_commit_id + incoming_html[end(1):]
    let (start, end) = (incoming_history_matches.start(), incoming_history_matches.end());
    Ok(format!(
        "{}{}{}",
        &incoming_html[..start],
        last_commit_id,
        &incoming_html[end..]
    ))
}

/// `request.env['bus.bus']._sendone(channel, 'editor_collaboration', bus_data)`.
async fn sendone(
    request: &odoo_http::requestlib::Request,
    channel: &Value,
    bus_data: Object,
) -> OdooResult<()> {
    request
        .env()?
        .model("bus.bus")
        .call(
            "_sendone",
            &[channel.clone(), v!("editor_collaboration"), Value::Object(bus_data)],
            &Object::new(),
        )
        .await?;
    Ok(())
}

/// `normalize_icon_text(text)` (tools.py:88): casefold then remove the
/// accents, so a needle matches a tag whatever its case or accents.
///
/// Python uses `str.casefold()`; the port uses `str::to_lowercase()` (the
/// full case folding differs only for a few characters like `ß` — none in
/// the icon vocabulary).
pub fn normalize_icon_text(text: &str) -> String {
    odoo_tools::misc::remove_accents(&text.to_lowercase())
}

/// `ICONS_INDEX` (tools.py:93-96): the `(name, normalized "<name> <english
/// tags>")` index built at import time — English only, the language is
/// unknown at import time.
///
/// `odoo.addons.web.icons.ICONS` belongs to the web crate (unit
/// web-tls-icons), which this unit's scratch crate does not depend on. The
/// integrator replaces the body with
/// `odoo_addon_web::icons::ICONS.iter()
///     .map(|(name, icon)| (name.to_string(),
///         normalize_icon_text(&format!("{name} {}", icon.tags))))
///     .collect()`.
pub static ICONS_INDEX: LazyLock<Vec<(String, String)>> = LazyLock::new(|| {
    todo!(
        "TODO(port): html_editor/tools.py:93 builds ICONS_INDEX from \
         odoo.addons.web.icons.ICONS (unit web-tls-icons)"
    )
});

/// `translated_icon_tags(lang)` (tools.py:99): return the normalized tags of
/// every icon, translated in `lang`.
///
/// Read from the po files, so the cache is safely shared by all databases.
/// Python memoizes the result with `@functools.cache` (per process, no
/// per-database state); the port does not add a cache until the body is
/// wired — the integrator picks the cache shape together with the
/// translation call.
pub fn translated_icon_tags(lang: &str) -> OdooResult<HashMap<String, String>> {
    let _ = lang;
    todo!(
        "TODO(port): html_editor/tools.py:107 uses odoo.addons.web.icons.ICONS \
         (unit web-tls-icons) and icon['tags']._translate(lang) \
         (LazyGettext._translate, unit modules-translate)"
    )
}

/// `search_icons(env, needle='')` (tools.py:113): yield the name of every
/// icon matching all the words of `needle`.
///
/// A word matches the icon name, its English tags or its tags translated in
/// the user's language. An empty needle yields every icon.
///
/// The Python generator is consumed fully by its only caller
/// (`controllers/main.py` `icons_search`), so the port returns the names as
/// a `Vec`.
pub async fn search_icons(env: &Environment, needle: &str) -> OdooResult<Vec<String>> {
    // terms = normalize_icon_text(needle).split()
    let normalized = normalize_icon_text(needle);
    let terms: Vec<&str> = normalized.split_whitespace().collect();
    if terms.is_empty() {
        // yield from ICONS — every icon, in table order
        todo!(
            "TODO(port): html_editor/tools.py:121 yields \
             odoo.addons.web.icons.ICONS (unit web-tls-icons)"
        )
    }
    // translated = translated_icon_tags(env.lang or 'en_US')
    let lang = env.lang().await?.unwrap_or_else(|| "en_US".to_string());
    let translated = translated_icon_tags(&lang)?;
    let mut names = Vec::new();
    for (name, haystack) in ICONS_INDEX.iter() {
        // missing = [term for term in terms if term not in haystack]
        let missing: Vec<&&str> =
            terms.iter().filter(|term| !haystack.contains(**term)).collect();
        // if missing and any(term not in translated.get(name, '')
        //                   for term in missing): continue
        let translated_tags = translated.get(name).map(String::as_str).unwrap_or("");
        if !missing.is_empty()
            && missing
                .iter()
                .any(|term| !translated_tags.contains(**term))
        {
            continue;
        }
        names.push(name.clone());
    }
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    use odoo_orm::fields::FieldDef;
    use odoo_orm::identifiers::Id;
    use odoo_orm::model_class::{ModelClass, ModelMeta};
    use odoo_orm::registry::Registry;
    use std::sync::Arc;

    /// A registry with a minimal `test.history` model holding one html
    /// field, on a detached environment (the field reads hit the cache, no
    /// database).
    async fn history_record(field_value: Value) -> (Environment, Records) {
        let mut class = ModelClass::new("test.history", ModelMeta::new("test.history"));
        class.meta.log_access = false;
        let setup = |field: FieldDef| {
            let name = field.name.clone();
            let mut field = field;
            field.setup_attrs("test.history", &name);
            field
        };
        class.fields.insert("id".into(), setup(FieldDef::id()));
        class
            .fields
            .insert("body".into(), setup(FieldDef::html("body")));
        let mut registry = Registry::init("test_db", Vec::new());
        registry.set_model("test.history", Arc::new(class));
        let env = Environment::detached(Arc::new(registry));
        let recs = env.model("test.history").browse(Id::Db(1));
        recs.clone()
            .update_cache(vals! {"body": field_value}, false)
            .await
            .expect("seed the body cache");
        (env, recs)
    }

    /// normalize_icon_text: case and accent insensitive (the shapes the
    /// Python test_icons_search_is_case_and_accent_insensitive exercises).
    #[test]
    fn test_normalize_icon_text() {
        assert_eq!(normalize_icon_text("shopping cart"), "shopping cart");
        assert_eq!(normalize_icon_text("SHOPPING Cart"), "shopping cart");
        // the accented needle of test_icons_search_is_case_and_accent_insensitive
        assert_eq!(
            normalize_icon_text("shöpping cârt"),
            normalize_icon_text("shopping cart")
        );
        // accents removed
        assert_eq!(normalize_icon_text("étoile"), "etoile");
        assert_eq!(normalize_icon_text("crèche"), "creche");
        assert_eq!(normalize_icon_text(""), "");
    }

    /// An incoming value without a history marker comes back unchanged
    /// (tools.py:46-56 — no request, so no bus notification).
    #[tokio::test]
    async fn test_no_incoming_history() {
        let (_env, record) = history_record(Value::Null).await;
        let html = "<p>hello</p>";
        let result = _handle_history_divergence(&record, "body", html).await.unwrap();
        assert_eq!(result, html);
    }

    /// The incoming history is rewritten to keep only the latest commit id
    /// (tools.py:85); the empty server field triggers no divergence check.
    #[tokio::test]
    async fn test_rewrite_keeps_last_commit() {
        let (_env, record) = history_record(v!("")).await;
        let html = r#"<p>hi</p> data-last-history-commits="41,42,43" tail"#;
        let result = _handle_history_divergence(&record, "body", html).await.unwrap();
        assert_eq!(result, r#"<p>hi</p> data-last-history-commits="43" tail"#);
    }

    /// A server history ending on a commit the incoming ids do not know is
    /// a divergence: the ValidationError of tools.py:77.
    #[tokio::test]
    async fn test_divergent_history_is_rejected() {
        let (_env, record) =
            history_record(v!(r#"server data-last-history-commits="7,8""#)).await;
        let html = r#"<p>hi</p> data-last-history-commits="41,42""#;
        let error = _handle_history_divergence(&record, "body", html).await.unwrap_err();
        assert!(error.to_string().contains(
            "The document was already saved from someone with a different history"
        ));
        assert!(error.to_string().contains("test.history"));
        assert!(error.to_string().contains("with id \"1\""));
    }

    /// The server history being a prefix of the incoming one is not a
    /// divergence (tools.py:75 — the last server id is known).
    #[tokio::test]
    async fn test_known_server_history_passes() {
        let (_env, record) =
            history_record(v!(r#"server data-last-history-commits="41,42""#)).await;
        let html = r#"<p>hi</p> data-last-history-commits="41,42,43""#;
        let result = _handle_history_divergence(&record, "body", html).await.unwrap();
        assert_eq!(result, r#"<p>hi</p> data-last-history-commits="43""#);
    }

    /// Old documents without a marker on the server side skip the check
    /// (tools.py:72 — Do not check old documents without
    /// data-last-history-commits).
    #[tokio::test]
    async fn test_old_server_documents_pass() {
        let (_env, record) = history_record(v!("<p>legacy</p>")).await;
        let html = r#"new data-last-history-commits="9""#;
        let result = _handle_history_divergence(&record, "body", html).await.unwrap();
        assert_eq!(result, r#"new data-last-history-commits="9""#);
    }

    /// handle_history_divergence: the field not being in the values is a
    /// no-op (tools.py:23).
    #[tokio::test]
    async fn test_field_not_in_vals_is_noop() {
        let (_env, record) = history_record(Value::Null).await;
        let mut vals = vals! {"other_field": "x"};
        handle_history_divergence(&record, "body", &mut vals)
            .await
            .unwrap();
        assert_eq!(vals.len(), 1);
    }

    /// The module installation mode skips the handling (tools.py:26).
    #[tokio::test]
    async fn test_install_module_context_is_noop() {
        let (_env, record) = history_record(Value::Null).await;
        let record = record.with_context(vals! {"install_module": true});
        let mut vals = vals! {"body": r#"data-last-history-commits="1,2""#};
        handle_history_divergence(&record, "body", &mut vals)
            .await
            .unwrap();
        assert_eq!(
            vals.get("body").and_then(Value::as_str),
            Some(r#"data-last-history-commits="1,2""#),
            "the value is left untouched"
        );
    }

    /// The untranslated branch writes the rewritten html back into vals.
    #[tokio::test]
    async fn test_handle_history_divergence_writes_vals() {
        let (_env, record) = history_record(v!("")).await;
        let mut vals = vals! {"body": r#"<p>x</p> data-last-history-commits="4,5""#};
        handle_history_divergence(&record, "body", &mut vals)
            .await
            .unwrap();
        assert_eq!(
            vals.get("body").and_then(Value::as_str),
            Some(r#"<p>x</p> data-last-history-commits="5""#)
        );
    }

    /// A field name absent from the model is the Python KeyError
    /// (tools.py:29 — `record._fields[html_field_name]`).
    #[tokio::test]
    async fn test_unknown_field_is_key_error() {
        let (_env, record) = history_record(Value::Null).await;
        let mut vals = vals! {"description": "x"};
        let error = handle_history_divergence(&record, "description", &mut vals)
            .await
            .unwrap_err();
        assert!(error.to_string().contains("KeyError"));
    }
}
