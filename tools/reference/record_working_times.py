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
    ("wh_admin_self_u4", "/api/v3/users/4/working_hours", bearer("ref_auth_admin")),
    ("wh_admin_u5", "/api/v3/users/5/working_hours", bearer("ref_auth_admin")),
    ("wh_admin_me", "/api/v3/users/me/working_hours", bearer("ref_auth_admin")),
    ("wh_admin_login_u5", "/api/v3/users/ref_member/working_hours", bearer("ref_auth_admin")),
    ("wh_member_self_u5", "/api/v3/users/5/working_hours", bearer("ref_auth_member")),
    ("wh_member_me", "/api/v3/users/me/working_hours", bearer("ref_auth_member")),
    ("wh_member_login_self", "/api/v3/users/ref_member/working_hours", bearer("ref_auth_member")),
    ("wh_outsider_self_u7", "/api/v3/users/7/working_hours", bearer("ref_auth_outsider")),
    ("wh_share_self_u6", "/api/v3/users/6/working_hours", bearer("ref_auth_share")),
    ("wh_member_other_visible_u9", "/api/v3/users/9/working_hours", bearer("ref_auth_member")),
    ("wh_member_other_admin_u4", "/api/v3/users/4/working_hours", bearer("ref_auth_member")),
    ("wh_member_missing_999", "/api/v3/users/999/working_hours", bearer("ref_auth_member")),
    ("wh_admin_missing_999", "/api/v3/users/999/working_hours", bearer("ref_auth_admin")),
    ("wh_admin_invalid_abc", "/api/v3/users/abc/working_hours", bearer("ref_auth_admin")),
    ("wh_anonymous", "/api/v3/users/4/working_hours", None),
    ("wh_invalid_token", "/api/v3/users/4/working_hours", {"Authorization": "Bearer opapi-invalid"}),
    ("wh_session_member_self", "/api/v3/users/5/working_hours", session_cookie("valid_member")),
    ("wh_session_member_me", "/api/v3/users/me/working_hours", session_cookie("valid_member")),
    ("wh_session_expired", "/api/v3/users/5/working_hours", session_cookie("expired_member")),
    ("nwt_admin_self_u4", "/api/v3/users/4/non_working_times", bearer("ref_auth_admin")),
    ("nwt_admin_u5", "/api/v3/users/5/non_working_times", bearer("ref_auth_admin")),
    ("nwt_admin_me", "/api/v3/users/me/non_working_times", bearer("ref_auth_admin")),
    ("nwt_admin_login_u5", "/api/v3/users/ref_member/non_working_times", bearer("ref_auth_admin")),
    ("nwt_member_self_u5", "/api/v3/users/5/non_working_times", bearer("ref_auth_member")),
    ("nwt_member_me", "/api/v3/users/me/non_working_times", bearer("ref_auth_member")),
    ("nwt_member_login_self", "/api/v3/users/ref_member/non_working_times", bearer("ref_auth_member")),
    ("nwt_outsider_self_u7", "/api/v3/users/7/non_working_times", bearer("ref_auth_outsider")),
    ("nwt_share_self_u6", "/api/v3/users/6/non_working_times", bearer("ref_auth_share")),
    ("nwt_member_other_visible_u9", "/api/v3/users/9/non_working_times", bearer("ref_auth_member")),
    ("nwt_member_other_admin_u4", "/api/v3/users/4/non_working_times", bearer("ref_auth_member")),
    ("nwt_member_missing_999", "/api/v3/users/999/non_working_times", bearer("ref_auth_member")),
    ("nwt_admin_missing_999", "/api/v3/users/999/non_working_times", bearer("ref_auth_admin")),
    ("nwt_admin_invalid_abc", "/api/v3/users/abc/non_working_times", bearer("ref_auth_admin")),
    ("nwt_anonymous", "/api/v3/users/4/non_working_times", None),
    ("nwt_invalid_token", "/api/v3/users/4/non_working_times", {"Authorization": "Bearer opapi-invalid"}),
    ("nwt_session_member_self", "/api/v3/users/5/non_working_times", session_cookie("valid_member")),
    ("nwt_session_member_me", "/api/v3/users/me/non_working_times", session_cookie("valid_member")),
    ("nwt_session_expired", "/api/v3/users/5/non_working_times", session_cookie("expired_member")),
    ("nwt_year_2025_admin_u5", "/api/v3/users/5/non_working_times?year=2025", bearer("ref_auth_admin")),
    ("nwt_year_2024_member_self", "/api/v3/users/5/non_working_times?year=2024", bearer("ref_auth_member")),
    ("nwt_year_me_2025", "/api/v3/users/me/non_working_times?year=2025", bearer("ref_auth_member")),
    ("nwt_year_invalid", "/api/v3/users/5/non_working_times?year=abc", bearer("ref_auth_admin")),
    ("nwt_year_empty", "/api/v3/users/5/non_working_times?year=", bearer("ref_auth_admin")),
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
manifest = {"base_url": BASE, "tag": "working_times", "cases": []}
for name, path, headers in CASES:
    rec = call(path, headers)
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(rec, f, ensure_ascii=False, indent=2); f.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
    json.dump(manifest, f, ensure_ascii=False, indent=2); f.write("\n")
print("cases:", len(manifest["cases"]))
