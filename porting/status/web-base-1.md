# web-base-1
- Crate: crates/addons/web (unit crate: porting/tmp/units/web-base-1)
- Source: addons/web/models/models.py L36-1300 (`UnlinkBlockedError`, `Base` abstract
  extension, part 1 — methods whose `def` is in the range; `_web_read_group_fill_temporal`
  has its `def` at L1253 and therefore belongs to this unit per the def-line rule)
- Status: partial

## Ported
- models/base.rs: module entry — `MAX_NUMBER_OPENED_GROUPS`, `PENDING_ATTACHMENTS_KEY`,
  `PENDING_ATTACHMENT_FIELDS_KEY`, the `regex_order` constant (`REGEX_ORDER`, repeated
  because the ORM crate keeps its copy private), the `UnlinkBlockedError` message helper,
  `is_blocking_violation` (RestrictViolation/ForeignKeyViolation), `id_key` (Python dict
  keying of id values), `raw_groupby_value`, the `Base` pure extension
  (`ModelMeta::extending(&["base"])`) registering the 18 methods below, `defs()`.
- models/base/read.rs: `web_name_search`, `web_search_read`,
  `_format_web_search_read_results`, `web_save`, `web_save_offline`, `web_save_multi`,
  `web_unlink`, `web_read` (+ the full spec walk: many2one / one2many+many2many /
  reference+many2one_reference / properties branches, `cleanup`), `web_resequence`;
  helpers `web_read_dispatch`, `rows_value`, `cleanup_vals_id`.
- models/base/group.rs: `web_read_group` (domain active-condition augmentation, order
  parsing, first-level grouping, opening of subgroups/records, `_add_groupby_values`),
  `_formatted_read_group_with_length`, `_add_groupby_values`, `_get_read_group_order`,
  `_open_groups` (+ `OpeningInfo` and the groups-tree navigation), `formatted_read_group`,
  `formatted_read_grouping_sets`, `_web_read_group_field_expand`,
  `_web_read_group_expand` (complete since 2026-12-22: the expansion on
  `FieldDef::group_expand`, empty aggregates, reversed order, the found groups keeping
  their aggregates),
  `_web_read_group_fill_temporal` (complete naive algorithm: bounds, min_groups,
  `date_range` filling, falsy groups last), `fill_temporal_kwargs`.
- 20 tests (all `#[tokio::test]`/`#[test]`, no PostgreSQL): order parsing, read-group
  order construction, web_read_group validations, fill_temporal (the docstring example,
  bounds, min_groups, passthrough, falsy-last), `_add_groupby_values` early returns,
  `_web_read_group_field_expand` gating, `web_read` id-only shortcut (incl. new ids),
  `cleanup`, `id_key`, `web_save_multi` length error, `_format_web_search_read_results`
  lengths, `web_resequence` missing field, the two `web_save` filter predicates,
  `is_blocking_violation`, the `UnlinkBlockedError` message.

## Not ported (todo!() in code)
- `web_save_offline` — `self.onchange(...)` (models.py:279) — `onchange()` is defined in
  the same Python file at L2252, which is unit web-base-2. The merge of the onchange
  values into `vals` is fully ported and runs once `onchange()` exists.
- `formatted_read_group` — `self._web_read_group_format(...)` (models.py:1197) — ported
  in unit web-base-2.
- `formatted_read_grouping_sets` — `self._web_read_group_format(...)` per grouping set
  (models.py:1078) — unit web-base-2.
- `_web_read_group_expand` (models.py:1211) — ported 2026-12-22 (the lead) on
  `FieldDef::group_expand` / `determine_group_expand` (odoo-orm); test
  `test_web_read_group_expand`.
- `_web_read_group_fill_temporal`, week granularity — `get_lang(self.env).week_start`
  (models.py:1350); `odoo_tools::misc::get_lang` is itself a `todo!` (needs res.lang).
- `_web_read_group_fill_temporal`, tz branch — `ZoneInfo(...)`/aware datetimes
  (models.py:1354); the port's `Value` model carries no timezone-aware datetimes (the
  `all_timezones()` membership test is ported).
