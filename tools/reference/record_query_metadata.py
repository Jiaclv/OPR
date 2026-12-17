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
    ("qc_admin_id", "/api/v3/queries/columns/id", bearer("ref_auth_admin")),
    ("qc_admin_type", "/api/v3/queries/columns/type", bearer("ref_auth_admin")),
    ("qc_admin_subject", "/api/v3/queries/columns/subject", bearer("ref_auth_admin")),
    ("qc_admin_status", "/api/v3/queries/columns/status", bearer("ref_auth_admin")),
    ("qc_admin_startDate", "/api/v3/queries/columns/startDate", bearer("ref_auth_admin")),
    ("qc_admin_dueDate", "/api/v3/queries/columns/dueDate", bearer("ref_auth_admin")),
    ("qc_admin_duration", "/api/v3/queries/columns/duration", bearer("ref_auth_admin")),
    ("qc_admin_assignee", "/api/v3/queries/columns/assignee", bearer("ref_auth_admin")),
    ("qc_unknown", "/api/v3/queries/columns/unknownColumn", bearer("ref_auth_admin")),
    ("qc_member_id", "/api/v3/queries/columns/id", bearer("ref_auth_member")),
    ("qc_share_id", "/api/v3/queries/columns/id", bearer("ref_auth_share")),
    ("qc_outsider_id", "/api/v3/queries/columns/id", bearer("ref_auth_outsider")),
    ("qc_anonymous", "/api/v3/queries/columns/id", None),
    ("qc_invalid_token", "/api/v3/queries/columns/id", {"Authorization": "Bearer opapi-invalid"}),
    ("qc_session_member", "/api/v3/queries/columns/id", session_cookie("valid_member")),
    ("qc_session_expired", "/api/v3/queries/columns/id", session_cookie("expired_member")),
    ("qg_admin_status", "/api/v3/queries/group_bys/status", bearer("ref_auth_admin")),
    ("qg_admin_assignee", "/api/v3/queries/group_bys/assignee", bearer("ref_auth_admin")),
    ("qg_admin_priority", "/api/v3/queries/group_bys/priority", bearer("ref_auth_admin")),
    ("qg_unknown", "/api/v3/queries/group_bys/unknownGroup", bearer("ref_auth_admin")),
    ("qg_member_status", "/api/v3/queries/group_bys/status", bearer("ref_auth_member")),
    ("qg_share_status", "/api/v3/queries/group_bys/status", bearer("ref_auth_share")),
    ("qg_outsider_status", "/api/v3/queries/group_bys/status", bearer("ref_auth_outsider")),
    ("qg_anonymous", "/api/v3/queries/group_bys/status", None),
    ("qg_invalid_token", "/api/v3/queries/group_bys/status", {"Authorization": "Bearer opapi-invalid"}),
    ("qg_session_member", "/api/v3/queries/group_bys/status", session_cookie("valid_member")),
    ("qg_session_expired", "/api/v3/queries/group_bys/status", session_cookie("expired_member")),
    ("qo_admin_o", "/api/v3/queries/operators/o", bearer("ref_auth_admin")),
    ("qo_admin_equals", "/api/v3/queries/operators/%3D", bearer("ref_auth_admin")),
    ("qo_admin_not", "/api/v3/queries/operators/%21", bearer("ref_auth_admin")),
    ("qo_admin_everywhere", "/api/v3/queries/operators/%2A%2A", bearer("ref_auth_admin")),
    ("qo_unknown", "/api/v3/queries/operators/unknownOp", bearer("ref_auth_admin")),
    ("qo_member_o", "/api/v3/queries/operators/o", bearer("ref_auth_member")),
    ("qo_share_o", "/api/v3/queries/operators/o", bearer("ref_auth_share")),
    ("qo_outsider_o", "/api/v3/queries/operators/o", bearer("ref_auth_outsider")),
    ("qo_anonymous", "/api/v3/queries/operators/o", None),
    ("qo_invalid_token", "/api/v3/queries/operators/o", {"Authorization": "Bearer opapi-invalid"}),
    ("qo_session_member", "/api/v3/queries/operators/o", session_cookie("valid_member")),
    ("qo_session_expired", "/api/v3/queries/operators/o", session_cookie("expired_member")),
    ("qs_admin_id_asc", "/api/v3/queries/sort_bys/id-asc", bearer("ref_auth_admin")),
    ("qs_admin_startDate_desc", "/api/v3/queries/sort_bys/startDate-desc", bearer("ref_auth_admin")),
    ("qs_admin_id_desc", "/api/v3/queries/sort_bys/id-desc", bearer("ref_auth_admin")),
    ("qs_admin_invalid_direction", "/api/v3/queries/sort_bys/id-sideways", bearer("ref_auth_admin")),
    ("qs_admin_unknown_column", "/api/v3/queries/sort_bys/unknown-asc", bearer("ref_auth_admin")),
    ("qs_admin_no_dash", "/api/v3/queries/sort_bys/abc", bearer("ref_auth_admin")),
    ("qs_member_id_asc", "/api/v3/queries/sort_bys/id-asc", bearer("ref_auth_member")),
    ("qs_share_id_asc", "/api/v3/queries/sort_bys/id-asc", bearer("ref_auth_share")),
    ("qs_outsider_id_asc", "/api/v3/queries/sort_bys/id-asc", bearer("ref_auth_outsider")),
    ("qs_anonymous", "/api/v3/queries/sort_bys/id-asc", None),
    ("qs_invalid_token", "/api/v3/queries/sort_bys/id-asc", {"Authorization": "Bearer opapi-invalid"}),
    ("qs_session_member", "/api/v3/queries/sort_bys/id-asc", session_cookie("valid_member")),
    ("qs_session_expired", "/api/v3/queries/sort_bys/id-asc", session_cookie("expired_member")),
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
manifest = {"base_url": BASE, "tag": "query_metadata", "cases": []}
for name, path, headers in CASES:
    rec = call(path, headers)
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(rec, f, ensure_ascii=False, indent=2); f.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
    json.dump(manifest, f, ensure_ascii=False, indent=2); f.write("\n")
print("cases:", len(manifest["cases"]))
