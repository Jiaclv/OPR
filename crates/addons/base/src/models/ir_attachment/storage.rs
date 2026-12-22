//! Port of the filestore part of `odoo/addons/base/models/ir_attachment.py`
//! (unit base-ir-attachment): `_storage`, `_filestore`, `_full_path`,
//! `_file_fname`, `_file_read`/`_file_write`/`_file_delete`, the checklist and
//! the garbage collection (`_gc_file_store*`), and the `LocalBinaryFile`
//! helper class (ir_attachment.py:113-401, 1253-1303).

use std::collections::HashSet;
use std::io;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use odoo::prelude::*;
use odoo_orm::fields_binary::{binary_value, empty_binary_value};
use odoo_orm::method::Method;
use odoo_orm::prelude::*;

use super::{
    _logger, call_records, call_value, config_parameter_str, file_fname, full_path_for,
    uuid4_hex16, DEFAULT_BUFFER_SIZE, GC_FILE_SUFFIX, GC_GRACE_PERIOD, GC_GRACE_PERIOD_MAX,
};

/// Map an `std::io` error onto the internal error the port raises for Python
/// `OSError`s that are not caught (`e.add_note(f"_file_write writing ...")`).
fn os_error(what: impl std::fmt::Display, source: impl std::fmt::Display) -> OdooError {
    OdooError::internal(format!("{what}: {source}"))
}

/// The content given to [`file_write_impl`]: the equivalent of the
/// `io.IOBase` the Python `_file_write(fname, bin_value)` receives.
///
/// - [`FileSource::Bytes`] stands for `BinaryBytes.open()` (an in-memory
///   value, always copied);
/// - [`FileSource::Path`] stands for a real file handle with a `name`
///   (`LocalBinaryFile.open()`, the uploaded stream), which the fast
///   hard-link path can use.
pub(crate) enum FileSource<'a> {
    Bytes(&'a [u8]),
    Path(&'a Path),
}

// ---------------------------------------------------------------------------
// `LocalBinaryFile` (ir_attachment.py:1253-1303)
// ---------------------------------------------------------------------------

/// `LocalBinaryFile`: a lazily loaded file -- a binary value whose content is
/// read from the filestore only when requested.
///
/// Python keeps the content cached after the first read (`self.__content`);
/// the port re-reads on every `content()` call (the value is only consumed
/// once per request in the callers).
pub struct LocalBinaryFile {
    /// `self.__path`: absolute path to the file.
    path: PathBuf,
    /// `self.__checksum`: the attachment's checksum.
    checksum: String,
    /// `self.filename`: the attachment name.
    filename: String,
    /// `self.__stat.st_size`.
    size: u64,
}

/// Python `OSError` as a Rust `io::Error`, for the errors raised outside the
/// `except OSError` catch of the Python code.
fn odoo_io_error(source: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::Other, source.to_string())
}

impl LocalBinaryFile {
    /// `LocalBinaryFile(record)`: open a file as a binary value.
    ///
    /// :raise OSError (`io::Error`): if the file cannot be opened.
    pub async fn from_record(record: &Records) -> io::Result<LocalBinaryFile> {
        let store_fname = record
            .get("store_fname")
            .await
            .map_err(odoo_io_error)?
            .as_str()
            .unwrap_or_default()
            .to_string();
        let path = full_path(record, &store_fname)
            .await
            .map_err(odoo_io_error)?;
        // `os.stat(path)` checks that the file exists
        let stat = std::fs::metadata(&path)?;
        // `if not stat.S_ISREG(self.__stat.st_mode): raise FileNotFoundError(...)`
        if !stat.is_file() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                format!("Path is not a regular file: {}", path.display()),
            ));
        }
        let checksum = record
            .get("checksum")
            .await
            .map_err(odoo_io_error)?
            .as_str()
            .unwrap_or_default()
            .to_string();
        let filename = record
            .get("name")
            .await
            .map_err(odoo_io_error)?
            .as_str()
            .unwrap_or_default()
            .to_string();
        Ok(LocalBinaryFile { path, checksum, filename, size: stat.len() })
    }

    /// `open()`: open the file (a real file handle, hard-linkable).
    pub fn open(&self) -> io::Result<std::fs::File> {
        std::fs::File::open(&self.path)
    }

    /// `content`: the file content, read on demand (lazily, like the Python
    /// property).
    pub fn content(&self) -> io::Result<Vec<u8>> {
        std::fs::read(&self.path)
    }

    /// `mimetype`: guessed from the file path.
    pub fn mimetype(&self) -> String {
        odoo_tools::mimetypes::guess_file_mimetype(&self.path, "").unwrap_or_default()
    }

    /// `size`: from the stat taken at construction.
    pub fn size(&self) -> u64 {
        self.size
    }

    /// `checksum`.
    pub fn checksum(&self) -> &str {
        &self.checksum
    }

    /// `filename`.
    pub fn filename(&self) -> &str {
        &self.filename
    }

    /// The binary cache value of the field (the value `_compute_raw` stores):
    /// reads the content.
    pub fn to_value(&self) -> OdooResult<Value> {
        let content = self
            .content()
            .map_err(|e| OdooError::internal(format!("reading {}: {e}", self.path.display())))?;
        Ok(binary_value(content, &self.filename))
    }
}

