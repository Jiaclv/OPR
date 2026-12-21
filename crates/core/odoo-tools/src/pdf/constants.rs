//! Port of `odoo/tools/pdf/constants.py` (unit: tools-h).
//!
//! The Python module declares `StrEnum` classes; here the members are string
//! constants grouped in unit structs with the same names.

/// Constants representing standard keys used in the PDF Trailer dictionary.
///
/// These keys are defined in **ISO 32000-1 (Section 7.5.5)** and are used
/// to locate critical parts of the document structure.
pub struct TrailerKeys;

impl TrailerKeys {
    /// Points to the Document Catalog (root of the object graph)
    pub const ROOT: &'static str = "/Root";
    /// Points to the Encryption Dictionary (if protected)
    pub const ENCRYPT: &'static str = "/Encrypt";
    /// An array of two byte-strings forming the unique file identifier
    pub const ID: &'static str = "/ID";
    /// Points to the Information Dictionary (Metadata: Author, Title...)
    pub const INFO: &'static str = "/Info";
    /// Total number of objects in the document's XRef table
    pub const SIZE: &'static str = "/Size";
    /// Byte offset to the previous XRef table (essential for incremental updates)
    pub const PREV: &'static str = "/Prev";
    /// Type of the trailer
    pub const TYPE: &'static str = "/Type";
}

/// TABLE 3.27 Entries in a page object.
pub struct PageAttributes;

impl PageAttributes {
    /// name, required; must be /Page
    pub const TYPE: &'static str = "/Type";
    /// dictionary, required if there are any
    pub const RESOURCES: &'static str = "/Resources";
    /// stream or array, optional
    pub const CONTENTS: &'static str = "/Contents";
    /// array, optional; an array of annotations
    pub const ANNOTS: &'static str = "/Annots";
    /// byte string, optional
    pub const ID: &'static str = "/ID";
}

/// §7.7.2 of the 1.7 and 2.0 references.
pub struct CatalogDictionary;

impl CatalogDictionary {
    /// dictionary, optional
    pub const ACRO_FORM: &'static str = "/AcroForm";
}

pub struct InteractiveFormDictEntries;

impl InteractiveFormDictEntries {
    pub const SIG_FLAGS: &'static str = "/SigFlags";
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trailer_keys_values() {
        assert_eq!(TrailerKeys::ROOT, "/Root");
        assert_eq!(TrailerKeys::PREV, "/Prev");
        assert_eq!(PageAttributes::ANNOTS, "/Annots");
        assert_eq!(CatalogDictionary::ACRO_FORM, "/AcroForm");
        assert_eq!(InteractiveFormDictEntries::SIG_FLAGS, "/SigFlags");
    }
}
