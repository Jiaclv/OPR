//! Port of `odoo/addons/base/models/ir_mail_server.py` (unit base-ir-mail-server).
//!
//! `IrMail_Server` represents an SMTP server, able to send outgoing emails,
//! with SSL and TLS capabilities. The module also holds the address helpers
//! (`extract_rfc2822_addresses`, ...) and the message building / envelope
//! preparation used by `mail.mail`.
//!
//! The Python standard-library pieces the file drives are ported as the
//! submodules of this unit:
//! - [`email_message`] -- the `email.message.EmailMessage` +
//!   `email.policy.SMTP` slice (headers, `set_content`/`add_alternative`/
//!   `add_attachment`, RFC 2047 encoding, no-fold identification headers,
//!   `as_string`, header parsing);
//! - [`smtp`] -- the `smtplib.SMTP` connection object and the attributes
//!   `_connect__` stores on it.
//!
//! Everything that needs a **live** SMTP/TLS session (opening the socket,
//! STARTTLS/AUTH, the MAIL FROM / RCPT TO / DATA probes of
//! `test_smtp_connection`, SEND/QUIT) keeps its signature and is an honest
//! `todo!()`: the SMTP client crate (`lettre`, the workspace stand-in for
//! `smtplib`) is not added to this crate's dependency list yet. See the
//! status file `porting/status/base-ir-mail-server.md` for the exact list
//! and for the deviations (message-over-Value as raw bytes, `current_test`).
//!
//! Dropped (Python-interpreter machinery, no Rust equivalent needed):
//! - the `smtplib.SMTP._print_debug` / `smtplib.stderr` monkeypatches
//!   (`_print_debug`, `WriteToLogger`) -- the SMTP stand-in logs via
//!   `odoo::netsvc`;
//! - `_verify_check_hostname_callback` (pyOpenSSL-specific signature); the
//!   hostname verification of the strict TLS variants belongs to the TLS
//!   stack of the future SMTP client.

#[path = "ir_mail_server/email_message.rs"]
pub mod email_message;
#[path = "ir_mail_server/smtp.rs"]
pub mod smtp;

use std::sync::{Arc, LazyLock};

use regex::Regex;

use odoo::config;
use odoo::prelude::*;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, SelectionSpec};
// `use odoo_orm::method;` also brings the `method!` macro into scope (it is
// `#[macro_export]`ed at the crate root).
use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::{ModelMeta, SqlConstraint};
use odoo_orm::records::Records;

use odoo_tools::mail::{email_domain_extract, email_domain_normalize, email_normalize, formataddr};

use email_message::{make_msgid, rfc2822_now, EmailMessage};
use smtp::SmtpSession;

/// `SMTP_TIMEOUT`: number of seconds before we give up on an SMTP exchange.
pub const SMTP_TIMEOUT: u64 = 60;

/// `MailDeliveryException`: specific exception subclass for mail delivery
/// errors. The port's `OdooError` has no delivery variant yet; `send_email`
/// maps the SMTP failures onto an internal error carrying the title and the
/// message -- see [`mail_delivery_exception`] and the status file
/// ("For the integrator": a dedicated variant would let `mail.mail` catch
/// delivery failures specifically).

/// Headers excluded from folding by RFC2047 section 5.
/// Python: `RFC5322_IDENTIFICATION_HEADERS` (consumed by the no-fold rules of
/// [`email_message`]).
pub const RFC5322_IDENTIFICATION_HEADERS: [&str; 4] =
    ["message-id", "in-reply-to", "references", "resent-msg-id"];

/// User-defined headers that may not fit on 78 characters.
/// Python: `USER_DEFINED_HEADERS` (consumed by [`email_message`]).
pub const USER_DEFINED_HEADERS: [&str; 7] =
    ["bcc", "cc", "from", "reply-to", "subject", "to", "list-unsubscribe"];

/// `_logger = logging.getLogger(__name__)`. The `log` crate is not in this
/// crate's dependency list, so the logger object of `odoo::netsvc` is used.
fn _logger() -> odoo::netsvc::Logger {
    odoo::netsvc::Logger::new("odoo.addons.base.models.ir_mail_server")
}

/// `_test_logger = logging.getLogger('odoo.tests')`.
fn _test_logger() -> odoo::netsvc::Logger {
    odoo::netsvc::Logger::new("odoo.tests")
}

/// `MailDeliveryException("Mail Delivery Failed", msg)`: the port has no
/// delivery-failure variant in `odoo::exceptions`, so the error travels as an
/// internal error prefixed with the title.
pub fn mail_delivery_exception(title: &str, msg: &str) -> OdooError {
    OdooError::internal(format!("{title}\n{msg}"))
}

/// `is_ascii(s)`: whether every code point of ``s`` is ASCII.
pub fn is_ascii(s: &str) -> bool {
    s.chars().all(|cp| (cp as u32) < 128)
}

/// `address_pattern`: the candidates `extract_rfc2822_addresses` considers.
static ADDRESS_PATTERN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"([^" ,<@]+@[^>" ,]+)"#).expect("address_pattern"));

/// Returns a list of valid RFC2822 addresses that can be found in ``text``,
/// ignoring malformed ones and non-ASCII ones.
///
/// Python takes any falsy value (`None`, `False`, `''`) as ``text``; the port
/// takes `Option<&str>`.
pub fn extract_rfc2822_addresses(text: Option<&str>) -> Vec<String> {
    let Some(text) = text.filter(|text| !text.is_empty()) else {
        return Vec::new();
    };
    let mut valid_addresses = Vec::new();
    for candidate in ADDRESS_PATTERN.find_iter(text) {
        // Python catches `idna.IDNAError` here: a candidate whose domain
        // cannot be IDNA-encoded is dropped.
        if let Ok(address) = formataddr(("", candidate.as_str()), "ascii") {
            valid_addresses.push(address);
        }
    }
    valid_addresses
}

/// `email_normalize` bound to its Python default (`strict=True`), as a plain
/// function pointer for [`first_match`].
fn normalize_email_strict(email: &str) -> Option<String> {
    email_normalize(email, true)
}

/// `email_domain_normalize` as a plain function pointer for [`first_match`].
fn normalize_domain(domain: &str) -> Option<String> {
    email_domain_normalize(domain)
}

/// The `first_match` closure of `_find_mail_server`: the first mail server of
/// ``mail_servers`` whose (truthy) `from_filter` has a comma-separated part
/// that ``normalize`` maps to ``target``.
async fn first_match(
    mail_servers: &Records,
    target: Option<&str>,
    normalize: fn(&str) -> Option<String>,
) -> OdooResult<Option<Records>> {
    for mail_server in mail_servers.iter() {
        let from_filter = mail_server.get("from_filter").await?;
        if from_filter.is_truthy() {
            let matches = from_filter
                .as_str()
                .unwrap_or_default()
                .split(',')
                .any(|email| normalize(email.trim()).as_deref() == target);
            if matches {
                return Ok(Some(mail_server));
            }
        }
    }
    Ok(None)
}

/// Extract a `Value` out of a `Ret`, for the dynamic calls below.
fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None | Ret::Records(_) => {
            Err(OdooError::internal(format!("{what} did not return a value")))
        }
    }
}

/// Extract a `Records` out of a `Ret`, for the dynamic calls below.
fn ret_records(ret: Ret, what: &str) -> OdooResult<Records> {
    match ret {
        Ret::Records(recs) => Ok(recs),
        Ret::None | Ret::Value(_) => {
            Err(OdooError::internal(format!("{what} did not return a recordset")))
        }
    }
}

/// A truthy string (`False`/`None`/`''` -> `None`).
fn truthy_str(value: &Value) -> Option<String> {
    if value.is_truthy() {
        value.as_str().map(String::from)
    } else {
        None
    }
}

/// A truthy message header (`message.get(name) or ''` / `or False` chains).
fn opt_header(message: &EmailMessage, name: &str) -> Option<String> {
    message.get(name).filter(|value| !value.is_empty()).map(String::from)
}

/// A truthy context value (`self.env.context.get(key) or default`).
fn context_str(recs: &Records, key: &str) -> Option<String> {
    recs.env().context().get(key).and_then(truthy_str)
}

/// A context value as a list of strings (`self.env.context.get(key) or []`).
fn context_list(recs: &Records, key: &str) -> Vec<String> {
    match recs.env().context().get(key) {
        Some(value) => value
            .as_slice()
            .map(|items| items.iter().filter_map(|v| v.as_str().map(String::from)).collect())
            .unwrap_or_default(),
        None => Vec::new(),
    }
}

/// `email_to` / `email_cc` / `email_bcc` / a `headers` value: lists are joined
/// with commas, like `EmailMessage` does for address lists.
fn join_address_value(value: &Value) -> String {
    match value {
        Value::Array(items) => items.iter().map(Value::to_string).collect::<Vec<_>>().join(", "),
        Value::Null => String::new(),
        _ => value.to_string(),
    }
}

/// The message argument crosses the `Value` boundary as raw RFC 2822 bytes
/// (`Value::Binary`, what `_build_email__` returns) or as a string; the
/// headers are parsed, the body is kept verbatim (see the status file).
fn parse_message_value(value: Value) -> OdooResult<EmailMessage> {
    match value {
        Value::Binary(bytes) => Ok(EmailMessage::parse(&bytes)),
        Value::Str(text) => Ok(EmailMessage::parse(text.as_bytes())),
        other => Err(OdooError::internal(format!(
            "expected the message as raw RFC 2822 bytes, got {}",
            other.type_name()
        ))),
    }
}

/// Bind a required argument (`TypeError` when missing, like Python).
fn required_value(p: &mut Params<'_>, name: &str) -> OdooResult<Value> {
    match p.opt::<Value>(name)? {
        Some(value) if !value.is_null() => Ok(value),
        _ => Err(OdooError::internal(format!("missing required argument: {name:?}"))),
    }
}

/// `IrMail_Server` (`models.Model`).
pub struct IrMailServer;

impl IrMailServer {
    /// `NO_VALID_RECIPIENT`.
    pub const NO_VALID_RECIPIENT: &str = "At least one valid recipient address should be \
         specified for outgoing emails (To/Cc/Bcc)";
    /// `NO_FOUND_FROM`.
    pub const NO_FOUND_FROM: &str = "You must either provide a sender address explicitly or configure \
         using the combination of `mail.catchall.domain` and `mail.default.from` \
         ICPs, in the server configuration file or with the --email-from startup \
         parameter.";
    /// `NO_FOUND_SMTP_FROM`.
    pub const NO_FOUND_SMTP_FROM: &str =
        "The Return-Path or From header is required for any outbound email";
    /// `NO_VALID_FROM`.
    pub const NO_VALID_FROM: &str =
        "Malformed 'Return-Path' or 'From' address. It should contain one valid plain ASCII email";
}