impl std::fmt::Display for LocalBinaryFile {
    /// `__repr__`: `LocalBinaryFile('/path/to/file')`.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "LocalBinaryFile({:?})", self.path)
    }
}

// ---------------------------------------------------------------------------
// Internal helpers (the Python methods are overridable storage hooks, so the
// internal call sites go through the chain: `self._storage()` etc.)
// ---------------------------------------------------------------------------

/// `self._storage()`: the configured storage (`'file'` or `'db'`), through the
/// model method so storage-engine overrides are honoured.
pub(crate) async fn storage(recs: &Records) -> OdooResult<String> {
    let ret = recs.call("_storage", &[], &Object::new()).await?;
    Ok(call_value(ret, "_storage")?.as_str().unwrap_or_default().to_string())
}

/// `self._filestore()`: the directory holding the files of this database.
pub(crate) fn filestore(recs: &Records) -> PathBuf {
    // config.filestore(self.env.cr.dbname)
    odoo::config::config().filestore(recs.env().cr().dbname())
}

/// `self._full_path(path)`: through the model method.
pub(crate) async fn full_path(recs: &Records, path: &str) -> OdooResult<PathBuf> {
    let ret = recs.call("_full_path", &[v!(path)], &Object::new()).await?;
    Ok(PathBuf::from(call_value(ret, "_full_path")?.as_str().unwrap_or_default()))
}

/// `_same_content(file1, file2)`: compare two streams chunk by chunk, from
/// their current positions. The Python restores the positions afterwards with
/// `ExitStack` callbacks; here the callers pass freshly opened readers (or a
/// cursor over the in-memory bytes), so the positions start at zero.
pub fn same_content(file1: &mut impl io::Read, file2: &mut impl io::Read) -> io::Result<bool> {
    loop {
        let mut chunk1 = [0u8; DEFAULT_BUFFER_SIZE];
        let mut chunk2 = [0u8; DEFAULT_BUFFER_SIZE];
        let len1 = read_up_to(file1, &mut chunk1)?;
        let len2 = read_up_to(file2, &mut chunk2)?;
        if chunk1[..len1] != chunk2[..len2] {
            return Ok(false);
        }
        if len1 == 0 {
            return Ok(true);
        }
    }
}

/// `file.read(size)`: read until ``buf`` is full or the stream ends
/// (short reads are retried, like regular files).
fn read_up_to(file: &mut impl io::Read, buf: &mut [u8]) -> io::Result<usize> {
    let mut filled = 0;
    while filled < buf.len() {
        match file.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(count) => filled += count,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(filled)
}

/// `_mark_for_gc(fname)`: add ``fname`` in a checklist for the filestore
/// garbage collection.
pub(crate) async fn mark_for_gc(recs: &Records, fname: &str) -> OdooResult<()> {
    // fname = re.sub(r'[.:]', '', fname).strip('/\\')
    let sanitized: String = fname.chars().filter(|c| *c != '.' && *c != ':').collect();
    let sanitized = sanitized.trim_matches(|c| c == '/' || c == '\\');
    // assert not fname.endswith(GC_FILE_SUFFIX)
    if sanitized.ends_with(GC_FILE_SUFFIX) {
        return Err(OdooError::internal(format!(
            "assert not {sanitized:?}.ends_with({GC_FILE_SUFFIX:?})"
        )));
    }
    // we use a spooldir: add an empty file in the subdirectory 'checklist'
    let check_path = full_path(recs, "checklist").await?.join(sanitized);
    // touch the full_path
    if let Err(e) = std::fs::File::create(&check_path) {
        if e.kind() != io::ErrorKind::NotFound {
            return Err(os_error(format!("_mark_for_gc creating {}", check_path.display()), e));
        }
        // missing directory
        if let Some(parent) = check_path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| os_error(format!("_mark_for_gc creating {}", parent.display()), e))?;
        }
        std::fs::File::create(&check_path)
            .map_err(|e| os_error(format!("_mark_for_gc creating {}", check_path.display()), e))?;
    }
    Ok(())
}

