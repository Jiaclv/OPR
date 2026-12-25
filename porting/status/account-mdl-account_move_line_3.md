# account-mdl-account_move_line_3
- Crate: odoo_addon_account (`crates/addons/account`)
- Source: addons/account/models/account_move_line.py L2919-4204 (the pure
  `_inherit = 'account.move.line'` extension block: 63 `def`s, no fields)
- Status: complete

## Ported
- account_move_line_3.rs: `AccountMoveLine3`, the pure-extension `ModelDef`
  (`ModelMeta::extending(&["account.move.line"])`) registering the 63 methods of
  the range in Python file order, plus `defs()` and the unit tests.
- account_move_line_3/helpers.rs: the dynamic-call shapes (`ids_value`,
  `ids_of_value`, `recs_of_value`, `call_value`, `call_recs`, `command_triple`,
  `m2o_id_value`, `dict_get`, `list_idx`, `record_key`), the transcribed
  `MAX_HASH_VERSION` constant, and the reconciliation-plan types
  (`PlanItem` / `PlanNode` + `plan_items_of` / `plan_node_to_value` /
  `plan_node_of`).
- account_move_line_3/reconciliation.rs: `_prepare_reconciliation_amls`,
  `_prepare_reconciliation_plan`, `_check_amls_exigibility_for_reconciliation`,
  `_optimize_reconciliation_plan`, `_reconcile_pre_hook`, `_reconcile_post_hook`,
  `_reconcile_plan`, `_reconcile_plan_with_sync`, `_get_exchange_journal`,
  `_get_exchange_account`, `_prepare_exchange_difference_move_vals`,
  `_create_exchange_difference_moves`, `reconcile`, `remove_move_reconcile`,
  `action_unreconcile_match_entries`, `_reconcile_marked`,
  `_get_matched_move_ids`.
- account_move_line_3/analytic.rs: `_validate_analytic_distribution`,
  `_create_analytic_lines`, `_prepare_analytic_lines`,
  `_prepare_analytic_distribution_line`, `_related_analytic_distribution`,
  `_update_analytic_distribution`, `_round_analytic_distribution_line`.
- account_move_line_3/installments.rs: `_get_installments_data`.
- account_move_line_3/misc.rs: `_get_integrity_hash_fields`, `_reconciled_lines`,
  `_reconciled_by_number`, `_filter_reconciled_by_number`,
  `_all_reconciled_lines`, `_get_attachment_domains`,
  `_get_attachment_by_record`, `_get_tax_exigible_domain`,
  `_get_invoiced_qty_per_product`, `_get_cogs_value`,
  `_use_inventory_valuation`, `_get_lock_date_protected_fields`,
  `get_import_templates`, `_prepare_edi_vals_to_export`.
- account_move_line_3/sections.rs: `_check_edi_line_tax_required`,
  `_get_aml_values`, `_filter_aml_lot_valuation`, `_get_aml_vals`,
  `_get_collapsed_lines`, `_get_subsection_lines`, `_get_detailed_lines`,
  `_get_child_lines`, `get_section_subtotal`, `get_section_total`,
  `_get_section_lines` (with the consecutive `groupby` of `tax_ids`).
- account_move_line_3/actions.rs: `open_reconcile_view`,
  `action_open_business_doc`, `action_automatic_entry`, `action_add_from_catalog`,
  `_consider_in_catalog`, `_get_quantity_field`, `_get_product_uom_field`,
  `_get_catalog_unit_price`, `_can_be_unlinked_from_catalog`,
  `_conditional_add_to_compute`, `_copy_data_extend_business_fields`,
  `_get_downpayment_lines`, `_get_discount_lines`.
- 11 `#[test]`/`#[tokio::test]`s on a database-free fixture
  (`Registry::init` + `Environment::detached`): registration table + `@api.model`
  flags, `_get_integrity_hash_fields` (versions 1/2-4/unknown),
  `_get_lock_date_protected_fields`, `get_import_templates`,
  `_related_analytic_distribution`, `_get_downpayment_lines`,
  `_get_tax_exigible_domain` (legacy domain shape), the ids/plan encodings and
  the catalog field names.

