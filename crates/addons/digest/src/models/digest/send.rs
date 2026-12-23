//! Port of the sending flow of `odoo/addons/digest/models/digest.py`
//! (digest.py:143-276, 366-413) — submodule of the `DigestDigest` model
//! (digest_digest.rs): `action_send`, `action_send_manual`, `_action_send`,
//! `_action_send_to_user`, `_cron_send_digest_email`,
//! `_get_unsubscribe_token`, `_compute_tips` and `_compute_preferences`.
//!
//! The emails are built through the `mail.render.mixin` and `mail.mail`
//! models of the mail addon, always through dynamic calls; the recordsets of
//! the render context travel as ids (contract §14).

use odoo::prelude::*;
// the `method!` macro (exported at the crate root, imported through the
// `method` module's namespace)
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::{db_id, has_group, id_or_false, ids_of_value, LOGGER_NAME, rec_ids_value, ret_records, ret_value};

method! {
    /// `action_send` (digest.py:143): Send digests emails to all the
    /// registered users.
    pub(crate) async fn action_send(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        recs.call("_action_send", &[], &vals! {"update_periodicity": v!(true)}).await
    }
}

method! {
    /// `action_send_manual` (digest.py:147): Manually send digests emails to
    /// all registered users. In that case do not update periodicity as this is
    /// not an automation rule that could be considered as unwanted spam.
    pub(crate) async fn action_send_manual(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        recs.call("_action_send", &[], &vals! {"update_periodicity": v!(false)}).await
    }
}

method! {
    /// `_action_send` (digest.py:153): Send digests email to all the
    /// registered users.
    ///
    /// :param bool update_periodicity: if True, check user logs to update
    ///   periodicity of digests. Purpose is to slow down digest whose users
    ///   do not connect to avoid spam;
    pub(crate) async fn _action_send(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let update_periodicity: bool = p.get("update_periodicity", true)?;
        p.done()?;
        let env = recs.env();
        // to_slowdown = self._check_daily_logs() if update_periodicity else self.env['digest.digest']
        let to_slowdown = if update_periodicity {
            ret_records(
                recs.call("_check_daily_logs", &[], &Object::new()).await?,
                recs,
                "_check_daily_logs",
            )?
        } else {
            env.model("digest.digest").browse(())
        };
        for digest in recs.iter() {
            let in_slowdown = to_slowdown.iter().any(|slow| slow == digest);
            let user_ids = digest.recs("user_ids").await?;
            for user in user_ids.iter() {
                let lang = user.get("lang").await?;
                digest
                    .with_context(vals! {"digest_slowdown": v!(in_slowdown), "lang": lang})
                    .call(
                        "_action_send_to_user",
                        &[rec_ids_value(&user)?],
                        &vals! {"tips_count": v!(1)},
                    )
                    .await?;
            }
            if in_slowdown {
                // digest.periodicity = digest._get_next_periodicity()[0]
                let next_periodicity = ret_value(
                    digest.call("_get_next_periodicity", &[], &Object::new()).await?,
                    "_get_next_periodicity",
                )?;
                let next_value = next_periodicity.idx(0).cloned().unwrap_or(Value::Bool(false));
                digest.set("periodicity", next_value).await?;
            }
            let next_run_date = ret_value(
                digest.call("_get_next_run_date", &[], &Object::new()).await?,
                "_get_next_run_date",
            )?;
            digest.set("next_run_date", next_run_date).await?;
        }
        Ok(Ret::Value(v!({
            "type": "ir.actions.client",
            "tag": "display_notification",
            "params": v!({"message": "Digest sent!", "type": "info", "sticky": false}),
        })))
    }
}