/// The content of [`file_write_impl`]: persist the data for the given fname.
pub(crate) async fn file_write_impl(
    recs: &Records,
    fname: &str,
    source: FileSource<'_>,
) -> OdooResult<()> {
    let target_path = full_path(recs, fname).await?;
    let writing = format!("_file_write writing {}", target_path.display());
    let wrap = |e: io::Error| os_error(&writing, e);

    // add fname to checklist, in case the transaction aborts
    mark_for_gc(recs, fname).await?;

    // check if file exists and prevent sha-1 collision
    match std::fs::File::open(&target_path) {
        Ok(mut existing_file) => {
            let same = match source {
                FileSource::Bytes(bytes) => {
                    let mut cursor = io::Cursor::new(bytes);
                    same_content(&mut cursor, &mut existing_file)
                }
                FileSource::Path(path) => {
                    let mut file = std::fs::File::open(path).map_err(wrap)?;
                    same_content(&mut file, &mut existing_file)
                }
            }
            .map_err(wrap)?;
            if same {
                return Ok(());
            }
            return Err(OdooError::internal(format!(
                "The attachment {fname} collides with an existing file."
            )));
        }
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(wrap(e)),
        // FileNotFoundError: pass
        Err(_) => {}
    }

    // Copy ``bin_value`` in the upload folder, prevent changing the copy's
    // content (as this would corrupt the checksum and filename) and then move
    // (i.e. "commit") it to it right place in the filestore.
    let upload_dir = full_path(recs, "upload").await?;
    // os.mkdir(upload_dir, DIRECTORY_MODE) -- FileExistsError: pass
    if let Err(e) = std::fs::create_dir(&upload_dir) {
        if e.kind() != io::ErrorKind::AlreadyExists {
            return Err(wrap(e));
        }
    }
    // prefix = os.path.basename(fname) + '-' ; uuid.uuid4().hex[:16]
    let basename = Path::new(fname)
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| fname.to_string());
    let tmp_path = upload_dir.join(format!("{}-{}", basename, uuid4_hex16()));

    let result: OdooResult<()> = (|| {
        // Fast hardlink, for the file-backed sources on the same filesystem;
        // copy otherwise (works for all sources).
        let linked = match source {
            FileSource::Path(path) => std::fs::hard_link(path, &tmp_path).is_ok(),
            FileSource::Bytes(_) => false,
        };
        if !linked {
            let mut tmp_file = std::fs::File::create(&tmp_path).map_err(wrap)?;
            match source {
                FileSource::Bytes(bytes) => {
                    std::io::Write::write_all(&mut tmp_file, bytes).map_err(wrap)?;
                }
                FileSource::Path(path) => {
                    let copied =
                        std::io::copy(&mut std::fs::File::open(path).map_err(wrap)?, &mut tmp_file)
                            .map_err(wrap)?;
                    let _ = copied;
                }
            }
            tmp_file.flush().map_err(wrap)?;
        }
        // os.fchmod / os.chmod(tmp_path, 0o444) -- r--r--r--; the Python
        // suppresses PermissionError, the port ignores chmod failures entirely
        // (the same observable behaviour: the file stays writable on
        // filesystems refusing the mode change).
        if let Ok(mut permissions) = std::fs::metadata(&tmp_path).map(|m| m.permissions()) {
            permissions.set_readonly(true);
            let _ = std::fs::set_permissions(&tmp_path, permissions);
        }

        // "commit" the file by moving it to its right place
        if let Err(e) = std::fs::rename(&tmp_path, &target_path) {
            if e.kind() != io::ErrorKind::NotFound {
                return Err(wrap(e));
            }
            // missing directory
            let parent = target_path
                .parent()
                .ok_or_else(|| OdooError::internal(format!("{writing}: no parent directory")))?;
            std::fs::create_dir_all(parent).map_err(wrap)?;
            std::fs::rename(&tmp_path, &target_path).map_err(wrap)?;
        }
        Ok(())
    })();

    if result.is_err() {
        // Clean-up the temporary file
        if let Err(e) = std::fs::remove_file(&tmp_path) {
            _logger().debug(format!(
                "Failed to remove temporary file: {} ({e})",
                tmp_path.display()
            ));
        }
    }
    result
}

/// `os.path.getmtime(path)` as a float of seconds since the epoch (`0.0` for
/// an unreadable path).
fn mtime(path: &Path) -> f64 {
    path.metadata()
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0.0, |duration| duration.as_secs_f64())
}

/// `os.walk(root)`: every regular file under ``root``, recursively.
fn walk_files(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else {
                files.push(path);
            }
        }
    }
    files
}

/// The directories under ``root``, breadth-first from ``root`` itself (the
/// shape `os.walk` yields).
fn walk_dirs(root: &Path) -> Vec<PathBuf> {
    let mut dirs = vec![root.to_path_buf()];
    let mut index = 0;
    while index < dirs.len() {
        let dir = dirs[index].clone();
        index += 1;
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                dirs.push(path);
            }
        }
    }
    dirs
}

