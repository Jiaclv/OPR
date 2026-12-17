import hashlib, json, os, sys, urllib.request, urllib.error, urllib.parse

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
SESSIONS = json.load(open(os.path.join(ROOT, "evidence", "T03", "fixtures", "session_info.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options", "allow"]

def bearer(name):
    return {"Authorization": "Bearer " + TOKENS[name]}

def session_cookie(name):
    return {"Cookie": "_open_project_session=" + SESSIONS[name]["cookie"]}

def qf(filters):
    return urllib.parse.quote(json.dumps(filters, separators=(",", ":")), safe="")

CASES = [
    ("actions_admin_default", "/api/v3/actions", bearer("ref_auth_admin")),
    ("actions_member_default", "/api/v3/actions", bearer("ref_auth_member")),
    ("actions_page2", "/api/v3/actions?offset=2&pageSize=5", bearer("ref_auth_admin")),
    ("actions_all", "/api/v3/actions?pageSize=200", bearer("ref_auth_admin")),
    ("actions_filters_empty", "/api/v3/actions?filters=%5B%5D", bearer("ref_auth_admin")),
    ("actions_filter_id", "/api/v3/actions?filters=" + qf([{"id": {"operator": "=", "values": ["activities/read"]}}]), bearer("ref_auth_admin")),
    ("actions_filter_duplicate", "/api/v3/actions?filters=" + qf([{"id": {"operator": "=", "values": ["users/read"]}}]), bearer("ref_auth_admin")),
    ("actions_filter_unknown", "/api/v3/actions?filters=" + qf([{"foo": {"operator": "=", "values": ["1"]}}]), bearer("ref_auth_admin")),
    ("actions_filter_malformed", "/api/v3/actions?filters=abc", bearer("ref_auth_admin")),
    ("actions_sort_id", "/api/v3/actions?sortBy=" + urllib.parse.quote('[["id","desc"]]'), bearer("ref_auth_admin")),
    ("actions_page_bad", "/api/v3/actions?pageSize=abc&offset=abc", bearer("ref_auth_admin")),
    ("actions_anonymous", "/api/v3/actions", None),
    ("actions_invalid_token", "/api/v3/actions", {"Authorization": "Bearer opapi-invalid"}),
    ("actions_session_member", "/api/v3/actions", session_cookie("valid_member")),
    ("actions_session_expired", "/api/v3/actions", session_cookie("expired_member")),
    ("action_detail_admin", "/api/v3/actions/activities/read", bearer("ref_auth_admin")),
    ("action_detail_member", "/api/v3/actions/activities/read", bearer("ref_auth_member")),
    ("action_detail_multi", "/api/v3/actions/default_hourly_rates/create", bearer("ref_auth_admin")),
    ("action_detail_unknown", "/api/v3/actions/foo/bar", bearer("ref_auth_admin")),
    ("action_detail_anonymous", "/api/v3/actions/activities/read", None),
    ("action_detail_invalid_token", "/api/v3/actions/activities/read", {"Authorization": "Bearer opapi-invalid"}),
    ("action_detail_session_member", "/api/v3/actions/activities/read", session_cookie("valid_member")),
    ("action_detail_session_expired", "/api/v3/actions/activities/read", session_cookie("expired_member")),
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
manifest = {"base_url": BASE, "tag": "actions", "cases": []}
for name, path, headers in CASES:
    rec = call(path, headers)
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(rec, f, ensure_ascii=False, indent=2); f.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
    json.dump(manifest, f, ensure_ascii=False, indent=2); f.write("\n")
print("cases:", len(manifest["cases"]))
