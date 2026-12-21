# base-res-partner-2
- Crate: base (`crates/addons/base`)
- Source: `addons/base/models/res_partner.py` L1400-2492 (`ResPartner` part 2 — the methods whose `def` is in the range — and `ResPartnerIndustry`), `addons/base/models/res_partner_bank.py` (full file)
- Status: partial

## Ported
- `models/res_partner_2.rs` (entry): `defs()` = `ResPartner2` (pure `_inherit` extension of `res.partner`), `ResPartnerIndustry`, `ResPartnerBank`. Submodules pinned with explicit `#[path = "res_partner_2/…"]` (a `#[path]`-loaded file resolves child modules next to itself, and part 1 owns `models/res_partner.rs`).
- `models/res_partner_2/res_partner.rs`: module constants of `res_partner.py` shared by the two units (`EU_EXTRA_VAT_CODES_INV`, `EU_VAT_UNPREFIXED`, `PK_VAT`, `_ref_vat`, `eu_vat.MEMBER_STATES` as data), `identifier_metadata_to_value` / `base_identifier_metadata` (metadata dict ⇄ `Value` helpers), the extension with all methods whose `def` is in L1400-1935 (`_get_all_addr`, `_get_res_city_by_name`, `_check_additional_identifiers`, `_onchange_vat`, `_inverse_vat`, `_check_vat`, `_run_vat_checks`, `_check_vat_number`, `_build_vat_error_message`, `_get_country_specific_vat_variants`, `_get_vat_validation_method`, `_format_vat_number`, `_validate_identifier`, `_validate_identifier_by_scheme`, `_format_identifier`, `_pick_preferred_identifier`, `_compute_available_additional_identifiers_metadata`, `_lazy_translate_additional_identifiers_metadata`, `_get_additional_identifier`, `_set_additional_identifier`, `_get_all_identifiers`, `_get_all_identifiers_metadata`, `_get_allowed_identifier_metadata_keys`, `_get_all_identifiers_metadata_by_scheme`, `_get_all_additional_identifiers_metadata`, `_get_legal_entity_category_priority`, `_get_tax_category_priority`, `_get_identifier_label`, `_is_individual_identifier`, `_is_company_identifier`, `_is_geolocalized`, `_get_preferred_legal_entity_identifier_vals`, `_get_preferred_tax_identifier_vals`, `_deduce_additional_identifiers_from_vat`, `_clean_additional_identifiers`, `_deduce_country_code`, `_get_identifier_fields`), and `ResPartnerIndustry` (`res.partner.industry`: name, full_name, active).
- `models/res_partner_2/res_partner_vat.rs`: the class-level regex attributes as `LazyLock<Regex>` statics; `_convert_hu_local_to_eu_vat`, `_ie_check_char`, `check_vat_*` (al br ch cr de do ec gr gt hu id ie il in jp ma mx no pe ph pk ro rs me sa th tr tw ua uy uz ve vn), `format_vat_*` (al ca ch cl co eu hu is pk sm vn), `is_valid_ruc_ec`; `vat_methods()`.
- `models/res_partner_2/res_partner_bank.rs`: `sanitize_account_number`; `ResPartnerBank` — all 23 fields, the `_unique_number` SQL constraint (`models.Constraint`), `_rec_name`/`_order`/`_description`, `_check_company_domain = models.check_company_domain_parent_of`, and the methods `_check_clearing_number`, `_get_clearing_number`, `_compute_clearing_label_id`, `_compute_show_clearing_number`, `_compute_sanitized_account_number`, `_compute_country_id`, `open_linked_partner_id`, `_search_account_number`, `retrieve_account_type`, `_compute_account_type`, `_compute_account_holder_name`, `_compute_display_name`, `_compute_color`, `_sanitize_vals`, `create`, `write`, `_onchange_country_id`, `_onchange_state_id`, `_user_can_trust`, `_find_or_create_bank_account`.
- Tests: 56 (`#[test]` + a local `block_on` helper, no database): per-country VAT check/format expectations (ch cr hu id in ma mx no pe ph pk sa tw ua uz ve vn, ie check char, uy check digit, br CNPJ, ec RUC), identifier machinery (`_validate_identifier`, metadata tables, `_pick_preferred_identifier`, category helpers, `_get_identifier_label`, scheme map, priorities), bank sanitization (`sanitize_account_number`, `_sanitize_vals`, `_search_account_number`, `_check_company_domain`, meta/constraint shape). The `check_vat_br`/`check_vat_hu` `todo!()` paths are asserted to panic (`catch_unwind`).

## Not ported (todo!() in code)
All of them are call sites into the third-party `python-stdnum` library, which has no Rust equivalent yet (the odoo-tools crate leaves the same gaps):
- `_check_vat_number` stdnum fallback — `stdnum.util.get_cc_module(.., 'vat').is_valid` (res_partner.py:1536)
- `_get_vat_validation_method` stdnum fallback (res_partner.py:1594)
- `_format_vat_number` stdnum compact fallback (res_partner.py:1601)
- `eu_vat.validate` fallback of `_validate_identifier` (res_partner.py:1634)
- `check_vat_br` — stdnum `br.cpf.is_valid` (res_partner.py:1981); the CNPJ half is fully ported (`is_cnpj_valid`) and tested
- `check_vat_de` (res_partner.py:2024), `check_vat_do` (2031), `check_vat_ie` (2107), `check_vat_il` (2110), `check_vat_th` (2261), `check_vat_tr` (2266), `check_vat_rs` (2243), `check_vat_me` (2248) — pure stdnum delegates
- stdnum fallbacks after a ported fast path: `check_vat_gr` (2044), `check_vat_gt` (2056), `check_vat_hu` (2081), `check_vat_jp` (2130), `check_vat_ro` (2238)
- `check_vat_id` luhn branch — `stdnum.luhn.validate` (res_partner.py:2099); the length/format branches are ported
- `format_vat_al` (2401), `format_vat_ca` (2419), `format_vat_ch` (2422), `format_vat_co` (2434), `format_vat_is` (2454), `format_vat_sm` (2467) — stdnum compact/format; `format_vat_vn` stdnum branch (2472) — the personal-ID branch is ported
- Runtime (inherited, not mine to fix): `odoo_tools::business_data::split_vat` has a `todo!()` for its stdnum normalization step, so any VAT with a 2-letter prefix outside {CH, RO, RS, SM, US} panics — this affects `_run_vat_checks`, `check_vat_al`, `check_vat_uy`, `format_vat_al`, `format_vat_is`, `format_vat_hu` at run time until odoo-tools completes that step.

