//! Port of `odoo/addons/mail/models/ir_websocket.py` (unit
//! mail-mdl-ir_ui_menu): the `IrWebsocket` extension of `ir.websocket`,
//! handling mail specific features (presence in particular).

use std::collections::HashMap;
use std::sync::LazyLock;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::method;
use odoo_orm::method::{Method, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

/// `PRESENCE_CHANNEL_PREFIX` (ir_websocket.py:12).
pub const PRESENCE_CHANNEL_PREFIX: &str = "odoo-presence-";

/// `PRESENCE_CHANNEL_REGEX` (ir_websocket.py:13): the presence channels
/// `odoo-presence-<model>_<record_id>` with their optional access token
/// (`-<token>` where the token is `<64 hex>o0x<hex>`).
pub static PRESENCE_CHANNEL_REGEX: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(concat!(
        r"(?P<model>res\.users|mail\.guest)_(?P<record_id>\d+)",
        r"(?:-(?P<token>[a-f0-9]{64}o0x[a-f0-9]+))?$",
    ))
    .expect("valid PRESENCE_CHANNEL_REGEX")
});

/// `_logger = logging.getLogger(__name__)` (ir_websocket.py:18): the logger
/// name of the Python module.
pub const LOGGER_NAME: &str = "odoo.addons.mail.models.ir_websocket";

/// `_logger` (the `log` facade macros are not a dependency of addon crates).
fn _logger() -> odoo::logging::Logger {
    odoo::logging::Logger::new(LOGGER_NAME)
}

/// `class IrWebsocket(models.AbstractModel)` (ir_websocket.py:21):
/// `_inherit = "ir.websocket"` — override to handle mail specific features
/// (presence in particular).
pub struct IrWebsocket;

impl ModelDef for IrWebsocket {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.websocket"]).abstract_() // _inherit, no _name, AbstractModel
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_serve_ir_websocket", _serve_ir_websocket),
            // @add_guest_to_context
            Method::new("_subscribe", _subscribe),
            // @add_guest_to_context
            Method::new("_update_mail_presence", _update_mail_presence),
            Method::new("_build_bus_channel_list", _build_bus_channel_list),
            Method::new("_on_websocket_closed", _on_websocket_closed),
        ]
    }
}

