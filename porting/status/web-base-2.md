# web-base-2
- Crate: odoo_addon_web (`crates/addons/web`)
- Source: addons/web/models/models.py L1300-2634 (the `Base` abstract-extension methods whose `def` is in the range, the `ResCompany` extension, the `RecordSnapshot` class)
- Status: complete (with the `todo!` gaps listed below)

## Ported
- `base_2.rs`: the `BasePart2` pure extension of `base` (`ModelMeta::extending(&["base"])`, all methods with `def` at L1300-2486, in file order) and the `ResCompany` extension (`extending(&["res.company"])`: `create`/`write`/`_get_asset_style_raw`/`_update_asset_style`); `defs()` lists both in Python order.
- `base_2/shared.rs`: module constants (`SEARCH_PANEL_ERROR_MESSAGE`, `READ_GROUP_DISPLAY_FORMAT` copied from odoo/orm/models.py:344), the inlined `tools.misc.get_lang` (`get_lang_data`, dynamic `res.lang.get_installed`/`_get_data` calls — same pattern as the committed base-ir-qweb-render unit), `lang_week_start`, the date helpers on dynamic values (`value_add_interval`, `value_start_of`, `value_strftime`, tz conversions, `format_group_label`/`format_week_label`).
- `base_2/read_group.rs`: `_web_read_group_format`, `_web_read_group_groupby_formatter`, `_web_read_group_groupby_properties_formatter` (free functions + registered `method!` wrappers), `read_progress_bar`; the groupby formatters for many2one / many2one paths (`any` domains), many2many (`not any`), id, date/datetime time granularities (server-format domains + labels), number granularities (`field.part` domains) and the properties formatters (selection / many2one / many2many / tags / date-datetime).
- `base_2/search_panel.rs`: `_search_panel_field_image`, `_search_panel_domain_image`, `_search_panel_global_counters`, `_search_panel_sanitized_parent_hierarchy`, `_search_panel_selection_range`, `search_panel_select_range`, `search_panel_select_multi_range` (selection / many2many / many2one branches, group_by + group_domain counters, limit errors).
- `base_2/onchange.rs`: `onchange_batch`, the full `onchange` driver (defaults, x2many line prefetch + cache copy to new lines, changed-value isolation, inherits handling, snapshot0/snapshot1, `env.protecting` + `modified`, onchange-method loop with `visited_onchanges`, warning formatting) and `web_override_translations`.
- `base_2/snapshot.rs`: `RecordSnapshot` (`new`/`fetch`/`py_eq`/`has_changed`/`diff` with the command serialization: delete/unlink for removed lines, update for changed lines, create for new lines, link + update against `_origin` for real lines), driven by a `web_read` resolver parameter.
- Tests (32, all database-free): read-group formatting (selection / many2one / many2many / id / dotted m2o path / month / quarter / week / hour / number granularities / invalid granularity), search-panel pure cores (hierarchy sanitization, global counters, `json.dumps` shapes), `RecordSnapshot` (fetch, equality, has_changed simple + x2many, diff create/update/remove/link-data/force/no-other) and the onchange driver (batch assert, first call through the registered `onchange` with an `@api.onchange('name')` stand-in, unknown-fields short-circuit, `translate_is_true`). Fixture: `test_util.rs` registers `test.model`/`test.line`/`res.company`/`res.lang`/`ir.default` stubs on a plain registry (no database); the `web_read` resolver reads the record caches.

## Not ported (todo!() in code)
- `_web_read_group_groupby_formatter` (models.py:1451) and `_web_read_group_groupby_properties_formatter` (models.py:1556) — Python returns a formatter *closure*, which cannot travel through a dynamic `call` (contract §13). The logic is ported as the free functions `read_group::groupby_formatter` / `groupby_properties_formatter`; the registered bodies are `todo!`s.
- `read_progress_bar` (models.py:1676) and `_search_panel_domain_image` (models.py:1771) — call `formatted_read_group`, defined in L36-1300 (**unit web-base-1**). The rest of both methods is ported behind the `todo!` call site.
- `RecordSnapshot::diff` (models.py:2584/2622) — reads the simple fields through `web_read` (**unit web-base-1**). The production resolver (`snapshot::web_read_resolver`) is a `todo!`; the pure command logic is `diff_impl` and is covered by tests with a cache-reading stub.
- The `__fold` branch of `_web_read_group_format` (models.py:1206/1433) — ported 2026-12-22 (the lead): `expand_conditions` re-evaluates the conditions of `_web_read_group_field_expand` (web-base-1, whose `Field` result cannot travel through `call`) on `FieldDef::has_group_expand`, and the fold logic reads `ModelMeta::fold_name()`.

