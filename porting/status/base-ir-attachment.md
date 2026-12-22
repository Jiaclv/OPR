# base-ir-attachment
- Crate: odoo_addon_base
- Source: odoo/addons/base/models/ir_attachment.py (all classes: `IrAttachment`,
  `LocalBinaryFile`, module helpers `condition_values` / `allow_sudo_search`)
- Status: complete (all symbols ported; the one gap is the `todo!()` of
  `_to_http_stream`, which returns an `odoo.http.Stream`)

## Ported
- `src/models/ir_attachment.rs` (entry): the module constants (`SECURITY_FIELDS`,
  `MAX_COMODELS_FOR_DOMAIN`, `MAX_SEARCH_LIMIT`, `CREATE_FROM_STREAM_FLAG`,
  `DIRECTORY_MODE`, `GC_FILE_SUFFIX`, `GC_GRACE_PERIOD[_MAX]`,
  `DEFAULT_BUFFER_SIZE`, `ALLOW_SUDO_SEARCH_FIELDS`), `condition_values`,
  `allow_sudo_search` (over `ALLOW_SUDO_SEARCH_FIELDS`, the stand-in for the
  `allow_sudo_search=True` field attributes), `condition_triple` (the legacy-leaf
  reader for the crate-private `DomainCondition` fields), `_full_path`'s pure
  part `full_path_for`, the `_logger`, a scratch-dir helper for the tests, the
  `IrAttachment` `ModelDef` (meta `_order = 'id desc'`, all 21 fields incl. the
  `res_access_read/write` compute+search lambdas as dedicated methods, and the
  NO_ACCESS groups), `defs()`, and the `sha1`/`uuid4` stand-ins (`Sha1` streaming
  struct, `sha1_hex`, `uuid4`, `uuid4_hex16` — see Dependencies).
- `src/models/ir_attachment/storage.rs`: `_storage` (ICP `ir_attachment.location`),
  `_filestore` (`config().filestore(cr.dbname)`), `_get_storage_domain`,
  `force_storage` (admin check + the AND domain of the Python), `_migrate`,
  `_full_path`, `_file_fname` (sha[:2] + '/' + sha), `_file_read` (`LocalBinaryFile`
  or `EMPTY_BINARY` on OSError), `_file_write` (checklist mark, sha-1-collision
  check through `_same_content`, upload dir + uuid-named temp file, hard-link
  fast path with copy fallback, chmod 0o444 best-effort, rename-commit with
  mkdir-on-missing-parent, temp cleanup on error, the `_file_write writing`
  OSError note), `_file_delete`, `_mark_for_gc`, `_gc_file_store` (@api.autovacuum,
  the verbatim `GREATEST(NULLIF(current_setting(...)))` SQL and the
  `max(GC_GRACE_PERIOD, min((grace_db or 0) * 2, GC_GRACE_PERIOD_MAX))` clamp),
  `_gc_file_store_unsafe` (upload-dir cleanup, the checklist walk with the
  reverse-sorted filenames and the interrupted-GC `. __gc` move-back, the
  `split_every(IN_MAX)` chunks with `cr.commit()` between chunks, the
  `SELECT store_fname ... FOR UPDATE` referenced set, and the 5-step
  move/mtime-check/move/unlink dance with its exact log messages), and
  `LocalBinaryFile` (stat + `S_ISREG` check, lazy `content()`, path-guessed
  `mimetype`, `size`/`checksum`/`filename` from the record, `repr`).
- `src/models/ir_attachment/contents.rs`: `_compute_raw` (chain `_file_read` or
  `BinaryBytes(db_datas, filename=name)`), `_get_pdf_raw`, `_inverse_raw` (the
  per-record related-values write through the BASE write of the sudo record —
  `super(IrAttachment, attach.sudo()).write(vals)` —, `lock_for_update`, the
  old-fname vs raw-map file delete/write), `_get_datas_related_values`
  (checksum, index_content, file_size, store_fname/db_datas by storage),
  `_compute_checksum`, `_same_content`, `_compute_mimetype` (explicit mimetype,
  `mimetypes.guess_type(name)`, url with the query stripped, raw-content guess,
  lowercase-or-octet-stream), `_postprocess_contents` (image_autoresize_* ICPs,
  the `str2bool(max_resolution, True)` gate, the empty/SVG/WEBP skip, the
  `w > nw or h > nh` resize, jpeg quality 80), `_check_contents` (db_datas pop,
  `raw` through the Binary field `convert_to_cache`, name from
  `raw.filename or res_field`, mimetype, the xml-like/`attachments_mime_plainxml`/
  `ir.ui.view` write-access force-to-text, `image_no_postprocess`), `_index`
  (the `[\x20-\x7E]{4,}` words of the text chunks, `readline(8192)` chunking),
  `get_serving_groups`.
