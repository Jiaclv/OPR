import hashlib, json, os, sys, urllib.request, urllib.error, urllib.parse

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
SESSIONS = json.load(open(os.path.join(ROOT, "evidence", "T03", "fixtures", "session_info.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options", "allow"]

def bearer(name):
    return {"Authorization": "Bearer " + TOKENS[name]}

def session_cookie(name):
    return {"Cookie": "_open_project_session=" + SESSIONS[name]["cookie"]}

def q(filters):
    return urllib.parse.quote(json.dumps(filters, separators=(",", ":")), safe="")

def days_path(filters):
    return "/api/v3/days?filters=" + q(filters)

CASES = [
    ("days_date_range", days_path([{"date": {"operator": "<>d", "values": ["2026-01-05", "2026-01-07"]}}]), bearer("ref_auth_admin")),
    ("days_date_range_member", days_path([{"date": {"operator": "<>d", "values": ["2026-01-05", "2026-01-07"]}}]), bearer("ref_auth_member")),
    ("days_date_range_outsider", days_path([{"date": {"operator": "<>d", "values": ["2026-01-05", "2026-01-07"]}}]), bearer("ref_auth_outsider")),
    ("days_weekend", days_path([{"date": {"operator": "<>d", "values": ["2026-01-09", "2026-01-12"]}}]), bearer("ref_auth_admin")),
    ("days_working_true", days_path([{"date": {"operator": "<>d", "values": ["2026-01-05", "2026-01-11"]}}, {"working": {"operator": "=", "values": ["t"]}}]), bearer("ref_auth_admin")),
    ("days_working_false", days_path([{"date": {"operator": "<>d", "values": ["2026-01-09", "2026-01-12"]}}, {"working": {"operator": "=", "values": ["f"]}}]), bearer("ref_auth_admin")),
    ("days_working_not_false", days_path([{"date": {"operator": "<>d", "values": ["2026-01-05", "2026-01-11"]}}, {"working": {"operator": "!", "values": ["f"]}}]), bearer("ref_auth_admin")),
    ("days_working_not_true", days_path([{"date": {"operator": "<>d", "values": ["2026-01-05", "2026-01-11"]}}, {"working": {"operator": "!", "values": ["t"]}}]), bearer("ref_auth_admin")),
    ("days_date_single_from", days_path([{"date": {"operator": "<>d", "values": ["2026-01-05"]}}]), bearer("ref_auth_admin")),
    ("days_date_single_to", days_path([{"date": {"operator": "<>d", "values": ["", "2026-01-05"]}}]), bearer("ref_auth_admin")),
    ("days_date_three_values", days_path([{"date": {"operator": "<>d", "values": ["2026-01-05", "2026-01-07", "2026-01-09"]}}]), bearer("ref_auth_admin")),
    ("days_date_same_day", days_path([{"date": {"operator": "<>d", "values": ["2026-01-05", "2026-01-05"]}}]), bearer("ref_auth_admin")),
    ("days_date_reversed", days_path([{"date": {"operator": "<>d", "values": ["2026-01-07", "2026-01-05"]}}]), bearer("ref_auth_admin")),
    ("days_date_malformed", "/api/v3/days?filters=abc", bearer("ref_auth_admin")),
    ("days_date_empty_filters", "/api/v3/days?filters=", bearer("ref_auth_admin")),
    ("days_date_unknown_filter", days_path([{"foo": {"operator": "=", "values": ["1"]}}]), bearer("ref_auth_admin")),
    ("days_date_bad_operator", days_path([{"date": {"operator": ">=d", "values": ["2026-01-05"]}}]), bearer("ref_auth_admin")),
    ("days_date_bad_value", days_path([{"date": {"operator": "<>d", "values": ["2026-01-05", "abc"]}}]), bearer("ref_auth_admin")),
    ("days_working_bad_operator", days_path([{"date": {"operator": "<>d", "values": ["2026-01-05", "2026-01-06"]}}, {"working": {"operator": "~", "values": ["t"]}}]), bearer("ref_auth_admin")),
    ("days_working_bad_value", days_path([{"date": {"operator": "<>d", "values": ["2026-01-05", "2026-01-06"]}}, {"working": {"operator": "=", "values": ["x"]}}]), bearer("ref_auth_admin")),
    ("days_anonymous", days_path([{"date": {"operator": "<>d", "values": ["2026-01-05", "2026-01-07"]}}]), None),
    ("days_invalid_token", days_path([{"date": {"operator": "<>d", "values": ["2026-01-05", "2026-01-07"]}}]), {"Authorization": "Bearer opapi-invalid"}),
    ("days_session_member", days_path([{"date": {"operator": "<>d", "values": ["2026-01-05", "2026-01-07"]}}]), session_cookie("valid_member")),
    ("days_session_expired", days_path([{"date": {"operator": "<>d", "values": ["2026-01-05", "2026-01-07"]}}]), session_cookie("expired_member")),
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
manifest = {"base_url": BASE, "tag": "days_range", "cases": []}
for name, path, headers in CASES:
    rec = call(path, headers)
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(rec, f, ensure_ascii=False, indent=2); f.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
    json.dump(manifest, f, ensure_ascii=False, indent=2); f.write("\n")
print("cases:", len(manifest["cases"]))
