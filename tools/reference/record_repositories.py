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
    ("branch1_admin", "/api/v3/repository_branches/1", ADMIN),
    ("branch_abc_admin", "/api/v3/repository_branches/abc", ADMIN),
    ("branch1_member", "/api/v3/repository_branches/1", MEMBER),
    ("branch1_outsider", "/api/v3/repository_branches/1", OUTSIDER),
    ("branch1_share", "/api/v3/repository_branches/1", SHARE),
    ("branch1_anonymous", "/api/v3/repository_branches/1", NONE),
    ("branch1_invalid_token", "/api/v3/repository_branches/1", INVALID),
    ("branch1_session_expired", "/api/v3/repository_branches/1", EXPIRED),
    ("commit1_admin", "/api/v3/repository_commits/1", ADMIN),
    ("commit_abc_admin", "/api/v3/repository_commits/abc", ADMIN),
    ("commit1_member", "/api/v3/repository_commits/1", MEMBER),
    ("commit1_outsider", "/api/v3/repository_commits/1", OUTSIDER),
    ("commit1_share", "/api/v3/repository_commits/1", SHARE),
    ("commit1_anonymous", "/api/v3/repository_commits/1", NONE),
    ("commit1_invalid_token", "/api/v3/repository_commits/1", INVALID),
    ("commit1_session_expired", "/api/v3/repository_commits/1", EXPIRED),
    ("issue1_admin", "/api/v3/repository_issues/1", ADMIN),
    ("issue_abc_admin", "/api/v3/repository_issues/abc", ADMIN),
    ("issue1_member", "/api/v3/repository_issues/1", MEMBER),
    ("issue1_outsider", "/api/v3/repository_issues/1", OUTSIDER),
    ("issue1_share", "/api/v3/repository_issues/1", SHARE),
    ("issue1_anonymous", "/api/v3/repository_issues/1", NONE),
    ("issue1_invalid_token", "/api/v3/repository_issues/1", INVALID),
    ("issue1_session_expired", "/api/v3/repository_issues/1", EXPIRED),
    ("merge_request1_admin", "/api/v3/repository_merge_requests/1", ADMIN),
    ("merge_request_abc_admin", "/api/v3/repository_merge_requests/abc", ADMIN),
    ("merge_request1_member", "/api/v3/repository_merge_requests/1", MEMBER),
    ("merge_request1_outsider", "/api/v3/repository_merge_requests/1", OUTSIDER),
    ("merge_request1_share", "/api/v3/repository_merge_requests/1", SHARE),
    ("merge_request1_anonymous", "/api/v3/repository_merge_requests/1", NONE),
    ("merge_request1_invalid_token", "/api/v3/repository_merge_requests/1", INVALID),
    ("merge_request1_session_expired", "/api/v3/repository_merge_requests/1", EXPIRED),
    ("pipeline1_admin", "/api/v3/repository_pipelines/1", ADMIN),
    ("pipeline_abc_admin", "/api/v3/repository_pipelines/abc", ADMIN),
    ("pipeline1_member", "/api/v3/repository_pipelines/1", MEMBER),
    ("pipeline1_outsider", "/api/v3/repository_pipelines/1", OUTSIDER),
    ("pipeline1_share", "/api/v3/repository_pipelines/1", SHARE),
    ("pipeline1_anonymous", "/api/v3/repository_pipelines/1", NONE),
    ("pipeline1_invalid_token", "/api/v3/repository_pipelines/1", INVALID),
    ("pipeline1_session_expired", "/api/v3/repository_pipelines/1", EXPIRED),
    ("merge_request_pipelines_admin", "/api/v3/repository_merge_requests/1/repository_pipelines", ADMIN),
    ("merge_request_pipelines_abc_admin", "/api/v3/repository_merge_requests/abc/repository_pipelines", ADMIN),
    ("merge_request_pipelines_member", "/api/v3/repository_merge_requests/1/repository_pipelines", MEMBER),
    ("merge_request_pipelines_outsider", "/api/v3/repository_merge_requests/1/repository_pipelines", OUTSIDER),
    ("merge_request_pipelines_share", "/api/v3/repository_merge_requests/1/repository_pipelines", SHARE),
    ("merge_request_pipelines_anonymous", "/api/v3/repository_merge_requests/1/repository_pipelines", NONE),
    ("merge_request_pipelines_invalid_token", "/api/v3/repository_merge_requests/1/repository_pipelines", INVALID),
    ("merge_request_pipelines_session_expired", "/api/v3/repository_merge_requests/1/repository_pipelines", EXPIRED),
    ("wp2_repository_branches_admin", "/api/v3/work_packages/2/repository_branches", ADMIN),
    ("wp2_repository_branches_member", "/api/v3/work_packages/2/repository_branches", MEMBER),
    ("wp2_repository_branches_outsider", "/api/v3/work_packages/2/repository_branches", OUTSIDER),
    ("wp38_repository_branches_share", "/api/v3/work_packages/38/repository_branches", SHARE),
    ("wp38_repository_branches_admin", "/api/v3/work_packages/38/repository_branches", ADMIN),
    ("wp2_repository_branches_anonymous", "/api/v3/work_packages/2/repository_branches", NONE),
    ("wp2_repository_branches_invalid_token", "/api/v3/work_packages/2/repository_branches", INVALID),
    ("wp2_repository_branches_session_expired", "/api/v3/work_packages/2/repository_branches", EXPIRED),
    ("wp999_repository_branches_admin", "/api/v3/work_packages/999/repository_branches", ADMIN),
    ("wp2_repository_commits_admin", "/api/v3/work_packages/2/repository_commits", ADMIN),
    ("wp2_repository_commits_member", "/api/v3/work_packages/2/repository_commits", MEMBER),
    ("wp2_repository_commits_outsider", "/api/v3/work_packages/2/repository_commits", OUTSIDER),
    ("wp38_repository_commits_share", "/api/v3/work_packages/38/repository_commits", SHARE),
    ("wp38_repository_commits_admin", "/api/v3/work_packages/38/repository_commits", ADMIN),
    ("wp2_repository_commits_anonymous", "/api/v3/work_packages/2/repository_commits", NONE),
    ("wp2_repository_commits_invalid_token", "/api/v3/work_packages/2/repository_commits", INVALID),
    ("wp2_repository_commits_session_expired", "/api/v3/work_packages/2/repository_commits", EXPIRED),
    ("wp999_repository_commits_admin", "/api/v3/work_packages/999/repository_commits", ADMIN),
    ("wp2_repository_issues_admin", "/api/v3/work_packages/2/repository_issues", ADMIN),
    ("wp2_repository_issues_member", "/api/v3/work_packages/2/repository_issues", MEMBER),
    ("wp2_repository_issues_outsider", "/api/v3/work_packages/2/repository_issues", OUTSIDER),
    ("wp38_repository_issues_share", "/api/v3/work_packages/38/repository_issues", SHARE),
    ("wp38_repository_issues_admin", "/api/v3/work_packages/38/repository_issues", ADMIN),
    ("wp2_repository_issues_anonymous", "/api/v3/work_packages/2/repository_issues", NONE),
    ("wp2_repository_issues_invalid_token", "/api/v3/work_packages/2/repository_issues", INVALID),
    ("wp2_repository_issues_session_expired", "/api/v3/work_packages/2/repository_issues", EXPIRED),
    ("wp999_repository_issues_admin", "/api/v3/work_packages/999/repository_issues", ADMIN),
    ("wp2_repository_merge_requests_admin", "/api/v3/work_packages/2/repository_merge_requests", ADMIN),
    ("wp2_repository_merge_requests_member", "/api/v3/work_packages/2/repository_merge_requests", MEMBER),
    ("wp2_repository_merge_requests_outsider", "/api/v3/work_packages/2/repository_merge_requests", OUTSIDER),
    ("wp38_repository_merge_requests_share", "/api/v3/work_packages/38/repository_merge_requests", SHARE),
    ("wp38_repository_merge_requests_admin", "/api/v3/work_packages/38/repository_merge_requests", ADMIN),
    ("wp2_repository_merge_requests_anonymous", "/api/v3/work_packages/2/repository_merge_requests", NONE),
    ("wp2_repository_merge_requests_invalid_token", "/api/v3/work_packages/2/repository_merge_requests", INVALID),
    ("wp2_repository_merge_requests_session_expired", "/api/v3/work_packages/2/repository_merge_requests", EXPIRED),
    ("wp999_repository_merge_requests_admin", "/api/v3/work_packages/999/repository_merge_requests", ADMIN),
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
manifest = {"base_url": BASE, "tag": "repositories", "cases": []}
for name, path, headers in CASES:
    rec = call(path, headers)
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(rec, f, ensure_ascii=False, indent=2); f.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
    json.dump(manifest, f, ensure_ascii=False, indent=2); f.write("\n")
print("cases:", len(manifest["cases"]))
