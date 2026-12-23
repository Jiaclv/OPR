# mail-mdl-mail_thread_5
- Crate: odoo_addon_mail (`crates/addons/mail/src/models/mail_thread_5.rs` + `mail_thread_5/` submodule directory)
- Source: addons/mail/models/mail_thread.py L4521-5487 (file end), methods part — the 32
  methods of `mail.thread` whose `def` lies in L4521-5486 (the class head is unit
  mail-mdl-mail_thread, L76-1576 mail-mdl-mail_thread_2, L1578-4519 mail_thread_3/_4)
- Status: complete — every one of the 32 methods is registered with a ported body;
  the gaps are the todo!() seams listed below (the HMAC-SHA1 dependency and the
  `mail.tools.discuss::Store` port)

## Ported
- mail_thread_5.rs: the pure-extension `ModelDef` (`ModelMeta::extending(&["mail.thread"])`)
  registering the 32 methods in Python file order, with their decorators
  (`@api.model` on `_encode_link` / `_get_model_description` / `_web_push_truncate_payload` /
  `_get_allowed_access_params`, `@api.readonly` on `message_get_followers`).
- mail_thread_5/shared.rs: the `Value`-boundary plumbing (ids conventions, the
  `[model_name, [ids]]` pair for recordsets of an unknown model, `message_of`,
  `or_value`, the ordered-set helpers, `py_records_eq`, the local `SHARE_DOMAIN`
  builder, `domain_value`, the sorted `url_encode` of werkzeug with
  `quote_plus` values).
- mail_thread_5/notify.rs (mail_thread.py:4521-4803): `_notify_get_recipients_groups_fillup`
  (the seven setdefaults + button_access), `_notify_get_recipients_classify`
  (sanitation warning, per-group classification, first-match break, empty-group
  filter), `_notify_get_recipients_for_extra_notifications` (author/notinbox
  exclusion by message type), `_notify_get_action_link` (base links, token for
  non-view links, base url), `_encode_link` (secret/token building; the HMAC is
  a todo seam), `_get_action_link_params` (the accepted-kwargs filter and the
  controller/pop-model branches), `_get_model_description` (lang guard + display
  name), `_notify_thread_with_out_of_office` (the whole flow: transient/type
  guards, real author, internal-uid scan, additional users, the -4d partner/email
  domain, per-user qweb rendering and message_post accumulation) and
  `_notify_thread_with_out_of_office_get_additional_users` (user_id responsible +
  parent author).
- mail_thread_5/web_push.rs (:4805-4876): `_web_push_truncate_payload` (the
  ensure_ascii payload length, the body slice, the try/except decode with
  CPython error positions) and `_truncate_payload_get_max_payload_length`,
  with the `mail.tools.web_push` constants (4096/86/17 → 3993). The
  `json.loads('"..."')` fallback is reimplemented in `py_json_decode_string_body`
  with CPython's `JSONDecodeError.pos` semantics (verified against CPython:
  `Invalid \uXXXX escape` at the `u` position, `Invalid \escape` at the
  backslash position; the docstring examples "A very " and "B" are tests).
- mail_thread_5/subscribe.rs (:4882-5106): `message_update_siblings_subscription`
  (subtype relation field, siblings search, subscribe/unsubscribe dispatch),
  `message_subscribe` (adding_current, public-user guard, read/write access with
  the AccessError → False branch, active-partner filter),
  `_message_subscribe` (the per-partner subtypes dict keyed by the decimal id
  strings, skip/replace policy), `message_unsubscribe` (current-user-only
  unsubscription without the write check, internal-user guard),
  `_message_auto_subscribe_followers` (user_id + comodel + tracking guard, the
  optimistic read with the bare-except fall-through, the `user != self.env.user`
  env-aware comparison), `_message_auto_subscribe_notify` (registry.ready and
  install_demo guards, per-record rendering values, `_replace_local_links`,
  `message_notify`) and `_message_auto_subscribe` (the
  `_get_auto_subscription_subtypes` 5-tuple, updated_relation sets, subscription
  data rows, parent/child subtype mapping, internal-subtype removal for shared
  partners, the notify_data (template, lang) buckets, `_insert_followers` and
  the per-bucket notification with the lang context).
