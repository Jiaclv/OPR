//! Port of `odoo/addons/resource/models`: `res_company.py` (72),
//! `res_users.py` (14) and `resource_calendar.py` (1169) (unit
//! resource-mdl-res_company). One Python file per submodule of this file:
//!
//! - [`company`]: the `res.company` extension (working hours, timezone);
//! - [`users`]: the `res.users` extension (resources of a user);
//! - [`calendar`]: the `resource.calendar` model (the computation API lives in
//!   the `calendar_intervals` / `calendar_external` submodules);
//! - [`timezones`]: the module-level timezone helpers (`_tz_get`,
//!   `country_timezones`, the IANA-name resolution);
//! - [`intervals`]: the pure scheduling core the calendar is built on.

// The explicit `#[path]` keeps the resolution identical in the addon crate
// (where this file is `models/res_company.rs`) and in the unit scratch crate
// (where it is included through a `#[path]`): the submodules live in the
// `res_company/` directory next to this file.
#[path = "res_company/timezones.rs"]
pub mod timezones;
#[path = "res_company/intervals.rs"]
pub mod intervals;
#[path = "res_company/company.rs"]
pub mod company;
#[path = "res_company/users.rs"]
pub mod users;
#[path = "res_company/calendar.rs"]
pub mod calendar;
#[path = "res_company/calendar_intervals.rs"]
pub mod calendar_intervals;
#[path = "res_company/calendar_external.rs"]
pub mod calendar_external;

#[cfg(test)]
#[path = "res_company/tests.rs"]
mod tests;

use std::sync::Arc;

// The unit convention: every file starts with the prelude import. This file
// only describes metadata, so nothing of the prelude is used yet.
#[allow(unused_imports)]
use odoo::prelude::*;

use odoo_orm::addon::ModelDef;

pub use self::calendar::ResourceCalendar;
pub use self::company::ResCompany;
pub use self::users::ResUsers;

/// The model classes of this unit, in the order of the Python files
/// (`res_company.py`, then `res_users.py`, then `resource_calendar.py`).
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(ResCompany), Arc::new(ResUsers), Arc::new(ResourceCalendar)]
}
