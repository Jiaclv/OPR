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
    raw = json.dumps(filters, separators=(",", ":"))
    return urllib.parse.quote(raw, safe="")

def f(key, op, values):
    return [{key: {"operator": op, "values": values}}]

def path(filters, base="/api/v3/work_packages", extra="pageSize=2"):
    return base + "?" + extra + "&filters=" + enc(filters)

CASES = [
    ("wp_list_assignee_eq_admin", path(f("assignee", "=", ["4"])), ADMIN),
    ("wp_list_assignee_not_admin", path(f("assignee", "!", ["4"])), ADMIN),
    ("wp_list_assignee_any_admin", path(f("assignee", "*", [""])), ADMIN),
    ("wp_list_assignee_none_admin", path(f("assignee", "!*", [""])), ADMIN),
    ("wp_list_assignee_me_admin", path(f("assignee", "=", ["me"])), ADMIN),
    ("wp_list_assignee_alias_assigned_to_admin", path(f("assigned_to", "=", ["4"])), ADMIN),
    ("wp_list_assignee_alias_assigned_to_id_admin", path(f("assigned_to_id", "=", ["4"])), ADMIN),
    ("wp_list_assignee_multi_admin", path(f("assignee", "=", ["4", "5"])), ADMIN),
    ("wp_list_assignee_invalid_value_admin", path(f("assignee", "=", ["999"])), ADMIN),
    ("wp_list_assignee_invalid_text_admin", path(f("assignee", "=", ["abc"])), ADMIN),
    ("wp_list_assignee_blank_admin", path(f("assignee", "=", [""])), ADMIN),
    ("wp_list_assignee_invalid_operator_admin", path(f("assignee", "~", ["4"])), ADMIN),
    ("wp_list_assignee_eq_ws1_admin", path(f("assignee", "=", ["4"]), base="/api/v3/workspaces/1/work_packages"), ADMIN),
    ("wp_list_assignee_eq_member", path(f("assignee", "=", ["5"])), MEMBER),
    ("wp_list_assignee_invalid_member", path(f("assignee", "=", ["4"])), MEMBER),
    ("wp_list_assignee_me_member", path(f("assignee", "=", ["me"])), MEMBER),
    ("wp_list_assignee_none_member", path(f("assignee", "!*", [""])), MEMBER),
    ("wp_list_assignee_eq_ws3_member", path(f("assignee", "=", ["5"]), base="/api/v3/workspaces/3/work_packages"), MEMBER),
    ("wp_list_assignee_invalid_ws3_member", path(f("assignee", "=", ["4"]), base="/api/v3/workspaces/3/work_packages"), MEMBER),
    ("wp_list_responsible_eq_admin", path(f("responsible", "=", ["4"])), ADMIN),
    ("wp_list_responsible_not_admin", path(f("responsible", "!", ["4"])), ADMIN),
    ("wp_list_responsible_any_admin", path(f("responsible", "*", [""])), ADMIN),
    ("wp_list_responsible_none_admin", path(f("responsible", "!*", [""])), ADMIN),
    ("wp_list_responsible_me_admin", path(f("responsible", "=", ["me"])), ADMIN),
    ("wp_list_responsible_alias_id_admin", path(f("responsible_id", "=", ["4"])), ADMIN),
    ("wp_list_responsible_invalid_value_admin", path(f("responsible", "=", ["999"])), ADMIN),
    ("wp_list_responsible_invalid_text_admin", path(f("responsible", "=", ["abc"])), ADMIN),
    ("wp_list_responsible_blank_admin", path(f("responsible", "=", [""])), ADMIN),
    ("wp_list_responsible_invalid_operator_admin", path(f("responsible", "~", ["4"])), ADMIN),
    ("wp_list_responsible_eq_ws1_admin", path(f("responsible", "=", ["4"]), base="/api/v3/workspaces/1/work_packages"), ADMIN),
    ("wp_list_responsible_eq_ws3_member", path(f("responsible", "=", ["5"]), base="/api/v3/workspaces/3/work_packages"), MEMBER),
    ("wp_list_category_global_admin", path(f("category", "=", ["1"])), ADMIN),
    ("wp_list_category_global_alias_admin", path(f("category_id", "=", ["1"])), ADMIN),
    ("wp_list_category_eq_ws1_admin", path(f("category", "=", ["1"]), base="/api/v3/workspaces/1/work_packages"), ADMIN),
    ("wp_list_category_not_ws1_admin", path(f("category", "!", ["1"]), base="/api/v3/workspaces/1/work_packages"), ADMIN),
    ("wp_list_category_any_ws1_admin", path(f("category", "*", [""]), base="/api/v3/workspaces/1/work_packages"), ADMIN),
    ("wp_list_category_none_ws1_admin", path(f("category", "!*", [""]), base="/api/v3/workspaces/1/work_packages"), ADMIN),
    ("wp_list_category_blank_ws1_admin", path(f("category", "=", [""]), base="/api/v3/workspaces/1/work_packages"), ADMIN),
    ("wp_list_category_invalid_value_ws1_admin", path(f("category", "=", ["2"]), base="/api/v3/workspaces/1/work_packages"), ADMIN),
    ("wp_list_category_invalid_operator_ws1_admin", path(f("category", "~", ["1"]), base="/api/v3/workspaces/1/work_packages"), ADMIN),
    ("wp_list_category_alias_ws1_admin", path(f("category_id", "=", ["1"]), base="/api/v3/workspaces/1/work_packages"), ADMIN),
    ("wp_list_category_invalid_ws3_admin", path(f("category", "=", ["1"]), base="/api/v3/workspaces/3/work_packages"), ADMIN),
    ("wp_list_category_any_ws3_admin", path(f("category", "*", [""]), base="/api/v3/workspaces/3/work_packages"), ADMIN),
    ("wp_list_combined_ws1_admin", path([{"assignee": {"operator": "=", "values": ["4"]}}, {"category": {"operator": "!*", "values": [""]}}], base="/api/v3/workspaces/1/work_packages"), ADMIN),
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
manifest = {"base_url": BASE, "tag": "work_package_list_filters", "cases": []}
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
