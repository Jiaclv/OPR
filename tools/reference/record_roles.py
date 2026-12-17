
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
    ("roles_admin_default", "/api/v3/roles", bearer("ref_auth_admin")),
    ("roles_admin_offset_ignored", "/api/v3/roles?offset=2&pageSize=5", bearer("ref_auth_admin")),
    ("roles_admin_filters_empty", "/api/v3/roles?filters=%5B%5D", bearer("ref_auth_admin")),
    ("roles_admin_filter_name_contains", "/api/v3/roles?filters=" + filters_param([{"name": {"operator": "~", "values": ["project"]}}]), bearer("ref_auth_admin")),
    ("roles_admin_filter_name_notcontains", "/api/v3/roles?filters=" + filters_param([{"name": {"operator": "!~", "values": ["Project"]}}]), bearer("ref_auth_admin")),
    ("roles_admin_filter_name_eq", "/api/v3/roles?filters=" + filters_param([{"name": {"operator": "=", "values": ["Member"]}}]), bearer("ref_auth_admin")),
    ("roles_admin_filter_type_project", "/api/v3/roles?filters=" + filters_param([{"type": {"operator": "=", "values": ["project"]}}]), bearer("ref_auth_admin")),
    ("roles_admin_filter_type_global", "/api/v3/roles?filters=" + filters_param([{"type": {"operator": "=", "values": ["global"]}}]), bearer("ref_auth_admin")),
    ("roles_admin_filter_unit_project", "/api/v3/roles?filters=" + filters_param([{"unit": {"operator": "=", "values": ["project"]}}]), bearer("ref_auth_admin")),
    ("roles_admin_filter_unit_system", "/api/v3/roles?filters=" + filters_param([{"unit": {"operator": "=", "values": ["system"]}}]), bearer("ref_auth_admin")),
    ("roles_admin_filter_grantable_true", "/api/v3/roles?filters=" + filters_param([{"grantable": {"operator": "=", "values": ["t"]}}]), bearer("ref_auth_admin")),
    ("roles_admin_filter_grantable_false", "/api/v3/roles?filters=" + filters_param([{"grantable": {"operator": "=", "values": ["f"]}}]), bearer("ref_auth_admin")),
    ("roles_admin_filter_unknown", "/api/v3/roles?filters=" + filters_param([{"bogus": {"operator": "=", "values": ["x"]}}]), bearer("ref_auth_admin")),
    ("roles_admin_filters_malformed", "/api/v3/roles?filters=notjson", bearer("ref_auth_admin")),
    ("roles_admin_sort_unknown", "/api/v3/roles?sortBy=" + sort_param([["id", "asc"]]), bearer("ref_auth_admin")),
    ("roles_admin_sort_malformed", "/api/v3/roles?sortBy=abc", bearer("ref_auth_admin")),
    ("roles_member_forbidden", "/api/v3/roles", bearer("ref_auth_member")),
    ("roles_outsider_forbidden", "/api/v3/roles", bearer("ref_auth_outsider")),
    ("roles_share_forbidden", "/api/v3/roles", bearer("ref_auth_share")),
    ("roles_anonymous", "/api/v3/roles", None),
    ("roles_invalid_token", "/api/v3/roles", {"Authorization": "Bearer opapi-invalid"}),
    ("roles_session_member_forbidden", "/api/v3/roles", session_cookie("valid_member")),
    ("roles_session_expired", "/api/v3/roles", session_cookie("expired_member")),
    ("roles_admin_detail_1", "/api/v3/roles/1", bearer("ref_auth_admin")),
    ("roles_admin_detail_12", "/api/v3/roles/12", bearer("ref_auth_admin")),
    ("roles_admin_detail_999", "/api/v3/roles/999", bearer("ref_auth_admin")),
    ("roles_admin_detail_abc", "/api/v3/roles/abc", bearer("ref_auth_admin")),
    ("roles_member_detail_forbidden", "/api/v3/roles/1", bearer("ref_auth_member")),
    ("roles_member_detail_missing_forbidden", "/api/v3/roles/999", bearer("ref_auth_member")),
    ("roles_anonymous_detail", "/api/v3/roles/1", None),
    ("roles_invalid_token_detail", "/api/v3/roles/1", {"Authorization": "Bearer opapi-invalid"}),
    ("roles_session_expired_detail", "/api/v3/roles/1", session_cookie("expired_member")),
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
manifest = {"base_url": BASE, "tag": "roles", "cases": []}
for name, path, headers in CASES:
    rec = call(path, headers)
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(rec, f, ensure_ascii=False, indent=2); f.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
    json.dump(manifest, f, ensure_ascii=False, indent=2); f.write("\n")
print("cases:", len(manifest["cases"]))
