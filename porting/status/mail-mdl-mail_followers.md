# mail-mdl-mail_followers
- Crate: odoo-addon-mail (`crates/addons/mail/src/models/mail_followers.rs` + `mail_followers/`)
- Source: mail/models: mail_followers.py (535), mail_gateway_allowed.py (49), mail_ice_server.py (54), mail_link_preview.py (132)
- Status: partial (all model descriptions, fields and the DB-side method bodies are ported; 4 bodies remain `todo!()` pending the mail tools and 2 workspace crates)

## Ported
- mail_followers.rs: unit entry — module doc, `#[path]` submodules, the dynamic-call plumbing (`ids_of_value`, `ret_value`), `defs()` in Python file order, defs test.
- mail_followers/followers.rs: `MailFollowers` (`mail.followers`) ModelDef — meta (name, `_description`, the `models.Constraint` `_mail_followers_res_partner_res_model_id_uniq`), the 7 fields (res_model, res_id `Many2oneReference(model_field='res_model')`, partner_id, subtype_ids, the three related fields), method registrations, `_compute_display_name` (`@api.depends("partner_id")`, the sudo partner read), `_store_follower_fields` (signature kept, body `todo!()`), meta/fields/methods tests.
- mail_followers/recipients.rs: `_get_mail_doc_to_followers` (`@api.model`, verbatim SQL over mail_mail_res_partner_rel / cc_rel, set-dedup per `(model, doc_id)`), `_get_recipient_data` (the three SQL branches verbatim, the res_ids flattening of the simplified query, the shared row-processing loop with `res.groups.all_implied_ids` closure and the `type` derivation), `records_of_value` + tests.
- mail_followers/subscription.rs: `_get_subscription_data` (ORM `Query`/`TableSQL` build, LEFT JOIN on `mail_followers_mail_message_subtype_rel`, array_agg/groupby, optional partner_share/active columns), `_insert_followers` (sudo+context create/write of followers), `_add_default_followers` (`default_subtypes` dynamic call, the customer search, p_stypes), `_add_followers` (check_existing over `_get_subscription_data`, `force` unlink, the new/update dicts with `Command.set/link/unlink` literals), pair/key decode helpers + tests.
- mail_followers/mail_gateway_allowed.rs: `MailGatewayAllowed` (`mail.gateway.allowed`) ModelDef (email, email_normalized compute/store/index), `_compute_email_normalized` (`tools.email_normalize`, default `strict=True` via `odoo_tools::mail::email_normalize`), `get_empty_list_help` (`@api.model`, the loop parameters through `ir.config_parameter.sudo().get_int`, formatted help), tests.
- mail_followers/mail_ice_server.rs: `MailIceServer` (`mail.ice.server`) ModelDef (selection server_type with default, uri, username, credential, `_rec_name = "uri"`), `_get_local_ice_servers` (sudo search limit 5, the `urls`/`username`/`credential` dicts), `_get_ice_servers` (body `todo!()`), tests.
- mail_followers/mail_link_preview.rs: `MailLinkPreview` (`mail.link.preview`, `_inherit = ["bus.listener.mixin"]`) ModelDef (all 10 fields incl. the indexed `create_date` redeclaration and the group-limited one2many, the `models.UniqueIndex` `_unique_source_url`), `_create_from_message_and_notify` (`@api.model`; the whole DB flow ported: existing message-link-preview reuse, sequence writes, the >4 break, create of link previews and message link previews, the stale `_unlink_and_notify`; 3 call sites `todo!()`), `_is_link_preview_enabled`, `_is_domain_thottled` (body `todo!()`), `_search_or_create_from_url`, `_store_link_preview_fields` (body `todo!()`), the `ignore_pattern` helper + tests.

## Not ported (todo!() in code)
- `_store_follower_fields` — needs `mail.tools.discuss.Store.FieldList` (mail_followers.py:530); the `res` parameter is typed `Value` until the Store tool exists.
- `_get_ice_servers` — needs `mail.tools.discuss.get_twilio_credentials` (mail tools unit) and an HTTP client for `requests.post` (`reqwest` is in `[workspace.dependencies]`, not in the unit crate) (mail_ice_server.py:39).
- `message_urls` (helper of `_create_from_message_and_notify`) — `html.fromstring(message.body).xpath("//a[not(@data-oe-model)]/@href")` needs an HTML/XPath parser (lxml; `scraper`/`sxd-xpath` are in the workspace, not in the unit crate) (mail_link_preview.py:42).
- `get_link_preview_from_url` (helper) — uses `mail.tools.link_preview.get_link_preview_from_url` (mail tools unit) (mail_link_preview.py:71).
- `Store(bus_channel=message).add(message, "_store_message_link_previews_fields")` — tail call of `_create_from_message_and_notify`, needs the `Store` tool (mail_link_preview.py:101).
- `_is_domain_thottled` — `urllib.parse.urlparse(url).netloc` needs the `url` crate (in `[workspace.dependencies]`, not in the unit crate) (mail_link_preview.py:109).
- `_store_link_preview_fields` — needs `mail.tools.discuss.Store.FieldList` (mail_link_preview.py:130).

