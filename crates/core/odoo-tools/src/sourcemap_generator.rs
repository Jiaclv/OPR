//! Port of `odoo/tools/sourcemap_generator.py` (unit: tools-g).
//!
//! The `SourceMapGenerator` creates the sourcemap that maps the asset bundle
//! to the js/css files. A source map is what makes it possible to debug the
//! processed/compiled/minified code as if you were debugging the original,
//! non-altered source code. This is a simplified translation of Mozilla's
//! `source-map` doing line-by-line mappings, with offsets at the start and end
//! of a file.
//!
//! The module uses no `odoo` types (the prelude glob import would warn).

use std::collections::HashMap;

use indexmap::IndexMap;
use serde_json::{Map, Value as Json};

/// One line mapping (`self._mappings` entries). The source is always set:
/// mappings only come from [`SourceMapGenerator::add_source`].
#[derive(Debug, Clone, PartialEq, Eq)]
struct Mapping {
    generated_line: i64,
    original_line: i64,
    source: String,
}

/// Maps the generated bundle lines back to the original sources
/// (`class SourceMapGenerator`).
#[derive(Debug, Default)]
pub struct SourceMapGenerator {
    file: Option<String>,
    source_root: Option<String>,
    sources: IndexMap<String, usize>,
    mappings: Vec<Mapping>,
    sources_contents: IndexMap<String, String>,
    version: u32,
    cache: HashMap<(i64, i64), String>,
}

impl SourceMapGenerator {
    /// `__init__(source_root=None)`.
    pub fn new(source_root: Option<&str>) -> Self {
        SourceMapGenerator {
            file: None,
            source_root: source_root.map(str::to_string),
            sources: IndexMap::new(),
            mappings: Vec::new(),
            sources_contents: IndexMap::new(),
            version: 3,
            cache: HashMap::new(),
        }
    }

    /// A source map mapping is encoded with the base 64 VLQ format. This
    /// function encodes the readable source to the format.
    fn serialize_mappings(&mut self) -> String {
        let mut previous_generated_line: i64 = 1;
        let mut previous_original_line: i64 = 0;
        let mut previous_source: i64 = 0;
        let encoded_column = base64vlq_encode(&[0]);
        let mut result = String::new();
        for mapping in &self.mappings {
            if mapping.generated_line != previous_generated_line {
                while mapping.generated_line > previous_generated_line {
                    result.push(';');
                    previous_generated_line += 1;
                }
            }
            let source_index = self.sources[&mapping.source] as i64;
            let source = source_index - previous_source;
            previous_source = source_index;
            // lines are stored 0-based in SourceMap spec version 3
            let line = mapping.original_line - 1 - previous_original_line;
            previous_original_line = mapping.original_line - 1;

            let key = (source, line);
            let segment = match self.cache.get(&key) {
                Some(cached) => cached.clone(),
                None => {
                    let segment = format!(
                        "{encoded_column}{}{}{encoded_column}",
                        base64vlq_encode(&[source]),
                        base64vlq_encode(&[line]),
                    );
                    self.cache.insert(key, segment.clone());
                    segment
                }
            };
            result.push_str(&segment);
        }
        result
    }

    /// Generates the json sourcemap. It is the main function that assembles
    /// all the pieces. Returns a JSON object (an ordered mapping, like the
    /// Python `dict`).
    pub fn to_json(&mut self) -> Map<String, Json> {
        let mappings = self.serialize_mappings();
        let mut mapping = Map::new();
        mapping.insert("version".to_string(), Json::from(self.version));
        mapping.insert(
            "sources".to_string(),
            Json::from(self.sources.keys().cloned().collect::<Vec<String>>()),
        );
        mapping.insert("mappings".to_string(), Json::from(mappings));
        mapping.insert(
            "sourcesContent".to_string(),
            Json::from(
                self.sources
                    .keys()
                    .map(|source| Json::from(self.sources_contents[source].clone()))
                    .collect::<Vec<Json>>(),
            ),
        );
        if let Some(file) = &self.file {
            mapping.insert("file".to_string(), Json::from(file.clone()));
        }
        if let Some(source_root) = &self.source_root {
            mapping.insert("sourceRoot".to_string(), Json::from(source_root.clone()));
        }
        mapping
    }

    /// Generates the content of the sourcemap, with the XSSI-prevention
    /// prefix (`)]}'` + newline), as UTF-8 bytes.
    pub fn get_content(&mut self) -> Vec<u8> {
        let json = Json::Object(self.to_json()).to_string();
        let mut out = b")]}'\n".to_vec();
        out.extend_from_slice(json.as_bytes());
        out
    }

