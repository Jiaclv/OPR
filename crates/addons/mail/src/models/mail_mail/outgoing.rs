//! Port of the outgoing-body / outgoing-list preparation and the mail-server
//! filtering of `MailMail` (`odoo/addons/mail/models/mail_mail.py`, unit
//! mail-mdl-mail_mail).

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::method::{Params, Ret};
use odoo_orm::prelude::*;
use odoo_tools::mail::{
    append_content_to_html, dom_serialize, email_normalize_all, email_split_and_format_normalize, formataddr,
    html2plaintext, is_html_empty, prepend_html_content, Dom,
};

use super::{ids_of_value, into_value, rec_ids_value, ret_value};

method! {
    /// `_estimate_email_size(self, headers, body, attachments_size)` (mail_mail.py:373),
    /// `@api.model`: Estimate the email size, incorporating a small added
    /// security margin.
    ///
    /// :param dict headers: email headers
    /// :param str body: email body
    /// :param list attachments_size: list of attachment size in bytes
    pub(crate) async fn _estimate_email_size(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let headers: Value = p.get("headers", Value::Null)?;
        let body: Value = p.get("body", Value::Null)?;
        let attachments_size: Vec<Value> = p.get("attachments_size", Vec::new())?;
        p.done()?;
        let _ = _recs;
        let attachments_size: Vec<f64> = attachments_size.iter().map(|v| v.to_f64().unwrap_or(0.0)).collect();
        Ok(Ret::Value(Value::from(estimate_email_size_impl(&headers, &body, &attachments_size)?)))
    }
}

/// The body of `_estimate_email_size` (mail_mail.py:373). Python:
/// `len(json.dumps(headers or {}, ensure_ascii=False).encode(errors='ignore'))
/// + len((body or '').encode(errors='ignore'))
/// + sum(attachments_size) * 8 / 6  # 8 / 6 factor because base 64 are 6 bits coded in 8 bits
/// + 10 * 1024  # adding 10Ko as security`
pub(crate) fn estimate_email_size_impl(headers: &Value, body: &Value, attachments_size: &[f64]) -> OdooResult<f64> {
    // Python: `json.dumps(headers or {}, ensure_ascii=False)` — an empty or
    // falsy headers value reads as `{}`.
    let headers_json = if headers.is_truthy() {
        serde_json::to_string(&headers.to_json())
            .map_err(|e| OdooError::internal(format!("cannot serialize the email headers: {e}")))?
    } else {
        "{}".to_string()
    };
    let body_text = body.as_str().unwrap_or_default();
    let sum: f64 = attachments_size.iter().sum();
    // Python: `* 8 / 6` — float division.
    Ok(headers_json.len() as f64 + body_text.len() as f64 + sum * 8.0 / 6.0 + 10.0 * 1024.0)
}

method! {
    /// `_filter_mail_mail_servers(self, mail_servers)` (mail_mail.py:388).
    ///
    /// message creators only drive server choice: do not depend on message
    /// access, based on related document, as mail.mail access is enough.
    ///
    /// The mail servers travel through the dynamic call as ids and the port
    /// returns them as ids as well (a recordset cannot cross the `Value`
    /// boundary — contract §13/§14; see the status file).
    pub(crate) async fn _filter_mail_mail_servers(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mail_servers: Value = p.get("mail_servers", Value::Bool(false))?;
        p.done()?;
        let mail_servers = recs.env().model("ir.mail_server").browse(ids_of_value(&mail_servers));
        let allowed = filter_mail_mail_servers_impl(recs, &mail_servers).await?;
        Ok(Ret::Value(rec_ids_value(&allowed)?))
    }
}

