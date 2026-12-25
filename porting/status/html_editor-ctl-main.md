# html_editor-ctl-main
- Crate: odoo_addon_html_editor (`crates/addons/html_editor/src/controllers/main.rs` + `main/` submodule directory)
- Source: addons/html_editor/controllers/ — `main.py` (843), `svg_utils.py` (100) (the two Python files the unit scaffold names)
- Status: complete — every Python class, module function and `@route` is ported; the `todo!()` seams are the cross-crate/missing-dependency ones listed below
## Ported
- `main.rs` (entry): the module constants (`DEFAULT_LIBRARY_ENDPOINT`, `DEFAULT_OLG_ENDPOINT`,
  `DEFAULT_OTS_ENDPOINT`, `API_WEBSITE_IMAGES_URL`, the three animation regexes), the
  `HTML_Editor` controller — `replace_animation_duration` in full, and all 17 endpoints
  (`remove`, `get_image_info`, `add_data`, `add_url`, `modify_image`,
  `save_library_media`, `shape`, `image_shape`, `image_shape_url`, `generate_text`,
  `google_translate`, `get_ice_servers`, `bus_broadcast`,
  `link_preview_metadata`, `link_preview_metadata_internal`, `media_library_search`,
  `icons_search`) with their cores (`remove_core`, `get_image_info_core` +
  `_get_attachment_by_url`/`_extract_attachment_info`, `prepare_attachment_url`,
  `get_attachment_src`, `get_or_create_modified_attachment`,
  `link_preview_metadata_core`, `_clean_context`), the `make_route`/`endpoint_of!`
  route plumbing (bus-ctl-home shape) and `defs()` listing the routes in the Python
  decorator order. Tests: route metadata vs the decorators (type/auth/methods/website/
  readonly + full path order), `replace_animation_duration` against values produced by
  running the Python source (5 cases incl. the bare-`<svg>` no-match case), the
  `<model>` path-arg id extraction and the `Domain.OR` normalization.
- `main/media.rs`: `SUPPORTED_IMAGE_MIMETYPES` (local copy — see For the integrator),
  `get_existing_attachment` (the falsy-`res_id` → 0 default, the `raw` pop, the url /
  checksum branch and the domain leaves), `attachment_create` (the `.bmp` strip, the
  name-from-url fallback, the `int(res_id)` normalization, the data/url payload, the
  `requests.head` mimetype gate, the UserError, the `_can_bypass_rights_on_media_dialog`
  bypass with the sudo create + `generate_access_token` and the portal
  `max_portal_file_size` / image-only AccessErrors), the `ret_value/ret_object/
  ret_records` dynamic-call helpers. Tests: UserError without data/url, the name and
  res_id normalizations (incl. the `int("x")` ValueError), the short-circuits of
  `get_existing_attachment` and its searches on a null-cursor fixture ir.attachment.
- `main/svg_utils.rs`: `get_shape_svg` (`file_open` + the NotFound of the Python
  source), `update_svg_colors` (the `c1`-`c5` keys, the hex/rgba validation, the
  `o-color-*` bundle seam, the html_escape of the color, the default-palette mapping,
  the case-insensitive alternation regex and the `subber`), `make_shaped_image` (webp/
  PIL sizes, the `data-aspect-ratio-crop` `.//svg:image` xpath and attrib updates, the
  forced-size height recomputation, the pretty serialization, the `image_data_uri`
  injection). Tests: explicit color replacement + option passthrough, the BadRequest of
  an injected color, the NotFound of an unknown shape.