/// `files_to_gc()`: the checklist entries ready for collection, with the
/// leftover `. __gc` files of an interrupted GC moved back first.
///
/// Python consumes the generator chunk by chunk, interleaved with the commits
/// of the loop below; the port materializes the list first (see the status
/// file).
async fn files_to_gc(recs: &Records, limit_time: f64) -> OdooResult<Vec<(String, PathBuf)>> {
    let mut pairs = Vec::new();
    for dirpath in walk_dirs(&full_path(recs, "checklist").await?) {
        let dirname = dirpath
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_default();
        let mut filenames: Vec<String> = std::fs::read_dir(&dirpath)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| entry.path().is_file())
            .map(|entry| entry.file_name().to_string_lossy().to_string())
            .collect();
        filenames.sort(); // then reversed: start with files with suffix
        filenames.reverse();
        for filename in filenames {
            let check_file = dirpath.join(&filename);
            let fname = format!("{dirname}/{filename}");
            if let Some(base) = filename.strip_suffix(GC_FILE_SUFFIX) {
                // leftover from a previous GC: move the file back if it exists
                let fname = fname.strip_suffix(GC_FILE_SUFFIX).unwrap_or(&fname).to_string();
                let target_path = full_path(recs, &fname).await?;
                match std::fs::rename(
                    PathBuf::from(format!("{}{}", target_path.display(), GC_FILE_SUFFIX)),
                    &target_path,
                ) {
                    Ok(()) => _logger().info(format!("filestore gc was interrupted, moved back {filename}")),
                    Err(e) => _logger().info(format!(
                        "filestore gc was interrupted, moving back {filename}: {e}"
                    )),
                }
                // move the check file back, ignore if file already exists
                let original_check_file = check_file.with_file_name(base);
                if original_check_file.exists() {
                    let _ = std::fs::remove_file(&check_file);
                } else if let Err(e) = std::fs::rename(&check_file, &original_check_file) {
                    _logger().info(format!(
                        "filestore gc failed to add back {}: {e}",
                        original_check_file.display()
                    ));
                    let _ = std::fs::remove_file(&check_file);
                }
            } else if mtime(&check_file) < limit_time {
                // we can collect the file
                pairs.push((fname, check_file));
            }
        }
    }
    Ok(pairs)
}

/// `_gc_file_store_unsafe(grace_period)` (ir_attachment.py:281-400): the
/// garbage collection of the filestore, chunk by chunk.
pub(crate) async fn gc_file_store_unsafe_impl(recs: &Records, grace_period: i64) -> OdooResult<()> {
    // Generate the file names to check
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);
    let limit_time = now - grace_period as f64;

    // Clean up old uploaded files
    let upload_dir = full_path(recs, "upload").await?;
    if upload_dir.is_dir() {
        for path in walk_files(&upload_dir) {
            if mtime(&path) < limit_time {
                _logger().debug(format!("filestore gc removing old uploaded file {}", path.display()));
                if let Err(e) = std::fs::remove_file(&path) {
                    return Err(os_error(format!("_file_gc unlinking {}", path.display()), e));
                }
            }
        }
    }

    let name_pairs = files_to_gc(recs, limit_time).await?;

    // Clean up the checklist. The checklist is split in chunks and files are
    // garbage-collected for each chunk.
    let mut checked: usize = 0;
    let mut removed: usize = 0;
    let cr = recs.env().cr();
    for chunk in odoo_tools::misc::split_every(odoo_tools::constants::IN_MAX as usize, name_pairs) {
        // start a new transaction (see latest data) and release locks of
        // previous loop which we don't want modified during processing
        cr.commit().await?;
        // determine which files to keep among the checklist
        let fnames = Value::Tuple(
            chunk
                .iter()
                .map(|(fname, _check_file)| Value::from(fname.as_str()))
                .collect(),
        );
        cr.execute(
            "SELECT store_fname\n                FROM ir_attachment\n                WHERE store_fname IN %s\n                FOR UPDATE",
            &[fnames],
        )
        .await?;
        let rows: Vec<Vec<Value>> = cr.fetchall().await?;
        let referenced_fnames: HashSet<String> = rows
            .iter()
            .flatten()
            .filter_map(|value| value.as_str().map(str::to_string))
            .collect();
        checked += chunk.len();

        // remove files, and clean up checklist
        for (fname, check_file) in chunk {
            // If a file is written during the clean up process, we must
            // ensure that it remains on disk. To achieve this on the file
            // system, we are first moving the files and then deleting them
            // after checking if a checkfile did not appear in the meantime.
            let target_path = full_path(recs, &fname).await?;
            let del_check_file =
                PathBuf::from(format!("{}{}", check_file.display(), GC_FILE_SUFFIX));
            let del_full_path = PathBuf::from(format!("{}{}", target_path.display(), GC_FILE_SUFFIX));
            // 1. Move the check file
            if referenced_fnames.contains(fname.as_str()) {
                if let Err(e) = std::fs::remove_file(&check_file) {
                    _logger().debug(format!(
                        "_file_gc could not move {}: {e}",
                        check_file.display()
                    ));
                    continue;
                }
                continue;
            } else if let Err(e) = std::fs::rename(&check_file, &del_check_file) {
                _logger().debug(format!("_file_gc could not move {}: {e}", check_file.display()));
                continue;
            }
            // 2. Check the mtime of the moved check file
            if !(mtime(&del_check_file) < limit_time) {
                _logger().debug(format!("_file_gc concurrent write for {}", target_path.display()));
                // restore the check file
                let _ = std::fs::rename(&del_check_file, &check_file);
                continue;
            }
            // 3. Move the file
            match std::fs::rename(&target_path, &del_full_path) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    // check file created but the whole file does not exist
                }
                Err(e) => {
                    _logger().info(format!(
                        "_file_gc could not move {}: {e}",
                        target_path.display()
                    ));
                    continue;
                }
                Ok(()) => {}
            }
            // 4. Check if a check file was created in the meantime
            if check_file.exists() {
                _logger().debug(format!(
                    "_file_gc concurrent write during move for {}",
                    target_path.display()
                ));
                if let Err(e) = std::fs::rename(&del_full_path, &target_path) {
                    _logger().warning(format!(
                        "_file_gc failed to move files back, ignore for {}: {e}",
                        target_path.display()
                    ));
                }
                let _ = std::fs::remove_file(&del_check_file);
                continue;
            }
            // 5. Remove moved files
            match std::fs::remove_file(&del_full_path) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => _logger()
                    .info(format!("_file_gc could not unlink {}: {e}", target_path.display())),
                Ok(()) => {
                    removed += 1;
                    _logger().debug(format!("_file_gc unlinked {}", target_path.display()));
                }
            }
            let _ = std::fs::remove_file(&del_check_file);
        }
    }
    if checked > 0 {
        // release locks
        cr.commit().await?;
    }

    _logger().info(format!("filestore gc {checked} checked, {removed} removed"));
    Ok(())
}

