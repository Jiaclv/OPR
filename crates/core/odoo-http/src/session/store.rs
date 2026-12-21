//! The filesystem session store of `odoo/http/session.py` (unit
//! http-session): the `SessionStore` class.
//!
//! The Python store is a `shelve` shelf (`self.path/<dbm files>`); the port
//! keeps one JSON file per session id under the store path (the layout of
//! the Python 20 store: scattered across 4096 directories named after the
//! first two characters of the sid — docs/HTTP_DESIGN.md §7).

use std::collections::HashSet;
use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use indexmap::IndexMap;
use serde_json::Value as Json;

use odoo::prelude::*;
use odoo_orm::environments::Environment;

use super::{
    is_reserved_key, time_time, token_urlsafe, BASE64_URLSAFE_RE, SESSION_IDENTIFIER_RE,
    SESSION_DELETION_TIMER, STORED_SESSION_BYTES,
};
use super::Session;

/// The filesystem session store (`SessionStore`).
///
/// The Python constructor also takes a `session_cls` (`type[Session]`);
/// there is a single `Session` type in the port, so the attribute is
/// dropped, and the Python `new()` method is renamed
/// [`SessionStore::new_session`] because `new` is the constructor here.
pub struct SessionStore {
    /// The path to the folder used for storing the sessions (`self.path`).
    pub path: PathBuf,
}

/// Why a session file could not be loaded (`get`): the file exists but its
/// content is not valid JSON (`ValueError`), or reading it failed
/// (`OSError`).
enum ReadError {
    Corrupt,
    Io(std::io::Error),
}

impl SessionStore {
    /// `SessionStore(path=None)`.
    ///
    /// :param path: the path to the folder used for storing the sessions.
    ///     If not provided the default temporary directory is used.
    pub fn new(path: Option<&Path>) -> SessionStore {
        let path = match path {
            Some(path) => path.to_path_buf(),
            None => {
                // `os.path.join(tempfile.gettempdir(), 'odoo_session_store')`,
                // `os.makedirs(path, exist_ok=True)`
                let path = std::env::temp_dir().join("odoo_session_store");
                let _ = std::fs::create_dir_all(&path);
                path
            }
        };
        SessionStore { path }
    }

    /// Generate a 86-chars long token with 64 bytes of entropy
    /// (`generate_key`).
    ///
    /// To be secure, random token must have at least 256 bits (32 bytes) of entropy.
    /// Here we decide the use a token of 512 bits (2x32 bytes). The session (and
    /// cookie) will use the full 64-bytes long token. We will also store the first 32
    /// bytes in the `res.device.log` model. In case the `res.device.log` model gets
    /// compromised (e.g. data breach), pirates will not be able to exploit the
    /// session token because they will lack the remaining 32 bytes.
    pub fn generate_key(&self) -> String {
        token_urlsafe(64)
    }

    /// Check if a session identifier has the correct format
    /// (`is_valid_session_id`).
    pub fn is_valid_session_id(&self, sid: &str) -> bool {
        BASE64_URLSAFE_RE.is_match(sid)
    }

    /// Generate a new session (`new`, renamed `new_session` — `new` is the
    /// constructor of the Rust type).
    pub fn new_session(&self) -> Session {
        Session::new(Object::new(), self.generate_key(), true)
    }

    /// Get complete session path (`get_session_path`).
    ///
    /// scatter sessions across 4096 (64^2) directories
    pub fn get_session_path(&self, sid: &str) -> OdooResult<PathBuf> {
        if !self.is_valid_session_id(sid) {
            return Err(OdooError::internal(format!("Invalid session id {sid:?}")));
        }
        let prefix: String = sid.chars().take(2).collect();
        Ok(self.path.join(prefix).join(sid))
    }