/// The body of `_filter_mail_mail_servers` (mail_mail.py:388):
///
/// ```python
/// creators = self.mail_message_id.sudo().create_uid
/// if len(creators) > 1 or ICP.get_bool('mail.disable_personal_mail_servers'):
///     return mail_servers.filtered(lambda server: not server.owner_user_id)
/// return mail_servers.filtered(lambda server: server.owner_user_id in [self.env['res.users'], creators])
/// ```
pub(crate) async fn filter_mail_mail_servers_impl(recs: &Records, mail_servers: &Records) -> OdooResult<Records> {
    // Python: `creators = self.mail_message_id.sudo().create_uid`
    let creators = recs.recs("mail_message_id").await?.sudo(true).recs("create_uid").await?;
    // Python: `self.env['ir.config_parameter'].sudo().get_bool('mail.disable_personal_mail_servers')`
    let disable_personal = into_value(
        recs.model("ir.config_parameter")
            .sudo(true)
            .call("get_bool", &[v!("mail.disable_personal_mail_servers")], &Object::new())
            .await?,
    )
    .is_truthy();
    if creators.len() > 1 || disable_personal {
        // multiple create_uids -> subset that's allowed for all
        mail_servers
            .filtered(|server| Box::pin(async move { Ok(!server.get("owner_user_id").await?.is_truthy()) }))
            .await
    } else {
        // Python: `server.owner_user_id in [self.env['res.users'], creators]` —
        // `self.env['res.users']` is the empty recordset; membership is the
        // owner being one of the creators'.
        let creator_ids: Vec<i64> = creators.int_ids()?;
        mail_servers
            .filtered(|server| {
                let creator_ids = creator_ids.clone();
                Box::pin(async move {
                    let owner = server.recs("owner_user_id").await?;
                    Ok(owner.int_ids()?.iter().all(|id| creator_ids.contains(id)))
                })
            })
            .await
    }
}

method! {
    /// `_prepare_outgoing_body(self)` (mail_mail.py:399): Return a specific
    /// ir_email body. The main purpose of this method is to be inherited to
    /// add custom content depending on some module.
    pub(crate) async fn _prepare_outgoing_body(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        if is_html_empty(recs.get("body_html").await?.as_str()) {
            return Ok(Ret::Value(v!("")));
        }
        // Python: `body = self._transform_mention_links_for_email(self.body_html)`
        let body = recs.get("body_html").await?;
        let body = into_value(recs.call("_transform_mention_links_for_email", &[body], &Object::new()).await?);
        // Python: `return self.env['mail.render.mixin']._replace_local_links(body)`
        let replaced = ret_value(
            recs.model("mail.render.mixin").call("_replace_local_links", &[body], &Object::new()).await?,
            "mail.render.mixin._replace_local_links",
        )?;
        Ok(Ret::Value(replaced))
    }
}

method! {
    /// `_transform_mention_links_for_email(self, html_body)` (mail_mail.py:408).
    pub(crate) async fn _transform_mention_links_for_email(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let html_body: Value = p.get("html_body", Value::Null)?;
        p.done()?;
        let _ = _recs;
        Ok(Ret::Value(transform_mention_links_for_email_impl(&html_body)))
    }
}

/// The body of `_transform_mention_links_for_email` (mail_mail.py:408). The
/// lxml `xpath("//a[hasclass('o_mail_redirect') or
/// hasclass('o-discuss-mention')]")` reads as the class-attribute walk of the
/// port's `Dom` (see the status file).
pub(crate) fn transform_mention_links_for_email_impl(html_body: &Value) -> Value {
    let Some(body) = html_body.as_str().filter(|s| !s.is_empty()) else {
        // Python: `if not html_body or ...: return html_body`
        return html_body.clone();
    };
    if !body.contains("o_mail_redirect") && !body.contains("o-discuss-mention") {
        return html_body.clone();
    }
    // Python: `root = html.fromstring(html_body)`
    let mut dom = Dom::parse_html(body, false);
    let mut mentions = Vec::new();
    for anchor in dom.iter_elements_tagged(dom.root(), "a") {
        let Some(class) = dom.attr(anchor, "class") else { continue };
        if class.split_whitespace().any(|c| c == "o_mail_redirect" || c == "o-discuss-mention") {
            mentions.push(anchor);
        }
    }
    if mentions.is_empty() {
        return html_body.clone();
    }
    for mention in mentions {
        // Python: `mention.attrib.pop("href", None)` / `.pop("target", None)`
        dom.set_attr(mention, "href", None);
        dom.set_attr(mention, "target", None);
        // Python: `mention.set("style", "color:#0d6efd; font-weight:bold;")`
        dom.set_attr(mention, "style", Some("color:#0d6efd; font-weight:bold;"));
    }
    // Python: `html.tostring(root, encoding="unicode", method="html")`
    Value::from(dom_serialize(&dom, dom.root(), "html"))
}

