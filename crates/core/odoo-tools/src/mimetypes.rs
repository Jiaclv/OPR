//! Port of `odoo/tools/mimetypes.py` (unit: tools-b).
//!
//! Guess the mimetype of binary data from magic numbers and content. The
//! `magic` (libmagic) binding of the Python module is not available in Rust:
//! `guess_mimetype`/`guess_file_mimetype` always use the pure-Rust
//! implementations, and `_magic_guess_mimetype` is a `todo!()`.
//!
//! The two zip-content matchers (`_match_office_open_xml`,
//! `_match_open_document`) replace Python's `zipfile` with a minimal
//! in-memory ZIP central-directory reader below: it only reads entry names
//! and *stored* (uncompressed) entries. That covers the OOXML detection (names
//! only) and the ODF mimetype entry (the ODF spec requires it to be stored);
//! a deflated `mimetype` entry is treated as absent.

use std::path::Path;

use once_cell::sync::Lazy;
use regex::Regex;

use odoo::prelude::*;

/// `magic.from_buffer` does not detect DOC/XLS/PPT well either, so the Python
/// module re-checks the OLE compound-file mimetypes with the magic numbers.
const _OLECF_MIMETYPES: [&str; 2] = ["application/x-ole-storage", "application/CDFV2"];

/// How many bytes of the file are read to guess its mimetype.
pub const MIMETYPE_HEAD_SIZE: usize = 4096;

/// `_Signature(magic_number, offset=0)`.
#[derive(Debug, Clone, Copy)]
struct Signature {
    magic_number: &'static [u8],
    offset: usize,
}

const fn sig(magic_number: &'static [u8]) -> Signature {
    Signature { magic_number, offset: 0 }
}

const fn sig_at(magic_number: &'static [u8], offset: usize) -> Signature {
    Signature { magic_number, offset }
}

/// `_Mimetype(mimetype, extension, match)` — a supported mimetype with its
/// magic-number matcher.
#[derive(Debug, Clone, Copy)]
struct MimetypeDef {
    mimetype: &'static str,
    /// The canonical extension; kept for the correspondence with the Python
    /// `_Mimetype` NamedTuple (the Rust port never reads it).
    #[allow(dead_code)]
    extension: &'static str,
    matcher: fn(&[u8]) -> bool,
}

/// `_match_magic_number(bin_data, *, match_all=(), match_any=())`.
fn _match_magic_number(bin_data: &[u8], match_all: &[Signature], match_any: &[Signature]) -> bool {
    let starts = |signature: &Signature| {
        bin_data.len() >= signature.offset
            && bin_data[signature.offset..].starts_with(signature.magic_number)
    };
    match_all.iter().all(starts)
        && (match_any.is_empty() || match_any.iter().any(starts))
}

/// `_match_office_open_xml(bin_data, *, dirname)`.
fn _match_office_open_xml(bin_data: &[u8], dirname: &str) -> bool {
    if !is_zip(bin_data) {
        return false;
    }
    let Some(entries) = zip_entries(bin_data) else {
        // zipfile.BadZipFile
        return false;
    };
    let names: Vec<&str> = entries.iter().map(|e| e.name.as_str()).collect();
    if !names.iter().any(|n| *n == "[Content_Types].xml") {
        return false;
    }
    names.iter().any(|entry| entry.starts_with(dirname))
}

/// The `mime_validator` pattern (`re.match`: anchored at the start).
static MIME_VALIDATOR: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"[\w-]+/[\w-]+(?:\.[\w-]+)*(?:\+[\w-]+)?").unwrap());

/// `_match_open_document(bin_data, *, dirname)`.
fn _match_open_document(bin_data: &[u8], dirname: &str) -> bool {
    if !is_zip(bin_data) {
        return false;
    }
    let Some(entries) = zip_entries(bin_data) else {
        return false;
    };
    if !entries.iter().any(|e| e.name == "mimetype") {
        return false;
    }
    let Some(marcel) = zip_read_stored_entry(bin_data, "mimetype") else {
        // UnicodeDecodeError / unreadable entry
        return false;
    };
    let Ok(marcel) = std::str::from_utf8(&marcel) else {
        // decode('ascii') raises UnicodeDecodeError
        return false;
    };
    if !marcel.is_ascii() {
        return false;
    }
    marcel.len() < 256 && MIME_VALIDATOR.is_match_at(marcel, 0) && marcel.contains(dirname)
}

