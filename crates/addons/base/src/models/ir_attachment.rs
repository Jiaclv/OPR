//! Port of `odoo/addons/base/models/ir_attachment.py` (unit base-ir-attachment).
//!
//! `IrAttachment` links binary files or urls to any document. The computed
//! field `raw` is implemented with `_file_read` / `_file_write` / `_file_delete`
//! (overridable storage engines); the default implementation stores files in
//! the filestore under their sha1 hash. The file is split by topic:
//!
//! | module      | content                                                              |
//! |-------------|----------------------------------------------------------------------|
//! | [`storage`] | the filestore: locations, read/write/delete, garbage collection, `LocalBinaryFile` |
//! | [`contents`]| the `raw` field machinery, checksum, mimetype, `_check_contents`, `_index` |
//! | [`access`]  | the access rules: `check`, `_compute_res_access`, `_search_res_access`, `_search` |
//! | [`crud`]    | `create` / `write` / `unlink` / `copy_data`, tokens, `_upload_file`   |

use std::path::{Path, PathBuf};
use std::sync::Arc;

use odoo::logging::Logger;
use odoo::prelude::*;
use odoo_orm::domains::{Domain, DomainCondition};
use odoo_orm::fields::FieldDef;
use odoo_orm::method::Method;
use odoo_orm::models_write::MAGIC_COLUMNS;
use odoo_orm::prelude::*;

// The `method!` macro lives at the root of `odoo-orm`; re-exported so the
// submodules write `super::method!` like the ORM modules write `crate::method!`.
pub(crate) use odoo_orm::method;

#[path = "ir_attachment/access.rs"]
pub mod access;
#[path = "ir_attachment/contents.rs"]
pub mod contents;
#[path = "ir_attachment/crud.rs"]
pub mod crud;
#[path = "ir_attachment/storage.rs"]
pub mod storage;

/// `_logger = logging.getLogger(__name__)`.
pub fn _logger() -> Logger {
    Logger::new("odoo.addons.base.models.ir_attachment")
}

