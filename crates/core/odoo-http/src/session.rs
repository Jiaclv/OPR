//! Port of `odoo/http/session.py` (unit: http-session).

//! STATUS: not started.
//!
//! [`Session`] is the contract the request object of unit `http-core` is built
//! on (docs/HTTP_DESIGN.md §7): `Request` stores its session. Unit
//! `http-session` ports the rest of the file around it (the typed accessors of
//! the session, `SessionStore`, `authenticate`, `finalize`, `logout`, `check`,
//! the devices, `save_session`) and must keep the type's shape.

use odoo::prelude::*;

/// A session: the Python `Session` is a `dict` subclass with typed accessors
/// (`uid`, `db`, `login`, `context`, `debug`, `session_token`); the port is a
/// newtype over the ordered map `Object`, with the same accessors.
#[derive(Clone, Debug, Default)]
pub struct Session(pub Object);