## Dropped (no Rust equivalent needed)
- `requests.Session()` creation in `_create_from_message_and_notify` — goes together with the link-preview tool call (the session only feeds it); the tools function can take it back when ported.
- `markupsafe.Markup` in `get_empty_list_help` — the port returns the plain HTML string.
- The module logger of mail_ice_server (`_logger`) — its only use is inside the not-ported `_get_ice_servers`.
- `OrderedSet` from `odoo.tools.misc` — emulated with a first-seen-order `Vec` (used only for the URL list and the partner dedup).

## Deviations from the Python behaviour
- Python dicts keyed by tuples or ints become `Value::Object`s with string keys: `_get_mail_doc_to_followers` keys entries by `"{model},{doc_id}"`; `_get_recipient_data` keys by `"{res_id}"` and `"{partner_id}"`; the `_add_followers`/`_add_default_followers` pair is a `(new, update)` tuple of such objects; the `subtypes` parameter expects the same `"{partner_id}"` keys.
- Python `set` values: the follower-data `groups` entry is a list; the partner iteration of `_add_followers` keeps first-seen order where Python iterates an unordered set.
- The `records` argument of `_get_recipient_data` travels through the dynamic call as a `(model_name, [ids])` tuple (`Value::Tuple`), `False` for an empty or absent recordset — a `Value` cannot carry a recordset (contract §14); truthiness and the falsy `[0]` key behaviour are preserved.
- `SQL(..., to_flush=self._fields['subtype_ids'])` of `_get_subscription_data`: the port's `SQL` carries no flush metadata (odoo-tools sql.rs), so `subtype_ids` is flushed explicitly before the join.
- `%`-substitution of `get_empty_list_help` rewritten as `format!` (porting guide §5); `_(...)` messages kept as English text.
- ORM commands are written as the guide's array literals: `Command.set(sids)` → `[6, false, sids]`, `Command.link(sid)` → `[4, sid]`, `Command.unlink(sid)` → `[3, sid]`.
- `_compute_email_normalized` writes `False` where Python assigns `tools.email_normalize`'s `None` to the Char field.

## Dependencies added
- None (regex / chrono / serde_json were already listed by the unit crate). For the integrator: finishing the todos needs `url` (`_is_domain_thottled`), an HTML/XPath parser such as `scraper` or `sxd-xpath` (`message_urls`) and `reqwest` (`_get_ice_servers`) — all three are in `[workspace.dependencies]`, none is in the unit crate's generated Cargo.toml.

## For the integrator
- The `Store` tool (`mail/tools/discuss.py`) and the link-preview tool (`mail/tools/link_preview.py`) are units `mail-tls-discuss` and `mail-tls-link_preview` (planned 2026-12-23). When they land: keep the `res` parameter of `_store_follower_fields` / `_store_link_preview_fields` (and the helpers of mail_link_preview.rs) as a `Value` (the field list travels with its `to_value` / `from_value`), and replace the three helper `todo!()`s in mail_link_preview.rs (`message_urls`, `get_link_preview_from_url`, the tail `Store` call) and the whole-body `todo!()` of `_get_ice_servers` (mail_ice_server.rs) — the local fallback `_get_local_ice_servers` is already complete.
- The mail.thread units calling `_get_recipient_data` must encode `records` as `(model_name, [ids])` (see `records_of_value` in recipients.rs) and read the returned `Value::Object` with stringified res_id keys.
- The mail.mail unit consuming `_get_mail_doc_to_followers` must read the `"{model},{doc_id}"` keys.
- `mail.link.preview` extends `bus.listener.mixin` (ported by unit mail-mdl-res_role); `mail.message.link.preview` (comodel of `message_link_preview_ids`, target of `_unlink_and_notify`) is unit mail-mdl-mail_message_link_preview — the calls to it here are dynamic and need that unit at run time.
- `mail.followers` is referenced by `mail.thread.message_follower_ids` (unit mail-mdl-mail_thread) and `_insert_followers` is called from mail_thread.py:366, 4936, 4941, 5097 — all dynamic, no action needed.
