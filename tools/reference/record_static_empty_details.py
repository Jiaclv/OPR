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
    ("cap_admin", "/api/v3/capabilities/contexts/global", bearer("ref_auth_admin")),
    ("cap_member", "/api/v3/capabilities/contexts/global", bearer("ref_auth_member")),
    ("cap_share", "/api/v3/capabilities/contexts/global", bearer("ref_auth_share")),
    ("cap_anonymous", "/api/v3/capabilities/contexts/global", None),
    ("cap_invalid_token", "/api/v3/capabilities/contexts/global", {"Authorization": "Bearer opapi-invalid"}),
    ("cap_session_member", "/api/v3/capabilities/contexts/global", session_cookie("valid_member")),
    ("cap_session_expired", "/api/v3/capabilities/contexts/global", session_cookie("expired_member")),
    ("cap_params", "/api/v3/capabilities/contexts/global?foo=bar", bearer("ref_auth_admin")),
    ("ai_admin", "/api/v3/ai_text_actions", bearer("ref_auth_admin")),
    ("ai_member", "/api/v3/ai_text_actions", bearer("ref_auth_member")),
    ("ai_share", "/api/v3/ai_text_actions", bearer("ref_auth_share")),
    ("ai_outsider", "/api/v3/ai_text_actions", bearer("ref_auth_outsider")),
    ("ai_anonymous", "/api/v3/ai_text_actions", None),
    ("ai_invalid_token", "/api/v3/ai_text_actions", {"Authorization": "Bearer opapi-invalid"}),
    ("ai_session_member", "/api/v3/ai_text_actions", session_cookie("valid_member")),
    ("ai_session_expired", "/api/v3/ai_text_actions", session_cookie("expired_member")),
    ("ai_params", "/api/v3/ai_text_actions?pageSize=5&filters=%5B%5D", bearer("ref_auth_admin")),
    ("rev_admin", "/api/v3/revisions/1", bearer("ref_auth_admin")),
    ("rev_member", "/api/v3/revisions/1", bearer("ref_auth_member")),
    ("rev_abc", "/api/v3/revisions/abc", bearer("ref_auth_admin")),
    ("rev_anonymous", "/api/v3/revisions/1", None),
    ("rev_invalid_token", "/api/v3/revisions/1", {"Authorization": "Bearer opapi-invalid"}),
    ("rev_session_member", "/api/v3/revisions/1", session_cookie("valid_member")),
    ("rev_session_expired", "/api/v3/revisions/1", session_cookie("expired_member")),
    ("cf_admin", "/api/v3/custom_fields/1", bearer("ref_auth_admin")),
    ("cf_member", "/api/v3/custom_fields/1", bearer("ref_auth_member")),
    ("cf_abc", "/api/v3/custom_fields/abc", bearer("ref_auth_admin")),
    ("cf_anonymous", "/api/v3/custom_fields/1", None),
    ("cf_invalid_token", "/api/v3/custom_fields/1", {"Authorization": "Bearer opapi-invalid"}),
    ("cf_session_member", "/api/v3/custom_fields/1", session_cookie("valid_member")),
    ("cf_session_expired", "/api/v3/custom_fields/1", session_cookie("expired_member")),
    ("co_admin", "/api/v3/custom_options/1", bearer("ref_auth_admin")),
    ("co_member", "/api/v3/custom_options/1", bearer("ref_auth_member")),
    ("co_abc", "/api/v3/custom_options/abc", bearer("ref_auth_admin")),
    ("co_anonymous", "/api/v3/custom_options/1", None),
    ("co_invalid_token", "/api/v3/custom_options/1", {"Authorization": "Bearer opapi-invalid"}),
    ("co_session_member", "/api/v3/custom_options/1", session_cookie("valid_member")),
    ("co_session_expired", "/api/v3/custom_options/1", session_cookie("expired_member")),
    ("post_admin", "/api/v3/posts/1", bearer("ref_auth_admin")),
    ("post_member", "/api/v3/posts/1", bearer("ref_auth_member")),
    ("post_abc", "/api/v3/posts/abc", bearer("ref_auth_admin")),
    ("post_anonymous", "/api/v3/posts/1", None),
    ("post_invalid_token", "/api/v3/posts/1", {"Authorization": "Bearer opapi-invalid"}),
    ("post_session_member", "/api/v3/posts/1", session_cookie("valid_member")),
    ("post_session_expired", "/api/v3/posts/1", session_cookie("expired_member")),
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
manifest = {"base_url": BASE, "tag": "static_empty_details", "cases": []}
for name, path, headers in CASES:
    rec = call(path, headers)
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(rec, f, ensure_ascii=False, indent=2); f.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
    json.dump(manifest, f, ensure_ascii=False, indent=2); f.write("\n")
print("cases:", len(manifest["cases"]))
