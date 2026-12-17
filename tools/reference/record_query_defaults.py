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


def q(value):
    return urllib.parse.quote(json.dumps(value, separators=(",", ":")), safe="")


F_STATUS_1 = q([{"status": {"operator": "=", "values": ["1"]}}])
S_STATUS = q([["status", "desc"], ["id", "asc"]])
S_ID_DESC = q([["id", "desc"]])

CASES = [
    ("qd_admin", "/api/v3/queries/default", ADMIN),
    ("qd_member", "/api/v3/queries/default", MEMBER),
    ("qd_share", "/api/v3/queries/default", SHARE),
    ("qd_outsider", "/api/v3/queries/default", OUTSIDER),
    ("qd_anonymous", "/api/v3/queries/default", NONE),
    ("qd_invalid_token", "/api/v3/queries/default", INVALID),
    ("qd_session_expired", "/api/v3/queries/default", EXPIRED),
    ("qd_session_member", "/api/v3/queries/default", SESSION_MEMBER),
    ("qd_page2", "/api/v3/queries/default?pageSize=5&offset=2", ADMIN),
    ("qd_page_out", "/api/v3/queries/default?pageSize=5&offset=9", ADMIN),
    ("qd_size0", "/api/v3/queries/default?pageSize=0", ADMIN),
    ("qd_filter_status", "/api/v3/queries/default?filters=" + F_STATUS_1 + "&pageSize=3", ADMIN),
    ("qd_filters_empty", "/api/v3/queries/default?filters=%5B%5D&pageSize=3", ADMIN),
    ("qd_sort", "/api/v3/queries/default?sortBy=" + S_STATUS + "&pageSize=3", ADMIN),
    ("wqd1_admin", "/api/v3/workspaces/1/queries/default", ADMIN),
    ("wqd1_ident", "/api/v3/workspaces/demo-project/queries/default?pageSize=2", ADMIN),
    ("wqd2_admin", "/api/v3/workspaces/2/queries/default?pageSize=2", ADMIN),
    ("wqd3_admin", "/api/v3/workspaces/3/queries/default", ADMIN),
    ("wqd4_admin", "/api/v3/workspaces/4/queries/default", ADMIN),
    ("wqd99_admin", "/api/v3/workspaces/99/queries/default", ADMIN),
    ("wqdabc_admin", "/api/v3/workspaces/abc/queries/default", ADMIN),
    ("wqd1_member", "/api/v3/workspaces/1/queries/default", MEMBER),
    ("wqd3_member", "/api/v3/workspaces/3/queries/default", MEMBER),
    ("wqd1_share", "/api/v3/workspaces/1/queries/default", SHARE),
    ("wqd3_share", "/api/v3/workspaces/3/queries/default", SHARE),
    ("wqd3_outsider", "/api/v3/workspaces/3/queries/default", OUTSIDER),
    ("wqd1_anonymous", "/api/v3/workspaces/1/queries/default", NONE),
    ("wqd1_filter_status", "/api/v3/workspaces/1/queries/default?filters=" + F_STATUS_1 + "&pageSize=3", ADMIN),
    ("wqd1_sort", "/api/v3/workspaces/1/queries/default?sortBy=" + S_ID_DESC + "&pageSize=2", ADMIN),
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
manifest = {"base_url": BASE, "tag": "query_defaults", "cases": []}
for name, path, headers in CASES:
    rec = call(path, headers)
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(rec, f, ensure_ascii=False, indent=2); f.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
    json.dump(manifest, f, ensure_ascii=False, indent=2); f.write("\n")
print("cases:", len(manifest["cases"]))
