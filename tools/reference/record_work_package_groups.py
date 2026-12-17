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

def path(query, base="/api/v3/work_packages"):
    return base + "?" + query

CASES = [
    ("wp_group_status_admin_p2", path("groupBy=status&pageSize=2"), ADMIN),
    ("wp_group_status_sums_admin_p2", path("groupBy=status&showSums=true&pageSize=2"), ADMIN),
    ("wp_group_status_page2_admin", path("groupBy=status&pageSize=1&offset=2"), ADMIN),
    ("wp_group_status_page_zero_admin", path("groupBy=status&pageSize=0"), ADMIN),
    ("wp_group_status_type1_admin", path("groupBy=status&pageSize=2&filters=" + filters_enc([{"type": {"operator": "=", "values": ["1"]}}])), ADMIN),
    ("wp_group_status_empty_project4_admin", path("groupBy=status&pageSize=2&filters=" + filters_enc([{"project": {"operator": "=", "values": ["4"]}}])), ADMIN),
    ("wp_group_status_workspace1_admin", path("groupBy=status&pageSize=2", base="/api/v3/workspaces/1/work_packages"), ADMIN),
    ("wp_group_status_member", path("groupBy=status&pageSize=2"), MEMBER),
    ("wp_group_status_show_hierarchies_true_admin", path("groupBy=status&pageSize=2&showHierarchies=true"), ADMIN),
    ("wp_group_assignee_admin", path("groupBy=assignee&pageSize=2"), ADMIN),
    ("wp_group_assignee_sums_admin", path("groupBy=assignee&showSums=true&pageSize=2"), ADMIN),
    ("wp_group_assignee_workspace1_admin", path("groupBy=assignee&pageSize=2", base="/api/v3/workspaces/1/work_packages"), ADMIN),
    ("wp_group_assignee_member", path("groupBy=assignee&pageSize=2"), MEMBER),
    ("wp_group_bogus_admin", path("groupBy=bogus&pageSize=2"), ADMIN),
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
manifest = {"base_url": BASE, "tag": "work_package_groups", "cases": []}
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
