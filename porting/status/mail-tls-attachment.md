# mail-tls-attachment
- Crate: odoo_addon_mail
- Source: addons/mail/tools/attachment.py
- Status: complete

## Ported
- tools/attachment.rs: `extract_attachment_ids_from_html` (the
  `/web/(?:content|image)/([0-9]+)` regex compiled once, the ids collected as
  a set) + 2 tests (content/image links collected and deduplicated, non
  attachment url shapes ignored).

## Not ported (todo!() in code)
- (none)

## Dropped (no Rust equivalent needed)
- (nothing — the 7-line Python file is fully covered)

## Deviations from the Python behaviour
- The Python `set` of `int` is a `BTreeSet<i64>` (deterministic order; the only
  caller, mail_mail.py:534, subtracts the browsed ids — order is irrelevant).
- `re.findall` → `Regex::captures_iter` (the same non-overlapping scan), and
  `int(link)` never fails since the capture group is `[0-9]+` — the
  `filter_map(parse.ok)` is unreachable in practice but keeps the Python
  fallibility honest.

## Dependencies added
- (none — regex already a dependency of the crate)

## For the integrator
- The generated unit crate `porting/tmp/units/mail-tls-attachment/src/lib.rs`
  had the nested-module path bug (five `../` inside `pub mod tools`); fixed to
  six `../` in that scratch lib.rs.
- `mail_mail.py:534` (`_send_prepare_body_html` or its neighbourhood, unit
  mail-mdl-mail_mail) calls this with the rendered body and gets a
  `BTreeSet<i64>` instead of the Python set of ints.
