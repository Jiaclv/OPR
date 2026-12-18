import hashlib, json, os, sys, urllib.parse, urllib.request, urllib.error
from concurrent.futures import ThreadPoolExecutor

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options", "allow"]
ADMIN = {"Authorization": "Bearer " + TOKENS["ref_auth_admin"]}
MEMBER = {"Authorization": "Bearer " + TOKENS["ref_auth_member"]}
SHARE = {"Authorization": "Bearer " + TOKENS["ref_auth_share"]}
OUTSIDER = {"Authorization": "Bearer " + TOKENS["ref_auth_outsider"]}
EXPIRED = {"Authorization": "Bearer " + TOKENS["ref_auth_expired"]}

def enc(value):
    return urllib.parse.quote(json.dumps(value, separators=(",", ":")), safe="")

def f(key, op, values):
    return [{key: {"operator": op, "values": values}}]

def path(base, filters=None, sort=None, raw_filters=None, raw_sort=None, extra=None):
    parts = []
    if extra:
        parts.append(extra)
    if raw_filters is not None:
        parts.append("filters=" + urllib.parse.quote(raw_filters, safe=""))
    elif filters is not None:
        parts.append("filters=" + enc(filters))
    if raw_sort is not None:
        parts.append("sortBy=" + urllib.parse.quote(raw_sort, safe=""))
    elif sort is not None:
        parts.append("sortBy=" + enc(sort))
    query = "&".join(parts)
    return base + ("?" + query if query else "")

WS1 = "/api/v3/workspaces/1/labels"
PJ1 = "/api/v3/projects/1/labels"
CASES = []
def add(name, p, headers=ADMIN):
    CASES.append((name, p, headers))

# base / aliases / visibility / auth
for name, p, h in [
    ("wsl_ws1_admin", WS1, ADMIN),
    ("wsl_pj1_admin", PJ1, ADMIN),
    ("wsl_ws1_ident_admin", "/api/v3/workspaces/demo-project/labels", ADMIN),
    ("wsl_pj1_ident_admin", "/api/v3/projects/demo-project/labels", ADMIN),
    ("wsl_pj2_admin", "/api/v3/projects/2/labels", ADMIN),
    ("wsl_pj3_admin", "/api/v3/projects/3/labels", ADMIN),
    ("wsl_pj4_admin", "/api/v3/projects/4/labels", ADMIN),
    ("wsl_ws1_slash_admin", WS1 + "/", ADMIN),
    ("wsl_pj1_slash_admin", PJ1 + "/", ADMIN),
    ("wsl_ws1_member", WS1, MEMBER),
    ("wsl_ws1_member_bad_filter", WS1 + "?filters=abc", MEMBER),
    ("wsl_ws3_member", "/api/v3/workspaces/3/labels", MEMBER),
    ("wsl_ws3_share", "/api/v3/workspaces/3/labels", SHARE),
    ("wsl_ws1_share", WS1, SHARE),
    ("wsl_ws1_outsider", WS1, OUTSIDER),
    ("wsl_ws3_outsider", "/api/v3/workspaces/3/labels", OUTSIDER),
    ("wsl_ws1_anonymous", WS1, {}),
    ("wsl_ws1_anonymous_bad_filter", WS1 + "?filters=abc", {}),
    ("wsl_ws1_expired", WS1, EXPIRED),
    ("wsl_ws1_expired_bad_filter", WS1 + "?filters=abc", EXPIRED),
    ("wsl_ws999_admin", "/api/v3/workspaces/999/labels", ADMIN),
    ("wsl_pj999_admin", "/api/v3/projects/999/labels", ADMIN),
    ("wsl_wsabc_admin", "/api/v3/workspaces/abc/labels", ADMIN),
    ("wsl_pjabc_admin", "/api/v3/projects/abc/labels", ADMIN),
    ("wsl_ws0_admin", "/api/v3/workspaces/0/labels", ADMIN),
]:
    add(name, p, h)