## Dropped (no Rust equivalent needed)
- `MAX_NUMBER_OPENED_GROUPS`, `PENDING_ATTACHMENTS_KEY`, `PENDING_ATTACHMENT_FIELDS_KEY` — module constants of L30-33 used only by the first part of the Python file (unit web-base-1).
- `UnlinkBlockedError` — L36-40, unit web-base-1 (a `ValidationError` subclass: `OdooError::validation` there).
- Python `typing` annotations (`DomainType`, `typing.Literal`, ...) — no Rust equivalent needed (dynamic `Value` / plain types).
- `RecordSnapshot.__slots__` — the port is a plain struct.

## Deviations from the Python behaviour
- `get_lang(self.env)` is inlined as dynamic `res.lang.get_installed` / `res.lang._get_data(code=...)` calls (`shared::get_lang_data`); the odoo-tools port of `get_lang` is itself a `todo!`.
- The group labels are rendered with English month names (`format_ldml_datetime`; babel needs a CLDR data crate); the quarter pattern renders as `Q<no> <year>`; the week label uses `date_utils.weeknumber` with the language `week_start` as first week day and `min_week_days` approximated (4 for Monday-start locales, 1 otherwise).
- `formatter_date_number_granularity` on a `None` value returns the `(value, domain)` pair the caller unpacks; Python returns a one-element list there, which would crash the `a, b = formatter(value)` unpacking.
- The `__extra_domain` of a group is `list(Domain.AND(...))` — the legacy prefix form (`["&", leaf, leaf]` for two leaves), as Python produces.
- Relational groupby values are ids (contract §13); the formatters browse the comodel and read `display_name` under `sudo(true)` where Python reads `value.sudo().display_name`.
- `with_prefetch` is dropped (the port's recordsets carry no prefetch list); the properties formatters browse the ids directly.
- The fold logic reads `_fold_name` through `ModelMeta::fold_name()` (the class attribute, `'fold'` unless the model declares it). Falsy group values are skipped in the fold loop where Python would crash on `False.sudo()[fold_name]`.
- New-id dict lookups in `diff` use Python's `NewId.__eq__` payload equality (origin/origin or ref/ref) through a helper, because the port's `NewId` equality is identity-based; the `{NewId(id_): snap}` re-key keeps new ids as-is instead of re-wrapping them.
- `search_panel_*` methods merge the explicit keyword arguments over the `**kwargs` they forward (Python would raise a duplicate-key `TypeError` on such calls; the merge matches the intent — the callers never pass those keys).
- `onchange` works on a local copy of `values` (Python mutates the caller's dict, which the caller does not reuse).
- The onchange `result["warnings"]` is a `Value::Array` of `[title, message, type]` triples — the convention the ORM's `apply_onchange_methods` (unit orm-access) implements for `result['warnings'].add(...)`; the driver deduplicates like the Python `OrderedSet`.
- Writing an inherited field in `onchange` is skipped when the parent recordset is empty (Python would raise through `ensure_one`; the empty write is a no-op there).
- `_get_asset_style_raw` passes company *ids* to `ir.qweb._render` (a recordset cannot travel through `call`); `search_count` in `search_panel_select_multi_range` passes `limit=None`.
- `group_domain` keys in `search_panel_select_multi_range` are built with a small `json.dumps`-shaped serializer (`", "` between array items, like Python).

## Dependencies added
- None (only the crate's existing dependencies are used; `indexmap` is deliberately not used — ordered dicts are `Vec<(key, value)>` pairs with linear lookups).

## For the integrator
- Once unit **web-base-1** lands, replace the three `todo!` call sites that reach it: models.py:1676 (`read_progress_bar`) and models.py:1771 (`_search_panel_domain_image`) become dynamic `recs.call("formatted_read_group", ...)` (decode the returned list of dicts); models.py:2584/2622 (`snapshot::web_read_resolver`) becomes a dynamic `record.call("web_read", ...)` returning the singleton dict. The tests keep working either way: they install a cache-reading resolver through `snapshot::set_web_read_resolver` (a `OnceLock`, first installation wins — remove or keep as the test seam).
- The two formatter methods (`_web_read_group_groupby_formatter` / `_web_read_group_groupby_properties_formatter`) cannot return their Python closure result over `call`; either keep their `todo!` bodies (internal callers use the free functions) or define a serializable cross-unit contract for them.
- (done 2026-12-22) `FieldDef.group_expand` and `ModelMeta.fold_name` exist: the `todo!` in `read_group::add_fold_information`/`expand_conditions` is gone.
- The onchange driver relies on the ORM convention for warnings (`result["warnings"]` = array of `[title, message, type]` triples) and on `Records::apply_onchange_methods` / `Records::modified` / `registry.field_depends` / `registry.field_computed` — all committed ORM APIs.

## Integration pass (2026-12-23)
- `read_progress_bar` and `_search_panel_domain_image` call
  `formatted_read_group` (web-base-1) through the method chain; the
  production `web_read` resolver of `RecordSnapshot::diff` is the dynamic
  `record.call("web_read", ..)` (the test stub seam still wins when
  installed).
- The two formatter registered bodies stay `todo!`s (Python closures, contract
  §13 — see `web-integration.md`).