/// A unique scratch directory under the system temp dir — the stand-in for
/// `tempfile`, which is not a dependency of this unit's scratch crate (used by
/// the tests only).
#[cfg(test)]
pub(crate) fn temp_dir(tag: &str) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!(
        "odoo_ir_attachment_{tag}_{}_{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed),
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

/// `SECURITY_FIELDS`: the fields read before the access checks.
pub const SECURITY_FIELDS: [&str; 5] = ["res_model", "res_id", "create_uid", "public", "res_field"];

/// `MAX_COMODELS_FOR_DOMAIN`.
pub const MAX_COMODELS_FOR_DOMAIN: usize = 5;

/// `MAX_SEARCH_LIMIT = IN_MAX * 10`.
pub const MAX_SEARCH_LIMIT: i64 = odoo_tools::constants::IN_MAX * 10;

/// `CREATE_FROM_STREAM_FLAG = object()` — the sentinel `_upload_file` puts in
/// the context to tell `create()` to keep the given `file_size`/`checksum`/
/// `store_fname`. Python uses a unique `object()` that cannot be given over
/// RPC; the port uses this private marker string (RPC could forge it, nothing
/// outside this module does — see the status file).
pub const CREATE_FROM_STREAM_FLAG: &str = "\u{0}ir_attachment.create_from_stream";

/// Whether the context carries [`CREATE_FROM_STREAM_FLAG`]
/// (`context.get('ir_attachment_from_stream') is CREATE_FROM_STREAM_FLAG`).
pub(crate) fn context_has_create_from_stream(recs: &Records) -> bool {
    matches!(
        recs.env().context().get("ir_attachment_from_stream"),
        Some(value) if value.as_str() == Some(CREATE_FROM_STREAM_FLAG)
    )
}

/// `DIRECTORY_MODE`: the mode of the filestore directories.
pub const DIRECTORY_MODE: u32 = 0o775;

/// Python `io.DEFAULT_BUFFER_SIZE` (8192): the chunk size of the stream
/// reads and comparisons (`std::io` has no public constant for it).
pub const DEFAULT_BUFFER_SIZE: usize = 8192;

/// `GC_FILE_SUFFIX`: the suffix of the files moved aside during the
/// garbage collection.
pub const GC_FILE_SUFFIX: &str = ".__gc";

/// `GC_GRACE_PERIOD = 1800` (30 minutes).
pub const GC_GRACE_PERIOD: i64 = 1800;

/// `GC_GRACE_PERIOD_MAX = 604800` (1 week).
pub const GC_GRACE_PERIOD_MAX: i64 = 604800;

/// The fields declared with `allow_sudo_search=True` (ir_attachment.py:612-649).
/// Python stores the flag as a field attribute; the port's `FieldDef` carries
/// no custom parameters, so the same information lives in this table, read by
/// [`allow_sudo_search`] exactly like the Python helper reads the attribute.
pub const ALLOW_SUDO_SEARCH_FIELDS: [&str; 8] =
    ["res_model", "res_field", "res_id", "company_id", "type", "public", "checksum", "mimetype"];

/// The `(field_expr, operator, value)` triple of a condition, through its
/// legacy leaf form (the port's `DomainCondition` fields are crate-private).
pub(crate) fn condition_triple(cond: &DomainCondition) -> (String, String, Value) {
    let legacy = Domain::from(cond.clone()).iter_legacy();
    match legacy.first().and_then(Value::as_slice) {
        Some([field, operator, value]) => (
            field.as_str().unwrap_or_default().to_string(),
            operator.as_str().unwrap_or_default().to_string(),
            value.clone(),
        ),
        _ => (String::new(), String::new(), Value::Null),
    }
}

/// `condition_values(model, field_name, domain)`: get the values in the domain
/// for a specific field name.
///
/// Returns the values appearing in the `in` conditions that would be restricted
/// to by the domain.
pub async fn condition_values(
    model: &Records,
    field_name: &str,
    domain: &Domain,
) -> OdooResult<Option<Value>> {
    let domain = domain.optimize(model).await?;
    let mapped = domain.map_conditions(&mut |cond| {
        let (cond_field, cond_operator, _) = condition_triple(cond);
        if cond_field == field_name && cond_operator == "in" {
            Domain::from(cond.clone())
        } else {
            Domain::true_()
        }
    });
    let optimized = mapped.optimize(model).await?;
    Ok(optimized
        .iter_conditions()
        .first()
        .map(|condition| condition_triple(condition).2))
}

/// `_full_path(path)` (ir_attachment.py:151-155): sanitize path and join it
/// with the filestore. The pure part of the model method.
///
/// The Python `assert not path.endswith(GC_FILE_SUFFIX)` is returned as an
/// internal error instead of panicking.
pub fn full_path_for(filestore: &Path, path: &str) -> OdooResult<PathBuf> {
    if path.ends_with(GC_FILE_SUFFIX) {
        return Err(OdooError::internal(format!(
            "assert not {path:?}.ends_with({GC_FILE_SUFFIX:?})"
        )));
    }
    // re.sub(r'[.:]', '', path).strip('/\\')
    let sanitized: String = path.chars().filter(|c| *c != '.' && *c != ':').collect();
    let sanitized = sanitized.trim_matches(|c| c == '/' || c == '\\');
    Ok(filestore.join(sanitized))
}

/// `allow_sudo_search(model, field_expr_or_order)`: whether every field of the
/// comma-separated field expressions / order allows searching with sudo.
///
/// Python reads the `allow_sudo_search` attribute of each field; the port
/// reads [`ALLOW_SUDO_SEARCH_FIELDS`]. An unknown field name raises like the
/// Python `model._fields[field_name]` subscript.
pub fn allow_sudo_search(class: &ModelClass, field_expr_or_order: &str) -> OdooResult<bool> {
    if field_expr_or_order.is_empty() {
        return Ok(true);
    }
    for part in field_expr_or_order.split(',') {
        // field_expr, _, _ = part.lstrip().partition(' ')
        let field_expr = part.trim_start();
        let field_expr = field_expr.split_once(' ').map_or(field_expr, |(head, _)| head);
        // field_name, _, _ = field_expr.partition('.')
        let field_name = field_expr.split_once('.').map_or(field_expr, |(head, _)| head);
        if !MAGIC_COLUMNS.contains(&field_name)
            && !ALLOW_SUDO_SEARCH_FIELDS.contains(&field_name)
            && class.field(field_name).is_none()
        {
            return Ok(false);
        }
    }
    Ok(true)
}

// ---------------------------------------------------------------------------
// `hashlib.sha1` — a local stand-in for the `sha1` crate
// ---------------------------------------------------------------------------

/// `hashlib.sha1()`: a streaming SHA-1 (FIPS 180-1).
///
/// The `sha1` crate is in the workspace dependencies but not in this unit's
/// scratch-crate manifest; the integrator replaces this with
/// `sha1::Sha1` (`Digest`) (see the status file, "For the integrator").
pub struct Sha1 {
    state: [u32; 5],
    buffer: [u8; 64],
    buffered: usize,
    length: u64,
}

impl Sha1 {
    /// `hashlib.sha1()`.
    pub fn new() -> Sha1 {
        Sha1 { state: [0x6745_2301, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476, 0xC3D2_E1F0], buffer: [0; 64], buffered: 0, length: 0 }
    }

    /// `update(data)`.
    pub fn update(&mut self, data: &[u8]) {
        self.length = self.length.wrapping_add((data.len() as u64) * 8);
        let mut data = data;
        if self.buffered > 0 {
            let take = (64 - self.buffered).min(data.len());
            self.buffer[self.buffered..self.buffered + take].copy_from_slice(&data[..take]);
            self.buffered += take;
            data = &data[take..];
            if self.buffered == 64 {
                let block = self.buffer;
                self.compress(&block);
                self.buffered = 0;
            }
        }
        for block in data.chunks_exact(64) {
            let block: [u8; 64] = block.try_into().expect("a full 64-byte block");
            self.compress(&block);
        }
        let rest = data.len() % 64;
        if rest > 0 {
            self.buffer[..rest].copy_from_slice(&data[data.len() - rest..]);
            self.buffered = rest;
        }
    }

    /// `hexdigest()` as bytes: the padding, the length, and the state.
    pub fn finalize(mut self) -> [u8; 20] {
        let bit_len = self.length;
        self.update(&[0x80]);
        self.length = bit_len; // the padding byte does not count
        while self.buffered != 56 {
            self.update(&[0]);
            self.length = bit_len;
        }
        let mut tail = [0u8; 8];
        tail.copy_from_slice(&bit_len.to_be_bytes());
        self.update(&tail);

        let mut digest = [0u8; 20];
        for (i, word) in self.state.iter().enumerate() {
            digest[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
        }
        digest
    }

    /// One round of the compression function over a 64-byte block.
    fn compress(&mut self, block: &[u8; 64]) {
        let mut w = [0u32; 80];
        for (i, word) in block.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) =
            (self.state[0], self.state[1], self.state[2], self.state[3], self.state[4]);
        for (i, &word) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(word);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        self.state[0] = self.state[0].wrapping_add(a);
        self.state[1] = self.state[1].wrapping_add(b);
        self.state[2] = self.state[2].wrapping_add(c);
        self.state[3] = self.state[3].wrapping_add(d);
        self.state[4] = self.state[4].wrapping_add(e);
    }
}

/// `hashlib.sha1(data).hexdigest()`.
pub fn sha1_hex(data: &[u8]) -> String {
    let mut hasher = Sha1::new();
    hasher.update(data);
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(40);
    for byte in digest {
        hex.push_str(&format!("{byte:02x}"));
    }
    hex
}

// ---------------------------------------------------------------------------
// `uuid.uuid4()` — a local stand-in for the `uuid` crate
// ---------------------------------------------------------------------------

/// `uuid.uuid4()`: a random version-4 UUID, in the Python `str(uuid4())` shape
/// (`8-4-4-4-12` lowercase hex with hyphens).
///
/// The `uuid` crate is in the workspace dependencies but not in this unit's
/// scratch-crate manifest. The entropy comes from fresh `RandomState` keys
/// (OS-seeded per call, hashed like SipHash); the integrator replaces this
/// with `uuid::Uuid::new_v4()` (see the status file, "For the integrator").
pub fn uuid4() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};

    let mut bytes = [0u8; 16];
    for (index, chunk) in bytes.chunks_mut(8).enumerate() {
        // fresh OS-seeded keys per call; a varying input mixes the two halves
        let mut hasher = RandomState::new().build_hasher();
        hasher.write_u8(index as u8);
        hasher.write_u64((index as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let value = hasher.finish();
        chunk.copy_from_slice(&value.to_le_bytes()[..chunk.len()]);
    }
    bytes[6] = (bytes[6] & 0x0f) | 0x40; // version 4
    bytes[8] = (bytes[8] & 0x3f) | 0x80; // variant 10xx

    let hex: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

/// `uuid.uuid4().hex[:16]`: the prefix of the temporary upload files.
pub(crate) fn uuid4_hex16() -> String {
    uuid4().replace('-', "")[..16].to_string()
}

/// `_file_fname(sha)`: scatter files across 256 dirs; we use '/' in the db
/// (even on windows) (ir_attachment.py:158-161).
pub fn file_fname(sha: &str) -> String {
    format!("{}/{}", &sha[..sha.len().min(2)], sha)
}

// ---------------------------------------------------------------------------
// Small dynamic-call helpers shared by the submodules
// ---------------------------------------------------------------------------

/// `self.env['ir.config_parameter'].sudo().get_str(key)` — the value, or an
/// empty string when unset (Python `get_str` defaults to `''`).
pub(crate) async fn config_parameter_str(recs: &Records, key: &str) -> OdooResult<String> {
    let ret = recs
        .model("ir.config_parameter")
        .sudo(true)
        .call("get_str", &[v!(key)], &Object::new())
        .await?;
    match ret {
        Ret::Value(value) => Ok(value.as_str().unwrap_or_default().to_string()),
        _ => Err(OdooError::internal("ir.config_parameter.get_str did not return a value")),
    }
}

/// `self.env['ir.config_parameter'].sudo().get_int(key, default)` — the value,
/// or ``default`` when unset.
pub(crate) async fn config_parameter_int(recs: &Records, key: &str, default: i64) -> OdooResult<i64> {
    let ret = recs
        .model("ir.config_parameter")
        .sudo(true)
        .call("get_int", &[v!(key), v!(default)], &Object::new())
        .await?;
    match ret {
        Ret::Value(value) => Ok(value.to_i64().unwrap_or(default)),
        _ => Err(OdooError::internal("ir.config_parameter.get_int did not return a value")),
    }
}

/// The `Value` of a call that must return a value.
pub(crate) fn call_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        _ => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// The `Records` of a call that must return a recordset.
pub(crate) fn call_records(ret: Ret, what: &str) -> OdooResult<Records> {
    match ret {
        Ret::Records(records) => Ok(records),
        _ => Err(OdooError::internal(format!("{what} did not return a recordset"))),
    }
}

// ---------------------------------------------------------------------------
// `IrAttachment`
// ---------------------------------------------------------------------------

/// `ir.attachment` (a `models.Model`): attachments are used to link binary
/// files or url to any openerp document.
///
/// External attachment storage: the computed field ``raw`` is implemented
/// using ``_file_read``, ``_file_write`` and ``_file_delete``, which can be
/// overridden to implement other storage engines. Such methods should check
/// for other location pseudo uri (example: hdfs://hadoopserver). The default
/// implementation is the file:dirname location that stores files on the local
/// filesystem using name based on their sha1 hash.
pub struct IrAttachment;

impl ModelDef for IrAttachment {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        // _name = 'ir.attachment', _description = 'Attachment', _order = 'id desc'
        // (`_access_domain_heavy = True` has no slot in `ModelMeta`; see the
        // status file.)
        ModelMeta::new("ir.attachment").description("Attachment").order("id desc")
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").string("Name").required(true).copy(true),
            FieldDef::text("description").string("Description"),
            // res_name = fields.Char('Resource Name', compute='_compute_res_name')
            FieldDef::char("res_name").string("Resource Name").compute("_compute_res_name"),
            // the `allow_sudo_search=True` parameters are carried by
            // ALLOW_SUDO_SEARCH_FIELDS (the FieldDef has no custom-parameter slot)
            FieldDef::char("res_model").string("Resource Model"),
            FieldDef::char("res_field").string("Resource Field"),
            // res_id = fields.Many2oneReference('Resource ID', model_field='res_model')
            FieldDef::many2one_reference("res_id")
                .string("Resource ID")
                .model_field("res_model"),
            // company_id = fields.Many2one('res.company', ..., default=lambda self: self.env.company)
            FieldDef::many2one("company_id", "res.company")
                .string("Company")
                .default("_default_company_id"),
            // type = fields.Selection([('url', 'URL'), ('binary', 'File')], ...)
            FieldDef::selection(
                "type",
                odoo_orm::fields::SelectionSpec::Static(vec![
                    ("url".to_string(), "URL".to_string()),
                    ("binary".to_string(), "File".to_string()),
                ]),
            )
            .string("Type")
            .required(true)
            .default(v!("binary"))
            .help(
                "You can either upload a file from your computer or copy/paste an internet \
                 link to your file.",
            ),
            // url = fields.Char('Url', index='btree_not_null', size=1024)
            FieldDef::char("url")
                .string("Url")
                .index(odoo_orm::fields::IndexSpec::BTreeNotNull)
                .size(1024),
            FieldDef::boolean("public").string("Is public document"),
            // res_access_read/write: groups=fields.NO_ACCESS, compute/search lambdas,
            // compute_sudo=True, depends_context=('uid',)
            FieldDef::boolean("res_access_read")
                .groups(odoo_orm::models_fields_access::NO_ACCESS)
                .compute("_compute_res_access_read")
                .search("_search_res_access_read")
                .compute_sudo(true)
                .depends_context(&["uid"]),
            FieldDef::boolean("res_access_write")
                .groups(odoo_orm::models_fields_access::NO_ACCESS)
                .compute("_compute_res_access_write")
                .search("_search_res_access_write")
                .compute_sudo(true)
                .depends_context(&["uid"]),
            // for external access
            FieldDef::char("access_token").string("Access Token").groups("base.group_user"),
            // raw = fields.Binary("File Content (raw)", compute='_compute_raw', inverse='_inverse_raw')
            FieldDef::binary("raw")
                .string("File Content (raw)")
                .compute("_compute_raw")
                .inverse("_inverse_raw"),
            // db_datas = fields.Binary('Database Data', attachment=False)
            FieldDef::binary("db_datas").string("Database Data").attachment(false),
            FieldDef::char("store_fname").string("Stored Filename").index(true),
            FieldDef::integer("file_size").string("File Size").readonly(true),
            FieldDef::char("checksum").string("Checksum/SHA1").size(40).readonly(true),
            FieldDef::char("mimetype").string("Mime Type").readonly(true),
            FieldDef::text("index_content").string("Indexed Content").readonly(true).prefetch(false),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        let mut methods = Vec::new();
        methods.extend(storage::methods());
        methods.extend(contents::methods());
        methods.extend(access::methods());
        methods.extend(crud::methods());
        methods
    }
}

/// The classes of this unit file, for `models::all()`. `LocalBinaryFile` is a
/// plain helper class (not a model): it lives in [`storage`].
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(IrAttachment)]
}

#[cfg(test)]
#[path = "ir_attachment/tests.rs"]
mod tests;
