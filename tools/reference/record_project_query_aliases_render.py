import hashlib, json, os, sys, urllib.parse, urllib.request, urllib.error
from concurrent.futures import ThreadPoolExecutor

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options", "allow"]
ADMIN = {"Authorization": "Bearer " + TOKENS["ref_auth_admin"]}
MEMBER = {"Authorization": "Bearer " + TOKENS["ref_auth_member"]}
OUTSIDER = {"Authorization": "Bearer " + TOKENS["ref_auth_outsider"]}
EXPIRED = {"Authorization": "Bearer " + TOKENS["ref_auth_expired"]}

CASES = []
def add(name, method, path, headers=None, body=None, content_type=None):
    extra = dict(headers or {})
    if content_type is not None:
        extra["Content-Type"] = content_type
    CASES.append((name, method, path, extra, body))

for name, p, h in [
    ("pqa_pj1_default_admin", "/api/v3/projects/1/queries/default", ADMIN),
    ("pqa_pj1_ident_default_admin", "/api/v3/projects/demo-project/queries/default", ADMIN),
    ("pqa_ws1_default_admin", "/api/v3/workspaces/1/queries/default", ADMIN),
    ("pqa_pj1_default_queryid_admin", "/api/v3/projects/1/queries/default?query_id=3", ADMIN),
    ("pqa_pj1_default_page_admin", "/api/v3/projects/1/queries/default?pageSize=2&offset=2", ADMIN),
    ("pqa_pj1_default_slash_admin", "/api/v3/projects/1/queries/default/", ADMIN),
    ("pqa_ws1_default_slash_admin", "/api/v3/workspaces/1/queries/default/", ADMIN),
    ("pqa_pj2_default_admin", "/api/v3/projects/2/queries/default", ADMIN),
    ("pqa_pj3_default_member", "/api/v3/projects/3/queries/default", MEMBER),
    ("pqa_pj1_default_member", "/api/v3/projects/1/queries/default", MEMBER),
    ("pqa_pj1_default_outsider", "/api/v3/projects/1/queries/default", OUTSIDER),
    ("pqa_pj999_default_admin", "/api/v3/projects/999/queries/default", ADMIN),
    ("pqa_pjabc_default_admin", "/api/v3/projects/abc/queries/default", ADMIN),
    ("pqa_pj1_default_anonymous", "/api/v3/projects/1/queries/default", {}),
    ("pqa_pj1_default_expired", "/api/v3/projects/1/queries/default", EXPIRED),
    ("pqa_pj1_schema_admin", "/api/v3/projects/1/queries/schema", ADMIN),
    ("pqa_pj1_ident_schema_admin", "/api/v3/projects/demo-project/queries/schema", ADMIN),
    ("pqa_ws1_schema_admin", "/api/v3/workspaces/1/queries/schema", ADMIN),
    ("pqa_pj1_schema_slash_admin", "/api/v3/projects/1/queries/schema/", ADMIN),
    ("pqa_pj2_schema_admin", "/api/v3/projects/2/queries/schema", ADMIN),
    ("pqa_pj3_schema_member", "/api/v3/projects/3/queries/schema", MEMBER),
    ("pqa_pj1_schema_member", "/api/v3/projects/1/queries/schema", MEMBER),
    ("pqa_pj999_schema_admin", "/api/v3/projects/999/queries/schema", ADMIN),
    ("pqa_pj1_schema_anonymous", "/api/v3/projects/1/queries/schema", {}),
    ("pqa_pj1_fis_admin", "/api/v3/projects/1/queries/filter_instance_schemas", ADMIN),
    ("pqa_pj1_ident_fis_admin", "/api/v3/projects/demo-project/queries/filter_instance_schemas", ADMIN),
    ("pqa_ws1_fis_admin", "/api/v3/workspaces/1/queries/filter_instance_schemas", ADMIN),
    ("pqa_pj1_fis_slash_admin", "/api/v3/projects/1/queries/filter_instance_schemas/", ADMIN),
    ("pqa_pj2_fis_admin", "/api/v3/projects/2/queries/filter_instance_schemas", ADMIN),
    ("pqa_pj3_fis_member", "/api/v3/projects/3/queries/filter_instance_schemas", MEMBER),
    ("pqa_pj1_fis_member", "/api/v3/projects/1/queries/filter_instance_schemas", MEMBER),
    ("pqa_pj999_fis_admin", "/api/v3/projects/999/queries/filter_instance_schemas", ADMIN),
    ("pqa_pj1_fis_anonymous", "/api/v3/projects/1/queries/filter_instance_schemas", {}),
]:
    add(name, "GET", p, h)

