# mail-mdl-mail_message
- Crate: odoo_addon_mail (`crates/addons/mail`)
- Source: `addons/mail/models/mail_message.py` lines 1-97
- Status: complete

## Ported
- `mail_message.rs`: the module preamble of `mail_message.py` —
  `IMAGE_DATAURL` (`_image_dataurl`, `LazyLock<Regex>`, `(?i)` for `re.I`),
  `MAX_COMODELS_FOR_DOMAIN`, `MAX_SEARCH_LIMIT` (`odoo_tools::constants::IN_MAX * 10`),
  `MESSAGE_SEARCH_FILTERS`, `share_domain()` (`SHARE_DOMAIN`, built per call
  because a `Domain` is not `Copy`), `LOGGER_NAME` (`_logger`), the
  `DocIdsByModel` type (the `{model: {doc_id: [message_ids]}}` argument of the
  second helper; BTreeMaps because the traversal order of the Python dicts has
  no effect on the resulting set), `exists_in_cache` (the MissingError catch is
  a match on `OdooError::MissingError`; the cache probe reads stored,
  prefetchable fields the user may read through `has_field_access`) and
  `find_allowed_doc_ids` (the document-access filter; the
  `_mail_get_operation_for_mail_message_operation` pairs are taken from the
  dynamic call as `[[legacy_domain, operation], ...]`). `defs()` is empty —
  this range defines no model class. Six tests (regex captures, SHARE_DOMAIN
  legacy form, the constants, the MissingError fallback of `exists_in_cache`
  on a null-cursor fixture, the unknown-model skip of `find_allowed_doc_ids`).

## Not ported (todo!() in code)
- None.

## Dropped (no Rust equivalent needed)
- Nothing in this range.

## Deviations from the Python behaviour
- `DocIdsByModel` uses `BTreeMap` instead of Python dicts: the traversal order
  of the Python dicts has no observable effect (the function returns a set of
  message ids).
- The module constants are `pub` items of `mail_message.rs`; unit
  mail-mdl-mail_message_2 keeps local transcriptions (a unit crate cannot see
  another unit's file) — see its status file.

## Dependencies added
- None (`regex` was already in the crate's dependency table;
  `odoo_tools::constants::IN_MAX` is used for `MAX_SEARCH_LIMIT`).

## For the integrator
- Nothing to change: the file is already wired into `models.rs`
  (`pub mod mail_message;` + `defs()`).
- The `_mail_get_operation_for_mail_message_operation` dynamic-call contract
  used by `find_allowed_doc_ids`: the method (models.py / mail_thread.py /
  discuss units) must return `[[domain, operation], ...]` with the domain in
  its legacy list form (`Domain::iter_legacy()`), so that
  `Domain::new_internal` can read it back.