// ---------------------------------------------------------------------------------
// Match magic numbers
// ---------------------------------------------------------------------------------

/// Images
pub fn is_bmp(bin_data: &[u8]) -> bool {
    _match_magic_number(bin_data, &[sig(b"BM")], &[])
}

pub fn is_gif(bin_data: &[u8]) -> bool {
    _match_magic_number(bin_data, &[sig(b"GIF")], &[])
}

pub fn is_ico(bin_data: &[u8]) -> bool {
    _match_magic_number(bin_data, &[sig(&[0x00, 0x00, 0x01, 0x00])], &[])
}

pub fn is_jpg(bin_data: &[u8]) -> bool {
    _match_magic_number(bin_data, &[sig(&[0xFF, 0xD8, 0xFF])], &[])
}

pub fn is_png(bin_data: &[u8]) -> bool {
    _match_magic_number(bin_data, &[sig(&[0x89, 0x50, 0x4E, 0x47])], &[])
}

pub fn is_webp(bin_data: &[u8]) -> bool {
    _match_magic_number(bin_data, &[sig(b"RIFF"), sig_at(b"WEBP", 8)], &[])
}

/// Applications
pub fn is_pdf(bin_data: &[u8]) -> bool {
    _match_magic_number(bin_data, &[sig(b"%PDF-")], &[])
}

pub fn is_xml(bin_data: &[u8]) -> bool {
    _match_magic_number(bin_data, &[sig(b"<")], &[])
}

/// Compound file binary format
pub fn is_cfbf(bin_data: &[u8]) -> bool {
    _match_magic_number(bin_data, &[sig(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1])], &[])
}

pub fn is_doc(bin_data: &[u8]) -> bool {
    if is_cfbf(bin_data) {
        // Word
        return _match_magic_number(bin_data, &[sig_at(&[0xEC, 0xA5, 0xC1, 0x00], 512)], &[]);
    }
    // Deskmate
    _match_magic_number(bin_data, &[sig(&[0x0D, 0x44, 0x4F, 0x43])], &[])
}

pub fn is_ppt(bin_data: &[u8]) -> bool {
    if !is_cfbf(bin_data) {
        return false;
    }

    let any_signatures_1 = [
        sig_at(&[0x00, 0x6E, 0x1E, 0xF0], 512),
        sig_at(&[0x0F, 0x00, 0xE8, 0x03], 512),
        sig_at(&[0xA0, 0x46, 0x1D, 0xF0], 512),
    ];

    let all_signatures_2 = [sig_at(&[0xFD, 0xFF, 0xFF, 0xFF], 512), sig_at(&[0x00, 0x00], 522)];

    let all_signatures_3 = [sig_at(b"\x00\xB9\x29\xE8\x11\x00\x00\x00MS PowerPoint 97", 2072)];

    _match_magic_number(bin_data, &[], &any_signatures_1)
        || _match_magic_number(bin_data, &all_signatures_2, &[])
        || _match_magic_number(bin_data, &all_signatures_3, &[])
}

pub fn is_xls(bin_data: &[u8]) -> bool {
    if !is_cfbf(bin_data) {
        return false;
    }

    let any_signatures_1 = [sig_at(&[0x09, 0x08, 0x10, 0x00, 0x00, 0x06, 0x05, 0x00], 512)];
    let all_signatures_2 = [sig_at(&[0xFD, 0xFF, 0xFF, 0xFF], 512)];
    let any_signatures_2 = [sig_at(&[0x00], 518), sig_at(&[0x02], 518)];

    _match_magic_number(bin_data, &[], &any_signatures_1)
        || _match_magic_number(bin_data, &all_signatures_2, &any_signatures_2)
        || contains_at(bin_data, 1568, 2095, b"\xE2\x00\x00\x00\x5C\x00\x70\x00\x04\x00\x00Calc")
}