- `main/url_utils.rs`: the `urllib.parse` subset — `urlsplit`, `urlparse_path` and
  `urljoin` (CPython's parse.py algorithm: `uses_relative`/`uses_netloc`, the protocol
  relative form, the base-directory merge with the interior-empty filter, the
  dot-segment resolution, `urlunsplit`'s forced leading slash). Tests: 11 urljoin
  cases and 6 path cases with values produced by the Python stdlib.
- `main/http_client.rs`: the `requests` seam — `HttpResponse` (status, headers,
  content, `header()`, `json()`, `raise_for_status()`), `CODES_OK` and the
  `head/get/post` functions (todo! bodies).
## Not ported (todo!() in code)
- `main.py:112` `requests.head` / `main.py:552,666` `requests.get` / `main.py:546,826`
  `requests.post` — no HTTP client crate in the addon's Cargo.toml (`main/http_client.rs`).
- `main.py:371,470,515` `base64.b64decode` — `base64` crate missing from the addon Cargo.toml.
- `main.py:381` `str(uuid.uuid4())[:6]` — `uuid` crate missing from the addon Cargo.toml.
- `main.py:688,712` `iap_tools.iap_jsonrpc` — the iap crate (unit iap-tls-iap_tools)
  is not a dependency of odoo_addon_html_editor.
- `main.py:753,776` `mail.tools.link_preview.get_link_preview_from_url` — the mail
  crate (unit mail-tls-link_preview) is not a dependency of odoo_addon_html_editor.
- `main.py:842` `tools.search_icons` — same crate, other unit (html_editor-tls-tools),
  not compiled into this unit crate.
- `main.py:841` `web.icons.ICONS[name]['has_fill']` — unit web-tls-icons.
- `svg_utils.py:43` `env['ir.qweb']._get_asset_bundle(bundle).css().index_content` —
  the assets bundle object graph needs the assets protocol (unit base-assets), the
  same seam as bus-ctl-home's `bundle_js`.
## Dropped (no Rust equivalent needed)
- `contextlib.suppress(NotFound, MissingError)` — the error-kind match of the port
  (`http_status() == 404`), the NotFound and MissingError types collapse into one
  `OdooError::missing` variant.
- `slug = request.env['ir.http']._slug` / `unslug = ..._unslug` (bound-method local
  variables) — straight dynamic calls.
- the `requests.codes.ok` attribute access — the `CODES_OK` constant.
## Deviations from the Python behaviour
- `filter_kwargs` per route: the accepted-parameter lists mirror the Python method
  signatures (a `**kwargs` method keeps everything); a missing required parameter is
  the internal error of the port (the `TypeError` semantics).
- The werkzeug `BadRequest` (HTTP 400) travels as a `UserError` (HTTP 422) — the port
  has no 400 variant (the same gap as `facade.abort`, unit http-core); the message is
  the werkzeug one. The `NotFound` of `shape`/`get_shape_svg`/`image_shape_url` is the
  `OdooError::missing` with the werkzeug 404 text.
- `get_existing_attachment`'s dict keys drive the search domain; the port preserves the
  insertion order through `Object` (IndexMap) like the Python dict.
- `str.isnumeric()` of `link_preview_metadata_internal` is the ASCII-digit test (the
  record ids are ASCII; Python also accepts unicode digits).
- `remove`'s `removal_blocked_by` dict has int keys in Python; the port uses the
  decimal string keys (what the JSON layer produces anyway).
- `get_shape_svg`'s FileNotFoundError detection sniffs the ported `file_open` messages
  ("File not found" and the OS "os error 2/3" of the open itself, since the ported
  `file_path` resolves candidate paths without an existence check); other errors
  propagate.
- The shape fallback condition reads `attachment.url` as a string; a falsy/non-string
  url where Python would raise an `AttributeError` falls through to the fallback
  search instead (main.py:587).
- `link_preview_metadata_internal` catches the port's MissingError kind for the
  `except MissingError` branch; a ported `NotFound` is indistinguishable from it (in
  Python a NotFound would propagate — nothing in this handler raises one).
- `except requests.RequestException` of `generate_text`/`google_translate` maps every
  error of the `iap_jsonrpc` seam onto the unreachable-service UserError; the seam
  cannot separate RequestException from the iap protocol errors yet (integrator).
- `except (ValueError, UserError)` of `add_data` also catches the port's internal
  errors (the ValueError stand-in) so a PIL-rejected image returns the error dict
  like Python.
- `str(float)` of the animation durations goes through `Value::from(f64).to_string()`
  (the Python float repr shapes, e.g. `2.0`, `0.8333333333333334`).
- The `$` of `CSS_ANIMATION_RULE_REGEX`'s separator group matches only the haystack
  end (Python's `$` also matches before a trailing newline).
- `urljoin` keeps the `;` path parameters inside the path (Odoo routes never carry
  them) and returns any scheme outside `uses_relative` unchanged, like Python.
- `media_library_search` treats a missing `content-type` response header as a
  non-JSON answer (Python's `response.headers['content-type']` would KeyError).
- `bus_broadcast`'s `request.db` of a request without a database travels as `False`
  in the channel (the same shape the tools unit uses).
- `shape`'s `update_svg_colors` runs after the whole XML tree work in
  `make_shaped_image` (the XML nodes are not `Send` and must not live across an
  `await`); the behaviour is unchanged.
## Dependencies added
- none (the unit compiles with the crate's existing dependencies: `odoo`,
  `odoo-tools`, `odoo-orm`, `odoo-http`, `serde_json`, `chrono`, `regex`).
- Missing (NOT added, listed for the integrator): `base64 = { workspace = true }` and
  `uuid = { workspace = true }` (both already in `[workspace.dependencies]`), an HTTP
  client (`reqwest = { workspace = true }`, used the same way by the mail crate), and
  the crate dependencies `odoo_addon_iap` / `odoo_addon_mail` for the two tool seams.
## For the integrator
- Replace the local `SUPPORTED_IMAGE_MIMETYPES` copy in `main/media.rs` with
  `use crate::models::diff_utils::ir_attachment::SUPPORTED_IMAGE_MIMETYPES;` (the
  models unit owns the constant; the data is identical).
- Fill the seams of `main/http_client.rs` onto `reqwest` and `main.rs`
  `b64decode`/`uuid4_str_prefix` once the dependencies above are added; then the
  `attachment_create` url branch, `save_library_media`, `image_shape_url`,
  `media_library_search` light up.
- Wire `iap_jsonrpc` to `odoo_addon_iap`'s `iap_tools::iap_jsonrpc` (adapt the async
  signature) and `get_link_preview_from_url` to
  `odoo_addon_mail::tools::link_preview::get_link_preview_from_url(url, None)`; decide
  then which of its errors are `requests.RequestException` (the unreachable-service
  UserError of `generate_text`/`google_translate`).
- Wire `search_icons` to `crate::tools::search_icons` and `icon_has_fill` to
  `odoo_addon_web::icons::ICONS` (unit web-tls-icons).
- Fill `asset_css_index_content` (svg_utils.rs) once the assets bundle crosses dynamic
  calls (the bus-ctl-home `bundle_js` seam decides the token convention).
- Record args crossing dynamic calls follow the `[model_name, id]` convention:
  `ir.http._slug` (save_library_media), `ir.binary._get_image_stream_from`
  (image_shape). The `<model("ir.attachment"):attachment>` path argument is accepted
  as an id (`ModelConverter.to_python`, unit base-ir-http) or the `[model, id]` pair —
  `path_record_id` handles both.
- The jsonrpc handlers read the path parameters from `args.path` with an
  `args.kwargs` fallback (`route_param`); if the dispatcher ends up merging
  everything into params, only that helper needs to change.
- `Exception` handling of `link_preview_metadata_internal` keys on
  `exception_type() == "MissingError"`; keep that name when the error taxonomy moves.
- Tests do not cover PostgreSQL paths (view blocking of `remove`, the
  `_filtered_access` results, the real search results); the null-cursor fixtures
  cover the control flow only.
