import hashlib, json, os, sys, urllib.parse, urllib.request, urllib.error

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options", "allow"]

def bearer(name):
    return {"Authorization": "Bearer " + TOKENS[name]}

ADMIN = bearer("ref_auth_admin")
MEMBER = bearer("ref_auth_member")

def enc(filters):
    return urllib.parse.quote(json.dumps(filters, separators=(",", ":")), safe="")

def f(key, op, values):
    return [{key: {"operator": op, "values": values}}]

def path(filters, extra="pageSize=2", base="/api/v3/work_packages"):
    return base + "?" + extra + "&filters=" + enc(filters)

CASES = [
    ("wp_date_start_eq_admin", path(f("startDate", "=d", ["2026-12-14"])), ADMIN),
    ("wp_date_start_gt_admin", path(f("startDate", ">d", ["2027-01-04"])), ADMIN),
    ("wp_date_start_lt_admin", path(f("startDate", "<d", ["2026-12-14"])), ADMIN),
    ("wp_date_start_between_admin", path(f("startDate", "<>d", ["2026-12-14", "2026-12-18"])), ADMIN),
    ("wp_date_start_between_open_admin", path(f("startDate", "<>d", ["", "2026-12-18"])), ADMIN),
    ("wp_date_start_empty_admin", path(f("startDate", "!*", [""])), ADMIN),
    ("wp_date_start_empty_member", path(f("startDate", "!*", [""])), MEMBER),
    ("wp_date_due_eq_admin", path(f("dueDate", "=d", ["2027-01-11"])), ADMIN),
    ("wp_date_due_empty_admin", path(f("dueDate", "!*", [""])), ADMIN),
    ("wp_date_due_between_admin", path(f("dueDate", "<>d", ["2026-12-14", "2026-12-18"])), ADMIN),
    ("wp_date_created_eq_admin", path(f("createdAt", "=d", ["2026-12-16"])), ADMIN),
    ("wp_date_created_eq_empty_admin", path(f("createdAt", "=d", ["2026-12-15"])), ADMIN),
    ("wp_date_created_between_same_admin", path(f("createdAt", "<>d", ["2026-12-16", "2026-12-16"])), ADMIN),
    ("wp_date_created_gt_admin", path(f("createdAt", ">d", ["2026-12-15"])), ADMIN),
    ("wp_date_updated_gt_admin", path(f("updatedAt", ">d", ["2026-12-15"])), ADMIN),
    ("wp_date_updated_lt_admin", path(f("updatedAt", "<d", ["2026-12-16"])), ADMIN),
    ("wp_date_start_invalid_operator_admin", path(f("startDate", "=", ["2026-12-14"])), ADMIN),
    ("wp_date_start_invalid_value_admin", path(f("startDate", "=d", ["notadate"])), ADMIN),
    ("wp_date_combined_admin", path([{"startDate": {"operator": "=d", "values": ["2026-12-14"]}}, {"dueDate": {"operator": "=d", "values": ["2026-12-17"]}}]), ADMIN),
    ("wp_date_start_workspace1_admin", path(f("startDate", "=d", ["2026-12-14"]), base="/api/v3/workspaces/1/work_packages"), ADMIN),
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
manifest = {"base_url": BASE, "tag": "work_package_date_filters", "cases": []}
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
