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

CASES = [
    ("v1_admin", "/api/v3/views/1", bearer("ref_auth_admin")),
    ("v2_admin", "/api/v3/views/2", bearer("ref_auth_admin")),
    ("v3_admin", "/api/v3/views/3", bearer("ref_auth_admin")),
    ("v4_admin", "/api/v3/views/4", bearer("ref_auth_admin")),
    ("v5_admin", "/api/v3/views/5", bearer("ref_auth_admin")),
    ("v6_admin", "/api/v3/views/6", bearer("ref_auth_admin")),
    ("v7_admin", "/api/v3/views/7", bearer("ref_auth_admin")),
    ("v8_admin", "/api/v3/views/8", bearer("ref_auth_admin")),
    ("v1_member", "/api/v3/views/1", bearer("ref_auth_member")),
    ("v8_member", "/api/v3/views/8", bearer("ref_auth_member")),
    ("v1_share", "/api/v3/views/1", bearer("ref_auth_share")),
    ("v8_outsider", "/api/v3/views/8", bearer("ref_auth_outsider")),
    ("v_missing_999", "/api/v3/views/999", bearer("ref_auth_admin")),
    ("v_abc", "/api/v3/views/abc", bearer("ref_auth_admin")),
    ("v_anonymous", "/api/v3/views/8", None),
    ("v_invalid_token", "/api/v3/views/8", {"Authorization": "Bearer opapi-invalid"}),
    ("v_session_member", "/api/v3/views/1", session_cookie("valid_member")),
    ("v_session_expired", "/api/v3/views/8", session_cookie("expired_member")),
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
manifest = {"base_url": BASE, "tag": "view_detail", "cases": []}
for name, path, headers in CASES:
    rec = call(path, headers)
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(rec, f, ensure_ascii=False, indent=2); f.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
    json.dump(manifest, f, ensure_ascii=False, indent=2); f.write("\n")
print("cases:", len(manifest["cases"]))
