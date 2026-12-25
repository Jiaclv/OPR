# web_tour-mdl-ir_http
- Crate: odoo_addon_web_tour (`crates/addons/web_tour/src/models/ir_http.rs`,
  one file)
- Source: addons/web_tour/models/ir_http.py (11), res_users.py (18),
  tour.py (111)
- Status: complete — every Python symbol is ported; the single `todo!()` is
  the `modules.module.current_test` flag listed under "Not ported"

## Ported
- ir_http.rs: `IrHttp` — the `_inherit = 'ir.http'` pure extension with
  `session_info` (`super()` + `tour_enabled` + `current_tour`).
- ir_http.rs: `ResUsers` — the `_inherit = "res.users"` extension: the
  `tour_enabled` field (compute, store=True, readonly=False, string
  "Onboarding"), `_compute_tour_enabled` (`@api.depends("create_date")`, the
  demo-module search_count) and `switch_tour_enabled` (`@api.model`).
- ir_http.rs: `WebTourTour` — the `_name = 'web_tour.tour'` model: meta
  (`_description`, `_order`, the `_uniq_name` constraint), the 9 fields
  (name, active, step_ids o2m, url, sharing_url compute,
  rainbow_man_message html default+translate, sequence default 1000, custom,
  user_consumed_ids m2m with the implicit relation names computed as the
  Python field does at import time) and all 6 methods:
  `_compute_sharing_url` (`get_base_url` through the chain), `consume`,
  `get_current_tour`, `get_tour_json_by_name`, `_get_tour_json` and
  `export_js_file` (the JS registry file attached on ir.attachment, with the
  `json.dumps(steps, indent=4)` shape).
- ir_http.rs: `WebTourTourStep` — the `_name = 'web_tour.tour.step'` model
  (trigger, content, tooltip_position selection, tour_id m2o
  required/index/cascade, run, sequence) with `get_steps_json`
  (`tooltip_position` → `tooltipPosition`, no empty `content` key).
- Tests (14, all passing): defs order/metas/constraint, field and decorator
  tables, session_info through a chained base session_info, switch_tour_enabled
  on the current user, get_current_tour in both falsy branches,
  get_tour_json_by_name without a tour, `_get_tour_json` and `get_steps_json`
  shapes through a canned `read`, `export_js_file` (action url and the exact
  js content, byte for byte), `_compute_sharing_url`, and the
  `json_dumps_indent4` emitter.

## Not ported (todo!() in code)
- `_compute_tour_enabled` → `not modules.module.current_test`
  (res_users.py:13) — `odoo.modules.module.current_test` is the flag the test
  framework sets while tests run; the port has no test runner yet (the same
  gap as `odoo/src/netsvc.rs`, unit modules). The compute panics at that
  read; everything before it (the demo-module search_count, `_is_admin`) is
  ported.

## Dropped (no Rust equivalent needed)
- `import json` — covered by `serde_json` (+ a small `json_dumps_indent4`
  emitter, `serde` itself is not a dependency of this crate).

## Deviations from the Python behaviour
- `json.dumps(steps, indent=4)`: Python escapes non-ASCII (`ensure_ascii`),
  the port keeps it — both parse to the same value. The indent shape is
  asserted byte for byte in the tests.
- `self.read(fields={"name", "url", "custom"})` — a Python set in the source;
  the port reads the fields in the order written there.
- `tourName` / `tour_name` keep the Python names (`Params` binds both
  positionally and by keyword).
- `get_current_tour` returns `None` (Ret::None) when the user checks fail and
  `False` when no tour is left, exactly like the Python `and` chain.

## Dependencies added
- none (uses `odoo`, `odoo-orm`, `serde_json` — already in the crate's
  Cargo.toml).

## For the integrator
- `super().session_info()` resolves against the `web` addon's `ir.http`
  (unit web-ir-http), not base — the extension chain composes it.
- `get_current_tour` / `switch_tour_enabled` / `consume` rely on
  `res.users._is_internal` / `_is_admin` (unit base-res-users) and on
  `ir.attachment.create` — all through `recs.call(...)`, nothing to rewrite.
- `modules.module.current_test` needs the modules-unit flag; until then the
  `tour_enabled` compute keeps its todo!().

## Integration pass (web_tour-integration, 2026-12-25)
- The crate compiled and tested as a whole on the first pass: this unit is
  the crate's only module and `models.rs::all()` already aggregates it. **No
  code change** was needed here.
- `u.cmd web_tour-integration check`: zero errors, zero warnings.
  `u.cmd web_tour-integration test`: 14 passed, 0 failed.
- The `modules.module.current_test` todo stays (odoo-modules has no such
  symbol yet — a lower-crate gap, also pending in odoo/src/netsvc.rs,
  digest and base_setup).
