//! Port of `odoo/addons/mail/models/fetchmail.py` (unit mail-mdl-fetchmail):
//! the `fetchmail.server` model — incoming POP/IMAP mail server accounts —
//! and the IMAP/POP connection helpers of the Python source.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::domains::Domain;
use odoo_orm::fields::{FieldDef, SelectionSpec};
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::prelude::*;

// ---------------------------------------------------------------------------
// Module-level constants and connection helpers.
// ---------------------------------------------------------------------------

/// `MAIL_TIMEOUT = 60` (fetchmail.py:19): the socket timeout, in seconds.
pub const MAIL_TIMEOUT: u64 = 60;

/// `MAIL_SERVER_DOMAIN = Domain('state', '=', 'done') &
/// Domain('server_type', '!=', 'local')` (fetchmail.py:20).
pub fn mail_server_domain() -> Domain {
    Domain::leaf(&v!("state"), &v!("="), &v!("done"))
        .and_then(|state_done| {
            Domain::leaf(&v!("server_type"), &v!("!="), &v!("local")).map(|not_local| state_done.and_(not_local))
        })
        .expect("MAIL_SERVER_DOMAIN is a static, valid domain")
}

/// The legacy (polish) list form of [`mail_server_domain`], as the searches
/// and the `toggle` domain carry it.
pub(crate) fn mail_server_domain_value() -> Value {
    Value::from_vec(mail_server_domain().iter_legacy())
}

/// `MAIL_SERVER_DEACTIVATE_TIME = datetime.timedelta(days=5)`
/// (fetchmail.py:21): deactivate the cron when the server has general
/// connection issues for that long. Only the deferred `_fetch_mail` body
/// reads it, hence `dead_code` until the mail-protocol client lands.
#[allow(dead_code)]
pub const MAIL_SERVER_DEACTIVATE_TIME: TimeDelta = TimeDelta::from_micros(5 * 24 * 60 * 60 * 1_000_000);

/// `class OdooIMAP4(IMAP4)` (fetchmail.py:27): the IMAP connection that
/// remembers the unread messages.
///
/// The Rust port has no IMAP client library in its dependencies (Python uses
/// `imaplib`), so every operation keeps its signature and defers; the SSL
/// subclass `OdooIMAP4_SSL` (fetchmail.py:56) differs only by the socket it
/// opens and is dropped (see the status file). Kept `dead_code`-allowed:
/// nothing constructs it until the mail-protocol client lands.
#[allow(dead_code)]
pub struct OdooImap4 {
    pub server: String,
    pub port: i64,
    pub timeout: u64,
    unread_messages: Option<Vec<Value>>,
}

#[allow(dead_code)]
impl OdooImap4 {
    /// `OdooIMAP4(server, port, timeout=MAIL_TIMEOUT)`.
    pub fn new(server: impl Into<String>, port: i64) -> OdooImap4 {
        OdooImap4 { server: server.into(), port, timeout: MAIL_TIMEOUT, unread_messages: None }
    }

    /// `check_unread_messages(self)` (fetchmail.py:32): select the INBOX,
    /// search the unseen messages and remember them, last first.
    pub fn check_unread_messages(&mut self) -> usize {
        todo!("TODO(port): fetchmail.py:32 needs an IMAP client (Python imaplib.IMAP4.search)");
    }

    /// `retrieve_unread_messages(self)` (fetchmail.py:39): yield
    /// `(message_num, message)` for the remembered unread messages. Python is
    /// a generator; the port defers the whole body (no mail-protocol client)
    /// and returns the batch.
    pub fn retrieve_unread_messages(&mut self) -> Vec<(Value, Value)> {
        todo!("TODO(port): fetchmail.py:39 needs an IMAP client (Python imaplib.IMAP4.fetch)")
    }