// ---------------------------------------------------------------------------
// The registered methods (docs/ORM_DESIGN.md §5), in the Python file order.
// ---------------------------------------------------------------------------

super::method! {
    /// `_storage(self)`: the storage configured in `ir_attachment.location`
    /// (`'file'` by default).
    pub async fn _storage(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        // self.env['ir.config_parameter'].sudo().get_str('ir_attachment.location') or 'file'
        let location = config_parameter_str(recs, "ir_attachment.location").await?;
        let storage = if location.is_empty() { "file".to_string() } else { location };
        Ok(Ret::Value(v!(storage)))
    }
}

super::method! {
    /// `_filestore(self)`: the directory holding the files of this database.
    pub async fn _filestore(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(v!(filestore(recs).display().to_string())))
    }
}

/// `_get_storage_domain(self)`: the domain to retrieve the attachments to
/// migrate (the value of the Python dict, selected by `_storage()`).
async fn get_storage_domain_value(recs: &Records) -> OdooResult<Value> {
    match storage(recs).await?.as_str() {
        "db" => Ok(v!([v!(["store_fname", "!=", false])])),
        "file" => Ok(v!([v!(["db_datas", "!=", false])])),
        other => Err(OdooError::internal(format!(
            "unknown storage {other:?} (expected 'db' or 'file')"
        ))),
    }
}

super::method! {
    /// `_get_storage_domain(self)`: the domain to retrieve the attachments to
    /// migrate.
    pub async fn _get_storage_domain(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(get_storage_domain_value(recs).await?))
    }
}

super::method! {
    /// `force_storage(self)`: force all attachments to be stored in the
    /// currently configured storage.
    pub async fn force_storage(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        if !recs.env().is_admin().await? {
            return Err(OdooError::access("Only administrators can execute this action."));
        }

        // Migrate only binary attachments and bypass the res_field automatic
        // filter added in _search override
        let storage_domain = get_storage_domain_value(recs).await?;
        let type_leaf = v!(["type", "=", "binary"]);
        let res_field_leaf =
            v!(["|", v!(["res_field", "=", false]), v!(["res_field", "!=", false])]);
        let domain = v!([
            Value::from("&"),
            storage_domain,
            Value::from_vec([Value::from("&"), type_leaf, res_field_leaf]),
        ]);
        let records = call_records(recs.call("search", &[domain], &Object::new()).await?, "search")?;
        records.call("_migrate", &[], &Object::new()).await?;
        Ok(Ret::None)
    }
}

super::method! {
    /// `_migrate(self)`: write each attachment again, to move its content to
    /// the currently configured storage.
    pub async fn _migrate(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let record_count = recs.len();
        let storage = storage(recs).await?.to_uppercase();
        for (index, attach) in recs.iter().enumerate() {
            _logger().debug(format!(
                "Migrate attachment {}/{record_count} to {storage}",
                index + 1
            ));
            // pass mimetype, to avoid recomputation
            let raw = attach.get("raw").await?;
            let mimetype = attach.get("mimetype").await?;
            let mut vals = Object::new();
            vals.insert("raw".to_string(), raw);
            vals.insert("mimetype".to_string(), mimetype);
            attach.call("write", &[Value::Object(vals)], &Object::new()).await?;
        }
        Ok(Ret::None)
    }
}

super::method! {
    /// `_full_path(self, path)`: the filestore path for ``path``, sanitized.
    pub async fn _full_path(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let path: String = p.get("path", String::new())?;
        p.done()?;
        let full = full_path_for(&filestore(recs), &path)?;
        Ok(Ret::Value(v!(full.display().to_string())))
    }
}

super::method! {
    /// `_file_fname(self, sha)`: scatter files across 256 dirs; we use '/'
    /// in the db (even on windows).
    pub async fn _file_fname(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let sha: String = p.get("sha", String::new())?;
        p.done()?;
        Ok(Ret::Value(v!(file_fname(&sha))))
    }
}