# name filters
for name, filters, headers in [
    ("wsl_filter_contains_web", f("name", "~", ["Web"]), ADMIN),
    ("wsl_filter_contains_web_lower", f("name", "~", ["web"]), ADMIN),
    ("wsl_filter_contains_e", f("name", "~", ["e"]), ADMIN),
    ("wsl_filter_not_contains_web", f("name", "!~", ["Web"]), ADMIN),
    ("wsl_filter_not_contains_e", f("name", "!~", ["e"]), ADMIN),
    ("wsl_filter_everywhere_e", f("name", "**", ["e"]), ADMIN),
    ("wsl_filter_contains_percent_escape", f("name", "~", ["W%"]), ADMIN),
    ("wsl_filter_contains_underscore_escape", f("name", "~", ["_"]), ADMIN),
    ("wsl_filter_contains_multi_values", f("name", "~", ["Web", "UX"]), ADMIN),
    ("wsl_filter_not_contains_multi_values", f("name", "!~", ["Web", "UX"]), ADMIN),
    ("wsl_filter_eq_invalid", f("name", "=", ["Web"]), ADMIN),
    ("wsl_filter_star_invalid", f("name", "*", ["Web"]), ADMIN),
    ("wsl_filter_none_invalid", f("name", "!*", [""]), ADMIN),
    ("wsl_filter_blank_contains", f("name", "~", [""]), ADMIN),
    ("wsl_filter_blank_not_contains", f("name", "!~", [""]), ADMIN),
    ("wsl_filter_empty_contains", f("name", "~", []), ADMIN),
    ("wsl_filter_blank_everywhere", f("name", "**", [""]), ADMIN),
    ("wsl_filter_empty_everywhere", f("name", "**", []), ADMIN),
    ("wsl_filter_unknown", f("bogus", "=", ["x"]), ADMIN),
    ("wsl_filter_unknown_camel", f("bogusKey", "=", ["x"]), ADMIN),
    ("wsl_filter_malformed", None, ADMIN),
    ("wsl_filter_web_ws2", f("name", "~", ["Web"]), ADMIN),
    ("wsl_filter_web_ws3_member", f("name", "~", ["Web"]), MEMBER),
]:
    if name == "wsl_filter_web_ws2":
        add(name, path("/api/v3/workspaces/2/labels", filters=filters), headers)
    elif name == "wsl_filter_web_ws3_member":
        add(name, path("/api/v3/workspaces/3/labels", filters=filters), headers)
    elif name == "wsl_filter_malformed":
        add(name, path(WS1, raw_filters="abc"), headers)
    else:
        add(name, path(WS1, filters=filters), headers)

# sorting and combined errors
for name, p in [
    ("wsl_sort_name_asc", path(WS1, sort=[["name", "asc"]])),
    ("wsl_sort_name_desc", path(WS1, sort=[["name", "desc"]])),
    ("wsl_sort_id_asc", path(WS1, sort=[["id", "asc"]])),
    ("wsl_sort_created_at", path(WS1, sort=[["createdAt", "asc"]])),
    ("wsl_sort_updated_at", path(WS1, sort=[["updatedAt", "desc"]])),
    ("wsl_sort_bogus", path(WS1, sort=[["bogus", "asc"]])),
    ("wsl_sort_bad_dir", path(WS1, sort=[["name", "up"]])),
    ("wsl_sort_malformed", path(WS1, raw_sort="abc")),
    ("wsl_sort_malformed_num", path(WS1, raw_sort="123")),
    ("wsl_sort_empty", path(WS1, sort=[])),
    ("wsl_sort_object", path(WS1, raw_sort='{"name":"asc"}')),
    ("wsl_sort_two_bad", path(WS1, sort=[["id", "asc"], ["bogus", "desc"]])),
    ("wsl_sort_filter_valid", path(WS1, filters=f("name", "~", ["e"]), sort=[["name", "desc"]])),
    ("wsl_sort_filter_bad_filter", path(WS1, filters=f("name", "=", ["Web"]), sort=[["name", "desc"]])),
    ("wsl_sort_filter_malformed_sort", path(WS1, filters=f("name", "=", ["Web"]), raw_sort="abc")),
    ("wsl_two_bad_filters", path(WS1, filters=[{"name": {"operator": "=", "values": ["Web"]}}, {"bogus": {"operator": "=", "values": ["x"]}}])),
]:
    add(name, p)

# pagination / select
for name, filters, extra in [
    ("wsl_page2_size2", None, "pageSize=2&offset=2"),
    ("wsl_page1_size2", None, "pageSize=2&offset=1"),
    ("wsl_page3_size2", None, "pageSize=2&offset=3"),
    ("wsl_page_size0", None, "pageSize=0&offset=1"),
    ("wsl_offset_beyond", None, "pageSize=2&offset=99"),
    ("wsl_filter_contains_e_page2_size2", f("name", "~", ["e"]), "pageSize=2&offset=2"),
    ("wsl_filter_not_web_page2_size2", f("name", "!~", ["Web"]), "pageSize=2&offset=2"),
    ("wsl_select_id_ignored", None, "select=id"),
    ("wsl_select_star_ignored", None, "select=*"),
]:
    add(name, path(WS1, filters=filters, extra=extra))

names = [c[0] for c in CASES]
assert len(names) == len(set(names)), "duplicate case name"
assert len(names) == len({n.lower() for n in names}), "duplicate case-insensitive name"

def call(path, headers):
    req = urllib.request.Request(BASE + path, method="GET")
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
    return {"method": "GET", "path": path, "role": "anonymous", "extra_headers": headers or {},
            "status": status, "headers": out_headers, "raw_body": text, "body_json": body_json,
            "canonical_body_sha256": hashlib.sha256((canon or text).encode("utf-8")).hexdigest()}

out_dir = sys.argv[1]
os.makedirs(out_dir, exist_ok=True)
manifest = {"base_url": BASE, "tag": "workspace_labels", "cases": []}
with ThreadPoolExecutor(max_workers=4) as executor:
    results = list(executor.map(lambda item: call(item[1], item[2]), CASES))
for (name, path_value, headers), rec in zip(CASES, results):
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as fh:
        json.dump(rec, fh, ensure_ascii=False, indent=2); fh.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as fh:
    json.dump(manifest, fh, ensure_ascii=False, indent=2); fh.write("\n")
print("cases:", len(manifest["cases"]))
