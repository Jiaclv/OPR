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

CASES = [
    ("wp_ai_admin_wp1", "/api/v3/work_packages/1/ai_text_actions", bearer("ref_auth_admin")),
    ("wp_ai_admin_wp38", "/api/v3/work_packages/38/ai_text_actions", bearer("ref_auth_admin")),
    ("wp_ai_member_wp1", "/api/v3/work_packages/1/ai_text_actions", bearer("ref_auth_member")),
    ("wp_ai_member_wp38", "/api/v3/work_packages/38/ai_text_actions", bearer("ref_auth_member")),
    ("wp_ai_share_wp38", "/api/v3/work_packages/38/ai_text_actions", bearer("ref_auth_share")),
    ("wp_ai_missing_999", "/api/v3/work_packages/999/ai_text_actions", bearer("ref_auth_admin")),
    ("wp_ai_abc", "/api/v3/work_packages/abc/ai_text_actions", bearer("ref_auth_admin")),
    ("wp_ai_anonymous", "/api/v3/work_packages/1/ai_text_actions", None),
    ("wp_ai_invalid_token", "/api/v3/work_packages/1/ai_text_actions", {"Authorization": "Bearer opapi-invalid"}),
    ("wp_ai_session_member_wp1", "/api/v3/work_packages/1/ai_text_actions", session_cookie("valid_member")),
    ("wp_ai_session_member_wp38", "/api/v3/work_packages/38/ai_text_actions", session_cookie("valid_member")),
    ("wp_ai_session_expired", "/api/v3/work_packages/1/ai_text_actions", session_cookie("expired_member")),
    ("proj_ai_admin_p1_t1", "/api/v3/projects/1/ai_text_actions?typeId=1", bearer("ref_auth_admin")),
    ("proj_ai_admin_p2_t3", "/api/v3/projects/2/ai_text_actions?typeId=3", bearer("ref_auth_admin")),
    ("proj_ai_missing_type", "/api/v3/projects/1/ai_text_actions", bearer("ref_auth_admin")),
    ("proj_ai_bad_type_abc", "/api/v3/projects/1/ai_text_actions?typeId=abc", bearer("ref_auth_admin")),
    ("proj_ai_bad_type_999", "/api/v3/projects/1/ai_text_actions?typeId=999", bearer("ref_auth_admin")),
    ("proj_ai_member_p3_t1", "/api/v3/projects/3/ai_text_actions?typeId=1", bearer("ref_auth_member")),
    ("proj_ai_member_p3_notype", "/api/v3/projects/3/ai_text_actions", bearer("ref_auth_member")),
    ("proj_ai_member_p1_t1", "/api/v3/projects/1/ai_text_actions?typeId=1", bearer("ref_auth_member")),
    ("proj_ai_share_p1_t1", "/api/v3/projects/1/ai_text_actions?typeId=1", bearer("ref_auth_share")),
    ("proj_ai_anonymous", "/api/v3/projects/1/ai_text_actions?typeId=1", None),
    ("proj_ai_invalid_token", "/api/v3/projects/1/ai_text_actions?typeId=1", {"Authorization": "Bearer opapi-invalid"}),
    ("proj_ai_session_member_p3_t1", "/api/v3/projects/3/ai_text_actions?typeId=1", session_cookie("valid_member")),
    ("proj_ai_session_expired", "/api/v3/projects/1/ai_text_actions?typeId=1", session_cookie("expired_member")),
    ("run_admin", "/api/v3/ai_text_transform_runs/abc", bearer("ref_auth_admin")),
    ("run_member", "/api/v3/ai_text_transform_runs/abc", bearer("ref_auth_member")),
    ("run_abc", "/api/v3/ai_text_transform_runs/00000000-0000-0000-0000-000000000000", bearer("ref_auth_admin")),
    ("run_anonymous", "/api/v3/ai_text_transform_runs/abc", None),
    ("run_invalid_token", "/api/v3/ai_text_transform_runs/abc", {"Authorization": "Bearer opapi-invalid"}),
    ("run_session_member", "/api/v3/ai_text_transform_runs/abc", session_cookie("valid_member")),
    ("run_session_expired", "/api/v3/ai_text_transform_runs/abc", session_cookie("expired_member")),
    ("oauth_admin_1", "/api/v3/oauth_client_credentials/1", bearer("ref_auth_admin")),
    ("oauth_admin_abc", "/api/v3/oauth_client_credentials/abc", bearer("ref_auth_admin")),
    ("oauth_member_1", "/api/v3/oauth_client_credentials/1", bearer("ref_auth_member")),
    ("oauth_share_1", "/api/v3/oauth_client_credentials/1", bearer("ref_auth_share")),
    ("oauth_anonymous", "/api/v3/oauth_client_credentials/1", None),
    ("oauth_invalid_token", "/api/v3/oauth_client_credentials/1", {"Authorization": "Bearer opapi-invalid"}),
    ("oauth_session_member", "/api/v3/oauth_client_credentials/1", session_cookie("valid_member")),
    ("oauth_session_expired", "/api/v3/oauth_client_credentials/1", session_cookie("expired_member")),
    ("cf_items_admin_1", "/api/v3/custom_fields/1/items", bearer("ref_auth_admin")),
    ("cf_items_member_1", "/api/v3/custom_fields/1/items", bearer("ref_auth_member")),
    ("cf_items_admin_abc", "/api/v3/custom_fields/abc/items", bearer("ref_auth_admin")),
    ("cf_items_anonymous", "/api/v3/custom_fields/1/items", None),
    ("cf_items_invalid_token", "/api/v3/custom_fields/1/items", {"Authorization": "Bearer opapi-invalid"}),
    ("cf_items_session_member", "/api/v3/custom_fields/1/items", session_cookie("valid_member")),
    ("cf_items_session_expired", "/api/v3/custom_fields/1/items", session_cookie("expired_member")),
    ("cf_item_admin_1", "/api/v3/custom_field_items/1", bearer("ref_auth_admin")),
    ("cf_item_member_1", "/api/v3/custom_field_items/1", bearer("ref_auth_member")),
    ("cf_item_abc", "/api/v3/custom_field_items/abc", bearer("ref_auth_admin")),
    ("cf_item_anonymous", "/api/v3/custom_field_items/1", None),
    ("cf_item_invalid_token", "/api/v3/custom_field_items/1", {"Authorization": "Bearer opapi-invalid"}),
    ("cf_item_session_member", "/api/v3/custom_field_items/1", session_cookie("valid_member")),
    ("cf_item_session_expired", "/api/v3/custom_field_items/1", session_cookie("expired_member")),
    ("cf_branch_admin_1", "/api/v3/custom_field_items/1/branch", bearer("ref_auth_admin")),
    ("cf_branch_member_1", "/api/v3/custom_field_items/1/branch", bearer("ref_auth_member")),
    ("cf_branch_abc", "/api/v3/custom_field_items/abc/branch", bearer("ref_auth_admin")),
    ("cf_branch_anonymous", "/api/v3/custom_field_items/1/branch", None),
    ("cf_branch_invalid_token", "/api/v3/custom_field_items/1/branch", {"Authorization": "Bearer opapi-invalid"}),
    ("cf_branch_session_member", "/api/v3/custom_field_items/1/branch", session_cookie("valid_member")),
    ("cf_branch_session_expired", "/api/v3/custom_field_items/1/branch", session_cookie("expired_member")),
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
manifest = {"base_url": BASE, "tag": "ai_hierarchy_details", "cases": []}
for name, path, headers in CASES:
    rec = call(path, headers)
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(rec, f, ensure_ascii=False, indent=2); f.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
    json.dump(manifest, f, ensure_ascii=False, indent=2); f.write("\n")
print("cases:", len(manifest["cases"]))