- mail_thread_5/store.rs (:5108-5117 and :5324-5449): `message_get_followers`,
  `_store_message_followers_fields` and `_store_thread_fields` keep their
  signature/docstrings, bodies `todo!()` for `mail.tools.discuss::Store` (the
  mail_message_2 convention); `_store_target` returns the `[id, "thread"]` pair
  (recordset → id, contract §14).
- mail_thread_5/thread_update.rs (:5149-5318): `message_change_thread` (access
  checks, message split generic/non-generic, msg_vals with the parent override,
  the same-model branch with `append_content_to_html` bodies, final sudo write),
  `_message_update_content` (strict guard, the full HTML "edited" span logic on
  the `odoo_tools::mail::Dom` port of lxml — xpath-equivalent span removal,
  target index by email_add_signature, tail/text spacing, SubElement span with
  the datetime stamp, tree serialization with tails — plus the plain-text
  branch, attachment add/remove with `_delete_and_notify` /
  `_process_attachments_for_post`, partner ids, subject, message write,
  `_filter_empty` → `_clean_empty_message`, scheduled_date branches, translation
  discard), `_clean_empty_message` and the no-op `_store_message_update_extra_fields`.
- mail_thread_5/security.rs (:5437-5487): `_get_mail_thread_data_attachments`
  (id-desc search, the SVG/original_id dedup), `_get_allowed_message_params`,
  `_get_allowed_access_params`, `_get_thread_with_access` (invalid-kwargs
  warning, exists + allowed_company_ids has_access), `_get_customer_portal_message_types`,
  `_get_share_message_domain` (the SHARE_DOMAIN legacy value).
- Tests (23, all passing): the extension meta + the 32 method names/decorators
  in Python order; url_encode/quote_plus parity; `_store_target` pairs;
  the four security helpers and `_get_thread_with_access`; the followers API
  (`message_subscribe` guards, the `_insert_followers` hand-off with
  subtypes/policy/customer_ids, `message_unsubscribe` guard); the recipients
  groups (fillup defaults with setdefault semantics and the computed access
  link, classification of the user/email recipients, the group-func token
  contract and the predicate semantics, extra-notifications filtering); the
  web-push decode/truncate against CPython ground truth (error positions, the
  two docstring examples) and the registered method/limit.

## Not ported (todo!() in code)
- `_encode_link` — the token HMAC (mail_thread.py:4772,
  `hmac.new(secret, token, hashlib.sha1).hexdigest()`) was started before the
  `sha1` + `hmac` crates entered the mail addon dependency list (both are
  there since 2026-12-23). The seam is `notify::hmac_sha1_hex`.
- `message_get_followers` (mail_thread.py:5110), `_store_message_followers_fields`
  (:5138), `_store_thread_fields` (:5325) and the final bus broadcast of
  `_message_update_content` (:5294) — the bodies build the field list of
  `mail.tools.discuss.Store`, which has no Rust port yet (same seam as the
  ported `mail.message` store methods).

## Dropped (no Rust equivalent needed)
- The `@staticmethod` wrapper of `_truncate_payload_get_max_payload_length` —
  registered as a plain method that ignores `self` (the dynamic-call
  convention carries no implicit self argument for it).
- `if typing.TYPE_CHECKING` imports and annotations — type-hint plumbing.
- The `ast`/`lxml`/`email`/`hmac`/... module imports of mail_thread.py L1-54 —
  owned by the units of the tools they use.
- `'is_html_empty': is_html_empty` in the out-of-office qweb values — a
  callable cannot cross the `Value` boundary, and the shipped
  `message_notification_out_of_office` template does not read it.

## Deviations from the Python behaviour
- The recipients groups of `_notify_get_recipients_groups` cross the dynamic
  call as `[group_name, group_func, group_data]` triples where `group_func` is
  the group-name token (`"user"`, `"portal"`, `"follower"`, `"customer"`): the
  Python lambdas cannot cross a `Value` boundary. A group carrying another func
  raises an internal error naming the contract (`GroupFunc::of_value`).
- Recordsets travel through the dynamic calls as ids (contract §13/§14): the
  `thread` kwarg of `message._is_thread_message`, the `company`/`object` entries
  of the auto-subscribe rendering values, the `new_parent_message` argument (a
  mail.message id) and `new_thread` of `message_change_thread` (as the
  `[model_name, [ids]]` pair, since the receiver cannot know the model). The
  sudo flag of `_check_can_update_message_content(message.sudo())` does not
  cross either; the receiver browses with its own env.
