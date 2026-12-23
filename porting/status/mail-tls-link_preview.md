# mail-tls-link_preview
- Crate: odoo_addon_mail
- Source: addons/mail/tools/link_preview.py
- Status: complete

## Ported
- tools/link_preview.rs: `get_link_preview_from_url` (async, `request_session` as
  `Option<&reqwest::Client>`; the browser headers, the 3 s timeout, the image /
  text-html / false branches) and `get_link_preview_from_html` (async; the 8 KiB
  chunk loop stopping at `</head>`, the charset resolution, the Open Graph
  properties dict with the `<title>` fallback), plus the local helpers `find_from`
  (`bytes.find(sub, start)`), `decode_utf8_dropping_invalid`
  (`decode("utf-8", errors="ignore")`) and `first_meta_content`
  (`tree.xpath('//meta[@property="..."]/@content')[0]`) + 8 tests against a local
  mock HTTP server (og page, chunked head cutoff, title fallback, image urls,
  unpreviewable cases, XML declaration, latin-1 charset, helper functions).

## Not ported (todo!() in code)
- (none)

## Dropped (no Rust equivalent needed)
- `urllib3.exceptions.LocationParseError` — reqwest reports invalid urls through the
  same request error path as `requests.exceptions.RequestException`.

## Deviations from the Python behaviour
- Both functions are `async fn` (reqwest); `request_session` is
  `Option<&reqwest::Client>`, and the results are `Value` (`false` for Python's
  `False`, a `Value` object for the property dicts — same keys and order).
- lxml is replaced by scraper (HTML5 parsing) and the two XPath expressions by CSS
  selectors; an empty `<title>` gives Python `None` and the port `Value::Null`,
  while lxml keeps whitespace-only text as-is (the port keeps it too).
- The lxml `ValueError` on a page carrying an XML declaration is handled by
  stripping the declaration before parsing (the same `^<\?xml[^>]+\?>\s*` regex,
  case-insensitive) instead of catching the error of the first parse — the parsed
  result is the stripped one Python retried with.
- `response.encoding` (requests) has no reqwest equivalent: the charset is read from
  the `Content-Type` header (`charset=` parameter, lowercased), falling back to
  chardetng detection on the buffered bytes, then UTF-8.
- The `decode("utf-8", errors="ignore")` fallback drops the invalid bytes; the first
  attempt uses `Encoding::decode`, which replaces invalid sequences with U+FFFD
  before the fallback triggers (Python's strict decode raises to reach it — the
  observable result is the fallback text in both).

## Dependencies added
- (none beyond the crate's existing list: reqwest, scraper, chardetng, encoding_rs,
  regex — all in crates/addons/mail/Cargo.toml already)

## For the integrator
- The generated unit crate `porting/tmp/units/mail-tls-link_preview/src/lib.rs`
  had the nested-module path bug; fixed to six `../` in that scratch lib.rs.
