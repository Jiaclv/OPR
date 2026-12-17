import hashlib, json, os, sys, urllib.parse, urllib.request, urllib.error

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
SESSIONS = json.load(open(os.path.join(ROOT, "evidence", "T03", "fixtures", "session_info.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options", "allow"]

def bearer(name):
    return {"Authorization": "Bearer " + TOKENS[name]}

ADMIN = bearer("ref_auth_admin")
MEMBER = bearer("ref_auth_member")

def enc(filters):
    return urllib.parse.quote(json.dumps(filters, separators=(",", ":")), safe="")

def filter_path(filters, extra="", base="/api/v3/work_packages"):
    query = "filters=" + enc(filters)
    if extra:
        query = extra + "&" + query
    return base + "?" + query

def f(key, op, values):
    return [{key: {"operator": op, "values": values}}]

CASES = [
    ("wp_filters_id_1_2_admin", filter_path(f("id", "=", ["1", "2"]), "pageSize=2"), ADMIN),
    ("wp_filters_id_not_1_admin", filter_path(f("id", "!", ["1"]), "pageSize=2"), ADMIN),
    ("wp_filters_id_invalid_admin", filter_path(f("id", "=", ["abc"]), ""), ADMIN),
    ("wp_filters_project_1_admin", filter_path(f("project", "=", ["1"]), "pageSize=2"), ADMIN),
    ("wp_filters_project_2_admin", filter_path(f("project", "=", ["2"]), "pageSize=2"), ADMIN),
    ("wp_filters_project_not_1_admin", filter_path(f("project", "!", ["1"]), "pageSize=2"), ADMIN),
    ("wp_filters_project_4_admin", filter_path(f("project", "=", ["4"]), "pageSize=2"), ADMIN),
    ("wp_filters_project_invalid_admin", filter_path(f("project", "=", ["abc"]), ""), ADMIN),
    ("wp_filters_project_member_3", filter_path(f("project", "=", ["3"]), ""), MEMBER),
    ("wp_filters_project_member_1", filter_path(f("project", "=", ["1"]), ""), MEMBER),
    ("wp_filters_priority_8_admin", filter_path(f("priority", "=", ["8"]), "pageSize=2"), ADMIN),
    ("wp_filters_priority_7_admin", filter_path(f("priority", "=", ["7"]), "pageSize=2"), ADMIN),
    ("wp_filters_priority_9_admin", filter_path(f("priority", "=", ["9"]), "pageSize=2"), ADMIN),
    ("wp_filters_priority_invalid_admin", filter_path(f("priority", "=", ["abc"]), ""), ADMIN),
    ("wp_filters_author_4_admin", filter_path(f("author", "=", ["4"]), "pageSize=2"), ADMIN),
    ("wp_filters_author_5_admin", filter_path(f("author", "=", ["5"]), "pageSize=2"), ADMIN),
    ("wp_filters_author_invalid_admin", filter_path(f("author", "=", ["abc"]), ""), ADMIN),
    ("wp_filters_version_1_admin", filter_path(f("version", "=", ["1"]), "pageSize=2"), ADMIN),
    ("wp_filters_target_version_2_admin", filter_path(f("targetVersion", "=", ["2"]), "pageSize=2"), ADMIN),
    ("wp_filters_subject_conference_admin", filter_path(f("subject", "~", ["conference"]), "pageSize=2"), ADMIN),
    ("wp_filters_subject_not_conference_admin", filter_path(f("subject", "!~", ["conference"]), "pageSize=2"), ADMIN),
    ("wp_filters_subject_invalid_operator_admin", filter_path(f("subject", "=", ["Conference"]), ""), ADMIN),
    ("wp_filters_description_beer_admin", filter_path(f("description", "~", ["beer"]), "pageSize=2"), ADMIN),
    ("wp_filters_description_none_admin", filter_path(f("description", "~", ["zzzz"]), "pageSize=2"), ADMIN),
    ("wp_filters_combined_project_subject_admin", filter_path([{"project": {"operator": "=", "values": ["1"]}}, {"subject": {"operator": "~", "values": ["conference"]}}], "pageSize=5"), ADMIN),
    ("wp_filters_workspace_project_admin", filter_path(f("project", "=", ["1"]), "pageSize=2", base="/api/v3/workspaces/1/work_packages"), ADMIN),
    ("wp_filters_subject_member_ref", filter_path(f("subject", "~", ["Ref"]), "pageSize=2"), MEMBER),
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
manifest = {"base_url": BASE, "tag": "work_package_filters", "cases": []}
for name, path, headers in CASES:
    rec = call(path, headers)
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as fh:
        json.dump(rec, fh, ensure_ascii=False, indent=2); fh.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
    print(name, rec["status"], len(rec["raw_body"]))
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as fh:
    json.dump(manifest, fh, ensure_ascii=False, indent=2); fh.write("\n")
print("cases:", len(manifest["cases"]))
