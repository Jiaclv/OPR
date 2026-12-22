# base-res-partner
- Crate: odoo_addon_base (`crates/addons/base`)
- Source: `addons/base/models/res_partner.py` L132–1399 (plus the constants of L1–131 this part needs: ADDRESS_FIELDS, EU_EXTRA_VAT_CODES, `_tzs`)
- Status: complete

## Ported
- `res_partner.rs`: module helpers — `ADDRESS_FIELDS` (L46), `EU_EXTRA_VAT_CODES` (L49), `_TZS`/`_tz_get` (L137–139), the `%(key)s` interpolation that stands for Python's `%`-formatting, a werkzeug-`url_parse` stand-in (`ParsedUrl`, scheme/netloc/path/`to_url`), a `randint(1,11)` stand-in; `FormatVatLabelMixin` (`format.vat.label.mixin`: `fields_get`); `FormatAddressMixin` (`format.address.mixin`: `_extract_fields_from_address`, `_get_view_cache_key`; `_view_get_address`/`_get_view` todo); `ResPartnerCategory` (`res.partner.category`: all fields + `_get_default_color`, `_compute_display_name`, `_search_display_name`); the **defining** `ModelDef` of `ResPartner` (`_name = 'res.partner'`, `_inherit = [format.address.mixin, format.vat.label.mixin, avatar.mixin, properties.base.definition.mixin]`, `_order`, sql constraint `_check_name`, all field definitions, registration of every part-1 method).
- `res_partner/address.rs`: `_address_fields`, `_formatting_address_fields`, `_get_address_values`, `_update_address`, `_get_default_address_format`, `_get_address_format`, `_prepare_display_address`, `_display_address`, `_display_address_depends`, `get_import_templates`, `_check_import_consistency`; pure helpers `interpolate_address_format` / `format_display_address` / `join_address_lines` and the `country_name` property helper.
- `res_partner/compute.rs`: `_compute_application_statistics`(+`_compute_application_statistics_hook`), `_get_street_split`, `_compute_avatar_1920/1024/512/256/128`, `_compute_avatar`, `_avatar_get_placeholder_path`, `_get_complete_name`, `_compute_complete_name`, `_compute_lang`, `_compute_active_lang_count`, `_compute_user_id`, `_compute_main_user_id`, `_compute_partner_share`, `_compute_same_vat_partner_id`, `_compute_vat_label`, `_compute_type_address_label`, `_compute_address`, `_compute_get_ids`, `_compute_commercial_partner`, `_check_partner_company`, `onchange_parent_id`, `_onchange_country_id`, `_onchange_state`, `_onchange_company_id`, `_compute_email_formatted`, `_check_barcode_unicity`, `_check_users_email`, `_compute_has_vat`, `_compute_is_company`, `_compute_is_public`, `_compute_display_name`, `_lang_get`.
- `res_partner/sync.rs`: `_convert_fields_to_values`, `_commercial_fields`, `_synced_commercial_fields`, `_get_commercial_values`, `_get_synced_commercial_values`, `_apply_synced_identifiers`, `_write_commercial_sync`, `_company_dependent_commercial_fields`, `_commercial_sync_from_company`, `_company_dependent_commercial_sync`, `_commercial_sync_to_descendants`, `_fields_sync`, `_children_sync`, `_handle_first_contact_creation`.
- `res_partner/crud.rs`: `_default_category`, `_default_tz`, `default_get`, `_clean_website`, `write`, `create`, `_unlink_except_user`, `_load_records_create`, `_create_parent_from_name`, `_create_contact_parent_company`, `open_commercial_entity`, `name_create`, `find_or_create`, `address_get`, `view_header_get`.
- `res_partner/tests.rs`: 15 tests — `_tzs` ordering, `%(..)s` interpolation and display address (expectations from `test_display_address_missing_key` / `test_display_name`), `_extract_fields_from_address`, `_clean_website` (werkzeug semantics; no DB test exists in the Python tree), `_compute_email_formatted` (from `test_email_formatted`), VAT-prefix helpers, `_get_complete_name` on a no-DB registry fixture, `_address_fields`.

