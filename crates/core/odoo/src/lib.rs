//! Odoo 20 server, ported to Rust — base crate.
//!
//! This is the Python `odoo` package minus everything that needs the ORM: the
//! pieces every other crate depends on. Module names follow the Python file
//! names:
//!
//! | Python                    | Here                            |
//! |---------------------------|---------------------------------|
//! | `odoo.exceptions`         | [`exceptions`]                  |
//! | `odoo.tools.config`       | [`config`]                      |
//! | `odoo.loglevels`          | [`loglevels`]                   |
//! | `odoo.logging`, `odoo.netsvc` | [`logging`], [`netsvc`]    |
//! | `odoo.init`               | [`init`]                        |
//! | `odoo.release`            | [`release`]                     |
//! | `odoo.tools.parse_version`| [`parse_version`]               |
//! | `odoo.sql_db`             | [`sql_db`]                      |
//! | dynamic values            | [`value`] (new: the stand-in for Python values) |
//! | dynamic results           | [`tokens`] (new: non-`Value` objects returned by a dynamic call) |

pub mod config;
pub mod exceptions;
pub mod init;
pub mod loglevels;
pub mod logging;
pub mod netsvc;
pub mod parse_version;
pub mod release;
pub mod sql_db;
pub mod tokens;
pub mod value;

pub use exceptions::{OdooError, OdooResult, SqlError, SqlErrorKind};
pub use value::{Command, Object, TimeDelta, Vals, Value};

/// Everything a port of Odoo code usually imports; start every file with
/// `use odoo::prelude::*;`. It also brings `null` into scope, which `v!` and
/// `vals!` literals need.
pub mod prelude {
    pub use crate::exceptions::{OdooError, OdooResult, SqlError};
    pub use crate::value::{null, Command, FromValue, Object, ObjectExt, TimeDelta, Vals, Value};
    pub use crate::{v, vals};
}
