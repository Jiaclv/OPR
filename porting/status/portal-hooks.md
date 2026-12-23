# portal-hooks
- Crate: odoo_addon_portal (`crates/addons/portal/src/hooks.rs`)
- Source: addons/portal/__init__.py (the whole file: one module-level
  statement at :7-9 plus the `from . import controllers/models/utils/wizard`
  statements, which are the `lib.rs` submodules)
- Status: partial — the manifest names no lifecycle hook, so `hooks()` is the
  default; the only portable content is the template-globals statement, which
  stays a `todo!()`

## Ported
- hooks.rs: `hooks()` returns `AddonHooks::default()` — portal's
  `__manifest__.py` declares no `pre_init_hook` / `post_init_hook` /
  `uninstall_hook`.
- `register_slug_template_global()`: the module-level statement of
  portal/__init__.py:7-9, kept with its shape as the seam the integrator
  fills (it is `pub` with `#[allow(dead_code)]` and never called).
- Test (1, passing): the manifest wiring (all three slots `None`).

## Not ported (todo!() in code)
- `template_env_globals.update({'slug': lambda value:
  request.env['ir.http']._slug(value)})` (portal/__init__.py:7) — the dict it
  mutates, `odoo/tools/rendering_tools.py: template_env_globals`, is not a
  runtime registry in the port: `odoo_tools::rendering_tools` keeps only the
  names constant `TEMPLATE_ENV_GLOBALS` (unit tools-f — the jinja2
  environment it belongs to is not ported), and the QWeb engine that resolves
  `slug` at render time is the base-ir-qweb units. A callable cannot travel
  through a `Value` either, and the body needs `odoo.http.request` and
  `ir.http._slug` (`todo!(... (unit base-ir-qweb))` in the code).

## Dropped (no Rust equivalent needed)
- The submodule imports `from . import controllers / models / utils / wizard`
  — they are the `lib.rs` module declarations of the crate.

## Deviations from the Python behaviour
- The Python statement registers `slug` at *import* time of the addon; the
  port registers nothing (the function above raises if ever called), so until
  the rendering engine's globals registry exists, a template rendering `slug`
  has no global. Nothing else of the addon depends on this file's side
  effect.

## Dependencies added
- none (only `odoo-orm`, already in the unit crate; the prelude import stays
  `#[allow(unused_imports)]` like the model units that describe metadata
  only).

## For the integrator
- Fill or delete `register_slug_template_global` once the rendering engine
  provides the template globals registry: the statement belongs to the
  ir.qweb / template-rendering engine side (unit base-ir-qweb; the names list
  it extends lives in `odoo_tools::rendering_tools`, unit tools-f), not to
  this hooks file — portal's `addon()` needs no hook.
