import hashlib, json, os, sys, urllib.request, urllib.error

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
SESSIONS = json.load(open(os.path.join(ROOT, "evidence", "T03", "fixtures", "session_info.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options", "allow"]

def bearer(name):
    return {"Authorization": "Bearer " + TOKENS[name]}

def session_cookie(name):
    return {"Cookie": "_open_project_session=" + SESSIONS[name]["cookie"]}

ADMIN = bearer("ref_auth_admin")
MEMBER = bearer("ref_auth_member")
OUTSIDER = bearer("ref_auth_outsider")
SHARE = bearer("ref_auth_share")
INVALID = {"Authorization": "Bearer opapi-invalid"}

CASES = [
    ("recurring_meetings_admin_default", "/api/v3/recurring_meetings", ADMIN),
    ("recurring_meetings_admin_page_empty", "/api/v3/recurring_meetings?pageSize=1&offset=2", ADMIN),
    ("recurring_meetings_admin_filters_empty", "/api/v3/recurring_meetings?filters=%5B%5D", ADMIN),
    ("recurring_meetings_member", "/api/v3/recurring_meetings", MEMBER),
    ("recurring_meetings_outsider", "/api/v3/recurring_meetings", OUTSIDER),
    ("recurring_meetings_share", "/api/v3/recurring_meetings", SHARE),
    ("recurring_meetings_session_member", "/api/v3/recurring_meetings", session_cookie("valid_member")),
    ("recurring_meetings_anonymous", "/api/v3/recurring_meetings", None),
    ("recurring_meetings_invalid_token", "/api/v3/recurring_meetings", INVALID),
    ("recurring_meetings_session_expired", "/api/v3/recurring_meetings", session_cookie("expired_member")),
    ("recurring_meeting1_admin", "/api/v3/recurring_meetings/1", ADMIN),
    ("recurring_meeting1_member", "/api/v3/recurring_meetings/1", MEMBER),
    ("recurring_meeting1_outsider", "/api/v3/recurring_meetings/1", OUTSIDER),
    ("recurring_meeting1_share", "/api/v3/recurring_meetings/1", SHARE),
    ("recurring_meeting1_session_member", "/api/v3/recurring_meetings/1", session_cookie("valid_member")),
    ("recurring_meeting1_anonymous", "/api/v3/recurring_meetings/1", None),
    ("recurring_meeting1_invalid_token", "/api/v3/recurring_meetings/1", INVALID),
    ("recurring_meeting1_session_expired", "/api/v3/recurring_meetings/1", session_cookie("expired_member")),
    ("recurring_meeting999_admin", "/api/v3/recurring_meetings/999", ADMIN),
    ("recurring_meeting_abc_admin", "/api/v3/recurring_meetings/abc", ADMIN),
    ("version1_projects_admin", "/api/v3/versions/1/projects", ADMIN),
    ("version1_projects_admin_page_size2", "/api/v3/versions/1/projects?pageSize=2", ADMIN),
    ("version1_projects_admin_page2", "/api/v3/versions/1/projects?offset=2&pageSize=2", ADMIN),
    ("version1_workspaces_admin", "/api/v3/versions/1/workspaces", ADMIN),
    ("version2_projects_admin", "/api/v3/versions/2/projects", ADMIN),
    ("version1_projects_member", "/api/v3/versions/1/projects", MEMBER),
    ("version1_projects_outsider", "/api/v3/versions/1/projects", OUTSIDER),
    ("version1_projects_share", "/api/v3/versions/1/projects", SHARE),
    ("version1_projects_session_member", "/api/v3/versions/1/projects", session_cookie("valid_member")),
    ("version1_workspaces_member", "/api/v3/versions/1/workspaces", MEMBER),
    ("version999_projects_admin", "/api/v3/versions/999/projects", ADMIN),
    ("version_abc_projects_admin", "/api/v3/versions/abc/projects", ADMIN),
    ("version_abc_projects_anonymous", "/api/v3/versions/abc/projects", None),
    ("version_abc_projects_invalid_token", "/api/v3/versions/abc/projects", INVALID),
    ("version_abc_workspaces_admin", "/api/v3/versions/abc/workspaces", ADMIN),
    ("version1_projects_anonymous", "/api/v3/versions/1/projects", None),
    ("version1_projects_invalid_token", "/api/v3/versions/1/projects", INVALID),
    ("version1_projects_session_expired", "/api/v3/versions/1/projects", session_cookie("expired_member")),
    ("version1_workspaces_anonymous", "/api/v3/versions/1/workspaces", None),
    ("version1_workspaces_outsider", "/api/v3/versions/1/workspaces", OUTSIDER),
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
manifest = {"base_url": BASE, "tag": "recurring_versions", "cases": []}
for name, path, headers in CASES:
    rec = call(path, headers)
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(rec, f, ensure_ascii=False, indent=2); f.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
    json.dump(manifest, f, ensure_ascii=False, indent=2); f.write("\n")
print("cases:", len(manifest["cases"]))
