# orm-fields-1
- Crate: odoo-orm
- Source: orm/fields_numeric.py, orm/fields_textual.py, orm/fields_temporal.py, orm/fields_misc.py, orm/fields_selection.py, orm/fields_reference.py
- Status: complete (code) — `u.cmd orm-fields-1 check` reports zero errors/warnings in my
  files; the unit crate itself cannot compile yet because `records.rs` (unit orm-records,
  mid-refactor) has 4 errors. Verified with a throwaway scratch crate (see below).

## Ported
- fields.rs (wiring): the 8 `todo!()` conversions dispatched by `field.ty`; the base
  `Field` conversions of fields.py:1121-1222 as free functions `base_convert_to_column`,
  `base_convert_to_cache`, `base_convert_to_record`, `base_convert_to_read`,
  `base_convert_to_write` (inline in `FieldDef::convert_to_write`), `base_convert_to_export`,
  `base_convert_to_display_name`; `ExpressionGetter` type alias; per-type `_get_attrs` /
  `_setup_attrs__` derivations appended to `FieldDef::setup_attrs` (Integer/Float/Monetary
  aggregator default + `sequence` → None, Html `email_outgoing` sanitize shortcut + the
  html_translate warning, BaseString translated-stored-related warning); `FieldDef::get_depends`
  now composes BaseString.get_depends (translated stored fields drop depends_context) and
  Char.get_depends (display_name depends on lang) around `get_depends_base`;
  `update_db_column` generic (fields.py:1281/1295) as `FieldDef::update_db_column_generic`;
  `FieldDef::reference` now takes the `selection` parameter (Reference extends Selection);
  `valid_keys` for Reference; the `min_display_digits` setter now sets
  `digits = FloatDigits::NoPrecision` when unset (Python `digits = False`).
- fields_numeric.rs: Integer (column/cache incl. the one2many-inverse dict case,
  record, read with the MAXINT float escape, export, `_update_inverse`), Float (get_digits /
  get_min_display_digits + their `_description_*`, column with float_repr, cache with
  float_round, record, export, `round`/`is_zero`/`compare` static helpers), Monetary
  (get_currency_field, the setup assertion helper, `_description_currency_field`,
  convert_to_column_insert incl. the values/related-currency branches, cache with the
  currency round + `float(float_repr(...))` flow, record/read/write/export).