    /// Save a session (`save`).
    ///
    /// Perform an atomic save: write a transaction file in the root
    /// directory of the file session store (`tempfile.mkstemp`), then move
    /// it to the correct sub directory (`os.replace`). Like the Python, the
    /// move and the permission change are best effort (`suppress(OSError)`).
    pub fn save(&self, session: &Session) -> OdooResult<()> {
        let session_path = self.get_session_path(session.sid())?;
        // `json.dump(dict(session), f)` — the data keys only, the
        // bookkeeping slots are not part of the dict.
        let data = Value::Object(session.data()).to_json();
        let json = serde_json::to_vec(&data)?;
        let tmp = mkstemp(&self.path)?;
        std::fs::write(&tmp, json)?;
        let moved = (|| -> std::io::Result<()> {
            match std::fs::rename(&tmp, &session_path) {
                Ok(()) => Ok(()),
                Err(err) if err.kind() == ErrorKind::NotFound => {
                    // Ensure directory then retry (`os.mkdir`, one level)
                    let session_dir = session_path
                        .parent()
                        .ok_or_else(|| std::io::Error::new(ErrorKind::Other, "no parent directory"))?;
                    std::fs::create_dir(session_dir)?;
                    std::fs::rename(&tmp, &session_path)
                }
                Err(err) => Err(err),
            }
        })();
        if moved.is_ok() {
            // `os.chmod(session_path, 0o644)` (no-op on Windows)
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(
                    &session_path,
                    std::fs::Permissions::from_mode(0o644),
                );
            }
        }
        Ok(())
    }

    /// Delete a session (`delete`).
    pub fn delete(&self, session: &Session) {
        match self.get_session_path(session.sid()) {
            Ok(session_path) => {
                // `with suppress(OSError): os.unlink(session_path)`
                let _ = std::fs::remove_file(session_path);
            }
            Err(_) => {}
        }
    }

    /// Get a session for the sid (`get`).
    ///
    /// It returns a new session (with a new sid, not matter `keep_sid`)
    /// in case the input sid is invalid.
    ///
    /// It returns a new session (with a same or new sid depending on
    /// `keep_sid`) in case the sid is valid but that the session wasn't
    /// found on disk.
    pub fn get(&self, sid: &str, keep_sid: bool) -> Session {
        if !self.is_valid_session_id(sid) {
            return self.new_session();
        }

        match self.read_session_file(sid) {
            Ok((data, version)) => {
                let mut session = Session::new(data, sid, false);
                session.set_version(version);
                session
            }
            Err(ReadError::Corrupt) => {
                log::debug!(target: "odoo.http", "Could not load session data. Use empty session.");
                // The session file exists on the filesystem (the sid must be retained)
                Session::new(Object::new(), sid, false)
            }
            Err(ReadError::Io(err)) => {
                if keep_sid {
                    log::debug!(target: "odoo.http", "Could not load session from disk. Use empty session: {err}");
                    Session::new(Object::new(), sid, false)
                } else {
                    log::debug!(target: "odoo.http", "Could not load session from disk. Use new session: {err}");
                    self.new_session()
                }
            }
        }
    }

    /// Open and decode the file of a sid: the data dict and the file
    /// version (the `(mtime_ns, inode)` of the open file, `open+fstat`
    /// instead of `stat` for close-to-open consistency).
    fn read_session_file(&self, sid: &str) -> Result<(Object, Option<(i64, i64)>), ReadError> {
        let path = self
            .get_session_path(sid)
            .map_err(|_| ReadError::Io(std::io::Error::new(ErrorKind::InvalidInput, sid)))?;
        let mut file = File::open(&path).map_err(ReadError::Io)?;
        let mut content = String::new();
        file.read_to_string(&mut content).map_err(ReadError::Io)?;
        let metadata = file.metadata().map_err(ReadError::Io)?;
        let data: Json = serde_json::from_str(&content).map_err(|_| ReadError::Corrupt)?;
        let value = Value::from_json(data);
        let object = value.as_object().cloned().ok_or(ReadError::Corrupt)?;
        let object = filter_reserved(object);
        Ok((object, file_version(&metadata)))
    }

    /// Rotate the session sid (`rotate`).
    ///
    /// With a soft rotation, things like the CSRF token will still work. It's
    /// used for rotating the session in a way that half the bytes remain to
    /// identify the user and the other half to authenticate the user.
    ///
    /// Meanwhile with a hard rotation the entire session id is changed, which
    /// is useful in cases such as logging the user out.
    pub async fn rotate(
        &self,
        session: &mut Session,
        env: Option<&Environment>,
        soft: bool,
    ) -> OdooResult<()> {
        if soft {
            // Multiple network requests can occur at the same time, all using the old session.
            // We don't want to create a new session for each request, it's better to reference the one already made.
            let static_part: String = session.sid().chars().take(STORED_SESSION_BYTES).collect();
            let recent_session = self.get(session.sid(), false);
            if let Some(next_sid) = recent_session.get("next_sid").and_then(Value::as_str) {
                // A new session has already been saved on disk by a concurrent request,
                // the save_session is going to simply use session.sid to set a new cookie.
                session.set_sid(next_sid.to_string());
                return Ok(());
            }
            let tail: String = self.generate_key().chars().skip(STORED_SESSION_BYTES).collect();
            let next_sid = format!("{static_part}{tail}");
            session.set("next_sid", next_sid.clone());
            session.set("deletion_time", Value::from(time_time() + SESSION_DELETION_TIMER as f64));
            self.save(session)?;
            // Now prepare the new session
            session.set("gc_previous_sessions", true);
            session.set_sid(next_sid);
            session.remove("deletion_time")?;
            session.remove("next_sid")?;
        } else {
            self.delete(session);
            session.set_sid(self.generate_key());
            // Python: `_logger.info('Session rotated: %s -> %s', ...)` from the
            // `threading.current_thread().req_ident` thread global — dropped,
            // the port has no thread globals (see the status file).
        }
        if session.uid().is_truthy() {
            let env = env.ok_or_else(|| OdooError::internal("saving this session requires an environment"))?;
            super::update_session_token(session, env).await?;
        }
        session.set_should_rotate(false);
        session.set("create_time", Value::from(time_time()));
        self.save(session)
    }

    /// Remove expired session files older than the given lifetime
    /// (`vacuum`).
    pub fn vacuum(&self, max_lifetime: f64) {
        let threshold = time_time() - max_lifetime;
        let Ok(buckets) = std::fs::read_dir(&self.path) else {
            return;
        };
        for bucket in buckets.flatten() {
            let Ok(files) = std::fs::read_dir(bucket.path()) else {
                continue;
            };
            for file in files.flatten() {
                let Ok(metadata) = file.metadata() else {
                    continue;
                };
                let Ok(modified) = metadata.modified() else {
                    continue;
                };
                let mtime = modified
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs_f64();
                if mtime < threshold {
                    // `with suppress(OSError): os.unlink(path)`
                    let _ = std::fs::remove_file(file.path());
                }
            }
        }
    }

    /// The identifiers which are not present on the filesystem
    /// (`get_missing_session_identifiers`).
    ///
    /// :param identifiers: session identifiers whose file existence must be checked
    ///                     identifiers are a part session sid (first 42 chars)
    /// :return: the identifiers which are not present on the filesystem
    ///
    /// There are a lot of session files.
    /// Use the param ``identifiers`` to select the necessary directories.
    /// In the worst case, we have 4096 directories (64^2).
    pub fn get_missing_session_identifiers<'a>(
        &self,
        identifiers: impl IntoIterator<Item = &'a str>,
    ) -> HashSet<String> {
        let mut identifiers: HashSet<String> =
            identifiers.into_iter().map(str::to_string).collect();
        let directories: HashSet<PathBuf> = identifiers
            .iter()
            .map(|identifier| {
                // `os.path.normpath(os.path.join(self.path, identifier[:2]))`
                let prefix: String = identifier.chars().take(2).collect();
                self.path.join(prefix)
            })
            .collect();
        // Remove the identifiers for which a file is present on the filesystem.
        for directory in directories {
            if let Ok(session_files) = std::fs::read_dir(directory) {
                let present: HashSet<String> = session_files
                    .flatten()
                    .filter_map(|entry| entry.file_name().into_string().ok())
                    .map(|name| name.chars().take(42).collect::<String>())
                    .collect();
                identifiers.retain(|identifier| !present.contains(identifier));
            }
        }
        identifiers
    }

    /// Delete session files matching identifiers within the session store
    /// (`delete_from_identifiers`).
    pub fn delete_from_identifiers<'a>(&self, identifiers: impl IntoIterator<Item = &'a str>) {
        let mut files_to_unlink = Vec::new();
        for identifier in identifiers {
            // Avoid to remove a session if it does not match an identifier.
            // This prevent malicious user to delete sessions from a different
            // database by specifying a custom ``res.device.log``.
            if !SESSION_IDENTIFIER_RE.is_match(identifier) {
                continue;
            }
            let prefix: String = identifier.chars().take(2).collect();
            let normalized_path = self.path.join(prefix).join(format!("{identifier}*"));
            if normalized_path.starts_with(&self.path) {
                // `glob.glob(normalized_path)`: the names starting with the
                // identifier, in the bucket directory
                if let Some(directory) = normalized_path.parent() {
                    if let Ok(entries) = std::fs::read_dir(directory) {
                        for entry in entries.flatten() {
                            if let Some(name) = entry.file_name().to_str() {
                                if name.starts_with(identifier) {
                                    files_to_unlink.push(entry.path());
                                }
                            }
                        }
                    }
                }
            }
        }
        for path in files_to_unlink {
            // `with suppress(OSError): os.unlink(fn)`
            let _ = std::fs::remove_file(path);
        }
    }

    /// Delete old sessions based on expiration and cleanup flag value
    /// (`delete_old_sessions`).
    pub fn delete_old_sessions(&self, session: &mut Session) -> OdooResult<()> {
        if session.contains("gc_previous_sessions") {
            let create_time =
                session.get("create_time").and_then(Value::to_f64).unwrap_or(f64::INFINITY);
            if create_time + (SESSION_DELETION_TIMER as f64) < time_time() {
                let prefix: String = session.sid().chars().take(STORED_SESSION_BYTES).collect();
                self.delete_from_identifiers([prefix.as_str()]);
                session.remove("gc_previous_sessions")?;
                self.save(session)?;
            }
        }
        Ok(())
    }

    /// Get the latest version of each session, keyed by the given sid
    /// (`refresh`).
    ///
    /// A rotated session is replaced by its latest successor (``next_sid``).
    /// Sessions that are deleted or expired (``deletion_time``) are left out.
    /// Old rotated sessions are garbage collected (`delete_old_sessions`).
    ///
    /// A session is only loaded again when its file changed since it was
    /// loaded, else the given session itself is returned.
    pub fn refresh(
        &self,
        sessions: impl IntoIterator<Item = Session>,
    ) -> OdooResult<IndexMap<String, Session>> {
        let now = time_time();
        let mut refreshed_by_sid = IndexMap::new();
        for mut session in sessions {
            let sid = session.sid().to_string();
            if refreshed_by_sid.contains_key(&sid) {
                continue;
            }
            session = match self.reload_if_changed(&sid, session) {
                Some(session) => session,
                // session no longer exists
                None => continue,
            };
            while session.get("next_sid").is_some_and(Value::is_truthy) {
                let next_sid =
                    session.get("next_sid").and_then(Value::as_str).unwrap_or_default().to_string();
                session = self.get(&next_sid, false);
            }
            // session has just been deleted from disk
            if session.is_new() {
                continue;
            }
            self.delete_old_sessions(&mut session)?;
            if session.get("deletion_time").and_then(Value::to_f64).unwrap_or(f64::INFINITY) > now {
                refreshed_by_sid.insert(sid, session);
            }
        }
        Ok(refreshed_by_sid)
    }

    /// The staleness check of `refresh`: open the file of the sid and
    /// compare its version with the one the session was loaded with,
    /// returning the fresh session (the same one when unchanged, `None`
    /// when the file is gone).
    fn reload_if_changed(&self, sid: &str, session: Session) -> Option<Session> {
        // open+fstat instead of stat: close to open consistency.
        // NFS clients cache file attributes (acregmin/acregmax)
        // which could hide a delete from another node sharing
        // `session_dir`. Opening forces a revalidation.
        let file = File::open(self.get_session_path(sid).ok()?).ok()?;
        let metadata = file.metadata().ok()?;
        let version = file_version(&metadata);
        if session.version() != version {
            // ``save`` always writes a new file (mkstemp+os.replace),
            // the inode tiebreaks two writes on the same mtime.
            Some(self.get(sid, false))
        } else {
            Some(session)
        }
    }
}

