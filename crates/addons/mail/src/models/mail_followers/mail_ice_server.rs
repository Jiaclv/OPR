//! Port of `odoo/addons/mail/models/mail_ice_server.py` (unit
//! mail-mdl-mail_followers): `MailIceServer` (`mail.ice.server`), the STUN /
//! TURN servers used by RTC calls.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, SelectionSpec};
use odoo_orm::method;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

/// `class MailIceServer(models.Model)` (mail_ice_server.py:11). Python keeps
/// a module logger (`_logger = logging.getLogger(__name__)`), used only
/// inside `_get_ice_servers` (not ported yet — see the status file).
pub struct MailIceServer;

impl ModelDef for MailIceServer {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("mail.ice.server") // _name
            .description("ICE Server")     // _description
            .rec_name("uri")               // _rec_name = "uri"
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::selection(
                "server_type",
                SelectionSpec::Static(vec![("stun".to_string(), "stun:".to_string()), ("turn".to_string(), "turn:".to_string())]),
            )
            .string("Type")
            .required(true)
            .default(v!("stun")),
            FieldDef::char("uri").string("URI").required(true),
            FieldDef::char("username"),
            FieldDef::char("credential"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_get_local_ice_servers", _get_local_ice_servers),
            Method::new("_get_ice_servers", _get_ice_servers),
        ]
    }
}

method! {
    /// `_get_local_ice_servers(self)` (mail_ice_server.py:21).
    ///
    /// :return: List of up to 5 dict, each of which representing a stun or
    ///   turn server
    pub async fn _get_local_ice_servers(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // firefox has a hard cap of 5 ice servers
        let ice_servers = recs.sudo(true).search(&v!([]), 0, Some(5), None).await?;
        let mut formatted_ice_servers: Vec<Value> = Vec::new();
        for ice_server in ice_servers.iter() {
            let server_type = ice_server.get("server_type").await?;
            let uri = ice_server.get("uri").await?;
            let mut formatted_ice_server = vals! {
                "urls": format!("{}:{}", server_type.to_string(), uri.to_string()),
            };
            let username = ice_server.get("username").await?;
            if username.is_truthy() {
                formatted_ice_server.insert("username".to_string(), username);
            }
            let credential = ice_server.get("credential").await?;
            if credential.is_truthy() {
                formatted_ice_server.insert("credential".to_string(), credential);
            }
            formatted_ice_servers.push(Value::Object(formatted_ice_server));
        }
        Ok(Ret::Value(Value::from_vec(formatted_ice_servers)))
    }
}

method! {
    /// `_get_ice_servers(self)` (mail_ice_server.py:39).
    ///
    /// :return: List of dict, each of which representing a stun or turn
    ///   server, formatted as expected by the specifications of
    ///   RTCConfiguration.iceServers
    ///
    /// TODO(port): the Twilio branch needs
    /// `mail.tools.discuss.get_twilio_credentials` (mail tools unit) and an
    /// HTTP client for `requests.post` (`requests` has no equivalent in the
    /// unit dependencies); the local fallback above is ported.
    pub async fn _get_ice_servers(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        todo!("TODO(port): mail_ice_server.py:39 uses mail.tools.discuss.get_twilio_credentials (mail tools unit) and requests.post (no HTTP client in the unit dependencies)")
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::fields::{FieldArgs, SelectionSpec};

    #[test]
    fn test_meta_and_fields_match_the_python_definitions() {
        let def = MailIceServer;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("mail.ice.server"));
        assert_eq!(meta.description.as_deref(), Some("ICE Server"));
        assert_eq!(meta.rec_name.as_deref(), Some("uri"));

        let fields = def.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["server_type", "uri", "username", "credential"]);
        let server_type = fields.iter().find(|f| f.name == "server_type").unwrap();
        let FieldArgs::Selection { selection: Some(SelectionSpec::Static(pairs)), .. } = &server_type.args else {
            panic!("server_type is a Selection");
        };
        assert_eq!(
            pairs,
            &vec![("stun".to_string(), "stun:".to_string()), ("turn".to_string(), "turn:".to_string())]
        );
        assert_eq!(server_type.required, Some(true));
        // default='stun'
        assert!(server_type.default.is_some());
        let uri = fields.iter().find(|f| f.name == "uri").unwrap();
        assert_eq!(uri.string.as_deref(), Some("URI"));
        assert_eq!(uri.required, Some(true));
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = MailIceServer.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(names, vec!["_get_local_ice_servers", "_get_ice_servers"]);
    }
}
