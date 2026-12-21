# tools-e
- Crate: odoo-tools (unit scratch crate `porting/tmp/units/tools-e`)
- Source: `odoo/tools/mail.py`, `odoo/tools/partner_identifiers.py`, `odoo/tools/partner_identifier_validation.py`, `odoo/tools/bank_account_number.py`, `odoo/tools/barcode.py`
- Status: complete (with the `todo!()` gaps listed below)

## Ported
- `partner_identifier_validation.rs`: all Odoo-side validators (`ae_tin_validate`, `nl_kvk_validate`, `nl_oin_validate`, the Peppol-prefix fallback of `sg_uen_validate`, `th_branch_code_validate`, `pk_cn_validate`, `validate_email`, `it_cuc_validate`) plus the preserved try/fallback structures of `sg_uen_validate`, `at_en_validate`, `at_steuernummer_validate`, `hr_en_validate`; `IdentifierValidationError` mirrors `stdnum.exceptions` (`InvalidFormat`/`InvalidChecksum`/`ValidationError`).
- `bank_account_number.rs`: `get_bban_from_iban`, `get_iban_part`, `validate_iban` (mod-97 accumulated digit by digit — mathematically identical to the Python big-int version), `validate_clabe`, `normalize_account_number`, `format_account_number`, the full IBAN template table.
- `barcode.rs`: `get_barcode_check_digit` (GTIN check digit), `check_barcode_encoding`, `get_barcode_font`/`_init_barcode` (partial, see below), `createBarcodeDrawing` is `todo!()`.
- `mail.rs` + submodules:
  - `mail/dom.rs`: private mutable HTML DOM (arena tree mirroring the lxml text/tail model) parsed with `scraper`/html5ever, serialized like the lxml HTML/XML serializer (`<br>` void elements, text/attr escaping, raw `script`/`style` text), plus `drop_tag`/`drop_tree`/`remove` with lxml semantics, html5ever→lxml compatibility shims (fragment `<html>` unwrapping, non-void self-closing tags rewritten `<span/>`→`<span></span>`, source attribute-order restoration — scraper sorts attributes alphabetically, lxml keeps source order).
  - `mail/parseaddr.rs`: character-by-character port of CPython's `email._parseaddr.AddrlistClass` + `getaddresses(fieldvalues, strict=False)` (the exact behavior mail.py relies on; validated against the odd-input cases of `test_email_split_tuples`).
  - `mail/cleaner.rs`: port of `lxml_html_clean.Cleaner` + the Odoo `_Cleaner` subclass on the private DOM (kill/remove/allow tags, safe_attrs, `on*` stripping, `_remove_javascript_link` with `unquote_plus`, CSS `expression()`/`@import`/sneaky-comment cleaning, conditional comments, `unsafe_attrs` stripping, `strip_classes`, `parse_style` with the style whitelist); lxml constants (`defs.tags`, `defs.safe_attrs`, `defs.block_tags`, `defs.link_attrs|{'xlink:href'}`) transcribed from lxml 5.3.1.
  - `mail.rs`: `getaddresses`, `tag_quote` (+`_tag_matching_regex_in_text` via `Dom::replace_leading_text_with_spans`), `fromstring`, `html_normalize`, `html_sanitize`, `lxml_remove_element_preserve_tail`, `validate_url`, `is_html_empty`, `html_keep_url`, `html_remove_links`, `html_remove_xpath` (with an XPath subset: `//tag`, `.//tag`, `tag`, `*`, `[@attr]`, `[@attr="v"]`, `hasclass('a','b')`; anything else is `todo!()`), `html_to_inner_content`, `create_link`, `html2plaintext`, `plaintext2html`, `append_content_to_html`, `prepend_html_content`, `generate_tracking_message_id`, `email_split(_tuples/_and_format/_and_normalize/_and_format_normalize)`, `email_normalize(_all)`, `_normalize_email`, `email_anonymize`, `email_domain_extract`, `email_domain_normalize`, `url_domain_extract`, `text_url_replace`, `email_escape_char`, `decode_message_header`, `formataddr` (IDNA via the `url` crate), `encapsulate_email`, `parse_contact_from_email`, `unfold_references`, the URL/email regex constants and compiled patterns.
