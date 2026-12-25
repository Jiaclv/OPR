# mail-tls-discuss
- Crate: odoo_addon_mail (`crates/addons/mail/src/tools/discuss.rs` + the
  `discuss/` submodule directory: `shared.rs`, `version.rs`, `routes.rs`,
  `fields.rs`, `store.rs`, `stores.rs` and the test files
  `fields/tests.rs`, `store/tests.rs`, `stores/tests.rs`)
- Source: addons/mail/tools/discuss.py (complete, L1-1024)
- Status: complete — every Python symbol is ported; the only `todo!()` is one
  call seam of `add_guest_to_context` (the request object cannot cross a
  dynamic call, see Not ported)

## Ported
- discuss.rs (entry): the module map of the Python file, the re-exports and
  the documentation of the `Store`-crossing convention.
- discuss/shared.rs: `ids_by_model` (discuss.py:167, the model→identifying
  fields table), the `Value`-boundary helpers (`ret_to_recs`, `ret_value`,
  `ids_of_value`, `rec_ids_value`, `recs_eq` = Python recordset `==` as
  same-model+same-id-set, `id_key` for the JSON object keys,
  `param_bool`/`param_str` for `ir.config_parameter`) and the test fixture
  (a null-cursor registry with a `discuss.channel` mock: fields id/name/
  channel_type/model/res_id, `_bus_send`/`_bus_channels`/`_store_x_fields`
  mocks, a `mail.guest` with an empty `_get_guest_from_token`).
- discuss/version.rs: `StoreVersion` (discuss.py:53-113) — `new`,
  `mark_field_as_written`, `get_formatted_version` (flush_all +
  `SELECT pg_current_snapshot(), pg_current_xact_id_if_assigned()`, the
  `xmin:xmax:xips` parse, the per-record written-field map, the deprecated
  `xip_bitmap`), `ensure_version` cached on the cursor (`cr.cache`
  `"store__version"`, the port stores the shared handle as an odoo::tokens
  object token), `SharedStoreVersion = Arc<Mutex<StoreVersion>>` and
  `version_from_cache_value`.
- discuss/routes.rs: `add_guest_to_context` (discuss.py:26-51) in two shapes
  — the [`Handler`] wrapper for the ported controllers and
  `add_guest_to_context_wrapper(req, self_)` core for the model-method usage
  (`ir.websocket._subscribe`/`_update_mail_presence`); `mail_route`
  (discuss.py:116, the port wraps the built `Route`'s handler = `@route(...)`
  over `@add_guest_to_context`); `get_twilio_credentials`, `get_sfu_url`,
  `get_sfu_key` (settings first, then the `ODOO_SFU_URL`/`ODOO_SFU_KEY` env
  vars, trailing slashes stripped), `get_derived_sfu_key` (base64 of the
  `odoo_tools::hash::hmac` of `repr(("discuss-sfu-channel-key", channel_id))`
  with the su environment's database secret).
- discuss/fields.rs: `Store.FieldList` (discuss.py:830-963) — `new`,
  `target`, `append`/`extend` with the `internal` routing to the internal
  store's field list, `attr` (the name-shortcut), `from_method` (the
  `_store_*_fields` whitelist via `Store._get_fields_method`, the field list
  crosses as a token), `one`/`many`, `is_for_current_user`,
  `is_for_internal_users` (the res.users/discuss.channel/res.groups three
  branch shape with `_is_internal`, `channel_type == "channel"` and
  `env.ref("base.group_user") in ...all_implied_ids`), `target_guest`,
  `target_user`, `_identity`; `Store.Attr` (572-605) with `_get_value` and
  `_identity`; `Store.Relation`/`One`/`Many` (607-828) — the constructor
  asserts (records+dynamic_fields, `One received`), the early field
  formatting, `_get_value` (the `thread` fallback on `(res_model, res_id)`),
  `_copy_with_records` (fake fields, dynamic fields via method name or
  callable), `_add_to_store` (Relation adds records with ignore_empty, One
  writes `_get_one_id`, Many sorts and writes the ids with the
  REPLACE/ADD/DELETE wrappers and the `+=` merge), `_get_id`,
  `_prepend_mode`, `_sort_records`, `_identity`; `Store.LazyValue`
  (523-534); `Store.Stores` (536-554, `__missing__` in `get_or_create`, the
  `add`/`delete` forwards of `__getattr__` as direct methods);
  `Store.FieldListManager` (965-1007, one field list per bus channel of the
  record, the attr/extend/from_method/one/many forwards) and
  `get_val_by_field_by_store_by_record` (1008-1024, values indexed by
  record/store/field with the predicate-false `null`).
