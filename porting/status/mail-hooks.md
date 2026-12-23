# mail-hooks
- Crate: odoo_addon_mail (`crates/addons/mail/src/hooks.rs`)
- Source: addons/mail/__init__.py (the whole file: the `from . import
  models/tools/wizard/controllers` statements are the `lib.rs` submodules,
  the hook function `_mail_post_init` at :9)
- Status: complete — the manifest names `post_init_hook: '_mail_post_init'`
  and no pre-init / uninstall hook

## Ported
- hooks.rs: `_mail_post_init(env)` (`post_init_hook` of
  `mail/__manifest__.py`) — `env['mail.alias.domain']._migrate_icp_to_domain()`
  as the dynamic call with no arguments; `hooks()` returns it as `post_init`,
  the other slots `None`.
- Tests (2, all passing): the manifest wiring (`post_init` is `Some`,
  pre-init/uninstall `None`) and the hook flow on a null-cursor fixture (a
  registry with a fake `mail.alias.domain._migrate_icp_to_domain`: the hook
  calls it once, with no arguments).

## Not ported (todo!() in code)
- none

## Dropped (no Rust equivalent needed)
- The submodule imports `from . import models / tools / wizard / controllers`
  — they are the `lib.rs` module declarations of the crate.

## Deviations from the Python behaviour
- Python passes the `Environment` to the hook; the port passes an empty
  recordset carrying it (`AddonHook`, `odoo_orm::addon`) — same calls.

## Dependencies added
- none (only `odoo`, `odoo-orm` and the dev-dependency `tokio`, already in the
  unit crate).

## For the integrator
- The dynamic call target `mail.alias.domain._migrate_icp_to_domain`
  (mail_alias_domain.py:255, the mail alias-domain model unit) is reached
  through `recs.call` and needs no rewriting.