    /// `handled_message(self, num)` (fetchmail.py:47): flag the message as seen.
    pub fn handled_message(&mut self, num: &Value) {
        let _ = num;
        todo!("TODO(port): fetchmail.py:47 needs an IMAP client (Python imaplib.IMAP4.store)");
    }

    /// `disconnect(self)` (fetchmail.py:50): close the selected mailbox, then
    /// log out.
    pub fn disconnect(&mut self) {
        todo!("TODO(port): fetchmail.py:50 needs an IMAP client (Python imaplib.IMAP4.logout)");
    }
}

/// `class OdooPOP3(POP3)` (fetchmail.py:60): the POP connection that
/// remembers the messages to fetch.
///
/// The SSL subclass `OdooPOP3_SSL` (fetchmail.py:85) is dropped like
/// [`OdooImap4`]'s (see the status file).
#[allow(dead_code)]
pub struct OdooPop3 {
    pub server: String,
    pub port: i64,
    pub timeout: u64,
    unread_messages: Option<Vec<Value>>,
}

#[allow(dead_code)]
impl OdooPop3 {
    /// `OdooPOP3(server, port, timeout=MAIL_TIMEOUT)`.
    pub fn new(server: impl Into<String>, port: i64) -> OdooPop3 {
        OdooPop3 { server: server.into(), port, timeout: MAIL_TIMEOUT, unread_messages: None }
    }

    /// `check_unread_messages(self)` (fetchmail.py:65): the number of
    /// messages on the server, last message first.
    pub fn check_unread_messages(&mut self) -> usize {
        todo!("TODO(port): fetchmail.py:65 needs a POP client (Python poplib.POP3.stat)");
    }

    /// `retrieve_unread_messages(self)` (fetchmail.py:71): yield
    /// `(message_num, message)` for every message. Python is a generator; the
    /// port defers the whole body (no mail-protocol client) and returns the
    /// batch.
    pub fn retrieve_unread_messages(&mut self) -> Vec<(Value, Value)> {
        todo!("TODO(port): fetchmail.py:71 needs a POP client (Python poplib.POP3.retr)")
    }

    /// `handled_message(self, num)` (fetchmail.py:78): mark the message
    /// deleted.
    pub fn handled_message(&mut self, num: &Value) {
        let _ = num;
        todo!("TODO(port): fetchmail.py:78 needs a POP client (Python poplib.POP3.dele)");
    }

    /// `disconnect(self)` (fetchmail.py:81): commit the deletions.
    pub fn disconnect(&mut self) {
        todo!("TODO(port): fetchmail.py:81 needs a POP client (Python poplib.POP3.quit)");
    }
}

// ---------------------------------------------------------------------------
// `FetchmailServer` (fetchmail.py:89).
// ---------------------------------------------------------------------------

/// `class FetchmailServer(models.Model)`: incoming POP/IMAP mail server
/// account (`_name = 'fetchmail.server'`).
///
/// The Python class attribute `_email_field = 'user'` (fetchmail.py:94) has
/// no slot in the port's `ModelMeta`; the mail-thread machinery reads it from
/// the composed class at integration (see the status file).
pub struct FetchmailServer;

