# mail-mdl-mail_thread
- Crate: odoo_addon_mail (`crates/addons/mail/src/models/mail_thread.rs`)
- Source: addons/mail/models/mail_thread.py L1-73 (module constants) and L76-183
  (class head of `MailThread`: meta, class attributes, all fields)
- Status: complete

## Ported
- mail_thread.rs: `MAX_DIRECT_PUSH`, `BAD_CONTENT_TYPES` (module constants),
  the `_Attachment` namedtuple (a plain `pub struct Attachment`), and the
  `MailThread` (`mail.thread`) `ModelDef`: `ModelMeta::new("mail.thread")
  .abstract_()` with `_inherit = ['bus.listener.mixin', 'mail.track.mixin']`
  (the `_name`-plus-`_inherit` redefinition case) and the 10 fields of
  mail_thread.py:155-183 in file order (`message_is_follower`,
  `message_follower_ids`, `message_partner_ids`, `message_ids`, `has_message`,
  `message_needaction`, `message_needaction_counter`, `message_has_error`,
  `message_has_error_counter`, `message_attachment_count`), with compute /
  inverse / search / groups / help / store / domain / bypass_search_access as
  in the Python. No methods (every `def` of the class lies after line 183; they
  are registered by the later units of the file). Tests: meta + class
  attributes, field order and parameters (incl. the constant domain of the
  `message_ids` lambda and the two `base.group_user` fields), module constants,
  `defs()` order.

## Not ported (todo!() in code)
- none.

## Dropped (no Rust equivalent needed)
- the `encodings.aliases.aliases['cp_850'] = 'cp850'` monkey-patch
  (mail_thread.py:69-73) — Python import machinery; in Rust the decode step of
  the email parser owns the alias tables.
- `from __future__ import annotations` and the `typing.TYPE_CHECKING` imports —
  type-hint plumbing.

## Deviations from the Python behaviour
- The class attributes `_mail_flat_thread = True`, `_mail_thread_customer =
  False`, `_mail_post_access = 'write'`, `_primary_email = 'email'` and
  `_CUSTOMER_HEADERS_LIMIT_COUNT = 50` have no `ModelMeta` slot yet; they are
  kept as associated constants of the `MailThread` struct (`MAIL_FLAT_THREAD`,
  `MAIL_THREAD_CUSTOMER`, `MAIL_POST_ACCESS`, `PRIMARY_EMAIL`,
  `CUSTOMER_HEADERS_LIMIT_COUNT`). The integrator should either move them onto
  `ModelMeta`/`ModelClass` (like `_mail_post_access` readers need them
  dynamically) or keep reading the constants.
- `_Attachment = namedtuple(...)` becomes a plain struct `Attachment { fname,
  content, info }` (the `Value` content/info fields keep it dynamic); the
  later units that construct it (`_message_parse_extract_payload`) cannot name
  this unit's type across unit crates — they carry their own copy until
  integration.
- `message_partner_ids` (many2many without explicit relation) is declared with
  empty relation/columns — the registry setup computes them per concrete model,
  as Python does (`_setup_relational` naming rules).

## Dependencies added
- none.

## For the integrator
- Nothing. The `mail.thread` methods arrive with `mail_thread_2` …
  `mail_thread_5`; `src/models.rs` already calls `mail_thread::defs()`.
