//! Port of the `odoo/_monkeypatches/` patches that change behaviour the Rust
//! port must reproduce itself. Most of the Python package patches third-party
//! Python libraries (lxml, babel, werkzeug, ...) and has no counterpart here —
//! see `porting/status/monkeypatches.md` for the per-file verdicts. The three
//! submodules below are the ones whose behaviour the ported code depends on:
//!
//! - [`ast`]: the size limit the patched `ast.literal_eval` enforces
//!   (`ODOO_LIMIT_LITEVAL_BUFFER`, default 100 KiB)
//! - [`site`]: the charset aliases of `patch_codecs` (`874` → cp874,
//!   iso-8859-8-i/-e → iso-8859-8)
//! - [`zoneinfo`]: the fallback from timezone names dropped from the tz data
//!   to their canonical zone (`Asia/Calcutta` → `Asia/Kolkata`, `Türkiye` →
//!   `Europe/Istanbul`, ...)

pub mod ast;
pub mod site;
pub mod zoneinfo;
