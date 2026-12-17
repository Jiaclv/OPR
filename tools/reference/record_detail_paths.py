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
    ("whrec_admin", "/api/v3/users/5/working_hours/1", bearer("ref_auth_admin")),
    ("whrec_member_self", "/api/v3/users/5/working_hours/1", bearer("ref_auth_member")),
    ("whrec_member_other", "/api/v3/users/9/working_hours/1", bearer("ref_auth_member")),
    ("whrec_me", "/api/v3/users/me/working_hours/1", bearer("ref_auth_member")),
    ("whrec_login", "/api/v3/users/ref_member/working_hours/1", bearer("ref_auth_admin")),
    ("whrec_abc", "/api/v3/users/5/working_hours/abc", bearer("ref_auth_admin")),
    ("whrec_0", "/api/v3/users/5/working_hours/0", bearer("ref_auth_admin")),
    ("whrec_anonymous", "/api/v3/users/5/working_hours/1", None),
    ("whrec_invalid_token", "/api/v3/users/5/working_hours/1", {"Authorization": "Bearer opapi-invalid"}),
    ("whrec_session_member", "/api/v3/users/5/working_hours/1", session_cookie("valid_member")),
    ("whrec_session_expired", "/api/v3/users/5/working_hours/1", session_cookie("expired_member")),
    ("nwt_admin", "/api/v3/users/5/non_working_times/1", bearer("ref_auth_admin")),
    ("nwt_member_self", "/api/v3/users/5/non_working_times/1", bearer("ref_auth_member")),
    ("nwt_member_other", "/api/v3/users/9/non_working_times/1", bearer("ref_auth_member")),
    ("nwt_me", "/api/v3/users/me/non_working_times/1", bearer("ref_auth_member")),
    ("nwt_login", "/api/v3/users/ref_member/non_working_times/1", bearer("ref_auth_admin")),
    ("nwt_abc", "/api/v3/users/5/non_working_times/abc", bearer("ref_auth_admin")),
    ("nwt_anonymous", "/api/v3/users/5/non_working_times/1", None),
    ("nwt_invalid_token", "/api/v3/users/5/non_working_times/1", {"Authorization": "Bearer opapi-invalid"}),
    ("nwt_session_member", "/api/v3/users/5/non_working_times/1", session_cookie("valid_member")),
    ("nwt_session_expired", "/api/v3/users/5/non_working_times/1", session_cookie("expired_member")),
    ("day_old_admin", "/api/v3/days/2026-01-05", bearer("ref_auth_admin")),
    ("day_old_member", "/api/v3/days/2026-01-05", bearer("ref_auth_member")),
    ("day_old_session", "/api/v3/days/2026-01-05", session_cookie("valid_member")),
    ("day_abc", "/api/v3/days/abc", bearer("ref_auth_admin")),
    ("day_anonymous", "/api/v3/days/2026-01-05", None),
    ("day_invalid_token", "/api/v3/days/2026-01-05", {"Authorization": "Bearer opapi-invalid"}),
    ("day_session_expired", "/api/v3/days/2026-01-05", session_cookie("expired_member")),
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
manifest = {"base_url": BASE, "tag": "detail_paths", "cases": []}
for name, path, headers in CASES:
    rec = call(path, headers)
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(rec, f, ensure_ascii=False, indent=2); f.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
    json.dump(manifest, f, ensure_ascii=False, indent=2); f.write("\n")
print("cases:", len(manifest["cases"]))
