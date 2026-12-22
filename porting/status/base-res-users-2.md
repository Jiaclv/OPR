# base-res-users-2
- Crate: odoo_addon_base
- Source: addons/base/models/res_users.py L1460-2000 (plus the module constants L1620-1632); res_users_settings.py; res_users_deletion.py
- Status: complete (with todo!() gaps listed below)

## Ported
- res_users_2.rs: entry file — submodule wiring (`res_users_2/`) and `defs()` in Python file order.
- res_users_2/res_users.rs: module constants (`API_KEY_SIZE`, `API_KEY_SUFFIX`, `INDEX_SIZE`, the entropy
  assert, `KEY_CRYPT_ROUNDS` for `KEY_CRYPT_CONTEXT`, `DEFAULT_PROGRAMMATIC_API_KEYS_LIMIT`); the
  `KEY_CRYPT_CONTEXT` hash/verify helpers built on the `pbkdf2` crate (passlib `$pbkdf2-sha512$<rounds>$<salt>$<hash>`
  format, ab64, constant-time compare); `_check_apikey_credentials` (free function, SQL verbatim);
  `UsersMultiCompany` (pure extension of `res.users`: `create`/`write`/`new` + the shared sync of
  `base.group_multi_company`); `ResUsersIdentitycheck` (`request`, `auth_method`, `password` fields;
  `_get_default_auth_method`, `_check_identity`, `run_check`); `ChangePasswordWizard` (`_default_user_ids`,
  `change_password_button`); `ChangePasswordUser` (fields + `change_password_button`); `ChangePasswordOwn`
  (fields + `_check_password_confirmation`, `change_password`); `ResUsersApikeys` (`init` table+index,
  `remove`, `_remove`, `_check_credentials`, `_check_expiration_date`, `_generate`,
  `_ensure_can_manage_keys_programmatically`, `generate`, `revoke`, `_gc_user_apikeys`);
  `ResUsersApikeysDescription` (`_selection_duration`, `_default_duration`, `_compute_expiration_date`,
  `_compute_available_scopes_count`, `_onchange_expiration_date`, `create`, `make_key`,
  `check_access_make_key`); `ResUsersApikeysShow` (fields only). Tests: api key shape (port of
  tools/api_key.py tests), key-crypt roundtrip, `_check_expiration_date` (system / no-date / past /
  over-max / within-max), `_selection_duration` (4 fixtures), `_default_duration`, `_compute_expiration_date`,
  `_check_password_confirmation`.
- res_users_2/res_users_settings.rs: `ResUsersSettings` (constraint `_unique_user_id`, `user_id` field,
  `_get_fields_blacklist`, `_find_or_create_for_user`, `_res_users_settings_format`, `_format_settings`,
  `set_res_users_settings`); test of `_get_fields_blacklist`.
- res_users_2/res_users_deletion.rs: `ResUsersDeletion` (`user_id`, `user_id_int`, `state` fields;
  `_compute_user_id_int`, `_gc_portal_users` with its commit/rollback progress control flow); test of
  `_compute_user_id_int`.

