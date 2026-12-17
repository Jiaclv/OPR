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
    ("meetings_schema_admin", "/api/v3/meetings/schema", ADMIN),
    ("meetings_schema_member", "/api/v3/meetings/schema", MEMBER),
    ("meetings_schema_outsider", "/api/v3/meetings/schema", OUTSIDER),
    ("meetings_schema_share", "/api/v3/meetings/schema", SHARE),
    ("meetings_schema_anonymous", "/api/v3/meetings/schema", None),
    ("meetings_schema_invalid_token", "/api/v3/meetings/schema", INVALID),
    ("meetings_schema_session_member", "/api/v3/meetings/schema", session_cookie("valid_member")),
    ("meetings_schema_session_expired", "/api/v3/meetings/schema", session_cookie("expired_member")),
    ("memberships_schema_admin", "/api/v3/memberships/schema", ADMIN),
    ("memberships_schema_member", "/api/v3/memberships/schema", MEMBER),
    ("memberships_schema_outsider", "/api/v3/memberships/schema", OUTSIDER),
    ("memberships_schema_share", "/api/v3/memberships/schema", SHARE),
    ("memberships_schema_anonymous", "/api/v3/memberships/schema", None),
    ("memberships_schema_invalid_token", "/api/v3/memberships/schema", INVALID),
    ("memberships_schema_session_member", "/api/v3/memberships/schema", session_cookie("valid_member")),
    ("memberships_schema_session_expired", "/api/v3/memberships/schema", session_cookie("expired_member")),
    ("projects_schema_admin", "/api/v3/projects/schema", ADMIN),
    ("projects_schema_member", "/api/v3/projects/schema", MEMBER),
    ("projects_schema_outsider", "/api/v3/projects/schema", OUTSIDER),
    ("projects_schema_share", "/api/v3/projects/schema", SHARE),
    ("projects_schema_anonymous", "/api/v3/projects/schema", None),
    ("projects_schema_invalid_token", "/api/v3/projects/schema", INVALID),
    ("projects_schema_session_member", "/api/v3/projects/schema", session_cookie("valid_member")),
    ("projects_schema_session_expired", "/api/v3/projects/schema", session_cookie("expired_member")),
    ("workspaces_schema_admin", "/api/v3/workspaces/schema", ADMIN),
    ("workspaces_schema_member", "/api/v3/workspaces/schema", MEMBER),
    ("workspaces_schema_outsider", "/api/v3/workspaces/schema", OUTSIDER),
    ("workspaces_schema_anonymous", "/api/v3/workspaces/schema", None),
    ("workspaces_schema_invalid_token", "/api/v3/workspaces/schema", INVALID),
    ("users_schema_admin", "/api/v3/users/schema", ADMIN),
    ("users_schema_member", "/api/v3/users/schema", MEMBER),
    ("users_schema_outsider", "/api/v3/users/schema", OUTSIDER),
    ("users_schema_share", "/api/v3/users/schema", SHARE),
    ("users_schema_anonymous", "/api/v3/users/schema", None),
    ("users_schema_invalid_token", "/api/v3/users/schema", INVALID),
    ("users_schema_session_member", "/api/v3/users/schema", session_cookie("valid_member")),
    ("users_schema_session_expired", "/api/v3/users/schema", session_cookie("expired_member")),
    ("work_package_sums_schema_admin", "/api/v3/work_packages/schemas/sums", ADMIN),
    ("work_package_sums_schema_member", "/api/v3/work_packages/schemas/sums", MEMBER),
    ("work_package_sums_schema_share", "/api/v3/work_packages/schemas/sums", SHARE),
    ("work_package_sums_schema_outsider", "/api/v3/work_packages/schemas/sums", OUTSIDER),
    ("work_package_sums_schema_anonymous", "/api/v3/work_packages/schemas/sums", None),
    ("work_package_sums_schema_invalid_token", "/api/v3/work_packages/schemas/sums", INVALID),
    ("work_package_sums_schema_session_member", "/api/v3/work_packages/schemas/sums", session_cookie("valid_member")),
    ("work_package_sums_schema_session_expired", "/api/v3/work_packages/schemas/sums", session_cookie("expired_member")),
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
manifest = {"base_url": BASE, "tag": "schemas", "cases": []}
for name, path, headers in CASES:
    rec = call(path, headers)
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(rec, f, ensure_ascii=False, indent=2); f.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
    json.dump(manifest, f, ensure_ascii=False, indent=2); f.write("\n")
print("cases:", len(manifest["cases"]))
