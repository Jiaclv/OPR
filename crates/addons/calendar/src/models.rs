//! The model classes of the addon: one module per porting unit under
//! `src/models/`, each listing its classes with `defs()`.

use std::sync::Arc;

use odoo_orm::addon::ModelDef;


pub mod calendar_alarm;
pub mod calendar_event;
pub mod calendar_event_2;
pub mod calendar_event_3;
pub mod calendar_event_type;
#[path = "wizard/calendar_event_archive_or_unlink_wizard.rs"]
pub mod calendar_event_archive_or_unlink_wizard;

/// Every model class of the addon (`ModelDef` implementations, one per
/// Python class; `_inherit` extensions included).
pub fn all() -> Vec<Arc<dyn ModelDef>> {
    let mut all = Vec::new();
    all.extend(calendar_alarm::defs());
    all.extend(calendar_event::defs());
    all.extend(calendar_event_2::defs());
    all.extend(calendar_event_3::defs());
    all.extend(calendar_event_type::defs());
    all.extend(calendar_event_archive_or_unlink_wizard::defs());
    all
}