method! {
    /// `_action_send_to_user` (digest.py:182): render the digest email of one
    /// user and create (and optionally send) the `mail.mail`.
    pub(crate) async fn _action_send_to_user(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let user_value: Value = p.get("user", Value::Bool(false))?;
        let tips_count: i64 = p.get("tips_count", 1)?;
        let consume_tips: bool = p.get("consume_tips", true)?;
        let force_send: bool = p.get("force_send", false)?;
        p.done()?;
        recs.ensure_one()?;
        let env = recs.env();
        let user = env.model("res.users").browse(ids_of_value(&user_value));
        let user_id_value = user.id()?.to_value();

        let unsubscribe_token = ret_value(
            recs.call("_get_unsubscribe_token", &[user_id_value.clone()], &Object::new()).await?,
            "_get_unsubscribe_token",
        )?
        .to_string();

        let user_company = user.recs("company_id").await?;
        let user_company_ids = rec_ids_value(&user_company)?;
        let user_company_name = user_company.get("name").await?.to_string();

        let rendered = env
            .model("mail.render.mixin")
            .call(
                "_render_template",
                &[
                    v!("digest.digest_mail_main"),
                    v!("digest.digest"),
                    Value::from_vec(recs.ids().iter().map(odoo_orm::prelude::Id::to_value)),
                ],
                &vals! {
                    "engine": "qweb_view",
                    "add_context": Value::Object(vals! {
                        "title": recs.get("name").await?,
                        "top_button_label": "Connect",
                        "top_button_url": ret_value(
                            recs.call("get_base_url", &[], &Object::new()).await?,
                            "get_base_url",
                        )?,
                        "company": user_company_ids.clone(),
                        "user": rec_ids_value(&user)?,
                        "unsubscribe_token": Value::from(unsubscribe_token.clone()),
                        "tips_count": Value::from(tips_count),
                        // tools.format_date(self.env, datetime.today(), date_format='MMMM dd, yyyy')
                        "formatted_date": odoo_orm::lang::format_date(
                            recs,
                            &Value::Datetime(chrono::Local::now().naive_local()),
                            None,
                            Some("MMMM dd, yyyy"),
                        ).await?,
                        "display_mobile_banner": v!(true),
                        "kpi_data": ret_value(
                            recs.call(
                                "_compute_kpis",
                                &[user_company_ids.clone(), rec_ids_value(&user)?],
                                &Object::new(),
                            ).await?,
                            "_compute_kpis",
                        )?,
                        "tips": ret_value(
                            recs.call(
                                "_compute_tips",
                                &[user_company_ids.clone(), rec_ids_value(&user)?],
                                &vals! {"tips_count": Value::from(tips_count), "consumed": v!(consume_tips)},
                            ).await?,
                            "_compute_tips",
                        )?,
                        "preferences": ret_value(
                            recs.call(
                                "_compute_preferences",
                                &[user_company_ids.clone(), rec_ids_value(&user)?],
                                &Object::new(),
                            ).await?,
                            "_compute_preferences",
                        )?,
                    }),
                    "options": v!({"preserve_comments": v!(true), "post_process": v!(true)}),
                },
            )
            .await?;
        let rendered = ret_value(rendered, "mail.render.mixin._render_template")?;
        // `[self.id]`: the render result is a `{record_id: body}` object; the
        // port's keys are the decimal id strings.
        let id_key = recs.id()?.to_value().to_string();
        let rendered_body = rendered
            .get(&id_key)
            .cloned()
            .ok_or_else(|| {
                OdooError::internal(format!(
                    "mail.render.mixin._render_template did not render digest digest.digest,{id_key}"
                ))
            })?
            .to_string();
        let full_mail = ret_value(
            env.model("mail.render.mixin")
                .call(
                    "_render_encapsulate",
                    &[v!("digest.digest_mail_layout"), Value::from(rendered_body)],
                    &vals! {"add_context": vals! {"company": user_company_ids.clone(), "user": rec_ids_value(&user)?}},
                )
                .await?,
            "mail.render.mixin._render_encapsulate",
        )?
        .to_string();

        // create a mail_mail based on values, without attachments
        // unsub_params = url_encode({"token": ..., "user_id": ...})
        let mut unsub_params = Object::new();
        unsub_params.insert("token".to_string(), Value::from(unsubscribe_token.clone()));
        unsub_params.insert("user_id".to_string(), user_id_value.clone());
        let unsub_query = odoo_http::requestlib::url_encode(&unsub_params);
        // unsub_url = url_join(self.get_base_url(), f'/digest/{self.id}/unsubscribe_oneclik?{unsub_params}')
        let base_url =
            ret_value(recs.call("get_base_url", &[], &Object::new()).await?, "get_base_url")?.to_string();
        let unsub_url = odoo_tools::urls::urljoin(
            &base_url,
            &format!("/digest/{}/unsubscribe_oneclik?{}", db_id(&recs.id()?)?, unsub_query),
        )?;
        // email_from = (company email_formatted or env.user email_formatted
        //               or env.ref('base.user_root').email_formatted)
        let mut email_from = recs.recs("company_id").await?.recs("partner_id").await?.get("email_formatted").await?;
        if !email_from.is_truthy() {
            email_from = env.user().get("email_formatted").await?;
        }
        if !email_from.is_truthy() {
            email_from = env
                .ref_("base.user_root", true)
                .await?
                .ok_or_else(|| OdooError::missing("base.user_root"))?
                .get("email_formatted")
                .await?;
        }
        let mail_values = vals! {
            "auto_delete": v!(true),
            "author_id": id_or_false(&env.user().recs("partner_id").await?)?,
            "body_html": Value::from(full_mail),
            "email_from": email_from,
            "email_to": user.get("email_formatted").await?,
            // Add headers that allow the MUA to offer a one click button to unsubscribe (requires DKIM to work)
            "headers": v!({
                "List-Unsubscribe": format!("<{unsub_url}>"),
                "List-Unsubscribe-Post": "List-Unsubscribe=One-Click",
                "X-Auto-Response-Suppress": "OOF", // avoid out-of-office replies from MS Exchange
            }),
            "state": "outgoing",
            "subject": format!("{}: {}", user_company_name, recs.get("name").await?.to_string()),
        };
        let mail = env.model("mail.mail").sudo(true).create(vec![mail_values]).await?;
        if force_send {
            mail.call("send", &[], &Object::new()).await?;
        }
        Ok(Ret::Value(v!(true)))
    }
}

