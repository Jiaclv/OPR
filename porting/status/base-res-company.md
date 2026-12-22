# base-res-company
- Crate: `crates/addons/base` (`odoo_addon_base`)
- Source: `addons/base/models/res_company.py`, `addons/base/models/res_country.py`
- Status: complete (with the `todo!()` list below)

## Ported
- `res_company.rs` (entry): `defs()` (4 classes in Python order) + the `CachedSpec`
  registrations of the two `CachedModel`s (`_cached_data_fields`, `_cached_data_domain = []`).
- `res_company/res_company.rs`: module-level `company_default_for` data (`CompanyDefaultFor`
  and the three compute/inverse/compute_sql functions), `res.company` in full —
  all 42 fields (related/computed/inverse/selection/one2many/many2many declarations,
  the two non-stored implicit many2manys `parent_ids` / `uninstalled_l10n_module_ids`),
  the `_name_uniq` constraint, `_inherit = ['format.address.mixin', 'format.vat.label.mixin']`,
  `_parent_store`, `_order = 'sequence, name'`, and the methods `copy`, `_get_logo`,
  `_default_currency_id`, the `paperformat_id` default lambda, `init`,
  `_get_company_root_delegated_field_names`, `_get_company_address_field_names`,
  `_get_company_address_update`, `_compute_parent_fields`, `_compute_parent_ids`,
  `_compute_address`, the six `_inverse_*`, `_compute_logo_web`,
  `_compute_uses_default_logo`, `_compute_color`, `_inverse_color`, the three onchanges,
  `_compute_uninstalled_l10n_module_ids` (SQL verbatim, `execute_named`),
  `install_l10n_modules`, `_get_view`, `_search_display_name` (user_preference),
  `_compute_empty_company_details`, `create`, `write`, `_check_active`,
  `_check_root_delegated_fields`, `_get_main_company`, `__accessible_branches` (ormcache),
  `_accessible_branches`, `_all_branches_selected`, `action_all_company_branches`,
  `_get_public_user`, `_init_company_defaults`, `_get_zeep_cache__` (ormcache stable),
  `_get_zeep_client__`, plus `ZeepOrmCache` and the `models_cached::cached_model_methods()`
  of `CachedModel`.
- `res_company/res_country.rs`: the constant tables `FLAG_MAPPING`, `NO_FLAG_COUNTRIES`,
  `EUROPEAN_ECONOMIC_AREA_COUNTRY_CODES`, `FR_AND_OVERSEAS_TERRITORIES`, `SEPA_COUNTRIES`;
  `res.country` (all 14 fields, the 3 SQL constraints, `name_search` by 2-letter code,
  `_phone_code_for` (ormcache stable), `create`/`write` (uppercase code +
  `invalidate_ormcache('templates')`), `get_address_fields`, `_compute_image_url`,
  `_check_address_format`, `_compute_country_group_codes`); `res.country.group`
  (`_sanitize_vals`, `create`, `write`, `_check_code_uniq`); `res.country.state`
  (`name_search` with the `in` operator, `_search_display_name`, `_get_name_search_domain`,
  `_compute_display_name`, `_name_code_uniq`). The pure helpers
  `address_format_keys` / `address_format_keys_are_valid` / `flag_image_url` /
  `name_search_domain` are factored out for the tests.
- `res_company/tests.rs`: 17 database-free tests — the constant tables, the flag URLs, the
  address-format key extraction and validation (incl. the UserError of `_check_address_format`),
  `_get_name_search_domain` (the `Altan(AA)` / `Altan ( AA )` / `Vescillo (Vesilo)` cases of
  `test_res_country.py`), `_sanitize_vals`, `copy`'s UserError, the delegated/address field
  names, `_get_company_address_update`, `_search_display_name` with `user_preference`,
  `_compute_parent_ids` on a cached parent path, `_compute_display_name` of
  `res.country.state` (`'Altan (AA)'` and the `'Altan \t --AA--'` formatted form), the
  `CachedSpec` registrations of `defs()`, and the `ZeepOrmCache::add` todo.

## Not ported (todo!() in code)
- `_compute_from_ir_default` — needs `Field.get_company_dependent_fallback` (unit orm-fields-2) (res_company.py:21)
- `_inverse_to_ir_default` — needs `Field.convert_to_cache` + `ir.default.set` (units orm-fields-2 / base-ir-model-data) (res_company.py:30)
- `_compute_sql_ir_default` — needs `get_company_dependent_fallback` + the query-join API (units orm-fields-2 / orm-domain) (res_company.py:36)
- `install_l10n_modules` (its `is_ready_and_not_test` expression) — needs `modules.module.current_test` (unit modules-loading) (res_company.py:309); the call panics when reached
- `_get_view` — needs the arch/view shapes of `ir.ui.view._get_view` (units base-ir-ui-view / base-ir-ui-view-base) (res_company.py:317)
- `_get_zeep_client__` — needs the `zeep` SOAP client library (third-party, no Rust port) (res_company.py:572)
- `ZeepOrmCache::add` — needs an ormcache write-back API (unit orm-core cache.rs) (res_company.py:587)

