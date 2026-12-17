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
    ("documents_admin_default", "/api/v3/documents", ADMIN),
    ("documents_admin_filters_empty", "/api/v3/documents?filters=%5B%5D", ADMIN),
    ("documents_admin_page", "/api/v3/documents?pageSize=10&offset=2", ADMIN),
    ("documents_member", "/api/v3/documents", MEMBER),
    ("documents_outsider", "/api/v3/documents", OUTSIDER),
    ("documents_share", "/api/v3/documents", SHARE),
    ("documents_anonymous", "/api/v3/documents", NONE),
    ("documents_invalid_token", "/api/v3/documents", INVALID),
    ("documents_session_expired", "/api/v3/documents", EXPIRED),
    ("documents_session_member", "/api/v3/documents", SESSION_MEMBER),
    ("document1_admin", "/api/v3/documents/1", ADMIN),
    ("document_abc_admin", "/api/v3/documents/abc", ADMIN),
    ("document1_member", "/api/v3/documents/1", MEMBER),
    ("document1_anonymous", "/api/v3/documents/1", NONE),
    ("document1_invalid_token", "/api/v3/documents/1", INVALID),
    ("project1_budgets_admin", "/api/v3/projects/1/budgets", ADMIN),
    ("project2_budgets_admin", "/api/v3/projects/2/budgets", ADMIN),
    ("project1_budgets_member", "/api/v3/projects/1/budgets", MEMBER),
    ("project1_budgets_outsider", "/api/v3/projects/1/budgets", OUTSIDER),
    ("project1_budgets_share", "/api/v3/projects/1/budgets", SHARE),
    ("project1_budgets_anonymous", "/api/v3/projects/1/budgets", NONE),
    ("project1_budgets_invalid_token", "/api/v3/projects/1/budgets", INVALID),
    ("project1_budgets_session_expired", "/api/v3/projects/1/budgets", EXPIRED),
    ("project3_budgets_member", "/api/v3/projects/3/budgets", MEMBER),
    ("project999_budgets_admin", "/api/v3/projects/999/budgets", ADMIN),
    ("project_abc_budgets_admin", "/api/v3/projects/abc/budgets", ADMIN),
    ("budget1_admin", "/api/v3/budgets/1", ADMIN),
    ("budget_abc_admin", "/api/v3/budgets/abc", ADMIN),
    ("budget1_member", "/api/v3/budgets/1", MEMBER),
    ("budget1_outsider", "/api/v3/budgets/1", OUTSIDER),
    ("budget1_anonymous", "/api/v3/budgets/1", NONE),
    ("budget1_invalid_token", "/api/v3/budgets/1", INVALID),
    ("budget1_session_expired", "/api/v3/budgets/1", EXPIRED),
    ("principal4_rates_admin", "/api/v3/principals/4/hourly_rates", ADMIN),
    ("principal5_rates_admin", "/api/v3/principals/5/hourly_rates", ADMIN),
    ("principal4_rates_member", "/api/v3/principals/4/hourly_rates", MEMBER),
    ("principal5_rates_member", "/api/v3/principals/5/hourly_rates", MEMBER),
    ("principal4_rates_outsider", "/api/v3/principals/4/hourly_rates", OUTSIDER),
    ("principal4_rates_share", "/api/v3/principals/4/hourly_rates", SHARE),
    ("principal4_rates_anonymous", "/api/v3/principals/4/hourly_rates", NONE),
    ("principal4_rates_invalid_token", "/api/v3/principals/4/hourly_rates", INVALID),
    ("principal4_rates_session_expired", "/api/v3/principals/4/hourly_rates", EXPIRED),
    ("principal999_rates_admin", "/api/v3/principals/999/hourly_rates", ADMIN),
    ("principal_abc_rates_admin", "/api/v3/principals/abc/hourly_rates", ADMIN),
    ("principal4_rate1_admin", "/api/v3/principals/4/hourly_rates/1", ADMIN),
    ("principal5_rate1_member", "/api/v3/principals/5/hourly_rates/1", MEMBER),
    ("principal4_rate1_member", "/api/v3/principals/4/hourly_rates/1", MEMBER),
    ("principal4_rate1_anonymous", "/api/v3/principals/4/hourly_rates/1", NONE),
    ("principal4_rate1_invalid_token", "/api/v3/principals/4/hourly_rates/1", INVALID),
    ("sprints_admin", "/api/v3/sprints", ADMIN),
    ("sprints_member", "/api/v3/sprints", MEMBER),
    ("sprints_outsider", "/api/v3/sprints", OUTSIDER),
    ("sprints_share", "/api/v3/sprints", SHARE),
    ("sprints_anonymous", "/api/v3/sprints", NONE),
    ("sprints_invalid_token", "/api/v3/sprints", INVALID),
    ("sprints_session_expired", "/api/v3/sprints", EXPIRED),
    ("sprint1_admin", "/api/v3/sprints/1", ADMIN),
    ("sprint_abc_admin", "/api/v3/sprints/abc", ADMIN),
    ("sprint1_member", "/api/v3/sprints/1", MEMBER),
    ("sprint1_anonymous", "/api/v3/sprints/1", NONE),
    ("sprint1_invalid_token", "/api/v3/sprints/1", INVALID),
    ("project2_sprints_admin", "/api/v3/projects/2/sprints", ADMIN),
    ("project1_demo_sprints_admin", "/api/v3/projects/demo-project/sprints", ADMIN),
    ("project3_sprints_member", "/api/v3/projects/3/sprints", MEMBER),
    ("project2_sprints_member", "/api/v3/projects/2/sprints", MEMBER),
    ("project3_sprints_admin", "/api/v3/projects/3/sprints", ADMIN),
    ("project999_sprints_admin", "/api/v3/projects/999/sprints", ADMIN),
    ("project_abc_sprints_admin", "/api/v3/projects/abc/sprints", ADMIN),
    ("project2_sprints_anonymous", "/api/v3/projects/2/sprints", NONE),
    ("project2_sprints_invalid_token", "/api/v3/projects/2/sprints", INVALID),
    ("project2_sprints_session_expired", "/api/v3/projects/2/sprints", EXPIRED),
    ("wp2_file_links_admin", "/api/v3/work_packages/2/file_links", ADMIN),
    ("wp2_file_links_admin_filters", "/api/v3/work_packages/2/file_links?filters=%5B%5D&pageSize=10&offset=2", ADMIN),
    ("wp2_file_links_member", "/api/v3/work_packages/2/file_links", MEMBER),
    ("wp2_file_links_outsider", "/api/v3/work_packages/2/file_links", OUTSIDER),
    ("wp2_file_links_anonymous", "/api/v3/work_packages/2/file_links", NONE),
    ("wp2_file_links_invalid_token", "/api/v3/work_packages/2/file_links", INVALID),
    ("wp2_file_links_session_expired", "/api/v3/work_packages/2/file_links", EXPIRED),
    ("wp38_file_links_share", "/api/v3/work_packages/38/file_links", SHARE),
    ("wp999_file_links_admin", "/api/v3/work_packages/999/file_links", ADMIN),
    ("file_link1_admin", "/api/v3/file_links/1", ADMIN),
    ("file_link_abc_admin", "/api/v3/file_links/abc", ADMIN),
    ("file_link1_member", "/api/v3/file_links/1", MEMBER),
    ("file_link1_anonymous", "/api/v3/file_links/1", NONE),
    ("file_link1_invalid_token", "/api/v3/file_links/1", INVALID),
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
manifest = {"base_url": BASE, "tag": "empty_misc", "cases": []}
for name, path, headers in CASES:
    rec = call(path, headers)
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(rec, f, ensure_ascii=False, indent=2); f.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
    json.dump(manifest, f, ensure_ascii=False, indent=2); f.write("\n")
print("cases:", len(manifest["cases"]))
