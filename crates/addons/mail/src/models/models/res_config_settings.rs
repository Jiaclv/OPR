//! Port of `odoo/addons/mail/models/res_config_settings.py` (unit
//! mail-mdl-models): the `res.config.settings` extension configuring the mail
//! servers, the SFU/Twilio call servers and the translation/GIF APIs.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::method::{Method, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

use super::ret_records;

/// `SFU_CLIENT_SOURCE_URL` (res_config_settings.py:11): ir.asset resolves this
/// URL to the attachment containing the custom bundle.
pub const SFU_CLIENT_SOURCE_URL: &str = "/_custom/mail/static/lib/odoo_sfu/odoo_sfu.js";
/// `SFU_CLIENT_TARGET` (res_config_settings.py:12).
pub const SFU_CLIENT_TARGET: &str = "/mail/static/lib/odoo_sfu/odoo_sfu.js";

/// `class ResConfigSettings(models.TransientModel)` (res_config_settings.py:15):
/// inherit the base settings to add a counter of failed email + configure the
/// alias domain.
pub struct ResConfigSettings;

impl ModelDef for ResConfigSettings {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        // `_inherit = 'res.config.settings'` (the TransientModel base of the
        // defining class makes it transient)
        ModelMeta::extending(&["res.config.settings"]).transient()
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // Deviation: the `config_parameter=...` attribute of these fields has
            // no slot in the port's `FieldDef` yet (like the base settings
            // fields — see the unit status file); the values are declared
            // without it.
            FieldDef::boolean("external_email_server_default").string("Use Custom Email Servers"),
            FieldDef::integer("fail_counter").string("Fail Mail").compute("_compute_fail_counter"),
            FieldDef::many2one("alias_domain_id", "mail.alias.domain")
                .string("Alias Domain")
                .readonly(false)
                .related("company_id.alias_domain_id")
                .help(
                    "If you have setup a catch-all email domain redirected to the Odoo server, \
                     enter the domain name here.",
                ),
            FieldDef::boolean("module_google_gmail").string("Support Gmail Authentication"),
            FieldDef::boolean("module_microsoft_outlook").string("Support Outlook Authentication"),
            FieldDef::boolean("restrict_template_rendering").string("Restrict Template Rendering").help(
                "Users will still be able to render templates.\nHowever only Mail Template \
                 Editors will be able to create new dynamic templates or modify existing ones.",
            ),
            FieldDef::boolean("use_call_server").string("Use Call Server").help(
                "If you want to use your own SFU or ICE servers for video calls.",
            ),
            FieldDef::boolean("use_twilio_rtc_servers").string("Use Twilio ICE servers").help(
                "If you want to use twilio as TURN/STUN server provider",
            ),
            FieldDef::char("twilio_account_sid").string("Account SID"),
            FieldDef::char("twilio_account_token").string("Account Auth Token"),
            FieldDef::boolean("use_sfu_server").string("Use SFU server").help(
                "If you want to setup SFU server for large group calls.",
            ),
            FieldDef::char("sfu_server_url").string("SFU Server URL"),
            FieldDef::char("sfu_server_key").string("SFU Server key").help("Base64 encoded key"),
            FieldDef::boolean("use_custom_sfu_client").string("Use Custom SFU Bundle"),
            FieldDef::text("sfu_client_source").string("SFU Client Bundle").help(
                "SFU JS client bundle loaded by every SFU participant",
            ),
            FieldDef::char("email_primary_color").related("company_id.email_primary_color").readonly(false),
            FieldDef::char("email_secondary_color").related("company_id.email_secondary_color").readonly(false),
            FieldDef::boolean("use_tenor_api").string("Use Klipy API").help(
                "If you want to use Klipy API to share GIFs in conversations.",
            ),
            FieldDef::char("tenor_api_key").string("Klipy API key").help(
                "Add a Klipy GIF API key to enable GIFs support. \
                 https://docs.klipy.com/getting-started",
            ),
            FieldDef::boolean("use_google_translate_api").string("Use Google Translate API").help(
                "If you want to use Google Translate API to enable message translation.",
            ),
            FieldDef::char("google_translate_api_key").string("Message Translation API Key").help(
                "A valid Google API key is required to enable message translation. \
                 https://cloud.google.com/translate/docs/setup",
            ),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model
            Method::new("get_values", get_values).model(),
            Method::new("set_values", set_values),
            // @api.model
            Method::new("_get_sfu_client_asset", _get_sfu_client_asset).model(),
            Method::new("_save_sfu_client_asset", _save_sfu_client_asset),
            Method::new("_compute_fail_counter", _compute_fail_counter),
            Method::new("action_open_sfu_client_source", action_open_sfu_client_source),
            Method::new("action_save_sfu_client_asset", action_save_sfu_client_asset),
            Method::new("open_email_layout", open_email_layout),
            Method::new("open_mail_templates", open_mail_templates),
        ]
    }
}

