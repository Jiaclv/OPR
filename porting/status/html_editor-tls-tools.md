# html_editor-tls-tools
- Crate: odoo_addon_html_editor (`crates/addons/html_editor/src/tools.rs`)
- Source: addons/html_editor/tools.py (complete)
- Status: partial — every Python symbol is ported; the four seams that read
  `odoo.addons.web.icons.ICONS` (another crate) or the po-file translation
  machinery are `todo!()` and listed below.

## Ported
- tools.rs: `diverging_history_regex` as `DIVERGING_HISTORY_REGEX`
  (LazyLock<Regex>) + the `history_matches` helper (group 1 with byte
  offsets), `handle_history_divergence` (the vals-membership and
  install-module guards, the `record._fields[name]` KeyError, the
  untranslated branch writing the rewritten html back into `&mut Object`),
  `_handle_history_divergence` (the full body: the
  `(request.db, 'editor_collaboration', _name, field, id)` channel, both
  bus payloads with `last_commit_id`, the no-marker early return, the
  server-history comparison, the logger warning and the ValidationError of
  tools.py:77, the rewrite keeping only the latest commit id), the
  `sendone` helper (`request.env()['bus.bus'].call("_sendone", ..)`),
  `normalize_icon_text` (casefold + remove_accents through
  `odoo_tools::misc::remove_accents`) and the `search_icons` matching loop
  (the `missing`-term / translated-tags logic over `ICONS_INDEX`).
- Tests (10): `normalize_icon_text` (the case/accent shapes of the Python
  test), the no-marker passthrough, the rewrite to the last commit id, the
  divergence ValidationError (message, model, `with id "1"`), the known /
  legacy server histories passing, `handle_history_divergence` no-ops (field
  not in vals, `install_module` context), the vals write-back and the
  unknown-field KeyError — with a fixture registry + cached html field, no
  database, no request.

## Not ported (todo!() in code)
- `handle_history_divergence` translated branch (tools.py:29-33) — calls
  `adapt_translated_field_value` (odoo-modules translate/stored.rs, unit
  modules-translate); the ported signature takes a sync adapter while
  `_handle_history_divergence` needs record reads (async), so the integrator
  wires an async adapter variant.
- `ICONS_INDEX` body (tools.py:93-96) — built from
  `odoo.addons.web.icons.ICONS` (unit web-tls-icons, another crate).
- `translated_icon_tags` body (tools.py:99-110) — uses ICONS and
  `icon['tags']._translate(lang)` (`LazyGettext._translate`, unit
  modules-translate).
- `search_icons` empty-needle branch (tools.py:121-122) — yields
  `odoo.addons.web.icons.ICONS` (unit web-tls-icons).

## Dropped (no Rust equivalent needed)
- `@functools.cache` on `translated_icon_tags` — not added until the body is
  wired; the integrator picks the cache shape (a LazyLock map would mirror
  the process-wide Python cache, safe to share across databases since it
  reads po files).
- the generator of `search_icons` — its only caller
  (`controllers/main.py:842`) consumes it fully; the port returns
  `Vec<String>`.
- `logger = logging.getLogger(__name__)` as an object — the single warning
  goes through `odoo::logging::Logger::new("odoo.addons.html_editor.tools")`
  (the crate has no direct `log` dependency).

## Deviations from the Python behaviour
- `str.casefold()` → `str::to_lowercase()` (full case folding differs only
  for a few characters like `ß`; none in the icon vocabulary).
- `incoming_html or ''` → a falsy value becomes `""`; a truthy non-string
  value is an internal error (the Python `re.search` TypeError).
- A missing field name on the model class is the Python `KeyError`,
  surfaced as an internal error `KeyError: '<field>'`.
- `request.db` of a request without a database travels as `false` in the
  channel (Python's `request.db` is `False` there).
- The `%r` warning fields are rendered with `Value::py_repr()` (Python repr
  shapes); the log call goes through odoo::logging (see Dropped).

## Dependencies added
- none (`log` is not in the crate's dependency list; the warning uses
  `odoo::logging::Logger` instead — see Dropped).

## For the integrator
- Replace the `ICONS_INDEX` body with the one-liner documented on the
  static: `odoo_addon_web::icons::ICONS.iter().map(|(name, icon)|
  (name.to_string(), normalize_icon_text(&format!("{name} {}", icon.tags)))).collect()`.
- Wire `search_icons`' empty-needle branch to the same ICONS keys (in table
  order).
- Wire `translated_icon_tags` through `odoo_addon_web::icons::ICONS` +
  `Icon::tags_translate(lang)` (see porting/status/web-tls-icons.md) and add
  the functools.cache equivalent.
- Fill `handle_history_divergence`'s translated branch: the Python call is
  `adapt_translated_field_value(record.env, field, vals[name], lambda lang,
  v: _handle_history_divergence(record.with_context(lang=lang), field, v))`
  (unit modules-translate); the adapter runs a record write, so it needs an
  async adapter variant (or `odoo_orm::registry::block_on`).
- The bus `_sendone` channel crosses as a 5-element array value
  `[db, "editor_collaboration", model, field, id]` — the bus unit's port
  must accept that shape.
