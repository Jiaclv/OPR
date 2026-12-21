//! Port of `odoo/tools/pdf/incremental_writer.py` (unit: tools-h).
//!
//! Low-level writer for PDF Incremental Updates (ISO 32000-1:2008, Section 7.5.6).
//!
//! (Ref: ISO 32000-1:2008 / https://opensource.adobe.com/dc-acrobat-sdk-docs/pdfstandards/PDF32000_2008.pdf)
//!
//! Manages the PDF output stream and appends incremental updates, including
//! modified objects, an updated XRef table (or stream), and a new trailer,
//! without changing the original PDF bytes.
//!
//! Python serializes pypdf objects through `obj_data.write_to_stream()`;
//! lopdf does not export its own object serializer (`lopdf::Writer` is
//! private), so this port carries a byte-identical re-implementation
//! ([`serialize_object`]/[`write_increment_object`]) with a custom branch for
//! the signature placeholders (see [`crate::pdf::signature`]) whose
//! serialization must be byte-stable.

use std::collections::BTreeMap;
use std::rc::Rc;

use lopdf::{Dictionary as PdfDictionary, Object as PdfObject, ObjectId, StringFormat};
use lopdf::Stream as PdfStream;

use odoo::prelude::*;

use super::constants::TrailerKeys as TK;
use super::incremental_pdf_merge::{IncrementedObjects, SharedObject};
use super::signature::{BYTE_RANGE_SLOT_LEN, CONTENTS_PLACEHOLDER_LEN};
use super::PdfReader;

/// Offsets recorded while serializing the signature placeholders: the absolute
/// position of the `/Contents` hex window and of the `/ByteRange` slot in the
/// output. The equivalent of the Python placeholders recording their own
/// offsets in `write_to_stream`.
#[derive(Default, Debug, Clone)]
pub struct PlaceholderTracker {
    /// The signature dictionary being written (identified by cell).
    pub signature_object: Option<SharedObject>,
    /// Absolute offset of the first hex char (after '<').
    pub hex_start: Option<usize>,
    /// Absolute offset of '>' (exclusive end of hex).
    pub hex_end: Option<usize>,
    /// Absolute offset of '['.
    pub byte_range_start: Option<usize>,
    /// Absolute offset just past ']'.
    pub byte_range_end: Option<usize>,
}

/// Low-level writer for PDF Incremental Updates.
pub struct IncrementalWriter {
    /// The full output, original bytes first (`output_stream` in Python).
    output_stream: Vec<u8>,
}

impl IncrementalWriter {
    /// Loads the PDF and seeks to EOF to prepare for appending modifications.
    ///
    /// * `pdf_raw`: the binary content of the original PDF file.
    pub fn new(pdf_raw: &[u8]) -> IncrementalWriter {
        IncrementalWriter {
            output_stream: pdf_raw.to_vec(),
        }
    }

    /// Returns the full binary content of the stream.
    pub fn get_output_stream_value(&self) -> &[u8] {
        &self.output_stream
    }

    /// Returns the PDF /Size limit (highest object ID + 1), which doubles as
    /// the next available object ID for new incremented objects.
    ///
    /// Calculates it mathematically if missing from the trailer.
    pub fn get_next_object_id(&self, pdf_reader: &PdfReader) -> OdooResult<u32> {
        // Trust that the trailer contains a size first (standard behaviour)
        let size = pdf_reader
            .document
            .trailer
            .get(b"Size")
            .and_then(PdfObject::as_i64)
            .ok()
            .filter(|&size| size > 0);

        // If size is missing, the xref was damaged and the reader rebuilt it by
        // scanning the file, so recover the highest ID from the entries it
        // parsed.
        match size {
            Some(size) => Ok(u32::try_from(size).map_err(|_| {
                OdooError::internal(format!("trailer /Size {size} does not fit a PDF object id"))
            })?),
            None => Ok(pdf_reader
                .document
                .reference_table
                .entries
                .keys()
                .copied()
                .max()
                .unwrap_or(0)
                + 1),
        }
    }

