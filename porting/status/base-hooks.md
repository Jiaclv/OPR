# base-hooks
- Crate: odoo_addon_base (`crates/addons/base/src/hooks.rs`)
- Source: addons/base/__init__.py (the whole file: the `from . import
  models/report/wizard` statements are the `lib.rs` submodules, the hook
  function `post_init` at :9)
- Status: complete — the manifest names `post_init_hook: 'post_init'` and no
  pre-init / uninstall hook

## Ported
- hooks.rs: `post_init(env)` (`post_init_hook` of `base/__manifest__.py`) —
  `env['ir.config_parameter'].init(force=True)` as the dynamic call
  `recs.model("ir.config_parameter").call("init", &[], &{"force": true})`;
  `hooks()` returns it as `post_init`, the other slots `None`.
- Tests (2, all passing): the manifest wiring (`post_init` is `Some`,
  pre-init/uninstall `None`) and the hook flow on a null-cursor fixture (a
  registry with a fake `ir.config_parameter.init` recording its kwargs:
  the hook calls it once, with `force=True`).

## Not ported (todo!() in code)
- none

## Dropped (no Rust equivalent needed)
- The submodule imports `from . import models / report / wizard` — they are
  the `lib.rs` module declarations of the crate.

## Deviations from the Python behaviour
- Python passes the `Environment` to the hook; the port passes an empty
  recordset carrying it (`AddonHook`, `odoo_orm::addon`), and the body uses
  `env.model(...)` — same calls.

## Dependencies added
- none (only `odoo`, `odoo-orm` and the dev-dependency `tokio`, already in the
  unit crate).

## For the integrator
- The dynamic call targets `ir.config_parameter.init` (unit
  base-ir-model-data); it is reached through `recs.call` and needs no
  rewriting.