/// `b'...' in bin_data[begin:end]` (Python slicing truncates past the end).
fn contains_at(bin_data: &[u8], begin: usize, end: usize, needle: &[u8]) -> bool {
    let end = end.min(bin_data.len());
    bin_data
        .get(begin..end)
        .is_some_and(|slice| contains_sub(slice, needle))
}

// ---------------------------------------------------------------------------------
// Match content
// ---------------------------------------------------------------------------------

pub fn is_svg(bin_data: &[u8]) -> bool {
    contains_sub(bin_data, b"<svg") && contains_sub(bin_data, b"/svg")
}

fn contains_sub(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.len() >= needle.len() && haystack.windows(needle.len()).any(|w| w == needle)
}

pub fn is_empty(bin_data: &[u8]) -> bool {
    bin_data.is_empty()
}

pub fn is_txt(bin_data: &[u8]) -> bool {
    let Ok(data) = std::str::from_utf8(bin_data) else {
        // bin_data.decode() raises UnicodeDecodeError
        return false;
    };
    data.chars().all(|c| c >= ' ' || c == '\t' || c == '\n' || c == '\r')
}

// ---------------------------------------------------------------------------------
// Zip
// ---------------------------------------------------------------------------------

pub fn is_zip(bin_data: &[u8]) -> bool {
    _match_magic_number(
        bin_data,
        &[],
        &[
            sig(b"PK\x03\x04"), // non-empty zip
            sig(b"PK\x05\x06"), // empty zip
            sig(b"PK\x06\x06"), // empty zip64
        ],
    )
}

/// One central-directory entry of a ZIP archive.
#[derive(Debug, Clone)]
struct ZipEntry {
    name: String,
    method: u16,
    compressed_size: u32,
    local_offset: u32,
}

fn read_u16(data: &[u8], offset: usize) -> Option<u16> {
    let b = data.get(offset..offset + 2)?;
    Some(u16::from_le_bytes([b[0], b[1]]))
}

