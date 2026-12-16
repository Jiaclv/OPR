
import base64, hashlib, json, os, sys, urllib.request, urllib.error

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
SESSIONS = json.load(open(os.path.join(ROOT, "evidence", "T03", "fixtures", "session_info.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options"]

def bearer(name):
    return {"Authorization": "Bearer " + TOKENS[name]}

def basic_apikey(name):
    return {"Authorization": "Basic " + base64.b64encode(("apikey:" + TOKENS[name]).encode()).decode()}

def session_cookie(name):
    return {"Cookie": "_open_project_session=" + SESSIONS[name]["cookie"]}

CASES = [
    ("root_admin_bearer", "/api/v3", bearer("ref_auth_admin")),
    ("root_member_bearer", "/api/v3", bearer("ref_auth_member")),
    ("root_share_bearer", "/api/v3", bearer("ref_auth_share")),
    ("root_outsider_bearer", "/api/v3", bearer("ref_auth_outsider")),
    ("root_anonymous", "/api/v3", None),
    ("root_invalid_bearer", "/api/v3", {"Authorization": "Bearer opapi-invalid"}),
    ("root_session_member", "/api/v3", session_cookie("valid_member")),
    ("root_session_expired", "/api/v3", session_cookie("expired_member")),
    ("users_me_admin_bearer", "/api/v3/users/me", bearer("ref_auth_admin")),
    ("users_me_admin_basic", "/api/v3/users/me", basic_apikey("ref_auth_admin")),
    ("users_me_member_bearer", "/api/v3/users/me", bearer("ref_auth_member")),
    ("users_me_share_bearer", "/api/v3/users/me", bearer("ref_auth_share")),
    ("users_me_outsider_bearer", "/api/v3/users/me", bearer("ref_auth_outsider")),
    ("users_me_anonymous", "/api/v3/users/me", None),
    ("users_me_invalid_bearer", "/api/v3/users/me", {"Authorization": "Bearer opapi-invalid"}),
    ("users_me_session_member", "/api/v3/users/me", session_cookie("valid_member")),
    ("users_me_session_share", "/api/v3/users/me", session_cookie("valid_share")),
    ("users_me_session_expired", "/api/v3/users/me", session_cookie("expired_member")),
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
manifest = {"base_url": BASE, "tag": "root_me", "cases": []}
for name, path, headers in CASES:
    rec = call(path, headers)
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(rec, f, ensure_ascii=False, indent=2); f.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
    json.dump(manifest, f, ensure_ascii=False, indent=2); f.write("\n")
print(json.dumps(manifest, ensure_ascii=False, indent=1))
