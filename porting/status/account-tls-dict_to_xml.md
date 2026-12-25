# account-tls-dict_to_xml
- Crate: crates/addons/account
- Source: addons/account/tools/dict_to_xml.py
- Status: complete
## Ported
- dict_to_xml.rs: `dict_to_xml` (dict_to_xml.py:5) with its keyword-only
  parameters as explicit arguments, `convert_tag_to_lxml_convention`
  (dict_to_xml.py:45), and the minimal owned element tree used instead of
  `lxml.etree`: `NsMap`, `Element` (`new`/`set`/`append`/`text_is_truthy`/
  `len`/`is_empty`/`tostring`) with lxml-like namespace declaration,
  prefix-resolution and escaping semantics. Text/attribute escaping is
  `quick-xml`'s (`minimal_escape` for the text, like lxml which leaves `>`
  unescaped; `escape` for the attribute values).
## Not ported (todo!() in code)
- (none)
## Dropped (no Rust equivalent needed)
- `from lxml import etree` — replaced by the in-file `Element` (odoo_tools's
  `XmlNode` is borrow-bound to its `XmlTree` and cannot be returned as a
  standalone element, which the Python function must do).
## Deviations from the Python behaviour
- The tests of `odoo/addons/account/tests/test_dict_to_xml.py` are ported
  verbatim; `assertXmlEqual` becomes a `tostring()` string comparison, and
  test_23's `etree.QName(..).namespace` checks compare the `{uri}` part of
  `Element.tag`.
- The `nsmap` type is a local `NsMap = Vec<(Option<String>, String)>` (the
  `None` prefix is the default namespace) because `indexmap::IndexMap` is not
  a dependency of this crate; dict merge/order semantics are reproduced.
- A `Value` object cannot hold the Python `None` key, so the default
  namespace cannot be expressed through the node's `_nsmap` key — callers
  needing it pass it via the `nsmap` argument (which accepts `None` keys).
  In the Python sources `_nsmap` is only used with plain prefixes
  (`{None: ...}` appears in the `nsmap` argument), so no call site is
  affected.
- Template values that are not dicts are treated as absent (Python would
  pass them on and fail later inside `dict.fromkeys`); no Odoo call site or
  test does that.
- Non-str truthy `_tag` values raise `OdooError::internal("TypeError: ...")`
  (Python fails later with a lxml TypeError); `ValueError`s of the Python
  (no tag / child not in template / too many `:` in a tag) become
  `OdooError::internal` with the same message text.
- `tostring()` is a minimal serializer written for this port (declaration of
  new namespaces on the element that introduces them, `{uri}local` names
  rendered with the in-scope prefix, default namespace never applied to
  attributes, lxml self-closing shape); the escaping itself is quick-xml's
  (`minimal_escape` / `escape`), so attribute values escape `'` where lxml
  leaves it, and text keeps `>` unescaped like lxml. Generated prefixes are
  `ns0`, `ns1`, ... per `tostring()` call.
## Dependencies added
- none (quick-xml 0.37 and odoo-tools's `remove_control_characters` are
  already in the crate's Cargo.toml / the workspace list).
## For the integrator
- **The generated unit crate did not compile as generated**: the generator
  (`make_unit_crates.ps1`, `Unit-Module-Lines`) writes the same `$levels = 5`
  `#[path]` inside the inline `pub mod tools { }` wrapper, but a `#[path]`
  there resolves relative to `src/tools/`, so it needs one more `../`. The
  four `porting/tmp/units/<unit>/src/lib.rs` of this task were hand-fixed
  (5 → 6 `../`); the generator should emit `levels + 1` for the tools wrapper.
- The EDI/`_get_invoice_reference` style callers (e.g. account_move_4,
  account_edi) can call
  `crate::tools::dict_to_xml::dict_to_xml(&node, &nsmap,
  template.as_ref(), render_empty_nodes, tag, path)`.
- `Element::tostring()` exists for callers that the Python code sends to
  `etree.tostring`; a `tostring(pretty_print=True)` equivalent is not
  provided (not needed by the account sources).
## Verification
- `u.cmd account-tls-dict_to_xml check` — zero errors, zero warnings.
- `u.cmd account-tls-dict_to_xml test` — 20 passed, 0 failed (the verbatim
  test_dict_to_xml.py vectors, plus the ValueError paths, the template `_tag`,
  control-character removal and the escaping).
## Integration pass (account-integration, 2026-12-23)
- The module is aggregated by `crate::tools` (`lib.rs` `pub mod tools;`).
