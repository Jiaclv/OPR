//! Port of the `StoreVersion` class of `odoo/addons/mail/tools/discuss.py`
//! (lines 53-113).
//!
//! Store data is received from RPC and from the bus, and is applied directly
//! to the store. Without versioning, the order of arrival can cause outdated
//! data to overwrite newer data, leading to incorrect store state.
//!
//! On the client side, we should be able to determine whether a field
//! represents a newer version of what is already known. This is directly
//! linked to PostgreSQL snapshots and isolation level, in our case,
//! REPEATABLE READ.
//!
//! For fields that were read, what matters is what the snapshot could see at
//! the time. For writes, what matters is whether the snapshot of the version
//! we know could see the write transaction. The combination of xmin, xmax,
//! xip and the current transaction id is enough to deduce it.
//!
//! This class is a helper, used by the `Store` class to manage versioning,
//! allowing written fields to be observed and `Store.as_dict` to inject
//! version metadata into its result.
//!
//! `StoreVersion.ensure_version` caches the version on the cursor
//! (`env.cr.cache["store__version"]`); the port stores the shared handle as
//! an object token in the cursor cache (`odoo::tokens`), the same mechanism
//! that carries a `Store` through the dynamic calls.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use odoo::prelude::*;

use odoo_orm::environments::Environment;
use odoo_orm::identifiers::Id;
use odoo_tools::misc::OrderedSet;

/// The key of the version in the cursor cache (`"store__version"`).
const VERSION_CACHE_KEY: &str = "store__version";

/// The version metadata of one transaction (discuss.py:53). The shared form
/// other units hold (`ensure_version`) is [`SharedStoreVersion`].
pub struct StoreVersion {
    /// The environment the version was built for (`_StoreVersion__env`).
    env: Environment,
    /// The formatted version, once computed (`_StoreVersion__version`).
    version: Option<Value>,
    /// `{model: {field: ids}}` (`_StoreVersion__model_to_field_to_ids`, the
    /// nested `defaultdict(OrderedSet)`). The port uses `BTreeMap`s where the
    /// Python default dicts keep insertion order: the port's iteration order
    /// is sorted (deterministic), see the status file.
    model_to_field_to_ids: BTreeMap<String, BTreeMap<String, OrderedSet<Id>>>,
}

/// The handle other units hold on a store version
/// (`StoreVersion.ensure_version`). The methods of [`StoreVersion`] are
/// synchronous (the async database access of `get_formatted_version` does not
/// run under the lock), so a plain `std::sync::Mutex` is enough.
pub type SharedStoreVersion = Arc<Mutex<StoreVersion>>;

impl StoreVersion {
    /// `StoreVersion.__init__(env)`.
    pub fn new(env: Environment) -> StoreVersion {
        StoreVersion { env, version: None, model_to_field_to_ids: BTreeMap::new() }
    }

    /// `mark_field_as_written(model_name, record_ids, fname)`: mark field as
    /// written for the given records. Done automatically when using the ORM,
    /// should be done manually otherwise.
    pub fn mark_field_as_written(
        &mut self,
        model_name: &str,
        record_ids: impl IntoIterator<Item = Id>,
        fname: &str,
    ) {
        self.model_to_field_to_ids
            .entry(model_name.to_string())
            .or_default()
            .entry(fname.to_string())
            .or_default()
            .update(record_ids);
    }

