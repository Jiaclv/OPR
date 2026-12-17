import hashlib, json, os, sys, urllib.parse, urllib.request, urllib.error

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


def filters_url(filters):
    return urllib.parse.quote(json.dumps(filters, separators=(",", ":")), safe="")


def sort_url(sort):
    return urllib.parse.quote(json.dumps(sort, separators=(",", ":")), safe="")


F_STATUS_1 = filters_url([{"status": {"operator": "=", "values": ["1"]}}])
F_TYPE_2 = filters_url([{"type": {"operator": "=", "values": ["2"]}}])
F_ASSIGNEE_4 = filters_url([{"assignee": {"operator": "=", "values": ["4"]}}])
F_VERSION_2 = filters_url([{"targetVersion": {"operator": "=", "values": ["2"]}}])
F_PARENT_2 = filters_url([{"parent": {"operator": "=", "values": ["2"]}}])
F_COMBO = filters_url([
    {"status": {"operator": "=", "values": ["1"]}},
    {"type": {"operator": "=", "values": ["1"]}},
])
F_BAD_OP = filters_url([{"status": {"operator": "zz", "values": []}}])
S_STATUS = sort_url([["status", "desc"], ["id", "asc"]])
S_ID_DESC = sort_url([["id", "desc"]])

CASES = [
    ("wp_admin_default", "/api/v3/work_packages", ADMIN),
    ("wp_admin_page2", "/api/v3/work_packages?pageSize=5&offset=2", ADMIN),
    ("wp_admin_page_out", "/api/v3/work_packages?pageSize=5&offset=9", ADMIN),
    ("wp_admin_size0", "/api/v3/work_packages?pageSize=0", ADMIN),
    ("wp_admin_size_max", "/api/v3/work_packages?pageSize=-1", ADMIN),
    ("wp_admin_filters_empty", "/api/v3/work_packages?filters=%5B%5D", ADMIN),
    ("wp_admin_include_false", "/api/v3/work_packages?includeSubprojects=false&pageSize=3", ADMIN),
    ("wp_admin_hier_false", "/api/v3/work_packages?showHierarchies=false&pageSize=3", ADMIN),
    ("wp_admin_sort_status", "/api/v3/work_packages?sortBy=" + S_STATUS + "&pageSize=5", ADMIN),
    ("wp_admin_sort_id_desc", "/api/v3/work_packages?sortBy=" + S_ID_DESC + "&pageSize=3", ADMIN),
    ("wp_admin_filter_status", "/api/v3/work_packages?filters=" + F_STATUS_1 + "&pageSize=3", ADMIN),
    ("wp_admin_filter_type", "/api/v3/work_packages?filters=" + F_TYPE_2 + "&pageSize=3", ADMIN),
    ("wp_admin_filter_assignee", "/api/v3/work_packages?filters=" + F_ASSIGNEE_4 + "&pageSize=3", ADMIN),
    ("wp_admin_filter_version", "/api/v3/work_packages?filters=" + F_VERSION_2 + "&pageSize=3", ADMIN),
    ("wp_admin_filter_parent", "/api/v3/work_packages?filters=" + F_PARENT_2 + "&pageSize=3", ADMIN),
    ("wp_admin_filter_combo", "/api/v3/work_packages?filters=" + F_COMBO + "&pageSize=3", ADMIN),
    ("wp_admin_filter_bad_op", "/api/v3/work_packages?filters=" + F_BAD_OP, ADMIN),
    ("wp_admin_offset0", "/api/v3/work_packages?offset=0&pageSize=2", ADMIN),
    ("wp_member", "/api/v3/work_packages", MEMBER),
    ("wp_share", "/api/v3/work_packages", SHARE),
    ("wp_outsider", "/api/v3/work_packages", OUTSIDER),
    ("wp_anonymous", "/api/v3/work_packages", NONE),
    ("wp_invalid_token", "/api/v3/work_packages", INVALID),
    ("wp_session_expired", "/api/v3/work_packages", EXPIRED),
    ("wp_session_member", "/api/v3/work_packages", SESSION_MEMBER),
    ("ws1_admin", "/api/v3/workspaces/1/work_packages", ADMIN),
    ("ws1_ident", "/api/v3/workspaces/demo-project/work_packages?pageSize=2", ADMIN),
    ("ws1_page2", "/api/v3/workspaces/1/work_packages?pageSize=4&offset=2", ADMIN),
    ("ws1_filter_type", "/api/v3/workspaces/1/work_packages?filters=" + F_TYPE_2 + "&pageSize=3", ADMIN),
    ("ws2_admin", "/api/v3/workspaces/2/work_packages?pageSize=2", ADMIN),
    ("ws3_admin", "/api/v3/workspaces/3/work_packages?pageSize=2", ADMIN),
    ("ws4_admin", "/api/v3/workspaces/4/work_packages", ADMIN),
    ("ws99_admin", "/api/v3/workspaces/99/work_packages", ADMIN),
    ("wsabc_admin", "/api/v3/workspaces/abc/work_packages", ADMIN),
    ("ws1_member", "/api/v3/workspaces/1/work_packages", MEMBER),
    ("ws3_member", "/api/v3/workspaces/3/work_packages", MEMBER),
    ("ws1_share", "/api/v3/workspaces/1/work_packages", SHARE),
    ("ws3_share", "/api/v3/workspaces/3/work_packages", SHARE),
    ("ws3_outsider", "/api/v3/workspaces/3/work_packages", OUTSIDER),
    ("ws1_anonymous", "/api/v3/workspaces/1/work_packages", NONE),
    ("arc_5_default", "/api/v3/work_packages/5/available_relation_candidates", ADMIN),
    ("arc_5_page2", "/api/v3/work_packages/5/available_relation_candidates?pageSize=3&offset=2", ADMIN),
    ("arc_5_size0", "/api/v3/work_packages/5/available_relation_candidates?pageSize=0", ADMIN),
    ("arc_5_query_presentation", "/api/v3/work_packages/5/available_relation_candidates?query=presentation", ADMIN),
    ("arc_5_query_12", "/api/v3/work_packages/5/available_relation_candidates?query=12", ADMIN),
    ("arc_5_query_scrum", "/api/v3/work_packages/5/available_relation_candidates?query=Scrum%20project", ADMIN),
    ("arc_5_query_todo", "/api/v3/work_packages/5/available_relation_candidates?query=To%20do", ADMIN),
    ("arc_5_query_inprogress", "/api/v3/work_packages/5/available_relation_candidates?query=in%20progress", ADMIN),
    ("arc_5_query_empty", "/api/v3/work_packages/5/available_relation_candidates?query=", ADMIN),
    ("arc_5_type_relates", "/api/v3/work_packages/5/available_relation_candidates?type=relates&pageSize=2", ADMIN),
    ("arc_3_default", "/api/v3/work_packages/3/available_relation_candidates?pageSize=4", ADMIN),
    ("arc_17_default", "/api/v3/work_packages/17/available_relation_candidates?pageSize=4", ADMIN),
    ("arc_38_admin", "/api/v3/work_packages/38/available_relation_candidates?pageSize=3", ADMIN),
    ("arc_38_member", "/api/v3/work_packages/38/available_relation_candidates", MEMBER),
    ("arc_38_share", "/api/v3/work_packages/38/available_relation_candidates", SHARE),
    ("arc_5_member", "/api/v3/work_packages/5/available_relation_candidates", MEMBER),
    ("arc_5_share", "/api/v3/work_packages/5/available_relation_candidates", SHARE),
    ("arc_5_outsider", "/api/v3/work_packages/5/available_relation_candidates", OUTSIDER),
    ("arc_999_admin", "/api/v3/work_packages/999/available_relation_candidates", ADMIN),
    ("arc_abc_admin", "/api/v3/work_packages/abc/available_relation_candidates", ADMIN),
    ("arc_5_anonymous", "/api/v3/work_packages/5/available_relation_candidates", NONE),
    ("arc_5_invalid_token", "/api/v3/work_packages/5/available_relation_candidates", INVALID),
]


def call(path, headers):
    req = urllib.request.Request(BASE + path, method="GET")
    for k, v in (headers or {}).items():
        req.add_header(k, v)
    try:
        with urllib.request.urlopen(req, timeout=60) as resp:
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
manifest = {"base_url": BASE, "tag": "work_package_collections", "cases": []}
for name, path, headers in CASES:
    rec = call(path, headers)
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(rec, f, ensure_ascii=False, indent=2); f.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
    json.dump(manifest, f, ensure_ascii=False, indent=2); f.write("\n")
print("cases:", len(manifest["cases"]))
