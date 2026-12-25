# account-mdl-account_document_import_mixin
- Crate: account (`crates/addons/account`)
- Source: `account/models/account_document_import_mixin.py`,
  `account/models/account_full_reconcile.py`, `account/models/account_incoterms.py`
  (the unit plan maps the three files to the one Rust entry)
- Status: complete

## Ported
- `models/account_document_import_mixin.rs`: entry file — the three submodules
  (one per Python file, `ir_misc`-style split) and the aggregated `defs()`.
- `models/account_document_import_mixin/account_document_import_mixin.rs`: the
  module-level helpers `_can_commit`, `rollbackable_transaction`,
  `split_etree_on_tag`, `extract_pdf_embedded_files`; the `file_data` support
  types (`FileData`, `DecoderInfo`/`DecoderInfoState`, `DecoderFn`, wire
  encode/decode `file_data_to_value`/`file_data_from_value`); the abstract
  model `account.document.import.mixin` with all 20 methods
  (`_create_records_from_attachments`,
  `_create_records_from_attachments_default_create_values`,
  `_group_files_data_by_origin_attachment`,
  `_group_files_data_into_groups_of_mixed_types`,
  `_assign_attachment_to_group_of_different_type`,
  `_assign_attachment_to_group_with_same_origin_attachment`,
  `_get_similarity_score`, `_extend_with_attachments`, `_get_edi_decoder`,
  `_attachment_fields_to_clear`, `_fix_attachments_on_record_from_files_data`,
  `_should_attach_to_record`, `_to_files_data`, `_from_files_data`,
  `_get_import_file_type`, `_get_selected_import_file_data`, `_get_xml_tree`,
  `_unwrap_attachments`, `_unwrap_attachment`,
  `_split_xml_into_new_attachments`). 20 tests next to the code.
- `models/account_document_import_mixin/account_full_reconcile.rs`:
  `account.full.reconcile` (two one2many fields, `create` override with the
  popped o2m command lists + raw `UPDATE ... FROM (VALUES ...)` bulk writes
  via a local psycopg2-`execute_values` emulation, `unlink` override) + 2 tests.
- `models/account_document_import_mixin/account_incoterms.rs`:
  `account.incoterms` (name/code/active fields, `_compute_display_name`) + 2 tests.

## Not ported (todo!() in code)
- None — every symbol of the three Python files has a real implementation.

## Dropped (no Rust equivalent needed)
- The second `except (NotImplementedError, StructError, PdfReadError)` of
  `extract_pdf_embedded_files` (account_document_import_mixin.py:121): the
  port's `PdfReader::get_attachments` cannot fail — the `decrypt('')` of
  `OdooPdfFileReader.get_attachments` already runs in `PdfReader::new` and a
  missing file tree yields `[]` (documented in the code).
- The dict openness of `file_data` beyond what the mixin knows is preserved
  (`FileData::extra`), not dropped — listed here because Python has no
  explicit schema.

## Deviations from the Python behaviour
- `file_data` dicts are the typed struct `FileData` (`Value` cannot carry a
  recordset, a function or a tree). Every overridable method is registered and
  called through `recs.call`, so file_data travels as a wire `Value`
  (`file_data_to_value`/`file_data_from_value`): recordsets as ids, the XML
  tree as its serialized form, and `decoder_info` **without the decoder
  function** (functions cannot travel; a callee recomputes it through
  `_get_edi_decoder`, which both `_extend_with_attachments` and
  `_get_selected_import_file_data` do). The distinction "key absent" vs
  "`decoder_info` is None" is kept (`DecoderInfoState`).
- `FileData::xml_tree` is the serialized XML, not a live tree: an sxd tree is
  not `Send` and cannot cross the `await` points of the calling convention.
- `_create_records_from_attachments(grouping_method=...)`: a bound method
  cannot travel through a dynamic call, so the port takes the *name* of the
  grouping method (default `"_group_files_data_by_origin_attachment"`,
  `account.move` passes `"_group_files_data_into_groups_of_mixed_types"`) and
  dispatches it.
