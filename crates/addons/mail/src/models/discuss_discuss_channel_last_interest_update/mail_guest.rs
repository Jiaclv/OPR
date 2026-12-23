//! Port of `odoo/addons/mail/models/discuss/mail_guest.py` (unit
//! mail-mdl-discuss_discuss_channel_last_interest_update): the `MailGuest`
//! model (`mail.guest`).

use std::sync::{Arc, LazyLock};

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{DefaultFn, FieldDef, SelectionSpec};
use odoo_orm::method;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;
use odoo_orm::records::{ContextReplace, Records};

use super::{consteq, database_secret, db_id, ids_of_value, leaf, or_false, rec_ids_value, ret_records, ret_value};

/// `_cookie_name = 'dgid'` (mail_guest.py:23).
pub(crate) const COOKIE_NAME: &str = "dgid";

/// `_cookie_separator = '|'` (mail_guest.py:24).
pub(crate) const COOKIE_SEPARATOR: &str = "|";

/// The selection of `timezone = fields.Selection(string="Timezone", selection=_tz_get)`
/// (mail_guest.py:35): every timezone of
/// `odoo.tools.date_utils.all_timezones`, sorted, with the POSIX `Etc/*`
/// entries moved at the end (see bug 1086728) — `_tz_get` of
/// `base/models/res_partner.py:138`, written as its result.
/// INTEGRATION: use `odoo_addon_base::models::res_partner::_tz_get`.
pub static _TZS: LazyLock<Vec<(String, String)>> = LazyLock::new(|| {
    let mut tzs: Vec<String> = odoo_tools::date_utils::all_timezones().to_vec();
    tzs.sort_by_key(|tz| {
        // Python: `tz if not tz.startswith('Etc/') else '_'`
        if tz.starts_with("Etc/") { "_".to_string() } else { tz.clone() }
    });
    tzs.into_iter().map(|tz| (tz.clone(), tz)).collect()
});

/// `access_token = fields.Char(..., default=lambda self: str(uuid.uuid4()), ...)`
/// (mail_guest.py:31) — the default needs the `uuid` crate, which the crate
/// dependencies do not list yet.
fn access_token_default() -> DefaultFn {
    Arc::new(|_recs: &Records| {
        Box::pin(async {
            todo!("TODO(port): mail_guest.py:31 needs the uuid crate (str(uuid.uuid4()))")
        })
    })
}

/// `class MailGuest(models.Model)` (mail_guest.py:18).
pub struct MailGuest;