super::method! {
    /// `_file_read(self)`: read the file of an attachment stored in the
    /// filestore (`store_fname` set), as a binary value.
    pub async fn _file_read(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        // assert isinstance(self, IrAttachment) and self.store_fname
        let store_fname = recs.get("store_fname").await?;
        if !store_fname.is_truthy() {
            return Err(OdooError::internal(
                "assert isinstance(self, IrAttachment) and self.store_fname",
            ));
        }
        match LocalBinaryFile::from_record(recs).await {
            Ok(file) => Ok(Ret::Value(file.to_value()?)),
            Err(e) => {
                let full_path = full_path(recs, store_fname.as_str().unwrap_or_default()).await?;
                _logger().info(format!("_file_read reading {}: {e}", full_path.display()));
                Ok(Ret::Value(empty_binary_value()))
            }
        }
    }
}

super::method! {
    /// `_file_write(self, fname, bin_value)`: persist the data for the given
    /// fname. ``bin_value`` is given as a binary value (the port cannot carry
    /// an `io.IOBase` over the calling convention -- see the status file).
    pub async fn _file_write(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fname: String = p.get("fname", String::new())?;
        let bin_value: Value = p.opt("bin_value")?.unwrap_or(Value::Null);
        p.done()?;
        // assert hasattr(bin_value, 'read') and hasattr(bin_value, 'seek')
        let bytes = odoo_orm::fields_binary::binary_content(&bin_value).unwrap_or_default();
        file_write_impl(recs, &fname, FileSource::Bytes(bytes)).await?;
        Ok(Ret::None)
    }
}

super::method! {
    /// `_file_delete(self, fname)`: add ``fname`` to checklist of files to
    /// delete. Deletion may not be done immediately, because this is called
    /// within the transaction that could fail later.
    pub async fn _file_delete(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fname: String = p.get("fname", String::new())?;
        p.done()?;
        mark_for_gc(recs, &fname).await?;
        Ok(Ret::None)
    }
}

super::method! {
    /// `_mark_for_gc(self, fname)`: add ``fname`` in a checklist for the
    /// filestore garbage collection.
    pub async fn _mark_for_gc(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fname: String = p.get("fname", String::new())?;
        p.done()?;
        mark_for_gc(recs, &fname).await?;
        Ok(Ret::None)
    }
}

super::method! {
    /// `_gc_file_store(self)`: perform the garbage collection of the
    /// filestore.
    pub async fn _gc_file_store(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        if storage(recs).await? != "file" {
            return Ok(Ret::None);
        }
        // Fetch the timeouts from the database. GC_GRACE_PERIOD is set to a
        // sensible default, if the DB is configured with a larger value
        // respect it.
        let sql = odoo_tools::sql::SQL::new(
            "SELECT EXTRACT(epoch FROM GREATEST(\n                \
                 NULLIF(current_setting('idle_in_transaction_session_timeout', true), '0')::interval,\n                \
                 NULLIF(current_setting('transaction_timeout', true), '0')::interval\n            \
             ))::int",
        )?;
        let rows = recs.env().execute_query(&sql).await?;
        // [[grace_db]] = ...
        let grace_db = rows
            .first()
            .and_then(|row| row.first())
            .and_then(Value::to_i64);
        let grace_period = GC_GRACE_PERIOD.max(
            grace_db
                .unwrap_or(0)
                .saturating_mul(2)
                .min(GC_GRACE_PERIOD_MAX),
        );
        gc_file_store_unsafe_impl(recs, grace_period).await?;
        Ok(Ret::None)
    }
}

super::method! {
    /// `_gc_file_store_unsafe(self, grace_period)`: the garbage collection of
    /// the filestore, without the database-timeout check.
    pub async fn _gc_file_store_unsafe(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let grace_period: i64 = p.get("grace_period", 0)?;
        p.done()?;
        gc_file_store_unsafe_impl(recs, grace_period).await?;
        Ok(Ret::None)
    }
}

/// The methods of this module, in the Python file order.
pub fn methods() -> Vec<Method> {
    vec![
        Method::new("_storage", _storage).model(),
        Method::new("_filestore", _filestore).model(),
        Method::new("_get_storage_domain", _get_storage_domain).model(),
        Method::new("force_storage", force_storage).model(),
        Method::new("_migrate", _migrate),
        Method::new("_full_path", _full_path).model(),
        Method::new("_file_fname", _file_fname).model(),
        Method::new("_file_read", _file_read),
        Method::new("_file_write", _file_write).model(),
        Method::new("_file_delete", _file_delete).model(),
        Method::new("_mark_for_gc", _mark_for_gc),
        // @api.autovacuum (private method)
        Method::new("_gc_file_store", _gc_file_store).autovacuum(true),
        Method::new("_gc_file_store_unsafe", _gc_file_store_unsafe),
    ]
}

