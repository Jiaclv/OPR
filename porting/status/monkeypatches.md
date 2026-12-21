# monkeypatches
- Crate: odoo-tools (+ odoo)
- Source: `odoo/_monkeypatches/` (24 files: `__init__`, ast, babel, bs4, csv,
  docutils, email, locale, logging, lxml, markupsafe, mimetypes, num2words,
  OpenSSL, re, site, stdnum, urllib3, vobject, werkzeug, xlsxwriter, zeep,
  zoneinfo, _cpython)
- Status: complete (research unit: one verdict per patch file; the four
  patches whose behaviour the port depends on were implemented, with tests)

## Ported
- `odoo-tools/src/_monkeypatches/mod.rs`: new module holding the patch
  equivalents (registered in `lib.rs`).
- `_monkeypatches/ast.rs`: the size limit the patched `ast.literal_eval`
  enforces — `buffer_size()` reads `ODOO_LIMIT_LITEVAL_BUFFER` (default
  100 KiB, wrong values log the patch's error) and `check_size()` raises
  "expression can't exceed buffer limit". Wired into the three
  `ast.literal_eval` stand-ins: `cloc.rs::py_literal_eval`,
  `set_expression.rs::literal_eval`, `misc/lang.rs::parse_grouping`. 2 tests.
- `_monkeypatches/site.rs`: the codec aliases of `patch_codecs` —
  `lookup_encoding()` adds `874`/`windows_874` → windows-874 (encoding_rs has
  no `874`/`cp874` labels), maps Python's underscore codec names onto
  encoding_rs's dash labels (`utf_8` → `utf-8`), and carries the
  iso-8859-8-e/-i regex alias onto iso-8859-8. Wired into
  `binary.rs` (`BinaryValue::decode`) and `xml_utils/tree.rs`
  (`decode_xml_bytes`). 3 tests.
- `_monkeypatches/zoneinfo.rs`: the full `_tz_mapping` legacy-name fallback
  (`Türkiye` → `Europe/Istanbul`, `Asia/Calcutta` → `Asia/Kolkata`, ...); the
  patched `ZoneInfo(key)` as `resolve_timezone(name) -> Option<Tz>` (chrono-tz
  first — it still knows most of the table — mapping on failure). Wired into
  `misc/lang.rs` `format_datetime`/`format_time` and
  `safe_eval/builtins.rs` (`dateutil.tz.gettz`, `to_zone`). 4 tests.
- `odoo-tools/src/send_file.rs`: the `add_type` overrides of
  `_monkeypatches/mimetypes.py` in the static-file mimetype table —
  `.woff` → `application/font-woff`, `.eot` → `application/vnd.ms-fontobject`,
  `.ttf` → `application/x-font-ttf` (`.js`/`.svg`/`.webp` were already
  correct). 1 test.
- `odoo/src/loglevels.rs`: `RUNBOT = 25` (the `logging.RUNBOT` the patch
  registers).
- `odoo/src/netsvc.rs`: `python_level_number("RUNBOT")` → 25 (was 20) so
  `--log-level=runbot` / `--log-handler=odoo:RUNBOT` behave like Python;
  `level_name(25)` → "INFO" (displayed as INFO). Test updated.
- `odoo/src/logging.rs`: `PostgreSQLHandler::python_level_name(RUNBOT)` →
  "INFO" (`logging._levelToName[RUNBOT] = "INFO"`). Test updated.

## Not ported (todo!() in code)
- none — every needed equivalent is implemented; everything else is dropped
  below.

## Dropped (no Rust equivalent needed)
- `__init__.py` — the lazy import-hook machinery (PatchImportHook /
  PatchingLoader); Rust has no dynamic module imports to hook. `patch_init`'s
  `os.environ['TZ'] = 'UTC'` does matter — see "For the integrator".
- `babel.py` — fixes babel's `get_timezone_gmt` for negative non-whole-hour
  offsets; the port's LDML formatter (`misc/lang.rs::ldml_token`) renders no
  GMT-offset tokens at all (`z`/`Z` → empty), so there is no code path to
  plug the fix into.
- `bs4.py` — silences bs4's `XMLParsedAsHTMLWarning` (ofxparse); no
  BeautifulSoup, no warnings machinery in Rust.
- `csv.py` — 500 MiB `csv.field_size_limit` + "UNIX" dialect (`\n`); no CSV
  module is ported yet, so there is nothing to configure (integrator note
  below).
- `docutils.py` — registers dummy Sphinx roles/directives for docstring
  rendering; no docutils in Rust.
- `email.py` — hardens `email._policybase._PolicyBase.clone`/`__add__`
  against dunder kwargs; the port has no email.policy object model.
- `locale.py` — stdlib shim providing `locale.nl_langinfo(D_FMT/T_FMT)` where
  missing; the behaviour consumers need (res.lang default date/time formats)
  is a `res_lang` port concern, and Rust has no OS locale API to shim.
- `lxml.py` — ARIA attributes in `lxml.html.clean`'s whitelist, data-url
  regex fix, `<p>`-wrapping in `lxml.html.fromstring`; no lxml in Rust — HTML
  handling is the port's own code (odoo-tools).
- `markupsafe.py` — reverts `Markup.striptags` to the 2.1.3 implementation
  (performance regression); the Rust equivalent (`html_escape`/local
  striptags implementations) never had the regression.
- `num2words.py` — Bulgarian converter, `cz`→`cs` fix, Spanish apocope fix;
  no num2words port exists yet (integrator note below).
- `OpenSSL.py` — pyOpenSSL < 24.3 compatibility shim for `Context.
  use_certificate/use_privatekey`; no pyOpenSSL in Rust.
- `re.py` — `re._MAXCACHE = 4096`; the Rust port compiles regexes as `Lazy`
  statics, there is no global cache limit to raise.
- `site.py::patch_evented` — the gevent running mode (`odoo.evented`,
  `gevent.monkey.patch_all`, psycopg2 wait callback); the port is
  tokio-native, there is no blocking-stdlib to monkey-patch.
- `site.py` babel alias — `babel.core.LOCALE_ALIASES['nb'] = 'nb_NO'`;
  behaviourally inert in the port (its locale parser carries no CLDR
  database, patterns fall back to en_US either way). (The codecs half of the
  file is ported above.)
- `stdnum.py` — zeep Transport timeout fix for VIES SOAP calls; no stdnum /
  zeep in Rust (integrator note below).
- `urllib3.py` — copies `PoolManager.pool_classes_by_scheme` per instance so
  addons can swap scheme classes; consumers are addons only, and the Rust
  HTTP stack has no shared mutable scheme map.
- `vobject.py` — vobject `icalendar.TimezoneComponent.pickTzid` for Python
  3.9+ ZoneInfo objects; no vobject port (calendar/calendar-interop addons).
- `werkzeug.py` — reinstalls werkzeug 2.3's `urls.py` API and fixes
  `json_module`, `FileStorage.save`, `WWWAuthenticate.to_header`,
  `MultiDict.deepcopy`, `Rule._get_func_code`; the Rust HTTP stack is its own
  implementation and already matches the load-bearing part: request JSON
  parses through `scriptsafe.loads` (odoo-http/src/requestlib.rs:989,
  dispatcher.rs:516) and responses serialize exactly like
  `json.dumps(data, ensure_ascii=False, default=json_default)`
  (requestlib.rs::json_dumps:1182) — the werkzeug-only patched paths have no
  counterpart.
- `xlsxwriter.py` — sanitizes Excel sheet names (invalid chars, 31 chars);
  no xlsx writer ported yet (integrator note below).
- `zeep.py` — zeep xsd visitor `notation` tag fix; no zeep in Rust.
- `_cpython.py` — CPython-internal patches (`str.format` /
  `string.Formatter.get_field` hardening, `AttributeError.obj`); the Rust
  safe_eval rejects dunder and `_UNSAFE_ATTRIBUTES` names structurally
  (`safe_eval/evaluation.rs::assert_no_dunder_name`:239) and its interpreter
  has no `str.format` field-access surface, so the format-string attack
  channel does not exist.

## Deviations from the Python behaviour
- RUNBOT emission: the `log` facade has no level 25, so ported code emits
  runbot messages through `log::info!` (odoo-modules does this, with
  comments). Under the default `:INFO` config the display is identical
  (RUNBOT shows as INFO); with a custom `odoo:RUNBOT` handler level (25) the
  ported INFO records are hidden where Python would show them — the level
  number, name mapping and `--log-level=runbot` config now resolve to 25.
- `resolve_timezone` tries chrono-tz first and consults `_tz_mapping` only on
  failure; Python checks `key not in available_timezones()` against the OS
  tz database. With chrono-tz's bundled IANA data the effective table is the
  same set of names.
- encoding_rs keeps the WHATWG ISO-8859-8 vs ISO-8859-8-I distinction where
  Python's patch aliases both onto the single `iso8859_8` codec; their
  decoded output is identical, only the reported encoding name differs.

## Dependencies added
- none (`regex`, `once_cell`, `encoding_rs`, `chrono-tz`, `log` were already
  in `crates/core/odoo-tools/Cargo.toml`)

## For the integrator
- `odoo-orm/src/fields_temporal.rs:156,166,258` — `patch_init` runs
  `os.environ['TZ'] = 'UTC'; time.tzset()` for the whole Python process
  (`_monkeypatches/__init__.py:81`), so `fields.Date.today()` /
  `fields.Datetime.now()` are UTC. The port uses `chrono::Local::now()`
  (local wall clock) and drifts on any non-UTC machine. Use
  `chrono::Utc::now().naive_utc()` in those three functions (setting the TZ
  env var at server start is not enough on Windows: chrono ignores it there).
- `odoo-orm/src/environments.rs:502,518` and
  `odoo-orm/src/fields_temporal.rs:41` — replace `timezone.parse::<Tz>()`
  with `odoo_tools::_monkeypatches::zoneinfo::resolve_timezone(&name)` so
  DB-stored legacy tz names resolve like the patched `ZoneInfo`
  (`zoneinfo.py:141`).
- When porting base_import / `ir_fields` CSV import-export: reproduce
  `csv.py`'s 500 MiB field limit and the "UNIX" dialect (`\n` line
  terminator) (`_monkeypatches/csv.py:12-13`).
- When porting xlsx writers (report_xlsx / spreadsheet): sanitize worksheet
  names — strip `[\[\]:*?/\\]`, cap at 31 chars
  (`_monkeypatches/xlsxwriter.py:11-18`).
- When porting num2words consumers (amount-to-text in account / l10n_*):
  port the Bulgarian converter, the `cz`→`cs` mapping and the Spanish
  apocope fix (`veintiún`/`un`) from `_monkeypatches/num2words.py` with the
  feature.
- When porting base_vat VIES checks: the SOAP client must set both zeep
  Transport timeouts (`timeout` AND `operation_timeout`), like
  `_monkeypatches/stdnum.py:22` (`new_get_soap_client`).
- If odoo-http ever emits `WWW-Authenticate` headers: rstrip the value —
  werkzeug 3 leaves a trailing space and the patch strips it
  (`_monkeypatches/werkzeug.py:1037-1040`).
- If exact RUNBOT semantics are wanted for odoo-modules' `_logger.runbot(...)`
  messages, `OdooLogger` (odoo/src/netsvc.rs) needs a path for level-25
  records; today they are emitted at INFO (see Deviations).
