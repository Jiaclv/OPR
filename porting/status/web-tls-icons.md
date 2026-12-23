# web-tls-icons
- Crate: odoo_addon_web (`crates/addons/web/src/icons.rs`)
- Source: addons/web/icons.py (complete — the whole file is the `ICONS`
  table; the icon *functions* of the task description live in
  addons/html_editor/tools.py and are the unit html_editor-tls-tools)
- Status: complete (one `todo!()` seam: the po-file translation of the tags)

## Ported
- icons.rs: the `Icon` struct (`has_fill`, `codepoint`, `tags` — the per-icon
  Python `frozendict`), the `ICONS` static table with all 688 entries
  transcribed mechanically from the Python file (script-generated, in file
  order, both the single- and double-quoted `_lt('...')` tag strings
  round-tripped), the frozen-dict accessors `icon()` (`ICONS[name]`,
  KeyError), `icons_get()` (`ICONS.get`), `icons_contains()` (`name in
  ICONS`), `icons_len()` (`len(ICONS)`; `ICONS.iter()` is `.items()`) and
  `Icon::tags_source()` (`icon['tags']._source`).
- Tests (3): the table shape (688 entries, unique non-empty names, tags
  non-empty except the Python `width` entry whose `_lt('')` is empty in the
  source, codepoints inside the private use areas — BMP and plane 15, e.g.
  0xFFF9B), the lookups (spot checks read back from the Python file:
  `ac_unit` 0xEB3B no-fill, `account_balance` 0xE84F filled, the
  double-quoted `medical_services` "doctor's bag" / `trophy` "winner's cup"
  tags, the miss paths and the KeyError), and the iteration (first entry
  `ac_unit`, count == len, the last entry is a member).

## Not ported (todo!() in code)
- `Icon::tags_translate(lang)` — `icon['tags']._translate(lang)`: the
  `LazyGettext._translate` machinery lives in odoo-modules
  (translate/lazy.rs, unit modules-translate), not in this unit's crates.

## Dropped (no Rust equivalent needed)
- `_lt = LazyTranslate(__name__)` — the lazy-translation wrapper; `tags`
  keeps the English source string (the `_source` of the Python value — the
  port's translations are data, as wherever a `_lt` meets the port; the
  consumers use `tags_source()` / the `tags_translate` seam).
- the `frozendict` container — a `&[(&str, Icon)]` static slice with the
  accessor functions above (insertion order preserved).
- `web/tests/test_icons.py::test_icons_metadata_list` — it compares
  `set(ICONS)` against `web/tooling/icons/icons_wishlist.txt` +
  `odoo_ui_icons_config.json` opened from the Python source tree at test
  time; those files are outside the Rust workspace (the html_editor icon
  search tests need a database in Python and are covered by the
  html_editor-tls-tools unit's no-database tests instead).

## Deviations from the Python behaviour
- `tags` is `&'static str` instead of a `LazyGettext` value: only
  `_source` (kept exactly) and `_translate(lang)` (the `tags_translate`
  seam) are observable in the Python tree's own consumers.
- `ICONS[name]` raises an internal error instead of a bare `KeyError`
  exception (the KeyError mapping of the porting guide).

## Dependencies added
- none.

## For the integrator
- Wire `Icon::tags_translate` to the odoo-modules lazy translation once the
  web crate depends on it: `LazyGettext::new(self.tags, Value::Null, "web",
  "")._translate(lang)` (translate/lazy.rs, unit modules-translate) — that
  is exactly what Python's `_lt('...')` value does; the consumer is
  html_editor/tools.py `translated_icon_tags` (unit html_editor-tls-tools).