impl ModelDef for MailGuest {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        // `_name = 'mail.guest'`, `_description = "Guest"`,
        // `_inherit = ["avatar.mixin", "bus.listener.mixin"]`.
        // `_avatar_name_field = "name"` has no ModelMeta equivalent: it is the
        // avatar.mixin default field (see the base-mixins unit).
        ModelMeta {
            inherit: vec!["avatar.mixin".into(), "bus.listener.mixin".into()],
            ..ModelMeta::new("mail.guest").description("Guest")
        }
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // name = fields.Char(string="Name", required=True) (mail_guest.py:30)
            FieldDef::char("name").string("Name").required(true),
            // access_token = fields.Char(string="Access Token", default=..., groups='base.group_system',
            //     required=True, readonly=True, copy=False)
            FieldDef::char("access_token")
                .string("Access Token")
                .default(access_token_default())
                .groups("base.group_system")
                .required(true)
                .readonly(true)
                .copy(false),
            // country_id = fields.Many2one(string="Country", comodel_name='res.country')
            FieldDef::many2one("country_id", "res.country").string("Country"),
            // email = fields.Char()
            FieldDef::char("email"),
            // lang = fields.Selection(string="Language", selection=_lang_get)
            FieldDef::selection("lang", SelectionSpec::Method("_lang_get")).string("Language"),
            // timezone = fields.Selection(string="Timezone", selection=_tz_get)
            FieldDef::selection("timezone", SelectionSpec::Static(_TZS.clone())).string("Timezone"),
            // channel_ids = fields.Many2many(string="Channels", comodel_name='discuss.channel',
            //     relation='discuss_channel_member', column1='guest_id', column2='channel_id', copy=False)
            FieldDef::many2many("channel_ids", "discuss.channel", "discuss_channel_member", "guest_id", "channel_id")
                .string("Channels")
                .copy(false),
            // presence_ids = fields.One2many("mail.presence", "guest_id", groups="base.group_system")
            FieldDef::one2many("presence_ids", "mail.presence", "guest_id").groups("base.group_system"),
            // im_status = fields.Selection(..., "IM Status", compute=..., compute_sudo=True)
            FieldDef::selection(
                "im_status",
                SelectionSpec::Static(vec![
                    ("online".to_string(), "Online".to_string()),
                    ("away".to_string(), "Away".to_string()),
                    ("offline".to_string(), "Offline".to_string()),
                ]),
            )
            .string("IM Status")
            .compute("_compute_im_status")
            .compute_sudo(true),
            // offline_since = fields.Datetime("Offline since", compute=..., compute_sudo=True)
            FieldDef::datetime("offline_since")
                .string("Offline since")
                .compute("_compute_im_status")
                .compute_sudo(true),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model def _lang_get(self) — defined before the fields, the
            // `selection=_lang_get` of the lang field resolves to it
            Method::new("_lang_get", _lang_get).model(),
            // @api.depends("presence_ids.status") (mail_guest.py:51)
            Method::new("_compute_im_status", _compute_im_status).depends(&["presence_ids.status"]),
            // @api.depends("name") @api.depends_context("display_email", "formatted_display_name") (line 61)
            Method::new("_compute_display_name", _compute_display_name)
                .depends(&["name"])
                .depends_context(&["display_email", "formatted_display_name"]),
            // def _get_guest_from_token(self, token=None) (line 80)
            Method::new("_get_guest_from_token", _get_guest_from_token),
            // def _get_guest_from_context(self) (line 92)
            Method::new("_get_guest_from_context", _get_guest_from_context),
            // def _get_or_create_guest(self, *, guest_name, country_code, timezone) (line 100)
            Method::new("_get_or_create_guest", _get_or_create_guest),
            // def _get_timezone_from_request(self, request) (line 113)
            Method::new("_get_timezone_from_request", _get_timezone_from_request),
            // def _update_name(self, name) (line 117)
            Method::new("_update_name", _update_name),
            // def _update_timezone(self, timezone) (line 129)
            Method::new("_update_timezone", _update_timezone),
            // def _get_im_status_access_token(self) (line 140)
            Method::new("_get_im_status_access_token", _get_im_status_access_token),
            // def _avatar_generate_svg(self) (line 149)
            Method::new("_avatar_generate_svg", _avatar_generate_svg),
            // def _store_avatar_fields(self, res) (line 157)
            Method::new("_store_avatar_fields", _store_avatar_fields),
            // def _store_im_status_fields(self, res) (line 161)
            Method::new("_store_im_status_fields", _store_im_status_fields),
            // def _set_auth_cookie(self) (line 165)
            Method::new("_set_auth_cookie", _set_auth_cookie),
            // def _format_auth_cookie(self) (line 180)
            Method::new("_format_auth_cookie", _format_auth_cookie),
        ]
    }
}

method! {
    /// `_lang_get(self)` (mail_guest.py:27), `@api.model`.
    pub async fn _lang_get(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `return self.env['res.lang'].get_installed()`
        Ok(Ret::Value(ret_value(
            recs.model("res.lang").call("get_installed", &[], &Object::new()).await?,
            "res.lang.get_installed",
        )?))
    }
}

