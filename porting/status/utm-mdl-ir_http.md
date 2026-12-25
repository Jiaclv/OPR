# utm-mdl-ir_http
- Crate: odoo_addon_utm (`crates/addons/utm/src/models/ir_http.rs` +
  `ir_http/` submodule directory, one module per Python file)
- Source: addons/utm/models/ir_http.py (26), utm_campaign.py (61),
  utm_medium.py (45), utm_mixin.py (259), utm_source.py (59), utm_stage.py
  (16), utm_tag.py (27)
- Status: partial — every Python symbol is registered; four `todo!()` seams
  (request/response, random, record model name) listed under "Not ported"

## Ported
- ir_http.rs: `IrHttp` — the `_inherit = 'ir.http'` pure extension with
  `get_utm_domain_cookies`, `_set_utm` (the tracking-field loop over the
  request params and cookies; the pure cookie-pair computation is a tested
  free function) and `_post_dispatch` (`_set_utm` + `super()`).
- ir_http/utm_mixin.rs: `UtmMixin` — the `_name = 'utm.mixin'` abstract model:
  the 3 many2one tracking fields (btree_not_null indexes), the
  `utm_reference` Reference field (`selection='_selection_target_model'`),
  `_selection_target_model` (`ir.model.search_fetch` + registry filter),
  `default_get` (the salesman early return, the many2one
  search/create path and the reference sanitize path), `tracking_fields`,
  `_tracking_models`, `find_or_create_record`, `_find_or_create_record`
  (`=ilike` search with active_test=False, the `is_auto_campaign` default,
  the Python UnboundLocalError of an empty name kept as an internal error),
  `_get_unique_names` (the OR-of-ilikes domain + `id not in` from the
  `utm_check_skip_record_ids` context, the counter tables and the
  itertools.count emulation), the `_split_name_and_count` staticmethod (with
  the Python regex semantics), `_utm_ref` (the `SELF_REQUIRED_UTM_REF`
  creations + the matching ir.model.data record) and the
  `SELF_REQUIRED_UTM_REF` table.
- ir_http/utm_campaign.rs: `UtmCampaign` — meta (`_rec_name='title'`, the
  `_unique_name` constraint), the 8 fields (name compute/store/readonly=False/
  precompute, title, user_id default env.uid, stage_id
  restrict/copy=False/group_expand, tag_ids m2m utm_tag_rel, is_auto_campaign,
  color), `_compute_name` (the skip-record ids context), `create` (title
  default from name + unique names + super) and `_group_expand_stage_ids`
  (browse ids → sudo `_search([], order=stages._order)`), plus the two
  `_default_*` lambdas as `@api.model` methods.
- ir_http/utm_medium.rs: `UtmMedium` — meta, fields, `create` (unique names)
  and `_unlink_except_utm_medium_record` (ondelete at_uninstall=False; the
  SELF_REQUIRED_UTM_REF refs through `env.ref_`).
- ir_http/utm_source.rs: `UtmSource` — meta, fields, `create` (unique names),
  `_unlink_except_utm_source_record` and `_generate_name` (content
  normalization + truncation; see the todo for `record._name`).
- ir_http/utm_stage.rs: `UtmStage` — meta + fields (name translate,
  sequence default 1).
- ir_http/utm_tag.rs: `UtmTag` — meta, fields (name translate, color with the
  `_default_color` default) and `_default_color`.
- Tests (19, all passing): the defs order and the extension meta, the cookie
  pairs of `_set_utm`, the campaign meta/fields/decorators, the
  `_get_unique_names` doctest (`['test', 'test [3]', 'bob', 'test', 'test']`
  → `['test [2]', 'test [3]', 'bob', 'test [4]', 'test [5]']`) and the
  skip-record-ids / falsy-name cases, `_compute_name` and `create`
  uniquification, the user/stage defaults, `_group_expand_stage_ids`,
  `_selection_target_model`, `_tracking_models`, both `default_get` early
  paths, `find_or_create_record` on both model kinds (with
  `is_auto_campaign`), `_utm_ref` (creation + ir.model.data vals, and the
  None for unknown xml ids), `_split_name_and_count` (the doctest) and
  `SELF_REQUIRED_UTM_REF`.

