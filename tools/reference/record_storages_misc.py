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
    ("project_storages_admin", "/api/v3/project_storages", ADMIN),
    ("project_storages_member", "/api/v3/project_storages", MEMBER),
    ("project_storages_outsider", "/api/v3/project_storages", OUTSIDER),
    ("project_storages_share", "/api/v3/project_storages", SHARE),
    ("project_storages_anonymous", "/api/v3/project_storages", NONE),
    ("project_storages_invalid_token", "/api/v3/project_storages", INVALID),
    ("project_storages_session_expired", "/api/v3/project_storages", EXPIRED),
    ("project_storages_session_member", "/api/v3/project_storages", SESSION_MEMBER),
    ("project_storage1_admin", "/api/v3/project_storages/1", ADMIN),
    ("project_storage_abc_admin", "/api/v3/project_storages/abc", ADMIN),
    ("project_storage1_member", "/api/v3/project_storages/1", MEMBER),
    ("project_storage1_outsider", "/api/v3/project_storages/1", OUTSIDER),
    ("project_storage1_share", "/api/v3/project_storages/1", SHARE),
    ("project_storage1_anonymous", "/api/v3/project_storages/1", NONE),
    ("project_storage1_invalid_token", "/api/v3/project_storages/1", INVALID),
    ("project_storage1_session_expired", "/api/v3/project_storages/1", EXPIRED),
    ("project_storage1_open_admin", "/api/v3/project_storages/1/open", ADMIN),
    ("project_storage1_open_member", "/api/v3/project_storages/1/open", MEMBER),
    ("project_storage1_open_outsider", "/api/v3/project_storages/1/open", OUTSIDER),
    ("project_storage1_open_anonymous", "/api/v3/project_storages/1/open", NONE),
    ("project_storage1_open_invalid_token", "/api/v3/project_storages/1/open", INVALID),
    ("storages_admin", "/api/v3/storages", ADMIN),
    ("storages_member", "/api/v3/storages", MEMBER),
    ("storages_outsider", "/api/v3/storages", OUTSIDER),
    ("storages_share", "/api/v3/storages", SHARE),
    ("storages_anonymous", "/api/v3/storages", NONE),
    ("storages_invalid_token", "/api/v3/storages", INVALID),
    ("storages_session_expired", "/api/v3/storages", EXPIRED),
    ("storages_session_member", "/api/v3/storages", SESSION_MEMBER),
    ("storage1_admin", "/api/v3/storages/1", ADMIN),
    ("storage_abc_admin", "/api/v3/storages/abc", ADMIN),
    ("storage1_member", "/api/v3/storages/1", MEMBER),
    ("storage1_outsider", "/api/v3/storages/1", OUTSIDER),
    ("storage1_share", "/api/v3/storages/1", SHARE),
    ("storage1_anonymous", "/api/v3/storages/1", NONE),
    ("storage1_invalid_token", "/api/v3/storages/1", INVALID),
    ("storage1_session_expired", "/api/v3/storages/1", EXPIRED),
    ("storage1_files_admin", "/api/v3/storages/1/files", ADMIN),
    ("storage1_files_member", "/api/v3/storages/1/files", MEMBER),
    ("storage1_files_outsider", "/api/v3/storages/1/files", OUTSIDER),
    ("storage1_files_anonymous", "/api/v3/storages/1/files", NONE),
    ("storage1_files_invalid_token", "/api/v3/storages/1/files", INVALID),
    ("storage1_open_admin", "/api/v3/storages/1/open", ADMIN),
    ("storage1_open_member", "/api/v3/storages/1/open", MEMBER),
    ("storage1_open_anonymous", "/api/v3/storages/1/open", NONE),
    ("storage1_open_invalid_token", "/api/v3/storages/1/open", INVALID),
    ("storage1_file1_admin", "/api/v3/storages/1/files/1", ADMIN),
    ("storage1_file1_member", "/api/v3/storages/1/files/1", MEMBER),
    ("storage1_file1_anonymous", "/api/v3/storages/1/files/1", NONE),
    ("storage1_file1_invalid_token", "/api/v3/storages/1/files/1", INVALID),
    ("file_link1_download_admin", "/api/v3/file_links/1/download", ADMIN),
    ("file_link1_download_member", "/api/v3/file_links/1/download", MEMBER),
    ("file_link1_download_outsider", "/api/v3/file_links/1/download", OUTSIDER),
    ("file_link1_download_share", "/api/v3/file_links/1/download", SHARE),
    ("file_link1_download_anonymous", "/api/v3/file_links/1/download", NONE),
    ("file_link1_download_invalid_token", "/api/v3/file_links/1/download", INVALID),
    ("file_link1_download_session_expired", "/api/v3/file_links/1/download", EXPIRED),
    ("file_link_abc_download_admin", "/api/v3/file_links/abc/download", ADMIN),
    ("file_link1_open_admin", "/api/v3/file_links/1/open", ADMIN),
    ("file_link1_open_member", "/api/v3/file_links/1/open", MEMBER),
    ("file_link1_open_anonymous", "/api/v3/file_links/1/open", NONE),
    ("file_link1_open_invalid_token", "/api/v3/file_links/1/open", INVALID),
    ("capability1_admin", "/api/v3/capabilities/1", ADMIN),
    ("capability1_member", "/api/v3/capabilities/1", MEMBER),
    ("capability1_outsider", "/api/v3/capabilities/1", OUTSIDER),
    ("capability1_anonymous", "/api/v3/capabilities/1", NONE),
    ("capability1_invalid_token", "/api/v3/capabilities/1", INVALID),
    ("capability_abc_admin", "/api/v3/capabilities/abc", ADMIN),
    ("wp2_activities_emoji_reactions_admin", "/api/v3/work_packages/2/activities_emoji_reactions", ADMIN),
    ("wp2_activities_emoji_reactions_member", "/api/v3/work_packages/2/activities_emoji_reactions", MEMBER),
    ("wp2_activities_emoji_reactions_outsider", "/api/v3/work_packages/2/activities_emoji_reactions", OUTSIDER),
    ("wp38_activities_emoji_reactions_share", "/api/v3/work_packages/38/activities_emoji_reactions", SHARE),
    ("wp2_activities_emoji_reactions_anonymous", "/api/v3/work_packages/2/activities_emoji_reactions", NONE),
    ("wp2_activities_emoji_reactions_invalid_token", "/api/v3/work_packages/2/activities_emoji_reactions", INVALID),
    ("wp2_activities_emoji_reactions_session_expired", "/api/v3/work_packages/2/activities_emoji_reactions", EXPIRED),
    ("wp999_activities_emoji_reactions_admin", "/api/v3/work_packages/999/activities_emoji_reactions", ADMIN),
    ("versions_schema_admin", "/api/v3/versions/schema", ADMIN),
    ("versions_schema_member", "/api/v3/versions/schema", MEMBER),
    ("versions_schema_outsider", "/api/v3/versions/schema", OUTSIDER),
    ("versions_schema_share", "/api/v3/versions/schema", SHARE),
    ("versions_schema_anonymous", "/api/v3/versions/schema", NONE),
    ("versions_schema_invalid_token", "/api/v3/versions/schema", INVALID),
    ("versions_schema_session_expired", "/api/v3/versions/schema", EXPIRED),
    ("versions_schema_session_member", "/api/v3/versions/schema", SESSION_MEMBER),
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
manifest = {"base_url": BASE, "tag": "storages_misc", "cases": []}
for name, path, headers in CASES:
    rec = call(path, headers)
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(rec, f, ensure_ascii=False, indent=2); f.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
    json.dump(manifest, f, ensure_ascii=False, indent=2); f.write("\n")
print("cases:", len(manifest["cases"]))
