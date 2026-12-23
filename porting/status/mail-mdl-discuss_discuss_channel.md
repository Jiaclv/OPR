# mail-mdl-discuss_discuss_channel
- Crate: odoo_addon_mail (`crates/addons/mail/src/models/discuss_discuss_channel.rs`)
- Source: addons/mail/models/discuss/discuss_channel.py L1-82 (module constants and
  the four channel predicates, `avatar_initials`) plus the class head of
  `DiscussChannel` (L85-195): meta attributes, class attributes, all 37 fields and
  the SQL constraints / unique index
- Status: complete

## Ported
- discuss_discuss_channel.rs: `group_avatar` (`GROUP_AVATAR`), `avatar_initials`
  (pure, with tests), `is_channel` / `is_videocall` / `is_meeting` /
  `is_channel_or_group` (async predicates over `&Records`, with tests), the
  `DiscussChannel` struct with `ModelMeta::new("discuss.channel").description(...)`
  and `inherit = ["mail.thread", "bus.sync.mixin"]`, the class attributes
  `_mail_flat_thread = False` / `_mail_post_access = "read"` /
  `_mail_message_reaction_access = "read"` / `MAX_BOUNCE_LIMIT = 10` as associated
  constants (the `mail_thread.rs` convention), all fields in the Python order
  (`name` … `channel_name_member_ids`, including the two computed one2many with an
  empty inverse name, the `image_128`/`avatar_128` images with their
  `max_width`/`max_height`, the selection fields, `uuid` with the
  `_generate_random_token` default and `last_interest_dt` with the
  one-second-in-the-past lambda default as a closure) and the SQL objects:
  6 `SqlConstraint`s + the `member_indices_unique` unique index
  (`TableObject::unique_index`), named like Python's `__set_name__` (leading
  underscore stripped).
- The `methods()` of the class head stays empty: every `def` of the Python class
  lies after line 95 and is registered by discuss_discuss_channel_2 (and later by
  discuss_discuss_channel_3).

## Not ported (todo!() in code)
- none.

## Dropped (no Rust equivalent needed)
- The Python imports of L1-23 — owned by the units of the tools they use.

## Deviations from the Python behaviour
- none beyond the associated-constant stand-ins for the class attributes (the
  `mail_thread.rs` convention; the integrator may move them onto the composed
  class when a `ModelMeta` slot exists).

## Dependencies added
- none.

## For the integrator
- `_generate_random_token` (discuss_channel.py:96, the default of `uuid`) is
  registered by unit mail-mdl-discuss_discuss_channel_2 and currently `todo!()`s
  for the missing `rand` crate — see that unit's status file.
- `GROUP_AVATAR` / `avatar_initials` / `is_channel` / `is_videocall` / `is_meeting`
  / `is_channel_or_group` are transcribed (with INTEGRATION notes) in
  discuss_discuss_channel_2's `computes.rs` / `shared.rs`; replace the copies with
  `crate::models::discuss_discuss_channel::{...}` when the units merge.
