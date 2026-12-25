//! Port of `odoo/addons/mail/tools/discuss.py` (unit mail-tls-discuss).
//!
//! The Python module holds the guest-context decorator, the `mail_route`
//! route decorator, the SFU/Twilio helpers and the `Store` tool the discuss
//! front end is fed with (`Store`, its nested `Attr` / `Relation` / `One` /
//! `Many` / `FieldList` / `Stores` / `Target` / `LazyValue` /
//! `FieldListManager` classes and `StoreVersion`).
//!
//! The Python nesting `Store.Attr` / `Store.One` / ... is expressed by the
//! module: the classes keep their Python names and live next to `Store` in
//! this module tree (`discuss::Attr`, `discuss::One`, `discuss::Many`,
//! `discuss::FieldList`, `discuss::Stores`, `discuss::Target`,
//! `discuss::LazyValue`, `discuss::FieldListManager`).
//!
//! The submodules:
//! - [`shared`]: the `Value`-boundary helpers (recordsets returned by the
//!   dynamic calls cross as ids) and `ids_by_model`;
//! - [`version`]: `StoreVersion` (the written-fields version metadata);
//! - [`routes`]: `add_guest_to_context`, `mail_route` and the SFU/Twilio
//!   helpers;
//! - [`fields`]: `FieldList` and the field items (`Attr`, `Relation`, `One`,
//!   `Many`);
//! - [`store`]: the `Store` itself and its `Target`;
//! - [`stores`]: `LazyValue`, `Stores` and `FieldListManager`.
//!
//! `Store` and `Store.FieldList` cross the dynamic calls as object tokens
//! (`Store::to_value` / `Store::from_value`, `FieldList::to_value` /
//! `FieldList::from_value`): the token carries an
//! `Arc<std::sync::Mutex<Store>>` / `Arc<std::sync::Mutex<FieldList>>` handle
//! (see the status file for the locking rules).

#[path = "discuss/shared.rs"]
pub mod shared;
#[path = "discuss/version.rs"]
pub mod version;
#[path = "discuss/routes.rs"]
pub mod routes;
#[path = "discuss/fields.rs"]
pub mod fields;
#[path = "discuss/store.rs"]
pub mod store;
#[path = "discuss/stores.rs"]
pub mod stores;

#[allow(unused_imports)]
use odoo::prelude::*;

pub use fields::{Attr, AttrValue, FieldItem, FieldList, Relation, RelationKind, StoreValue};
pub use store::{Store, StoreHandle, Target};
pub use stores::{FieldListManager, LazyValue, Stores};
pub use version::StoreVersion;