# render POST endpoint
for name, method, p, h, body, ct in [
    ("rnd_post_markdown_json_admin", "POST", "/api/v3/render/markdown", ADMIN, b"{}", "application/json"),
    ("rnd_post_markdown_nobody_json_admin", "POST", "/api/v3/render/markdown", ADMIN, None, "application/json"),
    ("rnd_post_markdown_text_admin", "POST", "/api/v3/render/markdown", ADMIN, b"# hi", "text/plain"),
    ("rnd_post_markdown_hal_admin", "POST", "/api/v3/render/markdown", ADMIN, b"{}", "application/hal+json"),
    ("rnd_post_markdown_json_charset_admin", "POST", "/api/v3/render/markdown", ADMIN, b"{}", "application/json; charset=utf-8"),
    ("rnd_post_html_json_admin", "POST", "/api/v3/render/html", ADMIN, b"{}", "application/json"),
    ("rnd_post_markdown_member", "POST", "/api/v3/render/markdown", MEMBER, b"{}", "application/json"),
    ("rnd_post_markdown_outsider", "POST", "/api/v3/render/markdown", OUTSIDER, b"{}", "application/json"),
    ("rnd_post_markdown_anonymous", "POST", "/api/v3/render/markdown", {}, b"{}", "application/json"),
    ("rnd_post_markdown_anonymous_no_ct", "POST", "/api/v3/render/markdown", {}, None, None),
    ("rnd_post_markdown_expired", "POST", "/api/v3/render/markdown", EXPIRED, b"{}", "application/json"),
    ("rnd_post_markdown_missing_ct_admin", "POST", "/api/v3/render/markdown", ADMIN, None, None),
    ("rnd_post_markdown_missing_ct_with_body_admin", "POST", "/api/v3/render/markdown", ADMIN, b"{}", None),
    ("rnd_post_markdown_unknown_ct_admin", "POST", "/api/v3/render/markdown", ADMIN, b"{}", "application/octet-stream"),
    ("rnd_post_markdown_slash_admin", "POST", "/api/v3/render/markdown/", ADMIN, b"{}", "application/json"),
    ("rnd_get_markdown_admin", "GET", "/api/v3/render/markdown", ADMIN, None, None),
    ("rnd_get_markdown_anonymous", "GET", "/api/v3/render/markdown", {}, None, None),
    ("rnd_post_bare_admin", "POST", "/api/v3/render", ADMIN, b"{}", "application/json"),
    ("rnd_post_bare_anonymous", "POST", "/api/v3/render", {}, b"{}", "application/json"),
]:
    add(name, method, p, h, body, ct)

names = [c[0] for c in CASES]
assert len(names) == len(set(names)), "duplicate case name"
assert len(names) == len({n.lower() for n in names}), "duplicate case-insensitive name"

def call(method, path, headers, body):
    req = urllib.request.Request(BASE + path, method=method, data=body)
    for k, v in (headers or {}).items():
        req.add_header(k, v)
    try:
        with urllib.request.urlopen(req, timeout=60) as resp:
            status, hdrs, raw = resp.status, resp.headers, resp.read()
    except urllib.error.HTTPError as e:
        status, hdrs, raw = e.code, e.headers, e.read()
    out_headers = {h: hdrs.get(h) for h in KEEP_HEADERS if hdrs.get(h) is not None}
    out_headers["csp_present"] = "yes" if hdrs.get("content-security-policy") else "no"
    text = raw.decode("utf-8", "replace")
    try:
        body_json = json.loads(text)
    except Exception:
        body_json = None
    canon = json.dumps(body_json, sort_keys=True, ensure_ascii=False, separators=(",", ":")) if body_json is not None else text
    return {"method": method, "path": path, "role": "anonymous", "extra_headers": headers or {},
            "request_body": body.decode("utf-8", "replace") if body is not None else None,
            "status": status, "headers": out_headers, "raw_body": text, "body_json": body_json,
            "canonical_body_sha256": hashlib.sha256((canon or text).encode("utf-8")).hexdigest()}

out_dir = sys.argv[1]
os.makedirs(out_dir, exist_ok=True)
manifest = {"base_url": BASE, "tag": "project_query_aliases_render", "cases": []}
with ThreadPoolExecutor(max_workers=4) as executor:
    results = list(executor.map(lambda item: call(item[1], item[2], item[3], item[4]), CASES))
for (name, method, path_value, headers, body), rec in zip(CASES, results):
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as fh:
        json.dump(rec, fh, ensure_ascii=False, indent=2); fh.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as fh:
    json.dump(manifest, fh, ensure_ascii=False, indent=2); fh.write("\n")
print("cases:", len(manifest["cases"]))
