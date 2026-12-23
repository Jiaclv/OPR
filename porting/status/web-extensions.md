# web-extensions
- Crate: odoo_addon_web (`crates/addons/web`, file `src/models/extensions.rs` + submodules in `src/models/extensions/`)
- Source: `addons/web/models/`: `ir_qweb_fields.py`, `base_document_layout.py`, `ir_attachment.py`, `ir_model.py`, `ir_ui_menu.py`, `ir_ui_view.py`, `res_partner.py`, `res_users.py`, `res_users_settings.py`, `res_users_settings_embedded_action.py`, `properties_base_definition.py`, `res_config_settings.py`
- Status: partial

## Ported
- `extensions.rs`: entry module; one submodule per Python file; `defs()` aggregates the 12 files' classes in Python order.
- `extensions/ir_qweb_fields.rs`: `IrQwebFieldImage` (`ir.qweb.field.image` extension, abstract) — `_get_src_urls`, `_get_srcset`, `record_to_html`; `IrQwebFieldImageUrl` (`ir.qweb.field.image_url`) — `_get_src_urls`. Helpers: `url_quote` (werkzeug/urllib.parse.quote port), `unique_hash` (sha512[:7], via `sha2`), `image_max_size`, `image_filename` (sanitization), `srcset_plan` (size selection of `_get_srcset`). Tests: filename sanitize, max_size, sha512 prefix, url_quote, srcset plan.
- `extensions/base_document_layout.rs`: `BaseDocumentLayout` (`base.document.layout`, TransientModel) — all 28 fields (related/computed/defaults; the `default=lambda self: self.env.company` is a `MethodSpec::Default` closure), `_default_report_footer`, `_compute_custom_colors`, `_compute_logo_colors`, `_compute_preview`, `_get_preview_template`, `_get_render_information`, the 4 onchanges, `extract_image_primary_secondary_colors` (early/invalid paths + the pure color-selection half in `primary_secondary_from_colors`), `document_layout_save`, `_get_asset_style`, `_get_css_for_preview` (early return ported), `_compute_empty_company_details` (html2plaintext). Tests: color selection (dominant/secondary/mitigation/filters), falsy/invalid logos (SVG, non-image, bad base64), constants.
- `extensions/ir_attachment.rs`: `IrAttachment` extension — `web_create_image_variants` (dynamic `create_unique`).
- `extensions/ir_model.rs`: `IrModel` extension — `display_name_for`, `_display_name_for`, `_is_valid_for_model_selector` (env lookup, `_is_internal` dynamic call, `has_access`, transient/abstract flags), `get_available_models` (registry iteration), `_get_definitions` (fields_get filters, `registry.field_inverses`, many2one_reference `model_field`, `models_meta().inherit_module`, description/order/parent_name/rec_name).
- `extensions/ir_ui_menu.rs`: `IrUiMenu` extension — `load_web_menus` (+ pure `build_web_menus` over the `load_menus` dict). Tests: root entry, app action inheritance, icon splitting, web_icon_data data-uri, the `\s/g` regex.
- `extensions/ir_ui_view.rs`: `IrUiView` extension — `get_view_info`, `_get_view_info`. Tests: exact `_get_view_info` dict; `get_view_info` end-to-end on a fixture registry (qweb excluded, multi_record defaults) — `fields_get` fed by a stub `ir.model.fields.get_field_selection`.
- `extensions/res_partner.rs`: `ResPartner` extension — `_build_vcard`, `_get_vcard_file` (signatures kept, see Not ported).
- `extensions/res_users.rs`: `ResUsers` extension — `name_search` (move-current-user-first reorder + limit fallback), `_on_webclient_bootstrap`, `_should_captcha_login` (via `odoo_http::root::request_opt()`), `SKIP_CAPTCHA_LOGIN` sentinel fn. Test: the reorder logic.
- `extensions/res_users_settings.rs`: `ResUsersSettings` extension — field `embedded_actions_config_ids`, `_format_settings` (super + conditional format), `get_embedded_actions_settings`, `set_embedded_actions_setting` (search/write/create, `'false'` joining).
- `extensions/res_users_settings_embedded_action.rs`: `ResUsersSettingsEmbeddedAction` (full model, 7 fields, SQL constraint) — `_check_embedded_actions_order`/`_visibility` constrains, `_check_embedded_actions_field_format` (+ pure `check_embedded_actions_value`), `_embedded_action_settings_format` (+ pure `parse_embedded_action_ids`). Tests: validation messages (exact), id parsing.
- `extensions/properties_base_definition.rs`: `PropertiesBaseDefinition` extension — `get_properties_base_definition` (try_model, check_access, properties-type check, dynamic `web_search_read`).
- `extensions/res_config_settings.rs`: `ResConfigSettings` extension — field `web_app_name`.

## Not ported (todo!() in code)
- `res_partner._build_vcard` — builds a `vobject.vCard` (third-party `vobject` Python module, no Rust equivalent) (`res_partner.py:43`)
- `res_partner._get_vcard_file` — serializes the vCard (same reason) (`res_partner.py:91`)
- `base_document_layout._default_company_details` — needs `nl2br_enclose` (unit base-ir-qweb-render) (`base_document_layout.py:36`)
- `base_document_layout.extract_image_primary_secondary_colors` — the image histogram (RGBA resize NEAREST + `getcolors`) needs the `image` crate as a direct dependency of the addon crate; the pure selection half before/after it is ported and tested (`base_document_layout.py:204`)
- `base_document_layout._get_css_for_preview` — scss compilation with `ScssStylesheetAsset` (unit base-assets); the empty-input path is ported (`base_document_layout.py:257`)

