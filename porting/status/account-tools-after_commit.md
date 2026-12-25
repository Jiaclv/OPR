# account-tools-after_commit
- Crate: crates/addons/account
- Source: addons/account/tools/after_commit.py
- Status: complete
## Ported
- after_commit.rs: `after_commit` (after_commit.py:9) as the Rust equivalent of the
  Python decorator — an `async fn after_commit(self_, args, kwargs, func)` that checks
  `account.move._can_commit()`, then either schedules `func` on `cr.postcommit` (running
  it in a fresh `registry.cursor()`, committed/closed on exit via `Cursor::autoclose`,
  with `self` rebound to the new cursor) or calls it immediately, and logs (never raises)
  post-commit errors like the Python `except Exception: _logger.exception(...)`.
## Not ported (todo!() in code)
- (none)
## Dropped (no Rust equivalent needed)
- `functools.wraps` / the `wrapped` closure — the decorator becomes a plain helper the
  wrapped method body calls (see Deviations).
- the `logging` import — logging goes through `odoo::logging::Logger` (the port of
  `logging.getLogger`), since `log` is not a dependency of this crate.
## Deviations from the Python behaviour
- The Python decorator `after_commit(func)` wraps `def wrapped(self, *args, **kwargs)`;
  the Rust form is `after_commit(self_: &Records, args: &[Value], kwargs: &Object, func)`
  with `func: FnOnce(Records, Vec<Value>, Object) -> Future<Output = OdooResult<()>>`:
  the wrapped model method's body is the closure. Control flow is the same
  (`_can_commit` true → post-commit hook on a fresh cursor; false → direct call whose
  errors propagate).
- `with_cr(value)` rebinding only applies to `self` (the bound records): `Value`
  arguments are plain data in this port and cannot hold a recordset.
- The logged function name is `std::any::type_name::<F>()` (e.g.
  `...::after_commit::{{closure}}`), the closest stand-in for `func.__qualname__`.
- The logger name is the constant `"odoo.addons.account.tools.after_commit"` (the Python
  module path), matching the `log` target convention.
- The mandatory `use odoo::prelude::*;` is kept but marked `#[allow(unused_imports)]`
  (this file only needs odoo_orm types plus the prelude's `Value`/`Object` indirectly).
## Tests
- `cannot_commit_calls_the_method_directly` / `cannot_commit_propagates_errors`: the
  test-allowed branch, on a null cursor, against a stub `account.move._can_commit`
  returning False.
- `can_commit_defers_to_postcommit_and_swallows_errors`: the commit branch — the call is
  deferred to `cr.postcommit`, and running the hooks when the fresh cursor cannot be
  opened (registry db_name set to a URI, refused synchronously by `db_connect`) logs the
  error and never raises.
- `postcommit_runs_with_a_fresh_cursor`: the happy path — the method runs once after the
  commit on a fresh cursor (environment differs from the caller's); `#[ignore = "needs
  PostgreSQL"]` because the hook opens a real `registry.cursor()`.
## Dependencies added
- none (odoo, odoo-orm and odoo-tools already in the crate's Cargo.toml; logging uses
  `odoo::logging`, not the `log` crate).
## For the integrator
- Call sites decorated with `@after_commit` in account (`_send_to_print_queue`-style
  flows, `account.move._post` post-commit actions, EDI) should become
  `tools::after_commit::after_commit(self, args, kwargs, |self, args, kwargs| async move
  { ...body... }).await?` inside the wrapped method bodies.
- `_can_commit` is called dynamically on `account.move` (account_move.py:8412); the
  account_move units must register it (it reads `modules.module.current_test`, which the
  odoo/modules port has to expose).
## Integration pass (account-integration, 2026-12-23)
- Superseded by `account-tls-after_commit.md`: the tools modules are aggregated
  under `crate::tools` and this file is kept only as the older unit pointer.