- `src/models/ir_attachment/access.rs`: `_check_serving_attachments` (admin
  bypass, `get_serving_groups` × `has_group`), `_check_circular_attachment`
  (@api.constrains res_model/res_id), `check` (deprecated; DeprecationWarning as
  a log line, internal-user gate, `check_access`, the values model/id pair),
  `_make_access_error_message` (the records/user message, raising like the base
  contract; falls through to `super()` for FALSE domains), `_compute_res_access`
  + the `_compute_res_access_read/write` lambda wrappers (the fetch of
  SECURITY_FIELDS, the non-system creator/field-access gates, the model_ids
  grouping, `_inaccessible_comodel_records`, the ir.attachment dependency
  fixpoint loop of `forbidden`, `invalidate_recordset`, per-record assignment),
  `_search_res_access` + the `_search_res_access_read/write` wrappers (the
  search_domain optimize/allow_sudo filtering, the res_id-False creator/system
  domains, the per-comodel codomain with `_access_domain(...).optimize_full`,
  `id in comodel_res_ids`, `res_id in query` from `query.where_clause`, the
  `check_res_fields` binary/relational-to-ir.attachment accessible-field list,
  and the MAX_SEARCH_LIMIT fallback search with `('id', 'any!', _as_query)`),
  `_inaccessible_comodel_records` (su bypass, truthy-id OrderedSet, removed
  models, the res.users self-write bypass, `_filtered_access` with the
  MissingError→exists retry), and the `_search` override (the res_field=False
  default condition, `optimize_full`, the su/bypass/false fast path, the
  `_generating_sql_for_fields` ValueError, the small-comodel-models shortcut,
  the `to_sql` closure, the allow_sudo base_domain, the
  `_access_domain('read').optimize().map_conditions(to_sql)`, and the three
  paths: order-not-sudo-able (batched, sorted, sliced), unlimited, and the
  IN_MAX-batched loop with `'res_model nulls first, id'`).
- `src/models/ir_attachment/crud.rs`: `_compute_res_name`, `_default_company_id`
  (the field-default lambda), `write` (check_access, the res_model/res_id
  inaccessible check, the computed-field pops, `_check_contents`, the super
  write with the rewritten vals, the `raw` invalidation, `_check_serving_attachments`),
  `copy_data` (the raw/db_datas default check + `vals['raw'] = attachment.raw`),
  `unlink` (OrderedSet of store_fnames, super unlink first, `_file_delete` after),
  `create` (@api.model_create_multi: the CREATE_FROM_STREAM sentinel check, the
  file_size/checksum/store_fname resets, `_check_contents` + raw pop +
  `_get_datas_related_values` + raw_map, the grouped model/id access check, the
  super create, `_file_write` of the raw_map, `_check_serving_attachments`),
  `_post_add_create`, `generate_access_token`, `_get_raw_access_token`
  (`limited_field_access_token` with the `database.secret` ICP as the hmac
  secret), `create_unique` (checksum/mimetype reuse, `res_field nulls first, id`
  order, `_filtered_access('write')[:1]`), `_generate_access_token`,
  `action_get`, `_get_serve_attachment`, `regenerate_assets_bundles` (search +
  unlink + `transaction.invalidate_ormcache('assets')`), `_upload_file` (the
  `UploadStream` trait + `File`/`Cursor`/`NamedUploadFile` impls, the db-storage
  branch, the permission-first check, the temp `.part` file in
  `<filestore>/upload`, the chunked sha1/file_size, `guess_file_mimetype`, the
  create → `_mark_for_gc` → link/commit order, `index_content` assignment), 
  `_is_remote_source`, `_can_return_content` (consteq token, public, portal,
  super), `_migrate_remote_to_local`.