method! {
    /// `get_values(self)` (res_config_settings.py:90), `@api.model`.
    pub async fn get_values(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // values = super().get_values()
        let mut values = match cx.call_super(recs, args, kwargs).await? {
            Ret::Value(value) => value
                .as_object()
                .cloned()
                .ok_or_else(|| OdooError::internal("res.config.settings.get_values did not return a dict"))?,
            _ => return Err(OdooError::internal("res.config.settings.get_values did not return a dict")),
        };
        // values["use_custom_sfu_client"] = client_asset.active
        let client_asset = ret_records(
            recs.call("_get_sfu_client_asset", &[], &Object::new()).await?,
            "ResConfigSettings._get_sfu_client_asset",
        )?;
        let active = if client_asset.is_empty() { Value::Bool(false) } else { client_asset.get("active").await? };
        values.insert("use_custom_sfu_client".to_string(), active);
        Ok(Ret::Value(Value::Object(values)))
    }
}

method! {
    /// `set_values(self)` (res_config_settings.py:96).
    pub async fn set_values(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.call("_save_sfu_client_asset", &[], &Object::new()).await?;
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `_get_sfu_client_asset(self)` (res_config_settings.py:100), `@api.model`.
    pub async fn _get_sfu_client_asset(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let asset = recs
            .model("ir.asset")
            .with_context(vals! {"active_test": false, "website_id": false})
            .search(
                &v!([
                    v!(["bundle", "=", "mail.assets_odoo_sfu"]),
                    v!(["directive", "=", "replace"]),
                    v!(["path", "=", SFU_CLIENT_SOURCE_URL]),
                    v!(["target", "=", SFU_CLIENT_TARGET]),
                ]),
                0,
                Some(1),
                None,
            )
            .await?;
        Ok(Ret::Records(asset))
    }
}

/// The `(source_attachment, client_asset)` ids of `_save_sfu_client_asset`,
/// decoded from the dynamic calls.
async fn serve_attachment_of(recs: &Records) -> OdooResult<Records> {
    let attachment = recs.model("ir.attachment").with_context(vals! {"website_id": false});
    ret_records(
        attachment.sudo(true).call("_get_serve_attachment", &[v!(SFU_CLIENT_SOURCE_URL)], &Object::new()).await?,
        "ir.attachment._get_serve_attachment",
    )
}

/// `(source_attachment.raw or b"").decode()` — the utf-8 decode of the raw
/// bytes of an attachment (a decode error is an internal error, like the
/// `UnicodeDecodeError` the Python would raise; an empty recordset reads
/// `False`, i.e. no bytes).
async fn raw_text_of(attachment: &Records, what: &str) -> OdooResult<String> {
    if attachment.is_empty() {
        return Ok(String::new());
    }
    let raw = attachment.get("raw").await?;
    let bytes: Vec<u8> = match &raw {
        Value::Binary(bytes) => bytes.clone(),
        value if !value.is_truthy() => Vec::new(),
        other => {
            return Err(OdooError::internal(format!(
                "{what}: the raw attachment value is not a binary ({})",
                other.type_name()
            )))
        }
    };
    String::from_utf8(bytes)
        .map_err(|err| OdooError::internal(format!("{what}: the raw attachment is not utf-8 ({err})")))
}

method! {
    /// `_save_sfu_client_asset(self, client_source=None)`
    /// (res_config_settings.py:112).
    pub async fn _save_sfu_client_asset(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let client_source: Option<String> = p.opt("client_source")?;
        p.done()?;
        let attachment = recs.model("ir.attachment").with_context(vals! {"website_id": false});
        let asset = recs.model("ir.asset").with_context(vals! {"active_test": false, "website_id": false});
        let source_attachment = serve_attachment_of(recs).await?;
        let client_asset = ret_records(
            recs.call("_get_sfu_client_asset", &[], &Object::new()).await?,
            "ResConfigSettings._get_sfu_client_asset",
        )?;
        let source_provided = client_source.is_some();
        let mut client_source = client_source.unwrap_or_default();
        if !source_provided {
            client_source = raw_text_of(&source_attachment, "_save_sfu_client_asset").await?;
        }
        // client_asset_active = (self.use_call_server and self.use_sfu_server
        //     and self.use_custom_sfu_client)
        let client_asset_active = recs.get("use_call_server").await?.is_truthy()
            && recs.get("use_sfu_server").await?.is_truthy()
            && recs.get("use_custom_sfu_client").await?.is_truthy();
        if client_asset_active && client_source.trim().is_empty() {
            // self.env._("Cannot activate custom SFU client without providing a source.")
            return Err(OdooError::user(
                "Cannot activate custom SFU client without providing a source.",
            ));
        }
        if source_provided && !source_attachment.is_empty() {
            let encoded_source = client_source.clone().into_bytes();
            let raw = source_attachment.get("raw").await?;
            let current: Vec<u8> = match &raw {
                Value::Binary(bytes) => bytes.clone(),
                value if !value.is_truthy() => Vec::new(),
                other => {
                    return Err(OdooError::internal(format!(
                        "_save_sfu_client_asset: the raw attachment value is not a binary ({})",
                        other.type_name()
                    )))
                }
            };
            if current != encoded_source {
                source_attachment.set("raw", Value::binary(encoded_source)).await?;
            }
        } else if source_provided {
            attachment
                .create(vec![vals! {
                    "name": "SFU client source",
                    "type": "binary",
                    "url": SFU_CLIENT_SOURCE_URL,
                    "mimetype": "application/javascript",
                    "raw": Value::binary(client_source.clone().into_bytes()),
                }])
                .await?;
        }
        if !client_asset.is_empty() {
            let active = client_asset.get("active").await?;
            if active.is_truthy() != client_asset_active {
                client_asset.set("active", client_asset_active).await?;
            }
        } else if client_asset_active {
            asset
                .create(vec![vals! {
                    "name": "Alternative SFU client",
                    "bundle": "mail.assets_odoo_sfu",
                    "directive": "replace",
                    "path": SFU_CLIENT_SOURCE_URL,
                    "target": SFU_CLIENT_TARGET,
                }])
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_fail_counter(self)` (res_config_settings.py:151).
    pub async fn _compute_fail_counter(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // previous_date = fields.Datetime.now() - datetime.timedelta(days=30)
        let previous_date = odoo_orm::fields_temporal::datetime_now()
            - chrono::Duration::days(30);
        let previous_date = Value::Datetime(previous_date);
        let domain = v!([v!(["date", ">=", previous_date]), v!(["state", "=", "exception"])]);
        let fail_counter = recs.model("mail.mail").sudo(true).search_count(&domain, None).await?;
        recs.set("fail_counter", fail_counter).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `action_open_sfu_client_source(self)` (res_config_settings.py:159).
    pub async fn action_open_sfu_client_source(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let source_attachment = serve_attachment_of(recs).await?;
        let source = raw_text_of(&source_attachment, "action_open_sfu_client_source").await?;
        recs.set("sfu_client_source", source).await?;
        // self.env.ref("mail.res_config_settings_view_form_sfu_client_source").id
        let view = recs
            .env()
            .ref_("mail.res_config_settings_view_form_sfu_client_source", true)
            .await?
            .ok_or_else(|| OdooError::internal("ref mail.res_config_settings_view_form_sfu_client_source did not return a record"))?;
        let view_id = view.id()?.as_i64().unwrap_or(0);
        let self_id = recs.id()?.as_i64().unwrap_or(0);
        Ok(Ret::Value(Value::Object(vals! {
            "name": "SFU Client Bundle",
            "type": "ir.actions.act_window",
            "res_model": recs.model_name(),
            "res_id": self_id,
            "views": v!([v!([view_id, "form"])]),
            "target": "new",
            "context": v!({"dialog_size": "extra-large"}),
        })))
    }
}

method! {
    /// `action_save_sfu_client_asset(self)` (res_config_settings.py:174).
    pub async fn action_save_sfu_client_asset(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let source = recs.get("sfu_client_source").await?;
        let source = if source.is_truthy() { source.to_string() } else { String::new() };
        recs.call("_save_sfu_client_asset", &[Value::from(source)], &Object::new()).await?;
        Ok(Ret::Value(v!({"type": "ir.actions.act_window_close"})))
    }
}

method! {
    /// `open_email_layout(self)` (res_config_settings.py:179).
    pub async fn open_email_layout(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let layout = recs.env().ref_("mail.mail_notification_layout", false).await?;
        let Some(layout) = layout else {
            return Err(OdooError::user("This layout seems to no longer exist."));
        };
        let layout_id = layout.id()?.as_i64().unwrap_or(0);
        Ok(Ret::Value(Value::Object(vals! {
            "type": "ir.actions.act_window",
            "name": "Mail Layout",
            "view_mode": "form",
            "res_id": layout_id,
            "res_model": "ir.ui.view",
        })))
    }
}

method! {
    /// `open_mail_templates(self)` (res_config_settings.py:191).
    pub async fn open_mail_templates(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(recs
            .model("ir.actions.actions")
            .call("_for_xml_id", &[v!("mail.action_email_template_tree_all")], &Object::new())
            .await?)
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::fields::FieldArgs;

    #[test]
    fn test_module_constants() {
        assert_eq!(SFU_CLIENT_SOURCE_URL, "/_custom/mail/static/lib/odoo_sfu/odoo_sfu.js");
        assert_eq!(SFU_CLIENT_TARGET, "/mail/static/lib/odoo_sfu/odoo_sfu.js");
    }

    #[test]
    fn test_meta_is_a_transient_extension() {
        let def = ResConfigSettings;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        // `_inherit = 'res.config.settings'`, no `_name`: a pure extension
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["res.config.settings".to_string()]);
        // models.TransientModel
        assert!(meta.transient);
        assert!(!meta.abstract_);
    }

    #[test]
    fn test_fields_match_the_python_definitions() {
        let fields = ResConfigSettings.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "external_email_server_default",
                "fail_counter",
                "alias_domain_id",
                "module_google_gmail",
                "module_microsoft_outlook",
                "restrict_template_rendering",
                "use_call_server",
                "use_twilio_rtc_servers",
                "twilio_account_sid",
                "twilio_account_token",
                "use_sfu_server",
                "sfu_server_url",
                "sfu_server_key",
                "use_custom_sfu_client",
                "sfu_client_source",
                "email_primary_color",
                "email_secondary_color",
                "use_tenor_api",
                "tenor_api_key",
                "use_google_translate_api",
                "google_translate_api_key",
            ]
        );
        let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        // fail_counter: Integer('Fail Mail', compute='_compute_fail_counter')
        assert_eq!(field("fail_counter").ty, odoo_orm::fields::FieldType::Integer);
        assert_eq!(field("fail_counter").compute.as_ref().and_then(|c| c.as_name()), Some("_compute_fail_counter"));
        // alias_domain_id: related company_id.alias_domain_id, readonly=False
        let alias_domain_id = field("alias_domain_id");
        assert_eq!(alias_domain_id.comodel(), Some("mail.alias.domain"));
        assert_eq!(alias_domain_id.related.as_deref(), Some("company_id.alias_domain_id"));
        assert_eq!(alias_domain_id.readonly, Some(false));
        // sfu_client_source: Text
        assert_eq!(field("sfu_client_source").ty, odoo_orm::fields::FieldType::Text);
        // email_primary_color / email_secondary_color: related to the company
        assert_eq!(field("email_primary_color").related.as_deref(), Some("company_id.email_primary_color"));
        assert_eq!(field("email_secondary_color").related.as_deref(), Some("company_id.email_secondary_color"));
        // the booleans are booleans (the builders carry no type-specific args)
        assert_eq!(field("use_call_server").ty, odoo_orm::fields::FieldType::Boolean);
        assert!(matches!(&field("use_call_server").args, FieldArgs::None));
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = ResConfigSettings.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "get_values",
                "set_values",
                "_get_sfu_client_asset",
                "_save_sfu_client_asset",
                "_compute_fail_counter",
                "action_open_sfu_client_source",
                "action_save_sfu_client_asset",
                "open_email_layout",
                "open_mail_templates",
            ]
        );
        let flags_of = |name: &str| {
            methods.iter().find(|m| m.name == name).map(|m| m.flags.clone()).unwrap()
        };
        // @api.model
        assert!(flags_of("get_values").model);
        assert!(flags_of("_get_sfu_client_asset").model);
        assert!(!flags_of("set_values").model);
    }
}