method! {
    /// `_serve_ir_websocket(event_name, data)` (ir_websocket.py:26): override
    /// to process update_presence.
    pub async fn _serve_ir_websocket(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let event_name: String = p.get("event_name", String::new())?;
        let data: Value = p.get("data", v!({}))?;
        p.done()?;
        cx.call_super(recs, args, kwargs).await?;
        if event_name == "update_presence" {
            // self._update_mail_presence(**data)
            let data_kwargs = data.as_object().cloned().unwrap_or_default();
            recs.call("_update_mail_presence", &[], &data_kwargs).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_subscribe(og_data)` (ir_websocket.py:32), decorated with
    /// `@add_guest_to_context` (mail/tools/discuss.py:26): the decorator
    /// extracts the guest from the request and puts it in the context before
    /// the body runs.
    ///
    /// The decorator needs the websocket request (`wsrequest` in
    /// odoo.addons.bus.websocket), which the port's http layer does not have
    /// yet, and `mail.guest._get_guest_from_token` (discuss units).
    pub async fn _subscribe(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _og_data: Value = p.get("og_data", Value::Null)?;
        p.done()?;
        let _ = recs;
        let _ = cx;
        todo!("TODO(port): ir_websocket.py:32 uses @add_guest_to_context (mail tools + bus websocket units)")
    }
}

method! {
    /// `_update_mail_presence(inactivity_period)` (ir_websocket.py:36),
    /// decorated with `@add_guest_to_context`.
    ///
    /// Deviation: the decorator is not applied (see `_subscribe`) — the guest
    /// is not put in the context, so a guest's persona is only found when the
    /// caller already set it; logged-in users are unaffected.
    pub async fn _update_mail_presence(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let inactivity_period: Value = p.get("inactivity_period", Value::Null)?;
        p.done()?;
        // user, guest = self.env["res.users"]._get_current_persona()
        let (user, guest) = current_persona(recs).await?;
        if user.is_none() && guest.is_none() {
            return Ok(Ret::None);
        }
        // self.env["mail.presence"]._try_update_presence(user or guest, inactivity_period)
        let persona = match user.or(guest) {
            Some(persona) => persona,
            None => return Ok(Ret::None),
        };
        recs.model("mail.presence")
            .call(
                "_try_update_presence",
                &[super::value_of_records(&persona)],
                &vals! {"inactivity_period": inactivity_period},
            )
            .await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_build_bus_channel_list(channels)` (ir_websocket.py:43): turn the
    /// presence channels of the subscription into `(record, "presence")`
    /// channels for the allowed users and guests.
    ///
    /// The recordset channels travel as `[[model, [ids]], "presence"]` (see
    /// [`super::value_of_records`]); the bus addon (not ported yet) fixes the
    /// wire shape of the channels it receives.
    pub async fn _build_bus_channel_list(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let channels: Value = p.get("channels", v!([]))?;
        p.done()?;
        // model_ids_to_token = defaultdict(dict); channels_to_clear = set()
        let mut model_ids_to_token: HashMap<&str, HashMap<i64, String>> = HashMap::new();
        let mut kept_channels: Vec<Value> = Vec::new();
        for channel in channels.as_slice().unwrap_or_default() {
            // if not isinstance(channel, str) or not channel.startswith(PREFIX): continue
            let Some(channel_str) = channel.as_str() else {
                kept_channels.push(channel.clone());
                continue;
            };
            if !channel_str.starts_with(PRESENCE_CHANNEL_PREFIX) {
                kept_channels.push(channel.clone());
                continue;
            }
            // (Python adds the channel to channels_to_clear; the filtered
            // list below is built in the same pass.)
            let Some(captures) = PRESENCE_CHANNEL_REGEX.captures(channel_str) else {
                _logger().warning(format!("Malformed presence channel: {channel_str}"));
                continue;
            };
            let model = captures.name("model").map(|m| m.as_str()).unwrap_or_default();
            let record_id = captures.name("record_id").and_then(|m| m.as_str().parse::<i64>().ok()).unwrap_or(0);
            let token = captures.name("token").map(|m| m.as_str().to_string()).unwrap_or_default();
            model_ids_to_token.entry(model).or_default().insert(record_id, token);
        }
        // channels = [c for c in channels if c not in channels_to_clear]
        let mut channels = kept_channels;

        // sudo - res.partner, mail.guest: can access presence targets to decide whether
        // the current user is allowed to read it or not.
        let user_tokens = model_ids_to_token.get("res.users").cloned().unwrap_or_default();
        let user_ids: Vec<i64> = user_tokens.keys().copied().collect();
        let users = recs
            .model("res.users")
            .with_context(vals! {"active_test": false})
            .sudo(true)
            .search(&v!([v!(["id", "in", Value::from_vec(user_ids)])]), 0, None, None)
            .await?
            .sudo(false);
        let (user, _guest) = current_persona(recs).await?;
        // allowed_users = users.filtered(token or has_access('read')) | user
        let allowed_users = users
            .filtered(|user| {
                let user_tokens = user_tokens.clone();
                Box::pin(async move {
                    let user_id = user.id()?.as_i64().unwrap_or(0);
                    let token = user_tokens.get(&user_id).map(String::as_str).unwrap_or_default();
                    // verify_limited_field_access_token(p, "im_status", token, scope="mail.presence")
                    let secret = odoo_tools::misc::hmac_secret_from_env(&Value::Null)?;
                    let verified = odoo_tools::misc::verify_limited_field_access_token(
                        user.model_name(),
                        user_id,
                        "im_status",
                        token,
                        "mail.presence",
                        &secret,
                    )?;
                    if verified {
                        return Ok(true);
                    }
                    user.has_access("read").await
                })
            })
            .await?;
        let allowed_users = allowed_users.union_one(&user.unwrap_or_else(|| recs.model("res.users")))?;

        let guest_tokens = model_ids_to_token.get("mail.guest").cloned().unwrap_or_default();
        let guest_ids: Vec<i64> = guest_tokens.keys().copied().collect();
        let guests = recs
            .model("mail.guest")
            .sudo(true)
            .search(&v!([v!(["id", "in", Value::from_vec(guest_ids)])]), 0, None, None)
            .await?
            .sudo(false);
        let (_user, guest) = current_persona(recs).await?;
        let allowed_guests = guests
            .filtered(|guest| {
                let guest_tokens = guest_tokens.clone();
                Box::pin(async move {
                    let guest_id = guest.id()?.as_i64().unwrap_or(0);
                    let token = guest_tokens.get(&guest_id).map(String::as_str).unwrap_or_default();
                    let secret = odoo_tools::misc::hmac_secret_from_env(&Value::Null)?;
                    let verified = odoo_tools::misc::verify_limited_field_access_token(
                        guest.model_name(),
                        guest_id,
                        "im_status",
                        token,
                        "mail.presence",
                        &secret,
                    )?;
                    if verified {
                        return Ok(true);
                    }
                    guest.has_access("read").await
                })
            })
            .await?;
        let allowed_guests = allowed_guests.union_one(&guest.unwrap_or_else(|| recs.model("mail.guest")))?;

        // channels.extend((user, "presence") for user in allowed_users)
        for persona in allowed_users.iter() {
            channels.push(v!([super::value_of_records(&persona), "presence"]));
        }
        for persona in allowed_guests.iter() {
            channels.push(v!([super::value_of_records(&persona), "presence"]));
        }
        // return super()._build_bus_channel_list(channels)
        cx.call_super(recs, &[Value::from_vec(channels)], kwargs).await
    }
}

method! {
    /// `_on_websocket_closed(cookies)` (ir_websocket.py:92): set the presence
    /// of the current user and guest offline.
    pub async fn _on_websocket_closed(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let cookies: Value = p.get("cookies", v!({}))?;
        p.done()?;
        cx.call_super(recs, args, kwargs).await?;
        let user = recs.env().user();
        // if self.env.user and not self.env.user._is_public():
        if !user.is_empty() {
            let is_public = super::ret_value(
                user.call("_is_public", &[], &Object::new()).await?,
                "res.users._is_public",
            )?;
            if !is_public.is_truthy() {
                // sudo: mail.presence - user can update their own presence
                user.sudo(true).recs("presence_ids").await?.set("status", "offline").await?;
            }
        }
        // token = cookies.get(self.env["mail.guest"]._cookie_name) — the cookie
        // name is the class attribute `dgid` of mail.guest
        // (discuss/mail_guest.py:23, unit mail-mdl-discuss_*); the port keeps
        // the literal until the integrator routes it through the guest unit.
        const GUEST_COOKIE_NAME: &str = "dgid";
        let token = cookies.get(GUEST_COOKIE_NAME).cloned().unwrap_or(Value::Null);
        let ret = recs.model("mail.guest").call("_get_guest_from_token", &[token], &Object::new()).await?;
        let guest = super::ret_records(ret, "mail.guest._get_guest_from_token")?;
        // if guest := ...: sudo: mail.presence - guest can update their own presence
        if !guest.is_empty() {
            guest.sudo(true).recs("presence_ids").await?.set("status", "offline").await?;
        }
        Ok(Ret::None)
    }
}

/// `user, guest = self.env["res.users"]._get_current_persona()`: decode the
/// persona the method returned.
///
/// The Python method returns a pair of recordsets (res.users, mail.guest); a
/// `Value` cannot hold recordsets (contract §14), so the wire shape is
/// `[[model, [ids]], [model, [ids]]]` — fixed with the unit porting
/// `res.users._get_current_persona` (mail-mdl-res_role).
async fn current_persona(recs: &Records) -> OdooResult<(Option<Records>, Option<Records>)> {
    let ret = recs.model("res.users").call("_get_current_persona", &[], &Object::new()).await?;
    let value = super::ret_value(ret, "res.users._get_current_persona")?;
    let Some(pair) = value.as_slice().filter(|pair| pair.len() == 2) else {
        return Err(OdooError::internal(format!(
            "res.users._get_current_persona did not return a pair, got {}",
            value.py_repr()
        )));
    };
    let user = super::records_of_value(recs.env(), &pair[0])?;
    let guest = super::records_of_value(recs.env(), &pair[1])?;
    Ok((user, guest))
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_constants_match_the_python_module() {
        assert_eq!(PRESENCE_CHANNEL_PREFIX, "odoo-presence-");
        assert_eq!(LOGGER_NAME, "odoo.addons.mail.models.ir_websocket");
    }

    #[test]
    fn test_meta_is_an_abstract_extension() {
        let def = IrWebsocket;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["ir.websocket".to_string()]);
        assert!(meta.abstract_);
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = IrWebsocket.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_serve_ir_websocket",
                "_subscribe",
                "_update_mail_presence",
                "_build_bus_channel_list",
                "_on_websocket_closed",
            ]
        );
    }

    /// `PRESENCE_CHANNEL_REGEX` (ir_websocket.py:13): the channel shapes the
    /// clients send, with and without the access token.
    #[test]
    fn test_presence_channel_regex() {
        let full = format!("{PRESENCE_CHANNEL_PREFIX}res.users_42-{}o0x1a2b", "a".repeat(64));
        let captures = PRESENCE_CHANNEL_REGEX.captures(&full).expect("a user presence channel");
        assert_eq!(captures.name("model").map(|m| m.as_str()), Some("res.users"));
        assert_eq!(captures.name("record_id").map(|m| m.as_str()), Some("42"));
        let expected_token = format!("{}o0x1a2b", "a".repeat(64));
        assert_eq!(captures.name("token").map(|m| m.as_str()), Some(expected_token.as_str()));

        let guest_channel = format!("{PRESENCE_CHANNEL_PREFIX}mail.guest_7");
        let captures = PRESENCE_CHANNEL_REGEX.captures(&guest_channel).expect("a guest presence channel");
        assert_eq!(captures.name("model").map(|m| m.as_str()), Some("mail.guest"));
        assert_eq!(captures.name("record_id").map(|m| m.as_str()), Some("7"));
        assert!(captures.name("token").is_none());

        // malformed: unknown model, non-numeric id, bad token
        assert!(PRESENCE_CHANNEL_REGEX.captures(&format!("{PRESENCE_CHANNEL_PREFIX}res.partner_1")).is_none());
        assert!(PRESENCE_CHANNEL_REGEX.captures(&format!("{PRESENCE_CHANNEL_PREFIX}res.users_x")).is_none());
        assert!(PRESENCE_CHANNEL_REGEX.captures(&format!("{PRESENCE_CHANNEL_PREFIX}res.users_1-not-a-token")).is_none());
    }
}
