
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

def sort_param(items):
    return q(json.dumps(items, separators=(",", ":")))

CASES = [
    ("principals_admin_default", "/api/v3/principals", bearer("ref_auth_admin")),
    ("principals_member_default", "/api/v3/principals", bearer("ref_auth_member")),
    ("principals_share_default", "/api/v3/principals", bearer("ref_auth_share")),
    ("principals_outsider_default", "/api/v3/principals", bearer("ref_auth_outsider")),
    ("principals_anonymous", "/api/v3/principals", None),
    ("principals_invalid", "/api/v3/principals", {"Authorization": "Bearer opapi-invalid"}),
    ("principals_session_member", "/api/v3/principals", session_cookie("valid_member")),
    ("principals_session_expired", "/api/v3/principals", session_cookie("expired_member")),
    ("principals_page2_size5", "/api/v3/principals?offset=2&pageSize=5", bearer("ref_auth_admin")),
    ("principals_filters_empty", "/api/v3/principals?filters=%5B%5D", bearer("ref_auth_admin")),
    ("principals_filter_unknown", "/api/v3/principals?filters=" + q(json.dumps([{"bogus": {"operator": "=", "values": ["x"]}}], separators=(",", ":"))), bearer("ref_auth_admin")),
    ("principals_filters_malformed", "/api/v3/principals?filters=notjson", bearer("ref_auth_admin")),
    ("principals_sort_id_asc", "/api/v3/principals?sortBy=" + sort_param([["id", "asc"]]), bearer("ref_auth_admin")),
    ("principals_sort_name_asc", "/api/v3/principals?sortBy=" + sort_param([["name", "asc"]]), bearer("ref_auth_admin")),
    ("principals_sort_name_desc", "/api/v3/principals?sortBy=" + sort_param([["name", "desc"]]), bearer("ref_auth_admin")),
    ("principals_sort_malformed", "/api/v3/principals?sortBy=abc", bearer("ref_auth_admin")),
    ("principals_sort_unknown", "/api/v3/principals?sortBy=" + sort_param([["bogus", "asc"]]), bearer("ref_auth_admin")),
    ("principal_admin_5", "/api/v3/principals/5", bearer("ref_auth_admin")),
    ("principal_member_5", "/api/v3/principals/5", bearer("ref_auth_member")),
    ("principal_admin_4", "/api/v3/principals/4", bearer("ref_auth_admin")),
    ("principal_member_6", "/api/v3/principals/6", bearer("ref_auth_member")),
    ("principal_outsider_4", "/api/v3/principals/4", bearer("ref_auth_outsider")),
    ("principal_outsider_7", "/api/v3/principals/7", bearer("ref_auth_outsider")),
    ("principal_admin_999", "/api/v3/principals/999", bearer("ref_auth_admin")),
    ("principal_admin_abc", "/api/v3/principals/abc", bearer("ref_auth_admin")),
    ("principal_anonymous_5", "/api/v3/principals/5", None),
    ("principal_invalid_5", "/api/v3/principals/5", {"Authorization": "Bearer opapi-invalid"}),
    ("principal_session_member_5", "/api/v3/principals/5", session_cookie("valid_member")),
    ("principal_session_expired_5", "/api/v3/principals/5", session_cookie("expired_member")),
    ("string_objects_value", "/api/v3/string_objects?value=abc", bearer("ref_auth_admin")),
    ("string_objects_missing", "/api/v3/string_objects", bearer("ref_auth_admin")),
    ("string_objects_anonymous", "/api/v3/string_objects?value=abc", None),
    ("string_objects_invalid", "/api/v3/string_objects?value=abc", {"Authorization": "Bearer opapi-invalid"}),
    ("string_objects_session_member", "/api/v3/string_objects?value=abc", session_cookie("valid_member")),
    ("string_objects_session_expired", "/api/v3/string_objects?value=abc", session_cookie("expired_member")),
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
manifest = {"base_url": BASE, "tag": "principals_string_objects", "cases": []}
for name, path, headers in CASES:
    rec = call(path, headers)
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(rec, f, ensure_ascii=False, indent=2); f.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
    json.dump(manifest, f, ensure_ascii=False, indent=2); f.write("\n")
print("cases:", len(manifest["cases"]))