fn read_u32(data: &[u8], offset: usize) -> Option<u32> {
    let b = data.get(offset..offset + 4)?;
    Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// Locate the end-of-central-directory record (scanning backwards over a
/// possible archive comment, like every ZIP reader does).
fn find_eocd(bin_data: &[u8]) -> Option<usize> {
    if bin_data.len() < 22 {
        return None;
    }
    let lo = bin_data.len().saturating_sub(22 + 65535);
    for i in (lo..=bin_data.len() - 22).rev() {
        if &bin_data[i..i + 4] == b"PK\x05\x06" {
            let comment_len = read_u16(bin_data, i + 20)? as usize;
            if i + 22 + comment_len == bin_data.len() {
                return Some(i);
            }
        }
    }
    None
}

/// Read the central directory: entry names (and enough metadata to read a
/// stored entry). `None` when the data is not a readable ZIP archive or uses
/// ZIP64 offsets.
fn zip_entries(bin_data: &[u8]) -> Option<Vec<ZipEntry>> {
    let eocd = find_eocd(bin_data)?;
    let total = read_u16(bin_data, eocd + 10)? as usize;
    let cd_size = read_u32(bin_data, eocd + 12)?;
    let cd_offset = read_u32(bin_data, eocd + 16)?;
    if cd_size == u32::MAX || cd_offset == u32::MAX {
        return None; // ZIP64 layouts are not supported here
    }
    let mut entries = Vec::with_capacity(total);
    let mut p = cd_offset as usize;
    for _ in 0..total {
        if p + 46 > bin_data.len() || &bin_data[p..p + 4] != b"PK\x01\x02" {
            return None;
        }
        let method = read_u16(bin_data, p + 10)?;
        let compressed_size = read_u32(bin_data, p + 20)?;
        let name_len = read_u16(bin_data, p + 28)? as usize;
        let extra_len = read_u16(bin_data, p + 30)? as usize;
        let comment_len = read_u16(bin_data, p + 32)? as usize;
        let local_offset = read_u32(bin_data, p + 42)?;
        let name = String::from_utf8_lossy(bin_data.get(p + 46..p + 46 + name_len)?).into_owned();
        entries.push(ZipEntry { name, method, compressed_size, local_offset });
        p += 46 + name_len + extra_len + comment_len;
    }
    Some(entries)
}

/// Read one *stored* (uncompressed) entry by name. `None` when the entry is
/// missing or compressed (a deflated `mimetype` entry is treated as absent —
/// the ODF spec requires it to be stored).
fn zip_read_stored_entry(bin_data: &[u8], name: &str) -> Option<Vec<u8>> {
    let entries = zip_entries(bin_data)?;
    let entry = entries.iter().find(|e| e.name == name)?;
    if entry.method != 0 {
        return None;
    }
    let p = entry.local_offset as usize;
    if p + 30 > bin_data.len() || &bin_data[p..p + 4] != b"PK\x03\x04" {
        return None;
    }
    let name_len = read_u16(bin_data, p + 26)? as usize;
    let extra_len = read_u16(bin_data, p + 28)? as usize;
    let start = p + 30 + name_len + extra_len;
    let end = start.checked_add(entry.compressed_size as usize)?;
    bin_data.get(start..end).map(<[u8]>::to_vec)
}

/// OpenOffice xml
pub fn is_docx(bin_data: &[u8]) -> bool {
    _match_office_open_xml(bin_data, "word/")
}

pub fn is_pptx(bin_data: &[u8]) -> bool {
    _match_office_open_xml(bin_data, "ppt/")
}

pub fn is_xlsx(bin_data: &[u8]) -> bool {
    _match_office_open_xml(bin_data, "xl/")
}

/// Open document
pub fn is_odt(bin_data: &[u8]) -> bool {
    _match_open_document(bin_data, "text")
}

pub fn is_ods(bin_data: &[u8]) -> bool {
    _match_open_document(bin_data, "spreadsheet")
}

/// The supported mimetypes, in match order (magic numbers first, content
/// sniffing last).
static SUPPORTED_MIMETYPES: [MimetypeDef; 20] = [
    MimetypeDef { mimetype: "application/x-empty", extension: "", matcher: is_empty },
    MimetypeDef { mimetype: "image/svg+xml", extension: "svg", matcher: is_svg },
    MimetypeDef { mimetype: "text/xml", extension: "xml", matcher: is_xml },
    MimetypeDef { mimetype: "image/jpeg", extension: "jpg", matcher: is_jpg },
    MimetypeDef { mimetype: "image/png", extension: "png", matcher: is_png },
    MimetypeDef { mimetype: "image/gif", extension: "gif", matcher: is_gif },
    MimetypeDef { mimetype: "image/bmp", extension: "bmp", matcher: is_bmp },
    MimetypeDef { mimetype: "image/vnd.microsoft.icon", extension: "ico", matcher: is_ico },
    MimetypeDef { mimetype: "image/webp", extension: "webp", matcher: is_webp },
    MimetypeDef { mimetype: "application/pdf", extension: "pdf", matcher: is_pdf },
    MimetypeDef { mimetype: "application/msword", extension: "doc", matcher: is_doc },
    MimetypeDef { mimetype: "application/vnd.ms-excel", extension: "xls", matcher: is_xls },
    MimetypeDef { mimetype: "application/vnd.ms-powerpoint", extension: "ppt", matcher: is_ppt },
    MimetypeDef {
        mimetype: "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        extension: "docx",
        matcher: is_docx,
    },
    MimetypeDef {
        mimetype: "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        extension: "xlsx",
        matcher: is_xlsx,
    },
    MimetypeDef {
        mimetype: "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        extension: "pptx",
        matcher: is_pptx,
    },
    MimetypeDef {
        mimetype: "application/vnd.oasis.opendocument.text",
        extension: "odt",
        matcher: is_odt,
    },
    MimetypeDef {
        mimetype: "application/vnd.oasis.opendocument.spreadsheet",
        extension: "ods",
        matcher: is_ods,
    },
    MimetypeDef { mimetype: "application/zip", extension: "zip", matcher: is_zip },
    MimetypeDef { mimetype: "text/plain", extension: "txt", matcher: is_txt },
];

/// The extension pattern (`[\w-]+`, used with `fullmatch`).
static EXTENSION_PATTERN: Lazy<Regex> = Lazy::new(|| Regex::new(r"^[\w-]+$").unwrap());

/// `_magic_guess_mimetype(bin_data)` — needs the libmagic binding (`magic`
/// crate); the Rust port always uses [`_odoo_guess_mimetype`] instead.
#[allow(dead_code)]
fn _magic_guess_mimetype(bin_data: &[u8]) -> String {
    let _ = bin_data;
    todo!("TODO(port): mimetypes.py:47 requires the libmagic binding (python `magic` package); guess_mimetype uses the pure-Rust _odoo_guess_mimetype")
}

/// `_odoo_guess_mimetype(bin_data, default='application/octet-stream')`.
fn _odoo_guess_mimetype(bin_data: &[u8], default: &str) -> String {
    for supported_mimetype in SUPPORTED_MIMETYPES.iter() {
        if (supported_mimetype.matcher)(bin_data) {
            return supported_mimetype.mimetype.to_string();
        }
    }
    default.to_string()
}

/// `guess_mimetype(bin_data, default='application/octet-stream')`. The
/// libmagic branch of the Python module is never taken here (no `magic`
/// crate): the pure-Rust guesser is used.
pub fn guess_mimetype(bin_data: &[u8], default: &str) -> String {
    _odoo_guess_mimetype(bin_data, default)
}

/// `_odoo_guess_file_mimetype(path, default='application/octet-stream')`.
fn _odoo_guess_file_mimetype(path: &Path, default: &str) -> OdooResult<String> {
    use std::io::Read;
    let file = std::fs::File::open(path)?;
    let mut data = Vec::new();
    file.take(MIMETYPE_HEAD_SIZE as u64).read_to_end(&mut data)?;

    if data.len() == MIMETYPE_HEAD_SIZE && is_zip(&data) {
        // We need the whole file.
        data = std::fs::read(path)?;
    }
    let mimetype = _odoo_guess_mimetype(&data, "application/octet-stream");
    if mimetype.is_empty() {
        Ok(default.to_string())
    } else {
        Ok(mimetype)
    }
}

/// `guess_file_mimetype(path, default='application/octet-stream')`. The
/// libmagic branch (`magic.from_file`) is never taken here.
pub fn guess_file_mimetype(path: &Path, default: &str) -> OdooResult<String> {
    _odoo_guess_file_mimetype(path, default)
}

/// `mimetypes.guess_type(filename)`: `(mimetype, extension)` from the
/// extension database. Rust has no `mimetypes` module; `mime_guess` provides
/// the closest database (small differences in canonical extensions).
fn _guess_type(filename: &str) -> (Option<&'static str>, Option<&'static str>) {
    let mimetype = mime_guess::from_path(filename).first_raw();
    let extension = mimetype
        .and_then(mime_guess::get_mime_extensions_str)
        .and_then(|exts| exts.first().copied());
    (mimetype, extension)
}

/// `mimetypes.guess_extension(mimetype)`: the canonical extension for a
/// mimetype, with a leading dot.
fn _guess_extension(mimetype: &str) -> Option<String> {
    mime_guess::get_mime_extensions_str(mimetype)
        .and_then(|exts| exts.first().copied())
        .map(|ext| format!(".{ext}"))
}

/// Python `str.rpartition(sep)`.
fn rpartition(s: &str, sep: char) -> (&str, &str, &str) {
    match s.rfind(sep) {
        Some(i) => (&s[..i], &s[i..i + 1], &s[i + 1..]),
        None => ("", "", s),
    }
}

/// `get_extension(filename)`.
///
/// A file has no extension if it has no dot (ignoring the leading one of
/// hidden files) or if what follows the last dot is not a single word, e.g.
/// "Mr. Doe".
pub fn get_extension(filename: &str) -> String {
    let (_stem, dot, ext) = rpartition(filename.trim_start_matches('.'), '.');
    if dot.is_empty() || !EXTENSION_PATTERN.is_match(ext) {
        return String::new();
    }

    // Assume all 4-chars extensions to be valid extensions even if it is
    // not known from the mimetypes database. In /etc/mime.types, only 7%
    // known extensions are longer.
    if ext.chars().count() <= 4 {
        return format!(".{ext}").to_lowercase();
    }

    // Use the mimetype database to determine the extension of the file.
    let (guessed_mimetype, guessed_ext) = _guess_type(filename);
    if let Some(guessed_ext) = guessed_ext {
        return format!(".{guessed_ext}");
    }
    if guessed_mimetype.is_some() {
        return format!(".{ext}").to_lowercase();
    }

    // Unknown extension.
    String::new()
}

/// `fix_filename_extension(filename, mimetype)`.
///
/// Make sure the filename ends with an extension of the mimetype.
///
/// # Parameters
///
/// - `filename`: the filename with an unsafe extension
/// - `mimetype`: the mimetype detected reading the file's content
///
/// Returns the same filename if its extension matches the detected mimetype,
/// otherwise the same filename with the mimetype's extension added at the end.
pub fn fix_filename_extension(filename: &str, mimetype: &str) -> String {
    let (extension_mimetype, _) = _guess_type(filename);
    if extension_mimetype == Some(mimetype) {
        return filename.to_string();
    }

    let extension = get_extension(filename);
    if _OLECF_MIMETYPES.contains(&mimetype) && [".doc", ".xls", ".ppt"].contains(&extension.as_str())
    {
        return filename.to_string();
    }

    if mimetype == "application/zip" && [".docx", ".xlsx", ".pptx"].contains(&extension.as_str()) {
        return filename.to_string();
    }

    if let Some(extension) = _guess_extension(mimetype) {
        log::warn!(
            "File {:?} has an invalid extension for mimetype {:?}, adding {:?}",
            filename,
            mimetype,
            extension
        );
        return format!("{filename}{extension}");
    }

    log::warn!("File {:?} has an unknown extension for mimetype {:?}", filename, mimetype);
    filename.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Build a minimal ZIP archive with stored entries (no compression), like
    /// the fixtures of the Python tests.
    #[cfg(test)]
    fn make_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut central = Vec::new();
        for (name, data) in entries {
            let offset = out.len() as u32;
            let nb = name.as_bytes();
            // local file header
            out.extend_from_slice(b"PK\x03\x04");
            out.extend_from_slice(&20u16.to_le_bytes()); // version needed
            out.extend_from_slice(&0u16.to_le_bytes()); // flags
            out.extend_from_slice(&0u16.to_le_bytes()); // method: stored
            out.extend_from_slice(&0u16.to_le_bytes()); // mod time
            out.extend_from_slice(&0u16.to_le_bytes()); // mod date
            out.extend_from_slice(&0u32.to_le_bytes()); // crc32
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(nb.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes()); // extra len
            out.extend_from_slice(nb);
            out.extend_from_slice(data);
            // central directory header
            central.extend_from_slice(b"PK\x01\x02");
            central.extend_from_slice(&20u16.to_le_bytes()); // version made by
            central.extend_from_slice(&20u16.to_le_bytes()); // version needed
            central.extend_from_slice(&0u16.to_le_bytes()); // flags
            central.extend_from_slice(&0u16.to_le_bytes()); // method
            central.extend_from_slice(&0u16.to_le_bytes()); // mod time
            central.extend_from_slice(&0u16.to_le_bytes()); // mod date
            central.extend_from_slice(&0u32.to_le_bytes()); // crc32
            central.extend_from_slice(&(data.len() as u32).to_le_bytes());
            central.extend_from_slice(&(data.len() as u32).to_le_bytes());
            central.extend_from_slice(&(nb.len() as u16).to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes()); // extra len
            central.extend_from_slice(&0u16.to_le_bytes()); // comment len
            central.extend_from_slice(&0u16.to_le_bytes()); // disk start
            central.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
            central.extend_from_slice(&0u32.to_le_bytes()); // external attrs
            central.extend_from_slice(&offset.to_le_bytes());
            central.extend_from_slice(nb);
        }
        let cd_offset = out.len() as u32;
        let cd_size = central.len() as u32;
        out.extend_from_slice(&central);
        // end of central directory
        out.extend_from_slice(b"PK\x05\x06");
        out.extend_from_slice(&0u16.to_le_bytes()); // disk
        out.extend_from_slice(&0u16.to_le_bytes()); // cd disk
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_offset.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // comment len
        out
    }

    const ODF_TEXT: &str = "application/vnd.oasis.opendocument.text";
    const ODF_SHEET: &str = "application/vnd.oasis.opendocument.spreadsheet";

    #[test]
    fn test_images_magic_numbers() {
        assert!(is_bmp(b"BM..."));
        assert!(!is_bmp(b"PNG"));
        assert!(is_gif(b"GIF89a"));
        assert!(is_ico(&[0x00, 0x00, 0x01, 0x00, 0x01]));
        assert!(is_jpg(&[0xFF, 0xD8, 0xFF, 0xE0]));
        assert!(is_png(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]));
        assert!(!is_png(b"RIFF0000WEBP"));
        assert!(is_webp(b"RIFF\x00\x00\x00\x00WEBPVP8 "));
        assert!(!is_webp(b"RIFF\x00\x00\x00\x00WAVE"));
    }

    #[test]
    fn test_pdf_xml_txt_svg() {
        assert!(is_pdf(b"%PDF-1.7"));
        assert!(is_xml(b"<?xml version=\"1.0\"?>"));
        assert!(is_txt(b"hello world\n"));
        assert!(!is_txt(b"hello\x00world"));
        assert!(!is_txt(&[0xff, 0xfe]));
        assert!(is_svg(b"<svg xmlns=\"...\">x</svg>"));
        assert!(!is_svg(b"<div>svg</div>"));
    }

    #[test]
    fn test_is_zip() {
        assert!(is_zip(b"PK\x03\x04rest"));
        assert!(is_zip(b"PK\x05\x06"));
        assert!(is_zip(b"PK\x06\x06"));
        assert!(!is_zip(b"PK\x01\x02"));
    }

    fn cfbf_header() -> Vec<u8> {
        let mut v = vec![0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
        v.resize(1024, 0);
        v
    }

    #[test]
    fn test_is_doc() {
        let mut data = cfbf_header();
        data[512..516].copy_from_slice(&[0xEC, 0xA5, 0xC1, 0x00]);
        assert!(is_doc(&data));
        assert!(!is_doc(&cfbf_header()));
        assert!(is_doc(b"\x0D\x44\x4F\x43rest")); // Deskmate
    }

    #[test]
    fn test_is_xls() {
        let mut data = cfbf_header();
        data[512..520].copy_from_slice(&[0x09, 0x08, 0x10, 0x00, 0x00, 0x06, 0x05, 0x00]);
        assert!(is_xls(&data));
        assert!(!is_xls(&cfbf_header()));
        let mut data = cfbf_header();
        data[512..516].copy_from_slice(&[0xFD, 0xFF, 0xFF, 0xFF]);
        data[518] = 0x02;
        assert!(is_xls(&data));
    }

    #[test]
    fn test_is_ppt() {
        let mut data = cfbf_header();
        data[512..516].copy_from_slice(&[0xFD, 0xFF, 0xFF, 0xFF]);
        data[522..524].copy_from_slice(&[0x00, 0x00]);
        assert!(is_ppt(&data));
        assert!(!is_ppt(&cfbf_header()));
        let mut data = cfbf_header();
        data.resize(2304, 0);
        data[2072..2096].copy_from_slice(b"\x00\xB9\x29\xE8\x11\x00\x00\x00MS PowerPoint 97");
        assert!(is_ppt(&data));
    }

    #[test]
    fn test_is_docx_xlsx_pptx() {
        let docx = make_zip(&[("[Content_Types].xml", b"<Types/>"), ("word/document.xml", b"")]);
        assert!(is_docx(&docx));
        assert!(!is_xlsx(&docx));
        assert!(!is_pptx(&docx));
        let xlsx = make_zip(&[("[Content_Types].xml", b"<Types/>"), ("xl/workbook.xml", b"")]);
        assert!(is_xlsx(&xlsx));
        assert!(!is_docx(&xlsx));
        let pptx = make_zip(&[("[Content_Types].xml", b"<Types/>"), ("ppt/slides.xml", b"")]);
        assert!(is_pptx(&pptx));
        // missing [Content_Types].xml
        let plain = make_zip(&[("word/document.xml", b"")]);
        assert!(!is_docx(&plain));
        assert!(is_zip(&plain));
    }

    #[test]
    fn test_is_odt_ods() {
        let odt = make_zip(&[("mimetype", ODF_TEXT.as_bytes()), ("content.xml", b"")]);
        assert!(is_odt(&odt));
        assert!(!is_ods(&odt));
        let ods = make_zip(&[("mimetype", ODF_SHEET.as_bytes())]);
        assert!(is_ods(&ods));
        assert!(!is_odt(&ods));
        // no mimetype entry
        let other = make_zip(&[("content.xml", b"")]);
        assert!(!is_odt(&other));
        // invalid mimetype content
        let bad = make_zip(&[("mimetype", b"no slash here")]);
        assert!(!is_odt(&bad));
    }

    #[test]
    fn test_guess_mimetype() {
        assert_eq!(guess_mimetype(b"", ""), "application/x-empty");
        assert_eq!(guess_mimetype(b"", "application/octet-stream"), "application/x-empty");
        assert_eq!(
            guess_mimetype(&[0x89, b'P', b'N', b'G'], "application/octet-stream"),
            "image/png"
        );
        assert_eq!(guess_mimetype(b"plain text", "application/octet-stream"), "text/plain");
        assert_eq!(guess_mimetype(b"<svg></svg>", "application/octet-stream"), "image/svg+xml");
        let docx = make_zip(&[("[Content_Types].xml", b""), ("word/document.xml", b"")]);
        assert_eq!(
            guess_mimetype(&docx, "application/octet-stream"),
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
        );
        let odt = make_zip(&[("mimetype", ODF_TEXT.as_bytes())]);
        assert_eq!(
            guess_mimetype(&odt, "application/octet-stream"),
            "application/vnd.oasis.opendocument.text"
        );
        assert_eq!(guess_mimetype(&[0xff, 0xfe, 0x00], "application/octet-stream"), "application/octet-stream");
        assert_eq!(guess_mimetype(&[0xff, 0xfe, 0x00], "text/plain"), "text/plain");
    }

    #[test]
    fn test_guess_file_mimetype() {
        let dir = std::env::temp_dir().join("odoo_tools_mimetypes_test");
        std::fs::create_dir_all(&dir).unwrap();
        let png_path = dir.join("probe.png");
        std::fs::write(&png_path, [0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]).unwrap();
        assert_eq!(guess_file_mimetype(&png_path, "application/octet-stream").unwrap(), "image/png");
        let txt_path = dir.join("probe.txt");
        std::fs::write(&txt_path, b"plain").unwrap();
        assert_eq!(guess_file_mimetype(&txt_path, "application/octet-stream").unwrap(), "text/plain");
        let zip_path = dir.join("probe.zip");
        std::fs::write(&zip_path, make_zip(&[("mimetype", ODF_TEXT.as_bytes())])).unwrap();
        assert_eq!(
            guess_file_mimetype(&zip_path, "application/octet-stream").unwrap(),
            "application/vnd.oasis.opendocument.text"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_get_extension() {
        assert_eq!(get_extension("file.txt"), ".txt");
        assert_eq!(get_extension("file.TXT"), ".txt");
        assert_eq!(get_extension("archive.tar.gz"), ".gz");
        assert_eq!(get_extension("Mr. Doe"), "");
        assert_eq!(get_extension(".hidden"), "");
        assert_eq!(get_extension("file."), "");
        assert_eq!(get_extension("no_extension"), "");
        // > 4 chars and not in the mimetypes database: unknown extension
        assert_eq!(get_extension("weird--ext.wtf_is_this"), "");
        assert_eq!(get_extension("long.unknown_ext"), "");
    }

    #[test]
    fn test_fix_filename_extension() {
        assert_eq!(fix_filename_extension("report.txt", "text/plain"), "report.txt");
        assert_eq!(fix_filename_extension("report.txt", "image/png"), "report.txt.png");
        assert_eq!(fix_filename_extension("doc.docx", "application/zip"), "doc.docx");
        assert_eq!(fix_filename_extension("sheet.xlsx", "application/zip"), "sheet.xlsx");
        assert_eq!(fix_filename_extension("doc.doc", "application/x-ole-storage"), "doc.doc");
        // no known extension for the mimetype: unchanged
        assert_eq!(fix_filename_extension("file.raw", "application/x-unknown"), "file.raw");
    }
}