## Not ported (todo!() in code)
- `_view_get_address` — needs the lxml view-architecture DOM and `ir.ui.view._get_view` / `postprocess_and_fields` (`res_partner.py:167`, unit base-ir-ui-view)
- `_get_view` — needs the arch/view result shapes of `ir.ui.view._get_view` (`res_partner.py:225`, unit base-ir-ui-view)
- `_compute_tz_offset` — needs zoneinfo / `chrono-tz` (`res_partner.py:512`); `chrono-tz = { workspace = true }` must be added to the base crate's Cargo.toml, then the body parses `partner.tz` into `chrono_tz::Tz` and formats `%z`
- `_compute_sql_has_vat` — the `compute_sql` machinery of Field does not exist in the ported field layer yet (`res_partner.py:965`)
- `_check_parent_id` — calls `BaseModel._has_cycle`, which the committed ORM does not have yet (`orm/models.py:5127`, unit orm-search); the `ValidationError("You cannot create recursive Partner hierarchies.")` raise is written after the todo

## Dropped (no Rust equivalent needed)
- `_explanation`, `_rec_names_search`, `_allow_sudo_commands`, `_check_company_domain = models.check_company_domain_parent_of`, `_complete_name_displayed_types` (kept as a local const) — class attributes `ModelMeta` does not carry (`_rec_names_search` matters for `name_search`; noted for the integrator)
- `default_export_compatible` (`name`), `change_default` (`zip`), `aggregator=False` (`ResPartnerCategory.color`) — field parameters with no `FieldDef` builder
- `@api.depends(lambda self: self._display_address_depends())` of `_compute_address` — dynamic depends; only `.depends_context("lang")` is kept
- `@property country_name` — ported as the module helper `address::country_name` (properties are not registry methods)
- module-level `_tz_get(self)` — exported as the free function `_tz_get()` of `res_partner.rs` (the `tz` field uses the static `_TZS`; other addons imported the Python function directly)

## Deviations from the Python behaviour
- `_check_import_consistency` returns the cleaned `vals_list` instead of mutating the dicts in place (the calling convention cannot mutate the caller's values); `create` uses the returned list.
- `_get_view_cache_key` appends the company **ids** instead of the company recordset (`Records` cannot travel in a `Value`); the key stays unique per company.
- `_search_display_name` of `res.partner.category` returns an internal error for `not…like` operators where Python returns `NotImplemented` (the ORM surfaces it the same way, as a server error).
- `('id', 'child_of', tuple(self._search(domain)))` is computed with `search()` (same ids; the records are also fetched, which `_search` alone would not do), because the registered `_search` returns SQL, not ids.
- `random.randint(1, 11)` uses a local xorshift PRNG seeded from the clock (no `rand` crate in the unit deps); a UI color only.
- `bank.holder_name` sync goes through `bank.write` dispatch (Python assigns the field; the ORM's `Field.__set__` takes the same write path).

## Dependencies added
- none (a future `chrono-tz = { workspace = true }` in the base crate is requested above; `indexmap`, `once_cell`, `rand` were deliberately avoided by using `Object`/`LazyLock`/a local PRNG)

## For the integrator
- In-place dict mutation across dynamic calls: `write`/`create` call `_clean_additional_identifiers` (`res_partner.py:1892`, unit base-res-partner-2) which mutates `vals` **in place** in Python; through the dynamic call those mutations are not observed. Pick a convention (e.g. return the cleaned dict, as this unit's `_check_import_consistency` does) and align both units.
- `_lang_get` is registered as a **res.partner method** (`SelectionSpec::Method("_lang_get")` resolves by name); addons that imported the Python module-level function should call `res.lang.get_installed` or define their own helper.
- The `vat`/`country_id` fields reference `inverse='_inverse_vat'`, `available_additional_identifiers_metadata` references its compute, and `_compute_display_name` calls `_get_preferred_legal_entity_identifier_vals` — all defined at `res_partner.py:1400+` (unit base-res-partner-2); the references are wired by name and resolve once that unit registers its methods.
- The submodules carry explicit `#[path]` attributes (`res_partner/address.rs`, …): the unit crate includes `res_partner.rs` through a `#[path]` on `mod res_partner`, which makes implicit submodule resolution look next to the *including* file. With the explicit paths the real crate (`src/models.rs` doing a plain `pub mod res_partner;`) resolves the same files.
- The fixture tests write many2one values straight into the env cache because `update_cache`'s relational branch still needs `Registry::field_inverses` (unit orm-registry) and a cache miss on a new record falls through to `default_get` (unit orm-defaults); no model change needed, just be aware when extending the tests.


## Integration pass (base-integration)
Integration pass: `_check_parent_id` calls the ported `BaseModel._has_cycle` (odoo_orm::models_misc::has_cycle); the compute_sql hook todo keeps its precise reason.