/// Drop the bookkeeping keys of a freshly loaded file (defensive: the store
/// never writes them, see [`is_reserved_key`]).
fn filter_reserved(mut object: Object) -> Object {
    object.retain(|key, _| !is_reserved_key(key));
    object
}

/// The `(mtime_ns, inode)` of a file, the `version` of a loaded session.
///
/// Windows has no portable inode in `std` (the mtime alone keys the check,
/// `save` always writing a new file); a pre-epoch mtime gives `None`, like
/// a file Python cannot `fstat`.
fn file_version(metadata: &std::fs::Metadata) -> Option<(i64, i64)> {
    let mtime_ns = metadata
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_nanos() as i64;
    #[cfg(unix)]
    let inode = {
        use std::os::unix::fs::MetadataExt;
        metadata.ino() as i64
    };
    #[cfg(not(unix))]
    let inode = 0;
    Some((mtime_ns, inode))
}

/// `tempfile.mkstemp(suffix='.__tx_sess__', dir=self.path)`: create a
/// uniquely-named file in the store root, atomically (O_CREAT | O_EXCL).
fn mkstemp(dir: &Path) -> std::io::Result<PathBuf> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    for _ in 0..64 {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let counter = COUNTER.fetch_add(1, Ordering::Relaxed);
        let candidate = dir.join(format!("tmp{nanos:x}{counter:x}.__tx_sess__"));
        match OpenOptions::new().write(true).create_new(true).open(&candidate) {
            Ok(_) => return Ok(candidate),
            Err(err) if err.kind() == ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(err),
        }
    }
    Err(std::io::Error::new(ErrorKind::AlreadyExists, "mkstemp: no free name"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU64;
    use crate::session::SESSION_LIFETIME;

    /// A scratch store directory under the system temp dir
    /// (`tempfile::tempdir` stand-in), removed on drop.
    struct TempStore {
        pub store: SessionStore,
        path: PathBuf,
    }

    static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

    impl TempStore {
        fn new() -> TempStore {
            let id = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path =
                std::env::temp_dir().join(format!("odoo_http_session_test_{}_{}", std::process::id(), id));
            std::fs::create_dir_all(&path).unwrap();
            TempStore { store: SessionStore::new(Some(&path)), path }
        }
    }

    impl Drop for TempStore {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    /// An identifier of 42 characters, and the sid it belongs to.
    fn identifier(n: u8) -> String {
        format!("id{}{}", n, "-".repeat(39))
    }

    fn sid_for(identifier: &str) -> String {
        format!("{identifier}{}", "x".repeat(44))
    }

    /// `generate_key`: 86 urlsafe characters (the format of
    /// `is_valid_session_id`).
    #[test]
    fn test_generate_key() {
        let temp = TempStore::new();
        for _ in 0..16 {
            let key = temp.store.generate_key();
            assert_eq!(key.len(), 86, "{key}");
            assert!(temp.store.is_valid_session_id(&key), "{key}");
        }
    }

    /// `is_valid_session_id`: 84..86 urlsafe characters, nothing else.
    #[test]
    fn test_is_valid_session_id() {
        let temp = TempStore::new();
        assert!(temp.store.is_valid_session_id(&"a".repeat(84)));
        assert!(temp.store.is_valid_session_id(&"a".repeat(85)));
        assert!(temp.store.is_valid_session_id(&"-_".repeat(43)));
        assert!(!temp.store.is_valid_session_id("short"));
        assert!(!temp.store.is_valid_session_id(&"a".repeat(87)));
        assert!(!temp.store.is_valid_session_id(&"a+".repeat(43)));
        assert!(!temp.store.is_valid_session_id(&"a=".repeat(43)));
        assert!(!temp.store.is_valid_session_id(""));
        // the 42-char session identifier alone is not a sid
        assert!(!temp.store.is_valid_session_id(&identifier(1)));
    }

    /// `new_session`: a valid fresh sid, `is_new` set.
    #[test]
    fn test_new_session() {
        let temp = TempStore::new();
        let session = temp.store.new_session();
        assert!(temp.store.is_valid_session_id(session.sid()));
        assert!(session.is_new());
        assert!(session.is_empty());
        assert!(!session.is_dirty());
    }

    /// `save` + `get`: the data round trip, the version stamped.
    #[test]
    fn test_save_and_get_round_trip() {
        let temp = TempStore::new();
        let mut session = temp.store.new_session();
        session.set_uid(42);
        session.set_db("mydb");
        session.set("context", v!({"lang": "fr_FR"}));
        session.set_is_dirty(false);

        temp.store.save(&session).unwrap();
        let path = temp.store.get_session_path(session.sid()).unwrap();
        assert!(path.exists());
        // scattered across the two-char bucket directories
        let prefix: String = session.sid().chars().take(2).collect();
        assert_eq!(path.parent().unwrap().file_name().unwrap().to_str(), Some(prefix.as_str()));

        let loaded = temp.store.get(session.sid(), false);
        assert_eq!(loaded.sid(), session.sid());
        assert!(!loaded.is_new());
        assert_eq!(loaded.uid().to_i64(), Some(42));
        assert_eq!(loaded.db().as_str(), Some("mydb"));
        assert_eq!(loaded.get("context").and_then(|v| v.get("lang")).and_then(Value::as_str), Some("fr_FR"));
        assert!(loaded.version().is_some());
    }

    /// The stored file holds the data keys only, no bookkeeping key.
    #[test]
    fn test_save_stores_data_keys_only() {
        let temp = TempStore::new();
        let session = temp.store.new_session();
        temp.store.save(&session).unwrap();
        let content = std::fs::read_to_string(temp.store.get_session_path(session.sid()).unwrap()).unwrap();
        let json: Json = serde_json::from_str(&content).unwrap();
        for key in json.as_object().unwrap().keys() {
            assert!(!is_reserved_key(key), "bookkeeping key {key:?} leaked to disk");
        }
    }

    /// `get` on a missing sid: a same-sid empty session with `keep_sid`,
    /// a new sid without; an invalid sid always gives a new session.
    #[test]
    fn test_get_missing() {
        let temp = TempStore::new();
        let sid = sid_for(&identifier(1));

        let kept = temp.store.get(&sid, true);
        assert_eq!(kept.sid(), sid);
        assert!(!kept.is_new());
        assert!(kept.is_empty());

        let fresh = temp.store.get(&sid, false);
        assert_ne!(fresh.sid(), sid);
        assert!(fresh.is_new());

        let invalid = temp.store.get("invalid_sid", true);
        assert!(temp.store.is_valid_session_id(invalid.sid()));
        assert!(invalid.is_new());
    }

    /// A corrupt file: empty session with the same sid (the sid is
    /// retained), like the Python `ValueError` branch.
    #[test]
    fn test_get_corrupt() {
        let temp = TempStore::new();
        let sid = sid_for(&identifier(2));
        let path = temp.store.get_session_path(&sid).unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "not json {{{").unwrap();

        let session = temp.store.get(&sid, false);
        assert_eq!(session.sid(), sid);
        assert!(session.is_empty());
        assert!(!session.is_new());
        assert_eq!(session.version(), None);
    }

    /// `delete` removes the file (and stays silent when it is gone).
    #[test]
    fn test_delete() {
        let temp = TempStore::new();
        let session = temp.store.new_session();
        temp.store.save(&session).unwrap();
        let path = temp.store.get_session_path(session.sid()).unwrap();
        assert!(path.exists());
        temp.store.delete(&session);
        assert!(!path.exists());
        // suppressing the missing-file error
        temp.store.delete(&session);
    }

    /// `get_session_path` rejects invalid sids (`ValueError`).
    #[test]
    fn test_get_session_path_invalid() {
        let temp = TempStore::new();
        assert!(temp.store.get_session_path("bad").is_err());
    }

    /// `rotate` with `soft=False`: a brand new sid, the old file deleted,
    /// `create_time` refreshed.
    #[tokio::test]
    async fn test_rotate_hard() {
        let temp = TempStore::new();
        let mut session = temp.store.new_session();
        let old_sid = session.sid().to_string();
        temp.store.save(&session).unwrap();

        temp.store.rotate(&mut session, None, false).await.unwrap();
        assert_ne!(session.sid(), old_sid);
        assert!(!session.should_rotate());
        assert!(!session.get("create_time").unwrap().is_null());
        assert!(!temp.store.get_session_path(&old_sid).unwrap().exists());
        assert!(temp.store.get_session_path(session.sid()).unwrap().exists());
    }

    /// `rotate` with `soft=True`: the first 42 bytes are kept, the old
    /// session file becomes the tombstone (`next_sid`, `deletion_time`),
    /// the new session carries `gc_previous_sessions`.
    #[tokio::test]
    async fn test_rotate_soft() {
        let temp = TempStore::new();
        let mut session = temp.store.new_session();
        let old_sid = session.sid().to_string();
        temp.store.save(&session).unwrap();

        temp.store.rotate(&mut session, None, true).await.unwrap();
        let new_sid = session.sid().to_string();
        assert_ne!(new_sid, old_sid);
        assert_eq!(old_sid.chars().take(STORED_SESSION_BYTES).collect::<String>(),
            new_sid.chars().take(STORED_SESSION_BYTES).collect::<String>());
        // the new session: prepared for the next GC, no rotation markers
        assert!(!session.contains("next_sid"));
        assert!(!session.contains("deletion_time"));
        assert_eq!(session.get("gc_previous_sessions"), Some(&Value::from(true)));

        // the old session on disk: the tombstone pointing at the new sid
        let tombstone = temp.store.get(&old_sid, true);
        assert_eq!(tombstone.get("next_sid").and_then(Value::as_str), Some(new_sid.as_str()));
        assert!(tombstone.get("deletion_time").is_some_and(Value::is_number));
    }

    /// The soft-rotate short cut: a session whose on-disk file already has
    /// a `next_sid` adopts it and returns early.
    #[tokio::test]
    async fn test_rotate_soft_adopts_next_sid() {
        let temp = TempStore::new();
        let mut session = temp.store.new_session();
        let old_sid = session.sid().to_string();

        // plant a tombstone with a next_sid
        let tail: String = "y".repeat(44);
        let next_sid = format!("{}{}", old_sid.chars().take(STORED_SESSION_BYTES).collect::<String>(), tail);
        let mut tombstone = Session::new(Object::new(), old_sid.clone(), false);
        tombstone.set("next_sid", next_sid.clone());
        tombstone.set("deletion_time", Value::from(time_time() + SESSION_DELETION_TIMER as f64));
        temp.store.save(&tombstone).unwrap();

        temp.store.rotate(&mut session, None, true).await.unwrap();
        assert_eq!(session.sid(), next_sid);
        // early return: the session was not re-saved as a fresh one
        assert!(!session.contains("gc_previous_sessions"));
    }

    /// `delete_old_sessions`: garbage collects the tombstoned predecessors
    /// after the deletion timer, and clears the flag. The session's own
    /// (freshly re-saved) file survives the identifier glob.
    #[tokio::test]
    async fn test_delete_old_sessions() {
        let temp = TempStore::new();
        let mut session = temp.store.new_session();
        let old_prefix: String = session.sid().chars().take(STORED_SESSION_BYTES).collect();
        let planted_sid = format!("{old_prefix}{}", "z".repeat(44));

        session.set("gc_previous_sessions", true);
        // `session['create_time'] + SESSION_DELETION_TIMER < time.time()`
        session.set("create_time", Value::from(time_time() - (SESSION_DELETION_TIMER + 60) as f64));

        store_old_session_for_test(&temp.store, &planted_sid);
        temp.store.delete_old_sessions(&mut session).unwrap();
        assert!(!session.contains("gc_previous_sessions"));
        // the predecessor file of the same identifier is gone, the freshly
        // saved session file is the only one left under the prefix
        let files = files_for_test(&temp.store, &old_prefix);
        assert_eq!(files, vec![temp.store.get_session_path(session.sid()).unwrap()], "{files:?}");
        assert!(!files.contains(&temp.store.get_session_path(&planted_sid).unwrap()));
    }

    /// `delete_old_sessions` leaves everything alone before the timer.
    #[test]
    fn test_delete_old_sessions_not_due() {
        let temp = TempStore::new();
        let mut session = temp.store.new_session();
        session.set("gc_previous_sessions", true);
        session.set("create_time", Value::from(time_time()));
        temp.store.delete_old_sessions(&mut session).unwrap();
        assert!(session.contains("gc_previous_sessions"));
    }

    /// `vacuum` removes the files older than the lifetime.
    #[test]
    fn test_vacuum() {
        let temp = TempStore::new();
        let session = temp.store.new_session();
        temp.store.save(&session).unwrap();

        // nothing older than one week
        temp.store.vacuum(SESSION_LIFETIME as f64);
        assert!(temp.store.get_session_path(session.sid()).unwrap().exists());

        // a negative lifetime puts the threshold in the future: everything goes
        temp.store.vacuum(-1.0e12);
        assert!(!temp.store.get_session_path(session.sid()).unwrap().exists());
    }

    /// `get_missing_session_identifiers`: only the identifiers without a
    /// file on disk.
    #[test]
    fn test_get_missing_session_identifiers() {
        let temp = TempStore::new();
        let present = sid_for(&identifier(1));
        let session = Session::new(Object::new(), present.clone(), false);
        temp.store.save(&session).unwrap();
        let absent = identifier(2);

        let missing =
            temp.store.get_missing_session_identifiers([identifier(1).as_str(), absent.as_str()]);
        assert!(!missing.contains(&identifier(1)));
        assert!(missing.contains(&absent));
    }

    /// `delete_from_identifiers`: the files of valid identifiers are
    /// removed, invalid identifiers are ignored.
    #[test]
    fn test_delete_from_identifiers() {
        let temp = TempStore::new();
        let sid1 = sid_for(&identifier(3));
        let sid2 = sid_for(&identifier(4));
        temp.store.save(&Session::new(Object::new(), sid1.clone(), false)).unwrap();
        temp.store.save(&Session::new(Object::new(), sid2.clone(), false)).unwrap();

        temp.store.delete_from_identifiers([identifier(3).as_str(), "bad", "x".repeat(43).as_str()]);
        assert!(!temp.store.get_session_path(&sid1).unwrap().exists());
        assert!(temp.store.get_session_path(&sid2).unwrap().exists());
    }

    /// `refresh`: an unchanged session is returned as is, a changed one is
    /// reloaded, a deleted one is left out, and a rotated session is
    /// replaced by its successor.
    #[tokio::test]
    async fn test_refresh() {
        let temp = TempStore::new();

        // unchanged: loaded, then never written again
        let mut stable = temp.store.new_session();
        stable.set_uid(7);
        temp.store.save(&stable).unwrap();
        let stable_loaded = temp.store.get(stable.sid(), false);

        // changed: loaded, then written again before the refresh
        let mut changed = temp.store.new_session();
        changed.set_uid(1);
        temp.store.save(&changed).unwrap();
        let changed_loaded = temp.store.get(changed.sid(), false);
        let mut changed_newer = temp.store.get(changed.sid(), false);
        changed_newer.set_uid(2);
        temp.store.save(&changed_newer).unwrap();

        // rotated: the session the caller holds is the old (tombstoned) one,
        // refresh follows the next_sid chain to the successor
        let mut rotated = temp.store.new_session();
        let rotated_sid = rotated.sid().to_string();
        temp.store.rotate(&mut rotated, None, true).await.unwrap();
        let successor_sid = rotated.sid().to_string();
        let rotated_loaded = temp.store.get(&rotated_sid, false);
        let successor = temp.store.get(&successor_sid, false);

        // deleted: a sid with no file
        let deleted_sid = temp.store.new_session().sid().to_string();

        let refreshed = temp
            .store
            .refresh(vec![
                stable_loaded,
                changed_loaded,
                rotated_loaded,
                Session::new(Object::new(), deleted_sid.clone(), false),
            ])
            .unwrap();
        assert_eq!(refreshed.len(), 3);
        // unchanged: the very same content, keyed by the original sid
        let stable_back = refreshed.get(stable.sid()).unwrap();
        assert_eq!(stable_back.uid().to_i64(), Some(7));
        // changed: reloaded, the newest content is visible
        let changed_back = refreshed.get(changed.sid()).unwrap();
        assert_eq!(changed_back.uid().to_i64(), Some(2));
        // rotated: keyed by the original sid, holding the successor
        let rotated_back = refreshed.get(&rotated_sid).unwrap();
        assert_eq!(rotated_back.sid(), successor_sid);
        assert_eq!(successor.uid(), rotated_back.uid());
        // deleted: left out
        assert!(!refreshed.contains_key(&deleted_sid));
    }

    /// Test helper: plant a predecessor session file with the given sid
    /// (as a soft rotation would have left it).
    fn store_old_session_for_test(store: &SessionStore, sid: &str) {
        let mut old = Session::new(Object::new(), sid, false);
        old.set("deletion_time", Value::from(time_time() - 10.0));
        store.save(&old).unwrap();
    }

    /// Test helper: the files of the store whose name starts with the
    /// identifier.
    fn files_for_test(store: &SessionStore, identifier: &str) -> Vec<PathBuf> {
        let mut found = Vec::new();
        let Ok(buckets) = std::fs::read_dir(&store.path) else {
            return found;
        };
        for bucket in buckets.flatten() {
            let Ok(files) = std::fs::read_dir(bucket.path()) else {
                continue;
            };
            for file in files.flatten() {
                if let Some(name) = file.file_name().to_str() {
                    if name.starts_with(identifier) {
                        found.push(file.path());
                    }
                }
            }
        }
        found
    }
}
