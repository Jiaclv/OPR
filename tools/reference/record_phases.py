
import hashlib, json, os, sys, urllib.parse, urllib.request, urllib.error

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
SESSIONS = json.load(open(os.path.join(ROOT, "evidence", "T03", "fixtures", "session_info.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options"]

def bearer(name):
    return {"Authorization": "Bearer " + TOKENS[name]}

def session_cookie(name):
    return {"Cookie": "_open_project_session=" + SESSIONS[name]["cookie"]}

def q(value):
    return urllib.parse.quote(value, safe="~")

def filters_param(items):
    return q(json.dumps(items, separators=(",", ":")))

def sort_param(items):
    return q(json.dumps(items, separators=(",", ":")))

CASES = [
    ("ppd_admin_default", "/api/v3/project_phase_definitions", bearer("ref_auth_admin")),
    ("ppd_admin_filters_empty", "/api/v3/project_phase_definitions?filters=%5B%5D", bearer("ref_auth_admin")),
    ("ppd_admin_offset_page2_size2", "/api/v3/project_phase_definitions?offset=2&pageSize=2", bearer("ref_auth_admin")),
    ("ppd_admin_size0", "/api/v3/project_phase_definitions?pageSize=0", bearer("ref_auth_admin")),
    ("ppd_member_default", "/api/v3/project_phase_definitions", bearer("ref_auth_member")),
    ("ppd_share_forbidden", "/api/v3/project_phase_definitions", bearer("ref_auth_share")),
    ("ppd_outsider_forbidden", "/api/v3/project_phase_definitions", bearer("ref_auth_outsider")),
    ("ppd_anonymous", "/api/v3/project_phase_definitions", None),
    ("ppd_invalid", "/api/v3/project_phase_definitions", {"Authorization": "Bearer opapi-invalid"}),
    ("ppd_session_member", "/api/v3/project_phase_definitions", session_cookie("valid_member")),
    ("ppd_session_expired", "/api/v3/project_phase_definitions", session_cookie("expired_member")),
    ("ppd_filter_unknown", "/api/v3/project_phase_definitions?filters=" + filters_param([{"bogus": {"operator": "=", "values": ["x"]}}]), bearer("ref_auth_admin")),
    ("ppd_filters_malformed", "/api/v3/project_phase_definitions?filters=notjson", bearer("ref_auth_admin")),
    ("ppd_sort_unknown", "/api/v3/project_phase_definitions?sortBy=" + sort_param([["bogus", "asc"]]), bearer("ref_auth_admin")),
    ("ppd_sort_malformed", "/api/v3/project_phase_definitions?sortBy=abc", bearer("ref_auth_admin")),
    ("ppd_admin_1", "/api/v3/project_phase_definitions/1", bearer("ref_auth_admin")),
    ("ppd_admin_4", "/api/v3/project_phase_definitions/4", bearer("ref_auth_admin")),
    ("ppd_admin_999", "/api/v3/project_phase_definitions/999", bearer("ref_auth_admin")),
    ("ppd_admin_abc", "/api/v3/project_phase_definitions/abc", bearer("ref_auth_admin")),
    ("ppd_member_1", "/api/v3/project_phase_definitions/1", bearer("ref_auth_member")),
    ("ppd_outsider_1", "/api/v3/project_phase_definitions/1", bearer("ref_auth_outsider")),
    ("ppd_share_1", "/api/v3/project_phase_definitions/1", bearer("ref_auth_share")),
    ("ppd_anonymous_1", "/api/v3/project_phase_definitions/1", None),
    ("ppd_invalid_1", "/api/v3/project_phase_definitions/1", {"Authorization": "Bearer opapi-invalid"}),
    ("ppd_session_member_1", "/api/v3/project_phase_definitions/1", session_cookie("valid_member")),
    ("ppd_session_expired_1", "/api/v3/project_phase_definitions/1", session_cookie("expired_member")),
    ("pp_admin_1", "/api/v3/project_phases/1", bearer("ref_auth_admin")),
    ("pp_admin_2", "/api/v3/project_phases/2", bearer("ref_auth_admin")),
    ("pp_admin_4", "/api/v3/project_phases/4", bearer("ref_auth_admin")),
    ("pp_admin_999", "/api/v3/project_phases/999", bearer("ref_auth_admin")),
    ("pp_admin_abc", "/api/v3/project_phases/abc", bearer("ref_auth_admin")),
    ("pp_member_1", "/api/v3/project_phases/1", bearer("ref_auth_member")),
    ("pp_share_1", "/api/v3/project_phases/1", bearer("ref_auth_share")),
    ("pp_outsider_1", "/api/v3/project_phases/1", bearer("ref_auth_outsider")),
    ("pp_anonymous_1", "/api/v3/project_phases/1", None),
    ("pp_invalid_1", "/api/v3/project_phases/1", {"Authorization": "Bearer opapi-invalid"}),
    ("pp_session_member_1", "/api/v3/project_phases/1", session_cookie("valid_member")),
    ("pp_session_expired_1", "/api/v3/project_phases/1", session_cookie("expired_member")),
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
manifest = {"base_url": BASE, "tag": "phases", "cases": []}
for name, path, headers in CASES:
    rec = call(path, headers)
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(rec, f, ensure_ascii=False, indent=2); f.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
    json.dump(manifest, f, ensure_ascii=False, indent=2); f.write("\n")
print("cases:", len(manifest["cases"]))