- Tests (22, all database-free): the SHA-1 vectors (empty/abc/blob1/blob2 and
  the 56/120/1000-byte padding edges, all from `hashlib.sha1`), the streaming
  `Sha1` chunk sizes, the uuid4 shape, `condition_values` (registry fixture,
  in-condition values), `allow_sudo_search`, the module constants, `_full_path`
  sanitizing, `_file_fname`, the gc checklist walk (stale vs fresh check file),
  `_file_write` same-content/collision/read-only, `same_content` (multi-chunk),
  `LocalBinaryFile` (lazy content, repr, missing/dir errors), the checksum
  vectors, `_compute_mimetype` (test_07/test_08 expectations without the
  database), `_index` (words, short-word filtering, line endings, the
  readline-chunk split the Python documents), `readlines`, `add_model_id`,
  `in_value_is_true_only`, the remote-url prefixes, the stream read
  helpers/impls, the fixture registry.

## Not ported (todo!() in code)
- `_to_http_stream` — returns an `odoo.http.Stream` (ir_attachment.py:1187),
  which the model units cannot reference (odoo-http sits above the addons;
  same shape problem as the `ir.binary._get_stream_from` todos of web-ctl-binary).
  The field reads (`mimetype`/`name`/`checksum`/`public`/`store_fname`/`url`)
  are ported up to the three `Stream(type='path'|'url'|'data')` constructions.
  `web-ctl-binary` already carries the matching `todo!` at its call site.

## Dropped (no Rust equivalent needed)
- `_valid_field_parameter` override (`or name == 'allow_sudo_search'`,
  ir_attachment.py:102-103) — the port has no custom field parameters: the
  registry folds the per-type parameters in `FieldDef::valid_field_parameter`,
  and the `allow_sudo_search` flag lives in `ALLOW_SUDO_SEARCH_FIELDS`.
- The `allow_sudo_search=True` / `change_default=True` field parameters
  (ir_attachment.py:612-649) — no slot in `FieldDef`/`FieldArgs`; the first is
  carried by `ALLOW_SUDO_SEARCH_FIELDS`, the second has no reader in the port.
- `_access_domain_heavy = True` (ir_attachment.py:100) and
  `_res_idx = models.Index("(res_model, res_id)")` (ir_attachment.py:652) —
  `ModelMeta` carries no index list and no "heavy access domain" flag yet
  (For the integrator).
- `IrAttachment._inverse_raw.__override__ = False` (ir_attachment.py:1250) —
  the Python super()-whitelist hack; the port's `cx.call_super` needs no
  whitelist.
- The `except TypeError` retry of `_get_datas_related_values`
  (ir_attachment.py:455-456) — it exists for Python `_index` overrides without
  the `checksum` kwarg; the port always passes the checksum.
- `warnings.warn(..., DeprecationWarning)` of `check` (ir_attachment.py:678) —
  emitted as a `warning` log line.

## Deviations from the Python behaviour
- `_search`/`force_storage`/`create_unique`/`_get_serve_attachment` call
  `search` through the method chain as the Python does, but the committed ORM's
  typed `search`/`search_fetch` wrappers call the *base* `_search`, so model
  `_search` overrides are only reachable through `recs.call("_search", ...)`
  (whose contract returns the SQL string, not a Query). The override is fully
  ported; until the ORM dispatches typed wrappers through the chain, a plain
  `search()` on ir.attachment does not apply its access filtering.
- The registered `_search` returns the SQL of its select (`query.select(&[]).
  sql_tuple().0`), like the BaseModel `_search` of `models_search.rs` — a
  `Query` cannot travel in `Ret`. The full Query is computed internally
  (`search_impl`).
- `hashlib.sha1` is a local FIPS 180-1 implementation (`Sha1`), and
  `uuid.uuid4()` draws its entropy from fresh `std::collections::hash_map::
  RandomState` keys: the `sha1`/`uuid` crates are in the workspace
  dependencies but not in this unit's scratch-crate manifest, which the task
  forbids editing. Both are drop-in replaceable (see For the integrator) and
  covered by test vectors / shape checks.
- `_file_write`/`_file_read` exchange binary *values* through the calling
  convention instead of `io.IOBase` objects: the storage-engine hook remains
  overridable through the chain, but an override receives bytes/a path-backed
  `FileSource`, not a stream. `_upload_file`'s registered form takes the file
  as a binary value; the streaming shape is `upload_file_impl(recs, &mut dyn
  UploadStream, vals)` for the controllers.
- `_inverse_raw`/`create` hold the raw content as read bytes (the port's
  `raw` field value), so the hard-link fast path only triggers for
  path-backed sources (the `_upload_file` streams); filestore-backed
  attachments re-read their file like Python's `raw` read does.