    /// Appends an Incremental Update section (ISO 32000-1:2008, Section 7.5.6)
    /// to the stream: serializes the modified objects, then writes the new
    /// XRef (table or stream) and trailer.
    ///
    /// * `pdf_reader`: the reader instance representing the current PDF state.
    /// * `incremented_objects`: modified objects keyed by `(object_id, generation)`.
    /// * `placeholders`: records the byte offsets of the signature placeholders
    ///   while they are serialized.
    ///
    /// Returns the xref entries written, keyed by `(object_id, generation)`, or
    /// `None` if there was nothing to write.
    pub fn write_incremental_update(
        &mut self,
        pdf_reader: &PdfReader,
        incremented_objects: &IncrementedObjects,
        placeholders: &mut PlaceholderTracker,
    ) -> OdooResult<Option<BTreeMap<ObjectId, usize>>> {
        if incremented_objects.is_empty() {
            return Ok(None);
        }

        let original_startxref = self._find_last_startxref(self.get_output_stream_value())?;

        // Check if the original PDF uses an XRef stream.
        // pypdf strips /Type /XRef from the trailer dict.
        // Check the raw bytes at original_startxref: if it does not start with
        // 'xref', it is an object representing an XRef stream.
        let mut is_xref_stream = pdf_reader
            .document
            .trailer
            .get(b"Type")
            .and_then(PdfObject::as_name)
            .map(|name| name == b"XRef")
            .unwrap_or(false);
        if !is_xref_stream {
            let raw_data = self.get_output_stream_value();
            let end = (original_startxref + 20).min(raw_data.len());
            let target_bytes = raw_data.get(original_startxref..end).unwrap_or(&[]);
            let target_bytes = lstrip(target_bytes);
            if !target_bytes.is_empty() && !target_bytes.starts_with(b"xref") {
                is_xref_stream = true;
            }
        }

        let size = self.get_next_object_id(pdf_reader)?;

        let mut new_xref_entries = self._write_objects(incremented_objects, placeholders)?;

        if is_xref_stream {
            self._write_xref_stream(pdf_reader, &mut new_xref_entries, original_startxref, size, placeholders)?;
        } else {
            let (xref_start, max_entry_id) = self._write_xref_table(&mut new_xref_entries)?;
            let new_size = std::cmp::max(size.saturating_sub(1), max_entry_id) + 1;
            self._write_trailer(pdf_reader, original_startxref, xref_start, new_size, placeholders)?;
        }

        Ok(Some(new_xref_entries))
    }

    /// Writes each incremented object block and returns its final byte offset
    /// mapping for the XRef.
    fn _write_objects(
        &mut self,
        incremented_objects: &IncrementedObjects,
        placeholders: &mut PlaceholderTracker,
    ) -> OdooResult<BTreeMap<ObjectId, usize>> {
        let output = &mut self.output_stream;
        output.push(b'\n');
        let mut xref_entries = BTreeMap::new();
        // BTreeMap iterates in (id, generation) order, like Python's sorted().
        for ((obj_id, obj_gen), obj_data) in incremented_objects {
            xref_entries.insert((*obj_id, *obj_gen), output.len());
            output.extend_from_slice(format!("{obj_id} {obj_gen} obj").as_bytes());
            let is_signature_dict = placeholders
                .signature_object
                .as_ref()
                .is_some_and(|signature| Rc::ptr_eq(signature, obj_data));
            write_increment_object(output, &obj_data.borrow(), is_signature_dict, placeholders)?;
            output.extend_from_slice(b"\nendobj\n");
        }

        Ok(xref_entries)
    }

