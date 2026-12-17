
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
    ("relations_admin_default", "/api/v3/relations", bearer("ref_auth_admin")),
    ("relations_admin_filters_empty", "/api/v3/relations?filters=%5B%5D", bearer("ref_auth_admin")),
    ("relations_admin_page2_size3", "/api/v3/relations?offset=2&pageSize=3", bearer("ref_auth_admin")),
    ("relations_admin_size0", "/api/v3/relations?pageSize=0", bearer("ref_auth_admin")),
    ("relations_admin_filter_involved3", "/api/v3/relations?filters=" + filters_param([{"involved": {"operator": "=", "values": ["3"]}}]), bearer("ref_auth_admin")),
    ("relations_admin_filter_involved_not3", "/api/v3/relations?filters=" + filters_param([{"involved": {"operator": "!", "values": ["3"]}}]), bearer("ref_auth_admin")),
    ("relations_admin_filter_from14", "/api/v3/relations?filters=" + filters_param([{"from": {"operator": "=", "values": ["14"]}}]), bearer("ref_auth_admin")),
    ("relations_admin_filter_to11", "/api/v3/relations?filters=" + filters_param([{"to": {"operator": "=", "values": ["11"]}}]), bearer("ref_auth_admin")),
    ("relations_admin_filter_type_follows", "/api/v3/relations?filters=" + filters_param([{"type": {"operator": "=", "values": ["follows"]}}]), bearer("ref_auth_admin")),
    ("relations_admin_filter_type_precedes", "/api/v3/relations?filters=" + filters_param([{"type": {"operator": "=", "values": ["precedes"]}}]), bearer("ref_auth_admin")),
    ("relations_admin_filter_type_relates", "/api/v3/relations?filters=" + filters_param([{"type": {"operator": "=", "values": ["relates"]}}]), bearer("ref_auth_admin")),
    ("relations_admin_filter_unknown", "/api/v3/relations?filters=" + filters_param([{"bogus": {"operator": "=", "values": ["x"]}}]), bearer("ref_auth_admin")),
    ("relations_admin_filters_malformed", "/api/v3/relations?filters=notjson", bearer("ref_auth_admin")),
    ("relations_admin_sort_id_asc", "/api/v3/relations?sortBy=" + sort_param([["id", "asc"]]), bearer("ref_auth_admin")),
    ("relations_admin_sort_unknown", "/api/v3/relations?sortBy=" + sort_param([["bogus", "asc"]]), bearer("ref_auth_admin")),
    ("relations_admin_sort_malformed", "/api/v3/relations?sortBy=abc", bearer("ref_auth_admin")),
    ("relations_member_default", "/api/v3/relations", bearer("ref_auth_member")),
    ("relations_share_default", "/api/v3/relations", bearer("ref_auth_share")),
    ("relations_outsider_default", "/api/v3/relations", bearer("ref_auth_outsider")),
    ("relations_session_member", "/api/v3/relations", session_cookie("valid_member")),
    ("relations_session_expired", "/api/v3/relations", session_cookie("expired_member")),
    ("relations_anonymous", "/api/v3/relations", None),
    ("relations_invalid", "/api/v3/relations", {"Authorization": "Bearer opapi-invalid"}),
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
manifest = {"base_url": BASE, "tag": "relations", "cases": []}
for name, path, headers in CASES:
    rec = call(path, headers)
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(rec, f, ensure_ascii=False, indent=2); f.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
    json.dump(manifest, f, ensure_ascii=False, indent=2); f.write("\n")
print("cases:", len(manifest["cases"]))
