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

ADMIN = bearer("ref_auth_admin")
MEMBER = bearer("ref_auth_member")
OUTSIDER = bearer("ref_auth_outsider")
SHARE = bearer("ref_auth_share")
INVALID = {"Authorization": "Bearer opapi-invalid"}
EXPIRED = session_cookie("expired_member")
SESSION_MEMBER = session_cookie("valid_member")
NONE = None

CASES = [
    ("grids_list_admin", "/api/v3/grids", ADMIN),
    ("grids_list_member", "/api/v3/grids", MEMBER),
    ("grids_list_share", "/api/v3/grids", SHARE),
    ("grids_list_outsider", "/api/v3/grids", OUTSIDER),
    ("grids_list_anonymous", "/api/v3/grids", NONE),
    ("grids_list_invalid_token", "/api/v3/grids", INVALID),
    ("grids_list_session_member", "/api/v3/grids", SESSION_MEMBER),
    ("grids_list_session_expired", "/api/v3/grids", EXPIRED),
    ("grids_list_page2", "/api/v3/grids?offset=2&pageSize=3", ADMIN),
    ("grids_list_page_size1", "/api/v3/grids?pageSize=1", ADMIN),
    ("grids_list_page_zero", "/api/v3/grids?pageSize=0", ADMIN),
    ("grids_list_page_neg", "/api/v3/grids?pageSize=-1", ADMIN),
    ("grids_list_offset_only", "/api/v3/grids?offset=5", ADMIN),
    ("grids_list_bad_offset", "/api/v3/grids?offset=abc", ADMIN),
    ("grids_list_page_abc", "/api/v3/grids?pageSize=abc", ADMIN),
    ("grids_list_offset_zero", "/api/v3/grids?offset=0", ADMIN),
    ("grids_list_offset8_size1", "/api/v3/grids?offset=8&pageSize=1", ADMIN),
    ("grids_detail_1_admin", "/api/v3/grids/1", ADMIN),
    ("grids_detail_2_admin", "/api/v3/grids/2", ADMIN),
    ("grids_detail_3_admin", "/api/v3/grids/3", ADMIN),
    ("grids_detail_4_admin", "/api/v3/grids/4", ADMIN),
    ("grids_detail_5_admin", "/api/v3/grids/5", ADMIN),
    ("grids_detail_6_admin", "/api/v3/grids/6", ADMIN),
    ("grids_detail_7_admin", "/api/v3/grids/7", ADMIN),
    ("grids_detail_999_admin", "/api/v3/grids/999", ADMIN),
    ("grids_detail_abc_admin", "/api/v3/grids/abc", ADMIN),
    ("grids_detail_0_admin", "/api/v3/grids/0", ADMIN),
    ("grids_detail_3_member", "/api/v3/grids/3", MEMBER),
    ("grids_detail_6_member", "/api/v3/grids/6", MEMBER),
    ("grids_detail_3_share", "/api/v3/grids/3", SHARE),
    ("grids_detail_6_share", "/api/v3/grids/6", SHARE),
    ("grids_detail_3_outsider", "/api/v3/grids/3", OUTSIDER),
    ("grids_detail_6_outsider", "/api/v3/grids/6", OUTSIDER),
    ("grids_detail_6_anonymous", "/api/v3/grids/6", NONE),
    ("grids_detail_6_invalid_token", "/api/v3/grids/6", INVALID),
    ("grids_detail_3_session_member", "/api/v3/grids/3", SESSION_MEMBER),
    ("grids_detail_6_session_expired", "/api/v3/grids/6", EXPIRED),
    ("grids_attachments_1_admin", "/api/v3/grids/1/attachments", ADMIN),
    ("grids_attachments_6_admin", "/api/v3/grids/6/attachments", ADMIN),
    ("grids_attachments_7_admin", "/api/v3/grids/7/attachments", ADMIN),
    ("grids_attachments_6_member", "/api/v3/grids/6/attachments", MEMBER),
    ("grids_attachments_6_outsider", "/api/v3/grids/6/attachments", OUTSIDER),
    ("grids_attachments_6_anonymous", "/api/v3/grids/6/attachments", NONE),
    ("grids_attachments_6_invalid_token", "/api/v3/grids/6/attachments", INVALID),
    ("grids_attachments_6_session_expired", "/api/v3/grids/6/attachments", EXPIRED),
    ("grids_attachments_999_admin", "/api/v3/grids/999/attachments", ADMIN),
    ("grids_attachments_abc_admin", "/api/v3/grids/abc/attachments", ADMIN),
    ("grids_attachments_abc_anonymous", "/api/v3/grids/abc/attachments", NONE),
    ("attachments_detail_1_admin", "/api/v3/attachments/1", ADMIN),
    ("attachments_detail_2_admin", "/api/v3/attachments/2", ADMIN),
    ("attachments_detail_1_member", "/api/v3/attachments/1", MEMBER),
    ("attachments_detail_2_member", "/api/v3/attachments/2", MEMBER),
    ("attachments_detail_1_share", "/api/v3/attachments/1", SHARE),
    ("attachments_detail_1_outsider", "/api/v3/attachments/1", OUTSIDER),
    ("attachments_detail_1_anonymous", "/api/v3/attachments/1", NONE),
    ("attachments_detail_1_invalid_token", "/api/v3/attachments/1", INVALID),
    ("attachments_detail_1_session_member", "/api/v3/attachments/1", SESSION_MEMBER),
    ("attachments_detail_1_session_expired", "/api/v3/attachments/1", EXPIRED),
    ("attachments_detail_999_admin", "/api/v3/attachments/999", ADMIN),
    ("attachments_detail_abc_admin", "/api/v3/attachments/abc", ADMIN),
    ("attachments_detail_0_admin", "/api/v3/attachments/0", ADMIN),
]

def call(path, headers):
    req = urllib.request.Request(BASE + path, method="GET")
    for k, v in (headers or {}).items():
        req.add_header(k, v)
    try:
        with urllib.request.urlopen(req, timeout=60) as resp:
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
manifest = {"base_url": BASE, "tag": "grids_attachments", "cases": []}
for name, path, headers in CASES:
    rec = call(path, headers)
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(rec, f, ensure_ascii=False, indent=2); f.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
    print(name, rec["status"], len(rec["raw_body"]))
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
    json.dump(manifest, f, ensure_ascii=False, indent=2); f.write("\n")
print("cases:", len(manifest["cases"]))