impl ModelDef for FetchmailServer {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("fetchmail.server") // _name
            .description("Incoming Mail Server") // _description
            .order("priority") // _order
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").string("Name").required(true),
            FieldDef::boolean("active").string("Active").default(v!(true)),
            FieldDef::selection(
                "state",
                SelectionSpec::Static(vec![
                    ("draft".to_string(), "Not Confirmed".to_string()),
                    ("done".to_string(), "Confirmed".to_string()),
                ]),
            )
            .string("Status")
            .index(true)
            .readonly(true)
            .copy(false)
            .default(v!("draft")),
            FieldDef::char("server")
                .string("Server Name")
                .readonly(false)
                .help("Hostname or IP of the mail server"),
            FieldDef::integer("port"),
            FieldDef::selection(
                "server_type",
                SelectionSpec::Static(vec![
                    ("imap".to_string(), "IMAP Server".to_string()),
                    ("pop".to_string(), "POP Server".to_string()),
                    ("local".to_string(), "Local Server".to_string()),
                ]),
            )
            .string("Server Type")
            .index(true)
            .required(true)
            .default(v!("imap")),
            FieldDef::text("server_type_info")
                .string("Server Type Info")
                .compute("_compute_server_type_info"),
            FieldDef::boolean("is_ssl").string("SSL/TLS").help(
                "Connections are encrypted with SSL/TLS through a dedicated port (default: IMAPS=993, POP3S=995)",
            ),
            FieldDef::boolean("attach")
                .string("Keep Attachments")
                .help("Whether attachments should be downloaded. If not enabled, incoming emails will be stripped of any attachments before being processed")
                .default(v!(true)),
            FieldDef::boolean("original")
                .string("Keep Original")
                .help("Whether a full original copy of each email should be kept for reference and attached to each processed message. This will usually double the size of your message database."),
            FieldDef::datetime("date").string("Last Fetch Date").readonly(true),
            FieldDef::datetime("error_date")
                .string("Last Error Date")
                .readonly(true)
                .help("Date of last failure, reset on success."),
            FieldDef::text("error_message").string("Last Error Message").readonly(true),
            FieldDef::char("user").string("Username").readonly(false),
            FieldDef::char("password"),
            FieldDef::many2one("object_id", "ir.model")
                .string("Create a New Record")
                .help("Process each incoming mail as part of a conversation corresponding to this document type. This will create new documents for new conversations, or attach follow-up emails to the existing conversations (documents)."),
            FieldDef::integer("priority")
                .string("Server Priority")
                .readonly(false)
                .help("Defines the order of processing, lower values mean higher priority")
                .default(v!(5)),
            FieldDef::one2many("message_ids", "mail.mail", "fetchmail_server_id")
                .string("Messages")
                .readonly(true),
            FieldDef::text("configuration").string("Configuration").readonly(true),
            FieldDef::char("script")
                .readonly(true)
                .default(v!("/mail/static/scripts/odoo-mailgate.py")),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.depends('server_type')
            Method::new("_compute_server_type_info", _compute_server_type_info).depends(&["server_type"]),
            // @api.onchange('server_type', 'is_ssl', 'object_id')
            Method::new("onchange_server_type", onchange_server_type)
                .onchange(&["server_type", "is_ssl", "object_id"]),
            // @api.model_create_multi
            Method::new("create", create).create_multi(),
            Method::new("write", write),
            Method::new("unlink", unlink),
            Method::new("set_draft", set_draft),
            Method::new("_connect__", _connect__),
            Method::new("_imap_login__", _imap_login__),
            Method::new("button_confirm_login", button_confirm_login),
            Method::new("fetch_mail", fetch_mail),
            // @api.model
            Method::new("_fetch_mails", _fetch_mails).model(),
            Method::new("_fetch_mail", _fetch_mail),
            Method::new("_get_connection_type", _get_connection_type),
            // @api.model
            Method::new("_update_cron", _update_cron).model(),
        ]
    }
}

