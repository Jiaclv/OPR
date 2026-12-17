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
    ("query_3_admin", "/api/v3/queries/3", ADMIN),
    ("query_4_admin", "/api/v3/queries/4", ADMIN),
    ("query_5_admin", "/api/v3/queries/5", ADMIN),
    ("query_6_admin", "/api/v3/queries/6", ADMIN),
    ("query_7_admin", "/api/v3/queries/7", ADMIN),
    ("query_8_admin", "/api/v3/queries/8", ADMIN),
    ("query_9_admin", "/api/v3/queries/9", ADMIN),
    ("query_10_admin", "/api/v3/queries/10", ADMIN),
    ("query_11_admin", "/api/v3/queries/11", ADMIN),
    ("query_12_admin", "/api/v3/queries/12", ADMIN),
    ("query_13_admin", "/api/v3/queries/13", ADMIN),
    ("query_14_admin", "/api/v3/queries/14", ADMIN),
    ("query_15_admin", "/api/v3/queries/15", ADMIN),
    ("query_16_admin", "/api/v3/queries/16", ADMIN),
    ("query_17_admin", "/api/v3/queries/17", ADMIN),
    ("query_18_admin", "/api/v3/queries/18", ADMIN),
    ("query_19_admin", "/api/v3/queries/19", ADMIN),
    ("query_20_admin", "/api/v3/queries/20", ADMIN),
    ("query_21_admin", "/api/v3/queries/21", ADMIN),
    ("query_22_admin", "/api/v3/queries/22", ADMIN),
    ("query_23_admin", "/api/v3/queries/23", ADMIN),
    ("query_24_admin", "/api/v3/queries/24", ADMIN),
    ("query_25_admin", "/api/v3/queries/25", ADMIN),
    ("query_26_admin", "/api/v3/queries/26", ADMIN),
    ("query_27_admin", "/api/v3/queries/27", ADMIN),
    ("query_28_admin", "/api/v3/queries/28", ADMIN),
    ("query3_member", "/api/v3/queries/3", MEMBER),
    ("query3_outsider", "/api/v3/queries/3", OUTSIDER),
    ("query3_share", "/api/v3/queries/3", SHARE),
    ("query3_anonymous", "/api/v3/queries/3", NONE),
    ("query3_invalid_token", "/api/v3/queries/3", INVALID),
    ("query3_session_expired", "/api/v3/queries/3", EXPIRED),
    ("query3_session_member", "/api/v3/queries/3", SESSION_MEMBER),
    ("query17_member", "/api/v3/queries/17", MEMBER),
    ("query17_outsider", "/api/v3/queries/17", OUTSIDER),
    ("query999_admin", "/api/v3/queries/999", ADMIN),
    ("query_abc_admin", "/api/v3/queries/abc", ADMIN),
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
manifest = {"base_url": BASE, "tag": "project_queries", "cases": []}
for name, path, headers in CASES:
    rec = call(path, headers)
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(rec, f, ensure_ascii=False, indent=2); f.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
    json.dump(manifest, f, ensure_ascii=False, indent=2); f.write("\n")
print("cases:", len(manifest["cases"]))
