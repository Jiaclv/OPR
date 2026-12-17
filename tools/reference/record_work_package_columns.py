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

def enc(value):
    return urllib.parse.quote(value, safe="")

def filters_enc(filters):
    return enc(json.dumps(filters, separators=(",", ":")))

def cols(*values):
    return "&".join("columns%5B%5D=" + enc(value) for value in values)

def highlights(*values):
    return "&".join("highlightedAttributes%5B%5D=" + enc(value) for value in values)

def path(query, base="/api/v3/work_packages"):
    return base + "?" + query

CASES = [
    ("wp_columns_id_subject_admin", path(cols("id", "subject") + "&pageSize=2"), ADMIN),
    ("wp_columns_status_priority_admin", path(cols("status", "priority") + "&pageSize=2"), ADMIN),
    ("wp_columns_dueDate_assignee_admin", path(cols("dueDate", "assignee") + "&pageSize=2"), ADMIN),
    ("wp_columns_with_filter_admin", path(cols("id", "subject") + "&pageSize=2&filters=" + filters_enc([{"subject": {"operator": "~", "values": ["conference"]}}])), ADMIN),
    ("wp_columns_with_group_admin", path(cols("id", "subject") + "&groupBy=status&pageSize=2"), ADMIN),
    ("wp_columns_workspace1_admin", path(cols("id", "subject") + "&pageSize=2", base="/api/v3/workspaces/1/work_packages"), ADMIN),
    ("wp_columns_member", path(cols("id", "subject") + "&pageSize=2"), MEMBER),
    ("wp_columns_bogus_admin", path(cols("bogus") + "&pageSize=2"), ADMIN),
    ("wp_highlight_status_admin", path(highlights("/api/v3/queries/columns/status") + "&pageSize=2"), ADMIN),
    ("wp_highlight_priority_dueDate_admin", path(highlights("/api/v3/queries/columns/priority", "/api/v3/queries/columns/dueDate") + "&pageSize=2"), ADMIN),
    ("wp_highlight_plain_status_admin", path(highlights("status") + "&pageSize=2"), ADMIN),
    ("wp_highlight_with_filter_group_admin", path(cols("id") + "&groupBy=status&" + highlights("/api/v3/queries/columns/status") + "&pageSize=2&filters=" + filters_enc([{"subject": {"operator": "~", "values": ["conference"]}}])), ADMIN),
    ("wp_highlight_workspace1_admin", path(highlights("/api/v3/queries/columns/status") + "&pageSize=2", base="/api/v3/workspaces/1/work_packages"), ADMIN),
    ("wp_highlight_bogus_admin", path(highlights("/api/v3/queries/columns/bogus") + "&pageSize=2"), ADMIN),
    ("wp_highlight_subject_admin", path(highlights("/api/v3/queries/columns/subject") + "&pageSize=2"), ADMIN),
    ("wp_columns_and_highlight_member", path(cols("id", "subject") + "&" + highlights("/api/v3/queries/columns/status") + "&pageSize=2"), MEMBER),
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
manifest = {"base_url": BASE, "tag": "work_package_columns", "cases": []}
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