## Not ported (todo!() in code)
- `_reconcile_plan` — account_move_line.py:3199: the Python
  `with all_amls.move_id._check_balanced(...), all_amls.move_id._sync_dynamic_lines(...)`
  wraps the body in two context managers that cannot be entered through the
  dynamic-call boundary (`account_move.py:2969`, unit
  account-mdl-account_move_3; `account_move.py:3870`, unit
  account-mdl-account_move_4 — both are themselves stubs for the same reason).
  Everything before (plan decoding, `_optimize_reconciliation_plan`) and after
  (the `_reconcile_plan_with_sync` call) is ported; only the wrapping is lost.
- `_prepare_analytic_distribution_line` — account_move_line.py:3651: the
  `distribution_on_each_plan` dict is mutated across the calls of
  `_prepare_analytic_lines` and cannot travel through the `method!` calling
  convention; the ported logic is
  `analytic::prepare_analytic_distribution_line_impl` (used by
  `_prepare_analytic_lines`), same pattern as `_get_sync_stack` in
  account_move_4/sync_stack.rs.
- `_conditional_add_to_compute` — account_move_line.py:4180: the `condition`
  argument is a Python lambda and cannot travel through a dynamic call; the
  registered form is a stub, the ported logic is
  `actions::conditional_add_to_compute_impl` (takes the condition as a Rust
  closure). The other-unit callers of the Python file
  (account_move_line.py:1783, 1790, 1845; account_move.py:2787-2822) use their
  own `account.move` twin anyway.
- `open_reconcile_view` — account_move_line.py:4134: the final
  `clean_action(action, self.env)` is `web.controllers.utils.clean_action`
  (unit web-ctl-session). The action dict is fully built before the todo.
- `_reconcile_plan_with_sync`, the "cash basis rounding autoreconciliation"
  block — account_move_line.py:3360: guarded by
  `full_batch.get('caba_lines_to_reconcile')`, a key that is never set anywhere
  in the Python file (dead code in Python too); the port keeps the guard and a
  todo! in the unreachable body, as Python's dead branch does nothing.

## Dropped (no Rust equivalent needed)
- The dict/set iteration order of Python's `set(...)` collections
  (`fully_reconciled_aml_ids`, `all_aml_ids`, `temp_numbers`): the port keeps
  insertion order (a deterministic stand-in for the unordered Python sets; only
  browsed afterwards, so no observable order difference beyond prefetching).
- `_reconciled_by_number` skips the falsy (`False`) matching-number row when
  building the mapping: no caller of the Python dict looks the falsy key up
  (`_filter_reconciled_by_number` filters `if n`).

## Deviations from the Python behaviour
- Dynamic-call encodings (a recordset cannot travel through `call`, contract
  §14): recordsets travel as ids (`ids_value`: empty -> `False`, singleton ->
  bare id, multi -> list). The shapes introduced by this unit are:
  - `amls_values_map` / `values_list` entries: the values dicts with `'aml'`
    carrying the ids of the aml.
  - `_prepare_reconciliation_amls` returns the `(all_results, aml_ids)` tuple;
    `_prepare_reconciliation_plan` takes `plan` + the list of values dicts;
    `_optimize_reconciliation_plan` returns `(nodes-as-dicts, ids)`; the plan
    node dicts are `{'amls': ids, 'aml_ids': [...], 'nodes': [...]}`.
  - `reconciliation_plan` items: a list of scalar ids is a recordset item, a
    list of lists is a group (`_reconcile_plan`, `_optimize_reconciliation_plan`).
  - `_reconcile_pre_hook` / `_reconcile_post_hook`: the invoice recordsets
    travel as ids inside the `data` dict.
  - `_reconciled_by_number` / `_filter_reconciled_by_number`: the mapping
    travels as an object keyed by the matching numbers, values are id arrays.
  - `exchange_account_per_move` (context entry of
    `_prepare_exchange_difference_move_vals` /
    `_reconcile_plan_with_sync`): an object keyed by the move id strings
    (`record_key`). The Python context producer of
    account_partial_reconcile.py:707-727 (unit
    account-mdl-account_partial_reconcile) must build the same shape.
  - `_get_attachment_by_record`: the `id_model2attachments` mapping is keyed by
    `"<model>,<id>"` strings (`"False"` for an unset id), because the Python
    keys are `(model, id)` tuples.
  - Dict entries that hold recordsets in Python (`'line'` of
    `_prepare_edi_vals_to_export`, `'product'` / `'line_uom'` / `'product_uom'`
    of `_get_aml_vals`, `'line'` of `_get_installments_data`) travel as ids.
  - `_get_invoiced_qty_per_product` returns an object keyed by the product id
    strings (Python: a dict keyed by product recordsets).
  - `_round_analytic_distribution_line` returns the mutated dicts (Python
    mutates in place and returns `None`).
