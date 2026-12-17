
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

CASES = [
    ("groups_admin_default", "/api/v3/groups", bearer("ref_auth_admin")),
    ("groups_member_forbidden", "/api/v3/groups", bearer("ref_auth_member")),
    ("groups_share_forbidden", "/api/v3/groups", bearer("ref_auth_share")),
    ("groups_outsider_forbidden", "/api/v3/groups", bearer("ref_auth_outsider")),
    ("groups_anonymous", "/api/v3/groups", None),
    ("groups_invalid", "/api/v3/groups", {"Authorization": "Bearer opapi-invalid"}),
    ("groups_session_member_forbidden", "/api/v3/groups", session_cookie("valid_member")),
    ("groups_session_expired", "/api/v3/groups", session_cookie("expired_member")),
    ("groups_page2_size5", "/api/v3/groups?offset=2&pageSize=5", bearer("ref_auth_admin")),
    ("groups_filters_empty", "/api/v3/groups?filters=%5B%5D", bearer("ref_auth_admin")),
    ("groups_filter_unknown", "/api/v3/groups?filters=" + q(json.dumps([{"bogus": {"operator": "=", "values": ["x"]}}], separators=(",", ":"))), bearer("ref_auth_admin")),
    ("groups_filters_malformed", "/api/v3/groups?filters=notjson", bearer("ref_auth_admin")),
    ("groups_sort_unknown", "/api/v3/groups?sortBy=" + q(json.dumps([["bogus", "asc"]], separators=(",", ":"))), bearer("ref_auth_admin")),
    ("groups_sort_malformed", "/api/v3/groups?sortBy=abc", bearer("ref_auth_admin")),
    ("groups_admin_detail_1", "/api/v3/groups/1", bearer("ref_auth_admin")),
    ("groups_admin_detail_abc", "/api/v3/groups/abc", bearer("ref_auth_admin")),
    ("groups_member_detail_1", "/api/v3/groups/1", bearer("ref_auth_member")),
    ("groups_outsider_detail_1", "/api/v3/groups/1", bearer("ref_auth_outsider")),
    ("groups_anonymous_detail_1", "/api/v3/groups/1", None),
    ("groups_invalid_detail_1", "/api/v3/groups/1", {"Authorization": "Bearer opapi-invalid"}),
    ("groups_session_member_detail_1", "/api/v3/groups/1", session_cookie("valid_member")),
    ("groups_session_expired_detail_1", "/api/v3/groups/1", session_cookie("expired_member")),
    ("ph_admin_default", "/api/v3/placeholder_users", bearer("ref_auth_admin")),
    ("ph_member_default", "/api/v3/placeholder_users", bearer("ref_auth_member")),
    ("ph_share_default", "/api/v3/placeholder_users", bearer("ref_auth_share")),
    ("ph_outsider_default", "/api/v3/placeholder_users", bearer("ref_auth_outsider")),
    ("ph_anonymous", "/api/v3/placeholder_users", None),
    ("ph_invalid", "/api/v3/placeholder_users", {"Authorization": "Bearer opapi-invalid"}),
    ("ph_session_member", "/api/v3/placeholder_users", session_cookie("valid_member")),
    ("ph_session_expired", "/api/v3/placeholder_users", session_cookie("expired_member")),
    ("ph_page2_size5", "/api/v3/placeholder_users?offset=2&pageSize=5", bearer("ref_auth_admin")),
    ("ph_filters_empty", "/api/v3/placeholder_users?filters=%5B%5D", bearer("ref_auth_admin")),
    ("ph_filter_unknown", "/api/v3/placeholder_users?filters=" + q(json.dumps([{"bogus": {"operator": "=", "values": ["x"]}}], separators=(",", ":"))), bearer("ref_auth_admin")),
    ("ph_filters_malformed", "/api/v3/placeholder_users?filters=notjson", bearer("ref_auth_admin")),
    ("ph_sort_unknown", "/api/v3/placeholder_users?sortBy=" + q(json.dumps([["bogus", "asc"]], separators=(",", ":"))), bearer("ref_auth_admin")),
    ("ph_sort_malformed", "/api/v3/placeholder_users?sortBy=abc", bearer("ref_auth_admin")),
    ("ph_admin_detail_1", "/api/v3/placeholder_users/1", bearer("ref_auth_admin")),
    ("ph_admin_detail_abc", "/api/v3/placeholder_users/abc", bearer("ref_auth_admin")),
    ("ph_member_detail_1", "/api/v3/placeholder_users/1", bearer("ref_auth_member")),
    ("ph_share_detail_1", "/api/v3/placeholder_users/1", bearer("ref_auth_share")),
    ("ph_outsider_detail_1", "/api/v3/placeholder_users/1", bearer("ref_auth_outsider")),
    ("ph_anonymous_detail_1", "/api/v3/placeholder_users/1", None),
    ("ph_invalid_detail_1", "/api/v3/placeholder_users/1", {"Authorization": "Bearer opapi-invalid"}),
    ("ph_session_member_detail_1", "/api/v3/placeholder_users/1", session_cookie("valid_member")),
    ("ph_session_expired_detail_1", "/api/v3/placeholder_users/1", session_cookie("expired_member")),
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
manifest = {"base_url": BASE, "tag": "groups_placeholder", "cases": []}
for name, path, headers in CASES:
    rec = call(path, headers)
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(rec, f, ensure_ascii=False, indent=2); f.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
    json.dump(manifest, f, ensure_ascii=False, indent=2); f.write("\n")
print("cases:", len(manifest["cases"]))
