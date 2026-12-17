import hashlib, json, os, sys, urllib.parse, urllib.request, urllib.error
from concurrent.futures import ThreadPoolExecutor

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
    ("wp_parent_eq_2_admin", path(f("parent", "=", ["2"])), ADMIN),
    ("wp_parent_not_2_admin", path(f("parent", "!", ["2"])), ADMIN),
    ("wp_parent_eq_multi_admin", path(f("parent", "=", ["2", "3"])), ADMIN),
    ("wp_parent_not_multi_admin", path(f("parent", "!", ["2", "3"])), ADMIN),
    ("wp_parent_invalid_value_admin", path(f("parent", "=", ["999"])), ADMIN),
    ("wp_parent_invalid_text_admin", path(f("parent", "=", ["abc"])), ADMIN),
    ("wp_parent_blank_admin", path(f("parent", "=", [""])), ADMIN),
    ("wp_parent_dup_admin", path(f("parent", "=", ["2", "2"])), ADMIN),
    ("wp_parent_not_dup_admin", path(f("parent", "!", ["2", "2"])), ADMIN),
    ("wp_parent_any_invalid_admin", path(f("parent", "*", [""])), ADMIN),
    ("wp_parent_none_invalid_admin", path(f("parent", "!*", [""])), ADMIN),
    ("wp_parent_tilde_invalid_admin", path(f("parent", "~", ["2"])), ADMIN),
    ("wp_parent_minus1_invalid_admin", path(f("parent", "=", ["-1"])), ADMIN),
    ("wp_parent_alias_id_admin", path(f("parent_id", "=", ["2"])), ADMIN),
    ("wp_parent_templated_admin", path(f("parent", "=", ["{id}"])), ADMIN),
    ("wp_parent_templated_deprecated_admin", path(f("parent", "=", ["templated"])), ADMIN),
    ("wp_parent_templated_and_id_admin", path(f("parent", "=", ["{id}", "2"])), ADMIN),
    ("wp_parent_templated_dup_admin", path(f("parent", "=", ["{id}", "{id}"])), ADMIN),
    ("wp_parent_semantic_invalid_admin", path(f("parent", "=", ["demo-project-2"])), ADMIN),
    ("wp_parent_member_eq_38", path(f("parent", "=", ["38"])), MEMBER),
    ("wp_parent_member_not_38", path(f("parent", "!", ["38"])), MEMBER),
    ("wp_parent_invalid_member", path(f("parent", "=", ["2"])), MEMBER),
    ("wp_parent_blank_member", path(f("parent", "=", [""])), MEMBER),
    ("wp_parent_ws1_eq_2_admin", path(f("parent", "=", ["2"]), base="/api/v3/workspaces/1/work_packages"), ADMIN),
    ("wp_parent_ws1_invalid_15_admin", path(f("parent", "=", ["15"]), base="/api/v3/workspaces/1/work_packages"), ADMIN),
    ("wp_parent_ws1_not_2_admin", path(f("parent", "!", ["2"]), base="/api/v3/workspaces/1/work_packages"), ADMIN),
    ("wp_parent_ws1_alias_admin", path(f("parent_id", "=", ["2"]), base="/api/v3/workspaces/1/work_packages"), ADMIN),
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
manifest = {"base_url": BASE, "tag": "work_package_parent_filter", "cases": []}
with ThreadPoolExecutor(max_workers=4) as executor:
    results = list(executor.map(lambda item: call(item[1], item[2]), CASES))
for (name, path, headers), rec in zip(CASES, results):
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as fh:
        json.dump(rec, fh, ensure_ascii=False, indent=2); fh.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
    print(name, rec["status"], len(rec["raw_body"]))
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as fh:
    json.dump(manifest, fh, ensure_ascii=False, indent=2); fh.write("\n")
print("cases:", len(manifest["cases"]))