- discuss/store.rs: `Store` (discuss.py:167-828) — `__init__` (Target
  creation, `__try_update_version_from_records`, the notification assert,
  the `_bus_send` with the store token payload, the `discuss.channel`
  internal store at subchannel ≠ "internal_users"); the `store_enqueue`
  wrapper (180-192) as the enqueue prelude of `add`, `add_global_values`,
  `add_model_values`, `delete`, `resolve_data_request` (with the
  `data_id` injection from `store.data_id`), all with `*_execute` bodies
  and `*_on` shared-parts entries; `_add_field_list` (314),
  `_format_fields` (436, the str/callable/list/dict/FieldList branches),
  `_get_fields_method` (452), `_get_records_data_list` (464, the abstract/
  standard split, `_read_format(load=False)`), `_add_abstract_fields_value`
  (478, the `suppress(MissingError)`), `_get_record_index` (486, the
  Python assert for a missing id), `_get_one_id` (494), `_add_values`
  (420, the datetime/date `to_string` conversions, the `_DELETE` assert),
  `_build_result` (381, the sorted model output, the singleton unwrap,
  skip empty records/models, auto-send disable on the internal store),
  `as_dict` (371, `__store_version__` injection), `get_client_action`
  (360, the `mail.store_insert` action with the store token),
  `resolve_data_request` (407, `values or [{}]`, the `DataResponse`
  records with `_resolve`), `delete` (344, the `_DELETE` flag, the
  `mail.thread` (model, id) index), `add_global_values` (284, the assert),
  `add_model_values` (294); `Store.Target` (556-570, `_bus_channels` with
  the `len <= 1` assert); `_deep_freeze` (502-521) as the `Frozen` enum;
  the store data (`self.data` as insertion-ordered
  model→index→record maps with Python-dict semantics).
- Tests (43, all passing, 1 ignored as PostgreSQL-only): ids_by_model,
  ret_to_recs, id_key, StoreVersion cache/format, attr get_value/identity,
  relation get_value/copy/modes/merge/thread fallback/constructor asserts,
  field list basics/internal/from_method, store empty/add/build result
  order+singletons/delete flags/resolve/data_id/global values/bus sends/
  token round trip/deep freeze/record index/datetime conversions/
  fields method/add callable/add unknown spec, lazy value, stores
  get_or_create/forward, field list manager/get vals/from method.

## Not ported (todo!() in code)
- `add_guest_to_context` → `req.env["mail.guest"]._get_timezone_from_request(req)`
  (discuss.py:42) — the Python passes the whole request object to the model
  method; a request cannot cross a dynamic `Records::call` as a `Value`, so
  the timezone-update branch (`guest && !guest.timezone && !cr.readonly`)
  keeps a `todo!` at the seam until the mail.guest port defines what
  crosses (e.g. the cookies object). Everything around it (the token read,
  `_get_guest_from_token`, `update_context(guest=...)`, the `self`
  re-binding) is ported. The `wsrequest` fallback of the Python decorator
  belongs to the bus/websocket port (see Deviations).

## Dropped (no Rust equivalent needed)
- `NO_VALUE` sentinel object (discuss.py:177) — the `AttrValue::NoValue`
  variant.
- `store_enqueue` as a decorator object (180-192) — realized as the enqueue
  prelude each decorated method starts with (the `*_execute` bodies are the
  wrapped functions); the `resolve_data_request` data_id injection is done
  at the enqueue site.
- The `Store.Attr`/`One`/`Many`/`FieldList`/`Stores`/`Target`/`LazyValue`/
  `FieldListManager` nesting — the classes keep their Python names as
  siblings of `Store` in the `discuss` module tree.