    /// Adds a new source file in the sourcemap. All the lines of the source
    /// file are mapped line by line to the generated file from
    /// `(last_index + start_offset)`. All lines between `last_index` and
    /// `(last_index + start_offset)` are mapped to line 1 of the source file.
    pub fn add_source(&mut self, source_name: &str, source_content: &str, last_index: i64, start_offset: i64) {
        let source_line_count = source_content.split('\n').count() as i64;

        let next_index = self.sources.len();
        self.sources
            .entry(source_name.to_string())
            .or_insert(next_index);
        self.sources_contents.insert(source_name.to_string(), source_content.to_string());
        if start_offset > 0 {
            // adds a mapping between the first line of the source and the
            // first line of the corresponding code in the generated file.
            self.mappings.push(Mapping {
                generated_line: last_index + 1,
                original_line: 1,
                source: source_name.to_string(),
            });
        }
        for i in 1..=source_line_count {
            self.mappings.push(Mapping {
                generated_line: last_index + i + start_offset,
                original_line: i,
                source: source_name.to_string(),
            });
        }
    }

    /// `self._file = file`: the name of the generated file, included in the
    /// JSON output when set.
    pub fn set_file(&mut self, file: &str) {
        self.file = Some(file.to_string());
    }
}

const B64CHARS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const SHIFTSIZE: u32 = 5;
const FLAG: i128 = 1 << 5;
const MASK: i128 = (1 << 5) - 1;

/// `base64vlq_encode(*values)`: encode Base64 VLQ encoded sequences
/// (https://gist.github.com/mjpieters/86b0d152bb51d5f5979346d11005588b).
/// Base64 VLQ is used in source maps. VLQ values consist of 6 bits (matching
/// the 64 characters of the Base64 alphabet), with the most significant bit a
/// *continuation* flag. The *first* VLQ value consists of a continuation
/// flag, 4 bits for the value, and the last bit the *sign* of the integer,
/// while subsequent VLQ characters contain 5 bits of value.
///
/// (The `lru_cache` memoization of the Python version is dropped: the
/// encoding is cheap and the mappings are tiny.)
pub fn base64vlq_encode(values: &[i64]) -> String {
    let mut results: Vec<u8> = Vec::new();
    for &v in values {
        // add sign bit
        let mut v = (v.abs() as i128) << 1 | i128::from(v < 0);
        loop {
            let toencode = v & MASK;
            v >>= SHIFTSIZE;
            results.push((toencode | if v != 0 { FLAG } else { 0 }) as u8);
            if v == 0 {
                break;
            }
        }
    }
    String::from_utf8(results.iter().map(|&r| B64CHARS[r as usize]).collect()).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Expectations generated with the Python implementation.
    #[test]
    fn vlq_matches_python() {
        for (values, want) in [
            (vec![0], "A"),
            (vec![1], "C"),
            (vec![-1], "D"),
            (vec![16], "gB"),
            (vec![31], "+B"),
            (vec![32], "gC"),
            (vec![-32], "hC"),
            (vec![123456], "gkxH"),
            (vec![0, 1, -1], "ACD"),
            (vec![-1234567890], "lth4ypC"),
        ] {
            assert_eq!(base64vlq_encode(&values), want, "values {values:?}");
        }
    }

    #[test]
    fn simple_two_line_source() {
        let mut gen = SourceMapGenerator::new(None);
        gen.add_source("a.js", "line1\nline2", 0, 0);
        let json = gen.to_json();
        assert_eq!(json["version"], Json::from(3));
        assert_eq!(json["sources"], serde_json::json!(["a.js"]));
        assert_eq!(json["mappings"], Json::from("AAAA;AACA"));
        assert_eq!(json["sourcesContent"], serde_json::json!(["line1\nline2"]));
        assert!(json.get("file").is_none());
        assert!(json.get("sourceRoot").is_none());
        // the content carries the XSSI-prevention prefix
        let content = gen.get_content();
        assert!(String::from_utf8(content).unwrap().starts_with(")]}'\n{\"version\":3,"));
    }

    #[test]
    fn source_with_offset_and_file() {
        let mut gen = SourceMapGenerator::new(Some("/static/src"));
        gen.set_file("bundle.js");
        gen.add_source("a.js", "line1\nline2", 0, 0);
        gen.add_source("b.js", "x\ny\nz", 5, 2);
        let json = gen.to_json();
        assert_eq!(json["file"], Json::from("bundle.js"));
        assert_eq!(json["sourceRoot"], Json::from("/static/src"));
        assert_eq!(json["sources"], serde_json::json!(["a.js", "b.js"]));
        assert_eq!(json["mappings"], Json::from("AAAA;AACA;;;;ACDA;;AAAA;AACA;AACA"));
    }
}
