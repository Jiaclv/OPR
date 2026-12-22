//! Port of `odoo/addons/mail/models/mail_link_preview.py` (unit
//! mail-mdl-mail_followers): `MailLinkPreview` (`mail.link.preview`), the
//! store of the link preview data shared by the messages.

use std::collections::HashMap;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;
use odoo_orm::table_objects::TableObject;
use regex::Regex;

use super::{ids_of_value, ret_value};

/// `class MailLinkPreview(models.Model)` (mail_link_preview.py:17):
/// `_name = 'mail.link.preview'`, `_inherit = ["bus.listener.mixin"]`.
pub struct MailLinkPreview;

impl ModelDef for MailLinkPreview {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta {
            inherit: vec!["bus.listener.mixin".into()],
            ..ModelMeta::new("mail.link.preview")           // _name
                .description("Store link preview data")      // _description
                .rec_name("source_url")                      // _rec_name
        }
        .index(TableObject::unique_index(
            // `_unique_source_url = models.UniqueIndex("(source_url)")`
            "_unique_source_url",
            "(source_url)",
            "",
        ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("source_url").string("URL").required(true),
            FieldDef::char("og_type").string("Type"),
            FieldDef::char("og_title").string("Title"),
            FieldDef::char("og_site_name").string("Site name"),
            FieldDef::char("og_image").string("Image"),
            FieldDef::text("og_description").string("Description"),
            FieldDef::char("og_mimetype").string("MIME type"),
            FieldDef::char("image_mimetype").string("Image MIME type"),
            FieldDef::datetime("create_date").index(true),
            FieldDef::one2many("message_link_preview_ids", "mail.message.link.preview", "link_preview_id")
                .groups("base.group_erp_manager"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model
            Method::new("_create_from_message_and_notify", _create_from_message_and_notify).model(),
            // @api.model
            Method::new("_is_link_preview_enabled", _is_link_preview_enabled).model(),
            Method::new("_is_domain_thottled", _is_domain_thottled),
            // @api.model
            Method::new("_search_or_create_from_url", _search_or_create_from_url).model(),
            Method::new("_store_link_preview_fields", _store_link_preview_fields),
        ]
    }
}

/// `record.id`: the database id of a saved record, as the `Value` a vals dict
/// carries (Python `message.id` / `link_preview.id` — an empty or unsaved
/// recordset is the `ensure_one` error of Python's `id` property).
fn id_value(recs: &Records) -> OdooResult<Value> {
    recs.ensure_one()?;
    match recs.ids().first() {
        Some(Id::Db(id)) => Ok(Value::Int(*id)),
        _ => Err(OdooError::internal("expected a saved record to link the message link preview to")),
    }
}

/// `ignore_pattern = re.compile(f"{re.escape(request_url)}(odoo|web|chat)(/|$|#|\\?)")`
/// (mail_link_preview.py:44). Python matches with `pattern.match(url)`
/// (anchored at the start), the port checks `is_match`, hence the `^`.
fn ignore_pattern(request_url: &str) -> OdooResult<Regex> {
    Regex::new(&format!("^{}(odoo|web|chat)(/|$|#|\\?)", regex::escape(request_url)))
        .map_err(|err| OdooError::internal(format!("invalid link preview ignore pattern: {err}")))
}

/// `html.fromstring(message.body).xpath("//a[not(@data-oe-model)]/@href")`
/// (mail_link_preview.py:42): the href of the message links, deduplicated and
/// in first-seen order (the Python `OrderedSet`).
fn message_urls(_body: &Value) -> OdooResult<Vec<String>> {
    todo!("TODO(port): mail_link_preview.py:42 html.fromstring(message.body).xpath(\"//a[not(@data-oe-model)]/@href\") needs an HTML/XPath parser (lxml) — no html crate in the unit dependencies")
}

/// `get_link_preview_from_url(url)` (mail_link_preview.py:71 and 124): the
/// link preview values the mail tool builds by fetching the URL. The Python
/// method also passes a `requests.Session()` — the port has no HTTP client in
/// the unit dependencies, so the session is dropped together with the tool
/// (the tools function will take it back when ported).
async fn get_link_preview_from_url(_url: &str) -> OdooResult<Option<Object>> {
    todo!("TODO(port): mail_link_preview.py:71 uses mail.tools.link_preview.get_link_preview_from_url (mail tools unit)")
}

method! {
    /// `_create_from_message_and_notify(message, request_url=None)`
    /// (mail_link_preview.py:39), `@api.model`: create the link previews of a
    /// message (deduplicated against the ones already stored) and notify the
    /// bus of the final set.
    ///
    /// :param message: a ``mail.message`` recordset (its ids travel through
    ///   the dynamic call; the port browses them on ``mail.message``, the
    ///   only model the Python callers pass).
    pub async fn _create_from_message_and_notify(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let Some(message_value): Option<Value> = p.opt("message")? else {
            return Err(OdooError::internal(
                "_create_from_message_and_notify() missing 1 required positional argument: 'message'",
            ));
        };
        let request_url: Option<String> = p.opt("request_url")?;
        p.done()?;
        let message = recs.model("mail.message").browse(ids_of_value(&message_value));
        let body = message.get("body").await?;
        let mut urls: Vec<String> = Vec::new();
        if !odoo_tools::mail::is_html_empty(body.as_str()) {
            urls = message_urls(&body)?;
            if let Some(request_url) = &request_url {
                // urls = list(filter(lambda url: not ignore_pattern.match(url), urls))
                let pattern = ignore_pattern(request_url)?;
                urls.retain(|url| !pattern.is_match(url));
            }
        }
        // Python: requests_session = requests.Session() — dropped with the
        // link preview tool (see `get_link_preview_from_url`).
        let mut message_link_previews_ok = recs.model("mail.message.link.preview");
        let mut link_previews_values: Vec<(usize, Object)> = Vec::new(); // list of (sequence, values)
        let mut message_link_previews_values: Vec<(usize, Records)> = Vec::new(); // list of (sequence, mail.link.preview record)
        let mut message_link_preview_by_url: HashMap<String, Records> = HashMap::new();
        for message_link_preview in message.sudo(true).recs("message_link_preview_ids").await?.iter() {
            let source_url = message_link_preview.recs("link_preview_id").await?.get("source_url").await?;
            message_link_preview_by_url.insert(source_url.as_str().unwrap_or_default().to_string(), message_link_preview);
        }
        let mut link_preview_by_url: HashMap<String, Records> = HashMap::new();
        if message_link_preview_by_url.len() != urls.len() {
            // don't make the query if all `mail.message.link.preview` have been found
            let domain = v!([v!(["source_url", "in", Value::from_vec(urls.clone())])]);
            for link_preview in recs.model("mail.link.preview").search(&domain, 0, None, None).await?.iter() {
                let source_url = link_preview.get("source_url").await?;
                link_preview_by_url.insert(source_url.as_str().unwrap_or_default().to_string(), link_preview);
            }
        }
        for (index, url) in urls.iter().enumerate() {
            if let Some(message_link_preview) = message_link_preview_by_url.get(url) {
                message_link_preview.set("sequence", v!(index)).await?;
                message_link_previews_ok = message_link_previews_ok.concat_one(message_link_preview)?;
            } else if let Some(link_preview) = link_preview_by_url.get(url) {
                message_link_previews_values.push((index, link_preview.clone()));
            } else {
                let throttled = ret_value(
                    recs.call("_is_domain_thottled", &[v!(url)], &Object::new()).await?,
                    "mail.link.preview._is_domain_thottled",
                )?
                .is_truthy();
                if !throttled {
                    if let Some(link_preview_values) = get_link_preview_from_url(url).await? {
                        link_previews_values.push((index, link_preview_values));
                    }
                }
            }
            if message_link_previews_ok.len()
                + message_link_previews_values.len()
                + link_previews_values.len()
                > 4
            {
                break;
            }
        }
        let values_list: Vec<Object> =
            link_previews_values.iter().map(|(_, values)| values.clone()).collect();
        let created = recs.model("mail.link.preview").create(values_list).await?;
        let mut new_link_preview_by_url: HashMap<String, Records> = HashMap::new();
        for link_preview in created.iter() {
            let source_url = link_preview.get("source_url").await?;
            new_link_preview_by_url.insert(source_url.as_str().unwrap_or_default().to_string(), link_preview);
        }
        for (sequence, values) in &link_previews_values {
            let source_url = values.get("source_url").and_then(Value::as_str).unwrap_or_default();
            let Some(link_preview) = new_link_preview_by_url.get(source_url) else {
                return Err(OdooError::internal(format!(
                    "_create_from_message_and_notify: no link preview created for {source_url:?}"
                )));
            };
            message_link_previews_values.push((*sequence, link_preview.clone()));
        }
        let mut message_link_previews_vals: Vec<Object> = Vec::new();
        for (sequence, link_preview) in &message_link_previews_values {
            message_link_previews_vals.push(vals! {
                "sequence": *sequence,
                "link_preview_id": id_value(link_preview)?,
                "message_id": id_value(&message)?,
            });
        }
        message_link_previews_ok = message_link_previews_ok.concat_one(
            &recs.model("mail.message.link.preview").create(message_link_previews_vals).await?,
        )?;
        // (message.sudo().message_link_preview_ids - message_link_previews_ok)._unlink_and_notify()
        let stale = message
            .sudo(true)
            .recs("message_link_preview_ids")
            .await?
            .difference(&message_link_previews_ok)?;
        stale.call("_unlink_and_notify", &[], &Object::new()).await?;
        // Python: Store(bus_channel=message).add(message, "_store_message_link_previews_fields")
        todo!("TODO(port): mail_link_preview.py:101 uses mail.tools.discuss.Store (mail tools unit)")
    }
}

method! {
    /// `_is_link_preview_enabled(self)` (mail_link_preview.py:104),
    /// `@api.model`: the link previews are enabled while the throttle
    /// parameter allows calls.
    pub async fn _is_link_preview_enabled(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let link_preview_throttle = ret_value(
            recs.model("ir.config_parameter")
                .sudo(true)
                .call("get_int", &[v!("mail.link_preview_throttle"), v!(99)], &Object::new())
                .await?,
            "ir.config_parameter.get_int",
        )?;
        Ok(Ret::Value(Value::Bool(link_preview_throttle.to_i64().unwrap_or(0) > 0)))
    }
}

method! {
    /// `_is_domain_thottled(url)` (mail_link_preview.py:108): whether the
    /// domain of the URL has been previewed too much recently.
    ///
    /// TODO(port): everything after the domain extraction is ported in
    /// Python's shape, but `urllib.parse.urlparse(url).netloc` needs the
    /// `url` crate ([workspace.dependencies] has it; the unit crate does not
    /// list it), so the whole body stays a gap until then.
    pub async fn _is_domain_thottled(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let Some(url): Option<String> = p.opt("url")? else {
            return Err(OdooError::internal(
                "_is_domain_thottled() missing 1 required positional argument: 'url'",
            ));
        };
        p.done()?;
        let _ = (recs, url);
        todo!("TODO(port): mail_link_preview.py:109 urllib.parse.urlparse(url).netloc needs the url crate (not listed in the unit dependencies)")
    }
}

method! {
    /// `_search_or_create_from_url(url)` (mail_link_preview.py:118),
    /// `@api.model`: return the URL preview, first from the database if
    /// available otherwise make the request.
    pub async fn _search_or_create_from_url(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let Some(url): Option<String> = p.opt("url")? else {
            return Err(OdooError::internal(
                "_search_or_create_from_url() missing 1 required positional argument: 'url'",
            ));
        };
        p.done()?;
        let domain = v!([v!(["source_url", "=", url.clone()])]);
        let preview = recs.model("mail.link.preview").search(&domain, 0, None, None).await?;
        if preview.is_empty() {
            let throttled = ret_value(
                recs.call("_is_domain_thottled", &[v!(url.clone())], &Object::new()).await?,
                "mail.link.preview._is_domain_thottled",
            )?
            .is_truthy();
            if throttled {
                return Ok(recs.model("mail.link.preview").into());
            }
            let Some(preview_values) = get_link_preview_from_url(&url).await? else {
                return Ok(recs.model("mail.link.preview").into());
            };
            let created = recs.model("mail.link.preview").create(vec![preview_values]).await?;
            return Ok(created.into());
        }
        Ok(preview.into())
    }
}

method! {
    /// `_store_link_preview_fields(self, res)` (mail_link_preview.py:130):
    /// the fields the discuss `Store` reads on a link preview.
    ///
    /// TODO(port): the body needs `mail.tools.discuss.Store.FieldList`, not
    /// ported yet (mail tools unit); the `res` parameter will then carry the
    /// field list instead of a plain value.
    pub async fn _store_link_preview_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        p.done()?;
        todo!("TODO(port): mail_link_preview.py:130 uses mail.tools.discuss.Store.FieldList (mail tools unit)")
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::fields::{FieldArgs, IndexSpec};

    #[test]
    fn test_meta_and_fields_match_the_python_definitions() {
        let def = MailLinkPreview;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        // _name, _inherit, _description, _rec_name
        assert_eq!(meta.name.as_deref(), Some("mail.link.preview"));
        assert_eq!(meta.inherit, vec!["bus.listener.mixin".to_string()]);
        assert_eq!(meta.description.as_deref(), Some("Store link preview data"));
        assert_eq!(meta.rec_name.as_deref(), Some("source_url"));
        // `_unique_source_url = models.UniqueIndex("(source_url)")`
        assert_eq!(meta.indexes.len(), 1);
        assert_eq!(meta.indexes[0].name, "_unique_source_url");
        assert_eq!(meta.indexes[0].get_definition(), "UNIQUE INDEX (source_url)");

        let fields = def.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "source_url", "og_type", "og_title", "og_site_name", "og_image", "og_description",
                "og_mimetype", "image_mimetype", "create_date", "message_link_preview_ids",
            ]
        );
        let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        // source_url: Char('URL', required=True)
        let source_url = field("source_url");
        assert_eq!(source_url.string.as_deref(), Some("URL"));
        assert_eq!(source_url.required, Some(true));
        // og_description: Text('Description')
        assert_eq!(field("og_description").ty, odoo_orm::fields::FieldType::Text);
        // create_date: Datetime(index=True) — the redeclaration of the
        // log-access field, like in Python
        assert_eq!(field("create_date").index, Some(IndexSpec::BTree));
        // message_link_preview_ids: One2many(..., groups="base.group_erp_manager")
        let previews = field("message_link_preview_ids");
        assert_eq!(previews.comodel(), Some("mail.message.link.preview"));
        let FieldArgs::One2many { inverse_name, .. } = &previews.args else {
            panic!("message_link_preview_ids is a One2many");
        };
        assert_eq!(inverse_name.as_deref(), Some("link_preview_id"));
        assert_eq!(
            previews.groups.as_ref().map(|g| match g {
                odoo_orm::fields::GroupsSpec::XmlIds(xmlids) => xmlids.to_string(),
                _ => String::new(),
            }),
            Some("base.group_erp_manager".to_string())
        );
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = MailLinkPreview.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_create_from_message_and_notify",
                "_is_link_preview_enabled",
                "_is_domain_thottled",
                "_search_or_create_from_url",
                "_store_link_preview_fields",
            ]
        );
        for name in ["_create_from_message_and_notify", "_is_link_preview_enabled", "_search_or_create_from_url"] {
            let method = methods.iter().find(|m| m.name == name).unwrap();
            assert!(method.flags.model, "{name} is @api.model");
        }
    }

    /// The `ignore_pattern` of `_create_from_message_and_notify`
    /// (mail_link_preview.py:44): the URLs served by the request host itself
    /// (odoo/web/chat paths) are not previewed.
    #[test]
    fn test_ignore_pattern() {
        let pattern = ignore_pattern("https://mycompany1").unwrap();
        assert!(pattern.is_match("https://mycompany1odoo/web"));
        assert!(pattern.is_match("https://mycompany1web/login"));
        assert!(pattern.is_match("https://mycompany1chat/26"));
        assert!(pattern.is_match("https://mycompany1odoo#action=99"));
        assert!(!pattern.is_match("https://mycompany1other/path"));
        assert!(!pattern.is_match("https://mycompany1"));
        // the request url is escaped before the match (`re.escape`)
        let pattern = ignore_pattern("https://my.company:8069/path").unwrap();
        assert!(pattern.is_match("https://my.company:8069/pathweb/"));
        assert!(!pattern.is_match("https://my.company:8069/Xpathweb/"));
    }
}
