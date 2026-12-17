import hashlib, json, os, sys, urllib.parse, urllib.request, urllib.error
from concurrent.futures import ThreadPoolExecutor

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options", "allow"]

def bearer(name):
    return {"Authorization": "Bearer " + TOKENS[name]}

ADMIN = bearer("ref_auth_admin")

def enc(filters):
    raw = json.dumps(filters, separators=(",", ":"))
    return urllib.parse.quote(raw, safe="")

def f(key, op, values):
    return [{key: {"operator": op, "values": values}}]

def path(filters, base="/api/v3/work_packages", extra="pageSize=2"):
    return base + "?" + extra + "&filters=" + enc(filters)

KEYS = ["relates","precedes","follows","duplicates","duplicated","blocks","blocked","partof","includes","requires","required"]
CASES = []
for k in KEYS:
    CASES.append(("wp_rel_%s_eq_2_admin" % k, path(f(k, "=", ["2"])), ADMIN))
for k in KEYS:
    CASES.append(("wp_rel_%s_bad_op_admin" % k, path(f(k, "~", ["2"])), ADMIN))
for k in KEYS:
    CASES.append(("wp_rel_%s_invalid_admin" % k, path(f(k, "=", ["999"])), ADMIN))
for k in KEYS:
    CASES.append(("wp_rel_%s_blank_admin" % k, path(f(k, "=", [""])), ADMIN))
CASES += [
    ("wp_rel_precedes_eq_10_admin", path(f("precedes", "=", ["10"])), ADMIN),
    ("wp_rel_follows_not_2_admin", path(f("follows", "!", ["2"])), ADMIN),
    ("wp_rel_precedes_not_10_admin", path(f("precedes", "!", ["10"])), ADMIN),
    ("wp_rel_relates_not_2_admin", path(f("relates", "!", ["2"])), ADMIN),
    ("wp_rel_relates_dup_admin", path(f("relates", "=", ["2", "2"])), ADMIN),
    ("wp_rel_relates_multi_admin", path(f("relates", "=", ["2", "10"])), ADMIN),
    ("wp_rel_relates_templated_admin", path(f("relates", "=", ["{id}"])), ADMIN),
    ("wp_rel_relates_templated_and_id_admin", path(f("relates", "=", ["{id}", "2"])), ADMIN),
    ("wp_rel_relates_any_invalid_admin", path(f("relates", "*", [""])), ADMIN),
    ("wp_rel_relates_alias_id_admin", path(f("relates_id", "=", ["2"])), ADMIN),
    ("wp_rel_precedes_ws1_eq_10_admin", path(f("precedes", "=", ["10"]), base="/api/v3/workspaces/1/work_packages"), ADMIN),
    ("wp_rel_precedes_ws2_invalid_10_admin", path(f("precedes", "=", ["10"]), base="/api/v3/workspaces/2/work_packages"), ADMIN),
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
manifest = {"base_url": BASE, "tag": "work_package_relation_filters", "cases": []}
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
