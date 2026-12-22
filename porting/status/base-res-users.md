# base-res-users
- Crate: odoo_addon_base
- Source: addons/base/models/res_users.py L1-1454 (CryptContext L43-86, check_identity L97-137, ResUsersLog L144-162, ResUsers fields + defs L165-1454)
- Status: complete (all symbols of the range ported; the todo!()s below are the
  cross-unit calls the rules require — every one is a helper the integrator
  fills in, no Python behaviour was replaced by an invention)

## Ported
- res_users.rs (entry): `defs()` (ResUsersLog, ResUsers in file order); the
  `ResUsers` ModelDef — meta (`_name`, `_description`, `_order`, `_inherits`,
  the `_login_key` SQL constraint named after its attribute like
  `TableObject.__set_name__` does), all 34 fields of L210-274 in Python order
  (related/inherited password fields, defaults via `MethodSpec` / `DefaultFn`
  closures, `role` selection, `view_group_hierarchy` json), and the
  registration of all 88 methods with their decorator metadata (model /
  create_multi / readonly / ondelete / constrains / onchange / depends /
  depends_context / ormcache).
- res_users/crypt_context.rs: the `CryptContext` wrapper (schemes, `copy`,
  `schemes`, `hash`, `identify`, `verify`, `verify_and_update`,
  `update(schemes, pbkdf2_sha512__rounds)`, `deprecated=['auto']` semantics),
  `MIN_ROUNDS`, the passlib `$pbkdf2-sha512$` format (ab64 alphabet), the
  session-token HMACs `_session_token_hash_compute` /
  `_legacy_session_token_hash_compute` with Python-exact `str(tuple)` keys
  (repr quote choice, `\\ \n \r \t` escapes), and the stand-in primitives
  (SHA-256/512 per FIPS 180-4, HMAC per RFC 2104, PBKDF2-HMAC-SHA512 per
  RFC 2898) — validated by tests against `hashlib` / `hmac` vectors computed
  with the local Python (constants derived from the FIPS definition
  independently, so a mistyped table cannot pass).
- res_users/check_identity.rs: `_jsonable`, the `check_identity` decorator as
  an `async fn` the decorated method bodies call first (returns the
  identitycheck wizard action instead of `None`), `time.time()`, and the
  `DEFAULT_LANG` mirror.
- res_users/log.rs: `ResUsersLog` (fields, `_gc_user_logs` autovacuum, SQL
  kept verbatim).
- res_users/auth.rs: `init`, `_set_password`, `_set_encrypted_password`,
  `_rpc_api_keys_only`, `_get_auth_methods`, `_check_credentials` (password
  verify + hash migration + apikey fallback), `_compute_password`,
  `_set_new_password`, `_get_session_token_fields`, `_compute_session_token`
  (ormcache sid), `_session_token_hash_compute`,
  `_legacy_session_token_hash_compute`, `change_password`, `_change_password`,
  `_log_change_password`, `_deactivate_portal_user`, `preference_save`,
  `action_change_password_wizard`, `preference_change_password`,
  `api_key_wizard`, `action_revoke_all_devices`, `_action_revoke_all_devices`,
  `_check_uid_passwd`, `_login` (assert_can_auth wrapper, AccessDenied log),
  `authenticate` (web.base.url guess), `_after_session_login`,
  `_update_last_login`, `_get_login_domain`, `_get_email_domain`,
  `_get_login_order`, `_get_invalidation_fields`, `context_get`,
  `_get_company_ids`, `action_get`, `_reset_cached_properties`,
  `_crypt_context`, `_assert_can_auth` (enter/exit pair), `_on_login_cooldown`,
  `_register_hook`, `_mfa_type`, `_mfa_url`, plus the private
  `_session_token_get_values` / `_get_session_token_query_params` bodies.
