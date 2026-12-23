//! Port of the ORM / TOOLS / SECURITY sections of
//! `odoo/addons/mail/models/mail_render_mixin.py` (unit
//! mail-mdl-mail_render_mixin): `_compute_render_model`, `_build_expression`,
//! `create`, `write`, `_update_field_translations`, `_replace_local_links`,
//! `_render_encapsulate`, `_prepend_preview` and the restricted-rendering
//! checks. The RENDERING section lives in the sibling module `render`, the
//! module-level helpers in `tools`.

use std::sync::LazyLock;

use odoo::prelude::*;
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::prelude::*;
use regex::Regex;

use super::{db_id, ids_of_value, rec_ids_value, ret_records, ret_value, unrestricted_rendering};
use super::tools;

/// `_logger = logging.getLogger(__name__)` (mail_render_mixin.py:21).
pub(super) const LOGGER_NAME: &str = "odoo.addons.mail.models.mail_render_mixin";

// ---------------------------------------------------------------------------
// `_replace_local_links` patterns (mail_render_mixin.py:179-189).
//
// The Python patterns use lookahead assertions (`(?=\s)`) which the `regex`
// crate does not support; they are folded into the pattern: the whitespace
// the lookahead asserts is consumed by the leading `\s`, and the `[^>]*\s`
// run before the attribute becomes optional (`(?:[^>]*\s)?`) so that the same
// character may serve as the `\s` of `\ssrc="`. The style-url pattern's
// `/(?:[^'")]|(?!&\#34;)|(?!&\#39;))+` reduces to `/[^'")]*`: the zero-width
// branches only ever end the run at a quote or parenthesis (they match empty
// where `[^'")]` fails), so the URL stops at the first `'`/`"`/`)` either way.
// ---------------------------------------------------------------------------

/// `(<(?:img|v:fill|v:image)(?=\s)[^>]*\ssrc=")(/[^/][^"]+)` — the src of
/// images / v:fill / v:image.
static RE_SRC: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(<(?:img|v:fill|v:image)\s(?:[^>]*\s)?src=")(/[^/][^"]+)"#).unwrap());

/// `(<a(?=\s)[^>]*\shref=")(/[^/][^"]+)` — the href of links (mailto does not
/// match).
static RE_HREF: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(<a\s(?:[^>]*\s)?href=")(/[^/][^"]+)"#).unwrap());

/// `(<[\w-]+(?=\s)[^>]*\sbackground=")(/[^/][^"]+)` — `background="url"`.
static RE_BACKGROUND: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(<[\w-]+\s(?:[^>]*\s)?background=")(/[^/][^"]+)"#).unwrap());

/// The VERBOSE style-url pattern — `(<[^>]+\bstyle=['"][^'"]+\burl\(
/// (?:&\#34;|'|&quot;|&\#39;|")?)(/(?:[^'")]|(?!&\#34;)|(?!&\#39;))+)`.
static RE_STYLE_URL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(<[^>]+\bstyle=['"][^'"]+\burl\((?:&\#34;|'|&quot;|&\#39;|")?)(/[^'")]*)"#).unwrap()
});

/// `getattr(field, 'render_engine', 'inline_template')`
/// (mail_render_mixin.py:303): `FieldDef` cannot carry the mail mixin's
/// `render_engine` field parameter (see the unit status file), so every field
/// reads as the Python default.
pub(super) fn field_render_engine(_field: &FieldDef) -> &'static str {
    "inline_template"
}

/// The `vals_list` of a `@api.model_create_multi` override: a list of dicts,
/// or a single dict (the shape the base `create` accepts over RPC).
fn vals_list_of(value: &Value) -> OdooResult<Vec<Object>> {
    match value {
        Value::Object(_) => Ok(vec![Object::from_value(value)?]),
        Value::Array(_) | Value::Tuple(_) => {
            let mut vals_list = Vec::new();
            for item in value.as_slice().unwrap_or_default() {
                vals_list.push(Object::from_value(item)?);
            }
            Ok(vals_list)
        }
        Value::Null => Ok(Vec::new()),
        _ => Err(OdooError::internal("create() expects a dict or a list of dicts")),
    }
}

/// Push a lang into the `tools.OrderedSet` of langs (insertion order kept,
/// duplicates dropped).
fn push_unique_lang(langs: &mut Vec<Option<String>>, lang: Option<String>) {
    if !langs.contains(&lang) {
        langs.push(lang);
    }
}

/// The lang a translation dict key stands for, as the `with_context` value.
fn lang_context_value(lang: &Option<String>) -> Value {
    lang.clone().map_or(Value::Null, Value::from)
}