- `partner_identifiers.rs`: `TIN_METADATA` (73 entries), `ADDITIONAL_IDENTIFIERS_METADATA` (63 entries), `ALL_IDENTIFIERS_METADATA`, `GLN_SHARED_VALS`, `TIN_CATEGORIES`/`INDIVIDUAL_CATEGORIES`/`COMPANY_CATEGORIES`, `get_tin_metadata_of_country`, `get_deduced_identifiers`, `get_prefixed_identifier`, `get_non_prefixed_identifier`, `is_identifier_void`, `normalize_identifier`, `validation_error_message`; `FR_AND_OVERSEAS_TERRITORIES`/`SEPA_COUNTRIES` replicated from `res_country.py`.

## Not ported (todo!() in code)
- `barcode.createBarcodeDrawing` — requires `reportlab` to render barcode images; no Rust equivalent (barcode.rs:38).
- `partner_identifiers` / `partner_identifier_validation` stdnum call sites — the validation algorithms are not in the Odoo source, so per instructions they are not invented; the countries/packages needing a Rust `stdnum` are:
  - `stdnum.ean` (GLN_SHARED_VALS → NZ_EN, EAN_GLN)
  - `stdnum.au.abn` (AU_ABN), `stdnum.au.acn` (AU_ACN: validate/is_valid/to_abn)
  - `stdnum.be.vat` (BE_EN), `stdnum.ch.uid` (CH_EN), `stdnum.dk.cvr` (DK_CVR)
  - `stdnum.ee.registrikood` (EE_EN), `stdnum.fi.ytunnus` (FI_EN)
  - `stdnum.fr.siren`/`stdnum.fr.siret` (FR_SIREN/FR_SIRET + `siret.to_siren`)
  - `stdnum.gb.vat` (GB_VAT), `stdnum.ie.pps` (IE_PPSN), `stdnum.jp.cn` (JP_EN)
  - `stdnum.lei` (LEI), `stdnum.lv.pvn` (LV_EN), `stdnum.ma.ice` (MA_ICE)
  - `stdnum.no.orgnr` (NO_EN), `stdnum.ro.cui` (RO_EN), `stdnum.se.orgnr` (SE_EN validate + format)
  - `stdnum.si.maticna` (SI_EN), `stdnum.sg.uen` (SG_UEN + sg_uen_validate happy path)
  - `stdnum.at.businessid`/`stdnum.at.uid` (at_en_validate), `stdnum.at.tin` compact/calc_check_digit (at_steuernummer_validate), `stdnum.hr.oib` (hr_en_validate)
- `mail.html_remove_xpath` — XPath expressions outside the supported subset (`//tag | .//tag | tag`, `*`, `[@attr]`, `[@attr="v"]`, `hasclass(...)`) are `todo!()` at the call site (the real callers only use `//tag`, `//b | //i | //*[hasclass(...)]`, `//*[@attr="v"]`, which are supported).

## Dropped (no Rust equivalent needed)
- `mail.py` `getaddresses` strict-mode wrapper (`supports_strict_parsing` monkeypatch) — the port implements the non-strict path only, which is what mail.py uses.
- `fromstring(html_, base_url=None, parser=None, **kw)` extra parameters and the `Buffer` (bytes) input handling of `fromstring`/`html2plaintext` — callers decode to `&str` first (the Python `encoding` parameter of `html2plaintext` is likewise dropped).
- `_Cleaner.kill_conditional_comments`'s raw-text-breakout security checks and `_remove_attrs_breaking_out_of_raw_text_ancestor`/`_remove_breakout_processing_instructions` — they harden against libxml2 serialization quirks that do not exist in this serializer (attributes are always escaped).
- `xhtml_to_html`, the `<image>`→`<img>` rename — html5ever already normalizes both.
- Compiled-pattern exports `email_re`/`single_email_re`/`mail_header_msgid_re`/`email_addr_escapes_re` are provided as functions/static helpers (`email_re_findall`, `single_email_re_is_match`, ...) instead of public `Regex` objects; the URL regex strings are exposed as `pub const` so other units can compile them.
- `markupsafe.Markup` trusted-input tracking — the Rust API returns plain `String`; `html_to_inner_content` therefore always sanitizes (Python skips it for `Markup` inputs).

