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
    ("meetings_admin_default", "/api/v3/meetings", bearer("ref_auth_admin")),
    ("meetings_admin_page_next", "/api/v3/meetings?pageSize=2", bearer("ref_auth_admin")),
    ("meetings_admin_page_middle", "/api/v3/meetings?pageSize=2&offset=2", bearer("ref_auth_admin")),
    ("meetings_admin_page_prev", "/api/v3/meetings?pageSize=2&offset=3", bearer("ref_auth_admin")),
    ("meetings_admin_filters_empty", "/api/v3/meetings?filters=%5B%5D", bearer("ref_auth_admin")),
    ("meetings_member", "/api/v3/meetings", bearer("ref_auth_member")),
    ("meetings_outsider", "/api/v3/meetings", bearer("ref_auth_outsider")),
    ("meetings_share", "/api/v3/meetings", bearer("ref_auth_share")),
    ("meetings_anonymous", "/api/v3/meetings", None),
    ("meetings_invalid_token", "/api/v3/meetings", {"Authorization": "Bearer opapi-invalid"}),
    ("meetings_session_member", "/api/v3/meetings", session_cookie("valid_member")),
    ("meetings_session_expired", "/api/v3/meetings", session_cookie("expired_member")),
    ("meeting1_admin", "/api/v3/meetings/1", bearer("ref_auth_admin")),
    ("meeting2_admin", "/api/v3/meetings/2", bearer("ref_auth_admin")),
    ("meeting3_admin", "/api/v3/meetings/3", bearer("ref_auth_admin")),
    ("meeting4_admin", "/api/v3/meetings/4", bearer("ref_auth_admin")),
    ("meeting5_admin", "/api/v3/meetings/5", bearer("ref_auth_admin")),
    ("meeting6_admin", "/api/v3/meetings/6", bearer("ref_auth_admin")),
    ("meeting_missing_999", "/api/v3/meetings/999", bearer("ref_auth_admin")),
    ("meeting_abc", "/api/v3/meetings/abc", bearer("ref_auth_admin")),
    ("meeting1_member", "/api/v3/meetings/1", bearer("ref_auth_member")),
    ("meeting1_outsider", "/api/v3/meetings/1", bearer("ref_auth_outsider")),
    ("meeting1_share", "/api/v3/meetings/1", bearer("ref_auth_share")),
    ("meeting1_anonymous", "/api/v3/meetings/1", None),
    ("meeting1_invalid_token", "/api/v3/meetings/1", {"Authorization": "Bearer opapi-invalid"}),
    ("meeting1_session_member", "/api/v3/meetings/1", session_cookie("valid_member")),
    ("meeting1_session_expired", "/api/v3/meetings/1", session_cookie("expired_member")),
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
manifest = {"base_url": BASE, "tag": "meetings", "cases": []}
for name, path, headers in CASES:
    rec = call(path, headers)
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(rec, f, ensure_ascii=False, indent=2); f.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
    json.dump(manifest, f, ensure_ascii=False, indent=2); f.write("\n")
print("cases:", len(manifest["cases"]))