- `_web_push_truncate_payload` returns the updated dict instead of mutating the
  caller's (dicts cannot be mutated in place through a dynamic call, like
  `_track_add_data_values`).
- A body truncated in the middle of a UTF-16 surrogate pair: Python decodes the
  lone surrogate; a Rust string cannot hold one, so the port treats it like a
  truncated `\uXXXX` escape and the fallback drops the incomplete escape (the
  result is a few bytes shorter, still within the payload limit).
- `escape(body)` of `_message_update_content` is not applied: the bodies that
  reach it are markupsafe `Markup` values (escape is the identity on them) and
  the port has no Markup marker — the body is parsed as the already-safe HTML
  it is (documented at the call site).
- The set differences of `_notify_get_recipients_for_extra_notifications` keep
  the insertion order of `recipients_data` (Python sets are unordered).
- Recordset comparisons (`user != self.env.user`, `parent_author != ooo_author`)
  compare model + env + ids like Python's recordset equality (`py_records_eq`):
  the sudo'd `user` never equals the plain `self.env.user`, so the
  `mail.message_user_assigned` template is always chosen, as in Python.
- The `SHARE_DOMAIN` of `_get_share_message_domain` is a local transcription of
  mail_message.py:33 until the units merge (the same convention
  mail_message_2/computes.rs uses); `url_encode`/`quote_plus` are local
  transcriptions of the werkzeug calls (same convention as the account QR
  hooks).
- The Python `udpated_fields` typo is kept only in the comment.

## Dependencies added
- none (`log` was already in the crate's dependency list and is used by the
  warnings; `mail-parser` is not used by this unit).

## For the integrator
- `sha1` and `hmac` are in `crates/addons/mail/Cargo.toml` (since 2026-12-23):
  regenerate the unit crate and replace `notify::hmac_sha1_hex` with
  `hex::encode(Hmac::<Sha1>::new_from_slice(secret)?.chain_update(token)?
  .finalize().into_bytes())` (`hex` is not a dependency of the crate: format
  the bytes with `format!("{:02x}")`, or add `hex = { workspace = true }`).
- Replace `shared::share_domain()` with `crate::models::mail_message::share_domain()`
  once the units merge (byte-identical three-condition builder).
- The `_notify_get_recipients_groups` of unit mail-mdl-mail_thread_4 must emit
  the group triples with the func carried as the group-name token
  (`"user"`/`"portal"`/`"follower"`/`"customer"`); `notify::groups_of_value` /
  `groups_to_value` are the shared shapes. A custom-group override will need a
  real callable representation in the `Value` boundary.
- The Store seams to fill when `mail/tools/discuss.py::Store` exists:
  `store::message_get_followers`, `store::_store_message_followers_fields`,
  `store::_store_thread_fields` and the tail of
  `thread_update::_message_update_content` (the parameters of each are already
  bound and documented).
- `recs.call` seams that need the other units/models at runtime (nothing to
  rewrite, they only need the targets to exist): `message_post`,
  `message_notify`, `_message_compute_real_author`,
  `_process_attachments_for_post`, `_check_can_update_message_content`
  (mail_thread_2), `_notify_get_recipients_groups` (mail_thread_4),
  `_message_auto_subscribe` (called from unit 2's create/write),
  `_insert_followers` / `_get_subscription_data` (mail.followers unit),
  `_get_auto_subscription_subtypes` (mail.message.subtype unit),
  `_update_message_scheduled_datetime` / `_send_message_notifications`
  (mail.message.schedule unit), `_delete_and_notify` (ir.attachment unit),
  `_unlink_and_notify` (mail.message.link.preview unit), `_filter_empty`
  (mail_message_2), `_is_public` / `_is_internal` (res.users), `get_str`
  (ir.config_parameter), `_render` (ir.qweb), `_replace_local_links`
  (mail.render.mixin), `_xmlid_to_res_id` (ir.model.data), `_get` (ir.model),
  plus the typed `check_access` / `has_access` / `exists` / `fetch` / `search`
  / `search_fetch` / `read_group`-free paths of the ORM.
