import hashlib, json, os, sys, urllib.parse, urllib.request, urllib.error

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
SHARE = bearer("ref_auth_share")
OUTSIDER = bearer("ref_auth_outsider")
INVALID = {"Authorization": "Bearer opapi-invalid"}
EXPIRED = session_cookie("expired_member")
SESSION_MEMBER = session_cookie("valid_member")
NONE = None

def enc(filters):
    return urllib.parse.quote(json.dumps(filters, separators=(",", ":")), safe="")

def id_filter(values, operator="="):
    return [{"id": {"operator": operator, "values": values}}]

def path_with(filters):
    return "/api/v3/work_packages/schemas?filters=" + enc(filters)

CASES = [
    ("schemas_admin_1_1", path_with(id_filter(["1-1"])), ADMIN),
    ("schemas_admin_2_1", path_with(id_filter(["2-1"])), ADMIN),
    ("schemas_admin_3_1", path_with(id_filter(["3-1"])), ADMIN),
    ("schemas_admin_1_2", path_with(id_filter(["1-2"])), ADMIN),
    ("schemas_admin_1_1_3_1", path_with(id_filter(["1-1", "3-1"])), ADMIN),
    ("schemas_admin_3_1_1_1", path_with(id_filter(["3-1", "1-1"])), ADMIN),
    ("schemas_admin_missing_pairs", path_with(id_filter(["999-1", "1-999", "1-1"])), ADMIN),
    ("schemas_admin_duplicate_pairs", path_with(id_filter(["1-1", "1-1"])), ADMIN),
    ("schemas_admin_all_missing", path_with(id_filter(["999-1"])), ADMIN),
    ("schemas_admin_empty_values", path_with(id_filter([])), ADMIN),
    ("schemas_member_3_1", path_with(id_filter(["3-1"])), MEMBER),
    ("schemas_member_1_1_3_1", path_with(id_filter(["1-1", "3-1"])), MEMBER),
    ("schemas_member_1_1", path_with(id_filter(["1-1"])), MEMBER),
    ("schemas_member_3_2", path_with(id_filter(["3-2"])), MEMBER),
    ("schemas_member_3_5", path_with(id_filter(["3-5"])), MEMBER),
    ("schemas_share_3_1", path_with(id_filter(["3-1"])), SHARE),
    ("schemas_share_1_1", path_with(id_filter(["1-1"])), SHARE),
    ("schemas_session_member_3_1", path_with(id_filter(["3-1"])), SESSION_MEMBER),
    ("schemas_no_filters_admin", "/api/v3/work_packages/schemas", ADMIN),
    ("schemas_empty_string_filters_admin", "/api/v3/work_packages/schemas?filters=", ADMIN),
    ("schemas_bad_json_admin", "/api/v3/work_packages/schemas?filters=notjson", ADMIN),
    ("schemas_missing_id_admin", path_with([{"status": {"operator": "=", "values": ["1"]}}]), ADMIN),
    ("schemas_operator_not_eq_admin", path_with(id_filter(["1-1"], "!")), ADMIN),
    ("schemas_invalid_value_admin", path_with(id_filter(["abc"])), ADMIN),
    ("schemas_empty_array_admin", path_with([]), ADMIN),
    ("schemas_empty_object_admin", "/api/v3/work_packages/schemas?filters=" + enc({}), ADMIN),
    ("schemas_number_filters_admin", "/api/v3/work_packages/schemas?filters=123", ADMIN),
    ("schemas_outsider_3_1", path_with(id_filter(["3-1"])), OUTSIDER),
    ("schemas_outsider_no_filters", "/api/v3/work_packages/schemas", OUTSIDER),
    ("schemas_anonymous_3_1", path_with(id_filter(["3-1"])), NONE),
    ("schemas_anonymous_no_filters", "/api/v3/work_packages/schemas", NONE),
    ("schemas_invalid_token_3_1", path_with(id_filter(["3-1"])), INVALID),
    ("schemas_session_expired_3_1", path_with(id_filter(["3-1"])), EXPIRED),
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
manifest = {"base_url": BASE, "tag": "work_package_schema_collection", "cases": []}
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
