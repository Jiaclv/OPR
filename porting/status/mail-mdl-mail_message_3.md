# mail-mdl-mail_message_3
- Crate: odoo_addon_mail (`crates/addons/mail`)
- Source: `addons/mail/models/mail_message.py` line 1603
- Status: complete (nothing portable — the line is dropped, see Dropped)

## Ported
- `mail_message_3.rs`: the file header documents the Python line
  (`MailMessage._search_res_access.__override__ = False  # whitelist super()`)
  and why it has no Rust counterpart; `defs()` is empty (no model class and no
  method is defined in this range) and a test pins that.

## Not ported (todo!() in code)
- None.

## Dropped (no Rust equivalent needed)
- `MailMessage._search_res_access.__override__ = False` (mail_message.py:1603) —
  the `__override__` attribute whitelists the method for `super()` calls; the
  port's calling convention allows `MethodCtx::call_super` from every `Method`
  of a `MethodChain` (contract §5), so the whitelist is part of the convention
  itself. The `_search_res_access` method it decorates is registered by unit
  mail-mdl-mail_message_2.

## Deviations from the Python behaviour
- None beyond the drop above.

## Dependencies added
- None.

## For the integrator
- Nothing to change: the file is already wired into `models.rs`
  (`pub mod mail_message_3;` + `defs()`).
