
import base64, hashlib, json, os, sys, urllib.request, urllib.error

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
    ("member_p3", "/api/v3/projects/3", bearer("ref_auth_member")),
    ("admin_p3", "/api/v3/projects/3", bearer("ref_auth_admin")),
    ("share_p3", "/api/v3/projects/3", bearer("ref_auth_share")),
    ("outsider_p3", "/api/v3/projects/3", bearer("ref_auth_outsider")),
    ("member_p3_ident", "/api/v3/projects/ref-p1", bearer("ref_auth_member")),
    ("member_p2", "/api/v3/projects/4", bearer("ref_auth_member")),
    ("admin_p1", "/api/v3/projects/1", bearer("ref_auth_admin")),
    ("admin_p1_ident", "/api/v3/projects/demo-project", bearer("ref_auth_admin")),
    ("admin_p4", "/api/v3/projects/4", bearer("ref_auth_admin")),
    ("member_p1", "/api/v3/projects/1", bearer("ref_auth_member")),
    ("member_p999", "/api/v3/projects/999", bearer("ref_auth_member")),
    ("member_pabc", "/api/v3/projects/abc", bearer("ref_auth_member")),
    ("anonymous_p3", "/api/v3/projects/3", None),
    ("invalid_p3", "/api/v3/projects/3", {"Authorization": "Bearer opapi-invalid"}),
    ("session_member_p3", "/api/v3/projects/3", session_cookie("valid_member")),
    ("session_expired_p3", "/api/v3/projects/3", session_cookie("expired_member")),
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
manifest = {"base_url": BASE, "tag": "project_detail", "cases": []}
for name, path, headers in CASES:
    rec = call(path, headers)
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(rec, f, ensure_ascii=False, indent=2); f.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
    json.dump(manifest, f, ensure_ascii=False, indent=2); f.write("\n")
print(json.dumps(manifest, ensure_ascii=False, indent=1))