- res_users/groups.rs: `_check_company_domain`, `_default_groups`,
  `_default_share`, `_default_view_group_hierarchy`,
  `_compute_email_domain_placeholder`, `_compute_role`, `_onchange_role`,
  `_search_role`, `_compute_all_group_ids`, `_search_all_group_ids`,
  `_compute_signature`, `_compute_share`, `_recompute_user_share` (bulk SQL
  verbatim), `_compute_companies_count`, `_compute_tz_offset`,
  `_compute_accesses_count`, `_compute_res_users_settings_id`,
  `_search_res_users_settings_id`, `on_change_login`, `onchange_parent_id`,
  `_check_user_company`, `_check_action_id`, `_check_email`,
  `_check_disjoint_groups`, `_check_at_least_one_administrator`,
  `_has_field_access`, `_log_group_changes`, `has_groups` (+ spec parser),
  `has_group`, `_has_group`, `_get_group_ids`, `_action_show`,
  `action_show_groups`, `action_show_accesses`, `_is_internal`, `_is_regular`,
  `_is_portal`, `_is_public`, `_is_system`, `_is_admin`, `_is_superuser`,
  `get_company_currency_id`.
- res_users/crud.rs: `create`, `write`, `_unlink_except_master_data`,
  `_unlink_cascade_private_filters`, `name_search`, `_search_display_name`,
  `copy_data`.

## Not ported (todo!() in code)
- `check_identity` body — needs `odoo.http.request` (unit http-core) and
  `request.session` (unit http-session) (res_users.py:107-135). The
  decorated methods run it at the top of their body; the integrator fills
  `have_request` / `identity_check_last` in res_users/check_identity.rs.
- request helpers, all in res_users/check_identity.rs —
  `request_ip` (res_users.py:882), `request_remote_addr` (:910),
  `request_cookie_tz` (:892), `request_best_lang` (:831),
  `request_session_sid` (:385), `session_set_session_token` (:386),
  `request_session_debug` (:1235) — unit http-core / http-session (needs
  `odoo-http` in the base crate's dependencies; see For the integrator).
- `_assert_can_auth` / `_assert_can_auth_exit` — request-gated login
  cooldown + `registry._login_failures` (res_users.py:1382, 1412); without a
  request Python yields immediately, which the port's enter does too.
- `light_and_regular_group_ids` (res_users.py:477) and
  `group_definitions_get_id` (:1247) —
  `res.groups._get_group_definitions().get_id(...)`, a model-less object of
  unit base-access with no dynamic call form.
- `tz_offset` (res_users.py:574) — `datetime.now(ZoneInfo(tz)).strftime('%z')`
  needs chrono-tz, which is not in the base crate's dependency list.

## Dropped (no Rust equivalent needed)
- `NO_GROUP_CHANGE_LOG` sentinel as a context value — the port's context holds
  `Value`s and cannot carry a unique object; the marker struct is kept in
  check_identity.rs as documentation (see Deviations).
- `concat = chain.from_iterable` (res_users.py:90) — unused in this line range.
- `_valid_field_parameter` override (res_users.py:186) — the port carries
  field-parameter validation as `FieldDef::valid_field_parameter`, which is
  not overridable per model; the `user_writeable=True` field parameter has no
  carrier in `FieldDef` either (dropped at the field declarations).
- `_explanation`, `_allow_sudo_commands` class attributes — no carrier in
  `ModelMeta`.
- passlib schemes other than `pbkdf2_sha512` / `plaintext` (e.g. md5_crypt) —
  this file only ever configures those two (`_crypt_context`,
  res_users.py:1338); `identify_polycrypt` does not exist in the Odoo 20 /
  passlib API at all (no occurrence in the source tree).
- `_get_session_token_query_params` / `_session_token_get_values` as
  registered methods — ported as private helpers (see For the integrator).

## Deviations from the Python behaviour
- Logging goes through `odoo::logging::Logger` (the `log` facade macros are
  not a dependency of the addon crate); the logger name is the Python one
  (`odoo.addons.base.models.res_users`).
- `_get_session_token_fields` and `_get_invalidation_fields` return lists in
  a stable order where Python returns sets; the only consumers re-sort or
  test membership, so behaviour is unchanged.
- `_crypt_context`'s registered form returns a descriptor `Value` (schemes +
  rounds); internal callers use the `crypt_context_for` helper directly, so
  the ormcache of the Python decorator is only effective for the RPC surface.
