# tools-b
- Crate: odoo-tools (unit crate `porting/tmp/units/tools-b`)
- Source: odoo/tools/constants.py, urls.py, lru.py, binary.py, json.py, i18n.py,
  appdirs.py, osutil.py, which.py, mimetypes.py, parse_version.py
- Status: partial
## Ported
- constants.rs: all constants; date formats re-exported from `odoo::value`; `EXTERNAL_ASSET` is a unit-struct sentinel
- urls.rs: `urljoin` (returns `OdooResult`), `_contains_dot_segments`, `_is_within_path`; local `urllib.parse.urlsplit/urlunsplit`/percent-decode helpers
- lru.rs: `Lru` (the `LRU` mapping): count get/set, contains/get/insert/pop/len/iter/snapshot/clear
- binary.rs: `BinaryValue` trait (content, filename, mimetype, size, len, open, to_base64, decode, checksum, to_bytes, is_empty), `BinaryBytes` with cached checksum/mimetype, `EMPTY_BINARY`
- json.rs: `Json` + `scriptsafe` (dumps with Python separators and ensure_ascii=True; `ScriptSafe::html` = `_ScriptSafe.__html__`), `loads`, `json_default`, `stringify_keys`
- i18n.rs: `py_to_js_locale` complete; `format_list` complete (2026-12-23, the lead): `babel.lists.format_list` on the embedded CLDR list patterns of `i18n/cldr.rs`, with `list_styles` / `language_display_name` (`Locale.get_display_name`) / `calendar_names` for the other babel callers
- appdirs.rs: `user_data_dir`, `site_data_dir`, `user_config_dir`, `site_config_dir`, `user_cache_dir`, `user_log_dir`, `AppDirs`, `_expanduser`, win `normpath`; runtime platform choice via `cfg!()` like `sys.platform`
- osutil.rs: `system_name`, `clean_filename` (+ `clean_filename_default` for the empty-replacement default), `is_running_as_nt_service` (False on non-Windows, todo on Windows)
- which.rs: `which_files` (lazy iterator), `which`, `F_OK/R_OK/W_OK/X_OK`, `ENOENT`, `WINDOWS`, `DEFPATH` (Windows: current-dir first, dedup), `DEFPATHEXT` (PATHEXT)
- mimetypes.rs: `guess_mimetype`, `guess_file_mimetype`, `_odoo_guess_mimetype`, `_odoo_guess_file_mimetype`, `_match_magic_number`, all `is_*` matchers (bmp/gif/ico/jpg/png/webp/pdf/xml/cfbf/doc/ppt/xls/svg/empty/txt/zip/docx/pptx/xlsx/odt/ods), `SUPPORTED_MIMETYPES`, `get_extension`, `fix_filename_extension`; minimal in-memory ZIP central-directory reader replaces `zipfile` for the OOXML/ODF matchers
- parse_version.rs: `pub use odoo::parse_version::parse_version;`
## Not ported (todo!() in code)
- ~~format_list — needs Babel CLDR list patterns + misc.babel_locale_parse/get_lang (unit tools-a); no CLDR crate in the dependency list (i18n.py:71)~~ — ported by the lead (6e160c34): the locale data Babel ships is embedded as generated tables, the locale is `lang_code`, else the lang code `env` carries as a `Value::Str`, else `en_US` (`get_lang(env)` is the caller's job)
- _magic_guess_mimetype — needs the libmagic binding (`magic` crate); guess_mimetype always uses the pure-Rust path, as the Python module does when magic is None (mimetypes.py:47)
- _get_win_folder_from_registry / _get_win_folder_with_pywin32 / _get_win_folder_with_ctypes — need SHGetFolderPathW (windows-sys Win32_UI_Shell) or a registry crate (winreg) (appdirs.py:387/405/431)
- ~~zip_dir — needs a ZIP *writer* with DEFLATE (Python `zipfile`, ZIP_DEFLATED); no zip-writing crate in the dependency list (osutil.py:66)~~ — resolved by integration (tools-integration): implemented with the `zip` crate (Deflated, zip64); the stream parameter is `&mut dyn WriteSeek` (the zip crate has no streaming writer, unlike Python's non-seekable fallback)
- memory_info — needs process memory metrics (psutil); sysinfo or windows-sys GetProcessMemoryInfo would cover it (osutil.py:83)
- is_running_as_nt_service — Windows branch needs win32service equivalent (windows-sys Win32_System_Services); returns False on non-Windows exactly like Python (osutil.py:99)
## Dropped (no Rust equivalent needed)
- lru.py SENTINEL import from misc — Rust `Option` covers pop-with-default
- binary.py `__buffer__`/`__copy__`/`__deepcopy__` — Rust slices/moves; `Clone` implemented on BinaryBytes
- json.py markupsafe Markup wrapper — `ScriptSafe::html()` returns the escaped text
- json_default lazy/fields.Domain/as_dict branches — a `Value` cannot hold those objects; the Python `str(obj)` fallback covers all remaining Value variants
- which.py path/pathext as iterables — Rust API takes `&str` (callers join with the path separator); os.path dirname/split/join/pathsep → std::path
- appdirs.py `__main__` self-test block — print-only demo
- Python's `mimetypes` stdlib database in get_extension/fix_filename_extension — replaced by `mime_guess` (same role, small canonical-extension differences)
## Deviations from the Python behaviour
- lru.rs: every access takes one internal Mutex (Python advertises lock-free reads with a tolerated `values ⊆ ordering` skew); externally the same mapping semantics, no torn reads
- urls.rs: `_contains_dot_segments` returns an error on invalid UTF-8 percent-escapes (Python `unquote(errors='strict')` raises UnicodeDecodeError, which propagates the same way)
- json.rs `dumps` serialises a `Value` via `Value::to_json` (dates → server-format strings, binary → base64) then applies Python's default separators (`, `/`: `) and ensure_ascii escaping; `loads` returns a `Value`
- binary.rs `decode`: BOM sniffing disabled (encoding_rs `decode_without_bom_handling`) because Python `bytes.decode` decodes with the given codec only; `errors="strict"` errors on invalid data, other values replace
- mimetypes.rs: `guess_mimetype`/`guess_file_mimetype` never take the libmagic branch (no `magic` crate), like Python without the magic package; the ZIP reader only reads entry names and stored entries — a deflated ODF `mimetype` entry is treated as absent (the ODF spec requires it stored); `_access` in which.rs approximates Unix permission bits without uid resolution; Python slicing (`bin_data[1568:2095]`) mirrored by clamped ranges
- appdirs.rs: the `*_unix` helpers are factored out for testability (Unix conventions hardcoded: `/`, `:`), the public functions choose the branch with `cfg!()` at run time; `user_log_dir` with `appname=None` joins nothing instead of Python's TypeError
- osutil.rs: no `odoo::prelude::*` import (the module uses no odoo types; the glob import would warn)
## Dependencies added
- none beyond the unit crate's list (mime_guess, percent-encoding, encoding_rs, sha2, hex, base64, regex, once_cell, indexmap, tempfile, log were all already declared)
## For the integrator
- ~~Add crate deps to unlock the todos: `zip` (osutil.zip_dir), `sysinfo` or `windows-sys` (osutil.memory_info, appdirs _get_win_folder, osutil.is_running_as_nt_service), a CLDR list-pattern crate or a Babel port (i18n.format_list), `magic`-equivalent (mimetypes._magic_guess_mimetype) — optional: pure-Rust path already covers it~~ — `zip` added and zip_dir implemented by integration (tools-integration); the other dependencies are still needed for the remaining todos.
- ~~i18n.rs `format_list(env: &Value, ...)` — replace the `&Value` placeholder with the ORM `Environment` type once the ORM crate exists; body is todo~~ — the signature stays (the crate is below the ORM): `env` is `Value::Null` or the lang code, `lang_code` wins when given
- `i18n/cldr.rs` is generated (`porting/scripts/gen_cldr.py <odoo addons root> <out.rs>`, run with a Python that has babel, e.g. a venv with `pip install babel`): regenerate it with a newer Babel, never edit it. Data: Unicode CLDR (Unicode License v3) as packaged by Babel (BSD) — keep the licence notice of the header.
- json_default lazy/fields.Domain/as_dict handling: reconsider when `odoo_tools::func::lazy` and the ORM exist (currently unreachable: Value cannot hold those types)
- crates/core/odoo-tools/Cargo.toml: no change needed; no new dependencies were required
