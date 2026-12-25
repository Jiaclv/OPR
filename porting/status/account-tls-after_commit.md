# account-tls-after_commit
- Crate: crates/addons/account
- Source: addons/account/tools/after_commit.py
- Status: complete
## Ported
- after_commit.rs: `after_commit` (after_commit.py:9) — the Rust equivalent of
  the Python decorator: an `async fn after_commit(self_, args, kwargs, func)`
  that checks `account.move._can_commit()` dynamically
  (`env.model("account.move").call("_can_commit", ..)`), then either schedules
  `func` on `cr.postcommit` (`odoo::sql_db::Callbacks`: the closure runs after
  the commit in a fresh `registry.cursor()`, committed/closed on exit via
  `Cursor::autoclose`, with `self` rebound to the new cursor through
  `Environment::new(cr, ..)` + `with_env`) or calls it immediately on the
  caller's environment; post-commit errors are logged (never raised), like the
  Python `except Exception: _logger.exception(...)`.
## Not ported (todo!() in code)
- (none)
## Dropped (no Rust equivalent needed)
- `functools.wraps` / the `wrapped` closure — the decorator becomes a plain
  helper the wrapped method body calls (see Deviations).
- the `logging` import — logging goes through `odoo::logging::Logger` (the
  port of `logging.getLogger`), since `log` is not a dependency of this crate.
## Deviations from the Python behaviour
- The Python decorator `after_commit(func)` wraps `def wrapped(self, *args,
  **kwargs)`; the Rust form is `after_commit(self_: &Records, args: &[Value],
  kwargs: &Object, func)` with `func: FnOnce(Records, Vec<Value>, Object) ->
  Future<Output = OdooResult<()>>`: the wrapped model method's body is the
  closure. Control flow is the same (`_can_commit` true → post-commit hook on
  a fresh cursor; false → direct call whose errors propagate).
- `with_cr(value)` rebinding only applies to `self` (the bound records):
  `Value` arguments are plain data in this port and cannot hold a recordset.
- The logged function name is `std::any::type_name::<F>()` (e.g.
  `...::after_commit::{{closure}}`), the closest stand-in for
  `func.__qualname__`; the logger name is the constant
  `"odoo.addons.account.tools.after_commit"` (the Python module path).
- The mandatory `use odoo::prelude::*;` is kept with
  `#[allow(unused_imports)]` (the file needs odoo_orm types plus the prelude's
  `Value`/`Object` indirectly).
## Tests
- `cannot_commit_calls_the_method_directly` /
  `cannot_commit_propagates_errors`: the test-allowed branch, on a null
  cursor, against a stub `account.move._can_commit` returning False.
- `can_commit_defers_to_postcommit_and_swallows_errors`: the commit branch —
  the call is deferred to `cr.postcommit`, and running the hooks when the
  fresh cursor cannot be opened (registry db_name set to a URI, refused
  synchronously by `db_connect`) logs the error and never raises.
- `postcommit_runs_with_a_fresh_cursor`: the happy path — the method runs
  once after the commit on a fresh cursor (environment differs from the
  caller's); `#[ignore = "needs PostgreSQL"]` because the hook opens a real
  `registry.cursor()` (no database is available in this task).
## Dependencies added
- none (odoo, odoo-orm and odoo-tools are already in the crate's Cargo.toml;
  logging uses `odoo::logging`, not the `log` crate).
## For the integrator
- **The generated unit crate did not compile as generated**: the generator
  (`make_unit_crates.ps1`, `Unit-Module-Lines`) writes the same `$levels = 5`
  `#[path]` inside the inline `pub mod tools { }` wrapper, but a `#[path]`
  there resolves relative to `src/tools/`, so it needs one more `../`. The
  four `porting/tmp/units/<unit>/src/lib.rs` of this task were hand-fixed
  (5 → 6 `../`); the generator should emit `levels + 1` for the tools wrapper.
- Call sites decorated with `@after_commit` in account (`_send_to_print_queue`-
  style flows, EDI send) become
  `tools::after_commit::after_commit(self, args, kwargs, |self, args, kwargs|
  async move { ...body... }).await?` inside the wrapped method bodies.
- `_can_commit` is called dynamically on `account.move` (account_move.py:8412,
  `not modules.module.current_test`); the account_move units must register it,
  and it should read the same `current_test` flag the iap_tools port exposes.
## Verification
- `u.cmd account-tls-after_commit check` — zero errors, zero warnings.
- `u.cmd account-tls-after_commit test` — 3 passed, 0 failed, 1 ignored
  (`needs PostgreSQL`).
## Integration pass (account-integration, 2026-12-23)
- The module is aggregated by `crate::tools` (`lib.rs` `pub mod tools;`); the
  models.rs aggregator no longer declares it (the tools are not model defs).
