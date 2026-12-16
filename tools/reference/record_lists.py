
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
    ("users_list_admin_default", "/api/v3/users", bearer("ref_auth_admin")),
    ("users_list_admin_page2_size5", "/api/v3/users?offset=2&pageSize=5", bearer("ref_auth_admin")),
    ("users_list_admin_offset0_size3", "/api/v3/users?offset=0&pageSize=3", bearer("ref_auth_admin")),
    ("users_list_admin_offset_abc", "/api/v3/users?offset=abc", bearer("ref_auth_admin")),
    ("users_list_admin_size0", "/api/v3/users?pageSize=0", bearer("ref_auth_admin")),
    ("users_list_admin_size_neg1", "/api/v3/users?pageSize=-1", bearer("ref_auth_admin")),
    ("users_list_admin_size_abc", "/api/v3/users?pageSize=abc", bearer("ref_auth_admin")),
    ("users_list_admin_filters_empty", "/api/v3/users?filters=%5B%5D", bearer("ref_auth_admin")),
    ("users_list_admin_filter_status_eq", "/api/v3/users?filters=" + filters_param([{"status": {"operator": "=", "values": ["locked"]}}]), bearer("ref_auth_admin")),
    ("users_list_admin_filter_status_not", "/api/v3/users?filters=" + filters_param([{"status": {"operator": "!", "values": ["locked"]}}]), bearer("ref_auth_admin")),
    ("users_list_admin_filter_login_contains", "/api/v3/users?filters=" + filters_param([{"login": {"operator": "~", "values": ["ref_auth"]}}]), bearer("ref_auth_admin")),
    ("users_list_admin_filter_login_eq", "/api/v3/users?filters=" + filters_param([{"login": {"operator": "=", "values": ["admin"]}}]), bearer("ref_auth_admin")),
    ("users_list_admin_filter_login_bad_op", "/api/v3/users?filters=" + filters_param([{"login": {"operator": "~~", "values": ["x"]}}]), bearer("ref_auth_admin")),
    ("users_list_admin_filters_malformed", "/api/v3/users?filters=notjson", bearer("ref_auth_admin")),
    ("users_list_admin_filters_unknown", "/api/v3/users?filters=" + filters_param([{"bogus": {"operator": "=", "values": ["x"]}}]), bearer("ref_auth_admin")),
    ("users_list_admin_sort_id_asc", "/api/v3/users?sortBy=" + sort_param([["id", "asc"]]), bearer("ref_auth_admin")),
    ("users_list_admin_sort_malformed", "/api/v3/users?sortBy=abc", bearer("ref_auth_admin")),
    ("users_list_admin_sort_unknown", "/api/v3/users?sortBy=" + sort_param([["bogus", "asc"]]), bearer("ref_auth_admin")),
    ("users_list_member_forbidden", "/api/v3/users", bearer("ref_auth_member")),
    ("users_list_outsider_forbidden", "/api/v3/users", bearer("ref_auth_outsider")),
    ("users_list_share_forbidden", "/api/v3/users", bearer("ref_auth_share")),
    ("users_list_anonymous", "/api/v3/users", None),
    ("users_list_invalid_token", "/api/v3/users", {"Authorization": "Bearer opapi-invalid"}),
    ("users_list_session_member", "/api/v3/users", session_cookie("valid_member")),
    ("users_list_session_expired", "/api/v3/users", session_cookie("expired_member")),
    ("projects_list_admin_default", "/api/v3/projects", bearer("ref_auth_admin")),
    ("projects_list_member_default", "/api/v3/projects", bearer("ref_auth_member")),
    ("projects_list_share_default", "/api/v3/projects", bearer("ref_auth_share")),
    ("projects_list_outsider_default", "/api/v3/projects", bearer("ref_auth_outsider")),
    ("projects_list_admin_page2_size1", "/api/v3/projects?offset=2&pageSize=1", bearer("ref_auth_admin")),
    ("projects_list_member_page2_size1", "/api/v3/projects?offset=2&pageSize=1", bearer("ref_auth_member")),
    ("projects_list_admin_filter_active", "/api/v3/projects?filters=" + filters_param([{"active": {"operator": "=", "values": ["t"]}}]), bearer("ref_auth_admin")),
    ("projects_list_admin_filter_inactive", "/api/v3/projects?filters=" + filters_param([{"active": {"operator": "=", "values": ["f"]}}]), bearer("ref_auth_admin")),
    ("projects_list_admin_filter_active_invalid", "/api/v3/projects?filters=" + filters_param([{"active": {"operator": "=", "values": ["true"]}}]), bearer("ref_auth_admin")),
    ("projects_list_admin_filter_name_contains", "/api/v3/projects?filters=" + filters_param([{"name_and_identifier": {"operator": "~", "values": ["Reference"]}}]), bearer("ref_auth_admin")),
    ("projects_list_admin_filter_name_equal", "/api/v3/projects?filters=" + filters_param([{"name_and_identifier": {"operator": "=", "values": ["reference p2"]}}]), bearer("ref_auth_admin")),
    ("projects_list_admin_filters_malformed", "/api/v3/projects?filters=notjson", bearer("ref_auth_admin")),
    ("projects_list_admin_filters_unknown", "/api/v3/projects?filters=" + filters_param([{"bogus": {"operator": "=", "values": ["x"]}}]), bearer("ref_auth_admin")),
    ("projects_list_admin_sort_id_asc", "/api/v3/projects?sortBy=" + sort_param([["id", "asc"]]), bearer("ref_auth_admin")),
    ("projects_list_admin_sort_malformed", "/api/v3/projects?sortBy=abc", bearer("ref_auth_admin")),
    ("projects_list_admin_sort_unknown", "/api/v3/projects?sortBy=" + sort_param([["bogus", "asc"]]), bearer("ref_auth_admin")),
    ("projects_list_anonymous", "/api/v3/projects", None),
    ("projects_list_invalid_token", "/api/v3/projects", {"Authorization": "Bearer opapi-invalid"}),
    ("projects_list_session_member", "/api/v3/projects", session_cookie("valid_member")),
    ("projects_list_session_expired", "/api/v3/projects", session_cookie("expired_member")),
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
manifest = {"base_url": BASE, "tag": "lists", "cases": []}
for name, path, headers in CASES:
    rec = call(path, headers)
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(rec, f, ensure_ascii=False, indent=2); f.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
    json.dump(manifest, f, ensure_ascii=False, indent=2); f.write("\n")
print(json.dumps(manifest, ensure_ascii=False)[:400])
print("cases:", len(manifest["cases"]))
