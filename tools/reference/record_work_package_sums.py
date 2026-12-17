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
NONE = None


def q(value):
    return urllib.parse.quote(json.dumps(value, separators=(",", ":")), safe="")


F_STATUS_1 = q([{"status": {"operator": "=", "values": ["1"]}}])

CASES = [
    ("sums_schema_admin", "/api/v3/work_packages/schemas/sums", ADMIN),
    ("sums_schema_member", "/api/v3/work_packages/schemas/sums", MEMBER),
    ("sums_schema_share", "/api/v3/work_packages/schemas/sums", SHARE),
    ("sums_schema_outsider", "/api/v3/work_packages/schemas/sums", OUTSIDER),
    ("sums_schema_anonymous", "/api/v3/work_packages/schemas/sums", NONE),
    ("sums_schema_invalid_token", "/api/v3/work_packages/schemas/sums", INVALID),
    ("sums_schema_session_expired", "/api/v3/work_packages/schemas/sums", EXPIRED),
    ("wp_sums_admin", "/api/v3/work_packages?showSums=true&pageSize=3", ADMIN),
    ("wp_sums_member", "/api/v3/work_packages?showSums=true", MEMBER),
    ("wp_sums_share", "/api/v3/work_packages?showSums=true", SHARE),
    ("wp_sums_page2", "/api/v3/work_packages?showSums=true&pageSize=3&offset=2", ADMIN),
    ("wp_sums_empty_filters", "/api/v3/work_packages?showSums=true&filters=%5B%5D&pageSize=3", ADMIN),
    ("wp_sums_status1", "/api/v3/work_packages?showSums=true&filters=" + F_STATUS_1 + "&pageSize=2", ADMIN),
    ("wp_sums_page_out", "/api/v3/work_packages?showSums=true&pageSize=3&offset=9", ADMIN),
    ("wp_sums_size0", "/api/v3/work_packages?showSums=true&pageSize=0", ADMIN),
    ("wp_sums_ws1", "/api/v3/workspaces/1/work_packages?showSums=true&pageSize=3", ADMIN),
    ("wp_sums_ws2", "/api/v3/workspaces/2/work_packages?showSums=true", ADMIN),
    ("wp_sums_ws3", "/api/v3/workspaces/3/work_packages?showSums=true", ADMIN),
    ("wp_sums_ws4", "/api/v3/workspaces/4/work_packages?showSums=true", ADMIN),
    ("wp_sums_ws3_member", "/api/v3/workspaces/3/work_packages?showSums=true", MEMBER),
    ("qd_sums", "/api/v3/queries/default?showSums=true&pageSize=3", ADMIN),
    ("wqd1_sums", "/api/v3/workspaces/1/queries/default?showSums=true&pageSize=3", ADMIN),
    ("arc_5_sums", "/api/v3/work_packages/5/available_relation_candidates?showSums=true&pageSize=3", ADMIN),
    ("arc_38_member_sums", "/api/v3/work_packages/38/available_relation_candidates?showSums=true", MEMBER),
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
manifest = {"base_url": BASE, "tag": "work_package_sums", "cases": []}
for name, path, headers in CASES:
    rec = call(path, headers)
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(rec, f, ensure_ascii=False, indent=2); f.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
    json.dump(manifest, f, ensure_ascii=False, indent=2); f.write("\n")
print("cases:", len(manifest["cases"]))