    /// `get_formatted_version()`: get the version metadata, used by the
    /// client to determine if an incoming store insert is newer than what it
    /// already knows.
    pub async fn get_formatted_version(&mut self) -> OdooResult<Value> {
        if self.version.is_none() {
            // Ensure TX id is assigned, if the DB was modified, before
            // building the version.
            self.env.flush_all().await?;
            self.env
                .cr()
                .execute("SELECT pg_current_snapshot(), pg_current_xact_id_if_assigned()", &[])
                .await?;
            let row = self.env.cr().fetchone().await?.ok_or_else(|| {
                OdooError::internal("pg_current_snapshot() returned no row for the store version")
            })?;
            let snapshot_str = row
                .first()
                .and_then(Value::as_str)
                .ok_or_else(|| OdooError::internal("pg_current_snapshot() did not return a text"))?
                .to_string();
            let current_xact_id = row.get(1).cloned().unwrap_or(Value::Null);
            self.version = Some(format_version(
                &snapshot_str,
                current_xact_id,
                &self.model_to_field_to_ids,
            )?);
        }
        Ok(self.version.clone().expect("version was just built"))
    }

    /// `StoreVersion.ensure_version(env)`: the version of the cursor, created
    /// once per cursor (cached in `cr.cache`).
    pub fn ensure_version(env: &Environment) -> OdooResult<SharedStoreVersion> {
        let mut cache = env.cr().cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(existing) = cache.get(VERSION_CACHE_KEY) {
            if let Some(version) = odoo::tokens::from_token::<Mutex<StoreVersion>>(existing) {
                return Ok(version);
            }
        }
        let version: SharedStoreVersion = Arc::new(Mutex::new(StoreVersion::new(env.clone())));
        cache.insert(VERSION_CACHE_KEY.to_string(), odoo::tokens::to_token_shared(version.clone()));
        Ok(version)
    }
}

/// The body of `get_formatted_version` without the database access: parse the
/// `pg_current_snapshot()` text (`xmin:xmax:xip1,xip2`) and merge the written
/// fields per record (discuss.py:88-107).
fn format_version(
    snapshot_str: &str,
    current_xact_id: Value,
    model_to_field_to_ids: &BTreeMap<String, BTreeMap<String, OrderedSet<Id>>>,
) -> OdooResult<Value> {
    // Python: `xmin_str, xmax_str, xips_str = snapshot_str.split(":")` — a
    // shape other than three parts would raise there.
    let parts: Vec<&str> = snapshot_str.split(':').collect();
    if parts.len() != 3 {
        return Err(OdooError::internal(format!(
            "unexpected pg_current_snapshot() format: {snapshot_str:?}"
        )));
    }
    let (xmin_str, xmax_str, xips_str) = (parts[0], parts[1], parts[2]);
    let xip_list: Vec<Value> =
        xips_str.split(',').filter(|xip| !xip.is_empty()).map(Value::from).collect();
    let mut written_fields_by_record: BTreeMap<String, BTreeMap<String, Vec<String>>> =
        BTreeMap::new();
    for (model, field_to_record_ids) in model_to_field_to_ids {
        for (fname, record_ids) in field_to_record_ids {
            for id_ in record_ids.iter() {
                written_fields_by_record
                    .entry(model.clone())
                    .or_default()
                    .entry(super::shared::id_key(id_))
                    .or_default()
                    .push(fname.clone());
            }
        }
    }
    let written = Value::from_pairs(written_fields_by_record.into_iter().map(
        |(model, fields_by_record)| {
            let fields_by_record = Value::from_pairs(
                fields_by_record.into_iter().map(|(id, fnames)| (id, Value::from_vec(fnames))),
            );
            (model, fields_by_record)
        },
    ));
    let mut snapshot = Object::new();
    snapshot.insert("xmin".into(), Value::from(xmin_str));
    snapshot.insert("xmax".into(), Value::from(xmax_str));
    snapshot.insert("xip_list".into(), Value::from_vec(xip_list));
    snapshot.insert("xip_bitmap".into(), Value::from("")); // Deprecated, always empty.
    snapshot.insert("current_xact_id".into(), current_xact_id);
    let mut version = Object::new();
    version.insert("snapshot".into(), Value::Object(snapshot));
    version.insert("written_fields_by_record".into(), written);
    Ok(Value::Object(version))
}