    /// Writes a binary XRef stream (ISO 32000-1:2008, Section 7.5.8) for an
    /// incremental update, replacing the older plain-text `xref` table and
    /// trailer with a single binary stream object.
    fn _write_xref_stream(
        &mut self,
        pdf_reader: &PdfReader,
        xref_entries: &mut BTreeMap<ObjectId, usize>,
        original_startxref: usize,
        original_size: u32,
        placeholders: &mut PlaceholderTracker,
    ) -> OdooResult<()> {
        let output = &mut self.output_stream;

        let xref_start_offset = output.len();

        // Object 0 (Sentinel Entry):
        if !xref_entries.contains_key(&(0, 65535)) {
            xref_entries.insert((0, 65535), 0);
        }

        let max_obj_id = xref_entries.keys().map(|key| key.0).max().unwrap_or(0);

        // Calculate the ID for this XRef stream as it will be written as a new
        // object (next available ID)
        let current_highest_id = std::cmp::max(original_size.saturating_sub(1), max_obj_id);
        let xref_stream_obj_id = current_highest_id + 1;

        // Add the XRef Stream itself to the xref entries
        // XRef streams always have a generation of 0
        xref_entries.insert((xref_stream_obj_id, 0), xref_start_offset);

        let sorted_ids: Vec<ObjectId> = xref_entries.keys().copied().collect();
        let mut index_array: Vec<i64> = Vec::new();
        let mut stream_data: Vec<u8> = Vec::new();

        let mut i = 0;
        while i < sorted_ids.len() {
            let start_j = i;
            // Check contiguous chunks using the Object ID
            while i + 1 < sorted_ids.len() && sorted_ids[i + 1].0 == sorted_ids[i].0 + 1 {
                i += 1;
            }

            let chunk_ids = &sorted_ids[start_j..=i];

            // Add to /Index array: [First Object ID, Count]
            index_array.push(chunk_ids[0].0 as i64);
            index_array.push(chunk_ids.len() as i64);

            for (oid, ogen) in chunk_ids {
                // Append the object entry to the xref stream data.
                // Format ">B I H" packs 7 bytes in Big-Endian order (required for
                // PDF streams):
                //  > : Big-endian byte order
                //  B : Unsigned char (1 byte)   -> Entry Type (0, 1, or 2)
                //  I : Unsigned int (4 bytes)   -> Byte Offset (or Next Free Object ID)
                //  H : Unsigned short (2 bytes) -> Generation Number
                if *oid == 0 {
                    // Required sentinel entry (Object 0) for the free object linked
                    // list. Packs: [Type=0 (Free), Next_Free_Obj=0 (End of list),
                    // Max_Generation=65535]
                    pack_xref_entry(&mut stream_data, 0, 0, 65535);
                } else {
                    let offset = xref_entries[&(*oid, *ogen)];
                    // Type 1 entries define objects that are in use but are not
                    // compressed. Packs: [Type=1, Absolute_Byte_Offset, Generation_Number]
                    pack_xref_entry(&mut stream_data, 1, offset as u32, *ogen);
                }
            }
            i += 1;
        }

        let stream_content_bytes = stream_data;
        let stream_length = stream_content_bytes.len();

        let trailer = &pdf_reader.document.trailer;
        let mut dict = PdfDictionary::new();
        dict.set("Type", "XRef");
        dict.set("Size", i64::from(xref_stream_obj_id + 1));
        dict.set(
            "Root",
            trailer
                .get(b"Root")
                .cloned()
                .map_err(|e| lopdf_err_msg(format!("trailer has no {}", TK::ROOT), e))?,
        );
        dict.set("Prev", original_startxref as i64);
        // /W defines the byte widths for the 3 columns in the XRef stream:
        // [Type, Offset, Generation]
        // - 1 byte for Type: The PDF spec only uses types 0, 1, and 2, which fit in one
        //   byte.
        // - 4 bytes for Offset: Supports byte offsets for PDFs up to ~4.29 GB.
        // - 2 bytes for Generation: Perfectly fits 65,535, the maximum allowed
        //   generation number.
        dict.set("W", vec![1i64.into(), 4i64.into(), 2i64.into()]);
        dict.set("Index", index_array.into_iter().map(PdfObject::from).collect::<Vec<_>>());
        dict.set("Length", stream_length as i64);
        if let Ok(info) = trailer.get(b"Info") {
            dict.set("Info", info.clone());
        }
        if let Ok(id) = trailer.get(b"ID") {
            dict.set("ID", id.clone());
        }
        if let Ok(encrypt) = trailer.get(b"Encrypt") {
            dict.set("Encrypt", encrypt.clone());
        }

        let xref_stream = PdfStream {
            dict,
            content: stream_content_bytes,
            allows_compression: true,
            start_position: None,
        };

        output.extend_from_slice(format!("{xref_stream_obj_id} 0 obj\n").as_bytes());
        write_increment_object(output, &PdfObject::Stream(xref_stream), false, placeholders)?;
        output.extend_from_slice(b"\nendobj\n");

        output.extend_from_slice(format!("startxref\n{xref_start_offset}\n%%EOF\n").as_bytes());

        Ok(())
    }