- fields_textual.rs: BaseString (column, column_insert, cache with the bytes/str paths and
  the `_validated_cache_value` hooks, record with the translation-dict projection +
  translation_lang, write identity, `_update_cache` over the port Cache, `cache_get` = the
  `_get_cache_impl`/LangProxyDict read path, `_convert_db_column` +
  base `update_db_column` + Char's varchar widen composed in `base_string_update_db_column`,
  get_depends helpers, `_description_translate`), Char (`_description_size`/`_description_trim`),
  Html (`html_sanitize_opts` with the class defaults, `sanitize_vals`, validated-cache-value
  hook, `escape`, `to_plaintext`), LangProxyDict (get/get_item/set_item/del_item/iter/len/
  clear over the port's `Cache`, with the `(key or key.origin)` fallback rules).
- fields_temporal.rs: BaseDate (`start_of`/`end_of`/`add`/`subtract` wrappers,
  `_expression_property_getter` as `base_date_expression_property_value`), Date (`today`,
  `context_today` with the env tz, `to_date`/`from_string`/`to_string`, cache, column,
  export, display_name), Datetime (`now` (µs stripped), `today` (midnight),
  `context_timestamp`, `to_datetime` with the partial-value format truncation
  (`DATETIME_FORMAT[:len(value)-2]`), `from_string`, `to_string`, cache, column, export,
  display_name), DATE_LENGTH / DATETIME_LENGTH.
- fields_misc.rs: Boolean (column/cache/export, `_condition_to_sql` for `in`/`not in`
  as IS TRUE / IS NOT TRUE), Json (record copy, cache JSON round-trip, column, export),
  Id (update_db no-op, convert_to_column passthrough).
- fields_selection.rs: `selection_apply_selection_add` (the `_setup_attrs__` extension:
  merge_sequences order, ondelete policies + their validation, required-field rule),
  `_description_selection` (static + method forms, ir.model.fields translations),
  `get_values`, `_default_group_expand`, the setup assertion, convert_to_column/cache
  (with the `validate`/`_selection is not None` rules)/export.
- fields_reference.rs: Reference (`reference_parse`, column via the base conversion, cache
  with the model selection validation + exists check, record/read/export/display_name),
  Many2oneReference (`model_field` accessor + setup assertion, cache through the Integer
  conversion, `_record_ids_per_res_model`).

## Not ported (todo!() in code)
- `FieldDef::convert_to_onchange` — Odoo 20 has **no** `convert_to_onchange` anywhere in
  `odoo/orm/` (upstream removed it; the onchange snapshot uses `convert_to_cache` /
  `convert_to_record` in models.py). The method is kept because the contract §8 declares
  it; the integrator should drop it from fields.rs and the contract.
- fields.py:1255 (fields.rs update_db) — adding the NOT NULL constraint in the registry
  post-init phase (`pool.post_init` / `post_constraint`, `_init_column_data`), unit orm-crud.
- fields_numeric.py:213 `Monetary._description_aggregator` — needs `_as_query` /
  `_read_group_select` (unit orm-search).
- fields_textual.py:42 `BaseString._compute_related` — needs base `Field._compute_related`
  (fields.py:731, unit orm-records).
- fields_textual.py:91 `BaseString.get_column_update` — needs the per-context
  `transaction.field_data` layout (unit orm-core/orm-crud).
- fields_textual.py:124 `BaseString.convert_to_cache` dict branch — needs
  `res.lang._get_active_by` + StoredTranslations (unit odoo-modules/orm-read).
- fields_textual.py:145 `_validated_cache_value` callable-translate fixup — needs the
  translate closure call (odoo.tools.translate, unit odoo-modules).
- fields_textual.py:159 `convert_to_record` edit_translations machinery — needs
  ParsedTranslation (unit odoo-modules/orm-read).
- fields_textual.py:85 `convert_to_column_insert` StoredTranslations.validate — unit odoo-modules.
- fields_textual.py:217 `_get_stored_translations` — needs the prefetch_langs fetch
  (unit odoo-modules/orm-read).
- fields_textual.py:254 `_cache_missing_ids`, :260 `_to_prefetch`, :266 `_insert_cache` —
  need the fetch/prefetch machinery (unit orm-records / orm-core).
- fields_textual.py:302 `_inverse_related` — needs the related-field machinery
  (unit orm-registry/orm-records).
- fields_textual.py:323 `BaseString.write` — needs StoredTranslations/ParsedTranslation +
  base Field.write (unit odoo-modules/orm-crud).
- fields_textual.py:424 `BaseString.to_sql`, :452 `condition_to_sql` — need
  StoredTranslations.fallback_langs + the search machinery (unit orm-search).
- fields_textual.py:436 `BaseString.expression_getter` — unit orm-search.
- fields_textual.py:675 `Html.write`, :681 `_check_sanitize_overridable`,
  :737 `_validated_cache_value` — need `odoo.tools.html_sanitize` / `html_normalize`
  (unit odoo-modules/tools).
- fields_textual.py:744 `Html.is_empty`, :746 `Html.from_plaintext` — need
  `odoo.tools.is_html_empty` / `plaintext2html` (unit odoo-modules/tools).
- fields_temporal.py:37 `BaseDate.expression_getter`, :82 `property_to_sql` /
  `_generic_property_to_sql`, :282 `Datetime.expression_getter` — need `get_lang`
  (`res.lang`) + the READ_GROUP_*_GRANULARITY constants and the search machinery
  (unit orm-search / orm-read-group).
- fields_misc.py:129 `Id.expression_getter` — unit orm-search.
- fields_reference.py:94 `Many2oneReference._update_inverses` — needs `pool.field_inverses`
  + `invf.get_comodel_domain` (units orm-registry/orm-fields-2).
- fields_reference.py:121 `_record_ids_per_res_model` compute fallback — needs
  `field.compute_value` (unit orm-records).
- fields_misc.py:36 `Boolean._condition_to_sql` non-in operators fall through to the base
  `Field._condition_to_sql` (fields.py:1432, unit orm-search).
- fields.py:1143 base `convert_to_column_insert` ir.default fallback (called from
  `base_string_convert_to_column_insert` for company-dependent fields) — unit orm-records.
- The `_` arm of `FieldDef::convert_to_column` / `convert_to_cache` / `convert_to_record` /
  `convert_to_read` / `convert_to_export` / `convert_to_display_name` for Many2one,
  One2many, Many2many, Binary, Image, Properties, PropertiesDefinition — unit orm-fields-2
  (same-name functions expected, see the naming convention below).

## Dropped (no Rust equivalent needed)
- `Field.__get__` / `Field.__set__` / `Id.__get__` / `Id.__set__` — descriptors; the port
  reads/writes through `Records::field_get` / `field_set` / `id()` (unit orm-records).
- `Id.to_sql` — the column identifier is built by `query.rs` (`TableSQL::get`).
- Class attributes already expressed elsewhere: `_column_type` of every type
  (`FieldDef::column_type`), `falsy_value` (the record-format conversions return the falsy
  value directly), `Boolean.type`, `Id.string/store/readonly/prefetch` (`FieldDef::id`).
- `Integer.type`/`Float.__init__`/`Monetary.__init__`/`Selection.__init__`/
  `BaseString.__init__` constructor plumbing — replaced by the `FieldDef` builders and
  chained setters.
- `_related_*` properties (related-attr propagation) — the registry composition (unit
  orm-registry) walks the related field instead.
- `Monetary.write_sequence = 10` — flush ordering belongs to the write/flush machinery
  (unit orm-crud); the port's Cache has no per-field write order yet.
- `Selection._get_attrs` `group_expand=True` default — done 2026-12-22: `FieldDef::group_expand(GroupExpandSpec)`
  with `From<bool>` (`true` → `GroupExpandSpec::SelectionDefault`, resolved by
  `determine_group_expand` through `selection_default_group_expand`; `false` → `Off`), plus the
  `Name` (model method: receives the group ids and the legacy domain, returns ids/values or a
  recordset) and `Closure` forms; `has_group_expand()` feeds `_description_group_expand`, and
  `merge_field_into` carries `group_expand`/`compute_sql` across field overrides.
- `Selection._selection_modules` — needs the per-override module tracking
  (`field._module`) that the port's FieldDef does not keep; ir.model.fields will rely on
  registry data (unit orm-registry).
- `Selection.setup_related` (selection := lambda of the related field's description) —
  registry composition.
- `Char._setup_attrs__` size assertion — `size` is typed `Option<i64>`.
- `Char._get_attrs` `mark_as_copy('name')` default — `odoo.tools.translate` is not ported
  and the port's `copy` parameter is a boolean, not a callable.
- `Html.convert_to_record` `markupsafe.Markup` wrapper — the port's record format is the
  HTML string itself (Rust strings are inert data; nothing auto-escapes).
- `Html._description_sanitize*` / `_description_strip_*` / `_related_sanitize*` — covered
  by `html_sanitize_opts` (the same defaults, one accessor).
- `BaseString.is_text = True` — no consumer in the port yet (the webclient description
  machinery is not ported).
- `LangProxyDict.__repr__` pointer part — `Debug` prints lang only.
- Python `datetime`/`date` tz-aware values in `Datetime.to_datetime` — the port's
  `Value::Datetime` is always naive UTC, so the "expects a naive datetime" ValueError has
  no input to reject.

## Deviations from the Python behaviour
- Value formats: the cache format holds `Value::Null` for Python `None`; the record/read
  formats hold `Value::Bool(false)` where Python holds `False`; `PsycopgJson(x)` column
  parameters are the `Value` itself (the SQL layer renders objects as JSON text).
- Signature changes to the contract §8 (see also "For the integrator"): `convert_to_column`
  gained `validate: bool` and became async (Float/Monetary/Json/BaseString need the
  environment); `convert_to_write` became async and takes `recs` (the base implementation
  chains the async conversions); `convert_to_export` became async (Reference needs the
  display name); `update_db` became async, takes `columns: &Object` and returns whether the
  schema changed.
- `Many2oneReference.convert_to_cache` yields `Int(0)` for an unset value (Python:
  `int(None or 0)` through the Integer conversion — the code, despite its "id or None"
  comment).
- `Reference` write/read format is the `"model,id"` string: Python's recordset values and
  record-format results have no `Value` representation (see `reference_parse`).
- `Html` sanitize shortcut `email_outgoing` is normalized at setup as in Python.
- `date_context_today`/`Datetime.context_timestamp` compose `Environment::tz` (context)
  with `Environment::tz_of_record` (the user fallback) to reproduce `env.tz`'s `or` chain.
- `Datetime.to_datetime` supports exactly the lengths whose truncated
  `DATETIME_FORMAT[:len-2]` is parseable (4/7/10/13/16/19 chars); the other lengths raise
  like Python's strptime. Microsecond strings ("...SS.fff") raise, as in Python.
- `update_db` for Char/Text/Html implements the column part (create / varchar widen /
  translatable conversion) but NOT the not-null handling of fields.py:1248 (todo above);
  the same not-null part is reached for the other types after the generic
  `update_db_column`.

## Dependencies added
- none (uses `odoo-tools` (float_utils, date_utils, sql, misc), `chrono`, `chrono-tz`,
  `indexmap`, all already in the crate's Cargo.toml).

## Naming convention for the per-type functions (for orm-fields-2 and the integrator)
- One free function per Python class method, in the `fields_<name>.rs` file of the Python
  class that defines it; **first parameter is `field: &FieldDef`** (the `self`), then the
  Python parameters in order.
- Name: `<type>_<method>` with `<type>` the snake_case Python class name:
  `integer_convert_to_cache`, `float_get_digits`, `monetary_get_currency_field`,
  `base_string_convert_to_cache` (BaseString methods shared by Char/Text/Html),
  `char_get_depends`, `html_sanitize_vals`, `date_convert_to_cache`, `date_today`,
  `datetime_context_timestamp`, `json_convert_to_column`, `boolean_convert_to_cache`,
  `id_update_db`, `selection_convert_to_cache`, `selection_apply_selection_add`,
  `reference_convert_to_cache`, `many2one_reference_convert_to_cache`.
- All `convert_*` functions are `async` (uniform with the dispatcher), taking
  `(field, value, recs[, validate/use_name_get])`; `update_db` functions take
  `(field, model, columns: &Object)` and return `OdooResult<bool>`.
- Python `@staticmethod`s become plain functions without the field parameter when they do
  not need it (`date_today()`, `datetime_now()`, `html_escape(&Value)`); the
  `_description_*` accessors take `(field[, recs/env])`.
- The dispatch signatures in fields.rs are: `convert_to_column(&self, value, recs, validate)`,
  `convert_to_cache(&self, value, recs, validate)`, `convert_to_record(&self, value, recs)`,
  `convert_to_write(&self, value, recs)`, `convert_to_read(&self, value, recs, use_name_get)`,
  `convert_to_export(&self, value, recs)`, `convert_to_display_name(&self, value, recs)`,
  `convert_to_onchange(&self, value, recs, names)`, `update_db(&self, model, columns)`.
  orm-fields-2: replace the `todo!("... (unit orm-fields-2)")` arms of Many2one /
  One2many / Many2many / Binary / Image / Properties / PropertiesDefinition with calls to
  `crate::fields_relational::many2one_convert_to_cache(field, value, recs, validate)`-style
  functions (same shape as orm-fields-1's).

## For the integrator
- Replace the `todo!("TODO(port): fields.py:<line> ... (unit orm-fields-2)")` arms in
  `fields.rs::convert_to_column` / `convert_to_cache` / `convert_to_record` /
  `convert_to_write` / `convert_to_read` / `convert_to_export` /
  `convert_to_display_name` / `update_db` once `fields_relational.rs` /
  `fields_binary.rs` / `fields_properties.rs` exist, using the naming convention above.
  `convert_to_onchange` should be **removed** (no Python counterpart in Odoo 20) —
  contract §8 change.
- `FieldDef::reference` now takes `(name, selection)`; `valid_keys` gained the Selection
  parameters for `FieldType::Reference`. Addon crates define Reference fields as
  `FieldDef::reference("field", SelectionSpec::Static(vec![("model", "Label"), ...]))`.
- `FieldDef::min_display_digits` sets `digits = NoPrecision` when unset (Python
  `digits = False`) — Float fields with only `min_display_digits` are NUMERIC columns.
- `update_db` is async and takes `&Object`; the NOT NULL post-init branch is a `todo!`
  until orm-crud lands `pool.post_init` / `post_constraint`.
- The `validate` parameter of `convert_to_column` must be threaded from the callers
  (`models_write`/`get_column_update` pass `validate=False`, like Python).
- `fields.rs` touched outside the 8 dispatch methods (all listed above): setup_attrs
  derivations, get_depends composition, `min_display_digits` fix, `reference` builder,
  `ExpressionGetter` alias, `base_convert_*` free functions, the existing
  `test_column_types` updated for the new `reference` builder.
- Verification: `u.cmd orm-fields-1 check` (2026-12-21) — the only errors left are in
  `records.rs` (unit orm-records mid-refactor: `update_cache` / `field_get` / `field_set`
  calls at records.rs:343/579/600/622); my six files plus `fields.rs` produce zero errors
  and zero warnings. To run the tests before orm-records landed, the unit modules were
  compiled in a throwaway scratch crate under %TEMP% with `records.rs`'s four unfinished
  calls replaced by `todo!()` and orm-records'/orm-core's mid-refactor test modules
  disabled: `cargo test` → 150 passed, 7 failed, all 7 failures in other units' test
  modules (domains::optimize x4, environments::cache x2, environments::transaction x1);
  all 31 tests of fields_numeric/fields_textual/fields_temporal/fields_misc/
  fields_selection/fields_reference plus the existing fields.rs tests pass. Re-run
  `u.cmd orm-fields-1 test` in this crate once orm-records is done; no change is expected.