## Not ported (todo!() in code)
- `_set_utm` / `_post_dispatch` (ir_http.py:15-26) — the `Response` object
  cannot cross `Records::call` and `request.httprequest.host` lives in
  odoo-http; the same seam the base `_post_dispatch` carries. The pure part
  (which cookies to set) is ported and tested
  (`utm_cookies_to_set`); the env-side reads go through
  `Environment::get_http_params()` / `cookies()` (the http-core stand-ins).
- `default_get` (utm_mixin.py:52-54) — `if request:` /
  `request.cookies.get(...)` — the request global is not reachable below
  odoo-http (unit http-core); outside a request Python keeps `value = False`.
- `_generate_name` (utm_source.py:35) — `record._name`: the record parameter
  crosses the dynamic call as ids, its model is not recoverable (no in-tree
  caller). The content normalization/truncation before it is ported.
- `_default_color` (utm_tag.py:17) — `random.randint(1, 11)`: the `rand`
  crate is not a dependency of this crate (workspace list has none; to add
  with the integrator's approval).

## Dropped (no Rust equivalent needed)
- The `@property SELF_REQUIRED_UTM_REF` — a property cannot cross a dynamic
  call; the same-unit readers (`utm_medium` / `utm_source`) call
  `utm_mixin::SELF_REQUIRED_UTM_REF` / `self_required_utm_ref()` directly.
- The `itertools` / `defaultdict` machinery of `_get_unique_names` — emulated
  with `HashMap<String, RangeFrom<i64>>` (the counters fill holes in the same
  order).

## Deviations from the Python behaviour
- `names_without_counter` (a Python set) is a `BTreeSet` in the port: the OR
  domain terms are sorted instead of arbitrary — the result names are
  unaffected.
- The `tracking_fields()` triples travel as `[a, b, c]` arrays.
- `create` overrides accept a single vals dict like the Python
  `@api.model_create_multi` backward compatibility does.
- `find_or_create_record` for a non-tracking model reads the target model's
  resolved `_rec_name` (`class().rec_name()`); Python would crash on a model
  without one, the port raises an internal error.
- The `_find_or_create_record` empty-name case keeps the Python
  `UnboundLocalError` as an internal error ("local variable 'record'
  referenced before assignment").

## Dependencies added
- none in this unit. `rand = { workspace = true }` (the
  `utm_tag._default_color` dependency) is now in the crate's Cargo.toml below
  the marker and the seam is filled (see the Integration pass).

## For the integrator
- Dynamic-call targets this unit relies on at runtime (all through
  `recs.call(...)` / `recs.model(...).call(...)`, nothing to rewrite):
  `ir.http` base `_post_dispatch` (unit base-ir-http) and the web unit's
  `session_info` sibling chain, `ir.model.data._xmlid_to_res_model_res_id` /
  `create` (unit base-ir-model-data), `ir.model.search_fetch` /
  `_get` (unit base-ir-model), `res.users.has_group` (unit base-res-users).
- Cross-unit readers of `SELF_REQUIRED_UTM_REF`
  (`self.env['utm.mixin'].SELF_REQUIRED_UTM_REF` in Python): point them at
  `odoo_addon_utm::models::ir_http::utm_mixin::SELF_REQUIRED_UTM_REF` (a
  property cannot cross a dynamic call).
- `Environment::get_http_params()` / `Environment::cookies()` /
  `request.httprequest.host` are the http-core todos `_set_utm` waits for;
  fill the todo!()s in ir_http.rs once they exist.

## Integration pass (utm-integration, 2026-12-25)
- `_default_color` (utm_tag.rs) is no longer a `todo!()`: it runs
  `rand::rng().random_range(1..=11)` (the `rand` crate is in the crate's
  Cargo.toml). The "Missing dependency to add" note above is resolved.
- The crate compiled and tested as a whole: `u.cmd utm-integration check`
  zero errors / zero warnings; `u.cmd utm-integration test` 19 passed,
  0 failed. The module tree needed no change (single unit; `defs()` in
  Python file order).
- The http todos (request/response) stay: they are blocked below this crate
  (`Environment::get_http_params()`/`cookies()` are themselves http-core
  todos in the odoo-orm snapshot; `odoo-http` is not a dependency of the
  crate) — see utm-integration.md "For the integrator".
