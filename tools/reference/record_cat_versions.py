
import hashlib, json, os, sys, urllib.parse, urllib.request, urllib.error

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
SESSIONS = json.load(open(os.path.join(ROOT, "evidence", "T03", "fixtures", "session_info.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options"]

def bearer(name):
    return {"Authorization": "Bearer " + TOKENS[name]}

def session_cookie(name):
    return {"Cookie": "_open_project_session=" + SESSIONS[name]["cookie"]}

def q(value):
    return urllib.parse.quote(value, safe="~")

def filters_param(items):
    return q(json.dumps(items, separators=(",", ":")))

def sort_param(items):
    return q(json.dumps(items, separators=(",", ":")))

CASES = [
    ("category_admin_1", "/api/v3/categories/1", bearer("ref_auth_admin")),
    ("category_admin_2", "/api/v3/categories/2", bearer("ref_auth_admin")),
    ("category_member_1", "/api/v3/categories/1", bearer("ref_auth_member")),
    ("category_member_2", "/api/v3/categories/2", bearer("ref_auth_member")),
    ("category_share_1", "/api/v3/categories/1", bearer("ref_auth_share")),
    ("category_outsider_1", "/api/v3/categories/1", bearer("ref_auth_outsider")),
    ("category_admin_999", "/api/v3/categories/999", bearer("ref_auth_admin")),
    ("category_admin_abc", "/api/v3/categories/abc", bearer("ref_auth_admin")),
    ("category_anonymous_1", "/api/v3/categories/1", None),
    ("category_invalid_1", "/api/v3/categories/1", {"Authorization": "Bearer opapi-invalid"}),
    ("category_session_member_1", "/api/v3/categories/1", session_cookie("valid_member")),
    ("category_session_expired_1", "/api/v3/categories/1", session_cookie("expired_member")),
    ("versions_admin_default", "/api/v3/versions", bearer("ref_auth_admin")),
    ("versions_admin_filters_empty", "/api/v3/versions?filters=%5B%5D", bearer("ref_auth_admin")),
    ("versions_admin_offset_ignored", "/api/v3/versions?offset=2&pageSize=1", bearer("ref_auth_admin")),
    ("versions_admin_filter_status_open", "/api/v3/versions?filters=" + filters_param([{"status": {"operator": "=", "values": ["open"]}}]), bearer("ref_auth_admin")),
    ("versions_admin_filter_status_not_open", "/api/v3/versions?filters=" + filters_param([{"status": {"operator": "!", "values": ["open"]}}]), bearer("ref_auth_admin")),
    ("versions_admin_filter_name_contains", "/api/v3/versions?filters=" + filters_param([{"name": {"operator": "~", "values": ["1."]}}]), bearer("ref_auth_admin")),
    ("versions_admin_filter_name_eq", "/api/v3/versions?filters=" + filters_param([{"name": {"operator": "=", "values": ["2.0"]}}]), bearer("ref_auth_admin")),
    ("versions_admin_filter_sharing_none", "/api/v3/versions?filters=" + filters_param([{"sharing": {"operator": "=", "values": ["none"]}}]), bearer("ref_auth_admin")),
    ("versions_admin_sort_id_asc", "/api/v3/versions?sortBy=" + sort_param([["id", "asc"]]), bearer("ref_auth_admin")),
    ("versions_admin_filter_unknown", "/api/v3/versions?filters=" + filters_param([{"bogus": {"operator": "=", "values": ["x"]}}]), bearer("ref_auth_admin")),
    ("versions_admin_filters_malformed", "/api/v3/versions?filters=notjson", bearer("ref_auth_admin")),
    ("versions_admin_sort_malformed", "/api/v3/versions?sortBy=abc", bearer("ref_auth_admin")),
    ("versions_admin_sort_unknown", "/api/v3/versions?sortBy=" + sort_param([["bogus", "asc"]]), bearer("ref_auth_admin")),
    ("versions_member_default", "/api/v3/versions", bearer("ref_auth_member")),
    ("versions_share_default", "/api/v3/versions", bearer("ref_auth_share")),
    ("versions_outsider_default", "/api/v3/versions", bearer("ref_auth_outsider")),
    ("versions_anonymous", "/api/v3/versions", None),
    ("versions_invalid_token", "/api/v3/versions", {"Authorization": "Bearer opapi-invalid"}),
    ("versions_session_member", "/api/v3/versions", session_cookie("valid_member")),
    ("versions_session_expired", "/api/v3/versions", session_cookie("expired_member")),
    ("version_admin_1", "/api/v3/versions/1", bearer("ref_auth_admin")),
    ("version_admin_3", "/api/v3/versions/3", bearer("ref_auth_admin")),
    ("version_admin_999", "/api/v3/versions/999", bearer("ref_auth_admin")),
    ("version_admin_abc", "/api/v3/versions/abc", bearer("ref_auth_admin")),
    ("version_member_1", "/api/v3/versions/1", bearer("ref_auth_member")),
    ("version_share_1", "/api/v3/versions/1", bearer("ref_auth_share")),
    ("version_outsider_1", "/api/v3/versions/1", bearer("ref_auth_outsider")),
    ("version_anonymous_1", "/api/v3/versions/1", None),
    ("version_invalid_token_1", "/api/v3/versions/1", {"Authorization": "Bearer opapi-invalid"}),
    ("version_session_member_1", "/api/v3/versions/1", session_cookie("valid_member")),
    ("version_session_expired_1", "/api/v3/versions/1", session_cookie("expired_member")),
]

def call(path, headers):
    req = urllib.request.Request(BASE + path, method="GET")
    for k, v in (headers or {}).items():
        req.add_header(k, v)
    try:
        with urllib.request.urlopen(req, timeout=30) as resp:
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
manifest = {"base_url": BASE, "tag": "cat_versions", "cases": []}
for name, path, headers in CASES:
    rec = call(path, headers)
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(rec, f, ensure_ascii=False, indent=2); f.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
    json.dump(manifest, f, ensure_ascii=False, indent=2); f.write("\n")
print("cases:", len(manifest["cases"]))