impl ModelDef for IrMailServer {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("ir.mail_server") // _name
            .description("Mail Server") // _description
            .order("sequence, id") // _order
            // `_certificate_requires_tls = models.Constraint(...)`; the name of
            // a `models.Constraint` is the class attribute name without its
            // leading underscore (orm/table_objects.py).
            .sql_constraint(SqlConstraint::new(
                "certificate_requires_tls",
                "CHECK(smtp_encryption != 'none' OR smtp_authentication != 'certificate')",
                "Certificate-based authentication requires a TLS transport",
            ))
        // `_allow_sudo_commands = False`: no equivalent attribute on
        // `ModelMeta` yet (see the status file, "Not ported").
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").string("Name").required(true).index(true),
            FieldDef::char("from_filter")
                .string("FROM Filtering")
                .help("Comma-separated list of addresses or domains for which this server can be used.\ne.g.: \"notification@odoo.com\" or \"odoo.com\""),
            FieldDef::char("smtp_host")
                .string("SMTP Server")
                .help("Hostname or IP of SMTP server"),
            FieldDef::integer("smtp_port")
                .string("SMTP Port")
                .default(v!(25))
                .help("SMTP Port. Usually 465 for SSL, and 25 or 587 for other cases."),
            FieldDef::selection(
                "smtp_authentication",
                SelectionSpec::Static(vec![
                    ("login".to_string(), "Username".to_string()),
                    ("certificate".to_string(), "SSL Certificate".to_string()),
                    ("cli".to_string(), "Command Line Interface".to_string()),
                ]),
            )
            .string("Authenticate with")
            .required(true)
            .default(v!("login")),
            FieldDef::text("smtp_authentication_info")
                .string("Authentication Info")
                .compute("_compute_smtp_authentication_info"),
            FieldDef::char("smtp_user")
                .string("Username")
                .help("Optional username for SMTP authentication")
                .groups("base.group_system"),
            FieldDef::char("smtp_pass")
                .string("Password")
                .help("Optional password for SMTP authentication")
                .groups("base.group_system"),
            FieldDef::selection(
                "smtp_encryption",
                SelectionSpec::Static(vec![
                    ("none".to_string(), "None".to_string()),
                    ("starttls_strict".to_string(), "TLS (STARTTLS), encryption and validation".to_string()),
                    ("starttls".to_string(), "TLS (STARTTLS), encryption only".to_string()),
                    ("ssl_strict".to_string(), "SSL/TLS, encryption and validation".to_string()),
                    ("ssl".to_string(), "SSL/TLS, encryption only".to_string()),
                ]),
            )
            .string("Connection Encryption")
            .required(true)
            .default(v!("none"))
            .help("Choose the connection encryption scheme:\n\
                   - None: SMTP sessions are done in cleartext.\n\
                   - TLS (STARTTLS): TLS encryption is requested at start of SMTP session (Recommended)\n\
                   - SSL/TLS: SMTP sessions are encrypted with SSL/TLS through a dedicated port (default: 465)\n\
                   \n\
                   Choose an additionnal variant for SSL or TLS:\n\
                   - encryption and validation: encrypt the data and authentify the server using its SSL certificate (Recommended)\n\
                   - encryption only: encrypt the data but skip server authentication"),
            FieldDef::binary("smtp_ssl_certificate")
                .string("SSL Certificate")
                .groups("base.group_system")
                .attachment(false)
                .help("SSL certificate used for authentication"),
            FieldDef::binary("smtp_ssl_private_key")
                .string("SSL Private Key")
                .groups("base.group_system")
                .attachment(false)
                .help("SSL private key used for authentication"),
            FieldDef::boolean("smtp_debug")
                .string("Debugging")
                .help("If enabled, the full output of SMTP sessions will be written to the server log at DEBUG level (this is very verbose and may include confidential info!)"),
            FieldDef::integer("sequence")
                .string("Priority")
                .default(v!(10))
                .help("When no specific mail server is requested for a mail, the highest priority one is used. Default priority is 10 (smaller number = higher priority)"),
            FieldDef::boolean("active").default(v!(true)),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_compute_smtp_authentication_info", _compute_smtp_authentication_info)
                .depends(&["smtp_authentication"]),
            Method::new("_check_smtp_ssl_files", _check_smtp_ssl_files).constrains(&[
                "smtp_authentication",
                "smtp_ssl_certificate",
                "smtp_ssl_private_key",
            ]),
            Method::new("write", write),
            Method::new("_active_usages_compute", _active_usages_compute),
            Method::new("_get_max_email_size", _get_max_email_size).model(),
            Method::new("_get_test_email_from", _get_test_email_from),
            Method::new("_get_test_email_to", _get_test_email_to),
            Method::new("test_smtp_connection", test_smtp_connection),
            // Python: a @classmethod
            Method::new("_disable_send", _disable_send),
            Method::new("_connect__", _connect__),
            Method::new("_check_forced_mail_server", _check_forced_mail_server),
            Method::new("_smtp_login__", _smtp_login__),
            Method::new("_build_email__", _build_email__),
            Method::new("_get_default_bounce_address", _get_default_bounce_address).model(),
            Method::new("_get_default_from_address", _get_default_from_address).model(),
            Method::new("_get_default_from_filter", _get_default_from_filter).model(),
            Method::new("_prepare_email_message__", _prepare_email_message__),
            Method::new("_alter_message__", _alter_message__).model(),
            Method::new("_prepare_smtp_to_list", _prepare_smtp_to_list).model(),
            Method::new("send_email", send_email).model(),
            Method::new("_find_mail_server_allowed_domain", _find_mail_server_allowed_domain),
            Method::new("_find_mail_server", _find_mail_server),
            Method::new("_filter_mail_servers_fallback", _filter_mail_servers_fallback).model(),
            Method::new("_match_from_filter", _match_from_filter).model(),
            Method::new("_parse_from_filter", _parse_from_filter).model(),
            Method::new("_onchange_encryption", _onchange_encryption).onchange(&["smtp_encryption"]),
        ]
    }
}