- `_optimize_reconciliation_plan` sorts by the currency ids where Python sorts
  by currency recordsets: recordset `<` is a set-based partial order that makes
  the Python sort treat different currencies as equal (stable); the port's id
  comparison orders them by id. The amls of one group are typically
  same-currency after the split, so the visible order is the Python one.
- `_get_lock_date_protected_fields` errors with an internal error
  (`hash_version={n} doesn't exist`) for an unknown `hash_version`, like
  Python's `NotImplementedError`.

## Dependencies added
- none (the unit crate already carried `chrono` for `date.min`/`date.max`/
  `context_today`; everything else is `odoo` / `odoo_orm` / `odoo_tools`).

## For the integrator
- Point the transcribed constant back to its owner:
  `helpers::MAX_HASH_VERSION` is a copy of `account_move.rs::MAX_HASH_VERSION`
  (unit account-mdl-account_move, account_move.py:49).
- Replace the two context-manager call sites once the `@contextmanager` gap is
  solved: `reconciliation::_reconcile_plan` (account_move_line.py:3199) must
  enter `account.move._check_balanced` (unit account-mdl-account_move_3) and
  `account.move._sync_dynamic_lines` (unit account-mdl-account_move_4) around
  the `_reconcile_plan_with_sync` call.
- Replace the `_prepare_analytic_distribution_line` /
  `_conditional_add_to_compute` stubs with the in-file impls
  (`analytic::prepare_analytic_distribution_line_impl`,
  `actions::conditional_add_to_compute_impl`) if a cross-unit caller needs them
  dynamically; today every in-tree caller is internal to this file or passes
  lambdas.
- `open_reconcile_view`: call `clean_action` (unit web-ctl-session) at the end
  of the built action dict.
- Unit-2 boundary: `_prepare_reconciliation_amls` and
  `reconciliation::recon_field_value` call
  `account.move.line._get_reconciliation_aml_field_value` and
  `_prepare_reconciliation_single_partial` dynamically (unit
  account-mdl-account_move_line_2). The values dicts cross that boundary with
  `'aml'` as ids (see Deviations); unit 2's port of
  `_prepare_reconciliation_single_partial` must read `'aml'` with the same
  convention and return the `results` dict with `'partial_values'`,
  `'exchange_values'`, `'debit_values'` / `'credit_values'` (None when fully
  reconciled), `'debit_aml'` / `'credit_aml'` (ids), `'to_post'`.
- The unit crate's odoo-orm shim was not regenerated; all tests pass on the
  shipped snapshot (no "Must fully optimize" failure hit — the only domain the
  unit builds, `_get_tax_exigible_domain`, is compared in legacy form and never
  run against SQL here).
## Integration pass (account-integration, 2026-12-23)
- `_reconcile_plan` wraps `_reconcile_plan_with_sync` in `check_balanced_impl` +
  `sync_dynamic_lines_impl` (account_move_line.py:3199).
- `open_reconcile_view` calls
  `odoo_addon_web::controllers::session::utils::clean_action` (the account
  crate now depends on odoo_addon_web, the port of the Python cross-addon
  import).
- `MAX_HASH_VERSION` re-exported from `account_move.rs`.
## Integration pass correction (2026-12-25)
- `open_reconcile_view`'s `clean_action` call is a `todo!()` again: the
  `u.cmd account-integration` scratch crate builds account on a snapshot of
  odoo-orm while its `odoo_addon_web` dependency builds on the real one, so
  the two `Environment` types differ and the call cannot type-check there.
  The crate carries the `odoo_addon_web` dependency and the exact call is
  written in the comment at the site; it compiles verbatim once the addon
  crates share one odoo-orm. Verified: `u.cmd account-integration check`
  0 errors / 0 warnings; `test` 884 passed / 0 failed / 4 ignored.
