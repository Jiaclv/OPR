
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
    ("actatt_admin_5", "/api/v3/activities/5/attachments", bearer("ref_auth_admin")),
    ("actatt_admin_61", "/api/v3/activities/61/attachments", bearer("ref_auth_admin")),
    ("actatt_member_61", "/api/v3/activities/61/attachments", bearer("ref_auth_member")),
    ("actatt_share_61", "/api/v3/activities/61/attachments", bearer("ref_auth_share")),
    ("actatt_session_member_61", "/api/v3/activities/61/attachments", session_cookie("valid_member")),
    ("actatt_admin_21", "/api/v3/activities/21/attachments", bearer("ref_auth_admin")),
    ("actatt_member_13", "/api/v3/activities/13/attachments", bearer("ref_auth_member")),
    ("actatt_outsider_61", "/api/v3/activities/61/attachments", bearer("ref_auth_outsider")),
    ("actatt_admin_999", "/api/v3/activities/999/attachments", bearer("ref_auth_admin")),
    ("actatt_admin_abc", "/api/v3/activities/abc/attachments", bearer("ref_auth_admin")),
    ("actatt_anonymous_61", "/api/v3/activities/61/attachments", None),
    ("actatt_invalid_61", "/api/v3/activities/61/attachments", {"Authorization": "Bearer opapi-invalid"}),
    ("actatt_session_expired_61", "/api/v3/activities/61/attachments", session_cookie("expired_member")),
    ("actemoji_admin_5", "/api/v3/activities/5/emoji_reactions", bearer("ref_auth_admin")),
    ("actemoji_admin_61", "/api/v3/activities/61/emoji_reactions", bearer("ref_auth_admin")),
    ("actemoji_member_61", "/api/v3/activities/61/emoji_reactions", bearer("ref_auth_member")),
    ("actemoji_share_61", "/api/v3/activities/61/emoji_reactions", bearer("ref_auth_share")),
    ("actemoji_session_member_61", "/api/v3/activities/61/emoji_reactions", session_cookie("valid_member")),
    ("actemoji_admin_21", "/api/v3/activities/21/emoji_reactions", bearer("ref_auth_admin")),
    ("actemoji_member_13", "/api/v3/activities/13/emoji_reactions", bearer("ref_auth_member")),
    ("actemoji_outsider_61", "/api/v3/activities/61/emoji_reactions", bearer("ref_auth_outsider")),
    ("actemoji_admin_999", "/api/v3/activities/999/emoji_reactions", bearer("ref_auth_admin")),
    ("actemoji_admin_abc", "/api/v3/activities/abc/emoji_reactions", bearer("ref_auth_admin")),
    ("actemoji_anonymous_61", "/api/v3/activities/61/emoji_reactions", None),
    ("actemoji_invalid_61", "/api/v3/activities/61/emoji_reactions", {"Authorization": "Bearer opapi-invalid"}),
    ("actemoji_session_expired_61", "/api/v3/activities/61/emoji_reactions", session_cookie("expired_member")),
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
manifest = {"base_url": BASE, "tag": "activity_subresources", "cases": []}
for name, path, headers in CASES:
    rec = call(path, headers)
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(rec, f, ensure_ascii=False, indent=2); f.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
    json.dump(manifest, f, ensure_ascii=False, indent=2); f.write("\n")
print("cases:", len(manifest["cases"]))