/// The store version a cursor cache token carries, when it is one (the
/// `from_token` half of [`StoreVersion::ensure_version`]).
pub fn version_from_cache_value(value: &Value) -> Option<SharedStoreVersion> {
    odoo::tokens::from_token::<Mutex<StoreVersion>>(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_env() -> Environment {
        let registry = odoo_orm::registry::Registry::init("test_db_version", Vec::new());
        Environment::detached(Arc::new(registry))
    }

    /// `ensure_version`: one version per cursor, cached.
    #[test]
    fn test_ensure_version_cache() {
        let env = test_env();
        let first = StoreVersion::ensure_version(&env).unwrap();
        let second = StoreVersion::ensure_version(&env).unwrap();
        assert!(Arc::ptr_eq(&first, &second));
        // another cursor carries another version
        let other_env = Environment::null_cursor(Arc::new(
            odoo_orm::registry::Registry::init("test_db_version_other", Vec::new()),
        ));
        let other = StoreVersion::ensure_version(&other_env).unwrap();
        assert!(!Arc::ptr_eq(&first, &other));
        // the cache value is the token of the version
        let cache = env.cr().cache.lock().unwrap();
        let cached = cache.get(VERSION_CACHE_KEY).expect("cached token");
        assert!(odoo::tokens::is_token(cached));
        assert!(version_from_cache_value(cached).is_some());
    }

    /// `mark_field_as_written` + `format_version`: the snapshot parts, the
    /// per-record field lists and the deprecated bitmap.
    #[test]
    fn test_format_version() {
        let mut version = StoreVersion::new(test_env());
        version.mark_field_as_written("discuss.channel", [Id::Db(5), Id::Db(7)], "name");
        version.mark_field_as_written("discuss.channel", [Id::Db(5)], "channel_type");
        version.mark_field_as_written("mail.guest", [Id::Db(3)], "timezone");
        let formatted = format_version("112:115:113,114", Value::Int(115), &version.model_to_field_to_ids).unwrap();
        let snapshot = formatted.get("snapshot").expect("snapshot");
        assert_eq!(snapshot.get("xmin"), Some(&Value::from("112")));
        assert_eq!(snapshot.get("xmax"), Some(&Value::from("115")));
        assert_eq!(snapshot.get("xip_list"), Some(&v!(["113", "114"])));
        assert_eq!(snapshot.get("xip_bitmap"), Some(&Value::from("")));
        assert_eq!(snapshot.get("current_xact_id"), Some(&Value::Int(115)));
        let written = formatted.get("written_fields_by_record").expect("written");
        let channel = written.get("discuss.channel").and_then(Value::as_object).expect("channel");
        // the port's field names iterate sorted (BTreeMap), where the Python
        // default dicts keep insertion order — the client reads the list as a
        // set of names (see the status file)
        assert_eq!(channel.get("5"), Some(&v!(["channel_type", "name"])));
        assert_eq!(channel.get("7"), Some(&v!(["name"])));
        let guest = written.get("mail.guest").and_then(Value::as_object).expect("guest");
        assert_eq!(guest.get("3"), Some(&v!(["timezone"])));
        // an empty xip segment yields an empty list
        let formatted = format_version("1:2:", Value::Null, &BTreeMap::new()).unwrap();
        assert_eq!(formatted.get("snapshot").unwrap().get("xip_list"), Some(&Value::Array(vec![])));
        // a malformed snapshot is an error (Python: the split would unpack
        // wrongly and raise)
        assert!(format_version("112", Value::Null, &BTreeMap::new()).is_err());
    }

    /// The formatted version is computed once and cached in the version.
    #[tokio::test]
    #[ignore = "needs PostgreSQL: get_formatted_version reads pg_current_snapshot()"]
    async fn test_get_formatted_version_queries_the_database() {
        let mut version = StoreVersion::new(test_env());
        version.mark_field_as_written("discuss.channel", [Id::Db(1)], "name");
        let first = version.get_formatted_version().await.unwrap();
        let second = version.get_formatted_version().await.unwrap();
        assert_eq!(first, second);
    }

}