## Dropped (no Rust equivalent needed)
- `VBaseProxy` / `VCardContentsProxy` / `VComponentProxy` — Python `Proxy`/`ProxyAttr` facade machinery over `vobject` (res_partner.py:18-37)
- `export_string_translation=False` on the 7 fields of `res.users.settings.embedded.action` — the parameter is accepted by `FieldDef` (BASE_FIELD_PARAMETERS) but has no slot/builder to store it
- `config_parameter='web.web_app_name'` of `web_app_name` — no slot in `FieldDef`; res.config.settings' config-parameter sync cannot see it until a slot exists
- the `is_html_empty` function carried in `_get_render_information`'s template values — a callable cannot travel in a `Value`; the port's qweb engine resolves its helpers by name (only `company` and `preview_css` travel)

## Deviations from the Python behaviour
- The `record` parameter of `record_to_html` / `_get_src_urls` / `_get_srcset` is passed as a `[model_name, id]` reference and browsed inside (`record_arg`): a `Records` cannot travel through the calling convention (contract §14). The same convention carries the wizard/company into the preview template values.
- `res.users.name_search` limit-fallback calls the base `Records::name_search` instead of a second `super()` (the `MethodCtx` cannot re-run the next implementation with different arguments); any override of `name_search` between this class and BaseModel is skipped for that one fallback search.
- `SKIP_CAPTCHA_LOGIN = object()` is a marker value (`v!("SKIP_CAPTCHA_LOGIN")`) compared with Python equality instead of identity — see `extensions::res_users::SKIP_CAPTCHA_LOGIN()`.
- `load_web_menus` keys `web_menus` with the menu ids as strings (Python uses the int ids; the result is JSON-shaped anyway) and keeps the Python `re.sub(r'\s/g', ...)` quirk verbatim (whitespace followed by the literal `/g`).
- `_check_embedded_actions_field_format` keeps the Python quirk `if not value: return` — a falsy value stops validating the remaining records of the loop.
- `str.isdigit()` is ported as ASCII digits (the ids are ASCII; Python would also accept unicode digit characters).
- `Markup(' ').join(...)` of `_default_report_footer` and `Markup(css_code)` return plain strings (the port has no Markup type; the values are html).
- `extract_image_primary_secondary_colors` decodes base64 strings/binary with `Vec<u8>::from_value`; the white_threshold/mitigate parameters keep the Python defaults and semantics (i64 comparison for the threshold, u8 for the mitigation bands).
- `res_partner.rs` / `res_config_settings.rs` do not start with `use odoo::prelude::*;` — the files use nothing from it and the unused import would warn (rule deviation, noted here).
- the two async tests of `ir_ui_view.rs` use a local std-only `block_on` (the unit crate has no tokio/futures dependency; the futures under test never actually await).

## Dependencies added
- none by this unit (uses the crates already listed: `sha2` for the image cache-buster hash; `regex`, `chrono`, `odoo-tools`, `odoo-http`).

## For the integrator
- The ir.qweb engine (units base-ir-qweb / base-ir-qweb-2 / base-ir-qweb-render) must pass records to `record_to_html`, `_get_src_urls`, `_get_srcset` as `[model_name, id]` `Value` references, and the same shape for the `company`/`company_ids` entries of the preview template values (see the module doc of `base_document_layout.rs`).
- Add `image = { workspace = true }` to `crates/addons/web/Cargo.toml` to finish `extract_colors` (RGBA resize NEAREST + getcolors histogram), then remove the `todo!` in `extensions/base_document_layout.rs`.
- Port `nl2br_enclose` (base-ir-qweb-render) and `ScssStylesheetAsset.compile` (base-assets) to clear the other two `todo!`s of `base_document_layout.rs`.
- Runtime dependencies resolved dynamically (nothing to link, just must exist): `ir.qweb._post_processing_att`, `ir.qweb._render`, `ir.ui.view._render_template`, `ir.qweb.field.image._get_src_data_b64` (base chain), `ir.attachment.create_unique` (unit base-ir-attachment), `res.users._is_internal` (unit base-res-users), `Base.web_search_read` (unit web-base-1), `ir.ui.menu.load_menus` (unit base-ir-misc), `res.users.settings.embedded.action` comodel, `report.layout` comodel (unit base-ir-actions-report).
- `auth_signup` controllers should import the captcha sentinel as `extensions::res_users::SKIP_CAPTCHA_LOGIN()` when ported.
- `FieldDef` has no slot for `config_parameter` / `export_string_translation`; if the integrator wants them, add storage to `FieldDef` and re-declare on `web_app_name` and the 7 embedded-action fields.

## Integration pass (2026-12-23)
- `_default_company_details` uses the base crate's `nl2br_enclose`; the logo
  histogram of `extract_image_primary_secondary_colors` is built with the
  `image` crate (NEAREST resize to RGBA, deterministic histogram order) and
  feeds the ported selection half.
- `_get_css_for_preview` stays a `todo!`: the base crate's
  `StylesheetAsset::new` is `pub(crate)` (needs a public constructor or a
  free `compile_scss`).
- The vobject-based `res_partner` methods stay `todo!` (third-party, no Rust
  port; the vcard controller branch is wired on top of them).
