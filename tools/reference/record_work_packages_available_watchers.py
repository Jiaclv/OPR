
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
    ("aw_admin_14", "/api/v3/work_packages/14/available_watchers", bearer("ref_auth_admin")),
    ("aw_admin_11", "/api/v3/work_packages/11/available_watchers", bearer("ref_auth_admin")),
    ("aw_admin_38", "/api/v3/work_packages/38/available_watchers", bearer("ref_auth_admin")),
    ("aw_admin_39", "/api/v3/work_packages/39/available_watchers", bearer("ref_auth_admin")),
    ("aw_admin_38_page2_size2", "/api/v3/work_packages/38/available_watchers?offset=2&pageSize=2", bearer("ref_auth_admin")),
    ("aw_admin_38_size3", "/api/v3/work_packages/38/available_watchers?pageSize=3", bearer("ref_auth_admin")),
    ("aw_admin_38_offset_big", "/api/v3/work_packages/38/available_watchers?offset=99&pageSize=2", bearer("ref_auth_admin")),
    ("aw_member_38", "/api/v3/work_packages/38/available_watchers", bearer("ref_auth_member")),
    ("aw_share_38", "/api/v3/work_packages/38/available_watchers", bearer("ref_auth_share")),
    ("aw_member_14", "/api/v3/work_packages/14/available_watchers", bearer("ref_auth_member")),
    ("aw_outsider_38", "/api/v3/work_packages/38/available_watchers", bearer("ref_auth_outsider")),
    ("aw_admin_999", "/api/v3/work_packages/999/available_watchers", bearer("ref_auth_admin")),
    ("aw_admin_abc", "/api/v3/work_packages/abc/available_watchers", bearer("ref_auth_admin")),
    ("aw_anonymous_14", "/api/v3/work_packages/14/available_watchers", None),
    ("aw_invalid_14", "/api/v3/work_packages/14/available_watchers", {"Authorization": "Bearer opapi-invalid"}),
    ("aw_session_member_38", "/api/v3/work_packages/38/available_watchers", session_cookie("valid_member")),
    ("aw_session_expired_14", "/api/v3/work_packages/14/available_watchers", session_cookie("expired_member")),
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
manifest = {"base_url": BASE, "tag": "work_packages_available_watchers", "cases": []}
for name, path, headers in CASES:
    rec = call(path, headers)
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(rec, f, ensure_ascii=False, indent=2); f.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
    json.dump(manifest, f, ensure_ascii=False, indent=2); f.write("\n")
print("cases:", len(manifest["cases"]))
