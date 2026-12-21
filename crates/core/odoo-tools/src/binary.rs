//! Port of `odoo/tools/binary.py` (unit: tools-b).
//!
//! `BinaryValue` is the value of a binary field in cache and on records: a
//! proxy to the value's content as bytes. In Python it is an abstract class
//! implemented by `BinaryBytes`; here it is a trait with default methods and
//! `BinaryBytes` is the static implementation. The `Buffer` protocol dunder
//! (`__buffer__`) and the copy dunders have no Rust equivalent (slices and
//! moves cover them).

use std::fmt;
use std::io::Cursor;
use std::sync::{Mutex, MutexGuard};

use base64::Engine as _;
use once_cell::sync::Lazy;
use sha2::{Digest, Sha256};

use odoo::prelude::*;

/// Python `hashlib.sha256(data).hexdigest()`.
fn binary_checksum(content: &[u8]) -> String {
    hex::encode(Sha256::digest(content))
}

/// Value of a binary field in cache and on records. It is a proxy object to
/// the value's content as bytes, enabling getting the content in a lazy way
/// (for performance). Abstract trait.
pub trait BinaryValue {
    /// The `bytes` (the `content` property).
    fn content(&self) -> &[u8];

    /// Optional name that the file should have (the `filename` property).
    fn filename(&self) -> &str {
        ""
    }

    /// Guessed mimetype (the `mimetype` property).
    fn mimetype(&self) -> String {
        crate::mimetypes::guess_mimetype(self.content(), "")
    }

    /// Length of the binary (the `size` property).
    fn size(&self) -> usize {
        self.content().len()
    }

    /// Compatibility for requests to detect the size (the `len` property).
    fn len(&self) -> usize {
        self.size()
    }

    /// Open the value's content as an IO stream (`open()`, an `io.BytesIO`).
    fn open(&self) -> Cursor<&[u8]> {
        Cursor::new(self.content())
    }

    /// Return the content encoded as a base64 string (`to_base64()`).
    fn to_base64(&self) -> String {
        base64::engine::general_purpose::STANDARD.encode(self.content())
    }

    /// Decode the raw contents to a string (`decode()`). `errors` is
    /// `"strict"` by default in Python; `"strict"` raises on decoding errors,
    /// anything else replaces them. BOM sniffing is not done (Python's
    /// `bytes.decode` decodes with the given codec only). The codec lookup
    /// runs through `codecs.lookup` with the aliases registered by
    /// `odoo/_monkeypatches/site.py` (see
    /// [`crate::_monkeypatches::site::lookup_encoding`]).
    fn decode(&self, encoding: &str, errors: &str) -> OdooResult<String> {
        let encoding = crate::_monkeypatches::site::lookup_encoding(encoding)
            .ok_or_else(|| OdooError::internal(format!("unknown encoding: {encoding}")))?;
        let (decoded, had_errors) = encoding.decode_without_bom_handling(self.content());
        if errors == "strict" && had_errors {
            return Err(OdooError::internal(format!(
                "'{}' codec can't decode byte in position: invalid data",
                encoding.name()
            )));
        }
        Ok(decoded.into_owned())
    }

    /// Unique value for this attachment. Changes with the value (the
    /// `checksum` property).
    fn checksum(&self) -> String {
        binary_checksum(self.content())
    }

    /// `bytes(self)` (`__bytes__`).
    fn to_bytes(&self) -> &[u8] {
        self.content()
    }

    /// `bool(self)` (`__bool__`): the Python mapping/bytes truthiness.
    fn is_empty(&self) -> bool {
        self.content().is_empty()
    }
}

/// Static binary value (`BinaryBytes`).
#[derive(Debug)]
pub struct BinaryBytes {
    data: Vec<u8>,
    filename: String,
    checksum: Mutex<Option<String>>,
    mimetype: Mutex<Option<String>>,
}

impl BinaryBytes {
    /// `BinaryBytes(data, filename='')`.
    pub fn new(data: impl Into<Vec<u8>>, filename: &str) -> Self {
        // force bytes; `filename or ''` keeps an empty filename empty
        BinaryBytes {
            data: data.into(),
            filename: filename.to_string(),
            checksum: Mutex::new(None),
            mimetype: Mutex::new(None),
        }
    }

