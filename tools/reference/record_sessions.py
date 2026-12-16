
import hashlib, json, os, sys, urllib.request, urllib.error

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
INFO = json.load(open(os.path.join(ROOT, "evidence", "T03", "fixtures", "session_info.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options"]

def cookie(name, extra=None):
    header = "_open_project_session=" + INFO[name]["cookie"]
    if extra:
        header = extra + "; " + header
    return {"Cookie": header}

PRE_CASES = [
    ("S04_session_valid_member_list", "/api/v3/statuses", cookie("valid_member")),
    ("S04_session_valid_member_detail", "/api/v3/statuses/1", cookie("valid_member")),
    ("S04_session_valid_member_multi_cookie", "/api/v3/statuses", cookie("valid_member", "foo=bar")),
    ("S04_session_valid_share_list", "/api/v3/statuses", cookie("valid_share")),
    ("S04_session_valid_outsider_list", "/api/v3/statuses", cookie("valid_outsider")),
    ("S04_session_valid_locked_list", "/api/v3/statuses", cookie("valid_locked")),
    ("S04_session_valid_deleted_list", "/api/v3/statuses", cookie("valid_deleted")),
    ("S04_session_expired_member_list", "/api/v3/statuses", cookie("expired_member")),
    ("S04_session_unknown_cookie_list", "/api/v3/statuses", {"Cookie": "_open_project_session=22222222222222222222222222222222"}),
    ("S04_session_revoke_before_list", "/api/v3/statuses", cookie("revoke_member")),
    ("S04_session_valid_member_second_list", "/api/v3/statuses", cookie("valid_member_second")),
]

POST_CASES = [
    ("S04_session_revoked_cookie_list", "/api/v3/statuses", cookie("revoke_member")),
    ("S04_session_valid_member_post_list", "/api/v3/statuses", cookie("valid_member")),
    ("S04_session_expired_post_list", "/api/v3/statuses", cookie("expired_member")),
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

out_dir, phase = sys.argv[1], sys.argv[2]
cases = PRE_CASES if phase == "pre" else POST_CASES
os.makedirs(out_dir, exist_ok=True)
manifest = {"base_url": BASE, "tag": phase, "cases": []}
for name, path, headers in cases:
    rec = call(path, headers)
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(rec, f, ensure_ascii=False, indent=2); f.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
    json.dump(manifest, f, ensure_ascii=False, indent=2); f.write("\n")
print(json.dumps(manifest, ensure_ascii=False, indent=1))
