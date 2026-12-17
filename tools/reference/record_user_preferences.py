
import hashlib, json, os, sys, urllib.request, urllib.error

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
SESSIONS = json.load(open(os.path.join(ROOT, "evidence", "T03", "fixtures", "session_info.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "location", "www-authenticate", "vary", "x-content-type-options", "x-frame-options"]

class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None

OPENER = urllib.request.build_opener(NoRedirect)

def bearer(name):
    return {"Authorization": "Bearer " + TOKENS[name]}

def session_cookie(name):
    return {"Cookie": "_open_project_session=" + SESSIONS[name]["cookie"]}

CASES = [
    ("pref_admin_u4", "/api/v3/users/4/preferences", bearer("ref_auth_admin")),
    ("pref_admin_u5", "/api/v3/users/5/preferences", bearer("ref_auth_admin")),
    ("pref_admin_me", "/api/v3/users/me/preferences", bearer("ref_auth_admin")),
    ("pref_member_self_u5", "/api/v3/users/5/preferences", bearer("ref_auth_member")),
    ("pref_member_me", "/api/v3/users/me/preferences", bearer("ref_auth_member")),
    ("pref_member_other_u9", "/api/v3/users/9/preferences", bearer("ref_auth_member")),
    ("pref_member_other_u4", "/api/v3/users/4/preferences", bearer("ref_auth_member")),
    ("pref_outsider_self_u7", "/api/v3/users/7/preferences", bearer("ref_auth_outsider")),
    ("pref_admin_999", "/api/v3/users/999/preferences", bearer("ref_auth_admin")),
    ("pref_admin_abc", "/api/v3/users/abc/preferences", bearer("ref_auth_admin")),
    ("pref_anonymous_u4", "/api/v3/users/4/preferences", None),
    ("pref_invalid_me", "/api/v3/users/me/preferences", {"Authorization": "Bearer opapi-invalid"}),
    ("pref_session_member_me", "/api/v3/users/me/preferences", session_cookie("valid_member")),
    ("pref_session_member_u4", "/api/v3/users/4/preferences", session_cookie("valid_member")),
    ("pref_session_expired_me", "/api/v3/users/me/preferences", session_cookie("expired_member")),
    ("mypref_admin", "/api/v3/my_preferences", bearer("ref_auth_admin")),
    ("mypref_member", "/api/v3/my_preferences", bearer("ref_auth_member")),
    ("mypref_anonymous", "/api/v3/my_preferences", None),
]

def call(path, headers):
    req = urllib.request.Request(BASE + path, method="GET")
    for k, v in (headers or {}).items():
        req.add_header(k, v)
    try:
        resp = OPENER.open(req, timeout=30)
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
manifest = {"base_url": BASE, "tag": "user_preferences", "cases": []}
for name, path, headers in CASES:
    rec = call(path, headers)
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(rec, f, ensure_ascii=False, indent=2); f.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
    json.dump(manifest, f, ensure_ascii=False, indent=2); f.write("\n")
print("cases:", len(manifest["cases"]))