    fn lock_checksum(&self) -> MutexGuard<'_, Option<String>> {
        self.checksum.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn lock_mimetype(&self) -> MutexGuard<'_, Option<String>> {
        self.mimetype.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl BinaryValue for BinaryBytes {
    fn content(&self) -> &[u8] {
        &self.data
    }

    fn filename(&self) -> &str {
        &self.filename
    }

    fn checksum(&self) -> String {
        self.lock_checksum()
            .get_or_insert_with(|| binary_checksum(&self.data))
            .clone()
    }

    fn mimetype(&self) -> String {
        self.lock_mimetype()
            .get_or_insert_with(|| crate::mimetypes::guess_mimetype(&self.data, ""))
            .clone()
    }
}

impl Clone for BinaryBytes {
    /// `BinaryValue` is immutable from the point of view of the API
    /// (`__copy__`/`__deepcopy__` return the same object); the cached
    /// checksum/mimetype are not shared between clones.
    fn clone(&self) -> Self {
        BinaryBytes {
            data: self.data.clone(),
            filename: self.filename.clone(),
            checksum: Mutex::new(self.checksum.lock().map(|g| g.clone()).unwrap_or_default()),
            mimetype: Mutex::new(self.mimetype.lock().map(|g| g.clone()).unwrap_or_default()),
        }
    }
}

impl fmt::Display for BinaryBytes {
    /// `repr(b)`: `Binary(b'...', filename='...')`, data truncated after 27 bytes.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let data = self.data.as_slice();
        if data.len() > 30 {
            let mut repr = py_repr_bytes(&data[..27]);
            // Python: data = data[:27] + b'...' — the dots sit inside b'...'
            repr.insert_str(repr.len() - 1, "...");
            write!(f, "Binary({repr}, filename='{}')", self.filename)
        } else {
            write!(f, "Binary({}, filename='{}')", py_repr_bytes(data), self.filename)
        }
    }
}

/// Python `repr(b'...')`.
fn py_repr_bytes(data: &[u8]) -> String {
    let mut out = String::from("b'");
    for &c in data {
        match c {
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            b'\t' => out.push_str("\\t"),
            b'\\' => out.push_str("\\\\"),
            b'\'' => out.push_str("\\'"),
            0x20..=0x7e => out.push(c as char),
            _ => out.push_str(&format!("\\x{c:02x}")),
        }
    }
    out.push('\'');
    out
}

/// `EMPTY_BINARY = BinaryBytes(b'')`.
pub static EMPTY_BINARY: Lazy<BinaryBytes> = Lazy::new(|| BinaryBytes::new(Vec::<u8>::new(), ""));

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_content_and_size() {
        let b = BinaryBytes::new("hello", "greeting.txt");
        assert_eq!(b.content(), b"hello");
        assert_eq!(b.size(), 5);
        assert_eq!(b.len(), 5);
        assert_eq!(b.filename(), "greeting.txt");
        assert!(!b.is_empty());
    }

    #[test]
    fn test_default_filename() {
        let b = BinaryBytes::new(b"x", "");
        assert_eq!(b.filename(), "");
    }

    #[test]
    fn test_to_base64() {
        let b = BinaryBytes::new("hello", "");
        assert_eq!(b.to_base64(), "aGVsbG8=");
    }

    #[test]
    fn test_checksum() {
        // sha256("hello")
        let b = BinaryBytes::new("hello", "");
        assert_eq!(
            b.checksum(),
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
        );
    }

    #[test]
    fn test_decode() {
        let b = BinaryBytes::new("caf\u{e9}", "");
        assert_eq!(b.decode("utf-8", "strict").unwrap(), "caf\u{e9}");
        let bad = BinaryBytes::new([0xff, 0xfe], "");
        assert!(bad.decode("utf-8", "strict").is_err());
        assert_eq!(bad.decode("utf-8", "replace").unwrap(), "\u{fffd}\u{fffd}");
    }

    #[test]
    fn test_mimetype() {
        // PNG magic number
        let png: &[u8] = &[0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a];
        let b = BinaryBytes::new(png, "pic.png");
        assert_eq!(b.mimetype(), "image/png");
    }

    #[test]
    fn test_empty_binary() {
        assert!(EMPTY_BINARY.is_empty());
        assert_eq!(EMPTY_BINARY.size(), 0);
        assert_eq!(EMPTY_BINARY.filename(), "");
    }

    #[test]
    fn test_open_cursor() {
        let b = BinaryBytes::new("hello", "");
        let mut cursor = b.open();
        use std::io::Read;
        let mut buf = String::new();
        cursor.read_to_string(&mut buf).unwrap();
        assert_eq!(buf, "hello");
    }

    #[test]
    fn test_repr_truncates() {
        let long: Vec<u8> = (0..40u8).collect();
        let b = BinaryBytes::new(long, "f");
        let repr = b.to_string();
        // 27 bytes then b'...' — the dots are inside the b'...'
        assert!(repr.starts_with("Binary(b'\\x00\\x01"), "got {repr}");
        assert!(repr.ends_with("\\x19\\x1a...', filename='f')"), "got {repr}");
        let short = BinaryBytes::new(b"abc", "");
        assert_eq!(short.to_string(), "Binary(b'abc', filename='')");
    }
}
