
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
    ("memberships_admin_default", "/api/v3/memberships", bearer("ref_auth_admin")),
    ("memberships_admin_page2_size5", "/api/v3/memberships?offset=2&pageSize=5", bearer("ref_auth_admin")),
    ("memberships_admin_filters_empty", "/api/v3/memberships?filters=%5B%5D", bearer("ref_auth_admin")),
    ("memberships_admin_filter_project3", "/api/v3/memberships?filters=" + filters_param([{"project": {"operator": "=", "values": ["3"]}}]), bearer("ref_auth_admin")),
    ("memberships_admin_filter_project_not3", "/api/v3/memberships?filters=" + filters_param([{"project": {"operator": "!", "values": ["3"]}}]), bearer("ref_auth_admin")),
    ("memberships_admin_filter_principal4", "/api/v3/memberships?filters=" + filters_param([{"principal": {"operator": "=", "values": ["4"]}}]), bearer("ref_auth_admin")),
    ("memberships_admin_filter_unknown", "/api/v3/memberships?filters=" + filters_param([{"bogus": {"operator": "=", "values": ["x"]}}]), bearer("ref_auth_admin")),
    ("memberships_admin_filters_malformed", "/api/v3/memberships?filters=notjson", bearer("ref_auth_admin")),
    ("memberships_admin_sort_id_asc", "/api/v3/memberships?sortBy=" + sort_param([["id", "asc"]]), bearer("ref_auth_admin")),
    ("memberships_admin_sort_unknown", "/api/v3/memberships?sortBy=" + sort_param([["bogus", "asc"]]), bearer("ref_auth_admin")),
    ("memberships_admin_sort_malformed", "/api/v3/memberships?sortBy=abc", bearer("ref_auth_admin")),
    ("memberships_member_default", "/api/v3/memberships", bearer("ref_auth_member")),
    ("memberships_share_default", "/api/v3/memberships", bearer("ref_auth_share")),
    ("memberships_outsider_default", "/api/v3/memberships", bearer("ref_auth_outsider")),
    ("memberships_anonymous", "/api/v3/memberships", None),
    ("memberships_invalid_token", "/api/v3/memberships", {"Authorization": "Bearer opapi-invalid"}),
    ("memberships_session_member", "/api/v3/memberships", session_cookie("valid_member")),
    ("memberships_session_expired", "/api/v3/memberships", session_cookie("expired_member")),
    ("membership_admin_1", "/api/v3/memberships/1", bearer("ref_auth_admin")),
    ("membership_admin_2", "/api/v3/memberships/2", bearer("ref_auth_admin")),
    ("membership_admin_5_entity", "/api/v3/memberships/5", bearer("ref_auth_admin")),
    ("membership_admin_999", "/api/v3/memberships/999", bearer("ref_auth_admin")),
    ("membership_admin_abc", "/api/v3/memberships/abc", bearer("ref_auth_admin")),
    ("membership_member_1", "/api/v3/memberships/1", bearer("ref_auth_member")),
    ("membership_share_1", "/api/v3/memberships/1", bearer("ref_auth_share")),
    ("membership_outsider_1", "/api/v3/memberships/1", bearer("ref_auth_outsider")),
    ("membership_anonymous_1", "/api/v3/memberships/1", None),
    ("membership_invalid_token_1", "/api/v3/memberships/1", {"Authorization": "Bearer opapi-invalid"}),
    ("membership_session_member_1", "/api/v3/memberships/1", session_cookie("valid_member")),
    ("membership_session_expired_1", "/api/v3/memberships/1", session_cookie("expired_member")),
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
manifest = {"base_url": BASE, "tag": "memberships", "cases": []}
for name, path, headers in CASES:
    rec = call(path, headers)
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(rec, f, ensure_ascii=False, indent=2); f.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
    json.dump(manifest, f, ensure_ascii=False, indent=2); f.write("\n")
print("cases:", len(manifest["cases"]))
