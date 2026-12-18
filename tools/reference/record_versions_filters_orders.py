import hashlib, json, os, sys, urllib.parse, urllib.request, urllib.error
from concurrent.futures import ThreadPoolExecutor

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options", "allow"]
ADMIN = {"Authorization": "Bearer " + TOKENS["ref_auth_admin"]}

def enc(value):
    return urllib.parse.quote(json.dumps(value, separators=(",", ":")), safe="")

def f(key, op, values):
    return [{key: {"operator": op, "values": values}}]

def path(filters=None, sort=None, extra=""):
    parts = []
    if extra:
        parts.append(extra)
    if filters is not None:
        parts.append("filters=" + enc(filters))
    if sort is not None:
        parts.append("sortBy=" + enc(sort))
    return "/api/v3/versions" + ("?" + "&".join(parts) if parts else "")

CASES = [
    ("versions_f_name_contains_1", path(f("name", "~", ["1"])), ADMIN),
    ("versions_f_name_everywhere_1", path(f("name", "**", ["1"])), ADMIN),
    ("versions_f_name_not_contains_1", path(f("name", "!~", ["1"])), ADMIN),
    ("versions_f_name_eq_1_0", path(f("name", "=", ["1.0"])), ADMIN),
    ("versions_f_name_eq_multi", path(f("name", "=", ["1.0", "2.0"])), ADMIN),
    ("versions_f_name_not_eq", path(f("name", "!", ["1.0"])), ADMIN),
    ("versions_f_name_percent", path(f("name", "~", ["%"])), ADMIN),
    ("versions_f_name_underscore", path(f("name", "~", ["_"])), ADMIN),
    ("versions_f_name_star", path(f("name", "*", [""])), ADMIN),
    ("versions_f_name_badop_value", path(f("name", "*", ["1"])), ADMIN),
    ("versions_f_name_blank_eq", path(f("name", "=", [""])), ADMIN),
    ("versions_f_name_blank_contains", path(f("name", "~", [""])), ADMIN),
    ("versions_f_name_blank_not", path(f("name", "!", [""])), ADMIN),
    ("versions_f_name_blank_space", path(f("name", "~", [" "])), ADMIN),
    ("versions_f_name_empty_eq", path(f("name", "=", [])), ADMIN),
    ("versions_f_name_empty_contains", path(f("name", "~", [])), ADMIN),
    ("versions_f_name_dup", path(f("name", "=", ["1.0", "1.0"])), ADMIN),
    ("versions_f_name_multi_contains", path(f("name", "~", ["1", "2"])), ADMIN),
    ("versions_f_status_open", path(f("status", "=", ["open"])), ADMIN),
    ("versions_f_status_not_open", path(f("status", "!", ["open"])), ADMIN),
    ("versions_f_status_locked", path(f("status", "=", ["locked"])), ADMIN),
    ("versions_f_status_multi", path(f("status", "=", ["open", "locked"])), ADMIN),
    ("versions_f_status_not_multi", path(f("status", "!", ["open", "locked"])), ADMIN),
    ("versions_f_status_minus1_eq", path(f("status", "=", ["-1"])), ADMIN),
    ("versions_f_status_minus1_not", path(f("status", "!", ["-1"])), ADMIN),
    ("versions_f_status_invalid", path(f("status", "=", ["bogus"])), ADMIN),
    ("versions_f_status_blank", path(f("status", "=", [""])), ADMIN),
    ("versions_f_status_star", path(f("status", "*", [""])), ADMIN),
    ("versions_f_status_dup", path(f("status", "=", ["open", "open"])), ADMIN),
    ("versions_f_status_badop_bogus", path(f("status", "~", ["bogus"])), ADMIN),
    ("versions_f_status_badop_valid", path(f("status", "~", ["open"])), ADMIN),
    ("versions_f_sharing_none", path(f("sharing", "=", ["none"])), ADMIN),
    ("versions_f_sharing_not_none", path(f("sharing", "!", ["none"])), ADMIN),
    ("versions_f_sharing_system", path(f("sharing", "=", ["system"])), ADMIN),
    ("versions_f_sharing_descendants", path(f("sharing", "=", ["descendants"])), ADMIN),
    ("versions_f_sharing_tree", path(f("sharing", "=", ["tree"])), ADMIN),
    ("versions_f_sharing_hierarchy", path(f("sharing", "=", ["hierarchy"])), ADMIN),
    ("versions_f_sharing_multi", path(f("sharing", "=", ["none", "system"])), ADMIN),
    ("versions_f_sharing_not_multi", path(f("sharing", "!", ["none", "system"])), ADMIN),
    ("versions_f_sharing_minus1_eq", path(f("sharing", "=", ["-1"])), ADMIN),
    ("versions_f_sharing_minus1_not", path(f("sharing", "!", ["-1"])), ADMIN),
    ("versions_f_sharing_invalid", path(f("sharing", "=", ["bogus"])), ADMIN),
    ("versions_f_sharing_blank", path(f("sharing", "=", [""])), ADMIN),
    ("versions_f_sharing_star", path(f("sharing", "*", [""])), ADMIN),
    ("versions_f_sharing_dup", path(f("sharing", "=", ["none", "none"])), ADMIN),
    ("versions_f_sharing_badop_bogus", path(f("sharing", "~", ["bogus"])), ADMIN),
    ("versions_f_sharing_badop_valid", path(f("sharing", "~", ["none"])), ADMIN),
    ("versions_f_combo_name_status", path([{"name": {"operator": "~", "values": ["1"]}}, {"status": {"operator": "=", "values": ["open"]}}]), ADMIN),
    ("versions_f_combo_sharing_status", path([{"sharing": {"operator": "=", "values": ["none"]}}, {"status": {"operator": "=", "values": ["open"]}}]), ADMIN),
    ("versions_f_unknown_filter", path(f("bogus", "=", ["x"])), ADMIN),
    ("versions_f_malformed", "/api/v3/versions?filters=notjson", ADMIN),
    ("versions_sort_id_asc", path(None, [["id", "asc"]]), ADMIN),
    ("versions_sort_id_desc", path(None, [["id", "desc"]]), ADMIN),
    ("versions_sort_name_asc", path(None, [["name", "asc"]]), ADMIN),
    ("versions_sort_name_desc", path(None, [["name", "desc"]]), ADMIN),
    ("versions_sort_id_bad_direction", path(None, [["id", "up"]]), ADMIN),
    ("versions_sort_name_bad_direction", path(None, [["name", "up"]]), ADMIN),
    ("versions_sort_unknown_bogus", path(None, [["bogus", "asc"]]), ADMIN),
    ("versions_sort_unknown_created_at", path(None, [["created_at", "asc"]]), ADMIN),
    ("versions_sort_unknown_createdAt", path(None, [["createdAt", "asc"]]), ADMIN),
    ("versions_sort_unknown_updated_at", path(None, [["updated_at", "asc"]]), ADMIN),
    ("versions_sort_unknown_cf_1", path(None, [["cf_1", "asc"]]), ADMIN),
    ("versions_sort_unknown_customField1", path(None, [["customField1", "asc"]]), ADMIN),
    ("versions_sort_malformed", "/api/v3/versions?sortBy=abc", ADMIN),
    ("versions_sort_empty", path(None, []), ADMIN),
    ("versions_sort_empty_with_filter", path(f("status", "=", ["open"]), []), ADMIN),
    ("versions_sort_multi_name_id", path(None, [["name", "asc"], ["id", "asc"]]), ADMIN),
    ("versions_sort_multi_id_desc_name_asc", path(None, [["id", "desc"], ["name", "asc"]]), ADMIN),
    ("versions_sort_with_filter", path(f("name", "~", ["1"]), [["name", "desc"]]), ADMIN),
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
manifest = {"base_url": BASE, "tag": "versions_filters_orders", "cases": []}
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