- `web_unlink` — the final `UnlinkBlockedError` raise (models.py:363-375): the error
  carries a `.context` dict (`archivable`, `model_name`, `res_model`, `res_ids`,
  `blocked_ids`) read by the web client's dialog; `OdooError` has no context slot. The
  whole pin-pointing logic (savepoint, record-by-record retry, `ir.model._get`,
  blocked_ids, message) is ported; only the raise-with-context is the gap.

## Dropped (no Rust equivalent needed)
- `_lt = LazyTranslate(__name__)` / `SEARCH_PANEL_ERROR_MESSAGE` (models.py:29-30) —
  translation is data in the port; the constant is only used by the `search_panel_*`
  methods of unit web-base-2, which should define it there.
- `typing.TYPE_CHECKING` imports.

## Deviations from the Python behaviour
- `_web_read_group_field_expand` reports the field when it has a `group_expand`
  (`FieldDef::has_group_expand`, models.py:1205-1207). The registered form answers with
  the field *name* or null (a `FieldDef` cannot travel in a `Ret`) — see "For the
  integrator". `_web_read_group_expand` keeps the group values of a relational field as
  ids before and after the expansion: Python's `with_prefetch(all_record_ids)` has no
  counterpart (the port's recordsets are built from ids when read).
- `_open_groups`/`_add_groupby_values` registered forms take and return the mutated lists
  as values (Python mutates them in place), and an opening entry carries `group_path`
  (indexes into the groups tree) instead of a reference to the group dict.
- `_web_read_group_fill_temporal`: the port keeps one value kind per groupby — a bound
  computed from a string is promoted to midnight datetime when the existing groups carry
  datetimes (Python compares date/datetime through the subclass relation, which produces
  mixed-type dict keys there). `date + relativedelta` stays a date in the port
  (dateutil returns a datetime); comparisons are unaffected.
- `web_save_multi`/`web_read`-style conversions follow the `Value` model (e.g. a NewId
  travels as its `__new_id__` object); the `id_key` helper mirrors Python's dict keying
  (`NewId(5) == NewId(5)`, `NewId(5) != 5`), but Python's `True == 1` hash collision is
  not reproduced.
- `web_unlink` matches the SQLSTATE class directly (`23001` restrict_violation is missing
  from `SqlErrorKind`; `23503` is matched through the kind).
- Same-file private helpers (`_get_read_group_order`, `_open_groups`,
  `_add_groupby_values`, the direct impls) are called in place instead of through the
  method chain; the public entry points (`web_read`, `web_save`, `formatted_read_group`,
  `_formatted_read_group_with_length`, `_web_read_group_fill_temporal`, `web_save` from
  `web_save_offline`) dispatch through `recs.call(...)`, so overrides compose as in
  Python.

## Dependencies added
- none (the file uses odoo, odoo-tools, odoo-orm, chrono, regex only).

## For the integrator
- unit web-base-2 must provide: `onchange` (models.py:2252 — resolves through the method
  chain, nothing to wire), `_web_read_group_format` (same), and — if it calls
  `_web_read_group_field_expand` dynamically — note that the registered form returns the
  field *name* (or null), not a field description; look the field up with
  `Records::class().field(name)`.
- `_web_read_group_expand` is NOT registered (its result cannot travel in a `Ret`); if a
  model overrides it in Python, expose a registered wrapper or wire the direct call.
- (done 2026-12-22) `FieldDef.group_expand` / `determine_group_expand` are in odoo-orm:
  `_web_read_group_field_expand` and `_web_read_group_expand` (models.py:1199, 1211-1250)
  are complete.
- when `OdooError` can carry a context dict, finish `web_unlink`'s raise
  (models.py:363-375, the error and its context are already built at the todo site).
- when `res.lang` is reachable (`get_lang`), restore the week `days_offset` of
  `_web_read_group_fill_temporal` (models.py:1347-1351) and the tz branch
  (models.py:1352-1354, 1363-1364, 1370-1371).

## Integration pass (2026-12-23)
- `web_save_offline` calls `onchange` and the two `formatted_read_group*`
  bodies call `_web_read_group_format` through the method chain — the
  web-base-2 seams are closed.
- The week `days_offset` of `_web_read_group_fill_temporal` is computed from
  `shared::lang_week_start` (the res.lang resolution); the tz branch stays a
  `todo!` (the `Value` model has no tz-aware datetimes).
- `web_unlink`'s raise-with-context stays a `todo!` (OdooError has no context
  slot — see `web-integration.md`).