odoo_orm::method! {
    /// `_compute_server_type_info(self)` (fetchmail.py:131),
    /// `@api.depends('server_type')`.
    pub(super) async fn _compute_server_type_info(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        for server in recs.iter() {
            if server.get("server_type").await? == v!("local") {
                server
                    .set("server_type_info", v!("Use a local script to fetch your emails and create new records."))
                    .await?;
            } else {
                server.set("server_type_info", Value::Bool(false)).await?;
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `onchange_server_type(self)` (fetchmail.py:139),
    /// `@api.onchange('server_type', 'is_ssl', 'object_id')`: set the port
    /// from the server type and SSL flag, and render the mailgate script
    /// configuration.
    pub(super) async fn onchange_server_type(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        recs.set("port", v!(0)).await?;
        let server_type = recs.get("server_type").await?;
        let is_ssl = recs.get("is_ssl").await?.is_truthy();
        if server_type == v!("pop") {
            let port = if is_ssl { 995 } else { 110 };
            recs.set("port", Value::Int(port)).await?;
        } else if server_type == v!("imap") {
            let port = if is_ssl { 993 } else { 143 };
            recs.set("port", Value::Int(port)).await?;
        }

        let object_id = recs.recs("object_id").await?;
        let model = if object_id.is_empty() {
            "MODELNAME".to_string()
        } else {
            object_id.get("model").await?.to_string()
        };
        let configuration = mailgate_configuration(recs.env().cr().dbname(), recs.env().uid(), &model);
        recs.set("configuration", configuration).await?;
        Ok(Ret::None)
    }
}

/// The `configuration` template of `onchange_server_type` (fetchmail.py:151),
/// with `%(uid)d` / `%(dbname)s` substituted like the Python `"""...""" % conf`.
/// The `conf` dict also carries the target `model`, but the template has no
/// `%(model)s` placeholder — Python ignores the extra key, and so does the
/// port (the argument documents the computation the Python source performs).
fn mailgate_configuration(dbname: &str, uid: i64, model: &str) -> String {
    let _ = model;
    format!(
        "Use the below script with the following command line options with your Mail Transport Agent (MTA)\n\
         odoo-mailgate.py --host=HOSTNAME --port=PORT -u {uid} -p PASSWORD -d {dbname}\n\
         Example configuration for the postfix mta running locally:\n\
         /etc/postfix/virtual_aliases: @youdomain odoo_mailgate@localhost\n\
         /etc/aliases:\n\
         odoo_mailgate: \"|/path/to/odoo-mailgate.py --host=localhost -u {uid} -p PASSWORD -d {dbname}\"\n        "
    )
}

odoo_orm::method! {
    /// `create(self, vals_list)` (fetchmail.py:160), `@api.model_create_multi`:
    /// create the servers, then update the fetchmail cron.
    pub(super) async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _vals_list: Value = p.get("vals_list", Value::Null)?;
        p.done()?;
        let res = cx.call_super(recs, args, kwargs).await?;
        recs.call("_update_cron", &[], &Object::new()).await?;
        Ok(res)
    }
}

odoo_orm::method! {
    /// `write(self, vals)` (fetchmail.py:165): write, then update the
    /// fetchmail cron.
    pub(super) async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        let res = cx.call_super(recs, args, kwargs).await?;
        recs.call("_update_cron", &[], &Object::new()).await?;
        Ok(res)
    }
}

odoo_orm::method! {
    /// `unlink(self)` (fetchmail.py:170): delete, then update the fetchmail
    /// cron.
    pub(super) async fn unlink(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        let res = cx.call_super(recs, args, kwargs).await?;
        recs.call("_update_cron", &[], &Object::new()).await?;
        Ok(res)
    }
}

odoo_orm::method! {
    /// `set_draft(self)` (fetchmail.py:175): back to the draft state.
    pub(super) async fn set_draft(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        recs.write(vals! {"state": "draft"}).await?;
        Ok(Ret::Value(v!(true)))
    }
}

odoo_orm::method! {
    /// `_connect__(self, allow_archived=False)` (fetchmail.py:179): open the
    /// IMAP or POP connection of the server.
    ///
    /// :param allow_archived: by default (False), an exception is raised when
    ///    calling this method on an archived record. It can be set to True for
    ///    testing so that the exception is no longer raised.
    pub(super) async fn _connect__(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let allow_archived: bool = p.get("allow_archived", false)?;
        p.done()?;
        let _ = (recs, allow_archived);
        // Python opens `OdooIMAP4(_SSL)` / `OdooPOP3(_SSL)` (imaplib/poplib)
        // and logs in; the port has no mail-protocol client dependency, and a
        // live connection cannot cross the `Value` boundary.
        todo!(
            "TODO(port): fetchmail.py:179 needs an IMAP/POP client (Python imaplib/poplib); \
             dependency async-imap / async-pop3 to add to crates/addons/mail/Cargo.toml"
        );
    }
}

odoo_orm::method! {
    /// `_imap_login__(self, connection)` (fetchmail.py:201): authenticate the
    /// IMAP connection. Can be overridden in other module for different
    /// authentication methods.
    pub(super) async fn _imap_login__(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _connection: Value = p.get("connection", Value::Null)?;
        p.done()?;
        let _ = recs;
        // Python: `connection.login(self.user, self.password)` on the live
        // IMAP session (which cannot cross the `Value` boundary).
        todo!("TODO(port): fetchmail.py:209 logs into a live IMAP session (Python imaplib.IMAP4.login)");
    }
}

odoo_orm::method! {
    /// `button_confirm_login(self)` (fetchmail.py:211): try to connect to the
    /// server and confirm it, surfacing the failure as a `UserError`.
    pub(super) async fn button_confirm_login(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        for _server in recs.iter() {
            // Python connects with `_connect__(allow_archived=True)`, writes
            // the `done` state, and maps the connection errors
            // (UnicodeError, gaierror, timeout, IMAP4.abort, IMAP4.error,
            // poplib.error_proto, SSLError, OSError) to their UserError
            // messages, disconnecting in a finally block.
            todo!(
                "TODO(port): fetchmail.py:215 needs an IMAP/POP client (Python imaplib/poplib) \
                 and the socket/ssl error mapping; dependency async-imap / async-pop3 to add \
                 to crates/addons/mail/Cargo.toml"
            );
        }
        Ok(Ret::Value(v!(true)))
    }
}

odoo_orm::method! {
    /// `fetch_mail(self)` (fetchmail.py:237): action to fetch the mail from
    /// the current server.
    pub(super) async fn fetch_mail(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        recs.ensure_one()?;
        recs.check_access("write").await?;
        // Python: `exception = self.sudo()._fetch_mail(); if exception is not None: raise exception`
        // — the fetched exception cannot cross the `Value` boundary and the
        // fetch itself needs an IMAP/POP client.
        todo!("TODO(port): fetchmail.py:240 needs _fetch_mail (an IMAP/POP client, Python imaplib/poplib)");
    }
}

odoo_orm::method! {
    /// `@api.model def _fetch_mails(self, **kw)` (fetchmail.py:245): method
    /// called by cron to fetch mails from servers.
    pub(super) async fn _fetch_mails(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let (_kw_args, kw_kwargs) = p.remaining(); // the `**kw` passthrough
        // Python: `assert self.env.context.get('cron_id') == self.env.ref(
        // 'mail.ir_cron_mail_gateway_action').id, "Meant for cron usage only"`
        let cron = recs
            .env()
            .ref_("mail.ir_cron_mail_gateway_action", true)
            .await?
            .filter(|cron| !cron.is_empty())
            .ok_or_else(|| OdooError::internal("no mail.ir_cron_mail_gateway_action record"))?;
        let context_cron_id = recs.env().context().get("cron_id").cloned().unwrap_or(Value::Null);
        let cron_id = cron.id().ok().map(|id| id.to_value()).unwrap_or(Value::Bool(false));
        if !context_cron_id.py_eq(&cron_id) {
            return Err(OdooError::internal("Meant for cron usage only"));
        }
        // We sort by priority first (lowest first).
        // Then by date ASC (oldest first), date is updated after server is processed by cron
        // This ensures that the fetchmail servers are rotated for each job run
        let custom_order = "priority asc, date asc nulls first, id asc";
        let records = recs.search(&mail_server_domain_value(), 0, None, Some(custom_order)).await?;
        // To ensure that all N inbox can be looped over to be checked (when empty),
        // we add a time buffer of 4*N sec, assuming an EXTREME edge-case of 2*2s latency
        // to connect and check the empty inbox.
        // Should be adapted if ir_cron is refactored in the future
        let cron_end_time = recs
            .env()
            .context()
            .get("cron_end_time")
            .and_then(Value::to_f64)
            .ok_or_else(|| OdooError::internal("context key cron_end_time is missing"))?;
        let time_buffer = cron_end_time + (4.0 * records.len() as f64);
        // Python: `records.with_context(cron_end_time=time_buffer)._fetch_mail(**kw)`
        records
            .with_context(vals! {"cron_end_time": time_buffer})
            .call("_fetch_mail", &[], &kw_kwargs)
            .await?;
        if recs.search_count(&mail_server_domain_value(), None).await? == 0 {
            // no server is active anymore
            recs.model("ir.cron")
                .call("_commit_progress", &[], &vals! {"deactivate": true})
                .await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_fetch_mail(self, batch_limit=50)` (fetchmail.py:263): fetch e-mails
    /// from multiple servers, committing after each message. Python returns
    /// the caught exception or `None`; the port defers.
    pub(super) async fn _fetch_mail(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _batch_limit: i64 = p.get("batch_limit", 50)?;
        p.done()?;
        let _ = recs;
        todo!(
            "TODO(port): fetchmail.py:263 needs an IMAP/POP client (Python imaplib/poplib); \
             dependency async-imap / async-pop3 to add to crates/addons/mail/Cargo.toml"
        );
    }
}

odoo_orm::method! {
    /// `_get_connection_type(self)` (fetchmail.py:348): return which
    /// connection must be used for this mail server (IMAP or POP). Can be
    /// overridden in sub-module to define which connection to use for a
    /// specific "server_type" (e.g. Gmail server).
    pub(super) async fn _get_connection_type(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        recs.ensure_one()?;
        Ok(Ret::Value(recs.get("server_type").await?))
    }
}

odoo_orm::method! {
    /// `@api.model def _update_cron(self)` (fetchmail.py:357): enabled/disable
    /// the cron based on the number of 'done' server of type pop or imap.
    pub(super) async fn _update_cron(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        if recs.env().context().get("fetchmail_cron_running").map_or(false, Value::is_truthy) {
            return Ok(Ret::None);
        }
        // Python wraps `self.env.ref('mail.ir_cron_mail_gateway_action')` in a
        // try/except ValueError: the xmlid may not exist (e.g. during the
        // module installation); the port skips when the ref is missing.
        if let Some(cron) = recs.env().ref_("mail.ir_cron_mail_gateway_action", false).await? {
            if !cron.is_empty() {
                cron.call(
                    "toggle",
                    &[],
                    &vals! {"model": "fetchmail.server", "domain": mail_server_domain_value()},
                )
                .await?;
            }
        }
        Ok(Ret::None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_describes_the_python_class() {
        let meta = FetchmailServer.meta();
        assert_eq!(meta.name.as_deref(), Some("fetchmail.server"));
        assert_eq!(meta.description.as_deref(), Some("Incoming Mail Server"));
        assert_eq!(meta.order.as_deref(), Some("priority"));
    }

    #[test]
    fn test_fields_match_the_python_declarations() {
        let fields = FetchmailServer.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "name", "active", "state", "server", "port", "server_type", "server_type_info", "is_ssl",
                "attach", "original", "date", "error_date", "error_message", "user", "password",
                "object_id", "priority", "message_ids", "configuration", "script",
            ]
        );
        let field_of = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        // the static default of a field, when it is one (`MethodSpec` carries
        // no `PartialEq`, the port compares the value)
        let static_default = |field: &odoo_orm::fields::FieldDef| match &field.default {
            Some(odoo_orm::fields::MethodSpec::Static(value)) => Some(value.clone()),
            _ => None,
        };
        // `state`: index, readonly, not copied, default 'draft'
        let state = field_of("state");
        assert_eq!(state.index, Some(odoo_orm::fields::IndexSpec::BTree));
        assert_eq!(state.readonly, Some(true));
        assert_eq!(state.copy, Some(false));
        assert_eq!(static_default(state), Some(v!("draft")));
        // `server_type`: required, indexed, default 'imap'
        let server_type = field_of("server_type");
        assert_eq!(server_type.required, Some(true));
        assert_eq!(server_type.index, Some(odoo_orm::fields::IndexSpec::BTree));
        assert_eq!(static_default(server_type), Some(v!("imap")));
        // `priority`: default 5
        assert_eq!(static_default(field_of("priority")), Some(v!(5)));
        // `script`: the mailgate script, readonly with a static default
        let script = field_of("script");
        assert_eq!(script.readonly, Some(true));
        assert_eq!(
            static_default(script),
            Some(v!("/mail/static/scripts/odoo-mailgate.py"))
        );
        // `message_ids`: the one2many to mail.mail
        let message_ids = field_of("message_ids");
        assert_eq!(message_ids.comodel(), Some("mail.mail"));
        // `object_id`: many2one to ir.model
        assert_eq!(field_of("object_id").comodel(), Some("ir.model"));
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = FetchmailServer.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_compute_server_type_info",
                "onchange_server_type",
                "create",
                "write",
                "unlink",
                "set_draft",
                "_connect__",
                "_imap_login__",
                "button_confirm_login",
                "fetch_mail",
                "_fetch_mails",
                "_fetch_mail",
                "_get_connection_type",
                "_update_cron",
            ]
        );
        let flags_of = |name: &str| methods.iter().find(|m| m.name == name).map(|m| m.flags.clone()).unwrap();
        assert_eq!(flags_of("_compute_server_type_info").depends, vec!["server_type"]);
        assert_eq!(
            flags_of("onchange_server_type").onchange,
            vec!["server_type", "is_ssl", "object_id"]
        );
        assert!(flags_of("create").create_multi);
        assert!(flags_of("_fetch_mails").model);
        assert!(flags_of("_update_cron").model);
        assert!(!flags_of("_fetch_mail").model);
    }

    #[test]
    fn test_mail_server_domain_constant() {
        // MAIL_SERVER_DOMAIN = Domain('state', '=', 'done') & Domain('server_type', '!=', 'local')
        let legacy = mail_server_domain().iter_legacy();
        assert_eq!(
            legacy,
            vec![
                v!("&"),
                v!(["state", "=", "done"]),
                v!(["server_type", "!=", "local"]),
            ]
        );
    }

    #[test]
    fn test_constants() {
        assert_eq!(MAIL_TIMEOUT, 60);
        assert_eq!(MAIL_SERVER_DEACTIVATE_TIME.days(), 5);
    }

    #[test]
    fn test_mailgate_configuration_template() {
        // the exact rendering of the Python `"""...""" % conf` (uid twice,
        // dbname twice, the trailing newline + 8-space indent kept)
        let configuration = mailgate_configuration("test_db", 2, "MODELNAME");
        let mut expected = String::from(
            "Use the below script with the following command line options with your Mail Transport Agent (MTA)\n",
        );
        expected.push_str("odoo-mailgate.py --host=HOSTNAME --port=PORT -u 2 -p PASSWORD -d test_db\n");
        expected.push_str("Example configuration for the postfix mta running locally:\n");
        expected.push_str("/etc/postfix/virtual_aliases: @youdomain odoo_mailgate@localhost\n");
        expected.push_str("/etc/aliases:\n");
        expected.push_str(
            "odoo_mailgate: \"|/path/to/odoo-mailgate.py --host=localhost -u 2 -p PASSWORD -d test_db\"\n",
        );
        expected.push_str("        ");
        assert_eq!(configuration, expected);
    }
}