- `_has_field_access`: `getattr(field, 'user_writeable', False)` is always
  `False` (the parameter is not representable in `FieldDef`).
- `write` always logs group changes: the `NO_GROUP_CHANGE_LOG` sentinel cannot
  be put into the context.
- The pbkdf2 salt comes from time + pid + a process counter hashed through
  SHA-512 (no `rand` crate in the unit's dependency list); a salt only needs
  uniqueness, which this provides. Swap in `rand` when available.
- `_login`'s browser timezone keeps the reported IANA name when it is in
  `all_timezones` instead of resolving deprecated aliases (needs chrono-tz).
- `write` calls `Transaction::invalidate_access_cache(model)` (the port's API
  is per model) where Python invalidates all models.
- `context_get` passes `load="false"` for Python's `read(..., load=False)`
  (the port's `load` is a string; anything but `_classic_read` disables the
  display-name conversion, same effect).
- `_on_login_cooldown` treats a non-datetime `previous` as "no previous
  failure" (Python would raise; the caller always passes a datetime).

## Dependencies added
- None. The unit manifests are generated and `sha2` / `hmac` / `pbkdf2` /
  `rand` / `chrono-tz` / `log` are not in the base crate's dependency list, so
  the needed primitives are implemented in res_users/crypt_context.rs and the
  logging goes through `odoo::logging` (see For the integrator).

## For the integrator
- Recommended dependency additions to `crates/addons/base/Cargo.toml`
  (all in `[workspace.dependencies]` already): `sha2`, `hmac`, `pbkdf2`,
  `rand`, `chrono-tz`, `log` — then replace the stand-ins in
  res_users/crypt_context.rs (`sha256_digest`, `sha512_digest`,
  `hmac_sha512`, `hmac_sha256`, `pbkdf2_sha512`, `random_salt`, the ab64 pair)
  with the crates; the 15 crypt tests validate every one of those functions
  against `hashlib` / `hmac` vectors, so a swap is mechanically checkable.
  `odoo::config::hash_password` / the private `crypt_verify_and_update` of
  the odoo crate could be unified with this module as well.
- Add `odoo-http` to the base crate's dependencies and wire the request
  helpers of res_users/check_identity.rs to `odoo_http::root::request_opt()`
  (`have_request`, `request_ip`, `request_remote_addr`, `request_cookie_tz`,
  `request_session_sid`, `session_set_session_token`, `request_session_debug`,
  `request_best_lang`, `identity_check_last` — the last one against the
  session of unit http-session).
- Once unit base-access lands, replace the two
  `_get_group_definitions().get_id` todos in res_users/groups.rs
  (`light_and_regular_group_ids`, `group_definitions_get_id`) — ideally
  base-access exposes the definitions lookup as a model-level method or a
  `Value` map so the call can stay dynamic.
- `_get_session_token_query_params` / `_session_token_get_values` are private
  helpers here; auth_passkey overrides both in Python. When porting it,
  promote them to registered methods whose return carries the `(code,
  params)` SQL parts.
- The 21 unit tests pass without a database (`u.cmd base-res-users test`):
  crypt vectors (hashlib/hmac/passlib format), session-token HMAC keys with
  CPython `str(tuple)` shapes (including escaping), ab64, scheme identify /
  migration, group-spec parsing and domain shapes.


## Integration pass (base-integration)
Integration pass: the request helpers of check_identity.rs are wired to odoo-http; the module is `pub` so base-res-users-2 calls the `check_identity` decorator; the `_get_group_definitions().get_id` todos in groups.rs are implemented (data dict + `set_definitions_from_value`); `tz_offset` uses chrono-tz; `request_session_debug` reads the session.