## Dropped (no Rust equivalent needed)
- `_valid_field_parameter` override (res_company.py:550) — the port validates parameters
  through `FieldDef::valid_field_parameter`, not a model method; `company_default_for`
  cannot be accepted until `FieldDef` can carry it.
- `_explanation` of `res.company` / `res.country` / `res.country.state` and
  `_rec_names_search = ('name', 'code')` of `res.country` / `res.country.state` —
  `ModelMeta` has no slots for them (contract gap, same as in the ORM port).
- `BinaryBytes(..., filename='logo.png')` of `_get_logo` — the filename of a binary
  value has no equivalent in the port's `Value::binary`.
- `ZeepCache` / `zeep.Transport` / `zeep.Client` — third-party SOAP client; only the
  `ZeepOrmCache` bookkeeping struct is kept.

## Deviations from the Python behaviour
- `create` (res.company and res.country) mutates its own copies of `vals_list` and hands
  them to `super()`; Python mutates the caller's dicts in place. Same for the
  `_sanitize_vals` pipeline of `res.country.group`.
- `_get_main_company` uses `ref_('base.main_company', raise_if_not_found=False)` instead
  of Python's `try: ... except ValueError:`.
- `_compute_parent_ids` on a `parent_path` whose segments yield no id raises the
  Python `IndexError` as an internal error.
- The set/dict constants (`EUROPEAN_ECONOMIC_AREA_COUNTRY_CODES`, `FLAG_MAPPING`, ...)
  become ordered slices; membership is a linear scan.
- `_check_address_format` validates the format with a hand-written scanner that
  replicates Python's `ValueError` (incomplete format, unsupported conversion character)
  and `KeyError` (unknown key) conditions; a bare `%s` conversion is accepted (Python
  formats the mapping itself), and the not-enough-arguments `TypeError` of repeated bare
  conversions is not simulated.
- The ormcache key expressions of `__accessible_branches`
  (`'frozenset(self.env.companies.ids)', 'self.id', 'self.env.uid'`) and `_get_zeep_cache__`
  (`'self.id'`) are registered verbatim; `cache.rs::evaluate` only knows a fixed expression
  list, so dispatching those two methods errors until it supports them (see below).
- The tests build their fixture classes from the `ModelDef`s and give them stub
  `check_access` / `check_field_access` chains (the real ones are the ORM's BaseModel
  methods, absent from a hand-composed registry).

## Dependencies added
- none (only `regex`, already in the crate's dependency list).

## For the integrator
- `cache.rs` (`evaluate`) should support the key expressions
  `frozenset(self.env.companies.ids)` and `self.id` — until then, dispatching
  `res.company.__accessible_branches` / `_get_zeep_cache__` through `Records::call`
  fails on key evaluation (`orm-core`).
- `_get_view` of `res.company` is `todo!()` until the ir.ui.view port defines the arch
  representation (`base-ir-ui-view` / `base-ir-ui-view-base`); the override then needs
  `cx.call_super` plus the readonly patching of the delegated fields.
- `current_test()` in `res_company/res_company.rs` must be replaced by the
  `modules.module.current_test` flag of the modules-loading unit.
- The `company_default_for` mechanism (res_company.py:19-57) needs an extension point on
  `FieldDef` (`company_default_for`, `compute_sql`, `write_sequence` parameters) once an
  addon unit ports company-dependent fields with it; `init`'s post-init branch and
  `_init_company_defaults` are structured but dead until then (both documented in place).
- `ModelMeta` has no slots for `_explanation` / `_rec_names_search`; when the contract
  gains them, `res.country` / `res.country.state` should declare `('name', 'code')` (the
  base `_search_display_name` already handles `_rec_names_search`).
- `ZeepOrmCache::add` needs an ormcache write-back (or `_get_zeep_cache__` returning a
  mutable handle) when the zeep replacement exists.


## Integration pass (base-integration)
Integration pass: `ZeepOrmCache::add` writes back through `OrmCache::add_value` (async); the fixture asserts the ormcache-layer boundary (the seeding API is pub(crate) in odoo-orm).
