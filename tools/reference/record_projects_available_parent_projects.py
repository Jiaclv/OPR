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

BASE_PATH = "/api/v3/projects/available_parent_projects"
CASES = [
    ("avp_admin_default", BASE_PATH, bearer("ref_auth_admin")),
    ("avp_admin_page2", BASE_PATH + "?pageSize=2&offset=2", bearer("ref_auth_admin")),
    ("avp_admin_of3", BASE_PATH + "?of=3", bearer("ref_auth_admin")),
    ("avp_admin_of4", BASE_PATH + "?of=4", bearer("ref_auth_admin")),
    ("avp_admin_of999", BASE_PATH + "?of=999", bearer("ref_auth_admin")),
    ("avp_admin_ofabc", BASE_PATH + "?of=abc", bearer("ref_auth_admin")),
    ("avp_admin_wt_program", BASE_PATH + "?workspace_type=program", bearer("ref_auth_admin")),
    ("avp_admin_wt_portfolio", BASE_PATH + "?workspace_type=portfolio", bearer("ref_auth_admin")),
    ("avp_member_default", BASE_PATH, bearer("ref_auth_member")),
    ("avp_share_default", BASE_PATH, bearer("ref_auth_share")),
    ("avp_outsider_default", BASE_PATH, bearer("ref_auth_outsider")),
    ("avp_anonymous", BASE_PATH, None),
    ("avp_invalid_token", BASE_PATH, {"Authorization": "Bearer opapi-invalid"}),
    ("avp_session_member", BASE_PATH, session_cookie("valid_member")),
    ("avp_session_expired", BASE_PATH, session_cookie("expired_member")),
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
manifest = {"base_url": BASE, "tag": "projects_available_parent_projects", "cases": []}
for name, path, headers in CASES:
    rec = call(path, headers)
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(rec, f, ensure_ascii=False, indent=2); f.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
    json.dump(manifest, f, ensure_ascii=False, indent=2); f.write("\n")
print("cases:", len(manifest["cases"]))