method! {
    /// `_compute_im_status(self)` (mail_guest.py:52),
    /// `@api.depends("presence_ids.status")`.
    pub async fn _compute_im_status(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for guest in recs.iter() {
            // Python: `guest.im_status = guest.presence_ids.status or "offline"` —
            // the presence of a guest is a single record (or none)
            let presence = guest.recs("presence_ids").await?;
            let status = if presence.is_empty() {
                Value::Bool(false)
            } else {
                presence.get("status").await?
            };
            let status = or_false(&status);
            let im_status = if status.is_truthy() { status } else { v!("offline") };
            guest.set("im_status", im_status.clone()).await?;
            // Python: `guest.offline_since = (guest.presence_ids.last_poll
            //     if guest.im_status == "offline" else None)`
            let offline_since = if im_status == v!("offline") {
                if presence.is_empty() {
                    Value::Bool(false)
                } else {
                    presence.get("last_poll").await?
                }
            } else {
                Value::Null
            };
            guest.set("offline_since", offline_since).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_display_name(self)` (mail_guest.py:63),
    /// `@api.depends("name")` `@api.depends_context("display_email", "formatted_display_name")`.
    pub async fn _compute_display_name(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `if not self.env.context.get("display_email"): super()._compute_display_name(); return`
        if !recs.env().context().get("display_email").is_some_and(Value::is_truthy) {
            cx.call_super(recs, args, kwargs).await?;
            return Ok(Ret::None);
        }
        for guest in recs.iter() {
            let guest_name = guest.get("name").await?.to_string();
            // Python: `if self.env.context.get("formatted_display_name"):`
            let display_name = if recs.env().context().get("formatted_display_name").is_some_and(Value::is_truthy) {
                // Python: `self.env._("%(guest_name)s --%(guest_indicator)s--",
                //     guest_name=guest.name, guest_indicator="(External)")`
                format!("{guest_name} --(External)--")
            } else {
                // Python: `self.env._("%(guest_name)s (External)", guest_name=guest.name)`
                format!("{guest_name} (External)")
            };
            guest.set("display_name", Value::from(display_name)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_guest_from_token(self, token=None)` (mail_guest.py:80): returns
    /// the guest record for the given token, if applicable.
    pub async fn _get_guest_from_token(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let token: Option<String> = p.opt("token")?;
        p.done()?;
        // Python: `guest = self.env["mail.guest"]`
        let mut guest = recs.model("mail.guest");
        // Python: `parts = (token or "").split(self._cookie_separator)`
        let parts: Vec<&str> = token.as_deref().unwrap_or("").split(COOKIE_SEPARATOR).collect();
        if parts.len() == 2 {
            let (guest_id_text, guest_access_token) = (parts[0], parts[1]);
            // Python: `self.browse(int(guest_id))` — `int()` raises ValueError
            let guest_id: i64 = guest_id_text.parse::<i64>().map_err(|_| {
                OdooError::internal(format!(
                    "ValueError: invalid literal for int() with base 10: {guest_id_text:?}"
                ))
            })?;
            // sudo: mail.guest: guests need sudo to read their access_token
            let candidate = recs.browse(vec![guest_id]).sudo(true).exists().await?;
            let access_token = candidate.get("access_token").await?;
            // Python: `if not guest or not guest.access_token or not consteq(guest.access_token, guest_access_token):`
            if candidate.is_empty() || !access_token.is_truthy() {
                guest = recs.model("mail.guest");
            } else if !consteq(&access_token.to_string(), guest_access_token) {
                guest = recs.model("mail.guest");
            } else {
                guest = candidate;
            }
        }
        // Python: `return guest.sudo(False)`
        Ok(Ret::Records(guest.sudo(false)))
    }
}

method! {
    /// `_get_guest_from_context(self)` (mail_guest.py:92): returns the current
    /// guest record from the context, if applicable.
    ///
    /// The context value carries the ids of the guest (a `Value` cannot hold a
    /// recordset, contract §13; the Python `isinstance(guest, mail.guest)`
    /// check reads here as "the ids are set").
    pub async fn _get_guest_from_context(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `guest = self.env.context.get('guest')`
        let guest_ids = recs
            .env()
            .context()
            .get("guest")
            .filter(|value| value.is_truthy())
            .map(ids_of_value)
            .unwrap_or_default();
        if !guest_ids.is_empty() {
            // Python: `assert len(guest) <= 1, "Context guest should be empty or a single record."`
            if guest_ids.len() > 1 {
                return Err(OdooError::internal("Context guest should be empty or a single record."));
            }
            // Python: `return guest.sudo(False).with_context(guest=guest)`
            let guest = recs.model("mail.guest").browse(guest_ids).sudo(false);
            let mut context = Object::new();
            context.insert("guest".to_string(), rec_ids_value(&guest)?);
            return Ok(Ret::Records(guest.with_context(ContextReplace(context))));
        }
        // Python: `return self.env['mail.guest']`
        Ok(Ret::Records(recs.model("mail.guest")))
    }
}

method! {
    /// `_get_or_create_guest(self, *, guest_name, country_code, timezone)`
    /// (mail_guest.py:100).
    pub async fn _get_or_create_guest(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let guest_name: String = p.get("guest_name", String::new())?;
        let country_code: String = p.get("country_code", String::new())?;
        let timezone: Value = p.get("timezone", Value::Bool(false))?;
        p.done()?;
        // Python: `if not (guest := self._get_guest_from_context()):`
        let existing = ret_records(
            recs.call("_get_guest_from_context", &[], &Object::new()).await?,
            recs,
            "mail.guest._get_guest_from_context",
        )?;
        let guest = if existing.is_empty() {
            // Python: `"country_id": self.env["res.country"].search([("code", "=", country_code)]).id`
            // — the `.id` of an empty search result is `None`
            let country = recs
                .model("res.country")
                .search(&Value::from_vec([leaf("code", "=", Value::from(country_code.as_str()))]), 0, None, None)
                .await?;
            let country_id = if country.is_empty() {
                Value::Null
            } else {
                Value::Int(db_id(&country.id()?)?)
            };
            // Python: `"lang": get_lang(self.env).code`
            let lang = odoo_orm::lang::get_lang(recs, None).await?.code;
            let mut vals = Object::new();
            vals.insert("country_id".to_string(), country_id);
            vals.insert("lang".to_string(), Value::from(lang));
            vals.insert("name".to_string(), Value::from(guest_name));
            vals.insert("timezone".to_string(), timezone);
            let guest = recs.create(vec![vals]).await?;
            // Python: `guest._set_auth_cookie()`
            guest.call("_set_auth_cookie", &[], &Object::new()).await?;
            guest
        } else {
            existing
        };
        // Python: `return guest.sudo(False)`
        Ok(Ret::Records(guest.sudo(false)))
    }
}

method! {
    /// `_get_timezone_from_request(self, request)` (mail_guest.py:113).
    ///
    /// The `request` argument of the Python signature cannot travel through a
    /// `Value`; the port reads the current request from the task-local (the
    /// callers always pass the current one).
    pub async fn _get_timezone_from_request(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _request: Option<Value> = p.opt("request")?;
        p.done()?;
        // Python: `timezone = request.cookies.get('tz')`
        let Some(request) = odoo_http::root::request_opt() else {
            return Err(OdooError::internal(
                "mail.guest._get_timezone_from_request requires an HTTP request",
            ));
        };
        let timezone = request.cookies().get("tz").and_then(Value::as_str).map(str::to_string);
        // Python: `return timezone if timezone in all_timezones else False`
        match timezone {
            Some(timezone) if odoo_tools::date_utils::all_timezones().iter().any(|candidate| *candidate == timezone) => {
                Ok(Ret::Value(Value::from(timezone)))
            }
            _ => Ok(Ret::Value(Value::Bool(false))),
        }
    }
}

method! {
    /// `_update_name(self, name)` (mail_guest.py:117).
    pub async fn _update_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let name: String = p.get("name", String::new())?;
        p.done()?;
        recs.ensure_one()?;
        // Python: `name = name.strip()`
        let name = name.trim().to_string();
        if name.chars().count() < 1 {
            return Err(OdooError::user("Guest's name cannot be empty."));
        }
        if name.chars().count() > 512 {
            return Err(OdooError::user("Guest's name is too long."));
        }
        // Python: `self.name = name`
        recs.set("name", Value::from(name)).await?;
        // Python: `for channel in self.channel_ids: Store(bus_channel=channel).add(self, "_store_avatar_fields")
        //          Store(bus_channel=self).add(self, "_store_avatar_fields")`
        todo!("TODO(port): mail_guest.py:125 uses mail.tools.discuss.Store (mail tools unit)")
    }
}

method! {
    /// `_update_timezone(self, timezone)` (mail_guest.py:129).
    pub async fn _update_timezone(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let timezone: Value = p.get("timezone", Value::Bool(false))?;
        p.done()?;
        // Python: `self.env.cr.execute(query, (timezone, self.id))`
        recs.env().cr().execute(
            r#"
            UPDATE mail_guest
            SET timezone = %s
            WHERE id IN (
                SELECT id FROM mail_guest WHERE id = %s
                FOR NO KEY UPDATE SKIP LOCKED
            )
        "#,
            &[timezone, Value::Int(db_id(&recs.id()?)?)],
        ).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_get_im_status_access_token(self)` (mail_guest.py:140): return a scoped
    /// access token for the `im_status` field. The token is used in
    /// `ir_websocket._prepare_subscribe_data` to grant access to presence channels.
    ///
    /// :rtype: str
    pub async fn _get_im_status_access_token(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        // Python: `return limited_field_access_token(self, "im_status", scope="mail.presence")`
        // — the token is signed with the `database.secret` config parameter
        let secret = database_secret(recs).await?;
        let token = odoo_tools::misc::limited_field_access_token(
            recs.model_name(),
            db_id(&recs.id()?)?,
            "im_status",
            None,
            "mail.presence",
            secret.as_bytes(),
        )?;
        Ok(Ret::Value(v!(token)))
    }
}

method! {
    /// `_avatar_generate_svg(self)` (mail_guest.py:149): generate an
    /// ``id``-stable avatar showing the guest initials.
    ///
    /// Overrides the single-initial default from ``avatar.mixin`` so guest
    /// avatars show the full initials like channel avatars.
    pub async fn _avatar_generate_svg(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `return generate_text_avatar_svg(avatar_initials(self.name), str(self.id))`
        // — `generate_text_avatar_svg` lives in the base-mixins unit
        // (avatar_mixin.py), `avatar_initials` in the discuss_channel unit
        let name = recs.get("name").await?;
        let _ = (name, super::avatar_initials(""));
        todo!(
            "TODO(port): mail_guest.py:155 uses avatar_mixin.generate_text_avatar_svg (unit base-mixins) and discuss_channel.avatar_initials (unit mail-mdl-discuss_discuss_channel)"
        )
    }
}

method! {
    /// `_store_avatar_fields(self, res)` (mail_guest.py:157).
    pub async fn _store_avatar_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        p.done()?;
        // Python: `res.attr("avatar_128_access_token", lambda g: g._get_avatar_128_access_token());
        //          res.extend(["name", "write_date"])`
        todo!("TODO(port): mail_guest.py:157 uses mail.tools.discuss.Store.FieldList (mail tools unit)")
    }
}

method! {
    /// `_store_im_status_fields(self, res)` (mail_guest.py:161).
    pub async fn _store_im_status_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        p.done()?;
        // Python: `res.attr("im_status");
        //          res.attr("im_status_access_token", lambda g: g._get_im_status_access_token())`
        todo!("TODO(port): mail_guest.py:161 uses mail.tools.discuss.Store.FieldList (mail tools unit)")
    }
}

method! {
    /// `_set_auth_cookie(self)` (mail_guest.py:165): add a cookie to the
    /// response to identify the guest. Every route that expects a guest will
    /// make use of it to authenticate the guest through `add_guest_to_context`.
    pub async fn _set_auth_cookie(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        // Python: `expiration_date = datetime.now() + timedelta(days=365)`
        let expiration_date = chrono::Local::now().naive_local() + chrono::Duration::days(365);
        // Python: `request.future_response.set_cookie(self._cookie_name, self._format_auth_cookie(),
        //     httponly=True, expires=expiration_date)`
        let Some(request) = odoo_http::root::request_opt() else {
            return Err(OdooError::internal("mail.guest._set_auth_cookie requires an HTTP request"));
        };
        let cookie_value = ret_value(
            recs.call("_format_auth_cookie", &[], &Object::new()).await?,
            "mail.guest._format_auth_cookie",
        )?
        .to_string();
        request
            .future_response()
            .set_cookie(
                COOKIE_NAME,
                &cookie_value,
                None,
                odoo_http::response::CookieExpiration::At(expiration_date),
                None,
                None,
                false,
                true,
                None,
                "required",
            )
            .await?;
        // Python: `request.update_context(guest=self.sudo(False))`
        let mut context = Object::new();
        context.insert("guest".to_string(), rec_ids_value(&recs.sudo(false))?);
        request.update_context(ContextReplace(context))?;
        Ok(Ret::None)
    }
}

method! {
    /// `_format_auth_cookie(self)` (mail_guest.py:180): format the cookie value
    /// for the given guest.
    ///
    /// :return: formatted cookie value
    /// :rtype: str
    pub async fn _format_auth_cookie(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        // Python: `return f"{self.id}{self._cookie_separator}{self.access_token}"`
        let access_token = recs.get("access_token").await?;
        Ok(Ret::Value(v!(format!(
            "{}{}{}",
            db_id(&recs.id()?)?,
            COOKIE_SEPARATOR,
            access_token.to_string(),
        ))))
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::environments::Environment;
    use odoo_orm::fields::{FieldArgs, GroupsSpec};
    use odoo_orm::model_class::ModelClass;
    use odoo_orm::registry::Registry;

    #[test]
    fn test_meta_describes_the_python_class() {
        let def = MailGuest;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("mail.guest"));
        assert_eq!(meta.description.as_deref(), Some("Guest"));
        assert_eq!(
            meta.inherit,
            vec!["avatar.mixin".to_string(), "bus.listener.mixin".to_string()]
        );
    }

    #[test]
    fn test_fields_match_the_python_definitions() {
        let fields = MailGuest.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "name",
                "access_token",
                "country_id",
                "email",
                "lang",
                "timezone",
                "channel_ids",
                "presence_ids",
                "im_status",
                "offline_since",
            ]
        );
        let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        // access_token: groups, required, readonly, copy=False, default
        let access_token = field("access_token");
        assert_eq!(
            access_token.groups.as_ref().map(|g| match g {
                GroupsSpec::XmlIds(xmlids) => xmlids.as_str(),
                GroupsSpec::Method(_) => "",
            }),
            Some("base.group_system"),
        );
        assert_eq!(access_token.required, Some(true));
        assert_eq!(access_token.readonly, Some(true));
        assert_eq!(access_token.copy, Some(false));
        assert!(access_token.default.is_some());
        // lang: selection resolves the `_lang_get` method
        let lang = field("lang");
        assert_eq!(lang.ty, FieldType::Selection);
        assert_eq!(lang.string.as_deref(), Some("Language"));
        // timezone: the static `_tz_get` list
        let timezone = field("timezone");
        assert_eq!(timezone.string.as_deref(), Some("Timezone"));
        // channel_ids: the explicit relation table of the member model
        let channel_ids = field("channel_ids");
        assert_eq!(channel_ids.comodel(), Some("discuss.channel"));
        assert_eq!(channel_ids.copy, Some(false));
        let FieldArgs::Many2many { relation, column1, column2, .. } = &channel_ids.args else {
            panic!("channel_ids is a many2many");
        };
        assert_eq!(relation.as_deref(), Some("discuss_channel_member"));
        assert_eq!(column1.as_deref(), Some("guest_id"));
        assert_eq!(column2.as_deref(), Some("channel_id"));
        // presence_ids: group-limited one2many
        let presence_ids = field("presence_ids");
        assert_eq!(presence_ids.comodel(), Some("mail.presence"));
        assert_eq!(
            presence_ids.groups.as_ref().map(|g| match g {
                GroupsSpec::XmlIds(xmlids) => xmlids.as_str(),
                GroupsSpec::Method(_) => "",
            }),
            Some("base.group_system"),
        );
        // im_status / offline_since: the same compute, compute_sudo
        for name in ["im_status", "offline_since"] {
            let field = field(name);
            assert_eq!(field.compute.as_ref().and_then(|c| c.as_name()), Some("_compute_im_status"), "{name}");
            assert_eq!(field.compute_sudo, Some(true), "{name}");
        }
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = MailGuest.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_lang_get",
                "_compute_im_status",
                "_compute_display_name",
                "_get_guest_from_token",
                "_get_guest_from_context",
                "_get_or_create_guest",
                "_get_timezone_from_request",
                "_update_name",
                "_update_timezone",
                "_get_im_status_access_token",
                "_avatar_generate_svg",
                "_store_avatar_fields",
                "_store_im_status_fields",
                "_set_auth_cookie",
                "_format_auth_cookie",
            ]
        );
        // @api.model on _lang_get; the compute depends
        let lang_get = methods.iter().find(|m| m.name == "_lang_get").unwrap();
        assert!(lang_get.flags.model);
        let compute = methods.iter().find(|m| m.name == "_compute_im_status").unwrap();
        assert_eq!(compute.flags.depends, vec!["presence_ids.status"]);
        let display_name = methods.iter().find(|m| m.name == "_compute_display_name").unwrap();
        assert_eq!(display_name.flags.depends, vec!["name"]);
        assert_eq!(display_name.flags.depends_context, vec!["display_email", "formatted_display_name"]);
    }

    #[test]
    fn test_cookie_constants_match_python() {
        assert_eq!(COOKIE_NAME, "dgid");
        assert_eq!(COOKIE_SEPARATOR, "|");
    }

    #[test]
    fn test_tzs_selection_is_sorted_with_etc_last() {
        let tzs = _TZS.clone();
        assert!(!tzs.is_empty());
        // every entry maps a timezone to itself
        for (value, label) in &tzs {
            assert_eq!(value, label);
        }
        // the `Etc/*` entries are sorted at the end
        let first_etc = tzs.iter().position(|(tz, _)| tz.starts_with("Etc/"));
        if let Some(first_etc) = first_etc {
            assert!(tzs[first_etc..].iter().all(|(tz, _)| tz.starts_with("Etc/")));
            assert!(tzs[..first_etc].iter().all(|(tz, _)| !tz.starts_with("Etc/")));
        }
    }

    /// An empty `mail.guest` recordset over a bare registry.
    fn test_guest_recs() -> Records {
        let mut registry = Registry::init("discuss_mail_guest", Vec::new());
        let mut class = ModelClass::new("mail.guest", MailGuest.meta());
        for field in MailGuest.fields() {
            let mut field = field;
            field.setup_attrs("mail.guest", &field.name.clone());
            class.fields.insert(field.name.clone(), field);
        }
        registry.set_model("mail.guest", Arc::new(class));
        Environment::null_cursor(Arc::new(registry)).model("mail.guest")
    }

    /// The `MethodFn` of a registered method.
    fn method_fn(name: &str) -> odoo_orm::method::MethodFn {
        MailGuest
            .methods()
            .into_iter()
            .find(|m| m.name == name)
            .unwrap()
            .func
    }

    #[tokio::test]
    async fn test_compute_im_status_defaults_to_offline_on_empty() {
        // the loop does nothing on an empty recordset (like Python)
        let recs = test_guest_recs();
        let compute = method_fn("_compute_im_status");
        let chain = Arc::new(odoo_orm::model_class::MethodChain::from_methods(Vec::new()));
        let mut cx = MethodCtx::new(chain, 0);
        let ret = compute(&recs, &[], &Object::new(), &mut cx).await.unwrap();
        assert!(matches!(ret, Ret::None));
    }

    #[tokio::test]
    #[should_panic(expected = "TODO(port): mail_guest.py:31")]
    async fn test_access_token_default_stays_a_todo() {
        let recs = test_guest_recs();
        let field = MailGuest
            .fields()
            .into_iter()
            .find(|f| f.name == "access_token")
            .unwrap();
        let default = field.default.expect("access_token has a default");
        match default {
            odoo_orm::fields::MethodSpec::Default(closure) => {
                let _ = closure(&recs).await;
            }
            _ => panic!("the default is a closure"),
        }
    }

    #[tokio::test]
    async fn test_get_guest_from_token_with_malformed_token() {
        // `_get_guest_from_token("nope")` — one part only: the empty recordset
        let recs = test_guest_recs();
        let get_token = method_fn("_get_guest_from_token");
        let chain = Arc::new(odoo_orm::model_class::MethodChain::from_methods(Vec::new()));
        let mut cx = MethodCtx::new(chain, 0);
        let ret = get_token(&recs, &[v!("nope")], &Object::new(), &mut cx).await.unwrap();
        let Ret::Records(guest) = ret else { panic!("a recordset") };
        assert!(guest.is_empty());
        assert_eq!(guest.model_name(), "mail.guest");
    }

    #[tokio::test]
    async fn test_get_guest_from_token_with_bad_id_errors_like_int() {
        // `int("abc")` raises ValueError in Python
        let recs = test_guest_recs();
        let get_token = method_fn("_get_guest_from_token");
        let chain = Arc::new(odoo_orm::model_class::MethodChain::from_methods(Vec::new()));
        let mut cx = MethodCtx::new(chain, 0);
        let result = get_token(&recs, &[v!("abc|token")], &Object::new(), &mut cx).await;
        assert!(result.is_err(), "int('abc') raises ValueError");
    }

    #[tokio::test]
    async fn test_get_guest_from_context_without_context_value() {
        let recs = test_guest_recs();
        let get_context = method_fn("_get_guest_from_context");
        let chain = Arc::new(odoo_orm::model_class::MethodChain::from_methods(Vec::new()));
        let mut cx = MethodCtx::new(chain, 0);
        let ret = get_context(&recs, &[], &Object::new(), &mut cx).await.unwrap();
        let Ret::Records(guest) = ret else { panic!("a recordset") };
        assert!(guest.is_empty());
    }
}
