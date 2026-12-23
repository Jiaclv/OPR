# calendar-hooks
- Crate: odoo_addon_calendar (`crates/addons/calendar/src/hooks.rs`)
- Source: addons/calendar/__init__.py (the whole file: the hook function
  `initialize_primary_calendars` :9 plus the `from . import …` statements,
  which are the `lib.rs` submodules)
- Status: complete — the manifest names `post_init_hook:
  'initialize_primary_calendars'` and no pre-init / uninstall hook

## Ported
- hooks.rs: `initialize_primary_calendars(env)` — the batching loop:
  `BATCH_SIZE = 10000`;
  `env['res.users'].with_context(active_test=False).search([('calendar_user_ids',
  'not any', [('is_primary', '=', True)]), ('share', '=', False)], limit=…,
  order='id asc')`; the empty-chunk break and the `previous_last_user ==
  user_chunk[-1]` failsafe break (the port keeps `user_chunk[-1]` as a browsed
  singleton and compares recordsets, whose equality is env + model + ids);
  `user_chunk._generate_primary_calendar()`; `env.cr.commit()` after each
  batch. `hooks()` returns it as `post_init`, the other slots `None`.
- Tests (3, all passing): the manifest wiring; the batch flow on a
  null-cursor fixture where the fake `res.users` overrides `_search` to return
  queued id batches (contract §11 tokens) — three batches `[1,2,3] [4,5] [5]`
  generate twice (the third repeats the last user: the failsafe stops the
  loop) and each search carries the exact shape of the Python call (domain,
  limit 10000, offset 0, order 'id asc', context `active_test=False`; commit
  is a no-op on the null cursor); and the no-user flow (one search, nothing
  generated).

## Not ported (todo!() in code)
- none

## Dropped (no Rust equivalent needed)
- `from odoo.tools import split_every` — imported but unused by the hook.
- The submodule imports `from . import controllers / models / wizard` — they
  are the `lib.rs` module declarations of the crate.

## Deviations from the Python behaviour
- Python passes the `Environment` to the hook; the port passes an empty
  recordset carrying it (`AddonHook`, `odoo_orm::addon`).
- `previous_last_user = False` becomes `Option<Records>` (`None` before the
  first batch); the comparison `previous_last_user == user_chunk[-1]` uses the
  port's recordset equality (same env, same model, same ids — the ids decide
  here, like Python).
- Test fixture only: the fake `res.users` implements `_search` with queued
  batches so the loop body runs without a database (a plain search on the null
  cursor always returns no rows); the real `_search` of the ORM is untouched.

## Dependencies added
- none (only `odoo`, `odoo-orm` and the dev-dependency `tokio`, already in the
  unit crate).

## For the integrator
- The dynamic call target `res.users._generate_primary_calendar`
  (calendar/models/res_users.py:44, the calendar res.users unit) is reached
  through `recs.call` and needs no rewriting.