- `Markup` in `_add_values` (discuss.py:431) — the port has no Markup type;
  a pre-rendered body crosses as a plain string or a non-string value (the
  mail_thread_3 convention); the datetime/date branches are kept.
- The `*args` extra positionals of `FieldList.one`/`many` (discuss.py:882,
  889) — no in-tree call passes them; the keyword arguments are the
  `RelationParams` struct.
- `Stores.__getattr__` name whitelist (544-554) — the port gives `Stores`
  `add`/`delete` methods directly; an unknown attribute is a compile error
  in Rust.
- `FieldListManager.__getattr__` whitelist (993-1005) — the five forwarded
  methods exist directly on the manager.
- The `UserList` base of `FieldList` — the port owns `items` plus the
  `append`/`extend`/iteration surface it uses.
- `Frozen`'s Python `set` variant — a Python set never arrives as a store
  value in tree (the `deep_freeze` set branch has no `Value` shape).
- `add_guest_to_context`'s `NotImplementedError` branch (36-38) — a ported
  `Handler` is always called with a request; the "no request at all" case
  does not exist in the HTTP half.

## Deviations from the Python behaviour
- **The `Store`/`FieldList` handle shape** (implementation-chosen, as the
  lead allowed): `StoreHandle = Arc<Store>` and the field-list token
  `Arc<FieldList>` (object tokens via `odoo::tokens`, NOT
  `Arc<Mutex<...>>`). `std::sync::Mutex` has no `Deref`, so an
  `Arc<Mutex<Store>>` handle could not run the `&self` methods of the
  Python object; the mutable attributes live behind an inner
  `Mutex<StoreState>` locked in short sections, never across an `await`.
  `Store::to_value(&StoreHandle) -> Value` /
  `Store::from_value(&Value) -> Option<StoreHandle>` and
  `FieldList::to_value(&Arc<FieldList>) -> Value` /
  `FieldList::from_value(&Value) -> Option<Arc<FieldList>>` keep the lead's
  signatures modulo the `Mutex` inside `Arc`. `StoreVersion` stays
  `Arc<Mutex<StoreVersion>>` (its methods are synchronous).
- **The re-entrant recursion** (`add → _add_values → _add_to_store → add`
  and `add_field_list` into the internal store's field list) requires the
  `async_recursion` shape: `Store::add_on` and `Store::add_field_list` are
  non-`async` fns returning a concrete `Pin<Box<dyn Future + Send>>`, so
  the opaque types do not cycle and the recursive call awaits a dyn value
  whose `Send` is asserted by the type.
- **Locking**: `StoreShared` (`target`, `internal_store`, `self_weak`,
  `state`) is the shared part the field items hold (weakly); the re-entrant
  paths (`res.one(...)` inside a `_store_*_fields` method,
  `Relation::add_to_store`) work on `Arc<StoreShared>` and never take an
  outer lock — a caller MAY hold `Arc<Store>` without locking it at all
  (the public methods take `&self`).
- **`written_fields_by_record` field-name order** — Python's nested
  defaultdicts keep insertion order; the port's `StoreVersion` uses
  `BTreeMap`s (deterministic), so the field names inside a record's list
  iterate sorted. The client reads the list as a set of names.
- **The store index keys** (`_get_record_index`) support null/bool/int/str/
  sequences of them plus the NewId object (keyed by its Python string
  form); other hashable Python shapes (floats, …) error where Python would
  accept them.
- **`get_val_by_field_by_store_by_record`** keys stores by the store handle
  pointer and fields by the `Attr`/`Relation` object id (the Python dict
  keys are the objects themselves) and returns recordsets as ids (contract
  §14); a `None` field name of a relation-keyed entry is written as the
  JSON form `"null"`.
- **`add_guest_to_context`** reads the global request equivalent that the
  port hands to the handler (no `request or wsrequest` global; the
  websocket half belongs to the bus port) and puts the guest on the
  request context as its ids (`update_context(guest=ids)`, contract §14 —
  `_get_guest_from_context` must browse them on `mail.guest`).
- **`mail_route`** is a function over the port's declarative `Route` (it
  wraps `route.handler`), not a decorator factory.