    /// Writes the Cross-Reference (XRef) table to the output stream.
    fn _write_xref_table(
        &mut self,
        xref_entries: &mut BTreeMap<ObjectId, usize>,
    ) -> OdooResult<(usize, u32)> {
        // ISO 32000-1:2008 §7.5.4 - XRef table split into subsections for sparse
        // Object ID ranges.
        let xref_start = self.output_stream.len();
        self.output_stream.extend_from_slice(b"xref\n");

        // Object 0: mandatory free-list sentinel (offset=0, gen=65535, type='f').
        if !xref_entries.contains_key(&(0, 65535)) {
            xref_entries.insert((0, 65535), 0);
        }

        let sorted_ids: Vec<ObjectId> = xref_entries.keys().copied().collect();
        let mut i = 0;
        while i < sorted_ids.len() {
            let start_j = i;
            while i + 1 < sorted_ids.len() && sorted_ids[i + 1].0 == sorted_ids[i].0 + 1 {
                i += 1;
            }

            let chunk_ids = &sorted_ids[start_j..=i];
            let start_id = chunk_ids[0].0;
            self.output_stream
                .extend_from_slice(format!("{start_id} {}\n", chunk_ids.len()).as_bytes());
            for (oid, ogen) in chunk_ids {
                if *oid == 0 {
                    self.output_stream
                        .extend_from_slice(format!("{:0>10} {:0>5} f \n", 0, 65535).as_bytes());
                } else {
                    let offset = xref_entries[&(*oid, *ogen)];
                    self.output_stream
                        .extend_from_slice(format!("{:0>10} {:0>5} n \n", offset, ogen).as_bytes());
                }
            }

            i += 1;
        }

        Ok((xref_start, sorted_ids.last().map(|id| id.0).unwrap_or(0)))
    }

    /// Writes the trailer dictionary and the final end-of-file markers.
    fn _write_trailer(
        &mut self,
        pdf_reader: &PdfReader,
        original_startxref: usize,
        xref_start: usize,
        size: u32,
        placeholders: &mut PlaceholderTracker,
    ) -> OdooResult<()> {
        // ISO 32000-1:2008 §7.5.5 - Incremental update trailer: chains /Prev,
        // carries forward /Root, /ID, /Encrypt.
        self.output_stream.extend_from_slice(b"trailer\n");
        let trailer = &pdf_reader.document.trailer;
        let mut dict = PdfDictionary::new();
        dict.set("Size", i64::from(size));
        dict.set(
            "Root",
            trailer
                .get(b"Root")
                .cloned()
                .map_err(|e| lopdf_err_msg(format!("trailer has no {}", TK::ROOT), e))?,
        );
        dict.set("Prev", original_startxref as i64);
        if let Ok(info) = trailer.get(b"Info") {
            dict.set("Info", info.clone());
        }
        if let Ok(id) = trailer.get(b"ID") {
            dict.set("ID", id.clone());
        }
        if let Ok(encrypt) = trailer.get(b"Encrypt") {
            dict.set("Encrypt", encrypt.clone());
        }

        write_increment_object(&mut self.output_stream, &PdfObject::Dictionary(dict), false, placeholders)?;
        self.output_stream
            .extend_from_slice(format!("\nstartxref\n{xref_start}\n%%EOF\n").as_bytes());

        Ok(())
    }

