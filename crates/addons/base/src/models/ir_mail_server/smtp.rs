//! SMTP session stand-in for `odoo/addons/base/models/ir_mail_server.py`
//! (unit base-ir-mail-server).
//!
//! The Python file drives `smtplib.SMTP` / `smtplib.SMTP_SSL` connections and
//! stashes the `from_filter` / `smtp_from` / `mail_server_name` attributes on
//! them. This module holds the ported [`SmtpSession`] object (the attribute
//! stash plus the parameters the connection was opened with) and the TLS
//! modes the `smtp_encryption` field maps to.
//!
//! The actual network I/O (opening the TCP/TLS session, LOGIN, the
//! MAIL FROM / RCPT TO / DATA probes of `test_smtp_connection`, SEND /
//! QUIT of `send_email`) needs an SMTP client crate (`lettre` is the
//! workspace stand-in for `smtplib`, not yet added to this crate's
//! dependencies): those call sites are `todo!("TODO(port): ...")` and are
//! listed for the integrator in `porting/status/base-ir-mail-server.md`.

use odoo::prelude::*;

/// `connection.from_filter`, `connection.smtp_from` and
/// `connection.mail_server_name`, the attributes `_connect__` stores on the
/// smtplib connection (`ir_mail_server.py:501`), plus the parameters the
/// connection is meant to be opened with.
#[derive(Debug, Clone, Default)]
pub struct SmtpSession {
    /// SMTP server host name or IP.
    pub smtp_server: String,
    /// SMTP port.
    pub smtp_port: i64,
    /// The encryption of the session (`none`, `starttls`, `starttls_strict`,
    /// `ssl`, `ssl_strict`).
    pub smtp_encryption: String,
    /// Optional username for SMTP authentication.
    pub smtp_user: Option<String>,
    /// Optional password for SMTP authentication.
    pub smtp_password: Option<String>,
    /// Toggle of the smtplib debug output (session i/o in the logs).
    pub smtp_debug: bool,
    /// The "from_filter" of the mail server / odoo-bin argument: knowns
    /// whether the FROM headers must be rewritten when preparing the message.
    pub from_filter: Option<String>,
    /// The FROM SMTP envelop the connection was opened for.
    pub smtp_from: Option<String>,
    /// Display name of the mail server used, for the failure logs.
    pub mail_server_name: String,
}

impl SmtpSession {
    /// `connection.login(user, password)` (`_smtp_login__`, L513): with a
    /// lazily-connected SMTP client the credentials are carried on the
    /// session and used when the transport is finally opened. (Python logs
    /// in eagerly on the live connection.)
    pub fn login(&mut self, smtp_user: &str, smtp_password: &str) {
        self.smtp_user = Some(smtp_user.to_string());
        self.smtp_password = Some(smtp_password.to_string());
    }

    /// `smtp.mail(email_from)` (L297): the MAIL FROM step of
    /// `test_smtp_connection`. Needs a live SMTP session.
    pub async fn mail(&self, _smtp_from: &str) -> OdooResult<(i64, String)> {
        todo!("TODO(port): ir_mail_server.py:297 needs a live SMTP session (smtplib.SMTP.mail); dependency lettre 0.11 to add")
    }

    /// `smtp.rcpt(email_to)` (L301): the RCPT TO step of
    /// `test_smtp_connection`. Needs a live SMTP session.
    pub async fn rcpt(&self, _smtp_to: &str) -> OdooResult<(i64, String)> {
        todo!("TODO(port): ir_mail_server.py:301 needs a live SMTP session (smtplib.SMTP.rcpt); dependency lettre 0.11 to add")
    }

    /// `smtp.putcmd("data")` + `smtp.getreply()` (L306): the beginning of the
    /// DATA step of `test_smtp_connection`. Needs a live SMTP session.
    pub async fn data(&self) -> OdooResult<(i64, String)> {
        todo!("TODO(port): ir_mail_server.py:306 needs a live SMTP session (smtplib.SMTP.putcmd/getreply); dependency lettre 0.11 to add")
    }

    /// `smtp.send_message(message, smtp_from, smtp_to_list)` (L827): sends the
    /// message bytes with the given envelope. Needs a live SMTP session.
    pub async fn send_message(&self, _message_bytes: &[u8], _smtp_from: &str, _smtp_to_list: &[String]) -> OdooResult<()> {
        todo!("TODO(port): ir_mail_server.py:827 sends the message over the SMTP session (smtplib.SMTP.send_message); dependency lettre 0.11 to add")
    }

    /// `smtp.quit()` (L831): closes the session, unless it was
    /// pre-established by the caller. Needs a live SMTP session.
    pub async fn quit(&self) -> OdooResult<()> {
        todo!("TODO(port): ir_mail_server.py:831 closes the SMTP session (smtplib.SMTP.quit); dependency lettre 0.11 to add")
    }

    /// `smtp.close()` (L334, the `finally` of `test_smtp_connection`).
    pub async fn close(&self) -> OdooResult<()> {
        todo!("TODO(port): ir_mail_server.py:334 closes the SMTP session (smtplib.SMTP.close); dependency lettre 0.11 to add")
    }
}