method! {
    /// `_compute_render_model(self)` (mail_render_mixin.py:76): give the target
    /// model for rendering. Void by default as models inheriting from
    /// ``mail.render.mixin`` should define how to find this model.
    pub(super) async fn _compute_render_model(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `self.render_model = False`
        recs.set("render_model", Value::Bool(false)).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_build_expression(field_name, sub_field_name, null_value)` —
    /// `@api.model` (mail_render_mixin.py:82): returns a placeholder expression
    /// for use in a template field, based on the values provided in the
    /// placeholder assistant.
    ///
    /// :param field_name: main field name
    /// :param sub_field_name: sub field name (M2O)
    /// :param null_value: default value if the target value is empty
    /// :return: final placeholder expression
    pub(super) async fn _build_expression(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = recs;
        let mut p = Params::new(args, kwargs);
        let field_name: Value = p.get("field_name", Value::Bool(false))?;
        let sub_field_name: Value = p.get("sub_field_name", Value::Bool(false))?;
        let null_value: Value = p.get("null_value", Value::Bool(false))?;
        p.done()?;
        // Python: `expression = ''; if field_name: expression = "{{ object." + field_name ...`
        let mut expression = String::new();
        if field_name.is_truthy() {
            expression = format!("{{{{ object.{}", field_name.to_string());
            if sub_field_name.is_truthy() {
                expression.push_str(&format!(".{}", sub_field_name.to_string()));
            }
            if null_value.is_truthy() {
                expression.push_str(&format!(" ||| {}", null_value.to_string()));
            }
            expression.push_str(" }}");
        }
        Ok(Ret::Value(Value::from(expression)))
    }
}

method! {
    /// `create(vals_list)` — `@api.model_create_multi`
    /// (mail_render_mixin.py:109).
    pub(super) async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list_value: Value = p.get("vals_list", Value::Null)?;
        p.done()?;
        let vals_list = vals_list_of(&vals_list_value)?;
        let record = ret_records(cx.call_super(recs, args, kwargs).await?, recs, "super().create")?;
        if unrestricted_rendering(recs.model_name()) {
            // If the rendering is unrestricted (e.g. mail.template), check the
            // user is part of the mail editor group to create a new template if
            // the template is dynamic
            // Python: `langs = tools.OrderedSet([self.env.lang])`
            let mut langs: Vec<Option<String>> = Vec::new();
            push_unique_lang(&mut langs, recs.env().lang().await?);
            for vals in &vals_list {
                for (fname, value) in vals {
                    let Some(field) = recs.class().field(fname) else { continue };
                    // Python: `if field.translate and isinstance(value, dict): langs.update(value)`
                    if field.is_translated() {
                        if let Some(translation_keys) = value.as_object() {
                            for key in translation_keys.keys() {
                                push_unique_lang(&mut langs, Some(key.clone()));
                            }
                        }
                    }
                }
            }
            for lang in &langs {
                let record = record.with_context(vals! {"lang": lang_context_value(lang)});
                ret_value(
                    record.call("_check_access_right_dynamic_template", &[], &Object::new()).await?,
                    "mail.render.mixin._check_access_right_dynamic_template",
                )?;
            }
        }
        Ok(Ret::Records(record))
    }
}

method! {
    /// `write(vals)` (mail_render_mixin.py:125).
    pub(super) async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_value: Value = p.get("vals", Value::Null)?;
        p.done()?;
        let vals = Object::from_value(&vals_value)?;
        cx.call_super(recs, args, kwargs).await?;
        if unrestricted_rendering(recs.model_name()) {
            // If the rendering is unrestricted (e.g. mail.template), check the
            // user is part of the mail editor group to modify a template if the
            // template is dynamic
            let mut langs: Vec<Option<String>> = Vec::new();
            push_unique_lang(&mut langs, recs.env().lang().await?);
            for (fname, value) in &vals {
                let Some(field) = recs.class().field(fname) else { continue };
                if field.is_translated() {
                    if let Some(translation_keys) = value.as_object() {
                        for key in translation_keys.keys() {
                            push_unique_lang(&mut langs, Some(key.clone()));
                        }
                    }
                }
            }
            for lang in &langs {
                let recs = recs.with_context(vals! {"lang": lang_context_value(lang)});
                ret_value(
                    recs.call("_check_access_right_dynamic_template", &[], &Object::new()).await?,
                    "mail.render.mixin._check_access_right_dynamic_template",
                )?;
            }
        }
        // Python: `return True`
        Ok(Ret::Value(v!(true)))
    }
}

method! {
    /// `_update_field_translations(field_name, translations, digest=None,
    /// source_lang='')` (mail_render_mixin.py:139).
    pub(super) async fn _update_field_translations(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _field_name: String = p.get("field_name", String::new())?;
        let translations: Object = match p.opt("translations")? {
            Some(translations) => translations,
            None => {
                return Err(OdooError::internal(
                    "_update_field_translations() missing 1 required positional argument: 'translations'",
                ))
            }
        };
        // Python `digest` is a callable; it cannot travel through a dynamic
        // call (contract §13) and is forwarded untouched to `super()`.
        let _digest: Option<Value> = p.opt("digest")?;
        let _source_lang: String = p.get("source_lang", String::new())?;
        p.done()?;
        let res = cx.call_super(recs, args, kwargs).await?;
        if unrestricted_rendering(recs.model_name()) {
            for lang in translations.keys() {
                // If the rendering is unrestricted (e.g. mail.template), check the
                // user is part of the mail editor group to modify a template if the
                // template is dynamic
                let recs = recs.with_context(vals! {"lang": Value::from(lang.clone())});
                ret_value(
                    recs.call("_check_access_right_dynamic_template", &[], &Object::new()).await?,
                    "mail.render.mixin._check_access_right_dynamic_template",
                )?;
            }
        }
        Ok(res)
    }
}

/// One `_replace_local_links` substitution pass: rewrite every match's second
/// group with `urls.urljoin(base_url, url)`, resolving the base url lazily on
/// the first match (the Python closure's `_sub_relative2absolute.base_url`).
async fn substitute_relative2absolute(
    html: &str,
    regex: &Regex,
    base_url: &mut Option<String>,
    recs: &Records,
) -> OdooResult<String> {
    let mut out = String::with_capacity(html.len());
    let mut last = 0usize;
    for captures in regex.captures_iter(html) {
        let whole = captures.get(0).expect("group 0 always matches");
        out.push_str(&html[last..whole.start()]);
        let base = match base_url {
            Some(base) => base.clone(),
            None => {
                // compute here to do it only if really necessary
                let url = ret_value(
                    recs.model("ir.config_parameter")
                        .sudo(true)
                        .call("get_str", &[v!("web.base.url")], &Object::new())
                        .await?,
                    "ir.config_parameter.get_str",
                )?;
                let url = url.to_string();
                *base_url = Some(url.clone());
                url
            }
        };
        let url = captures.get(2).map(|m| m.as_str()).unwrap_or_default();
        out.push_str(&captures[1]);
        out.push_str(&odoo_tools::urls::urljoin(&base, url)?);
        last = whole.end();
    }
    out.push_str(&html[last..]);
    Ok(out)
}

method! {
    /// `_replace_local_links(html, base_url=None)` (mail_render_mixin.py:152):
    /// replace local links by absolute links. It is required in various cases,
    /// for example when sending emails on chatter or sending mass mailings. It
    /// replaces
    ///
    ///  * href of links (mailto will not match the regex)
    ///  * src of images/v:fill/v:image (base64 hardcoded data will not match the regex)
    ///  * styling using url like background-image: url or background="url"
    ///
    /// It is done using regex because it is shorter than using an html parser
    /// to create a potentially complex soupe and hope to have a result that
    /// has not been harmed.
    pub(super) async fn _replace_local_links(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let html: Value = p.get("html", Value::Bool(false))?;
        let base_url: Option<String> = p.opt("base_url")?;
        p.done()?;
        if !html.is_truthy() {
            return Ok(Ret::Value(html));
        }
        // Python: `assert isinstance(html, str)`
        let Some(html_str) = html.as_str() else {
            return Err(OdooError::internal("AssertionError: _replace_local_links expects a str"));
        };
        let mut base_url = base_url;
        let mut html = html_str.to_string();
        // Python: `Wrapper = html.__class__` ... `return Wrapper(html)` — the
        // port has no Markup marker; the result is a plain string.
        for regex in [&*RE_SRC, &*RE_HREF, &*RE_BACKGROUND, &*RE_STYLE_URL] {
            html = substitute_relative2absolute(&html, regex, &mut base_url, recs).await?;
        }
        Ok(Ret::Value(Value::from(html)))
    }
}

method! {
    /// `_render_encapsulate(layout_xmlid, html, add_context=None,
    /// context_record=None)` — `@api.model` (mail_render_mixin.py:193):
    /// encapsulate html content (i.e. an email body) in a layout containing
    /// more complex html. Used to generate a 'email friendly' content from
    /// simple html content.
    ///
    /// Typical usage: encapsulate content in email layouts like
    /// 'mail_notification_layout' or 'mail_notification_light'. Also used for
    /// digest layouts. This leads to some default rendering values being
    /// computed here, often used in those templates.
    pub(super) async fn _render_encapsulate(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let layout_xmlid: String = p.get("layout_xmlid", String::new())?;
        let html: Value = p.get("html", Value::Bool(false))?;
        let add_context: Option<Object> = p.opt("add_context")?;
        let context_record_value: Option<Value> = p.opt("context_record")?;
        p.done()?;
        // Python passes the recordset; it travels through the dynamic call as a
        // (model_name, [ids]) pair (the shape the mail_thread and
        // mail.call.artifact units build — contract §13).
        let context_record: Option<Records> = match context_record_value {
            Some(value) if value.is_truthy() => {
                let parts = value.as_slice().filter(|parts| parts.len() == 2).ok_or_else(|| {
                    OdooError::internal("_render_encapsulate: context_record must be a (model_name, [ids]) pair")
                })?;
                let model = parts[0].as_str().ok_or_else(|| {
                    OdooError::internal("_render_encapsulate: context_record model must be a string")
                })?;
                Some(recs.env().model(model).browse(ids_of_value(&parts[1])))
            }
            _ => None,
        };
        let add_context = add_context.unwrap_or_default();
        let mut template_ctx = Object::new();
        // Python: `{'body': html, 'record': context_record, 'record_name': ..., **(add_context or {})}`
        template_ctx.insert("body".to_string(), html.clone());
        template_ctx.insert(
            "record".to_string(),
            match &context_record {
                Some(record) => rec_ids_value(record)?,
                None => Value::Null,
            },
        );
        let record_name = match add_context.get("record_name") {
            Some(value) => value.clone(),
            None => match &context_record {
                Some(record) => record.get("display_name").await?,
                None => v!(""),
            },
        };
        template_ctx.insert("record_name".to_string(), record_name.clone());
        for (key, value) in &add_context {
            template_ctx.insert(key.clone(), value.clone());
        }

        // Python: `subtype = (add_context or {}).get('subtype',
        //           self.env['mail.message.subtype'].sudo())` — a recordset; it
        // travels as its ids (an empty recordset reads as the falsy default).
        let subtype: Option<Records> = add_context
            .get("subtype")
            .filter(|value| value.is_truthy())
            .map(|value| recs.model("mail.message.subtype").browse(ids_of_value(value)));
        // the 'mail_notification_light' expects a mail.message 'message' context, let's give it one
        if !template_ctx.get("message").is_some_and(Value::is_truthy) {
            let mut msg_vals = vals! {"body": html.clone()};
            if let Some(record) = &context_record {
                msg_vals.insert("model".to_string(), v!(record.model_name()));
                msg_vals.insert("res_id".to_string(), Value::Int(db_id(&record.id()?)?));
            }
            // Python stores `self.env['mail.message'].sudo().new(msg_vals)` — an
            // unsaved record cannot travel through the dynamic call; the port
            // passes the field values it was built with (see the status file).
            template_ctx.insert("message".to_string(), Value::Object(msg_vals));
        }
        // other message info
        match &subtype {
            None => {
                template_ctx.insert("is_discussion".to_string(), v!(false));
                template_ctx.insert("subtype_internal".to_string(), v!(false));
            }
            Some(subtype) => {
                if !template_ctx.contains_key("is_discussion") {
                    let mt_comment = ret_value(
                        recs.model("ir.model.data")
                            .call("_xmlid_to_res_id", &[v!("mail.mt_comment")], &Object::new())
                            .await?,
                        "ir.model.data._xmlid_to_res_id",
                    )?;
                    // Python: `subtype.id == self.env['ir.model.data']._xmlid_to_res_id('mail.mt_comment')`
                    let is_discussion = subtype.id().ok().and_then(|id| id.as_i64()) == mt_comment.as_i64();
                    template_ctx.insert("is_discussion".to_string(), Value::from(is_discussion));
                }
                if !template_ctx.contains_key("subtype_internal") {
                    template_ctx.insert("subtype_internal".to_string(), subtype.get("is_internal").await?);
                }
            }
        }
        template_ctx
            .entry("subtype".to_string())
            .or_insert_with(|| match &subtype {
                Some(subtype) => rec_ids_value(subtype).unwrap_or(Value::Bool(false)),
                None => Value::Bool(false),
            });
        // record info
        if !template_ctx.contains_key("model_description") {
            let value = match &context_record {
                Some(record) => {
                    // Python: `self.env['ir.model']._get(context_record._name).display_name`
                    let ir_model = ret_records(
                        recs.model("ir.model").call("_get", &[v!(record.model_name())], &Object::new()).await?,
                        &recs.model("ir.model"),
                        "ir.model._get",
                    )?;
                    if ir_model.is_empty() {
                        Value::Bool(false)
                    } else {
                        ir_model.get("display_name").await?
                    }
                }
                None => Value::Bool(false),
            };
            template_ctx.insert("model_description".to_string(), value);
        }
        let subtitles = match template_ctx.get("subtitles") {
            Some(value) => value.as_slice().map(<[Value]>::to_vec).unwrap_or_else(|| vec![value.clone()]),
            None => match recs.env().context().get("email_notification_subtitles") {
                Some(value) => value.as_slice().map(<[Value]>::to_vec).unwrap_or_else(|| vec![value.clone()]),
                // Python: `self.env.context.get('email_notification_subtitles', [record_name])`
                None => vec![record_name.clone()],
            },
        };
        // Python: `template_ctx['subtitles'] = [str(sub) for sub in subtitles]`
        template_ctx.insert(
            "subtitles".to_string(),
            Value::from_vec(subtitles.iter().map(Value::to_string).collect::<Vec<_>>()),
        );
        template_ctx
            .entry("subtitles_highlight_index".to_string())
            .or_insert_with(|| {
                recs.env()
                    .context()
                    .get("email_notification_subtitles_highlight_index")
                    .cloned()
                    .unwrap_or(v!(0))
            });
        // user / environment
        template_ctx.entry("author_user".to_string()).or_insert_with(|| v!(false));
        if !template_ctx.contains_key("company") {
            // Python: `context_record._mail_get_companies(default=self.env.company)[context_record.id]
            //          if context_record else self.env.company` — the companies
            // travel as `{record id: company ids}` (contract §13).
            let company: Value = match &context_record {
                Some(record) => {
                    let default_company = recs.env().company().await?;
                    let companies = ret_value(
                        record
                            .call("_mail_get_companies", &[], &vals! {"default": rec_ids_value(&default_company)?})
                            .await?,
                        "mail.thread._mail_get_companies",
                    )?;
                    let record_id = db_id(&record.id()?)?;
                    companies
                        .get(&record_id.to_string())
                        .cloned()
                        .ok_or_else(|| OdooError::internal(format!("KeyError: {record_id}")))?
                }
                None => rec_ids_value(&recs.env().company().await?)?,
            };
            template_ctx.insert("company".to_string(), company);
        }
        template_ctx.entry("email_add_signature".to_string()).or_insert_with(|| v!(false));
        // Python: `template_ctx.setdefault('lang', self.env.lang)`
        let env_lang = recs.env().lang().await.unwrap_or_default();
        template_ctx
            .entry("lang".to_string())
            .or_insert_with(|| env_lang.clone().map_or(Value::Null, Value::from));
        template_ctx.entry("signature".to_string()).or_insert_with(|| v!(""));
        template_ctx.entry("show_unfollow".to_string()).or_insert_with(|| v!(false));
        template_ctx.entry("website_url".to_string()).or_insert_with(|| v!(""));
        // display: actions / buttons
        template_ctx.entry("button_access".to_string()).or_insert_with(|| v!(false));
        template_ctx.entry("has_button_access".to_string()).or_insert_with(|| v!(false));
        // display
        template_ctx
            .entry("email_notification_force_header".to_string())
            .or_insert_with(|| recs.env().context().get("email_notification_force_header").cloned().unwrap_or(v!(false)));
        template_ctx
            .entry("email_notification_force_footer".to_string())
            .or_insert_with(|| recs.env().context().get("email_notification_force_footer").cloned().unwrap_or(v!(false)));
        template_ctx
            .entry("email_notification_allow_header".to_string())
            .or_insert_with(|| recs.env().context().get("email_notification_allow_header").cloned().unwrap_or(v!(true)));
        template_ctx
            .entry("email_notification_allow_footer".to_string())
            .or_insert_with(|| recs.env().context().get("email_notification_allow_footer").cloned().unwrap_or(v!(false)));
        // Python: `template_ctx.setdefault('is_html_empty', is_html_empty)` — the
        // callable has no `Value` (contract §13) and is dropped (status file).

        let html = ret_value(
            recs.model("ir.qweb")
                .call(
                    "_render",
                    &[v!(layout_xmlid.clone()), Value::Object(template_ctx)],
                    &vals! {"minimal_qcontext": true, "raise_if_not_found": false},
                )
                .await?,
            "ir.qweb._render",
        )?;
        if !html.is_truthy() {
            // Python: `_logger.warning('QWeb template %s not found when rendering encapsulation template.' % (layout_xmlid))`
            log::warn!(target: LOGGER_NAME, "QWeb template {} not found when rendering encapsulation template.", layout_xmlid);
        }
        let base_url = match &context_record {
            Some(record) => Value::from(record.get_base_url().await?),
            None => Value::Null,
        };
        let html = ret_value(
            recs.model("mail.render.mixin")
                .call("_replace_local_links", &[html], &vals! {"base_url": base_url})
                .await?,
            "mail.render.mixin._replace_local_links",
        )?;
        Ok(Ret::Value(html))
    }
}

method! {
    /// `_prepend_preview(html, preview)` — `@api.model`
    /// (mail_render_mixin.py:264): prepare the email body before sending. Add
    /// the text preview at the beginning of the mail. The preview text is
    /// displayed bellow the mail subject of most mail client (gmail,
    /// outlook...).
    ///
    /// :param html: html content for which we want to prepend a preview
    /// :param preview: the preview to add before the html content
    /// :return: html with preprended preview
    pub(super) async fn _prepend_preview(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = recs;
        let mut p = Params::new(args, kwargs);
        let html: Value = p.get("html", Value::Bool(false))?;
        let preview_value: Value = p.get("preview", Value::Bool(false))?;
        p.done()?;
        // Python: `if preview: preview = preview.strip()`
        let preview: Option<String> = preview_value
            .as_str()
            .filter(|_| preview_value.is_truthy())
            .map(|text| text.trim().to_string());
        let preview_markup = odoo_tools::rendering_tools::convert_inline_template_to_qweb(preview.as_deref());
        if preview.as_deref().is_some_and(|preview| !preview.is_empty()) {
            // Python: `Markup("""
            //               <div style="display:none;font-size:1px;height:0px;width:0px;opacity:0;">
            //                   {}
            //               </div>
            //           """).format(preview_markup)`
            let html_preview = format!(
                "\n                <div style=\"display:none;font-size:1px;height:0px;width:0px;opacity:0;\">\n                    {preview_markup}\n                </div>\n            "
            );
            // Python passes `html` as-is; a falsy body prepends onto '' (a
            // `prepend_html_content(False, ...)` would be a TypeError).
            let html_body = html.as_str().unwrap_or_default();
            return Ok(Ret::Value(Value::from(odoo_tools::mail::prepend_html_content(html_body, &html_preview))));
        }
        Ok(Ret::Value(html))
    }
}

method! {
    /// `_is_restricted(self)` (mail_render_mixin.py:292).
    pub(super) async fn _is_restricted(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `not self._unrestricted_rendering
        //          and self.env.context.get("bypass_restricted_rendering") is not BYPASS_RESTRICTED_RENDERING
        //          and not self.env.is_admin()
        //          and not self.env.user.has_group('mail.group_mail_template_editor')`
        let has_group = ret_value(
            recs.env()
                .user()
                .call("has_group", &[v!("mail.group_mail_template_editor")], &Object::new())
                .await?,
            "res.users.has_group",
        )?
        .is_truthy();
        let restricted = !unrestricted_rendering(recs.model_name())
            && !tools::bypasses_restricted_rendering(recs.env().context())
            && !recs.env().is_admin().await?
            && !has_group;
        Ok(Ret::Value(Value::from(restricted)))
    }
}

method! {
    /// `_has_unsafe_expression(self)` (mail_render_mixin.py:300).
    pub(super) async fn _has_unsafe_expression(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for template in recs.sudo(true).iter() {
            // Python: `for fname, field in template._fields.items()`
            for field in template.class().fields.values() {
                let engine = field_render_engine(field);
                let template_src = template.get(&field.name).await?;
                let render_model = template.get("render_model").await?;
                let args = &[template_src, render_model, Value::from(field.name.clone())];
                let unsafe_found = if engine == "qweb" || engine == "qweb_view" {
                    ret_value(
                        template.call("_has_unsafe_expression_template_qweb", args, &Object::new()).await?,
                        "_has_unsafe_expression_template_qweb",
                    )?
                } else {
                    ret_value(
                        template.call("_has_unsafe_expression_template_inline_template", args, &Object::new()).await?,
                        "_has_unsafe_expression_template_inline_template",
                    )?
                }
                .is_truthy();
                if unsafe_found {
                    return Ok(Ret::Value(v!(true)));
                }
            }
        }
        Ok(Ret::Value(v!(false)))
    }
}

method! {
    /// `_has_unsafe_expression_template_qweb(template_src, model, fname=None)`
    /// — `@api.model` (mail_render_mixin.py:312).
    pub(super) async fn _has_unsafe_expression_template_qweb(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let template_src: Value = p.get("template_src", Value::Bool(false))?;
        let model: String = p.get("model", String::new())?;
        let _fname: Option<Value> = p.opt("fname")?;
        p.done()?;
        if template_src.is_truthy() {
            // Python: `node = html.fragment_fromstring(template_src, create_parent='div')`
            // then `self.env["ir.qweb"].with_context(
            //           raise_on_forbidden_code_for_model=model)._generate_code(node)`;
            // the port passes the source wrapped in the fragment container <div>
            // and lets ir.qweb parse it (unit base-ir-qweb).
            let source = format!("<div>{}</div>", template_src.to_string());
            let result = recs
                .model("ir.qweb")
                .with_context(vals! {"raise_on_forbidden_code_for_model": model})
                .call("_generate_code", &[Value::from(source)], &Object::new())
                .await;
            match result {
                // Python: `except PermissionError: return True` — the port's
                // PermissionError carries in the error text (the ir.qweb unit
                // raises it through the dynamic call boundary).
                Err(err) if err.to_string().contains("PermissionError") => return Ok(Ret::Value(v!(true))),
                Ok(_) => {}
                Err(err) => return Err(err),
            }
        }
        Ok(Ret::Value(v!(false)))
    }
}

method! {
    /// `_has_unsafe_expression_template_inline_template(template_txt, model,
    /// fname=None)` — `@api.model` (mail_render_mixin.py:322).
    pub(super) async fn _has_unsafe_expression_template_inline_template(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret> {
        let mut p = Params::new(args, kwargs);
        let template_txt: Value = p.get("template_txt", Value::Bool(false))?;
        let model: String = p.get("model", String::new())?;
        let _fname: Option<Value> = p.opt("fname")?;
        p.done()?;
        if template_txt.is_truthy() {
            // Python: `template_instructions = parse_inline_template(str(template_txt))`
            let template_txt = template_txt.to_string();
            let template_instructions = odoo_tools::rendering_tools::parse_inline_template(&template_txt);
            // Python: `if not all(self.env["ir.qweb"]._is_expression_allowed(e, model)
            //           for e in expressions if e): return True`
            for (_, expression, _) in &template_instructions {
                if expression.is_empty() {
                    continue;
                }
                let allowed = ret_value(
                    recs.model("ir.qweb")
                        .call("_is_expression_allowed", &[v!(expression.clone()), v!(model.clone())], &Object::new())
                        .await?,
                    "ir.qweb._is_expression_allowed",
                )?
                .is_truthy();
                if !allowed {
                    return Ok(Ret::Value(v!(true)));
                }
            }
        }
        Ok(Ret::Value(v!(false)))
    }
}

method! {
    /// `_check_access_right_dynamic_template(self)` (mail_render_mixin.py:331).
    pub(super) async fn _check_access_right_dynamic_template(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `if not self.env.su and not self.env.user.has_group(
        //              'mail.group_mail_template_editor') and self._has_unsafe_expression():`
        let has_group = ret_value(
            recs.env()
                .user()
                .call("has_group", &[v!("mail.group_mail_template_editor")], &Object::new())
                .await?,
            "res.users.has_group",
        )?
        .is_truthy();
        if !recs.env().su()
            && !has_group
            && ret_value(
                recs.call("_has_unsafe_expression", &[], &Object::new()).await?,
                "mail.render.mixin._has_unsafe_expression",
            )?
            .is_truthy()
        {
            let group = recs
                .env()
                .ref_("mail.group_mail_template_editor", true)
                .await?
                .ok_or_else(|| OdooError::internal("mail.group_mail_template_editor not found"))?;
            let group_name = group.get("name").await?.to_string();
            return Err(OdooError::access(format!(
                "Only members of {group_name} group are allowed to edit templates containing sensible placeholders"
            )));
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    use odoo_orm::environments::Environment;
    use odoo_orm::method::MethodCtx;
    use odoo_orm::model_class::ModelClass;
    use odoo_orm::registry::Registry;

    use super::super::MailRenderMixin;

    /// A bare `mail.render.mixin` class over a null-cursor environment (no
    /// database: the queries succeed and return no rows).
    fn test_recs() -> Records {
        let mut registry = Registry::init("mail_render_mixin_tests", Vec::new());
        let mut class = ModelClass::new("mail.render.mixin", MailRenderMixin.meta());
        for field in MailRenderMixin.fields() {
            class.fields.insert(field.name.clone(), field);
        }
        registry.set_model("mail.render.mixin", Arc::new(class));
        Environment::null_cursor(Arc::new(registry)).model("mail.render.mixin")
    }

    /// The `MethodFn` of a registered method of the mixin.
    fn method_fn(name: &str) -> odoo_orm::method::MethodFn {
        MailRenderMixin
            .methods()
            .into_iter()
            .find(|m| m.name == name)
            .unwrap_or_else(|| panic!("method {name} not registered"))
            .func
    }

    /// Invoke a registered method with no `super()` in its chain.
    async fn call_method(recs: &Records, name: &str, args: &[Value], kwargs: &Object) -> OdooResult<Ret> {
        method_fn(name)(
            recs,
            args,
            kwargs,
            &mut MethodCtx::new(Arc::new(MethodChain::from_methods(Vec::new())), 0),
        )
        .await
    }

    /// `_build_expression`: the placeholder expression of the placeholder
    /// assistant (mail_render_mixin.py:82-99).
    #[tokio::test]
    async fn test_build_expression() {
        let recs = test_recs();
        let build = |args: Vec<Value>| {
            let recs = recs.clone();
            async move {
                let ret = call_method(&recs, "_build_expression", &args, &Object::new()).await?;
                match ret {
                    Ret::Value(value) => Ok(value.to_string()),
                    _ => Err(OdooError::internal("_build_expression did not return a value")),
                }
            }
        };
        // an empty field name gives the empty expression
        assert_eq!(build(vec![v!(""), v!("partner_id"), v!("Unknown")]).await.unwrap(), "");
        assert_eq!(build(vec![v!(false), v!("partner_id"), v!("Unknown")]).await.unwrap(), "");
        // the full form with the sub field and the null value
        assert_eq!(
            build(vec![v!("partner_id"), v!("lang"), v!("Unknown")]).await.unwrap(),
            "{{ object.partner_id.lang ||| Unknown }}"
        );
        // without the sub field
        assert_eq!(
            build(vec![v!("subject"), v!(""), v!("")]).await.unwrap(),
            "{{ object.subject }}"
        );
        // without the null value
        assert_eq!(
            build(vec![v!("partner_id"), v!("name"), v!("")]).await.unwrap(),
            "{{ object.partner_id.name }}"
        );
    }

    /// `_compute_render_model` voids the field on every record
    /// (mail_render_mixin.py:76-80). The records are protected like the
    /// compute context does, so the cache write takes the no-business-logic
    /// branch.
    #[tokio::test]
    async fn test_compute_render_model_voids_the_field() {
        let recs = test_recs().browse(vec![1_i64, 2_i64]);
        let field = recs.class().get_field("render_model").unwrap().clone();
        recs.env()
            .protecting(vec![(vec![field], recs.clone())], || async {
                call_method(&recs, "_compute_render_model", &[], &Object::new()).await
            })
            .await
            .unwrap();
        for record in recs.iter() {
            assert!(!record.get("render_model").await.unwrap().is_truthy());
        }
    }

    /// `_replace_local_links` rewrites the relative src / href / background
    /// urls with the given base url (mail_render_mixin.py:152-191); a falsy
    /// body comes back unchanged.
    #[tokio::test]
    async fn test_replace_local_links_with_a_base_url() {
        let recs = test_recs();
        let replace = |html: Value| {
            let recs = recs.clone();
            async move {
                call_method(&recs, "_replace_local_links", &[html], &vals! {"base_url": "https://www.mygarden.com"})
                    .await
            }
        };
        let ret = replace(v!("")).await.unwrap();
        assert!(!ret_value(ret, "_replace_local_links").unwrap().is_truthy());
        // img src
        let ret = replace(v!("<img src=\"/logo.png\">")).await.unwrap();
        assert_eq!(
            ret_value(ret, "_replace_local_links").unwrap().to_string(),
            "<img src=\"https://www.mygarden.com/logo.png\">"
        );
        // a href
        let ret = replace(v!("<a href=\"/shop/Basil-1\">Basil</a>")).await.unwrap();
        assert_eq!(
            ret_value(ret, "_replace_local_links").unwrap().to_string(),
            "<a href=\"https://www.mygarden.com/shop/Basil-1\">Basil</a>"
        );
        // background attribute
        let ret = replace(v!("<td background=\"/bg.png\">x</td>")).await.unwrap();
        assert!(ret_value(ret, "_replace_local_links").unwrap().to_string().contains(
            "background=\"https://www.mygarden.com/bg.png\""
        ));
        // style url (single and double quotes, absolute urls untouched)
        let ret = replace(v!(
            "<div style=\"background-image:url('/bg/1.png')\"></div><div style=\"background-image:url(&quot;https://x/y.png&quot;)\"></div>"
        ))
        .await
        .unwrap();
        let html = ret_value(ret, "_replace_local_links").unwrap().to_string();
        assert!(html.contains("url('https://www.mygarden.com/bg/1.png')"), "{html}");
        assert!(html.contains("url(&quot;https://x/y.png&quot;)"), "{html}");
        // escaped-quote url: `&#34;` is not the end of the url
        let ret = replace(v!("<div style=\"background-image:url('/a&#34;b/c.png')\"></div>")).await.unwrap();
        let html = ret_value(ret, "_replace_local_links").unwrap().to_string();
        assert!(html.contains("url('https://www.mygarden.com/a&#34;b/c.png')"), "{html}");
        // v:fill / v:image
        let ret = replace(v!("<v:fill src=\"/f.png\">")).await.unwrap();
        assert!(ret_value(ret, "_replace_local_links").unwrap().to_string().contains("/f.png\""));
        // already absolute src is untouched (the pattern needs `/[^/]`)
        let ret = replace(v!("<img src=\"https://x/y.png\">")).await.unwrap();
        assert_eq!(
            ret_value(ret, "_replace_local_links").unwrap().to_string(),
            "<img src=\"https://x/y.png\">"
        );
    }

    /// The `_replace_local_links` lookahead-folded patterns do not rewrite
    /// what the Python patterns reject: no whitespace right after the tag
    /// name, or no `src="` shaped attribute.
    #[tokio::test]
    async fn test_replace_local_links_ignores_non_local_urls() {
        let recs = test_recs();
        let replace = |html: Value| {
            let recs = recs.clone();
            async move {
                call_method(&recs, "_replace_local_links", &[html], &vals! {"base_url": "https://x"}).await
            }
        };
        // no whitespace right after the tag name: `<imgsrc=` is not rewritten
        let ret = replace(v!("<imgsrc=\"/a.png\">")).await.unwrap();
        assert_eq!(
            ret_value(ret, "_replace_local_links").unwrap().to_string(),
            "<imgsrc=\"/a.png\">"
        );
        // mailto href is not the relative shape
        let ret = replace(v!("<a href=\"mailto:x@y.z\">m</a>")).await.unwrap();
        assert_eq!(
            ret_value(ret, "_replace_local_links").unwrap().to_string(),
            "<a href=\"mailto:x@y.z\">m</a>"
        );
    }
}