    /// Scans backwards to find the byte offset of the previously saved XRef
    /// block.
    fn _find_last_startxref(&self, data: &[u8]) -> OdooResult<usize> {
        // Search from end of file for startxref
        let idx = data
            .windows(b"startxref".len())
            .rposition(|window| window == b"startxref");
        let idx = match idx {
            Some(idx) => idx,
            None => return Ok(0),
        };

        let rest = &data[idx..];
        let line = rest
            .split(|&byte| byte == b'\n')
            .nth(1)
            .ok_or_else(|| OdooError::internal("Malformed PDF: could not parse the last startxref offset."))?;
        let line = std::str::from_utf8(line)
            .map_err(|_| OdooError::internal("Malformed PDF: could not parse the last startxref offset."))?
            .trim();
        line.parse::<usize>()
            .map_err(|_| OdooError::internal("Malformed PDF: could not parse the last startxref offset."))
    }
}

fn lopdf_err_msg(context: impl std::fmt::Display, e: lopdf::Error) -> OdooError {
    OdooError::internal(format!("{context}: {e}"))
}

/// `bytes.lstrip()`.
fn lstrip(bytes: &[u8]) -> &[u8] {
    let mut start = 0;
    while start < bytes.len() && bytes[start].is_ascii_whitespace() {
        start += 1;
    }
    &bytes[start..]
}

/// `struct.pack(">B I H", entry_type, offset, generation)`.
fn pack_xref_entry(out: &mut Vec<u8>, entry_type: u8, offset: u32, generation: u16) {
    out.push(entry_type);
    out.extend_from_slice(&offset.to_be_bytes());
    out.extend_from_slice(&generation.to_be_bytes());
}

/// pypdf's `Writer.need_separator`: a space is required before such values.
fn need_separator(object: &PdfObject) -> bool {
    matches!(
        object,
        PdfObject::Null | PdfObject::Boolean(_) | PdfObject::Integer(_) | PdfObject::Real(_) | PdfObject::Reference(_)
    )
}

/// Serialize an object with no placeholder handling (`hash_value` of the
/// merge module uses this as its object fingerprint).
pub(crate) fn serialize_object(out: &mut Vec<u8>, object: &PdfObject) -> OdooResult<()> {
    write_increment_object(out, object, false, &mut PlaceholderTracker::default())
}

/// Escape a name like lopdf's `Writer::write_name`: white-space and delimiter
/// characters, and bytes outside 33..=126, go out as `#XX` sequences.
fn write_name(out: &mut Vec<u8>, name: &[u8]) {
    out.push(b'/');
    for &byte in name {
        if b" \t\n\r\x0C()<>[]{}/%#".contains(&byte) || !(33..=126).contains(&byte) {
            out.extend_from_slice(format!("#{byte:02X}").as_bytes());
        } else {
            out.push(byte);
        }
    }
}

