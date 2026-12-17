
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
    ("pwa_ws_admin_1", "/api/v3/workspaces/1/available_assignees", bearer("ref_auth_admin")),
    ("pwa_proj_admin_1", "/api/v3/projects/1/available_assignees", bearer("ref_auth_admin")),
    ("pwa_ws_admin_2", "/api/v3/workspaces/2/available_assignees", bearer("ref_auth_admin")),
    ("pwa_ws_admin_3", "/api/v3/workspaces/3/available_assignees", bearer("ref_auth_admin")),
    ("pwa_ws_admin_4", "/api/v3/workspaces/4/available_assignees", bearer("ref_auth_admin")),
    ("pwa_proj_admin_3", "/api/v3/projects/3/available_assignees", bearer("ref_auth_admin")),
    ("pwa_ws_member_3", "/api/v3/workspaces/3/available_assignees", bearer("ref_auth_member")),
    ("pwa_proj_member_3", "/api/v3/projects/3/available_assignees", bearer("ref_auth_member")),
    ("pwa_ws_share_3", "/api/v3/workspaces/3/available_assignees", bearer("ref_auth_share")),
    ("pwa_ws_outsider_3", "/api/v3/workspaces/3/available_assignees", bearer("ref_auth_outsider")),
    ("pwa_ws_member_1", "/api/v3/workspaces/1/available_assignees", bearer("ref_auth_member")),
    ("pwa_ws_admin_999", "/api/v3/workspaces/999/available_assignees", bearer("ref_auth_admin")),
    ("pwa_ws_admin_abc", "/api/v3/workspaces/abc/available_assignees", bearer("ref_auth_admin")),
    ("pwa_ws_anonymous_1", "/api/v3/workspaces/1/available_assignees", None),
    ("pwa_ws_invalid_1", "/api/v3/workspaces/1/available_assignees", {"Authorization": "Bearer opapi-invalid"}),
    ("pwa_ws_session_member_3", "/api/v3/workspaces/3/available_assignees", session_cookie("valid_member")),
    ("pwa_ws_session_expired_1", "/api/v3/workspaces/1/available_assignees", session_cookie("expired_member")),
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
manifest = {"base_url": BASE, "tag": "project_available_assignees", "cases": []}
for name, path, headers in CASES:
    rec = call(path, headers)
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(rec, f, ensure_ascii=False, indent=2); f.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
    json.dump(manifest, f, ensure_ascii=False, indent=2); f.write("\n")
print("cases:", len(manifest["cases"]))