method! {
    /// `@api.model` (digest.py:261): send every activated digest whose next
    /// mailing date is due.
    pub(crate) async fn _cron_send_digest_email(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        let today = odoo_orm::fields_temporal::date_today();
        let digests = recs
            .search(
                &v!([
                    v!(["next_run_date", "<=", Value::Date(today)]),
                    v!(["state", "=", "activated"]),
                ]),
                0,
                None,
                None,
            )
            .await?;
        for digest in digests.iter() {
            // Python: `except MailDeliveryException` — the port's mail.mail
            // send path raises the delivery failure as an internal error with
            // no distinguishable type, so every error of the send is logged
            // here instead of propagating (see the status file).
            if let Err(e) = digest.call("action_send", &[], &Object::new()).await {
                let digest_id = digest.ids().first().and_then(Id::as_i64).unwrap_or(0);
                // `_logger.warning('MailDeliveryException while sending digest %d. Digest
                // is now scheduled for next cron update.', digest.id)` — `log` is no
                // dependency of this crate; the `odoo::logging::Logger` stands in.
                odoo::logging::Logger::new(LOGGER_NAME).warning(format!(
                    "MailDeliveryException while sending digest {digest_id}. \
                     Digest is now scheduled for next cron update. ({e})"
                ));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_unsubscribe_token` (digest.py:270): Generate a secure hash for
    /// this digest and user. It allows to unsubscribe from a digest while
    /// keeping some security in that process.
    ///
    /// :param int user_id: ID of the user to unsubscribe
    pub(crate) async fn _get_unsubscribe_token(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let user_id: i64 = p.get("user_id", 0)?;
        p.done()?;
        recs.ensure_one()?;
        // tools.hmac(self.env(su=True), 'digest-unsubscribe', (self.id, user_id))
        // — misc.hmac reads `database.secret` from ir.config_parameter.
        let secret = ret_value(
            recs.model("ir.config_parameter")
                .sudo(true)
                .call("get_str", &[v!("database.secret")], &Object::new())
                .await?,
            "ir.config_parameter.get_str",
        )?
        .to_string();
        let message = Value::Tuple(vec![recs.id()?.to_value(), Value::from(user_id)]);
        Ok(Ret::Value(Value::from(odoo_tools::misc::hmac(
            "digest-unsubscribe",
            &message,
            secret.as_bytes(),
            odoo_tools::misc::HashFunction::Sha256,
        )?)))
    }
}

method! {
    /// `_compute_tips` (digest.py:366): the tips the user has not received
    /// yet, rendered; the consumed tips are marked as received.
    pub(crate) async fn _compute_tips(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let company_value: Value = p.get("company", Value::Bool(false))?;
        let user_value: Value = p.get("user", Value::Bool(false))?;
        let tips_count: i64 = p.get("tips_count", 1)?;
        let consumed: bool = p.get("consumed", true)?;
        p.done()?;
        let _ = &company_value; // bound like the Python signature, unused there
        let env = recs.env();
        let user = env.model("res.users").browse(ids_of_value(&user_value));
        let user_id = user.id()?.to_value();
        let all_group_ids = user.recs("all_group_ids").await?;
        let tips = env
            .model("digest.tip")
            .search(
                &v!([
                    v!(["user_ids", "!=", user_id]),
                    v!("|"),
                    v!(["group_id", "in", rec_ids_value(&all_group_ids)?]),
                    v!(["group_id", "=", Value::Bool(false)]),
                ]),
                0,
                Some(tips_count),
                None,
            )
            .await?;
        let mut tip_descriptions: Vec<Value> = Vec::new();
        for tip in tips.iter() {
            // tools.html_sanitize(mail.render.mixin._render_template(...)[tip.id])
            let rendered = ret_value(
                env.model("mail.render.mixin")
                    .sudo(true)
                    .call(
                        "_render_template",
                        &[tip.get("tip_description").await?, v!("digest.tip"), rec_ids_value(&tip)?],
                        &vals! {"engine": "qweb", "options": v!({"post_process": v!(true)})},
                    )
                    .await?,
                "mail.render.mixin._render_template",
            )?;
            let id_key = tip.id()?.to_value().to_string();
            let body = rendered.get(&id_key).cloned().unwrap_or(Value::Bool(false));
            // `tools.html_sanitize(...)`: the default arguments of the Python.
            let sanitized = odoo_tools::mail::html_sanitize(
                body.as_str(),
                true,
                true,
                false,
                false,
                true,
                true,
                false,
                false,
                "html",
            )?;
            tip_descriptions.push(Value::from(sanitized.unwrap_or_default()));
        }
        if consumed {
            // tips.user_ids += user
            let current = tips.recs("user_ids").await?;
            tips.set("user_ids", rec_ids_value(&current.union_one(&user)?)?).await?;
        }
        Ok(Ret::Value(Value::from_vec(tip_descriptions)))
    }
}

method! {
    /// `_compute_preferences` (digest.py:387): Give an optional text for
    /// preferences, like a shortcut for configuration.
    ///
    /// :returns: html to put in template
    pub(crate) async fn _compute_preferences(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let company_value: Value = p.get("company", Value::Bool(false))?;
        let user_value: Value = p.get("user", Value::Bool(false))?;
        p.done()?;
        let _ = &company_value; // bound like the Python signature, unused there
        let env = recs.env();
        let user = env.model("res.users").browse(ids_of_value(&user_value));
        let mut preferences: Vec<Value> = Vec::new();
        if env.context().get("digest_slowdown").is_some_and(|value| value.is_truthy()) {
            let next_periodicity = ret_value(
                recs.call("_get_next_periodicity", &[], &Object::new()).await?,
                "_get_next_periodicity",
            )?;
            let new_periodicity_str =
                next_periodicity.idx(1).cloned().unwrap_or(Value::Bool(false)).to_string();
            preferences.push(Value::from(format!(
                "We have noticed you did not connect these last few days. \
                 We have automatically switched your preference to {new_periodicity_str} Digests."
            )));
        } else if recs.get("periodicity").await?.as_str() == Some("daily")
            && has_group(&user, "base.group_erp_manager").await?
        {
            // Markup('<p>%s<br /><a href="%s" target="_blank" ...>%s</a></p>') % (
            //     _('Prefer a broader overview?'),
            //     f'/digest/{self.id:d}/set_periodicity?periodicity=weekly',
            //     _('Switch to weekly Digests'))
            let id = db_id(&recs.id()?)?;
            preferences.push(Value::from(format!(
                "<p>Prefer a broader overview?<br /><a href=\"/digest/{id}/set_periodicity?periodicity=weekly\" \
                 target=\"_blank\" style=\"color:#017e84; font-weight: bold;\">Switch to weekly Digests</a></p>"
            )));
        }
        if has_group(&user, "base.group_erp_manager").await? {
            // Markup('<p>%s<br /><a href="%s" target="_blank" ...>%s</a></p>') % (
            //     _('Want to customize this email?'), f'/odoo/{self._name}/{self.id:d}',
            //     _('Choose the metrics you care about'))
            let id = db_id(&recs.id()?)?;
            preferences.push(Value::from(format!(
                "<p>Want to customize this email?<br /><a href=\"/odoo/{}/{id}\" \
                 target=\"_blank\" style=\"color:#017e84; font-weight: bold;\">Choose the metrics you care about</a></p>",
                recs.model_name(),
            )));
        }
        Ok(Ret::Value(Value::from_vec(preferences)))
    }
}