- `files_to_gc` materializes its list before the chunked collection loop;
  Python consumes the generator lazily between commits (fresh data per chunk).
  The interrupted-GC recovery runs at scan time.
- The `chmod 0o444` of `_file_write` ignores every failure (Python suppresses
  `PermissionError` only); the observable behaviour is the same.
- `_make_access_error_message` raises the built `AccessError` (the registered
  form cannot return an exception object), matching the base implementation's
  contract in `models_access.rs`.
- `_search_res_access` returns an internal "unsupported domain operator" error
  where Python returns `NotImplemented`.
- `allow_sudo_search` treats a field missing from the model as not
  sudo-searchable; the Python `_fields[field_name]` subscript would raise
  `KeyError` (only reachable with malformed domains).
- `to_sql`'s `cond._field(self)._description_searchable` check is approximated
  by "the root field exists on the model" (`FieldDef` carries no
  `_description_searchable`); the res_access_* conditions never hit that path.
- `CREATE_FROM_STREAM_FLAG = object()` is a private marker string in the
  context; RPC could forge it (Python's `object()` cannot), nothing outside
  this module sets it.
- `check()`'s DeprecationWarning is a log line; `w, h = img.image.size` of
  `_postprocess_contents` decodes the image once more (`ImageProcess` has no
  public size accessor).
- The eager `Value` boundary: `_file_read` returns the file content read
  (Python returns a lazily-opened `LocalBinaryFile`); `LocalBinaryFile` itself
  keeps the lazy `content()`/`open()` shape.

## Dependencies added
- None by this unit (the task forbids editing `crates/addons/base/Cargo.toml`).
  The code uses only the manifest's crates (`odoo`, `odoo-tools`, `odoo-orm`,
  `serde_json`, `chrono`, `regex`, `unicode-normalization`) plus `std`; the
  `sha1`/`uuid`/`tempfile` crates are worked around locally (see Deviations).

## For the integrator
- Replace the local stand-ins with the workspace crates and drop them from
  `ir_attachment.rs`: `sha1_hex`/`Sha1` → `use sha1::{Sha1, Digest}`
  (`Sha1::digest(data)` / a `CoreWrapper` for the streaming `update`), and
  `uuid4`/`uuid4_hex16` → `uuid::Uuid::new_v4().to_string()` /
  `.simple().to_string()[..16]`. Both are in `[workspace.dependencies]`; add
  them to `crates/addons/base/Cargo.toml` (below the marker) and the call
  sites are `super::sha1_hex` / `super::uuid4` in `storage.rs`/`crud.rs` and
  `contents.rs`.
- `_to_http_stream` (crud.rs:822): the `Stream` construction needs the
  model-method-returning-Stream hook already requested by web-ctl-binary
  (`ir.binary._get_stream_from`, `ir.attachment._to_http_stream`); the field
  reads and the `store_fname` path resolution are already in place.
- `ModelDef`/`ModelMeta` need a slot for the class-level `models.Index`
  declarations — port `_res_idx = models.Index("(res_model, res_id)")`
  (ir_attachment.py:652) and the `_access_domain_heavy` flag once the registry
  carries them.
- The `_search` override is registered and complete, but `search()` reaches
  only the base `_search` while the typed wrappers bypass the chain — the ORM
  (orm-search unit / integrator) must dispatch the typed wrappers through the
  method chains for the attachment access filtering to apply to plain
  searches. Until then, `force_storage`/`create_unique`/`_get_serve_attachment`
  behave like superuser/base searches (the first two already are admin/sudo
  in Python).
- Runtime dependencies on sibling base models, all through `recs.model(...)`
  dynamic calls: `ir.config_parameter` (`get_str`/`get_int`), `ir.ui.view`
  (`has_access`), `ir.actions.act_window` (`_for_xml_id`),
  `res.users` (`has_group`, `_is_system`, `_is_portal`, `_is_internal`),
  `ir.access` (through the base `_access_domain`/`_make_access_error_message`
  chain, unit base-access), plus `env.registry` lookups for arbitrary comodels.
- The `binary` field machinery of the committed ORM (`fields_binary::create`)
  calls `ir.attachment.create` with a `raw` cache value — exercised by the
  ported `create` path; `fields_binary::write` is still a `todo!` there
  (unit orm-fields-2).


## Integration pass (base-integration)
Integration pass: the sha1/uuid stand-ins are replaced by the crates (the lead had already fixed `_search` to return the Query token).
