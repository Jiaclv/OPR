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
    ("pt_admin_p1", "/api/v3/projects/1/types", bearer("ref_auth_admin")),
    ("pt_admin_p2", "/api/v3/projects/2/types", bearer("ref_auth_admin")),
    ("pt_admin_ws1", "/api/v3/workspaces/1/types", bearer("ref_auth_admin")),
    ("pt_admin_p3_empty", "/api/v3/projects/3/types", bearer("ref_auth_admin")),
    ("pt_admin_identifier3", "/api/v3/projects/ref-p1/types", bearer("ref_auth_admin")),
    ("pt_admin_missing", "/api/v3/projects/999/types", bearer("ref_auth_admin")),
    ("pt_member_p3", "/api/v3/projects/3/types", bearer("ref_auth_member")),
    ("pt_share_p3", "/api/v3/projects/3/types", bearer("ref_auth_share")),
    ("pt_outsider_p3", "/api/v3/projects/3/types", bearer("ref_auth_outsider")),
    ("pt_anonymous", "/api/v3/projects/3/types", None),
    ("pt_invalid_token", "/api/v3/projects/3/types", {"Authorization": "Bearer opapi-invalid"}),
    ("pt_session_member_p3", "/api/v3/projects/3/types", session_cookie("valid_member")),
    ("pt_session_expired", "/api/v3/projects/3/types", session_cookie("expired_member")),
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
manifest = {"base_url": BASE, "tag": "project_types", "cases": []}
for name, path, headers in CASES:
    rec = call(path, headers)
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(rec, f, ensure_ascii=False, indent=2); f.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
    json.dump(manifest, f, ensure_ascii=False, indent=2); f.write("\n")
print("cases:", len(manifest["cases"]))