method! {
    /// `_personalize_outgoing_body(self, body, partner=False, doc_to_followers=None)`
    /// (mail_mail.py:425): Return a modified body based on the recipient
    /// (partner).
    ///
    /// It must be called when using standard notification layouts
    /// even for message without partners.
    ///
    /// :param str body: body to personalize for the recipient
    /// :param partner: <res.partner> recipient
    /// :param dict doc_to_followers: see ``Followers._get_mail_doc_to_followers()``
    pub(crate) async fn _personalize_outgoing_body(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let body: String = p.get("body", String::new())?;
        let partner: Value = p.get("partner", Value::Bool(false))?;
        let doc_to_followers: Value = p.get("doc_to_followers", Value::Null)?;
        p.done()?;
        recs.ensure_one()?;
        // Python: `(doc_to_followers or {}).get((self.model, self.res_id))` — the
        // port's `doc_to_followers` (the `_get_mail_doc_to_followers` result) is
        // keyed by ``"{model},{res_id}"`` (a `Value` object cannot carry tuple
        // keys; see the status file).
        let model = recs.get("model").await?;
        let res_id = recs.get("res_id").await?;
        let doc_key = format!("{},{}", model, res_id);
        let doc_followers = doc_to_followers.get(&doc_key).cloned().unwrap_or(Value::Bool(false));
        let partner_recs = recs.env().model("res.partner").browse(ids_of_value(&partner));
        // document based only, internal or model-allowance. The Python reads the
        // class attribute `_partner_unfollow_enabled` of the target model with
        // `getattr(..., False)`; class attributes have no dynamic slot in the
        // port, so the `getattr` default `False` is kept (deviation, status
        // file) — only website_slides sets the flag to True.
        let partner_unfollow_enabled = false;
        if !partner_recs.is_empty()
            && model.is_truthy()
            && res_id.is_truthy()
            // internal or model-allowance
            && (partner_unfollow_enabled || !partner_recs.get("partner_share").await?.is_truthy())
            && doc_followers.is_truthy()
        {
            // Python: `self.env['mail.thread']._notify_get_action_link(
            //              'unfollow', model=self.model, res_id=self.res_id, pid=partner.id)`
            let unfollow_url = ret_value(
                recs.model("mail.thread")
                    .call(
                        "_notify_get_action_link",
                        &[v!("unfollow")],
                        &vals! {
                            "model": model,
                            "res_id": res_id,
                            "pid": partner_recs.id().map(|id| Value::from(id.as_i64().unwrap_or(0)))?,
                        },
                    )
                    .await?,
                "mail.thread._notify_get_action_link",
            )?
            .to_string();
            // Python: `body = body.replace('/mail/unfollow', unfollow_url)`
            return Ok(Ret::Value(Value::from(body.replace("/mail/unfollow", &unfollow_url))));
        }
        // Python: `body = re.sub(_UNFOLLOW_REGEX, '', body)`
        Ok(Ret::Value(Value::from(super::UNFOLLOW_REGEX.replace_all(&body, "").into_owned())))
    }
}

/// One entry of the Python `email_list` (the exact keys of mail_mail.py:487-527).
fn email_entry(email_cc: Value, email_to: Value, email_to_normalized: Value, email_to_raw: Value, partner_id: Value) -> Object {
    vals! {
        "email_cc": email_cc,
        "email_to": email_to,
        "email_to_normalized": email_to_normalized,
        "email_to_raw": email_to_raw,
        "partner_id": partner_id,
    }
}