## Dropped (no Rust equivalent needed)
- `ResPartner._update_address.__override__ = False` (res_partner.py:2492) — Python decorator bookkeeping whitelisting a `super()` call; the port has no override-detection machinery.
- `LazyGettext` resolution — `_lazy_translate_additional_identifiers_metadata` is kept as a (identity) method: the port's metadata labels are static English strings, nothing to resolve.
- `_allow_sudo_commands = False` class attribute of `ResPartnerBank` (res_partner_bank.py:21) — no equivalent in `ModelMeta`/the ORM contract yet.
- `_explanation` class attribute (res_partner_bank.py:18) — documentation string, not part of `ModelMeta`.

## Deviations from the Python behaviour
- Recordset parameters travel through dynamic calls as ids (contract §13): `_run_vat_checks(country, …)`, `_find_or_create_bank_account(…, partner, company, …)` browse them back from the ids.
- `_clean_additional_identifiers` and `_sanitize_vals` return the cleaned/sanitized dict instead of mutating the caller's dict in place (a dynamic call cannot mutate the caller's `Object`).
- `_get_vat_validation_method` returns the *name* of the model method (a falsy `Value` when absent) where Python returns the callable; callers only test truthiness, and `_check_vat_number` performs the same lookup to call.
- `_get_allowed_identifier_metadata_keys` returns a list where Python returns a set (consumers only test membership).
- Callable metadata entries (`validation_function`, `format`) are always `None` in the `Value` form of the metadata; the helpers that call them (`_validate_identifier`, `_format_identifier`) resolve them from `odoo_tools::partner_identifiers` base tables. Metadata added by a localization override of `_get_all_additional_identifiers_metadata` is visible as data but its callables would not be seen by these two helpers.
- Python `re.match`/`re.fullmatch` anchor semantics are reproduced with explicit `^`/`$` in the Rust patterns. Notably `check_vat_ch` behaves exactly like Python: a leading `CHE` does **not** match (only an `E`-prefixed number).
- `check_vat_cr`/`check_vat_sa` return `False`/bool where Python returns a Match object or False (truthiness identical).
- `_compute_clearing_label_id` assigns the first id of the `id:recordset` group to the many2one (Python assigns the group's recordset; the m2o conversion keeps one record).
- `_pick_preferred_identifier` refuses `filter_func`/`sort_key` through a dynamic call (a `Value` cannot carry a callable); the two `_get_preferred_*` helpers call the private `pick_preferred` with the ported filter/sort functions directly, which reproduces the Python lambdas exactly.
- `check_vat_ve`'s Python regex uses conditional groups (`(?(group)…)`), unsupported by the `regex` crate; the three separator shapes are written as alternatives with identical acceptance.
- `create`/`write` of `res.partner.bank` sanitize through the registered `_sanitize_vals` (chain dispatch, so localization overrides are honored) and then call the base implementation with the sanitized values — Python's `super().create(vals)`; `MethodCtx::call_super` cannot carry modified arguments.
- Error messages built with `self.env._(...)` (`_build_vat_error_message`, the UserError of `_find_or_create_bank_account`) are rendered with `format!` on the English source text, per the porting guide.
- `res.partner.bank.country_id`'s `index='btree_not_null'` is set by assigning `IndexSpec::BTreeNotNull` to `FieldDef.index` (the `.index()` builder only accepts a bool).
- Tests run with a hand-written `block_on` poll loop (the unit crate has no tokio dependency), like the sibling units.

## Dependencies added
- none (everything used is already in the unit crate manifest: `odoo`, `odoo-tools`, `odoo-orm`, `regex`, `chrono`; logging goes through `odoo::logging::Logger`).

## For the integrator
- `models/res_partner_2.rs` pins its submodules with `#[path = "res_partner_2/…"]`; the layout works unchanged from `src/models.rs` and from the unit scratch crate.
- Unit base-res-partner (part 1) must use the *return value* of `_clean_additional_identifiers` in its `write`/`create` (the port cannot mutate the caller's vals in place) — see Deviations.
- When a python-stdnum port lands, replace the `todo!()` call sites listed above; `_check_vat_number`/`_get_vat_validation_method`/`_format_vat_number` already dispatch to the model's own `check_vat_*`/`format_vat_*` methods through the registry chain and only fall back to stdnum.
- `open_linked_partner_id` calls `res.partner._get_records_action` dynamically — provided by unit base-ir-ui-view-base (ir_ui_view.py:3324).
- `_find_or_create_bank_account` calls `res.company._cached_data` dynamically — provided by unit base-mixins (tools/website.py part of `models/website.py`).