## Not ported (todo!() in code)
- `check_identity` decorator call sites — the decorator lives in unit base-res-users
  (models/res_users/check_identity.rs); the integrator replaces the `todo!()` at the top of
  `user_change_password_button` (res_users.py:1586), `own_change_password` (:1611), `remove` (:1672),
  `make_key` (:1956) with `check_identity(recs, "<method>", args, kwargs)` (returns `Some(action)` /
  `None`; see that unit's doc comment). The bodies below the `todo!()` are ported and compiled
  (`#[allow(unreachable_code, ...)]` until then).
- `with self.env['res.users']._assert_can_auth(user=...)` — the context manager is unit base-res-users
  (models/res_users/auth.rs, `assert_can_auth` / `assert_can_auth_exit`, `pub(super)`); the integrator
  replaces the `todo!()`s in `generate` (res_users.py:1781) and `revoke` (:1819) with the enter/exit pair
  (enter before the body, exit with `failed=` on error / `false` on success). The bodies are ported and
  compiled.
- `request.httprequest.url_root` (res_users.py:1969, `make_key`'s `base_url`) — `request_url_root()`
  keeps its signature and is a `todo!()`; odoo-http does not expose werkzeug's `url_root` (unit http-core).
- `run_check` is otherwise fully ported (`assert request` via `odoo_http::root::request_opt()`, the
  session write, the json payload parse and the dynamic method dispatch).

## Dropped (no Rust equivalent needed)
- `ResUsersPatchedInTest = ResUsers` (res_users.py:1457) — a Python rebind used by test monkeypatching.
- `_check_apikey_credentials`'s Python `assert scope and key` / `assert key, "key required"` / `assert
  request` map onto `OdooError::internal` (the port has no AssertionError); noted, not dropped.

## Deviations from the Python behaviour
- `ResUsers._assert_can_auth` is a `@contextmanager` in Python; unit base-res-users ported it as two free
  functions, not as a model method, so my two call sites cannot go through `recs.call`.
- Recordset equality (`self.mapped('user_id') == self.env.user`, res_users.py:1681) is ids-based in
  Python; the port's `==` is identity-based (contract §6), so the check is a local id-set comparison
  (`ids_equal_as_sets`).
- `UsersMultiCompany.new` (res_users.py:1498 `if origin: return user`): an origin recordset cannot travel
  through the calling convention (contract §13), so the port never takes that branch.
- `run_check` (res_users.py:1549): the `assert getattr(method, '__has_check_identity', False)` guard is
  dropped — the port's `check_identity` is a plain function call, there are no function attributes to
  introspect.
- `_find_or_create_for_user(user)` (res_users_settings.py:25) takes the user's id(s) instead of a
  `res.users` recordset (recordsets cannot travel through the calling convention, contract §13); callers
  that pass a recordset pass `user.id` here.
- `_check_expiration_date`'s timedelta is built as whole seconds (`(days * 86400.0) as i64`); a fractional
  `max_duration` truncates where Python keeps sub-second precision (the stored durations are whole days).
- The `'You cannot exceed %(duration)s days.'` message renders the float through `py_float_repr`
  (Python `str(30.0)` = `30.0`).

## Dependencies added
- None (the unit uses only the crate's existing dependencies: odoo, odoo-tools, odoo-orm, odoo-http,
  serde_json, chrono, base64, sha2, pbkdf2, rand, log through `odoo::logging`).

## For the integrator
- Replace the four `check_identity` `todo!()` call sites (res_users.rs) with unit base-res-users's
  `models::res_users::check_identity::check_identity` (its module may need its visibility widened).
- Replace the two `_assert_can_auth` `todo!()` call sites (generate, revoke) with unit base-res-users's
  `assert_can_auth(recs, Some(key-index))` (enter) + `assert_can_auth_exit(recs, failed)` (exit); those
  helpers are `pub(super)` in models/res_users/auth.rs and need their visibility widened.
- Replace `request_url_root()`'s `todo!()` with the odoo-http equivalent of werkzeug's
  `request.httprequest.url_root` (unit http-core), or keep `"<Your URL>"` behaviour until then.
- `KEY_CRYPT_CONTEXT` is implemented locally with the `pbkdf2` crate (6000 rounds, passlib format);
  unit base-res-users has its own hand-rolled `CryptContext` — consolidating both onto one
  implementation is optional cleanup, not required for correctness.
- `ModelMeta` has no carrier for: `ChangePasswordWizard._transient_max_hours = 0.2`,
  `ChangePasswordOwn._transient_max_hours = 0.1`, `ResUsersApikeysShow._table_sql = SQL('(0)')`
  (`_auto = False` itself is ported via `.auto(false)`; `ResUsersApikeys._allow_sudo_commands = False`
  is ported via `.allow_sudo_commands(false)`).
- `res.users.apikeys.description.scope`'s `help` keeps the Python docstring verbatim (with the original
  indentation) — trim it if the port normalizes help texts elsewhere.


## Integration pass (base-integration)
Integration pass: the four `@check_identity` call sites call the ported decorator; the two `_assert_can_auth` todos remain (Registry has no `_login_failures`, odoo-orm gap, now named in the messages).