/// Serialize an incremented object, like pypdf's `write_to_stream`.
///
/// When `in_signature_dict` is set, the `/Contents` and `/ByteRange` entries of
/// the signature dictionary are written through their placeholder forms, which
/// record their absolute offsets in `tracker` (the custom serialization the
/// `_SignatureContentsPlaceholder`/`_ByteRangePlaceholder` classes own in
/// Python).
fn write_increment_object(
    out: &mut Vec<u8>,
    object: &PdfObject,
    in_signature_dict: bool,
    tracker: &mut PlaceholderTracker,
) -> OdooResult<()> {
    match object {
        PdfObject::Dictionary(dict) if in_signature_dict => {
            write_signature_dict(out, dict, tracker)
        }
        PdfObject::Dictionary(dict) => {
            out.extend_from_slice(b"<<");
            for (key, value) in dict {
                write_name(out, key);
                if need_separator(value) {
                    out.push(b' ');
                }
                write_increment_object(out, value, false, tracker)?;
            }
            out.extend_from_slice(b">>");
            Ok(())
        }
        PdfObject::Stream(stream) => {
            out.extend_from_slice(b"<<");
            for (key, value) in &stream.dict {
                write_name(out, key);
                if need_separator(value) {
                    out.push(b' ');
                }
                write_increment_object(out, value, false, tracker)?;
            }
            out.extend_from_slice(b">>");
            out.extend_from_slice(b"stream\n");
            out.extend_from_slice(&stream.content);
            out.extend_from_slice(b"\nendstream");
            Ok(())
        }
        PdfObject::Array(array) => {
            out.push(b'[');
            let mut first = true;
            for item in array {
                if first {
                    first = false;
                } else if need_separator(item) {
                    out.push(b' ');
                }
                write_increment_object(out, item, false, tracker)?;
            }
            out.push(b']');
            Ok(())
        }
        PdfObject::Null => {
            out.extend_from_slice(b"null");
            Ok(())
        }
        PdfObject::Boolean(value) => {
            out.extend_from_slice(if *value { b"true" } else { b"false" });
            Ok(())
        }
        PdfObject::Integer(value) => {
            out.extend_from_slice(value.to_string().as_bytes());
            Ok(())
        }
        PdfObject::Real(value) => {
            out.extend_from_slice(value.to_string().as_bytes());
            Ok(())
        }
        PdfObject::Name(name) => {
            write_name(out, name);
            Ok(())
        }
        PdfObject::String(text, format) => {
            write_string(out, text, *format);
            Ok(())
        }
        PdfObject::Reference(id) => {
            out.extend_from_slice(format!("{} {} R", id.0, id.1).as_bytes());
            Ok(())
        }
    }
}

/// Literal strings escape backslash, unbalanced parentheses and carriage
/// returns; hexadecimal strings are `<` + 2 chars per byte + `>` (lopdf's
/// `Writer::write_string`).
fn write_string(out: &mut Vec<u8>, text: &[u8], format: StringFormat) {
    match format {
        StringFormat::Literal => {
            // Indices of the bytes that need a `\` before them.
            let mut escape_indices = Vec::new();
            let mut parentheses = Vec::new();
            for (index, &byte) in text.iter().enumerate() {
                match byte {
                    b'(' => parentheses.push(index),
                    b')' => {
                        if !parentheses.is_empty() {
                            parentheses.pop();
                        } else {
                            escape_indices.push(index);
                        }
                    }
                    b'\\' | b'\r' => escape_indices.push(index),
                    _ => continue,
                }
            }
            escape_indices.append(&mut parentheses);

            out.push(b'(');
            for (index, &byte) in text.iter().enumerate() {
                if escape_indices.contains(&index) {
                    out.push(b'\\');
                    out.push(if byte == b'\r' { b'r' } else { byte });
                } else {
                    out.push(byte);
                }
            }
            out.push(b')');
        }
        StringFormat::Hexadecimal => {
            out.push(b'<');
            for byte in text {
                out.extend_from_slice(format!("{byte:02X}").as_bytes());
            }
            out.push(b'>');
        }
    }
}

