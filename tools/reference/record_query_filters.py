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

BASE_PATH = "/api/v3/queries/filters"
CASES = [
    ("qf_admin_status", BASE_PATH + "/status", bearer("ref_auth_admin")),
    ("qf_admin_assignee", BASE_PATH + "/assignee", bearer("ref_auth_admin")),
    ("qf_admin_priority", BASE_PATH + "/priority", bearer("ref_auth_admin")),
    ("qf_admin_project", BASE_PATH + "/project", bearer("ref_auth_admin")),
    ("qf_admin_version", BASE_PATH + "/version", bearer("ref_auth_admin")),
    ("qf_admin_type", BASE_PATH + "/type", bearer("ref_auth_admin")),
    ("qf_admin_subject", BASE_PATH + "/subject", bearer("ref_auth_admin")),
    ("qf_admin_createdAt", BASE_PATH + "/createdAt", bearer("ref_auth_admin")),
    ("qf_admin_updatedAt", BASE_PATH + "/updatedAt", bearer("ref_auth_admin")),
    ("qf_unknown", BASE_PATH + "/unknownFilter", bearer("ref_auth_admin")),
    ("qf_member_status", BASE_PATH + "/status", bearer("ref_auth_member")),
    ("qf_share_status", BASE_PATH + "/status", bearer("ref_auth_share")),
    ("qf_outsider_status", BASE_PATH + "/status", bearer("ref_auth_outsider")),
    ("qf_anonymous", BASE_PATH + "/status", None),
    ("qf_invalid_token", BASE_PATH + "/status", {"Authorization": "Bearer opapi-invalid"}),
    ("qf_session_member", BASE_PATH + "/status", session_cookie("valid_member")),
    ("qf_session_expired", BASE_PATH + "/status", session_cookie("expired_member")),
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
manifest = {"base_url": BASE, "tag": "query_filters", "cases": []}
for name, path, headers in CASES:
    rec = call(path, headers)
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(rec, f, ensure_ascii=False, indent=2); f.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
    json.dump(manifest, f, ensure_ascii=False, indent=2); f.write("\n")
print("cases:", len(manifest["cases"]))
