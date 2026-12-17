
import hashlib, json, os, sys, urllib.request, urllib.error

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
SESSIONS = json.load(open(os.path.join(ROOT, "evidence", "T03", "fixtures", "session_info.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options"]

def bearer(name):
    return {"Authorization": "Bearer " + TOKENS[name]}

def session_cookie(name):
    return {"Cookie": "_open_project_session=" + SESSIONS[name]["cookie"]}

CASES = [
    ("actd_admin_5", "/api/v3/activities/5", bearer("ref_auth_admin")),
    ("actd_admin_6", "/api/v3/activities/6", bearer("ref_auth_admin")),
    ("actd_admin_13", "/api/v3/activities/13", bearer("ref_auth_admin")),
    ("actd_admin_15", "/api/v3/activities/15", bearer("ref_auth_admin")),
    ("actd_admin_16", "/api/v3/activities/16", bearer("ref_auth_admin")),
    ("actd_admin_18", "/api/v3/activities/18", bearer("ref_auth_admin")),
    ("actd_admin_61", "/api/v3/activities/61", bearer("ref_auth_admin")),
    ("actd_member_61", "/api/v3/activities/61", bearer("ref_auth_member")),
    ("actd_share_61", "/api/v3/activities/61", bearer("ref_auth_share")),
    ("actd_session_member_61", "/api/v3/activities/61", session_cookie("valid_member")),
    ("actd_admin_21", "/api/v3/activities/21", bearer("ref_auth_admin")),
    ("actd_member_13", "/api/v3/activities/13", bearer("ref_auth_member")),
    ("actd_outsider_61", "/api/v3/activities/61", bearer("ref_auth_outsider")),
    ("actd_admin_999", "/api/v3/activities/999", bearer("ref_auth_admin")),
    ("actd_admin_abc", "/api/v3/activities/abc", bearer("ref_auth_admin")),
    ("actd_anonymous_61", "/api/v3/activities/61", None),
    ("actd_invalid_61", "/api/v3/activities/61", {"Authorization": "Bearer opapi-invalid"}),
    ("actd_session_expired_61", "/api/v3/activities/61", session_cookie("expired_member")),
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
manifest = {"base_url": BASE, "tag": "activity_detail", "cases": []}
for name, path, headers in CASES:
    rec = call(path, headers)
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(rec, f, ensure_ascii=False, indent=2); f.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
    json.dump(manifest, f, ensure_ascii=False, indent=2); f.write("\n")
print("cases:", len(manifest["cases"]))
