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
EXPIRED = session_cookie("expired_member")
SESSION_MEMBER = session_cookie("valid_member")
NONE = None

FIS = "/api/v3/queries/filter_instance_schemas"
FIS_WS = "/api/v3/workspaces/{}/queries/filter_instance_schemas"
QS = "/api/v3/queries/schema"
QS_WS = "/api/v3/workspaces/{}/queries/schema"

CASES = [
    ("fis_global_admin", FIS, ADMIN),
    ("fis_global_member", FIS, MEMBER),
    ("fis_global_share", FIS, SHARE),
    ("fis_global_outsider", FIS, OUTSIDER),
    ("fis_global_anonymous", FIS, NONE),
    ("fis_global_invalid_token", FIS, INVALID),
    ("fis_global_session_expired", FIS, EXPIRED),
    ("fis_global_session_member", FIS, SESSION_MEMBER),
    ("fis_ws1_admin", FIS_WS.format(1), ADMIN),
    ("fis_ws1_identifier_admin", FIS_WS.format("demo-project"), ADMIN),
    ("fis_ws2_admin", FIS_WS.format(2), ADMIN),
    ("fis_ws3_admin", FIS_WS.format(3), ADMIN),
    ("fis_ws4_admin", FIS_WS.format(4), ADMIN),
    ("fis_ws1_member", FIS_WS.format(1), MEMBER),
    ("fis_ws3_member", FIS_WS.format(3), MEMBER),
    ("fis_ws3_share", FIS_WS.format(3), SHARE),
    ("fis_ws3_outsider", FIS_WS.format(3), OUTSIDER),
    ("fis_ws99_admin", FIS_WS.format(99), ADMIN),
    ("fis_wsabc_admin", FIS_WS.format("abc"), ADMIN),
    ("fis_ws1_anonymous", FIS_WS.format(1), NONE),
    ("fis_ws1_invalid_token", FIS_WS.format(1), INVALID),
    ("fis_ws1_session_expired", FIS_WS.format(1), EXPIRED),
    ("fis_ws3_session_member", FIS_WS.format(3), SESSION_MEMBER),
    ("qfs_type_admin", FIS + "/type", ADMIN),
    ("qfs_parent_admin", FIS + "/parent", ADMIN),
    ("qfs_manual_sort_admin", FIS + "/manualSort", ADMIN),
    ("qfs_category_admin", FIS + "/category", ADMIN),
    ("qfs_budget_admin", FIS + "/budget", ADMIN),
    ("qfs_sprint_admin", FIS + "/sprint", ADMIN),
    ("qfs_project_phase_admin", FIS + "/projectPhaseDefinition", ADMIN),
    ("qfs_requires_admin", FIS + "/requires", ADMIN),
    ("qfs_label_admin", FIS + "/label", ADMIN),
    ("qfs_subject_or_admin", FIS + "/subjectOr", ADMIN),
    ("qfs_shared_with_me_share", FIS + "/sharedWithMe", SHARE),
    ("qfs_shared_with_user_member", FIS + "/sharedWithUser", MEMBER),
    ("qfs_type_member", FIS + "/type", MEMBER),
    ("qfs_type_share", FIS + "/type", SHARE),
    ("qfs_type_outsider", FIS + "/type", OUTSIDER),
    ("qfs_type_anonymous", FIS + "/type", NONE),
    ("qfs_type_invalid_token", FIS + "/type", INVALID),
    ("qfs_type_session_expired", FIS + "/type", EXPIRED),
    ("qfs_type_session_member", FIS + "/type", SESSION_MEMBER),
    ("qfs_unknown_extended", FIS + "/notAFilter", ADMIN),
    ("qs_global_admin", QS, ADMIN),
    ("qs_global_member", QS, MEMBER),
    ("qs_global_share", QS, SHARE),
    ("qs_global_outsider", QS, OUTSIDER),
    ("qs_global_anonymous", QS, NONE),
    ("qs_global_invalid_token", QS, INVALID),
    ("qs_global_session_expired", QS, EXPIRED),
    ("qs_global_session_member", QS, SESSION_MEMBER),
    ("qs_ws1_admin", QS_WS.format(1), ADMIN),
    ("qs_ws1_identifier_admin", QS_WS.format("demo-project"), ADMIN),
    ("qs_ws2_admin", QS_WS.format(2), ADMIN),
    ("qs_ws3_admin", QS_WS.format(3), ADMIN),
    ("qs_ws4_admin", QS_WS.format(4), ADMIN),
    ("qs_ws1_member", QS_WS.format(1), MEMBER),
    ("qs_ws3_member", QS_WS.format(3), MEMBER),
    ("qs_ws3_share", QS_WS.format(3), SHARE),
    ("qs_ws3_outsider", QS_WS.format(3), OUTSIDER),
    ("qs_ws99_admin", QS_WS.format(99), ADMIN),
    ("qs_wsabc_admin", QS_WS.format("abc"), ADMIN),
    ("qs_ws1_anonymous", QS_WS.format(1), NONE),
    ("qs_ws1_invalid_token", QS_WS.format(1), INVALID),
    ("qs_ws1_session_expired", QS_WS.format(1), EXPIRED),
    ("qs_ws3_session_member", QS_WS.format(3), SESSION_MEMBER),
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
manifest = {"base_url": BASE, "tag": "filter_query_schemas", "cases": []}
for name, path, headers in CASES:
    rec = call(path, headers)
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(rec, f, ensure_ascii=False, indent=2); f.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
    print(name, rec["status"], len(rec["raw_body"]))
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
    json.dump(manifest, f, ensure_ascii=False, indent=2); f.write("\n")
print("cases:", len(manifest["cases"]))
