import hashlib, json, os, sys, urllib.request, urllib.error

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options", "allow"]

def bearer(name):
    return {"Authorization": "Bearer " + TOKENS[name]}

ADMIN = bearer("ref_auth_admin")
MEMBER = bearer("ref_auth_member")

def path(query, base="/api/v3/work_packages"):
    return base + "?" + query

CASES = [
    ("wp_group_target_versions_admin_p2", path("groupBy=targetVersions&pageSize=2"), ADMIN),
    ("wp_group_target_versions_sums_admin_p2", path("groupBy=targetVersions&showSums=true&pageSize=2"), ADMIN),
    ("wp_group_target_versions_member", path("groupBy=targetVersions&pageSize=2"), MEMBER),
    ("wp_group_target_versions_workspace1_admin", path("groupBy=targetVersions&pageSize=2", base="/api/v3/workspaces/1/work_packages"), ADMIN),
    ("wp_group_observed_versions_admin_p2", path("groupBy=observedInVersions&pageSize=2"), ADMIN),
    ("wp_group_labels_admin_p2", path("groupBy=labels&pageSize=2"), ADMIN),
    ("wp_group_labels_sums_admin_p2", path("groupBy=labels&showSums=true&pageSize=2"), ADMIN),
    ("wp_group_labels_member", path("groupBy=labels&pageSize=2"), MEMBER),
    ("wp_group_labels_workspace1_admin", path("groupBy=labels&pageSize=2", base="/api/v3/workspaces/1/work_packages"), ADMIN),
    ("wp_group_percentage_admin_p2", path("groupBy=percentageDone&pageSize=2"), ADMIN),
    ("wp_group_percentage_sums_admin_p2", path("groupBy=percentageDone&showSums=true&pageSize=2"), ADMIN),
    ("wp_group_percentage_member", path("groupBy=percentageDone&pageSize=2"), MEMBER),
    ("wp_group_percentage_workspace1_admin", path("groupBy=percentageDone&pageSize=2", base="/api/v3/workspaces/1/work_packages"), ADMIN),
    ("wp_group_target_versions_page_zero_admin", path("groupBy=targetVersions&pageSize=0"), ADMIN),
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
manifest = {"base_url": BASE, "tag": "work_package_groups_multi", "cases": []}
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