- **`_deep_freeze`** maps Python `bytes`/dates to their byte/string forms
  and dicts to an order-insensitive pair list; floats freeze as bit
  patterns. Environment identity is the (registry pointer, uid, su,
  context) tuple — Python interning makes it equivalent to the object
  identity; recordset identity is (class pointer, environment identity,
  ordered ids).
- `_get_timezone_from_request` is reached through a `todo!` (see Not
  ported): the branch is otherwise fully ported (`guest.timezone` read,
  `cr.is_readonly`, `_update_timezone` shape).
- The mock `_bus_send`/`_bus_channels`/`_get_guest_from_token` of the test
  fixture stand for the bus.listener.mixin/mail.guest ports.

## Dependencies added
- none (base64, odoo-tools and odoo-http were already in the unit crate's
  Cargo.toml; no new crate).

## For the integrator
- **`Store`/`FieldList` crossing convention**: keep parameters as `Value`s
  and convert with `Store::to_value(&handle)` /
  `Store::from_value(&value) -> Option<Arc<Store>>` and
  `FieldList::to_value(&handle)` / `FieldList::from_value(&value) ->
  Option<Arc<FieldList>>` (object tokens `{"__odoo_token__": n}`).
  Replace the `todo!()` seams of the units mail-mdl-mail_message_2,
  mail-mdl-mail_followers, mail-mdl-discuss_res_partner, mail-mdl-models,
  mail-mdl-mail_thread_4 (their `_store_*` bodies and `store.add` calls)
  with: `let store = Store::from_value(&value)...; let shared =
  Store::shared_of(&store); Store::add_on(&shared, Some(&recs), fields,
  as_thread, fields_params, ignore_empty).await?;` — or run the `&self`
  methods directly on the handle (`store.add(...)` — no lock, the mutable
  state is interior). The `_store_*_fields` methods receive the field list
  token: `FieldList::from_value(&value)` then `field_list.attr(...)` /
  `.one(...)` / `.many(...)` / `.extend(...)` on the handle (no lock), or
  `FieldList::from_method(&field_list, "_store_x_fields", internal, kwargs)`
  for the method forwards.
- **`_flush` (mail-mdl-models, models.py:31-34)**: replace its `todo!` with
  `let store_version = StoreVersion::ensure_version(self.env())?;` (from
  `crate::...::tools::discuss::StoreVersion`) and
  `store_version.lock().unwrap_or_else(|e| e.into_inner())
  .mark_field_as_written(field.model_name, ids, field.name);` per dirty
  field — the port's signature takes the ids as `Id`s.
- **`add_guest_to_context`**: controllers wrap their built `Route` with
  `routes::mail_route(route)` (or `add_guest_to_context(handler)`);
  model-method registrations (`ir.websocket._subscribe`,
  `_update_mail_presence`) call `routes::add_guest_to_context_wrapper(req,
  Some(self_recs)).await?` first and continue with the returned
  (context-rebound) recordset. Fill the `todo!` at routes.rs:60 once the
  mail.guest port defines how `_get_timezone_from_request` receives the
  request data.
- **`get_derived_sfu_key`/`get_sfu_url`/`get_sfu_key`/
  `get_twilio_credentials`** are free async functions on `discuss::routes`
  — the RTC units call them directly (same crate).
- **`StoreVersion` field-name order**: `written_fields_by_record` field
  lists iterate sorted (BTreeMap) instead of Python's insertion order —
  wire format change is cosmetic (client treats the list as a set).
- Dynamic-call targets this unit relies on at runtime (all already through
  `Records::call`, nothing to rewrite): `_bus_send` /
  `_bus_channels` (bus.listener.mixin port), `mail.guest.
  _get_guest_from_token` / `_get_guest_from_context` /
  `_get_timezone_from_request` (todo above) / `_update_timezone`,
  `res.users._is_public` / `_is_internal`, `ir.config_parameter.get_bool` /
  `get_str`, `mail.guest._store_avatar_fields`-style `_store_*_fields`
  methods (the field lists cross as tokens), and the `_read_format` of the
  ORM snapshot (unit orm-read).
- The test fixture (`shared.rs::test_fixture`) is `#[cfg(test)]` only; the
  real `discuss.channel`/`mail.guest`/bus ports replace it at integration
  time, no wiring needed.