method! {
    /// `_prepare_outgoing_list(self, mail_server=False, doc_to_followers=None)`
    /// (mail_mail.py:446): Return a list of emails to send based on current
    /// mail.mail. Each is a dictionary for specific email values, depending on
    /// a partner, or generic to the whole recipients given by mail.email_to.
    ///
    /// :param mail_server: <ir.mail_server> mail server that will be used to send the mails,
    ///   False if it is the default one
    /// :param dict doc_to_followers: see ``Followers._get_mail_doc_to_followers()``
    /// :returns: list of dicts used in IrMailServer._build_email__()
    pub(crate) async fn _prepare_outgoing_list(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mail_server: Value = p.get("mail_server", Value::Bool(false))?;
        let doc_to_followers: Value = p.get("doc_to_followers", Value::Null)?;
        p.done()?;
        recs.ensure_one()?;
        let _ = mail_server; // accepted for compatibility; unused in the Python body
        // Python: `body = self._prepare_outgoing_body()`
        let mut body = into_value(recs.call("_prepare_outgoing_body", &[], &Object::new()).await?).to_string();

        // headers
        let mut headers = Object::new();
        let raw_headers = recs.get("headers").await?;
        if raw_headers.is_truthy() {
            // Python: `try: headers = ast.literal_eval(self.headers) except ...: _logger.warning(...)`
            match odoo_tools::safe_eval::const_eval(raw_headers.as_str().unwrap_or_default()) {
                Ok(evaluated) => {
                    if let Some(evaluated) = evaluated.as_object() {
                        headers = evaluated.clone();
                    } else {
                        log::warn!(
                            target: super::LOGGER_NAME,
                            "Evaluation error when evaluating mail headers (received {}): not a dict",
                            raw_headers.py_repr(),
                        );
                    }
                }
                Err(e) => {
                    log::warn!(
                        target: super::LOGGER_NAME,
                        "Evaluation error when evaluating mail headers (received {}): {e}",
                        raw_headers.py_repr(),
                    );
                }
            }
            // Python keeps a global `except Exception` around the evaluation so
            // that a malformed headers value does not crash the queue; the port
            // maps the const_eval errors to the same warning above.
        }
        // Python: `headers.setdefault('Return-Path',
        //              self.record_alias_domain_id.bounce_email or self.env.company.bounce_email)`
        let record_alias_domain_id = recs.recs("record_alias_domain_id").await?;
        let bounce_email = if record_alias_domain_id.is_empty() {
            Value::Bool(false)
        } else {
            record_alias_domain_id.get("bounce_email").await?
        };
        let return_path = if bounce_email.is_truthy() {
            bounce_email
        } else {
            recs.env().company().await?.get("bounce_email").await?
        };
        headers.entry("Return-Path".to_string()).or_insert(return_path);

        // prepare recipients: use email_to if defined then check recipient_ids/recipient_cc_ids
        // that receive a specific email, notably due to link shortening / redirect
        // that is recipients-dependent. Keep original email/partner as this is
        // used in post-processing to know failures, like missing recipients
        let email_to_raw = recs.get("email_to").await?;
        let email_cc_raw = recs.get("email_cc").await?;
        let mut email_list: Vec<Object> = Vec::new();
        if email_to_raw.is_truthy() {
            let email = email_to_raw.as_str().unwrap_or_default();
            email_list.push(email_entry(
                v!([]),
                Value::from_vec(email_split_and_format_normalize(email).into_iter().map(Value::from).collect::<Vec<_>>()),
                // list of normalized emails to help extract_rfc2822
                Value::from_vec(email_normalize_all(email).into_iter().map(Value::from).collect::<Vec<_>>()),
                // keep raw initial value for incoming pre processing of outgoing emails
                Value::from(email),
                false.into(),
            ));
        }
        // add all cc once, either to the first "To", either as a single entry (do not mix
        // with partner-specific sending)
        if email_cc_raw.is_truthy() {
            let email_cc = email_cc_raw.as_str().unwrap_or_default();
            let cc_formatted = Value::from_vec(
                email_split_and_format_normalize(email_cc).into_iter().map(Value::from).collect::<Vec<_>>(),
            );
            let cc_normalized = Value::from_vec(
                email_normalize_all(email_cc).into_iter().map(Value::from).collect::<Vec<_>>(),
            );
            if let Some(first) = email_list.first_mut() {
                first.insert("email_cc".to_string(), cc_formatted);
                // Python: `email_list[0]['email_to_normalized'] += tools.mail.email_normalize_all(self.email_cc)`
                let mut normalized = first
                    .get("email_to_normalized")
                    .and_then(Value::as_slice)
                    .map(<[Value]>::to_vec)
                    .unwrap_or_default();
                normalized.extend(cc_normalized.as_slice().map(<[Value]>::to_vec).unwrap_or_default());
                first.insert("email_to_normalized".to_string(), Value::from_vec(normalized));
            } else {
                email_list.push(email_entry(cc_formatted, v!([]), cc_normalized, false.into(), false.into()));
            }
        }
        // specific behavior to customize the send email for notified partners
        let recipient_ids = recs.recs("recipient_ids").await?.sudo(true);
        let recipient_cc_ids = recs.recs("recipient_cc_ids").await?.sudo(true);
        for partner_su in recipient_ids.clone().union_one(&recipient_cc_ids)?.iter() {
            // Python: `is_cc = partner_su not in self.sudo().recipient_ids`
            let is_cc = !recipient_ids.contains(&partner_su)?;
            // check partner email content
            let partner_name = partner_su.get("name").await?.as_str().unwrap_or_default().to_string();
            let partner_email_raw = partner_su.get("email").await?.as_str().unwrap_or_default().to_string();
            let email_to_normalized = email_normalize_all(&partner_email_raw);
            // Python: `[tools.formataddr((partner_su.name or "", email or "False"))
            //           for email in email_to_normalized or [partner_su.email]]`
            let emails_source = if email_to_normalized.is_empty() {
                vec![partner_email_raw.clone()]
            } else {
                email_to_normalized.clone()
            };
            let partner_email = emails_source
                .iter()
                .map(|email| formataddr((&partner_name, if email.is_empty() { "False" } else { email }), "utf-8"))
                .collect::<Result<Vec<_>, _>>()?;
            email_list.push(email_entry(
                if is_cc {
                    Value::from_vec(partner_email.iter().map(|e| Value::from(e.as_str())).collect::<Vec<_>>())
                } else {
                    v!([])
                },
                if !is_cc {
                    Value::from_vec(partner_email.iter().map(|e| Value::from(e.as_str())).collect::<Vec<_>>())
                } else {
                    v!([])
                },
                // list of normalized emails to help extract_rfc2822
                Value::from_vec(email_to_normalized.iter().map(|e| Value::from(e.as_str())).collect::<Vec<_>>()),
                // keep raw initial value for incoming pre processing of outgoing emails
                Value::from(partner_email_raw),
                rec_ids_value(&partner_su)?,
            ));
        }

        // Attachments are sent with the email, whatever their access (record rules filter them out)
        let mut attachments_su = recs.recs("attachment_ids").await?.sudo(true);
        // Prepare attachments:
        // Remove attachments if user send the link with the access_token.
        if !body.is_empty() && !attachments_su.is_empty() {
            // Python: `self.env['ir.attachment'].browse(extract_attachment_ids_from_html(body))`
            // — the mail.tools helper belongs to the mail tools unit.
            #[allow(unreachable_code)]
            {
                let linked_ids: Vec<i64> = todo!(
                    "TODO(port): mail_mail.py:534 uses mail.tools.attachment.extract_attachment_ids_from_html \
                     (mail tools unit)"
                );
                attachments_su = attachments_su.difference(&recs.env().model("ir.attachment").browse(linked_ids))?;
            }
        }

        // Convert URL-only attachments (e.g. cloud or plain external links) into email links
        let url_attachments = attachments_su
            .filtered(|a| {
                Box::pin(async move {
                    let url = a.get("url").await?;
                    let file_size = a.get("file_size").await?;
                    let is_http = url.as_str().is_some_and(|u| {
                        u.starts_with("http://") || u.starts_with("https://") || u.starts_with("ftp://")
                    });
                    Ok(url.is_truthy() && !file_size.is_truthy() && is_http)
                })
            })
            .await?;
        if !url_attachments.is_empty() {
            url_attachments.call("generate_access_token", &[], &Object::new()).await?;
            // Python: `self.env['ir.qweb']._render('mail.mail_attachment_links', {'attachments': url_attachments})`
            let attachments_links = ret_value(
                recs.model("ir.qweb")
                    .call(
                        "_render",
                        &[v!("mail.mail_attachment_links"), Value::Object(vals! {"attachments": rec_ids_value(&url_attachments)?})],
                        &Object::new(),
                    )
                    .await?,
                "ir.qweb._render",
            )?
            .to_string();
            body = append_content_to_html(&body, &attachments_links, false, false, None, false);
            attachments_su = attachments_su.difference(&url_attachments)?;
        }

        // Turn remaining attachments into links if they are too heavy and
        // their ownership are business models (i.e. something != mail.message,
        // otherwise they will be deleted along with the mail message leading to a 404)
        let record_owned_attachments = attachments_su
            .filtered(|a| {
                Box::pin(async move {
                    let res_model = a.get("res_model").await?;
                    let res_id = a.get("res_id").await?;
                    Ok(res_model.is_truthy() && res_id.is_truthy() && res_model.as_str() != Some("mail.message"))
                })
            })
            .await?;
        if !record_owned_attachments.is_empty() {
            // Python: `estimated_email_size_bytes = self._estimate_email_size(
            //              headers, body, [a.file_size for a in attachments_su])`
            let sizes: Vec<Value> = attachments_su.mapped("file_size").await?;
            let sizes: Vec<f64> = sizes.iter().map(|v| v.to_f64().unwrap_or(0.0)).collect();
            let estimated_email_size_bytes =
                estimate_email_size_impl(&Value::Object(headers.clone()), &Value::from(body.as_str()), &sizes)?;
            // Python: `self.env['ir.mail_server'].sudo()._get_max_email_size() * 1024 * 1024`
            let max_email_size_bytes = ret_value(
                recs.model("ir.mail_server")
                    .sudo(true)
                    .call("_get_max_email_size", &[], &Object::new())
                    .await?,
                "ir.mail_server._get_max_email_size",
            )?
            .to_f64()
            .unwrap_or(0.0)
                * 1024.0
                * 1024.0;
            if estimated_email_size_bytes > max_email_size_bytes {
                // Remove attachments and prepare downloadable links to be added in the body
                record_owned_attachments.call("generate_access_token", &[], &Object::new()).await?;
                let attachments_links = ret_value(
                    recs.model("ir.qweb")
                        .call(
                            "_render",
                            &[
                                v!("mail.mail_attachment_links"),
                                Value::Object(vals! {"attachments": rec_ids_value(&record_owned_attachments)?}),
                            ],
                            &Object::new(),
                        )
                        .await?,
                    "ir.qweb._render",
                )?
                .to_string();
                // Python: `body = tools.mail.prepend_html_content(str(body), str(attachments_links))`
                body = prepend_html_content(&body, &attachments_links);
                attachments_su = attachments_su.difference(&record_owned_attachments)?;
            }
        }
        // attachments sorted by increasing ID to match front-end and upload ordering
        attachments_su.fetch(Some(&["name", "raw", "mimetype"])).await?;
        let sorted_attachments = attachments_su.sorted(Some("id"), false).await?;
        let mut email_attachments = Vec::new();
        for attachment in sorted_attachments.iter() {
            let raw = attachment.get("raw").await?;
            if !raw.is_truthy() {
                // Python: `if a.raw is not False`
                continue;
            }
            let name = attachment.get("name").await?;
            let mimetype = attachment.get("mimetype").await?;
            email_attachments.push(v!([name, raw, mimetype]));
        }

        // Build final list of email values with personalized body for recipient
        let model = recs.get("model").await?;
        let res_id = recs.get("res_id").await?;
        let mut results = Vec::with_capacity(email_list.len());
        for email_values in &email_list {
            let partner_id = email_values.get("partner_id").cloned().unwrap_or(Value::Bool(false));
            // Python: `body_personalized = self._personalize_outgoing_body(
            //              body, partner_id, doc_to_followers=doc_to_followers)`
            let body_personalized = into_value(
                recs.call(
                    "_personalize_outgoing_body",
                    &[Value::from(body.as_str())],
                    &vals! {
                        "partner": partner_id.clone(),
                        "doc_to_followers": doc_to_followers.clone(),
                    },
                )
                .await?,
            )
            .to_string();
            let body_alternative = html2plaintext(Some(&body_personalized), None, false);
            // Python: `f'{self.res_id}-{self.model}' if self.res_id else ''`
            let object_id = if res_id.is_truthy() {
                Value::from(format!("{}-{}", res_id, model))
            } else {
                v!("")
            };
            results.push(vals! {
                "attachments": Value::from_vec(email_attachments.clone()),
                "body": Value::from(body_personalized),
                "body_alternative": Value::from(body_alternative),
                "email_cc": email_values.get("email_cc").cloned().unwrap_or(Value::Bool(false)),
                "email_from": recs.get("email_from").await?,
                "email_to": email_values.get("email_to").cloned().unwrap_or(Value::Bool(false)),
                "email_to_normalized": email_values.get("email_to_normalized").cloned().unwrap_or(Value::Bool(false)),
                "email_to_raw": email_values.get("email_to_raw").cloned().unwrap_or(Value::Bool(false)),
                "headers": Value::Object(headers.clone()),
                "message_id": recs.get("message_id").await?,
                "object_id": object_id,
                "partner_id": partner_id,
                "references": recs.get("references").await?,
                "reply_to": recs.get("reply_to").await?,
                "subject": recs.get("subject").await?,
            });
        }

        Ok(Ret::Value(Value::from_vec(results)))
    }
}