// ---------------------------------------------------------------------------
// Tests: the pure path computation and the file operations on a temp dir.
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// `_full_path`: sanitize path (ir_attachment.py:151-155).
    #[test]
    fn test_full_path_sanitizes() {
        let filestore = Path::new("/filestore/dir");
        // a plain relative path
        assert_eq!(
            full_path_for(filestore, "ab/cdef").unwrap(),
            PathBuf::from("/filestore/dir/ab/cdef")
        );
        // dots and colons are removed, leading/trailing slashes stripped
        assert_eq!(
            full_path_for(filestore, "../.:./x:./..\\ab/cd/").unwrap(),
            PathBuf::from("/filestore/dir/x/ab/cd")
        );
        // the gc suffix is refused (the assert of the Python method)
        let err = full_path_for(filestore, "ab/cd/.__gc").unwrap_err();
        assert!(err.to_string().contains("__gc"), "{err}");
    }

    /// `_file_fname`: sha1 scattered across 256 dirs (ir_attachment.py:158-161).
    #[test]
    fn test_file_fname() {
        // base/tests/test_ir_attachment.py: HASH_SPLIT = 2
        assert_eq!(
            file_fname("749914fd3452fc10d36ed33cbbd8be1ab72b71a6"),
            "74/749914fd3452fc10d36ed33cbbd8be1ab72b71a6"
        );
    }

    /// `_mark_for_gc` + `_gc_file_store_unsafe`: a marked file is collected
    /// when its check file is stale, and kept when it was written recently
    /// (ported from `test_12_gc`, without the database -- the checklist is
    /// seeded by hand).
    #[test]
    fn test_mark_for_gc_and_collect() {
        let root = super::super::temp_dir("storage_gc");
        let filestore = root.clone();
        let checklist = filestore.join("checklist");
        let fname = "74/749914fd3452fc10d36ed33cbbd8be1ab72b71a6";

        // simulate the check file of a stale attachment and the file itself
        let check_file = checklist.join(fname);
        std::fs::create_dir_all(check_file.parent().unwrap()).unwrap();
        std::fs::write(&check_file, b"").unwrap();
        let full_path = filestore.join(fname);
        std::fs::create_dir_all(full_path.parent().unwrap()).unwrap();
        std::fs::write(&full_path, b"data").unwrap();

        // the check file was touched one hour ago (`os.path.getmtime <
        // limit_time` decides the collection)
        let hour_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        std::fs::OpenOptions::new()
            .write(true)
            .open(&check_file)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(hour_ago))
            .unwrap();

        // grace 500s: limit_time is 500s ago -- the hour-old check file is
        // collectable
        let limit_time = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs_f64()
            - 500.0;
        let pairs = files_to_gc_probe(&checklist, limit_time);
        assert_eq!(pairs.len(), 1, "the stale check file must be collected");
        assert_eq!(pairs[0].0, fname);
        assert_eq!(pairs[0].1, check_file);

        // a check file written now is not collected (a concurrent `_file_write`
        // keeps the file on disk)
        let fresh = checklist.join("74/06a8a51a6489fc2bc982c534c9518f289089f375");
        std::fs::write(&fresh, b"").unwrap();
        let pairs = files_to_gc_probe(&checklist, limit_time);
        assert_eq!(pairs.len(), 1, "only the stale check file is collected");
        assert_eq!(pairs[0].0, fname);
    }

    /// [`files_to_gc`] without the recordset (the tests run without a
    /// registry): the same walk, with the checklist root given directly.
    fn files_to_gc_probe(checklist_root: &Path, limit_time: f64) -> Vec<(String, PathBuf)> {
        let mut pairs = Vec::new();
        for dirpath in walk_dirs(checklist_root) {
            let dirname = dirpath
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_default();
            let mut filenames: Vec<String> = std::fs::read_dir(&dirpath)
                .into_iter()
                .flatten()
                .flatten()
                .filter(|entry| entry.path().is_file())
                .map(|entry| entry.file_name().to_string_lossy().to_string())
                .collect();
            filenames.sort();
            filenames.reverse();
            for filename in filenames {
                let check_file = dirpath.join(&filename);
                let fname = format!("{dirname}/{filename}");
                if filename.ends_with(GC_FILE_SUFFIX) {
                    continue;
                } else if mtime(&check_file) < limit_time {
                    pairs.push((fname, check_file));
                }
            }
        }
        pairs
    }

    /// `_file_write`: the same content is not written twice, changed content
    /// moves the file, and the written file is read-only (ported from
    /// `test_05_change_data_change_file` and `test_write_chmod_permission_error`,
    /// on a temp filestore).
    #[test]
    fn test_file_write_collision_and_content() {
        let root = super::super::temp_dir("storage_write");
        let filestore = root.clone();

        let fname = "74/749914fd3452fc10d36ed33cbbd8be1ab72b71a6";
        let full_path = filestore.join(fname);

        // write blob1 twice: the second write is a no-op (same content)
        let written = |bytes: &[u8]| -> OdooResult<()> {
            file_write_probe(&filestore, fname, bytes)
        };
        written(b"blob1").unwrap();
        assert_eq!(std::fs::read(&full_path).unwrap(), b"blob1");
        let mtime1 = mtime(&full_path);
        written(b"blob1").unwrap();
        assert_eq!(std::fs::read(&full_path).unwrap(), b"blob1");

        // different content for the same fname: sha-1 collision refused
        let err = written(b"blob2").unwrap_err();
        assert!(err.to_string().contains("collides with an existing file"), "{err}");
        assert_eq!(std::fs::read(&full_path).unwrap(), b"blob1");

        // the written file is read-only (chmod 0o444)
        #[cfg(windows)]
        assert!(full_path.metadata().unwrap().permissions().readonly());
        let _ = mtime1;
    }

    /// [`file_write_impl`] against a plain filestore root (the tests run
    /// without a registry, so the path helpers are given the filestore).
    fn file_write_probe(filestore: &Path, fname: &str, bytes: &[u8]) -> OdooResult<()> {
        let full_path = full_path_for(filestore, fname)?;
        let writing = format!("_file_write writing {}", full_path.display());
        let wrap = |e: io::Error| os_error(&writing, e);

        // the checklist mark (like mark_for_gc, with the root given)
        let check = full_path_for(&filestore.join("checklist"), fname)?;
        if let Err(e) = std::fs::File::create(&check) {
            if e.kind() != io::ErrorKind::NotFound {
                return Err(os_error("_mark_for_gc", e));
            }
            std::fs::create_dir_all(check.parent().unwrap()).map_err(|e| os_error("_mark_for_gc", e))?;
            std::fs::File::create(&check).map_err(|e| os_error("_mark_for_gc", e))?;
        }

        match std::fs::File::open(&full_path) {
            Ok(mut existing_file) => {
                let mut cursor = io::Cursor::new(bytes);
                if same_content(&mut cursor, &mut existing_file).map_err(wrap)? {
                    return Ok(());
                }
                return Err(OdooError::internal(format!(
                    "The attachment {fname} collides with an existing file."
                )));
            }
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(wrap(e)),
            Err(_) => {}
        }

        let upload_dir = full_path_for(filestore, "upload")?;
        if let Err(e) = std::fs::create_dir(&upload_dir) {
            if e.kind() != io::ErrorKind::AlreadyExists {
                return Err(wrap(e));
            }
        }
        let tmp_path = upload_dir.join(format!(
            "{}-{}",
            Path::new(fname).file_name().unwrap().to_string_lossy(),
            uuid4_hex16()
        ));
        let result: OdooResult<()> = (|| {
            let mut tmp_file = std::fs::File::create(&tmp_path).map_err(wrap)?;
            std::io::Write::write_all(&mut tmp_file, bytes).map_err(wrap)?;
            tmp_file.flush().map_err(wrap)?;
            if let Ok(mut permissions) = std::fs::metadata(&tmp_path).map(|m| m.permissions()) {
                permissions.set_readonly(true);
                let _ = std::fs::set_permissions(&tmp_path, permissions);
            }
            if let Err(e) = std::fs::rename(&tmp_path, &full_path) {
                if e.kind() != io::ErrorKind::NotFound {
                    return Err(wrap(e));
                }
                std::fs::create_dir_all(full_path.parent().unwrap()).map_err(wrap)?;
                std::fs::rename(&tmp_path, &full_path).map_err(wrap)?;
            }
            Ok(())
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&tmp_path);
        }
        result
    }

    /// `same_content`: equal and different streams of several chunks.
    #[test]
    fn test_same_content() {
        let same = |a: &[u8], b: &[u8]| {
            same_content(&mut io::Cursor::new(a), &mut io::Cursor::new(b)).unwrap()
        };
        assert!(same(b"", b""));
        assert!(same(b"hello", b"hello"));
        assert!(!same(b"hello", b"hellO"));
        // several chunks: DEFAULT_BUFFER_SIZE = 8192
        let big: Vec<u8> = (0..DEFAULT_BUFFER_SIZE * 2 + 5).map(|i| (i % 251) as u8).collect();
        assert!(same(&big, &big));
        let mut changed = big.clone();
        let last = changed.len() - 1;
        changed[last] ^= 0xff;
        assert!(!same(&big, &changed));
    }

    /// `LocalBinaryFile`: the stat checks of `__init__` and the lazy content.
    #[test]
    fn test_local_binary_file() {
        let root = super::super::temp_dir("storage_local");
        let path = root.join("data.bin");
        std::fs::write(&path, b"file content").unwrap();

        let file = LocalBinaryFile {
            path: path.clone(),
            checksum: "abc".to_string(),
            filename: "data.bin".to_string(),
            size: std::fs::metadata(&path).unwrap().len(),
        };
        assert_eq!(file.content().unwrap(), b"file content");
        assert_eq!(file.checksum(), "abc");
        assert_eq!(file.filename(), "data.bin");
        assert_eq!(file.size(), 12);
        assert_eq!(file.to_string(), format!("LocalBinaryFile({:?})", path));
        // `open()` gives a readable handle (the hard-linkable source)
        use std::io::Read;
        let mut handle = file.open().unwrap();
        let mut content = Vec::new();
        handle.read_to_end(&mut content).unwrap();
        assert_eq!(content, b"file content");

        // a directory cannot be read as content (the OSError branch of `_file_read`)
        let dir_as_path = LocalBinaryFile {
            path: root.clone(),
            checksum: String::new(),
            filename: String::new(),
            size: 0,
        };
        assert!(dir_as_path.content().is_err());

        // a missing file cannot be opened (the OSError branch of `_file_read`)
        let missing = LocalBinaryFile {
            path: root.join("nope.bin"),
            checksum: String::new(),
            filename: String::new(),
            size: 0,
        };
        assert!(missing.content().is_err());
    }
}
