
import hashlib, json, os, sys, urllib.request, urllib.error

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
SESSIONS = json.load(open(os.path.join(ROOT, "evidence", "T03", "fixtures", "session_info.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "location", "www-authenticate", "vary", "x-content-type-options", "x-frame-options"]

class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None

OPENER = urllib.request.build_opener(NoRedirect)

def bearer(name):
    return {"Authorization": "Bearer " + TOKENS[name]}

def session_cookie(name):
    return {"Cookie": "_open_project_session=" + SESSIONS[name]["cookie"]}

CASES = [
    ("wprel_admin_14", "/api/v3/work_packages/14/relations", bearer("ref_auth_admin")),
    ("wprel_admin_11", "/api/v3/work_packages/11/relations", bearer("ref_auth_admin")),
    ("wprel_admin_38", "/api/v3/work_packages/38/relations", bearer("ref_auth_admin")),
    ("wprel_member_38", "/api/v3/work_packages/38/relations", bearer("ref_auth_member")),
    ("wprel_share_38", "/api/v3/work_packages/38/relations", bearer("ref_auth_share")),
    ("wprel_member_14", "/api/v3/work_packages/14/relations", bearer("ref_auth_member")),
    ("wprel_share_14", "/api/v3/work_packages/14/relations", bearer("ref_auth_share")),
    ("wprel_outsider_38", "/api/v3/work_packages/38/relations", bearer("ref_auth_outsider")),
    ("wprel_admin_999", "/api/v3/work_packages/999/relations", bearer("ref_auth_admin")),
    ("wprel_admin_abc", "/api/v3/work_packages/abc/relations", bearer("ref_auth_admin")),
    ("wprel_anonymous_14", "/api/v3/work_packages/14/relations", None),
    ("wprel_invalid_14", "/api/v3/work_packages/14/relations", {"Authorization": "Bearer opapi-invalid"}),
    ("wprel_session_member_38", "/api/v3/work_packages/38/relations", session_cookie("valid_member")),
    ("wprel_session_expired_14", "/api/v3/work_packages/14/relations", session_cookie("expired_member")),
    ("wpwatch_admin_14", "/api/v3/work_packages/14/watchers", bearer("ref_auth_admin")),
    ("wpwatch_admin_38", "/api/v3/work_packages/38/watchers", bearer("ref_auth_admin")),
    ("wpwatch_admin_39", "/api/v3/work_packages/39/watchers", bearer("ref_auth_admin")),
    ("wpwatch_member_38", "/api/v3/work_packages/38/watchers", bearer("ref_auth_member")),
    ("wpwatch_share_38", "/api/v3/work_packages/38/watchers", bearer("ref_auth_share")),
    ("wpwatch_outsider_38", "/api/v3/work_packages/38/watchers", bearer("ref_auth_outsider")),
    ("wpwatch_member_14", "/api/v3/work_packages/14/watchers", bearer("ref_auth_member")),
    ("wpwatch_admin_999", "/api/v3/work_packages/999/watchers", bearer("ref_auth_admin")),
    ("wpwatch_admin_abc", "/api/v3/work_packages/abc/watchers", bearer("ref_auth_admin")),
    ("wpwatch_anonymous_14", "/api/v3/work_packages/14/watchers", None),
    ("wpwatch_invalid_14", "/api/v3/work_packages/14/watchers", {"Authorization": "Bearer opapi-invalid"}),
    ("wpwatch_session_member_38", "/api/v3/work_packages/38/watchers", session_cookie("valid_member")),
    ("wpwatch_session_member_14", "/api/v3/work_packages/14/watchers", session_cookie("valid_member")),
    ("wpwatch_session_expired_14", "/api/v3/work_packages/14/watchers", session_cookie("expired_member")),
]

def call(path, headers):
    req = urllib.request.Request(BASE + path, method="GET")
    for k, v in (headers or {}).items():
        req.add_header(k, v)
    try:
        resp = OPENER.open(req, timeout=30)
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
manifest = {"base_url": BASE, "tag": "work_packages_subresources", "cases": []}
for name, path, headers in CASES:
    rec = call(path, headers)
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(rec, f, ensure_ascii=False, indent=2); f.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
    json.dump(manifest, f, ensure_ascii=False, indent=2); f.write("\n")
print("cases:", len(manifest["cases"]))
