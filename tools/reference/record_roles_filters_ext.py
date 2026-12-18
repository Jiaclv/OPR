import hashlib, json, os, sys, urllib.parse, urllib.request, urllib.error
from concurrent.futures import ThreadPoolExecutor

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options", "allow"]
ADMIN = {"Authorization": "Bearer " + TOKENS["ref_auth_admin"]}

def enc(filters):
    raw = json.dumps(filters, separators=(",", ":"))
    return urllib.parse.quote(raw, safe="")

def f(key, op, values):
    return [{key: {"operator": op, "values": values}}]

def path(filters):
    return "/api/v3/roles?filters=" + enc(filters)

CASES = [
    ("roles_f_name_contains_admin", path(f("name", "~", ["admin"])), ADMIN),
    ("roles_f_name_everywhere_admin", path(f("name", "**", ["admin"])), ADMIN),
    ("roles_f_name_not_contains_admin", path(f("name", "!~", ["admin"])), ADMIN),
    ("roles_f_name_eq_member", path(f("name", "=", ["Member"])), ADMIN),
    ("roles_f_name_eq_multi", path(f("name", "=", ["Member", "Reader"])), ADMIN),
    ("roles_f_name_not_eq_member", path(f("name", "!", ["Member"])), ADMIN),
    ("roles_f_name_star", path(f("name", "*", [""])), ADMIN),
    ("roles_f_name_blank_eq", path(f("name", "=", [""])), ADMIN),
    ("roles_f_name_blank_contains", path(f("name", "~", [""])), ADMIN),
    ("roles_f_name_blank_not_contains", path(f("name", "!~", [""])), ADMIN),
    ("roles_f_name_empty_eq", path(f("name", "=", [])), ADMIN),
    ("roles_f_name_empty_contains", path(f("name", "~", [])), ADMIN),
    ("roles_f_name_dup_eq", path(f("name", "=", ["Member", "Member"])), ADMIN),
    ("roles_f_name_contains_multi", path(f("name", "~", ["admin", "project"])), ADMIN),
    ("roles_f_name_contains_whitespace", path(f("name", "~", [" "])), ADMIN),
    ("roles_f_name_contains_percent", path(f("name", "~", ["%"])), ADMIN),
    ("roles_f_name_contains_underscore", path(f("name", "~", ["_"])), ADMIN),
    ("roles_f_name_contains_case_upper", path(f("name", "~", ["MEMBER"])), ADMIN),
    ("roles_f_name_eq_lower", path(f("name", "=", ["member"])), ADMIN),
    ("roles_f_name_eq_multi_dup", path(f("name", "=", ["Member", "Reader", "Member"])), ADMIN),
    ("roles_f_name_not_contains_multi", path(f("name", "!~", ["admin", "project"])), ADMIN),
    ("roles_f_type_global", path(f("type", "=", ["global"])), ADMIN),
    ("roles_f_type_project", path(f("type", "=", ["project"])), ADMIN),
    ("roles_f_type_not_global", path(f("type", "!", ["global"])), ADMIN),
    ("roles_f_type_not_project", path(f("type", "!", ["project"])), ADMIN),
    ("roles_f_type_minus1_eq", path(f("type", "=", ["-1"])), ADMIN),
    ("roles_f_type_minus1_not", path(f("type", "!", ["-1"])), ADMIN),
    ("roles_f_type_invalid", path(f("type", "=", ["bogus"])), ADMIN),
    ("roles_f_type_blank", path(f("type", "=", [""])), ADMIN),
    ("roles_f_type_star", path(f("type", "*", [""])), ADMIN),
    ("roles_f_type_dup", path(f("type", "=", ["global", "global"])), ADMIN),
    ("roles_f_type_multi", path(f("type", "=", ["global", "project"])), ADMIN),
    ("roles_f_type_multi_rev", path(f("type", "=", ["project", "global"])), ADMIN),
    ("roles_f_type_tilde", path(f("type", "~", ["global"])), ADMIN),
    ("roles_f_type_badop_bogus", path(f("type", "~", ["bogus"])), ADMIN),
    ("roles_f_type_blank_repeat", path(f("type", "=", ["", ""])), ADMIN),
    ("roles_f_unit_project", path(f("unit", "=", ["project"])), ADMIN),
    ("roles_f_unit_system", path(f("unit", "=", ["system"])), ADMIN),
    ("roles_f_unit_not_project", path(f("unit", "!", ["project"])), ADMIN),
    ("roles_f_unit_not_system", path(f("unit", "!", ["system"])), ADMIN),
    ("roles_f_unit_minus1_eq", path(f("unit", "=", ["-1"])), ADMIN),
    ("roles_f_unit_minus1_not", path(f("unit", "!", ["-1"])), ADMIN),
    ("roles_f_unit_invalid", path(f("unit", "=", ["bogus"])), ADMIN),
    ("roles_f_unit_blank", path(f("unit", "=", [""])), ADMIN),
    ("roles_f_unit_star", path(f("unit", "*", [""])), ADMIN),
    ("roles_f_unit_dup", path(f("unit", "=", ["project", "project"])), ADMIN),
    ("roles_f_unit_multi", path(f("unit", "=", ["project", "system"])), ADMIN),
    ("roles_f_unit_badop_bogus", path(f("unit", "~", ["bogus"])), ADMIN),
    ("roles_f_unit_not_multi", path(f("unit", "!", ["project", "system"])), ADMIN),
    ("roles_f_grant_eq_t", path(f("grantable", "=", ["t"])), ADMIN),
    ("roles_f_grant_eq_f", path(f("grantable", "=", ["f"])), ADMIN),
    ("roles_f_grant_not_t", path(f("grantable", "!", ["t"])), ADMIN),
    ("roles_f_grant_not_f", path(f("grantable", "!", ["f"])), ADMIN),
    ("roles_f_grant_minus1_eq", path(f("grantable", "=", ["-1"])), ADMIN),
    ("roles_f_grant_minus1_not", path(f("grantable", "!", ["-1"])), ADMIN),
    ("roles_f_grant_invalid", path(f("grantable", "=", ["yes"])), ADMIN),
    ("roles_f_grant_blank", path(f("grantable", "=", [""])), ADMIN),
    ("roles_f_grant_star", path(f("grantable", "*", [""])), ADMIN),
    ("roles_f_grant_dup", path(f("grantable", "=", ["t", "t"])), ADMIN),
    ("roles_f_grant_multi", path(f("grantable", "=", ["t", "f"])), ADMIN),
    ("roles_f_grant_badop_bogus", path(f("grantable", "~", ["yes"])), ADMIN),
    ("roles_f_grant_not_badop", path(f("grantable", "*", ["t"])), ADMIN),
    ("roles_f_grant_valid_yes", path(f("grantable", "=", ["yes"])), ADMIN),
    ("roles_f_combo_name_type", path([{"name": {"operator": "~", "values": ["admin"]}}, {"type": {"operator": "=", "values": ["project"]}}]), ADMIN),
    ("roles_f_combo_unit_grant", path([{"unit": {"operator": "=", "values": ["project"]}}, {"grantable": {"operator": "=", "values": ["t"]}}]), ADMIN),
    ("roles_f_combo_type_unit", path([{"type": {"operator": "=", "values": ["global"]}}, {"unit": {"operator": "=", "values": ["system"]}}]), ADMIN),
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
manifest = {"base_url": BASE, "tag": "roles_filters_ext", "cases": []}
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
