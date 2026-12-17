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
    ("schema_1_1_admin", "/api/v3/work_packages/schemas/1-1", ADMIN),
    ("schema_1_2_admin", "/api/v3/work_packages/schemas/1-2", ADMIN),
    ("schema_1_5_admin", "/api/v3/work_packages/schemas/1-5", ADMIN),
    ("schema_1_6_admin", "/api/v3/work_packages/schemas/1-6", ADMIN),
    ("schema_1_7_admin", "/api/v3/work_packages/schemas/1-7", ADMIN),
    ("schema_2_1_admin", "/api/v3/work_packages/schemas/2-1", ADMIN),
    ("schema_2_2_admin", "/api/v3/work_packages/schemas/2-2", ADMIN),
    ("schema_2_5_admin", "/api/v3/work_packages/schemas/2-5", ADMIN),
    ("schema_2_6_admin", "/api/v3/work_packages/schemas/2-6", ADMIN),
    ("schema_2_7_admin", "/api/v3/work_packages/schemas/2-7", ADMIN),
    ("schema_3_1_admin", "/api/v3/work_packages/schemas/3-1", ADMIN),
    ("schema_3_2_admin", "/api/v3/work_packages/schemas/3-2", ADMIN),
    ("schema_3_5_admin", "/api/v3/work_packages/schemas/3-5", ADMIN),
    ("schema_3_6_admin", "/api/v3/work_packages/schemas/3-6", ADMIN),
    ("schema_3_7_admin", "/api/v3/work_packages/schemas/3-7", ADMIN),
    ("schema_4_1_admin", "/api/v3/work_packages/schemas/4-1", ADMIN),
    ("schema_4_2_admin", "/api/v3/work_packages/schemas/4-2", ADMIN),
    ("schema_4_5_admin", "/api/v3/work_packages/schemas/4-5", ADMIN),
    ("schema_3_1_member", "/api/v3/work_packages/schemas/3-1", MEMBER),
    ("schema_3_2_member", "/api/v3/work_packages/schemas/3-2", MEMBER),
    ("schema_3_5_member", "/api/v3/work_packages/schemas/3-5", MEMBER),
    ("schema_3_6_member", "/api/v3/work_packages/schemas/3-6", MEMBER),
    ("schema_3_7_member", "/api/v3/work_packages/schemas/3-7", MEMBER),
    ("schema_3_1_share", "/api/v3/work_packages/schemas/3-1", SHARE),
    ("schema_3_1_session_member", "/api/v3/work_packages/schemas/3-1", SESSION_MEMBER),
    ("schema_1_1_member", "/api/v3/work_packages/schemas/1-1", MEMBER),
    ("schema_2_1_member", "/api/v3/work_packages/schemas/2-1", MEMBER),
    ("schema_3_1_outsider", "/api/v3/work_packages/schemas/3-1", OUTSIDER),
    ("schema_3_999_admin", "/api/v3/work_packages/schemas/3-999", ADMIN),
    ("schema_999_3_admin", "/api/v3/work_packages/schemas/999-3", ADMIN),
    ("schema_abc_admin", "/api/v3/work_packages/schemas/abc", ADMIN),
    ("schema_1_abc_admin", "/api/v3/work_packages/schemas/1-abc", ADMIN),
    ("schema_1_admin", "/api/v3/work_packages/schemas/1", ADMIN),
    ("schema_dash3_admin", "/api/v3/work_packages/schemas/-3", ADMIN),
    ("schema_1dash_admin", "/api/v3/work_packages/schemas/1-", ADMIN),
    ("schema_abc_3_admin", "/api/v3/work_packages/schemas/abc-3", ADMIN),
    ("schema_1_3_anonymous", "/api/v3/work_packages/schemas/1-3", NONE),
    ("schema_1_3_invalid_token", "/api/v3/work_packages/schemas/1-3", INVALID),
    ("schema_1_3_session_expired", "/api/v3/work_packages/schemas/1-3", EXPIRED),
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
manifest = {"base_url": BASE, "tag": "work_package_schemas", "cases": []}
for name, path, headers in CASES:
    rec = call(path, headers)
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(rec, f, ensure_ascii=False, indent=2); f.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
    json.dump(manifest, f, ensure_ascii=False, indent=2); f.write("\n")
print("cases:", len(manifest["cases"]))