/// The signature dictionary: `/Contents` becomes the hex placeholder window
/// (`<` + 2 hex chars per raw byte + `>`) and `/ByteRange` a fixed-width slot
/// (`[` + spaces + `]`).
fn write_signature_dict(
    out: &mut Vec<u8>,
    dict: &PdfDictionary,
    tracker: &mut PlaceholderTracker,
) -> OdooResult<()> {
    out.extend_from_slice(b"<<");
    for (key, value) in dict {
        write_name(out, key);
        if key == b"Contents" && is_contents_placeholder(value) {
            out.push(b' ');
            out.push(b'<');
            tracker.hex_start = Some(out.len());
            // hex encoding is 2 chars per raw byte
            out.extend(std::iter::repeat(b'0').take(CONTENTS_PLACEHOLDER_LEN * 2));
            tracker.hex_end = Some(out.len());
            out.push(b'>');
        } else if key == b"ByteRange" && is_byte_range_placeholder(value) {
            out.push(b' ');
            tracker.byte_range_start = Some(out.len());
            out.push(b'[');
            out.extend(std::iter::repeat(b' ').take(BYTE_RANGE_SLOT_LEN - 2));
            out.push(b']');
            tracker.byte_range_end = Some(out.len());
        } else {
            if need_separator(value) {
                out.push(b' ');
            }
            write_increment_object(out, value, false, tracker)?;
        }
    }
    out.extend_from_slice(b">>");
    Ok(())
}

/// The `/Contents` placeholder: a hexadecimal string of `RAW_LEN` NUL bytes.
fn is_contents_placeholder(value: &PdfObject) -> bool {
    matches!(value, PdfObject::String(bytes, StringFormat::Hexadecimal) if bytes.len() == CONTENTS_PLACEHOLDER_LEN && bytes.iter().all(|&byte| byte == 0))
}

/// The `/ByteRange` placeholder: an array of four `-1` sentinels.
fn is_byte_range_placeholder(value: &PdfObject) -> bool {
    match value {
        PdfObject::Array(array) => {
            array.len() == 4 && array.iter().all(|item| matches!(item.as_i64(), Ok(-1)))
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::as_array_mut;

    fn simple_pdf() -> Vec<u8> {
        use lopdf::Document;
        let mut doc = Document::with_version("1.4");
        doc.reference_table.cross_reference_type = lopdf::xref::XrefType::CrossReferenceTable;
        let pages_id = doc.add_object(lopdf::dictionary! {
            "Type" => "Pages",
            "Kids" => Vec::<PdfObject>::new(),
            "Count" => 0i64
        });
        let page_id = doc.add_object(lopdf::dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0i64.into(), 0i64.into(), 612i64.into(), 792i64.into()]
        });
        as_array_mut(
            doc.get_object_mut(pages_id)
                .and_then(|object| object.as_dict_mut())
                .and_then(|dict| dict.get_mut(b"Kids"))
                .unwrap(),
        )
        .unwrap()
        .push(PdfObject::Reference(page_id));
        let catalog_id = doc.add_object(lopdf::dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id
        });
        doc.trailer.set("Root", PdfObject::Reference(catalog_id));
        let mut out = Vec::new();
        doc.save_to(&mut out).unwrap();
        out
    }

    #[test]
    fn find_last_startxref_reads_the_offset() {
        let pdf = simple_pdf();
        let writer = IncrementalWriter::new(&pdf);
        let startxref = writer._find_last_startxref(writer.get_output_stream_value()).unwrap();
        assert!(startxref > 0);
        // The offset points at the "xref" keyword.
        assert!(writer.get_output_stream_value()[startxref..].starts_with(b"xref"));
    }

    #[test]
    fn get_next_object_id_trusts_the_trailer_size() {
        let pdf = simple_pdf();
        let reader = PdfReader::new(&pdf).unwrap();
        let writer = IncrementalWriter::new(&pdf);
        let size = writer.get_next_object_id(&reader).unwrap();
        // objects 1..4 exist (pages, page, catalog, content) + the object-0 slot
        assert_eq!(size, 4);
    }
}
