# mail-tls-parser
- Crate: odoo_addon_mail
- Source: addons/mail/tools/parser.py
- Status: complete

## Ported
- tools/parser.rs: `parse_res_ids` (the `is_list_of(res_ids, int)` check, the
  falsy passthrough, the literal-eval of the string form and the two
  `ValidationError`s with the same message), with the local helpers
  `is_list_of_int` (odoo/tools/misc.py `is_list_of` inlined) and
  `literal_to_value` (PyLiteral → Value) + 3 tests (passthrough values, string
  literals, validation errors).

## Not ported (todo!() in code)
- (none)

## Dropped (no Rust equivalent needed)
- The `env._(...)` translation call of the error message — the message stays in
  English `format!`, per the porting guide §5; `env` is kept in the signature
  (unused) for call-site fidelity.
- `raise ... from e` — `OdooError` carries no chained cause.

## Deviations from the Python behaviour
- `ast.literal_eval` is `odoo_tools::cloc::py_literal_eval` (the same
  patched-literal parser the port uses for manifests); only a `Value::Str`
  input is evaluated — Python would call `ast.literal_eval` on any non-list
  value and its `TypeError` lands in the same `except` → `ValidationError`,
  which the port produces directly.
- `is_list_of(res_ids, int)` accepts `Value::Bool` elements (`bool` is an `int`
  subclass in Python, so `[True]` passes there too).
- The literal-eval'd result maps to `Value` (`List`/`Set` → array, `Tuple` →
  tuple, dict keys that are not strings are skipped — `Value::Object` only
  carries string keys).

## Dependencies added
- (none — odoo-tools / odoo-orm already dependencies of the crate)

## For the integrator
- The generated unit crate `porting/tmp/units/mail-tls-parser/src/lib.rs` had the
  nested-module path bug (five `../` inside `pub mod tools`); fixed to six `../`
  in that scratch lib.rs.
- Callers (mail wizard units: mail_activity_schedule, mail_compose_message,
  mail_followers_edit) pass the `Value` and the `&Environment` and get the
  `Value` back (`to_ids()` when they need `Vec<i64>`).
