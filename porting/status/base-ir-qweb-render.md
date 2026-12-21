# base-ir-qweb-render
- Crate: odoo_addon_base (`crates/addons/base`)
- Source: `addons/base/models/ir_qweb.py` L3125-3216 (module-level `render`);
  `addons/base/models/ir_qweb_fields.py` (all classes)
- Status: partial
## Ported
- `models/ir_qweb_render.rs`: entry file; `pub mod ir_qweb` + `pub mod ir_qweb_fields`, `defs()` in Python order.
- `models/ir_qweb_render/ir_qweb.rs`: the `render` sandbox — mock registry + mock `ir.qweb`
  ModelClass (chained mock overrides `_get_template_info`, `_prepare_environment`, `_get_field`,
  `_get_widget`, `_get_asset_nodes`), mock environment on a detached cursor, pure-extension
  `ModelMeta::extending(&["ir.qweb"])` registered by `defs()`.
- `models/ir_qweb_render/ir_qweb_fields.rs`: `nl2br`, `nl2br_enclose`, `TIMEDELTA_UNITS`, the
  21 converter models (`ir.qweb.field`, `.integer`, `.float`, `.date`, `.datetime`, `.text`,
  `.selection`, `.many2one`, `.many2many`, `.one2many`, `.html`, `.image`, `.image_url`,
  `.monetary`, `.float_time`, `.time`, `.duration`, `.relative`, `.barcode`, `.contact`,
  `.qweb`), and all 14 `get_available_options` (with `super()` through the method chain).
  Every `value_to_html` is split into a thin `method!` resolver (user lang via `res.lang`
  `get_installed`/`_get_data`, currency fields via `res.currency` reads, `_convert` via a
  dynamic `res.currency` call, `decimal.precision.precision_get`, `ir.actions.report.barcode`,
  `ir.qweb._get_converted_image_data_uri`) plus a pure `*_to_html` core.
## Not ported (todo!() in code)
- `IrQwebField.attributes` (ir_qweb_fields.py:129), `IrQwebField.record_to_html` (:165),
  `Float.record_to_html` (:247), `Selection.record_to_html` (:376),
  `Monetary.record_to_html` (:572), `Relative.record_to_html` (:786) — the Python `record`
  argument is a recordset; `Value` cannot carry a `Records`, so the QWeb engine
  (unit base-ir-qweb) must first define how a record is passed to a converter method.
- `Many2one.value_to_html` (:388), `Many2many.value_to_html` (:403),
  `One2many.value_to_html` (:416), `Contact.value_to_html` (:867),
  `Qweb.record_to_html` (:919) — same recordset-argument gap (plus `ir.qweb._render`
  for Contact/Qweb).
- `Html._post_processing_att` (:428) — Python mutates the caller's `attrib` dict through
  `ir.qweb._remove_translate_suffix` (renames `key.translate` → `key`) then calls
  `ir.qweb._post_processing_att`; a dynamic call cannot mutate a dict. `Html.value_to_html`
  is ported around it (parse via `odoo_tools::mail::Dom`, dynamic self-call to
  `_post_processing_att`, serialize, strip the body wrapper) and lights up once the engine
  exposes immutable variants of the two ir.qweb helpers.
- `Duration.value_to_html` non-digital branch (:733) and `Relative.value_to_html` (:783) —
  `babel.dates.format_timedelta` needs per-locale CLDR data (third-party lib `babel`;
  no Rust crate in the dependency list provides it). The common computation and the whole
  `digital` branch are ported and tested.
- `ir_qweb.rs`: `MockIrQWeb._load` (:3163) and `_preload_trees` (:3151) — Python calls
  `self.env.context['load'](ref)`; a callable cannot travel through the `Object` context of
  the port. `render`'s final `renderer._render(...)` call (:3216) — the QWeb engine belongs
  to units base-ir-qweb / base-ir-qweb-2; a unit may not call another unit's methods.
## Dropped (no Rust equivalent needed)
- `Markup` (markupsafe) / `escape_silent` markers — the port's converters return plain
  `String`s; the "markup-safe" contract is between the engine and the converter return
  values, not a runtime type.
- `_lt = LazyTranslate(__name__)` and the `_()` translations — kept as English strings
  (the port's translations are data), including `TIMEDELTA_UNITS` labels and
  `get_available_options` strings.
- The `lru_cache` on `babel_locale_parse` — the Rust parse is cheap and side-effect free.
- Python class attributes `_register = False` on `MockIrQWeb` — no registry class machinery
  in the port; the mock class is a scratch `ModelClass` never registered globally.
## Deviations from the Python behaviour
- The `value_to_html` bodies are split resolver + pure core so the formatting is testable
  without a database; the tests pass the `en_US` `LangInfo`/`CurrencyInfo` data the test
  database installs by default (`LangInfo::default_en_us`).
- `user_lang()` inlines `misc.get_lang` (misc.py:1277) because the odoo-tools port of
  `get_lang` is a `todo!()`; it resolves through the `res.lang` model methods
  `get_installed` / `_get_data` dynamically (unit base-res-currency).
- `lang.format(...)` / `display_currency.round(...)` (the res.lang / res.currency model
  methods) are expressed with their published pure equivalents
  `odoo_tools::misc::lang_format` / `CurrencyInfo::round` inside the cores — same
  algorithms, ported in `odoo-tools`.
- Datetime/Time converters format through `format_ldml_datetime` (the tools' babel-free
  LDML formatter): explicit LDML patterns produce the Python results; the *named* formats
  and the lang-default patterns fall back on the en_US patterns (`MM/dd/yy`,
  `HH:mm:ss`) instead of babel's CLDR strings (e.g. `Nov 12, 2021`). Documented and tested
  in `odoo_tools::misc` already; the converter cores keep the same fallback.
- Recordset-valued options/method arguments (`display_currency`, `from_currency`,
  `company_id`) are ids (`Value::Int`) in the port, browsed through the env, as
  docs/ORM_DESIGN.md §14 prescribes.
- Optional method arguments missing → internal error "missing required argument: ..." where
  Python would raise `TypeError`; `value=None` stays allowed where Python allows it.
- `nl2br` takes a `Value` (escape_silent(None) → ''), returns `String` instead of `Markup`.
- `render`'s mock registry has `db_name = ""` (Python `None` — `Registry::db_name` is a
  `String`).
- The tests run the async call paths through a std-only `block_on` helper (the unit crate's
  dependency list has no async runtime); the futures involved complete without external
  wakeups (detached environment, no database).
- None (uses `chrono`, `odoo`, `odoo-tools`, `odoo-orm` already listed for the crate).
## For the integrator
- `render` (`ir_qweb_render/ir_qweb.rs`): compose the QWeb engine's methods into the mock
  `ir.qweb` `ModelClass` (units base-ir-qweb / base-ir-qweb-2 — append after the mock
  overrides so the overrides win), define how the `load` callable reaches
  `_load`/`_preload_trees` (Python stores it in the env context), then replace the
  `todo!` with `renderer._render(template_name, values, load=load, minimal_qcontext=True)`
  plus `options` merged into the context, as the Python tail does.
- Once the engine defines the converter record protocol (how `record`/relational `value`
  reach a converter method), port the eight `todo!`'d record-taking methods listed above;
  `Html._post_processing_att` needs immutable variants of `ir.qweb._remove_translate_suffix`
  and `ir.qweb._post_processing_att` (the former renames `key.translate` → `key`).
- The Duration/Relative `babel.dates.format_timedelta` gap needs a CLDR-backed formatter
  (English-only `_format_time_ago` exists in odoo-tools if an English approximation is
  acceptable).