## Deviations from the Python behaviour
- **HTML parser**: html5ever instead of libxml2. Known differences: bare text under `<body>` is not wrapped into `<p>` (so `html_sanitize("yop")` gives `<span>yop</span>`, not `<p>yop</p>`); `\r`/`\r\n` are normalized to `\n` at parse time (the `&#13;` cleanup of `html2plaintext` is then a no-op with the same result); NUL becomes U+FFFD; duplicate attributes are dropped per HTML5. Compatibility shims added: fragment `<html>` unwrapping, non-void self-closing tags, source attribute order.
- **lxml comments/PIs**: comments are nodes in the DOM but cannot carry attributes or be matched by `find('...')`; setting attributes on them is a silent no-op (Python would raise `AttributeError`).
- `validate_url` uses the `url` crate instead of `odoo_tools::urls::url_parse` (unit tools-?): scheme detection is stricter for exotic inputs; same outcomes for the documented cases.
- `url_domain_extract` uses the `url` crate: hosts are punycoded (`urlparse().hostname` keeps unicode) and scheme-less URLs return `None` (like Python).
- `formataddr`/`idna.encode` uses the `url` crate (UTS 46): validated domain forms match; truly invalid IDNA (e.g. emoji domains with `charset='ascii'`) return `Err(OdooError::internal)` where Python raises `UnicodeError`. Only `charset='utf-8'`/`'ascii'` are supported; other charsets behave like `'ascii'`.
- `decode_message_header` takes a `&mail_parser::Message` and scans the raw header block with RFC 5322 unfolding (Python `message.get_all`); values are the raw unfolded fields.
- `bank_account_number.validate_iban`/`validate_clabe`/`format_account_number` dropped the `env` parameter (it was only used for `env._()` translations; `ValidationError` → `OdooError::validation`, English messages kept).
- `partner_identifiers.validation_error_message` dropped the `env` parameter for the same reason; `_lt(...)` metadata labels/helps/placeholders are plain English strings (no lazy translation).
- `get_tin_metadata_of_country` returns `Option<(&str, &IdentifierMetadata)>` instead of a merged dict with a `'key'` entry; `normalize_identifier` returns `Option<String>` instead of `None`-or-str; `email_*` falsy returns (`False`) are `Option`.
- `_init_barcode` cannot probe reportlab fonts, so it returns the Python default `'Courier'` (Python can also substitute `'NimbusMonoPS-Regular'` when the Courier T1 file is missing).
- `html_remove_links`/`html_remove_xpath` return `String` (the `markupsafe.Markup` vs `str` distinction is dropped; falsy inputs pass through as `None`/unchanged).
- `email_normalize` etc. return `Option<String>` for Python's `False`; `email_domain_normalize` accepts `&str` only.

## Dependencies added
- None. Everything uses the crates already listed in the unit scratch `Cargo.toml` (scraper, once_cell, regex, indexmap, html-escape, base64, url, mail-parser, rand, whoami, log). `ammonia`/`lol_html`/`sxd-xpath` remain unused: the lxml `Cleaner` was ported directly on the private DOM (ammonia cannot keep all attributes / handle comments and the lxml kill/remove semantics), and the XPath subset of `html_remove_xpath` did not need sxd.

## For the integrator
- ~~`plaintext2html` and `append_content_to_html` use the local `mail::html_escape`, which replicates `markupsafe.escape` (=`odoo.tools.misc.html_escape`, unit tools-a). Switch those two call sites to `odoo_tools::misc::html_escape` when tools-a lands, and delete the local helper.~~ — resolved by integration (tools-integration): both call sites use `crate::misc::html_escape`; the local helper is deleted (the escaped quotes are now `&#34;`/`&#39;` exactly like markupsafe).
- `mail.html_normalize`'s `filter_callback` receives `(Dom, doc_node_id)` and mutates in place, instead of taking/returning an lxml element; `tag_quote`, `lxml_remove_element_preserve_tail` and `html_remove_xpath`'s XPath subset likewise take the `Dom` handle. Callers in other units must be adapted accordingly.
- `validate_url` should be re-pointed to `odoo_tools::urls::url_parse` (unit owning `urls.py`) if exact werkzeug semantics are needed; `FR_AND_OVERSEAS_TERRITORIES`/`SEPA_COUNTRIES` should be re-pointed to the base addon's `res_country` constants once ported.
- A Rust `stdnum` is needed for the countries listed under "Not ported"; until then any code path that reaches a `stdnum_*` helper panics with a `todo!` naming the exact Python line.
- `partner_identifier_validation::validate_email` imports `crate::mail::single_email_re_is_match`; both files belong to the same crate so this is fine.
- Test suite: 90 unit tests in `#[cfg(test)]` modules (ported from the mail.py doctests and `test_base/tests/test_tools/test_mail.py`, minus the libxml2 text-wrapping cases; see the deviations above), all passing.
