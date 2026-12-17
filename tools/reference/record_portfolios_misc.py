import hashlib, json, os, sys, urllib.request, urllib.error

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
SESSIONS = json.load(open(os.path.join(ROOT, "evidence", "T03", "fixtures", "session_info.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options", "allow"]

ADMIN = {"Authorization": "Bearer " + TOKENS["ref_auth_admin"]}
MEMBER = {"Authorization": "Bearer " + TOKENS["ref_auth_member"]}
OUTSIDER = {"Authorization": "Bearer " + TOKENS["ref_auth_outsider"]}
SHARE = {"Authorization": "Bearer " + TOKENS["ref_auth_share"]}
INVALID = {"Authorization": "Bearer opapi-invalid"}
EXPIRED = {"Cookie": "_open_project_session=" + SESSIONS["expired_member"]["cookie"]}
SESSION_MEMBER = {"Cookie": "_open_project_session=" + SESSIONS["valid_member"]["cookie"]}
NONE = None

CASES = [
    ("portfolios_admin_default", "/api/v3/portfolios", ADMIN),
    ("portfolios_admin_page", "/api/v3/portfolios?pageSize=2&offset=2", ADMIN),
    ("portfolios_admin_filters_empty", "/api/v3/portfolios?filters=%5B%5D", ADMIN),
    ("portfolios_member", "/api/v3/portfolios", MEMBER),
    ("portfolios_outsider", "/api/v3/portfolios", OUTSIDER),
    ("portfolios_share", "/api/v3/portfolios", SHARE),
    ("portfolios_anonymous", "/api/v3/portfolios", NONE),
    ("portfolios_invalid_token", "/api/v3/portfolios", INVALID),
    ("portfolios_session_expired", "/api/v3/portfolios", EXPIRED),
    ("portfolios_session_member", "/api/v3/portfolios", SESSION_MEMBER),
    ("portfolio1_admin", "/api/v3/portfolios/1", ADMIN),
    ("portfolio_abc_admin", "/api/v3/portfolios/abc", ADMIN),
    ("portfolio1_member", "/api/v3/portfolios/1", MEMBER),
    ("portfolio1_anonymous", "/api/v3/portfolios/1", NONE),
    ("portfolio1_invalid_token", "/api/v3/portfolios/1", INVALID),
    ("programs_admin_default", "/api/v3/programs", ADMIN),
    ("programs_admin_page", "/api/v3/programs?pageSize=2&offset=2", ADMIN),
    ("programs_admin_filters_empty", "/api/v3/programs?filters=%5B%5D", ADMIN),
    ("programs_member", "/api/v3/programs", MEMBER),
    ("programs_outsider", "/api/v3/programs", OUTSIDER),
    ("programs_share", "/api/v3/programs", SHARE),
    ("programs_anonymous", "/api/v3/programs", NONE),
    ("programs_invalid_token", "/api/v3/programs", INVALID),
    ("programs_session_expired", "/api/v3/programs", EXPIRED),
    ("programs_session_member", "/api/v3/programs", SESSION_MEMBER),
    ("program1_admin", "/api/v3/programs/1", ADMIN),
    ("program_abc_admin", "/api/v3/programs/abc", ADMIN),
    ("program1_member", "/api/v3/programs/1", MEMBER),
    ("program1_anonymous", "/api/v3/programs/1", NONE),
    ("program1_invalid_token", "/api/v3/programs/1", INVALID),
    ("custom_action1_admin", "/api/v3/custom_actions/1", ADMIN),
    ("custom_action_abc_admin", "/api/v3/custom_actions/abc", ADMIN),
    ("custom_action1_member", "/api/v3/custom_actions/1", MEMBER),
    ("custom_action1_anonymous", "/api/v3/custom_actions/1", NONE),
    ("custom_action1_invalid_token", "/api/v3/custom_actions/1", INVALID),
    ("notification_detail_admin", "/api/v3/notifications/1/details/1", ADMIN),
    ("notification_detail_abc_admin", "/api/v3/notifications/abc/details/abc", ADMIN),
    ("notification_detail_member", "/api/v3/notifications/1/details/1", MEMBER),
    ("notification_detail_anonymous", "/api/v3/notifications/1/details/1", NONE),
    ("notification_detail_invalid_token", "/api/v3/notifications/1/details/1", INVALID),
    ("attachment1_uploaded_admin", "/api/v3/attachments/1/uploaded", ADMIN),
    ("attachment999_uploaded_admin", "/api/v3/attachments/999/uploaded", ADMIN),
    ("attachment1_uploaded_member", "/api/v3/attachments/1/uploaded", MEMBER),
    ("attachment1_uploaded_anonymous", "/api/v3/attachments/1/uploaded", NONE),
    ("attachment1_uploaded_invalid_token", "/api/v3/attachments/1/uploaded", INVALID),
    ("user4_schema_admin", "/api/v3/users/4/schema", ADMIN),
    ("user_abc_schema_admin", "/api/v3/users/abc/schema", ADMIN),
    ("user4_schema_member", "/api/v3/users/4/schema", MEMBER),
    ("user4_schema_anonymous", "/api/v3/users/4/schema", NONE),
    ("user4_schema_invalid_token", "/api/v3/users/4/schema", INVALID),
    ("post1_attachments_admin", "/api/v3/posts/1/attachments", ADMIN),
    ("post_abc_attachments_admin", "/api/v3/posts/abc/attachments", ADMIN),
    ("post1_attachments_member", "/api/v3/posts/1/attachments", MEMBER),
    ("post1_attachments_anonymous", "/api/v3/posts/1/attachments", NONE),
    ("post1_attachments_invalid_token", "/api/v3/posts/1/attachments", INVALID),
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
manifest = {"base_url": BASE, "tag": "portfolios_misc", "cases": []}
for name, path, headers in CASES:
    rec = call(path, headers)
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(rec, f, ensure_ascii=False, indent=2); f.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
    json.dump(manifest, f, ensure_ascii=False, indent=2); f.write("\n")
print("cases:", len(manifest["cases"]))
