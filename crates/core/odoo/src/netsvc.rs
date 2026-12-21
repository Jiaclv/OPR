//! `odoo.netsvc` (`odoo/netsvc.py`): logging entry points. The implementation
//! lives in [`crate::logging`]; ported code logs with the `log` macros or with
//! [`Logger`].

pub use crate::logging::{init_logger, with_dbname, with_dbname_sync, Logger};