method! {
    /// `@api.depends('smtp_authentication') def _compute_smtp_authentication_info(self)`.
    async fn _compute_smtp_authentication_info(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        for server in recs.iter() {
            let authentication = server.get("smtp_authentication").await?;
            let info = match authentication.as_str() {
                Some("login") => Value::from(
                    "Connect to your server through your usual username and password. \n\
                     This is the most basic SMTP authentication process and \
                     may not be accepted by all providers. \n",
                ),
                Some("certificate") => Value::from(
                    "Authenticate by using SSL certificates, belonging to your domain name. \n\
                     SSL certificates allow you to authenticate your mail server for the entire domain name.",
                ),
                Some("cli") => {
                    Value::from("Use the SMTP configuration set in the \"Command Line Interface\" arguments.")
                }
                _ => null,
            };
            server.set("smtp_authentication_info", info).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `@api.constrains('smtp_authentication', 'smtp_ssl_certificate', 'smtp_ssl_private_key')
    /// def _check_smtp_ssl_files(self)`.
    async fn _check_smtp_ssl_files(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        for mail_server in recs.iter() {
            if mail_server.get("smtp_authentication").await?.as_str() != Some("certificate") {
                continue;
            }
            if !mail_server.get("smtp_ssl_private_key").await?.is_truthy() {
                let name = mail_server.get("name").await?.to_string();
                return Err(OdooError::user(format!("SSL private key is missing for {name}.")));
            }
            if !mail_server.get("smtp_ssl_certificate").await?.is_truthy() {
                let name = mail_server.get("name").await?.to_string();
                return Err(OdooError::user(format!("SSL certificate is missing for {name}.")));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `write(self, vals)`: ensure we cannot archive a server in-use.
    async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;

        let mut usages_per_server = Object::new();
        if !vals.get("active").map(Value::is_truthy).unwrap_or(true) {
            usages_per_server = ret_value(
                recs.call("_active_usages_compute", &[], &Object::new()).await?,
                "_active_usages_compute",
            )?
            .as_object()
            .cloned()
            .unwrap_or_default();
        }

        if usages_per_server.is_empty() {
            return cx.call_super(recs, args, kwargs).await;
        }

        // Write cannot be performed as some server are used, build detailed usage per server
        let is_multiple_server_usage = usages_per_server.len() > 1;
        // Python keys the usage map by recordset; the port keeps (display_name, details)
        // pairs ordered like the servers of `self`.
        let mut usage_details_per_server: Vec<(String, Vec<String>)> = Vec::new();
        for server in recs.iter() {
            let Some(id) = server.id().ok().and_then(|id| id.as_i64()) else { continue };
            let Some(usages) = usages_per_server.get(&id.to_string()) else { continue };
            let mut usage_details: Vec<String> = Vec::new();
            if is_multiple_server_usage {
                usage_details.push(format!(
                    "{} (Dedicated Outgoing Mail Server):",
                    server.get("display_name").await?.to_string(),
                ));
            }
            for usage in usages.as_slice().unwrap_or_default() {
                usage_details.push(format!("- {}", usage.to_string()));
            }
            usage_details_per_server
                .push((server.get("display_name").await?.to_string(), usage_details));
        }

        // Raise the error with the ordered list of servers and concatenated detailed usages
        usage_details_per_server.sort_by(|a, b| a.0.cmp(&b.0));
        let error_server_usage = usage_details_per_server
            .iter()
            .map(|(display_name, _)| display_name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let error_usage_details = usage_details_per_server
            .iter()
            .flat_map(|(_, details)| details.iter())
            .cloned()
            .collect::<Vec<_>>()
            .join("\n");
        if is_multiple_server_usage {
            return Err(OdooError::user(format!(
                "You cannot archive these Outgoing Mail Servers ({error_server_usage}) \
                 because they are still used in the following case(s):\n{error_usage_details}",
            )));
        }
        Err(OdooError::user(format!(
            "You cannot archive this Outgoing Mail Server ({error_server_usage}) \
             because it is still used in the following case(s):\n{error_usage_details}",
        )))
    }
}

method! {
    /// `_active_usages_compute(self)`: compute a dict server id to list of
    /// user-friendly outgoing mail servers usage of this record set.
    ///
    /// This method must be overridden by all modules that uses this class in order to complete
    /// the list with user-friendly string describing the active elements that could send mail
    /// through the instance of this class.
    ///
    /// :return dict: { ir_mail_server.id: usage_str_list }.
    ///
    /// The port returns the dict as a `Value::Object` keyed by the decimal
    /// string of the server id (the calling convention carries `Value`s).
    async fn _active_usages_compute(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (recs, args, kwargs);
        Ok(Ret::Value(v!({})))
    }
}

method! {
    /// `@api.model def _get_max_email_size(self)`.
    async fn _get_max_email_size(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        // Python: self.env['ir.config_parameter'].sudo().get_float('base.default_max_email_size', 20)
        let parameters = recs.model("ir.config_parameter").sudo(true);
        let ret = parameters
            .call("get_float", &[v!("base.default_max_email_size"), v!(20)], &Object::new())
            .await?;
        Ok(Ret::Value(ret_value(ret, "ir.config_parameter.get_float")?))
    }
}

method! {
    /// `_get_test_email_from(self)`: the email used to test the mail server
    /// connection.
    async fn _get_test_email_from(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        recs.ensure_one()?;
        let mut email_from: Option<String> = None;
        let from_filter = recs.get("from_filter").await?;
        let from_filter_parts: Vec<String> = Vec::<String>::from_value(&ret_value(
            recs.call("_parse_from_filter", &[from_filter], &Object::new()).await?,
            "_parse_from_filter",
        )?)?;
        if !from_filter_parts.is_empty() {
            // find first found complete email in filter parts
            email_from = from_filter_parts.iter().find(|email| email.contains('@')).cloned();
            // no complete email -> consider noreply
            if email_from.as_deref().map_or(true, str::is_empty) {
                email_from = Some(format!("noreply@{}", from_filter_parts[0]));
            }
        }
        if email_from.as_deref().map_or(true, str::is_empty) {
            // Fallback to current user email if there's no from filter
            email_from = recs.env().user().get("email").await?.as_str().map(String::from);
        }
        match email_from.filter(|email| !email.is_empty() && email.contains('@')) {
            Some(email_from) => Ok(Ret::Value(Value::from(email_from))),
            None => Err(OdooError::user(
                "Please configure an email on the current user to simulate \
                 sending an email message via this outgoing server",
            )),
        }
    }
}

method! {
    /// `_get_test_email_to(self)`.
    async fn _get_test_email_to(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (recs, args, kwargs);
        Ok(Ret::Value(v!("noreply@odoo.com")))
    }
}

method! {
    /// `test_smtp_connection(self)`: test the connection.
    ///
    /// :return: client action to notify the user of the result of the operation
    /// :rtype: dict
    ///
    /// :raises UserError: if the connection fails
    async fn test_smtp_connection(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        for server in recs.iter() {
            // simulate sending an email from current user's address - without sending it!
            // (`_get_test_email_from` raises when nothing is configured.)
            let _email_from = ret_value(
                server.call("_get_test_email_from", &[], &Object::new()).await?,
                "_get_test_email_from",
            )?;
            let _email_to = ret_value(
                server.call("_get_test_email_to", &[], &Object::new()).await?,
                "_get_test_email_to",
            )?;
            let server_id = server.id().ok().and_then(|id| id.as_i64());
            // Python: `smtp = self._connect__(mail_server_id=server.id, allow_archived=True,
            // smtp_from=email_from)`, then probes MAIL FROM (250), RCPT TO (250|251) and
            // the beginning of DATA (354) on the session, mapping the
            // smtplib/socket/ssl errors to UserError.
            let smtp = connect_impl(
                recs, None, None, None, None, None,
                _email_from.as_str(), None, None, false,
                server_id, true,
            )
            .await?;
            // The probe steps need a live SMTP session (SmtpSession::mail /
            // rcpt / data -- see smtp.rs) and the error-to-UserError mapping
            // of the Python body is applied at that integration point.
            let _ = smtp;
            todo!(
                "TODO(port): ir_mail_server.py:295 probes MAIL FROM/RCPT TO/DATA on a live SMTP session \
                 (smtplib.SMTP mail/rcpt/putcmd/getreply and the ssl/socket error mapping); \
                 dependency lettre 0.11 ([workspace.dependencies]) to add to crates/addons/base/Cargo.toml"
            );
        }
        Ok(Ret::Value(v!({
            "type": "ir.actions.client",
            "tag": "display_notification",
            "params": v!({
                "message": "Connection Test Successful!",
                "type": "success",
                "sticky": false,
                "next": v!({"type": "ir.actions.act_window_close"}),  // force a form reload
            }),
        })))
    }
}

method! {
    /// `@classmethod def _disable_send(cls)`: whether to disable sending e-mails.
    ///
    /// No e-mails during testing or when registry is initializing.
    /// Python: `return modules.module.current_test or not cls.pool.ready`.
    async fn _disable_send(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        Ok(Ret::Value(Value::from(disable_send(recs))))
    }
}

/// The body of `_disable_send` (`modules.module.current_test or not pool.ready`).
///
/// DEVIATION: `modules.module.current_test` -- the test-harness global of
/// `odoo/modules/module.py` -- has no port yet (unit modules-loading), so the
/// port can only reflect the registry readiness. See the status file; the
/// integrator replaces this with `odoo_modules::module::current_test() ||
/// !recs.env().registry().ready` once the global exists.
pub fn disable_send(recs: &Records) -> bool {
    !recs.env().registry().ready
}

// ----------------------------------------------------------
// The SMTP connection (`_connect__`)
// ----------------------------------------------------------

/// The body of `_connect__` (ir_mail_server.py:355): returns a new SMTP
/// session for the given server, `None` when sending is disabled (test mode).
///
/// When ``mail_server_id`` is passed it overrides the other parameters; a
/// ``certificate`` authentication or explicit certificate filenames raise the
/// `todo!` of the TLS client-certificate setup; the TCP/TLS opening itself
/// (smtplib.SMTP / SMTP_SSL, set_debuglevel, starttls, ehlo) is deferred to
/// the first use of the session -- see `SmtpSession::send_message`.
#[allow(clippy::too_many_arguments)]
async fn connect_impl(
    recs: &Records,
    host: Option<&str>,
    port: Option<i64>,
    user: Option<&str>,
    password: Option<&str>,
    encryption: Option<&str>,
    smtp_from: Option<&str>,
    ssl_certificate: Option<&str>,
    ssl_private_key: Option<&str>,
    smtp_debug: bool,
    mail_server_id: Option<i64>,
    allow_archived: bool,
) -> OdooResult<Option<SmtpSession>> {
    // Do not actually connect while running in test mode
    if disable_send(recs) {
        return Ok(None);
    }

    let mut mail_server: Option<Records> = None;
    let mut smtp_from: Option<String> = smtp_from.map(String::from);
    if let Some(mail_server_id) = mail_server_id {
        let mail_server_browsed = recs.sudo(true).browse(mail_server_id);
        check_forced_mail_server_impl(&mail_server_browsed, allow_archived).await?;
        mail_server = Some(mail_server_browsed);
    } else if host.is_none() {
        // Python: `mail_server, smtp_from = self.sudo()._find_mail_server(smtp_from)`
        let (server, from) = find_mail_server_impl(recs, smtp_from.as_deref(), None).await?;
        mail_server = Some(server);
        smtp_from = from;
    }

    let mut session = SmtpSession { smtp_from, ..Default::default() };
    let from_filter: Option<String>;

    let has_server = mail_server.as_ref().is_some_and(|server| !server.is_empty());
    // Python: `if mail_server and mail_server.smtp_authentication != "cli":`
    let authentication = match mail_server.as_ref().filter(|_| has_server) {
        Some(server) => server.get("smtp_authentication").await?.as_str().unwrap_or_default().to_string(),
        None => String::new(),
    };
    let use_record = has_server && authentication != "cli";

    if use_record {
        let server = mail_server.as_ref().expect("use_record implies a server");
        session.smtp_server = truthy_str(&server.get("smtp_host").await?).unwrap_or_default();
        session.smtp_port = server.get("smtp_port").await?.to_i64().unwrap_or(25);
        if authentication == "certificate" {
            session.smtp_user = None;
            session.smtp_password = None;
        } else {
            session.smtp_user = truthy_str(&server.get("smtp_user").await?);
            session.smtp_password = truthy_str(&server.get("smtp_pass").await?);
        }
        session.smtp_encryption =
            truthy_str(&server.get("smtp_encryption").await?).unwrap_or_else(|| "none".to_string());
        session.smtp_debug = smtp_debug || server.get("smtp_debug").await?.is_truthy();
        from_filter = truthy_str(&server.get("from_filter").await?);

        if authentication == "certificate" {
            // Python builds a PyOpenSSLContext with the PEM certificate and
            // private key of the record (with hostname verification for the
            // strict variants).
            todo!(
                "TODO(port): ir_mail_server.py:409 builds a TLS client-certificate context \
                 (PyOpenSSLContext + load_pem_x509_certificate + load_pem_private_key); \
                 needs a TLS stack with client auth (lettre 0.11 + rustls) to add \
                 to crates/addons/base/Cargo.toml"
            );
        }
        // (the ssl_context of the strict variants -- ssl.create_default_context
        //  with or without hostname verification -- is resolved when the
        //  transport is opened, in smtp.rs)
    } else {
        // we were passed individual smtp parameters or nothing and there is
        // no default server
        let config_server = truthy_str(&config::config().get("smtp_server"));
        let config_port = config::config().get("smtp_port").to_i64();
        session.smtp_server = host.map(String::from).or_else(|| config_server.clone()).unwrap_or_default();
        session.smtp_port = match port {
            Some(port) => port,
            None => config_port.unwrap_or(25),
        };
        let is_cli_server = Some(&session.smtp_server) == config_server.as_ref()
            && Some(session.smtp_port) == config_port;
        // Python: `user if (user or not is_cli_server) else tools.config.get('smtp_user')`
        let use_explicit = |value: Option<&str>| value.is_some_and(|value| !value.is_empty()) || !is_cli_server;
        session.smtp_user = if use_explicit(user) {
            user.map(String::from)
        } else {
            truthy_str(&config::config().get("smtp_user"))
        };
        session.smtp_password = if use_explicit(password) {
            password.map(String::from)
        } else {
            truthy_str(&config::config().get("smtp_password"))
        };
        from_filter = if has_server {
            truthy_str(&mail_server.as_ref().expect("has_server").get("from_filter").await?)
        } else {
            // Python: self.env['ir.mail_server']._get_default_from_filter()
            let ret = recs
                .call("_get_default_from_filter", &[], &Object::new())
                .await?;
            from_filter_value(ret)?
        };

        let mut encryption = encryption.map(String::from);
        if encryption.is_none() && config::config().get("smtp_ssl").is_truthy() {
            // smtp_ssl => STARTTLS as of v7
            encryption = Some("starttls".to_string());
        }
        session.smtp_encryption = encryption.unwrap_or_default();

        let certificate = match ssl_certificate {
            Some(cert) if !cert.is_empty() => Some(cert.to_string()),
            _ if !is_cli_server => ssl_certificate.map(String::from),
            _ => truthy_str(&config::config().get("smtp_ssl_certificate_filename")),
        };
        let private_key = match ssl_private_key {
            Some(key) if !key.is_empty() => Some(key.to_string()),
            _ if !is_cli_server => ssl_private_key.map(String::from),
            _ => truthy_str(&config::config().get("smtp_ssl_private_key_filename")),
        };
        if certificate.is_some() && private_key.is_some() {
            todo!(
                "TODO(port): ir_mail_server.py:459 loads the SSL certificate chain \
                 (PyOpenSSLContext.load_cert_chain); needs a TLS stack with client auth \
                 (lettre 0.11 + rustls) to add to crates/addons/base/Cargo.toml"
            );
        }
        session.smtp_debug = smtp_debug;
    }

    if session.smtp_server.is_empty() {
        return Err(OdooError::user(
            "Missing SMTP Server\n\
             Please define at least one SMTP server, or provide the SMTP parameters explicitly.",
        ));
    }

    // Attempt authentication - will raise if AUTH service not supported.
    // Python: `local, at, domain = smtp_user.rpartition('@'); if at:
    // smtp_user = local + at + idna.encode(domain).decode('ascii')` -- which
    // is what formataddr(('', smtp_user), charset='ascii') produces.
    if let Some(smtp_user) = session.smtp_user.clone() {
        let smtp_user = formataddr(("", &smtp_user), "ascii")?;
        let smtp_password = session.smtp_password.clone().unwrap_or_default();
        session.login(&smtp_user, &smtp_password); // `mail_server._smtp_login__(connection, ...)`
    }

    // Store the "from_filter" of the mail server / odoo-bin argument to know if we
    // need to change the FROM headers or not when we will prepare the mail message
    session.from_filter = from_filter;
    session.mail_server_name = if has_server {
        match mail_server.as_ref() {
            Some(server) => server.get("display_name").await?.to_string(),
            None => String::new(),
        }
    } else {
        session.smtp_server.clone()
    };
    Ok(Some(session))
}

/// `from_filter` coming back from a dynamic `_get_default_from_filter` call.
fn from_filter_value(ret: Ret) -> OdooResult<Option<String>> {
    Ok(truthy_str(&ret_value(ret, "_get_default_from_filter")?))
}

method! {
    /// `_connect__(self, host=None, port=None, user=None, password=None, encryption=None,
    /// smtp_from=None, ssl_certificate=None, ssl_private_key=None, smtp_debug=False,
    /// mail_server_id=None, allow_archived=False)`: returns a new SMTP connection to the
    /// given SMTP server.
    ///
    /// When running in test mode, this method does nothing and returns `None`.
    ///
    /// The live connection object (a `smtplib.SMTP` in Python) cannot cross
    /// the `Value` boundary -- internal callers use [`connect_impl`], and the
    /// registered method returns `None`. See the status file.
    async fn _connect__(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let host: Option<String> = p.opt("host")?;
        let port: Option<i64> = p.opt("port")?;
        let user: Option<String> = p.opt("user")?;
        let password: Option<String> = p.opt("password")?;
        let encryption: Option<String> = p.opt("encryption")?;
        let smtp_from: Option<String> = p.opt("smtp_from")?;
        let ssl_certificate: Option<String> = p.opt("ssl_certificate")?;
        let ssl_private_key: Option<String> = p.opt("ssl_private_key")?;
        let smtp_debug: bool = p.get("smtp_debug", false)?;
        let mail_server_id: Option<i64> = p.opt::<Value>("mail_server_id")?.and_then(|id| id.to_i64());
        let allow_archived: bool = p.get("allow_archived", false)?;
        p.done()?;
        let _session = connect_impl(
            recs,
            host.as_deref(),
            port,
            user.as_deref(),
            password.as_deref(),
            encryption.as_deref(),
            smtp_from.as_deref(),
            ssl_certificate.as_deref(),
            ssl_private_key.as_deref(),
            smtp_debug,
            mail_server_id,
            allow_archived,
        )
        .await?;
        Ok(Ret::Value(null)) // the connection object cannot cross the Value boundary
    }
}

method! {
    /// `_check_forced_mail_server(self, mail_server, allow_archived, smtp_from)`.
    ///
    /// The port receives the mail server by id (the calling convention cannot
    /// carry a recordset argument) and browses it in superuser mode, like the
    /// Python caller does.
    async fn _check_forced_mail_server(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mail_server_id: i64 = p.get("mail_server", 0)?;
        let allow_archived: bool = p.get("allow_archived", false)?;
        let _smtp_from: Option<String> = p.opt("smtp_from")?;
        p.done()?;
        let mail_server = recs.sudo(true).browse(mail_server_id);
        check_forced_mail_server_impl(&mail_server, allow_archived).await?;
        Ok(Ret::None)
    }
}

/// The body of `_check_forced_mail_server` (ir_mail_server.py:509). (The
/// Python signature also carries `smtp_from`, which the body ignores.)
async fn check_forced_mail_server_impl(mail_server: &Records, allow_archived: bool) -> OdooResult<()> {
    if !allow_archived && !mail_server.get("active").await?.is_truthy() {
        let display_name = mail_server.get("display_name").await?.to_string();
        return Err(OdooError::user(format!(
            "The server \"{display_name}\" cannot be used because it is archived."
        )));
    }
    Ok(())
}

method! {
    /// `_smtp_login__(self, connection, smtp_user, smtp_password)`: authenticate the SMTP
    /// connection.
    ///
    /// Can be overridden in other module for different authentication methods. Can be
    /// called on the model itself or on a singleton.
    async fn _smtp_login__(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = recs;
        let mut p = Params::new(args, kwargs);
        let smtp_user: String = p.get("smtp_user", String::new())?;
        let smtp_password: String = p.get("smtp_password", String::new())?;
        p.done()?;
        // Python: `connection.login(smtp_user, smtp_password)`. The `connection`
        // argument is a live smtplib session, which cannot cross the `Value`
        // boundary; `SmtpSession::login` is the Rust entry point and this
        // method is the override seam for the `mail` module (see the status
        // file).
        let _ = (&smtp_user, &smtp_password);
        todo!(
            "TODO(port): ir_mail_server.py:523 logs into a live SMTP session \
             (smtplib.SMTP.login); the connection object cannot cross the Value boundary; \
             dependency lettre 0.11 ([workspace.dependencies]) to add to crates/addons/base/Cargo.toml"
        );
    }
}

// ----------------------------------------------------------
// Message building and envelope preparation
// ----------------------------------------------------------

method! {
    /// `_build_email__(self, email_from, email_to, subject, body, email_cc=None, email_bcc=None,
    /// reply_to=False, attachments=None, message_id=None, references=None, object_id=False,
    /// subtype='plain', headers=None, body_alternative=None, subtype_alternative='plain')`:
    /// constructs an RFC2822 email.message.Message object based on the keyword arguments
    /// passed, and returns it.
    ///
    /// The message object cannot cross the `Value` boundary, so the
    /// registered method returns the message serialized (`Value::Binary`,
    /// the raw RFC 2822 bytes -- exactly what `send_email` puts on the wire).
    /// See [`build_email_impl`] and the status file.
    async fn _build_email__(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let email_from: Option<String> = p.opt("email_from")?;
        let email_to: Value = p.get("email_to", Value::Null)?;
        let subject: Option<String> = p.opt("subject")?;
        let body: Option<String> = p.opt("body")?;
        let email_cc: Value = p.get("email_cc", Value::Null)?;
        let email_bcc: Value = p.get("email_bcc", Value::Null)?;
        let reply_to: Value = p.get("reply_to", v!(false))?;
        let attachments: Option<Vec<Value>> = p.opt("attachments")?;
        let message_id: Option<String> = p.opt("message_id")?;
        let references: Option<String> = p.opt("references")?;
        let object_id: Value = p.get("object_id", v!(false))?;
        let subtype: String = p.get("subtype", "plain".to_string())?;
        let headers: Option<Object> = p.opt("headers")?;
        let body_alternative: Option<String> = p.opt("body_alternative")?;
        let subtype_alternative: String = p.get("subtype_alternative", "plain".to_string())?;
        p.done()?;
        let message = build_email_impl(
            recs,
            email_from.as_deref(),
            &email_to,
            subject.as_deref(),
            body.as_deref(),
            &email_cc,
            &email_bcc,
            truthy_str(&reply_to).as_deref(),
            attachments.as_deref(),
            message_id.as_deref(),
            references.as_deref(),
            truthy_str(&object_id).as_deref(),
            &subtype,
            headers.as_ref(),
            body_alternative.as_deref(),
            &subtype_alternative,
        )
        .await?;
        Ok(Ret::Value(Value::binary(message.as_bytes())))
    }
}

/// The body of `_build_email__` (ir_mail_server.py:525): constructs an RFC
/// 2822 message based on the arguments passed, and returns it.
///
/// :param email_from: sender email address
/// :param email_to: recipient addresses (a string or a list, joined with commas)
/// :param subject: email subject (no pre-encoding/quoting necessary)
/// :param body: email body, of the type ``subtype`` (plaintext by default);
///     if the html subtype is used, the message is automatically converted to
///     plaintext and wrapped in multipart/alternative, unless an explicit
///     ``body_alternative`` is passed
/// :param reply_to: optional value of the Reply-To header
/// :param object_id: optional tracking identifier ("res_id-model"), included
///     in the message-id for recognizing replies
/// :param subtype: optional mime subtype for the text body ('plain'/'html')
/// :param attachments: list of (filename, filecontents, mime) tuples
/// :param headers: optional map of headers to set (may override the others)
#[allow(clippy::too_many_arguments)]
async fn build_email_impl(
    recs: &Records,
    email_from: Option<&str>,
    email_to: &Value,
    subject: Option<&str>,
    body: Option<&str>,
    email_cc: &Value,
    email_bcc: &Value,
    reply_to: Option<&str>,
    attachments: Option<&[Value]>,
    message_id: Option<&str>,
    references: Option<&str>,
    object_id: Option<&str>,
    subtype: &str,
    headers: Option<&Object>,
    body_alternative: Option<&str>,
    subtype_alternative: &str,
) -> OdooResult<EmailMessage> {
    // Python: `email_from or self.env.context.get('domain_notifications_email')
    // or self._get_default_from_address()`
    let mut from = email_from.filter(|from| !from.is_empty()).map(String::from);
    if from.is_none() {
        from = context_str(recs, "domain_notifications_email");
    }
    if from.is_none() {
        let default_from = ret_value(
            recs.call("_get_default_from_address", &[], &Object::new()).await?,
            "_get_default_from_address",
        )?;
        from = truthy_str(&default_from);
    }
    let Some(email_from) = from else {
        // assert email_from, self.NO_FOUND_FROM
        return Err(OdooError::internal(IrMailServer::NO_FOUND_FROM));
    };

    let mut msg = EmailMessage::new();
    let message_id = match message_id.filter(|id| !id.is_empty()) {
        Some(message_id) => message_id.to_string(),
        None => match object_id.filter(|object_id| !object_id.is_empty()) {
            // tools.mail.generate_tracking_message_id(object_id)
            Some(object_id) => odoo_tools::mail::generate_tracking_message_id(object_id),
            None => make_msgid(),
        },
    };
    msg.set("Message-Id", message_id);
    if let Some(references) = references.filter(|references| !references.is_empty()) {
        msg.set("references", references);
    }
    msg.set("Subject", subject.unwrap_or_default());
    msg.set("From", &email_from);
    msg.del("Reply-To");
    msg.set("Reply-To", reply_to.filter(|reply| !reply.is_empty()).unwrap_or(&email_from));
    msg.set("To", join_address_value(email_to));
    if email_cc.is_truthy() {
        msg.set("Cc", join_address_value(email_cc));
    }
    if email_bcc.is_truthy() {
        msg.set("Bcc", join_address_value(email_bcc));
    }
    // Python: `msg['Date'] = datetime.datetime.utcnow()`
    msg.set("Date", rfc2822_now());
    for (key, value) in headers.unwrap_or(&Object::new()) {
        msg.set(key, join_address_value(value));
    }

    let email_body = body.unwrap_or_default();
    if subtype == "html" && body_alternative.is_none() {
        msg.set("MIME-Version", "1.0");
        msg.add_alternative(&odoo_tools::mail::html2plaintext(Some(email_body), None, true), "plain");
        msg.add_alternative(email_body, subtype);
    } else if let Some(body_alternative) = body_alternative.filter(|body| !body.is_empty()) {
        msg.set("MIME-Version", "1.0");
        msg.add_alternative(body_alternative, subtype_alternative);
        msg.add_alternative(email_body, subtype);
    } else {
        msg.set_content(email_body, subtype);
    }

    for attachment in attachments.unwrap_or(&[]) {
        // (fname, fcontent, mime)
        let fname = attachment.idx(0).and_then(Value::as_str).unwrap_or_default();
        let fcontent = attachment.idx(1).cloned().unwrap_or(null);
        let mime = attachment.idx(2).and_then(Value::as_str).unwrap_or_default();
        let (maintype, subtype_part) = match mime.split_once('/') {
            Some((maintype, subtype_part)) => (maintype, subtype_part),
            None => ("application", "octet-stream"),
        };
        // `isinstance(fcontent, BinaryValue): fcontent = fcontent.content` --
        // binary cache values carry their content the same way
        let Some(content) = odoo_orm::fields_binary::binary_content(&fcontent) else {
            return Err(OdooError::internal(format!(
                "attachment {fname:?}: expected binary content, got {}",
                fcontent.type_name()
            )));
        };
        if maintype == "message" && subtype_part == "rfc822" {
            msg.add_attachment_message(content, fname);
        } else {
            msg.add_attachment(content, maintype, subtype_part, fname);
        }
    }
    Ok(msg)
}

method! {
    /// `@api.model def _get_default_bounce_address(self)`: computes the default bounce
    /// address. It is used to set the envelop address if no envelop address is provided
    /// in the message.
    ///
    /// :return: defaults to the ``--email-from`` CLI/config parameter.
    async fn _get_default_bounce_address(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (recs, args, kwargs);
        // Python: return tools.config.get("email_from")
        Ok(Ret::Value(config::config().get("email_from")))
    }
}

method! {
    /// `@api.model def _get_default_from_address(self)`: computes the default from address.
    /// It is used for the "header from" address when no other has been received.
    ///
    /// :return: defaults to the ``--email-from`` CLI/config parameter.
    async fn _get_default_from_address(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (recs, args, kwargs);
        // Python: return tools.config.get("email_from")
        Ok(Ret::Value(config::config().get("email_from")))
    }
}

method! {
    /// `@api.model def _get_default_from_filter(self)`: computes the default from_filter.
    /// It is used when no specific ir.mail_server is used when sending emails, hence having
    /// no value for from_filter.
    ///
    /// :return: defaults to 'mail.default.from_filter', then ``--from-filter``
    ///   CLI/config parameter.
    async fn _get_default_from_filter(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        // Python: self.env['ir.config_parameter'].sudo().get_str('mail.default.from_filter')
        let parameters = recs.model("ir.config_parameter").sudo(true);
        let from_filter = ret_value(
            parameters.call("get_str", &[v!("mail.default.from_filter")], &Object::new()).await?,
            "ir.config_parameter.get_str",
        )?;
        if from_filter.is_truthy() {
            return Ok(Ret::Value(from_filter));
        }
        // Python: `or tools.config.get('from_filter')`
        Ok(Ret::Value(config::config().get("from_filter")))
    }
}

method! {
    /// `_prepare_email_message__(self, message, smtp_session)`: prepare the SMTP
    /// information (from, to, message) before sending.
    ///
    /// The port takes the message as raw RFC 2822 bytes (the calling
    /// convention cannot carry a message object) and returns
    /// ``[smtp_from, smtp_to_list, message_bytes]``. A pre-established
    /// ``smtp_session`` cannot cross the `Value` boundary: use
    /// [`prepare_email_message_impl`] (see the status file).
    async fn _prepare_email_message__(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message = parse_message_value(required_value(&mut p, "message")?)?;
        let smtp_session: Option<Value> = p.opt("smtp_session")?;
        p.done()?;
        if smtp_session.is_some() {
            todo!(
                "TODO(port): ir_mail_server.py:643 the pre-established SMTP session \
                 cannot cross the Value boundary (integration: use prepare_email_message_impl)"
            );
        }
        let (smtp_from, smtp_to_list, message) =
            prepare_email_message_impl(recs, message, None).await?;
        Ok(Ret::Value(v!([
            smtp_from,
            Value::from_vec(smtp_to_list),
            Value::binary(message.as_bytes()),
        ])))
    }
}

/// The body of `_prepare_email_message__` (ir_mail_server.py:643): prepare
/// the SMTP information (from, to, message) before sending.
///
/// :param message: the message to send; its Return-Path / From headers give
///     the smtp_from, its To / Cc / Bcc headers the smtp_to list
/// :param smtp_session: the opened SMTP session; its `from_filter` /
///     `smtp_from` attributes take part in the FROM computation
///
/// :return: ``(smtp_from, smtp_to_list, message)`` -- smtp_from is the email
///     used during the authentication to the mail server, smtp_to_list the
///     list of recipient emails.
async fn prepare_email_message_impl(
    recs: &Records,
    mut message: EmailMessage,
    smtp_session: Option<&SmtpSession>,
) -> OdooResult<(String, Vec<String>, EmailMessage)> {
    // Use the default bounce address **only if** no Return-Path was
    // provided by caller. Caller may be using Variable Envelope Return
    // Path (VERP) to detect no-longer valid email addresses.
    // context may force a value, e.g. mail.alias.domain usage
    let mut bounce_address = context_str(recs, "domain_bounce_address");
    if bounce_address.is_none() {
        bounce_address = opt_header(&message, "Return-Path");
    }
    if bounce_address.is_none() {
        let default_bounce = ret_value(
            recs.call("_get_default_bounce_address", &[], &Object::new()).await?,
            "_get_default_bounce_address",
        )?;
        bounce_address = truthy_str(&default_bounce);
    }
    if bounce_address.is_none() {
        bounce_address = opt_header(&message, "From");
    }

    // Python: `smtp_from = message['From'] or bounce_address`
    let smtp_from_initial = opt_header(&message, "From").or(bounce_address.clone());
    let Some(from) = smtp_from_initial.filter(|from| !from.is_empty()) else {
        // assert smtp_from, self.NO_FOUND_SMTP_FROM
        return Err(OdooError::internal(IrMailServer::NO_FOUND_SMTP_FROM));
    };
    let mut smtp_from = from;

    let smtp_to_list = prepare_smtp_to_list_impl(recs, &message, smtp_session)?;
    if smtp_to_list.is_empty() {
        // assert smtp_to_list, self.NO_VALID_RECIPIENT
        return Err(OdooError::internal(IrMailServer::NO_VALID_RECIPIENT));
    }

    // Try to not spoof the mail from headers; fetch session-based or contextualized
    // values for encapsulation computation
    let from_filter = smtp_session.and_then(|session| session.from_filter.clone());
    // Python: `getattr(smtp_session, 'smtp_from', False) or smtp_from`
    if let Some(session_from) = smtp_session.and_then(|session| session.smtp_from.clone()).filter(|from| !from.is_empty()) {
        smtp_from = session_from;
    }
    let notifications_email = match context_str(recs, "domain_notifications_email") {
        Some(source) => email_normalize(&source, true),
        None => {
            let default_from = ret_value(
                recs.call("_get_default_from_address", &[], &Object::new()).await?,
                "_get_default_from_address",
            )?;
            email_normalize(default_from.as_str().unwrap_or(""), true)
        }
    };
    if let Some(notifications_email) = &notifications_email {
        if email_normalize(&smtp_from, true).as_deref() == Some(notifications_email.as_str())
            && email_normalize(message.get_or_empty("From"), true).as_deref() != Some(notifications_email.as_str())
        {
            if let Some(encapsulated) = odoo_tools::mail::encapsulate_email(message.get_or_empty("From"), notifications_email) {
                smtp_from = encapsulated;
            }
        }
    }

    // alter message
    alter_message_impl(recs, &mut message, &smtp_from, &smtp_to_list)?;

    // Check if it's still possible to put the bounce address as smtp_from
    if match_from_filter_values(bounce_address.as_deref(), from_filter.as_deref()) {
        // Mail headers FROM will be spoofed to be able to receive bounce notifications
        // Because the mail server support the domain of the bounce address
        smtp_from = bounce_address.clone().unwrap_or_default();
    }

    // The email's "Envelope From" (Return-Path) must only contain ASCII characters.
    let smtp_from_rfc2822 = extract_rfc2822_addresses(Some(&smtp_from));
    if smtp_from_rfc2822.is_empty() {
        // Python raises AssertionError(self.NO_VALID_FROM, "Malformed ...")
        return Err(OdooError::internal(format!(
            "{}: Malformed 'Return-Path' or 'From' address: {smtp_from} - \
             It should contain one valid plain ASCII email",
            IrMailServer::NO_VALID_FROM,
        )));
    }
    let smtp_from = smtp_from_rfc2822.last().cloned().unwrap_or_default();

    Ok((smtp_from, smtp_to_list, message))
}

/// `_match_from_filter` on `Option`s (the Python passes `False`/`None`
/// bounce addresses and session filters around).
fn match_from_filter_values(email_from: Option<&str>, from_filter: Option<&str>) -> bool {
    match from_filter.filter(|filter| !filter.is_empty()) {
        None => true, // falsy filter: always match
        Some(from_filter) => {
            let normalized_mail_from = email_from
                .filter(|from| !from.is_empty())
                .and_then(|from| email_normalize(from, true));
            let normalized_domain = normalized_mail_from.as_deref().and_then(email_domain_extract);
            for email_filter in parse_from_filter_parts(&from_filter) {
                if email_filter.contains('@')
                    && email_normalize(&email_filter, true) == normalized_mail_from
                {
                    return true;
                }
                if !email_filter.contains('@')
                    && email_domain_normalize(&email_filter) == normalized_domain
                {
                    return true;
                }
            }
            false
        }
    }
}

method! {
    /// `@api.model def _alter_message__(self, message, smtp_from, smtp_to_list)`.
    ///
    /// The port takes and returns the message as raw RFC 2822 bytes (the
    /// calling convention cannot carry a message object).
    async fn _alter_message__(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = recs;
        let mut p = Params::new(args, kwargs);
        let mut message = parse_message_value(required_value(&mut p, "message")?)?;
        let smtp_from: String = p.get("smtp_from", String::new())?;
        let smtp_to_list: Vec<String> = match p.opt::<Value>("smtp_to_list")? {
            Some(value) => value
                .as_slice()
                .map(|items| items.iter().filter_map(|item| item.as_str().map(String::from)).collect())
                .unwrap_or_default(),
            None => Vec::new(),
        };
        p.done()?;
        alter_message_impl(recs, &mut message, &smtp_from, &smtp_to_list)?;
        Ok(Ret::Value(Value::binary(message.as_bytes())))
    }
}

/// The body of `_alter_message__` (ir_mail_server.py:699).
fn alter_message_impl(
    _recs: &Records,
    message: &mut EmailMessage,
    smtp_from: &str,
    _smtp_to_list: &[String],
) -> OdooResult<()> {
    // `To:` header forged, e.g. for posting on discuss.channels, to avoid confusion
    if let Some(x_forge_to) = opt_header(message, "X-Forge-To") {
        message.replace_header("To", x_forge_to)?;
    }
    // `To:` header extended, e.g. for adding "virtual" recipients, aka fake recipients
    // that do not impact SMTP To
    else if let Some(x_msg_add_to) = opt_header(message, "X-Msg-To-Add") {
        let to = opt_header(message, "To").unwrap_or_default();
        let to_normalized = odoo_tools::mail::email_normalize_all(&to);
        let new_to = merge_added_recipients(&to, &x_msg_add_to, &to_normalized);
        message.replace_header("To", new_to)?;
    }
    // `Cc:` header extended similarly
    if let Some(x_msg_add_cc) = opt_header(message, "X-Msg-Cc-Add") {
        let cc = opt_header(message, "Cc").unwrap_or_default();
        let mut exclude_cc = odoo_tools::mail::email_normalize_all(&cc);
        exclude_cc.extend(odoo_tools::mail::email_normalize_all(message.get_or_empty("To")));
        let new_cc = merge_added_recipients(&cc, &x_msg_add_cc, &exclude_cc);
        // Python: try replace_header('Cc'), except KeyError: add_header('Cc')
        if message.replace_header("Cc", &new_cc).is_err() {
            message.add_header("Cc", new_cc);
        }
    }

    if message.get_or_empty("From") != smtp_from {
        message.replace_header("From", smtp_from)?;
    }

    // cleanup unwanted headers
    message.del("Bcc"); // see odoo/odoo@2445f9e3c22db810d61996afde883e4ca608f15b
    message.del("X-Forge-To");
    message.del("X-Msg-Cc-Add");
    message.del("X-Msg-To-Add");
    message.del("X-Msg-To-Consolidate");
    Ok(())
}

/// The shared shape of the `X-Msg-To-Add` / `X-Msg-Cc-Add` handling: keep the
/// existing value and append the newly formatted addresses, dropping the ones
/// already present (normalized comparison).
fn merge_added_recipients(base: &str, added: &str, excluded_normalized: &[String]) -> String {
    let mut parts: Vec<String> = Vec::new();
    if !base.is_empty() {
        parts.push(base.to_string());
    }
    for address in odoo_tools::mail::email_split_and_format(added) {
        // Python: `email_normalize(address, strict=False) not in to_normalized`
        // (a non-normalizable address is never excluded)
        if !email_normalize(&address, false)
            .map(|normalized| excluded_normalized.contains(&normalized))
            .unwrap_or(false)
        {
            parts.push(address);
        }
    }
    parts.join(", ")
}

method! {
    /// `@api.model def _prepare_smtp_to_list(self, message, smtp_session)`: prepare the SMTP
    /// To address list, based on To / Cc / Bcc.
    ///
    /// Optional 'send_validated_to' context key filter restricts addresses to
    /// be part of that list.
    ///
    /// Optional 'send_smtp_skip_to' context key holds a recipients block list
    async fn _prepare_smtp_to_list(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message = parse_message_value(required_value(&mut p, "message")?)?;
        // The Python body never reads `smtp_session` (only its signature
        // carries it), so any value is accepted and ignored.
        let _smtp_session: Option<Value> = p.opt("smtp_session")?;
        p.done()?;
        let list = prepare_smtp_to_list_impl(recs, &message, None)?;
        Ok(Ret::Value(Value::from_vec(list)))
    }
}

/// The body of `_prepare_smtp_to_list` (ir_mail_server.py:739): prepare the
/// SMTP To address list, based on To / Cc / Bcc.
///
/// Optional 'send_validated_to' context key restricts the addresses to be
/// part of that list; optional 'send_smtp_skip_to' context key holds a
/// recipients block list. (The Python body never reads `smtp_session`.)
fn prepare_smtp_to_list_impl(
    recs: &Records,
    message: &EmailMessage,
    _smtp_session: Option<&SmtpSession>,
) -> OdooResult<Vec<String>> {
    let email_to = message.get_or_empty("To");
    let email_cc = message.get_or_empty("Cc");
    let email_bcc = message.get_or_empty("Bcc");

    // Support optional pre-validated To list, used notably when formatted
    // emails may create fake emails using extract_rfc2822_addresses, e.g.
    // '"Bike@Home" <email@domain.com>' which can be considered as containing
    // 2 emails by extract_rfc2822_addresses
    let validated_to = context_list(recs, "send_validated_to");

    // Support optional skip To list
    let skip_to_lst = context_list(recs, "send_smtp_skip_to");

    // All recipient addresses must only contain ASCII characters
    let mut out = Vec::new();
    for base in [email_to, email_cc, email_bcc] {
        // be sure a given address does not return duplicates (but duplicates
        // in final smtp to list is still ok)
        for address in odoo_tools::misc::unique(extract_rfc2822_addresses(Some(base))) {
            let keep = !address.is_empty()
                && (validated_to.is_empty() || validated_to.iter().any(|v| v == &address))
                && !email_normalize(&address, false)
                    .map(|normalized| skip_to_lst.contains(&normalized))
                    .unwrap_or(false);
            if keep {
                out.push(address);
            }
        }
    }
    Ok(out)
}

// ----------------------------------------------------------
// Sending
// ----------------------------------------------------------

method! {
    /// `@api.model def send_email(self, message, mail_server_id=None, smtp_server=None,
    /// smtp_port=None, smtp_user=None, smtp_password=None, smtp_encryption=None,
    /// smtp_ssl_certificate=None, smtp_ssl_private_key=None, smtp_debug=False,
    /// smtp_session=None)`: sends an email directly (no queuing).
    ///
    /// No retries are done, the caller should handle MailDeliveryException in order to ensure
    /// that the mail is never lost.
    ///
    /// The port takes the message as raw RFC 2822 bytes (see
    /// [`_build_email__`]); a pre-established ``smtp_session`` cannot cross
    /// the `Value` boundary -- use [`send_email_impl`].
    async fn send_email(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message = parse_message_value(required_value(&mut p, "message")?)?;
        let mail_server_id: Option<i64> = p.opt::<Value>("mail_server_id")?.and_then(|id| id.to_i64());
        let smtp_server: Option<String> = p.opt("smtp_server")?;
        let smtp_port: Option<i64> = p.opt("smtp_port")?;
        let smtp_user: Option<String> = p.opt("smtp_user")?;
        let smtp_password: Option<String> = p.opt("smtp_password")?;
        let smtp_encryption: Option<String> = p.opt("smtp_encryption")?;
        let smtp_ssl_certificate: Option<String> = p.opt("smtp_ssl_certificate")?;
        let smtp_ssl_private_key: Option<String> = p.opt("smtp_ssl_private_key")?;
        let smtp_debug: bool = p.get("smtp_debug", false)?;
        let smtp_session: Option<Value> = p.opt("smtp_session")?;
        p.done()?;
        if smtp_session.is_some() {
            todo!(
                "TODO(port): ir_mail_server.py:777 the pre-established SMTP session \
                 cannot cross the Value boundary (integration: use send_email_impl)"
            );
        }
        let message_id = send_email_impl(
            recs,
            message,
            mail_server_id,
            smtp_server.as_deref(),
            smtp_port,
            smtp_user.as_deref(),
            smtp_password.as_deref(),
            smtp_encryption.as_deref(),
            smtp_ssl_certificate.as_deref(),
            smtp_ssl_private_key.as_deref(),
            smtp_debug,
            None,
        )
        .await?;
        Ok(Ret::Value(message_id))
    }
}

/// The body of `send_email` (ir_mail_server.py:774): sends an email directly
/// (no queuing). No retries are done; failures become
/// [`mail_delivery_exception`] and the root cause is logged.
///
/// :param message: the message to send. The envelope sender is extracted from
///     the ``Return-Path`` (if present), or set to the default bounce
///     address; the envelope recipients come from the combined ``To``, ``CC``
///     and ``BCC`` headers.
/// :param smtp_session: optional pre-established SMTP session. When provided,
///     it overrides `mail_server_id` and all the ``smtp_*`` parameters; the
///     caller is in charge of disconnecting the session.
/// :return: the Message-Id of the message that was just sent.
#[allow(clippy::too_many_arguments)]
async fn send_email_impl(
    recs: &Records,
    message: EmailMessage,
    mail_server_id: Option<i64>,
    smtp_server: Option<&str>,
    smtp_port: Option<i64>,
    smtp_user: Option<&str>,
    smtp_password: Option<&str>,
    smtp_encryption: Option<&str>,
    smtp_ssl_certificate: Option<&str>,
    smtp_ssl_private_key: Option<&str>,
    smtp_debug: bool,
    smtp_session: Option<&SmtpSession>,
) -> OdooResult<Value> {
    let mut owned_session: Option<SmtpSession> = None;
    let smtp: Option<&SmtpSession> = match smtp_session {
        Some(session) => Some(session),
        None => {
            owned_session = connect_impl(
                recs,
                smtp_server,
                smtp_port,
                smtp_user,
                smtp_password,
                smtp_encryption,
                message.get("From"),
                smtp_ssl_certificate,
                smtp_ssl_private_key,
                smtp_debug,
                mail_server_id,
                false,
            )
            .await?;
            owned_session.as_ref()
        }
    };

    let (smtp_from, smtp_to_list, message) = prepare_email_message_impl(recs, message, smtp).await?;

    // Do not actually send emails in testing mode!
    if disable_send(recs) {
        _test_logger().debug("skip sending email in test mode");
        return Ok(message.get("Message-Id").map(Value::from).unwrap_or(null));
    }

    let message_id = message.get("Message-Id").unwrap_or_default().to_string();
    let Some(session) = smtp else {
        // unreachable in practice: `connect_impl` only returns None when
        // sending is disabled (handled just above), like Python's
        // `None.send_message` would crash
        return Ok(Value::from(message_id));
    };

    // `smtp.send_message(message, smtp_from, smtp_to_list)`; Python wraps
    // every failure (but SMTPServerDisconnected, re-raised as is) into
    // MailDeliveryException -- see [`mail_delivery_exception`].
    let server_name = if session.mail_server_name.is_empty() {
        smtp_server.unwrap_or_default().to_string()
    } else {
        session.mail_server_name.clone()
    };
    if let Err(error) = session.send_message(&message.as_bytes(), &smtp_from, &smtp_to_list).await {
        let msg = format!(
            "Mail delivery failed via SMTP server '{}'.\nSMTP error: {error}",
            server_name,
        );
        _logger().info(&msg);
        return Err(mail_delivery_exception("Mail Delivery Failed", &msg));
    }

    // do not quit() a pre-established smtp_session
    if owned_session.is_some() {
        session.quit().await?;
    }
    Ok(Value::from(message_id))
}

// ----------------------------------------------------------
// Mail server selection
// ----------------------------------------------------------

method! {
    /// `_find_mail_server_allowed_domain(self)`: overridable domain getter for all mail
    /// servers that may be used as default.
    ///
    /// Python returns `fields.Domain.TRUE`; the port passes domains as `Value`s,
    /// so the constant true domain travels as `Value::Bool(true)`.
    async fn _find_mail_server_allowed_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (recs, args, kwargs);
        Ok(Ret::Value(v!(true)))
    }
}

method! {
    /// `_find_mail_server(self, email_from, mail_servers=None)`: find the appropriate mail
    /// server for the given email address.
    ///
    /// :rtype: tuple[IrMail_Server | None, str]
    /// :returns: A two-elements tuple: ``(Record<ir.mail_server>, email_from)``
    ///
    ///   1. Mail server to use to send the email (``None`` if we use the odoo-bin arguments)
    ///   2. Email FROM to use to send the email (in some case, it might be impossible
    ///      to use the given email address directly if no mail server is configured for)
    ///
    /// The port returns ``[mail_server_ids | [], email_from | null]``: a method
    /// that must return both a recordset and other data travels the recordset
    /// as its ids (docs/ORM_DESIGN.md §14). ``mail_servers`` is likewise given
    /// as a list of ids.
    async fn _find_mail_server(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let email_from: Option<String> = p.opt("email_from")?;
        let mail_server_ids: Option<Vec<i64>> = p.opt("mail_servers")?;
        p.done()?;

        let (mail_server, email_from) =
            find_mail_server_impl(recs, email_from.as_deref(), mail_server_ids).await?;
        let ids = mail_server.int_ids()?;
        Ok(Ret::Value(Value::Array(vec![
            Value::Array(ids.into_iter().map(Value::Int).collect()),
            email_from.map(Value::from).unwrap_or(null),
        ])))
    }
}

/// The body of [`_find_mail_server`], with the Python tuple
/// `(recordset | empty, email_from)` -- Python's ``None`` (use the odoo-bin
/// arguments) travels as an empty recordset.
async fn find_mail_server_impl(
    recs: &Records,
    email_from: Option<&str>,
    mail_server_ids: Option<Vec<i64>>,
) -> OdooResult<(Records, Option<String>)> {
    // Python keeps falsy `email_from` values (Odoobot has no email address).
    let email_from = email_from.filter(|email| !email.is_empty());
    let email_from_normalized = email_from.and_then(|email| email_normalize(email, true));
    let email_from_domain =
        email_from_normalized.as_deref().and_then(|email| email_domain_extract(email));
    let notifications_email = match recs.env().context().get("domain_notifications_email") {
        Some(value) if value.is_truthy() => value.as_str().map(String::from),
        _ => {
            let default_from = ret_value(
                recs.call("_get_default_from_address", &[], &Object::new()).await?,
                "_get_default_from_address",
            )?;
            default_from.as_str().and_then(|email| email_normalize(email, true))
        }
    };
    let notifications_domain =
        notifications_email.as_deref().and_then(|email| email_domain_extract(email));

    let empty = || recs.browse(());
    let mail_servers = match mail_server_ids {
        Some(ids) => recs.sudo(true).browse(ids),
        None => {
            // Python: self.sudo().search(self._find_mail_server_allowed_domain(), order='sequence')
            let allowed_domain = ret_value(
                recs.call("_find_mail_server_allowed_domain", &[], &Object::new()).await?,
                "_find_mail_server_allowed_domain",
            )?;
            recs.sudo(true).search(&allowed_domain, 0, None, Some("sequence")).await?
        }
    };
    // 0. Archived mail server should never be used
    let mail_servers = mail_servers.filtered_field("active").await?;

    // 1. Try to find a mail server for the right mail from
    // Skip if passed email_from is False (example Odoobot has no email address)
    if email_from_normalized.is_some() {
        if let Some(mail_server) =
            first_match(&mail_servers, email_from_normalized.as_deref(), normalize_email_strict).await?
        {
            return Ok((mail_server, email_from.map(String::from)));
        }

        if let Some(mail_server) =
            first_match(&mail_servers, email_from_domain.as_deref(), normalize_domain).await?
        {
            return Ok((mail_server, email_from.map(String::from)));
        }
    }

    // Python: mail_servers = self._filter_mail_servers_fallback(mail_servers)
    let server_ids = mail_servers.int_ids()?;
    let mail_servers = ret_records(
        recs
            .call(
                "_filter_mail_servers_fallback",
                &[Value::Array(server_ids.into_iter().map(Value::Int).collect())],
                &Object::new(),
            )
            .await?,
        "_filter_mail_servers_fallback",
    )?;

    // 2. Try to find a mail server for <notifications@domain.com>
    if notifications_email.is_some() {
        if let Some(mail_server) = first_match(
            &mail_servers,
            notifications_email.as_deref(),
            normalize_email_strict,
        )
        .await?
        {
            return Ok((mail_server, notifications_email.clone()));
        }

        if let Some(mail_server) =
            first_match(&mail_servers, notifications_domain.as_deref(), normalize_domain).await?
        {
            return Ok((mail_server, notifications_email.clone()));
        }
    }

    // 3. Take the first mail server without "from_filter" because
    // nothing else has been found... Will spoof the FROM because
    // we have no other choices (will use the notification email if available
    // otherwise we will use the user email)
    let without_from_filter = mail_servers
        .filtered(|m: &Records| {
            Box::pin(async move { Ok(!m.get("from_filter").await?.is_truthy()) })
        })
        .await?;
    if !without_from_filter.is_empty() {
        let mail_server = without_from_filter.iter().next().expect("non-empty recordset");
        return Ok((
            mail_server,
            notifications_email.clone().or_else(|| email_from.map(String::from)),
        ));
    }

    // 4. Return the first mail server even if it was configured for another domain
    if !mail_servers.is_empty() {
        _logger().warning(format!(
            "No mail server matches the from_filter, using {} as fallback",
            notifications_email.as_deref().or(email_from).unwrap_or("False"),
        ));
        let mail_server = mail_servers.iter().next().expect("non-empty recordset");
        return Ok((
            mail_server,
            notifications_email.clone().or_else(|| email_from.map(String::from)),
        ));
    }

    // 5. SMTP config in odoo-bin arguments
    let from_filter = ret_value(
        recs.call("_get_default_from_filter", &[], &Object::new()).await?,
        "_get_default_from_filter",
    )?;
    let email_from_value = email_from.map(Value::from).unwrap_or(null);
    let matches = ret_value(
        recs
            .call("_match_from_filter", &[email_from_value.clone(), from_filter.clone()], &Object::new())
            .await?,
        "_match_from_filter",
    )?;
    if matches.is_truthy() {
        return Ok((empty(), email_from.map(String::from)));
    }

    if notifications_email.is_some() {
        let matches = ret_value(
            recs
                .call(
                    "_match_from_filter",
                    &[Value::from(notifications_email.clone()), from_filter],
                    &Object::new(),
                )
                .await?,
            "_match_from_filter",
        )?;
        if matches.is_truthy() {
            return Ok((empty(), notifications_email.clone()));
        }
    }

    _logger().warning(format!(
        "The from filter of the CLI configuration does not match the notification email \
         or the user email, using {} as fallback",
        notifications_email.as_deref().or(email_from).unwrap_or("False"),
    ));
    Ok((empty(), notifications_email.or_else(|| email_from.map(String::from))))
}

method! {
    /// `@api.model def _filter_mail_servers_fallback(self, servers)`: filter the mail servers
    /// that can be used as fallback, or for default email from.
    ///
    /// The port receives the servers as a list of ids (the calling convention
    /// cannot carry a recordset argument) and returns the browsed recordset.
    async fn _filter_mail_servers_fallback(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let servers: Vec<i64> = p.get("servers", Vec::new())?;
        p.done()?;
        Ok(Ret::Records(recs.browse(servers)))
    }
}

method! {
    /// `@api.model def _match_from_filter(self, email_from, from_filter)`: return True is the
    /// given email address match the "from_filter" field.
    ///
    /// The from filter can be Falsy (always match),
    /// a domain name or an full email address.
    async fn _match_from_filter(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = recs;
        let mut p = Params::new(args, kwargs);
        let email_from: Option<String> = p.opt("email_from")?;
        let from_filter: Option<String> = p.opt("from_filter")?;
        p.done()?;
        Ok(Ret::Value(Value::from(match_from_filter_values(
            email_from.as_deref(),
            from_filter.as_deref(),
        ))))
    }
}

method! {
    /// `@api.model def _parse_from_filter(self, from_filter)`.
    async fn _parse_from_filter(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = recs;
        let mut p = Params::new(args, kwargs);
        let from_filter: Option<String> = p.opt("from_filter")?;
        p.done()?;
        Ok(Ret::Value(Value::Array(
            parse_from_filter_parts(from_filter.as_deref().unwrap_or(""))
                .into_iter()
                .map(Value::from)
                .collect(),
        )))
    }
}

/// The list comprehension of `_parse_from_filter`, as strings.
fn parse_from_filter_parts(from_filter: &str) -> Vec<String> {
    from_filter
        .split(',')
        .map(|part| part.trim())
        .filter(|part| !part.is_empty())
        .map(String::from)
        .collect()
}

method! {
    /// `@api.onchange('smtp_encryption') def _onchange_encryption(self)`.
    ///
    /// The Python warning branch (`'SMTP_SSL' not in smtplib.__all__`) is a
    /// check of the Python standard library module and has no equivalent in
    /// the port (see the status file, "Dropped").
    async fn _onchange_encryption(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        let result = Object::new();
        if recs.get("smtp_encryption").await?.as_str() == Some("ssl") {
            recs.set("smtp_port", 465).await?;
        } else {
            recs.set("smtp_port", 25).await?;
        }
        Ok(Ret::Value(Value::Object(result)))
    }
}

/// The classes of this unit file, for `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(IrMailServer)]
}

// ----------------------------------------------------------
// Tests -- the non-database cases of
// `odoo/addons/base/tests/test_ir_mail_server.py`, plus the pure-logic
// helpers (address extraction, from_filter matching, message building)
// ----------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    use odoo_orm::environments::Environment;
    use odoo_orm::model_class::{MethodChain, ModelClass};
    use odoo_orm::registry::Registry;

    /// The async entry points of the tests: the unit crate has no `tokio`
    /// dev-dependency (the Cargo.toml is integrator-owned), and the futures
    /// exercised here only touch the field cache of a detached environment --
    /// they complete without a real event loop, so a spin-polling `block_on`
    /// with a no-op waker drives them.
    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        use std::task::{Context, Poll, Wake, Waker};
        struct NoWake;
        impl Wake for NoWake {
            fn wake(self: Arc<Self>) {}
        }
        let waker = Waker::from(Arc::new(NoWake));
        let mut cx = Context::from_waker(&waker);
        let mut future = std::pin::pin!(future);
        loop {
            match future.as_mut().poll(&mut cx) {
                Poll::Ready(output) => return output,
                // never expected for the cache-only futures below
                Poll::Pending => std::thread::yield_now(),
            }
        }
    }

    /// The message-building tests read the global config (bounce / from
    /// defaults), so they serialize on this lock.
    static CONFIG_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn config_guard() -> std::sync::MutexGuard<'static, ()> {
        CONFIG_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// A registry with the composed `ir.mail_server` class of this unit, on a
    /// detached environment (no database involved: the tests either call
    /// `@api.model` methods that do not touch the database, or new records
    /// whose fields live in the cache). The registry is not `ready`, so
    /// sending is disabled exactly like in the Python test mode.
    fn test_env() -> Environment {
        let mut registry = Registry::init("unit_base_ir_mail_server", Vec::new());
        let def = IrMailServer;
        let mut class = ModelClass::new("ir.mail_server", def.meta());
        for field in def.fields() {
            class.fields.insert(field.name.clone(), field);
        }
        let mut order: Vec<&'static str> = Vec::new();
        let mut grouped: std::collections::HashMap<&'static str, Vec<Method>> =
            std::collections::HashMap::new();
        for method in def.methods() {
            let chain = grouped
                .entry(method.name)
                .or_insert_with(|| {
                    order.push(method.name);
                    Vec::new()
                });
            chain.push(method);
        }
        for name in order {
            let methods = grouped.remove(name).expect("grouped methods");
            class.methods.insert(name.to_string(), Arc::new(MethodChain::from_methods(methods)));
        }
        registry.set_model("ir.mail_server", Arc::new(class));
        Environment::detached(Arc::new(registry))
    }

    /// A new `ir.mail_server` record whose fields live in the cache.
    async fn new_server(env: &Environment, values: Vals) -> Records {
        env.model("ir.mail_server")
            .new_record(values, None, None)
            .await
            .expect("new ir.mail_server record")
    }

    /// The `_FakeSMTP` session of the Python tests: a session object with a
    /// `from_filter` and no live connection (`_prepare_email_message__` and
    /// `send_email` in test mode only read its attributes).
    fn fake_session(from_filter: &str) -> SmtpSession {
        SmtpSession {
            from_filter: Some(from_filter.to_string()),
            ..Default::default()
        }
    }

    #[test]
    fn test_is_ascii() {
        assert!(is_ascii("admin@mail.example.com"));
        assert!(!is_ascii("admin@màil.example.com"));
        assert!(is_ascii(""));
    }

    #[test]
    fn test_extract_rfc2822_addresses() {
        // falsy sources give an empty list
        assert!(extract_rfc2822_addresses(None).is_empty());
        assert!(extract_rfc2822_addresses(Some("")).is_empty());
        assert!(extract_rfc2822_addresses(Some("no address here")).is_empty());
        // one address, with and without a display name
        assert_eq!(
            extract_rfc2822_addresses(Some("raoul@grosbedon.fr")),
            vec!["raoul@grosbedon.fr".to_string()],
        );
        assert_eq!(
            extract_rfc2822_addresses(Some("Raoul <raoul@grosbedon.fr> and John <john@test.com>")),
            vec!["raoul@grosbedon.fr".to_string(), "john@test.com".to_string()],
        );
        // '"Bike@Home" <email@domain.com>' is seen as two candidates by the
        // pattern (see _prepare_smtp_to_list in the Python source)
        assert_eq!(
            extract_rfc2822_addresses(Some(r#""Bike@Home" <email@domain.com>"#)),
            vec!["Bike@Home".to_string(), "email@domain.com".to_string()],
        );
        // a domain that IDNA rejects makes the candidate dropped
        // (Python catches idna.IDNAError around formataddr). DEVIATION: the
        // port's IDNA encoding goes through the `url` crate
        // (odoo_tools::mail::formataddr), which accepts underscores in
        // host names where Python's `idna.encode` raises -- so this
        // candidate is kept (see the status file).
        assert_eq!(
            extract_rfc2822_addresses(Some("test@exa_mple.com")),
            vec!["test@exa_mple.com".to_string()],
        );
        // internationalized domains are IDNA-encoded
        // (test_mail_server_send_email_IDNA expectations)
        assert_eq!(
            extract_rfc2822_addresses(Some("test@ééééééé.com")),
            vec!["test@xn--9caaaaaaa.com".to_string()],
        );
    }

    #[test]
    fn test_parse_from_filter() {
        let env = test_env();
        let server = env.model("ir.mail_server");
        let server = &server;
        block_on(async {
            let parse = |from_filter: Value| {
                let server = server;
                async move {
                    ret_value(
                        server
                            .call("_parse_from_filter", &[from_filter], &Object::new())
                            .await
                            .expect("call"),
                        "_parse_from_filter",
                    )
                    .expect("value")
                }
            };
            assert_eq!(
                Vec::<String>::from_value(&parse(v!("a.com, b@cd.com,,  e.com ,")).await)
                    .expect("list"),
                vec!["a.com".to_string(), "b@cd.com".to_string(), "e.com".to_string()],
            );
            // a falsy filter parses to an empty list
            assert_eq!(
                Vec::<String>::from_value(&parse(null).await).expect("list"),
                Vec::<String>::new(),
            );
        });
    }

    // Port of `TestIrMailServer.test_mail_server_match_from_filter`: test the
    // from_filter field on the "ir.mail_server".
    #[test]
    fn test_mail_server_match_from_filter() {
        let env = test_env();
        let server = env.model("ir.mail_server");
        let server = &server;
        block_on(async {
            let matches = |email: &str, from_filter: Value| {
                let email = Value::from(email);
                let server = server;
                async move {
                    ret_value(
                        server
                            .call("_match_from_filter", &[email, from_filter], &Object::new())
                            .await
                            .expect("call"),
                        "_match_from_filter",
                    )
                    .expect("value")
                    .is_truthy()
                }
            };

            // Should match
            for (email, from_filter) in [
                ("admin@mail.example.com", Some("mail.example.com")),
                ("admin@mail.example.com", Some("mail.EXAMPLE.com")),
                ("admin@mail.example.com", Some("admin@mail.example.com")),
                ("admin@mail.example.com", None),
                (
                    "\"fake@test.mycompany.com\" <admin@mail.example.com>",
                    Some("mail.example.com"),
                ),
                (
                    "\"fake@test.mycompany.com\" <ADMIN@mail.example.com>",
                    Some("mail.example.com"),
                ),
                (
                    "\"fake@test.mycompany.com\" <ADMIN@mail.example.com>",
                    Some("test.mycompany.com, mail.example.com, test2.com"),
                ),
            ] {
                let from_filter = from_filter.map(Value::from).unwrap_or(null);
                assert!(
                    matches(email, from_filter.clone()).await,
                    "should match: {email:?} / {from_filter:?}",
                );
            }

            // Should not match
            for (email, from_filter) in [
                ("admin@mail.example.com", Some("test@mail.example.com")),
                ("admin@mail.example.com", Some("test.mycompany.com")),
                ("admin@mail.example.com", Some("mail.éxample.com")),
                ("admin@mmail.example.com", Some("mail.example.com")),
                ("admin@mail.example.com", Some("mmail.example.com")),
                (
                    "\"admin@mail.example.com\" <fake@test.mycompany.com>",
                    Some("mail.example.com"),
                ),
                (
                    "\"fake@test.mycompany.com\" <ADMIN@mail.example.com>",
                    Some("test.mycompany.com, wrong.mail.example.com, test3.com"),
                ),
            ] {
                let from_filter = from_filter.map(Value::from).unwrap_or(null);
                assert!(
                    !matches(email, from_filter.clone()).await,
                    "should not match: {email:?} / {from_filter:?}",
                );
            }
        });
    }

    // Port of `EmailConfigCase.test_assert_base_values`: without configuration,
    // the default bounce/from addresses are falsy.
    #[test]
    fn test_assert_base_values() {
        let _guard = config_guard();
        let env = test_env();
        let server = env.model("ir.mail_server");
        block_on(async {
            let bounce = ret_value(
                server.call("_get_default_bounce_address", &[], &Object::new()).await.expect("call"),
                "_get_default_bounce_address",
            )
            .expect("value");
            assert!(!bounce.is_truthy());
            let from = ret_value(
                server.call("_get_default_from_address", &[], &Object::new()).await.expect("call"),
                "_get_default_from_address",
            )
            .expect("value");
            assert!(!from.is_truthy());
        });
    }

    #[test]
    fn test_get_test_email_to() {
        let env = test_env();
        let server = env.model("ir.mail_server");
        block_on(async {
            let to = ret_value(
                server.call("_get_test_email_to", &[], &Object::new()).await.expect("call"),
                "_get_test_email_to",
            )
            .expect("value");
            assert_eq!(to.as_str(), Some("noreply@odoo.com"));
        });
    }

    // `_compute_smtp_authentication_info` on cached (new) records.
    // The ORM shim's `field_set` still needs `Registry::field_computed`
    // (unit orm-registry) to store a computed field, so the test cannot run
    // until the registry composition is integrated.
    #[test]
    #[ignore = "needs Registry::field_computed (unit orm-registry)"]
    fn test_compute_smtp_authentication_info() {
        let env = test_env();
        block_on(async {
            for (authentication, expected) in [
                (
                    "login",
                    "Connect to your server through your usual username and password. \n\
                     This is the most basic SMTP authentication process and \
                     may not be accepted by all providers. \n",
                ),
                (
                    "certificate",
                    "Authenticate by using SSL certificates, belonging to your domain name. \n\
                     SSL certificates allow you to authenticate your mail server for the entire domain name.",
                ),
                (
                    "cli",
                    "Use the SMTP configuration set in the \"Command Line Interface\" arguments.",
                ),
                // anything else computes to False (null)
                ("something_else", ""),
            ] {
                let record = new_server(&env, vals! {"smtp_authentication": authentication}).await;
                record
                    .call("_compute_smtp_authentication_info", &[], &Object::new())
                    .await
                    .expect("call");
                let info = record.get("smtp_authentication_info").await.expect("info");
                assert_eq!(info.as_str(), if expected.is_empty() { None } else { Some(expected) });
            }
        });
    }

    // `_onchange_encryption` on cached (new) records.
    // Same ORM-shim limitation as `test_compute_smtp_authentication_info`:
    // writing a field goes through `Registry::field_computed`
    // (unit orm-registry).
    #[test]
    #[ignore = "needs Registry::field_computed (unit orm-registry)"]
    fn test_onchange_encryption() {
        let env = test_env();
        block_on(async {
            // ssl -> port 465
            let record = new_server(&env, vals! {"smtp_encryption": "ssl", "smtp_port": 587}).await;
            record.call("_onchange_encryption", &[], &Object::new()).await.expect("call");
            assert_eq!(record.get("smtp_port").await.expect("port").to_i64(), Some(465));

            // any other encryption -> port 25
            let record =
                new_server(&env, vals! {"smtp_encryption": "starttls", "smtp_port": 465}).await;
            record.call("_onchange_encryption", &[], &Object::new()).await.expect("call");
            assert_eq!(record.get("smtp_port").await.expect("port").to_i64(), Some(25));
        });
    }

    // Port of `TestIrMailServer.test_mail_server_get_test_email_from`: test the
    // email used to test the mail server connection, checking from_filter
    // parsing and the default fallback value. Requires created records and the
    // user's email, hence PostgreSQL.
    #[test]
    #[ignore = "needs PostgreSQL"]
    fn test_mail_server_get_test_email_from() {
        let env = test_env();
        let server_model = env.model("ir.mail_server");
        block_on(async {
            let test_server = server_model
                .create(vec![vals! {
                    "from_filter": "example_2.com, example_3.com",
                    "name": "Test Server",
                    "smtp_host": "smtp_host",
                    "smtp_encryption": "none",
                }])
                .await
                .expect("create");
            let user_email = env
                .user()
                .get("email")
                .await
                .expect("user email")
                .as_str()
                .unwrap_or_default()
                .to_string();
            for (from_filter, expected_test_email) in [
                ("example_2.com, example_3.com", "noreply@example_2.com".to_string()),
                (
                    "dummy.com, full_email@example_2.com, dummy2.com",
                    "full_email@example_2.com".to_string(),
                ),
                // fallback on user's email
                (" ", user_email.clone()),
                (",", user_email.clone()),
                ("", user_email.clone()), // Python passes False
            ] {
                test_server
                    .write(vals! {"from_filter": from_filter})
                    .await
                    .expect("write");
                let email = ret_value(
                    test_server
                        .call("_get_test_email_from", &[], &Object::new())
                        .await
                        .expect("call"),
                    "_get_test_email_from",
                )
                .expect("value");
                assert_eq!(email.as_str(), Some(expected_test_email.as_str()));
            }
        });
    }

    // ----------------------------------------------------------
    // _build_email__ -- the pure message-building logic
    // ----------------------------------------------------------

    // Port of `EmailConfigCase.test_default_email_from`: Email from setting
    // is respected and comes from configuration.
    #[test]
    fn test_default_email_from() {
        let _guard = config_guard();
        let env = test_env();
        let recs = env.model("ir.mail_server");
        block_on(async {
            config::update_config(|config| {
                let _ = config.set("email_from", "settings@example.com");
            });
            let message = build_email_impl(
                &recs, None, &v!("recipient@example.com"), Some("Subject"),
                Some("The body of an email"),
                &Value::Null, &Value::Null, None, None, None, None, None, "plain", None, None, "plain",
            )
            .await
            .expect("build");
            config::update_config(|config| {
                let _ = config.set("email_from", "");
            });
            assert_eq!(message.get("From"), Some("settings@example.com"));
        });
    }

    // Port of `TestIrMailServer.test_bpo_34424_35805`: ensure all email sent
    // are bpo-34424 and bpo-35805 free -- the identification headers are never
    // folded and the display names are RFC 2047 encoded.
    #[test]
    fn test_bpo_34424_35805() {
        let _guard = config_guard();
        let env = test_env();
        let recs = env.model("ir.mail_server");
        block_on(async {
            let mut msg = EmailMessage::new();
            msg.set("From", "\"Joé Doe\" <joe@example.com>");
            msg.set("To", "\"Joé Doe\" <joe@example.com>");
            // Message-Id & References fields longer than 77 chars (bpo-35805)
            msg.set(
                "Message-Id",
                "<929227342217024.1596730490.324691772460938-example-30661-some.reference@test-123.example.com>",
            );
            msg.set(
                "References",
                "<345227342212345.1596730777.324691772483620-example-30453-other.reference@test-123.example.com>",
            );

            let session = fake_session("example.com");
            let (smtp_from, smtp_to_list, msg) =
                prepare_email_message_impl(&recs, msg, Some(&session)).await.expect("prepare");
            assert_eq!(smtp_from, "joe@example.com");
            assert_eq!(smtp_to_list, vec!["joe@example.com".to_string()]);
            // the fake SMTP session of the Python test records message.as_string()
            assert_eq!(
                msg.as_string(),
                "From: =?utf-8?q?Jo=C3=A9?= Doe <joe@example.com>\r\n\
                 To: =?utf-8?q?Jo=C3=A9?= Doe <joe@example.com>\r\n\
                 Message-Id: <929227342217024.1596730490.324691772460938-example-30661-some.reference@test-123.example.com>\r\n\
                 References: <345227342212345.1596730777.324691772483620-example-30453-other.reference@test-123.example.com>\r\n\
                 \r\n"
            );
        });
    }

    // Port of `TestIrMailServer.test_content_alternative_correct_order`:
    // RFC-1521 7.2.3 -- the alternatives appear in an order of increasing
    // faithfulness to the original content, and the MIME-Version header
    // should be present in BOTH the envelope AND the parts.
    #[test]
    fn test_content_alternative_correct_order() {
        let _guard = config_guard();
        let env = test_env();
        let recs = env.model("ir.mail_server");
        block_on(async {
            let msg = build_email_impl(
                &recs, Some("test@example.com"), &v!("dest@example.com"), Some("subject"),
                Some("<p>Hello world</p>"),
                &Value::Null, &Value::Null, None, None, None, None, None, "html", None, None, "plain",
            )
            .await
            .expect("build");
            let wire = msg.as_string();
            assert!(
                wire.find("text/html").unwrap() > wire.find("text/plain").unwrap(),
                "The html part should be preferred (=appear after) to the text part",
            );
            // one multipart: the boundary appears in the Content-Type, twice
            // as a separator and once as a closing delimiter (+2 for the
            // header and the footer, as the Python comment puts it)
            assert_eq!(
                wire.matches("===============").count(),
                4,
                "There should be 2 parts: one text and one html",
            );
            assert_eq!(
                wire.matches("MIME-Version: 1.0").count(),
                3,
                "There should be 3 headers MIME-Version: one on the enveloppe, one on the html part, one on the text part",
            );
        });
    }

    // Port of `TestIrMailServer.test_content_mail_body`: the plain
    // alternative of an html message is the html2plaintext of the body.
    #[test]
    fn test_content_mail_body() {
        let _guard = config_guard();
        let env = test_env();
        let recs = env.model("ir.mail_server");
        block_on(async {
            let bodies = [
                "content".to_string(),
                "<p>content</p>".to_string(),
                "<head><meta content=\"text/html; charset=utf-8\" http-equiv=\"Content-Type\"></head><body><p>content</p></body>".to_string(),
                mail_examples::MISC_HTML_SOURCE.to_string(),
                mail_examples::QUOTE_THUNDERBIRD_HTML.to_string(),
            ];
            let expected_list = [
                "content",
                "content",
                "content",
                "test1\n*test2*\ntest3\ntest4\ntest5\ntest6   test7\ntest8    test9\ntest10\ntest11\ntest12\ngoogle [1]\ntest link [2]\n\n\n[1] http://google.com\n[2] javascript:alert('malicious code')",
                "On 01/05/2016 10:24 AM, Raoul\nPoilvache wrote:\n\n* Test reply. The suite. *\n\n--\nRaoul Poilvache\n\nTop cool !!!\n\n--\nRaoul Poilvache",
            ];
            for (body, expected) in bodies.iter().zip(expected_list.iter()) {
                let message = build_email_impl(
                    &recs,
                    Some("john.doe@from.example.com"),
                    &v!("destinataire@to.example.com"),
                    Some("Subject"),
                    Some(body.as_str()),
                    &Value::Null, &Value::Null, None, None, None, None, None, "html", None, None, "plain",
                )
                .await
                .expect("build");
                // walk the parts for the text/plain one, dropping the trailing
                // new lines "as it just adds noise" (Python test)
                let body_alternative = message
                    .plain_text_payload()
                    .map(|payload| payload.trim_end_matches('\n').to_string())
                    .unwrap_or_default();
                assert_eq!(body_alternative, *expected, "body={body:?}");
            }
        });
    }

    // Port of `TestIrMailServer.test_mail_add_cc`: recipients are added to
    // the "Cc" header when present in X-Msg-Cc-Add (and to "To" for
    // X-Msg-To-Add), without reaching the SMTP envelope.
    #[test]
    fn test_mail_add_cc() {
        let _guard = config_guard();
        let env = test_env();
        let recs = env.model("ir.mail_server");
        block_on(async {
            let mail_from = "specific_user@test.mycompany.com";
            let session = fake_session("example.com");

            // Simple use-case: Add a new fake CC recipient
            let mut headers = Object::new();
            headers.insert("X-Msg-Cc-Add".to_string(), v!("test-cc-new@ex.com"));
            let message = build_email_impl(
                &recs, Some(mail_from), &v!(["test-to@ex.com"]), Some("subject"), Some("body"),
                &v!(["test-cc-std@ex.com"]), &Value::Null, None, None, None, None, None,
                "plain", Some(&headers), None, "plain",
            )
            .await
            .expect("build");
            let (smtp_from, smtp_to_list, message) =
                prepare_email_message_impl(&recs, message, Some(&session)).await.expect("prepare");
            assert_eq!(smtp_from, mail_from);
            // fake Cc is not added to the smtp to list
            assert_eq!(smtp_to_list, vec!["test-to@ex.com".to_string(), "test-cc-std@ex.com".to_string()]);
            assert_eq!(message.get_or_empty("To"), "test-to@ex.com");
            // Cc header contains original Cc + the fake one
            assert_eq!(message.get_or_empty("Cc"), "test-cc-std@ex.com, test-cc-new@ex.com");

            // Additional checks
            for (email_to, email_cc, email_to_add, email_cc_add, expected_smtp, expected_msg_to, expected_msg_cc) in [
                // Pure fake Cc
                (
                    &["test-to@ex.com"][..], &["test-cc-std@ex.com"][..], None, Some("test-cc-add@ex.com"),
                    &["test-to@ex.com", "test-cc-std@ex.com"][..],
                    &["test-to@ex.com"][..],
                    &["test-cc-std@ex.com", "test-cc-add@ex.com"][..],
                ),
                // Pure fake To
                (
                    &["test-to@ex.com"][..], &["test-cc@ex.com"][..], Some("test-to-add@ex.com"), None,
                    &["test-to@ex.com", "test-cc@ex.com"][..],
                    &["test-to@ex.com", "test-to-add@ex.com"][..],
                    &["test-cc@ex.com"][..],
                ),
                // Mix both
                (
                    &["test-to@ex.com"][..], &["test-cc@ex.com"][..], Some("test-to-add@ex.com"), Some("test-cc-add@ex.com"),
                    &["test-to@ex.com", "test-cc@ex.com"][..],
                    &["test-to@ex.com", "test-to-add@ex.com"][..],
                    &["test-cc@ex.com", "test-cc-add@ex.com"][..],
                ),
                // Avoid duplicate in Cc if address is already in To
                (
                    &["test-to@ex.com"][..], &["test-cc@ex.com"][..], None, Some("test-to@ex.com"),
                    &["test-to@ex.com", "test-cc@ex.com"][..],
                    &["test-to@ex.com"][..],
                    &["test-cc@ex.com"][..],
                ),
                // 5. Formatted emails
                (
                    &["\"Formatted To\" <test-to@ex.com>"][..], &["\"Formatted Cc\" <test-cc@ex.com>"][..],
                    None, Some("\"New Cc\" <test-cc-add@ex.com>"),
                    &["test-to@ex.com", "test-cc@ex.com"][..],
                    &["\"Formatted To\" <test-to@ex.com>"][..],
                    &["\"Formatted Cc\" <test-cc@ex.com>", "\"New Cc\" <test-cc-add@ex.com>"][..],
                ),
            ] {
                let mut headers = Object::new();
                if let Some(email_to_add) = email_to_add {
                    headers.insert("X-Msg-To-Add".to_string(), v!(email_to_add));
                }
                if let Some(email_cc_add) = email_cc_add {
                    headers.insert("X-Msg-Cc-Add".to_string(), v!(email_cc_add));
                }
                let message = build_email_impl(
                    &recs, Some(mail_from), &Value::from_vec(email_to.to_vec()), Some("subject"),
                    Some("body"), &Value::from_vec(email_cc.to_vec()), &Value::Null, None, None,
                    None, None, None, "plain", Some(&headers), None, "plain",
                )
                .await
                .expect("build");
                let (smtp_from, smtp_to_list, message) =
                    prepare_email_message_impl(&recs, message, Some(&session)).await.expect("prepare");
                let context = format!("to={email_to:?} cc={email_cc:?} to_add={email_to_add:?} cc_add={email_cc_add:?}");
                assert_eq!(smtp_from, mail_from, "{context}");
                assert_eq!(smtp_to_list, expected_smtp, "{context}");
                assert_eq!(message.get_or_empty("To"), expected_msg_to.join(", "), "{context}");
                assert_eq!(message.get_or_empty("Cc"), expected_msg_cc.join(", "), "{context}");
            }
        });
    }

    // The attachments of `_build_email__` (test_eml_attachment_encoding /
    // test_eml_message_serialization_with_non_ascii): a message/rfc822
    // attachment keeps its raw content and the message serializes.
    #[test]
    fn test_eml_attachment() {
        let _guard = config_guard();
        let env = test_env();
        let recs = env.model("ir.mail_server");
        block_on(async {
            let eml_content = b"From: user@example.com\nTo: user2@example.com\nSubject: Test Email\n\nThis is a test email.";
            let attachments = vec![v!([
                "test.eml",
                Value::binary(eml_content.to_vec()),
                "message/rfc822",
            ])];
            let message = build_email_impl(
                &recs,
                Some("john.doe@from.example.com"),
                &v!("destinataire@to.example.com"),
                Some("Subject with .eml attachment"),
                Some("This email contains a .eml attachment."),
                &Value::Null, &Value::Null, None, Some(&attachments), None, None, None,
                "plain", None, None, "plain",
            )
            .await
            .expect("build");
            let wire = message.as_string();
            // message/rfc822 attachments are encoded using 7bit, 8bit or
            // binary encoding per RFC 2046 Section 5.2.1
            assert!(wire.contains("Content-Type: message/rfc822\r\nContent-Transfer-Encoding: 8bit\r\n"));
            assert!(wire.contains("Content-Disposition: attachment; filename=\"test.eml\""));
            // the .eml content travels verbatim
            assert!(wire.contains("This is a test email."));
            // and a plain binary attachment is base64
            let attachments = vec![v!(["f.bin", Value::binary(b"data-bytes".to_vec()), "application/octet-stream"])];
            let message = build_email_impl(
                &recs,
                Some("john.doe@from.example.com"),
                &v!("destinataire@to.example.com"),
                Some("Subject"),
                Some("body"),
                &Value::Null, &Value::Null, None, Some(&attachments), None, None, None,
                "plain", None, None, "plain",
            )
            .await
            .expect("build");
            let wire = message.as_string();
            assert!(wire.contains("Content-Type: application/octet-stream\r\nContent-Transfer-Encoding: base64\r\n"));
            assert!(wire.contains("ZGF0YS1ieXRlcw==")); // base64('data-bytes')
        });
    }

    // `send_email` in test mode: the message is prepared but not sent, and
    // the Message-Id is returned (Python: `_disable_send` short-circuit).
    #[test]
    fn test_send_email_test_mode() {
        let _guard = config_guard();
        let env = test_env();
        let recs = env.model("ir.mail_server");
        block_on(async {
            let message = build_email_impl(
                &recs, Some("specific_user@test.mycompany.com"), &v!(["test-to@ex.com"]),
                Some("subject"), Some("body"),
                &Value::Null, &Value::Null, None, None, Some("<test-message-id@example.com>"),
                None, None, "plain", None, None, "plain",
            )
            .await
            .expect("build");
            // The detached registry is not `ready`: no SMTP call happens.
            let message_id = send_email_impl(
                &recs, message, None, None, None, None, None, None, None, None, false, None,
            )
            .await
            .expect("send in test mode");
            assert_eq!(message_id, v!("<test-message-id@example.com>"));
        });
    }

    // The message round-trip through the `Value` boundary
    // (`_build_email__` -> bytes -> `send_email` parse): the headers
    // `send_email` needs (From / Return-Path / To / Message-Id) survive.
    #[test]
    fn test_message_round_trip_through_value_boundary() {
        let _guard = config_guard();
        let env = test_env();
        let recs = env.model("ir.mail_server");
        block_on(async {
            let message = build_email_impl(
                &recs, Some("joe@example.com"), &v!(["dest@example.com"]), Some("Subject"),
                Some("body"),
                &Value::Null, &Value::Null, None, None, Some("<round-trip@example.com>"),
                None, None, "plain", None, None, "plain",
            )
            .await
            .expect("build");
            let parsed = parse_message_value(Value::binary(message.as_bytes())).expect("parse");
            assert_eq!(parsed.get("From"), Some("joe@example.com"));
            assert_eq!(parsed.get("Message-Id"), Some("<round-trip@example.com>"));
            assert_eq!(parsed.get_or_empty("To"), "dest@example.com");
        });
    }

    /// The two HTML examples of `base/tests/mail_examples.py` the
    /// `test_content_mail_body` expectations are written against (kept
    /// verbatim).
    mod mail_examples {
        pub const MISC_HTML_SOURCE: &str = r##"
<font size="2" style="color: rgb(31, 31, 31); font-family: monospace; font-variant: normal; line-height: normal; ">test1</font>
<div style="color: rgb(31, 31, 31); font-family: monospace; font-variant: normal; line-height: normal; font-size: 12px; font-style: normal; ">
<b>test2</b></div><div style="color: rgb(31, 31, 31); font-family: monospace; font-variant: normal; line-height: normal; font-size: 12px; ">
<i>test3</i></div><div style="color: rgb(31, 31, 31); font-family: monospace; font-variant: normal; line-height: normal; font-size: 12px; ">
<u>test4</u></div><div style="color: rgb(31, 31, 31); font-family: monospace; font-variant: normal; line-height: normal; font-size: 12px; ">
<strike>test5</strike></div><div style="color: rgb(31, 31, 31); font-family: monospace; font-variant: normal; line-height: normal; ">
<font size="5">test6</font></div><div><ul><li><font color="#1f1f1f" face="monospace" size="2">test7</font></li><li>
<font color="#1f1f1f" face="monospace" size="2">test8</font></li></ul><div><ol><li><font color="#1f1f1f" face="monospace" size="2">test9</font>
</li><li><font color="#1f1f1f" face="monospace" size="2">test10</font></li></ol></div></div>
<blockquote style="margin: 0 0 0 40px; border: none; padding: 0px;"><div><div><div><font color="#1f1f1f" face="monospace" size="2">
test11</font></div></div></div></blockquote><blockquote style="margin: 0 0 0 40px; border: none; padding: 0px;">
<blockquote style="margin: 0 0 0 40px; border: none; padding: 0px;"><div><font color="#1f1f1f" face="monospace" size="2">
test12</font></div><div><font color="#1f1f1f" face="monospace" size="2"><br></font></div></blockquote></blockquote>
<font color="#1f1f1f" face="monospace" size="2"><a href="http://google.com">google</a></font>
<a href="javascript:alert('malicious code')">test link</a>
"##;

        pub const QUOTE_THUNDERBIRD_HTML: &str = r##"<html>
  <head>
    <meta content="text/html; charset=utf-8" http-equiv="Content-Type">
  </head>
  <body text="#000000" bgcolor="#FFFFFF">
    <div class="moz-cite-prefix">On 01/05/2016 10:24 AM, Raoul
      Poilvache wrote:<br>
    </div>
    <blockquote
cite="mid:CAP76m_WWFH2KVrbjOxbaozvkmbzZYLWJnQ0n0sy9XpGaCWRf1g@mail.gmail.com"
      type="cite">
      <div dir="ltr"><b><i>Test reply. The suite.</i></b><br clear="all">
        <div><br>
        </div>
        -- <br>
        <div class="gmail_signature">Raoul Poilvache</div>
      </div>
    </blockquote>
    Top cool !!!<br>
    <br>
    <pre class="moz-signature" cols="72">--
Raoul Poilvache
</pre>
  </body>
</html>"##;
    }
}