- The registered `_assign_attachment_to_group_of_different_type` /
  `_assign_attachment_to_group_with_same_origin_attachment` return the updated
  groups; the Python mutates `groups` in place and returns `None` (an in-place
  mutation cannot cross a dynamic call). The internal typed signatures take
  `&mut Vec<Vec<FileData>>` as in Python.
- `_extend_with_attachments` calls its own `_get_selected_import_file_data`
  implementation directly instead of dispatching (the Python returns the
  selected dict by reference and fills `decoder_info` in place, which cannot
  happen across a call boundary). The dispatch of `_get_edi_decoder` — the
  documented override point — is preserved.
- `_can_commit()` reads `modules.module.current_test` (unit modules-loading,
  not ported). As in `odoo::netsvc` (`LogRecord::test`), the port reads
  `False` there (commits allowed); a `todo!()` would panic on every import.
  The gap is noted in the code with a `TODO(port)` comment.
- `split_etree_on_tag`: the kept node is re-appended at the end of
  `parent_node` exactly like the Python, but the removed non-kept nodes are
  detached from their own parent; when the matching nodes do not all share
  the first node's parent, the Python raises a lxml `ValueError` where the
  port succeeds (unreachable in practice: EDI documents keep the tagged nodes
  under one parent).
- `account.full.reconcile.create`: psycopg2 `execute_values(sql.SQL(...),
  rows, page_size=1000)` is emulated by a local helper that renders each row
  with `odoo::sql_db::mogrify` and executes the template in chunks of 1000.
- `account.incoterms` also carries `_rec_names_search = ('name', 'code')`:
  `ModelMeta` has no slot for it yet (same as `res.country`,
  unit base-res-company); noted in the code and to the integrator.
- `self.env._(...)` translations are the English source text (porting-guide
  convention); `Markup("%s<br/>...") % (...)` is rendered with
  `odoo_tools::misc::html_escape` on every interpolated part, which is what
  `Markup.__mod__` does.

## Dependencies added
- None. The unit crate has no `log` dependency, so `_logger` is
  `odoo::logging::Logger::new(...)` (same as `res_partner_2`,
  unit base-res-partner-2). `XmlTree`/`guess_mimetype`/`groupby`/
  `html_escape`/`PdfReader` come from `odoo-tools`, already a dependency.

## For the integrator
- No aggregator change needed: `models.rs` already declares
  `pub mod account_document_import_mixin;` and calls `defs()`; the entry file
  keeps that name and shape.
- `models/account_document_import_mixin.rs` now declares three `#[path]`
  submodules under `models/account_document_import_mixin/` — no other unit
  may add files to that directory.
- The wire format of `file_data` (`FileData`, `file_data_to_value`,
  `file_data_from_value`, `files_data_to_value`, `files_data_from_value`) is
  the contract for the other account units that call these methods
  dynamically (`account.move._extend_with_attachments` /
  `_message_post_after_hook` in the account-move units, `account.journal`
  `_create_records_from_attachments`): they receive/return the wire `Value`
  and can decode it with these functions.
- `_can_commit` must be rewired when `modules.module.current_test` lands
  (unit modules-loading).
- When another addon overrides `_get_edi_decoder` (l10n EDI modules), its
  registered method must return the decoder dict (`priority` + a decoder the
  dispatch can use); on the wire only `priority` travels, and
  `extend_with_attachments` expects `DecoderInfo.decoder` to be present —
  a decoder that crosses unit boundaries needs a `DecoderFn` provided on the
  decoding side.
- `account.full.reconcile` create/unlink call
  `account.partial.reconcile._update_matching_number` dynamically (unit
  account-mdl-account_partial_reconcile) — works once that unit registers
  the method.
- Verification: `u.cmd account-mdl-account_document_import_mixin check`
  (zero errors, zero warnings) and `u.cmd
  account-mdl-account_document_import_mixin test` (23 passed, 0 failed).
## Integration pass (account-integration, 2026-12-23)
- The aggregator keeps the three `#[path]` submodules. `_can_commit` still needs
  `modules.module.current_test` (the odoo-modules port has no `current_test` yet).
