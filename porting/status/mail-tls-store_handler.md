# mail-tls-store_handler
- Crate: odoo_addon_mail
- Source: addons/mail/tools/store_handler.py
- Status: partial

## Ported
- tools/store_handler.rs: `AUDIENCE`/`ALLOWED_AUDIENCE` (an `Audience` enum with
  `as_str`/`parse`), `StoreHandler` (NamedTuple → struct), `StoreHandlerRegistry`
  with `add` (the Python asserts as internal errors with the same messages),
  `is_fetch_readonly`, `_parse_fetch_param`, `_validate_func_name`, the
  `store_handler_registry` singleton (mutex-guarded accessor), `StoreHandlerMethod`
  (name/func_name/audience/readonly) and the `store_handler` decorator factory +
  5 tests.

## Not ported (todo!() in code)
- `StoreHandlerRegistry.execute_for_user` — the body needs `mail.tools.discuss.Store`
  (unit mail-tls-discuss), sets `store.data_id`, checks the user audience through
  `controller.env.user._is_public()/_is_internal()` and dispatches
  `getattr(controller, func_name)` on a `StoreController` (mail controllers unit)
  (store_handler.py:45).
- `StoreHandlerMethod.set_name` (Python `__set_name__`) — the
  `issubclass(owner, StoreController)` validation needs the controllers unit; it
  should then call `store_handler_registry().add(self.name, self.func_name,
  self.audience, self.readonly)` (store_handler.py:119).

## Dropped (no Rust equivalent needed)
- `functools.update_wrapper` in `StoreHandlerMethod.__init__` and the `__get__`
  descriptor binding — no Rust equivalent; the controllers call their methods
  directly.
- The `assert audience in ALLOWED_AUDIENCE` of `add` — enforced by the `Audience`
  type (parse rejects anything outside `ALLOWED_AUDIENCE`).
- Python typing imports (`Literal`, `NamedTuple`, `get_args`) — type-level only.

## Deviations from the Python behaviour
- `execute_for_user` keeps the Python shape (controller, store, fetch_params) with
  `store` as the token `Value` of the `Store` (`Store::to_value`, `odoo::tokens`) and
  `fetch_params` as `&Value`; it is `async fn` because the store handlers touch the
  database.
- `_items` is a `HashMap` instead of an insertion-ordered dict — the registry is
  never iterated in order.
- `add` takes `audience`/`readonly` explicitly (no keyword defaults) and returns
  `OdooResult<()>` (Python raises `AssertionError`).
- `_parse_fetch_param` takes/returns typed values: `(String, Option<Value>,
  Option<i64>)` for Python's `(str, any, int | None)`.
- `fetch_params` of a type other than array/tuple/string is treated as empty with a
  warning (Python's `for` would raise `TypeError`); the route always posts arrays.
- The `store_handler` decorator factory takes `func_name` explicitly — Rust
  functions have no runtime `__name__`.
- The registry singleton is handed out as a `MutexGuard<'static,
  StoreHandlerRegistry>` (Python has no locking need in its single-threaded model).

## Dependencies added
- (none — odoo-http was already a dependency of the crate)

## For the integrator
- The generated unit crate `porting/tmp/units/mail-tls-store_handler/src/lib.rs`
  had the nested-module path bug; fixed to six `../` in that scratch lib.rs.
- When the mail controllers unit lands: implement the two `todo!()`s, have the
  controllers call `StoreHandlerMethod::set_name` where Python's class body runs,
  and make `execute_for_user` hydrate the `Store` from its token value
  (`Store::from_value`).
