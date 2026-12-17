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

def path(filters, extra="pageSize=2"):
    return "/api/v3/users?" + extra + "&filters=" + enc(filters)

CASES = [
    ("users_f_name_eq_admin", path(f("name", "=", ["OpenProject Admin"])), ADMIN),
    ("users_f_name_eq_lower_admin", path(f("name", "=", ["openproject admin"])), ADMIN),
    ("users_f_name_not_admin", path(f("name", "!", ["OpenProject Admin"])), ADMIN),
    ("users_f_name_contains_ref_admin", path(f("name", "~", ["Ref"])), ADMIN),
    ("users_f_name_not_contains_ref_admin", path(f("name", "!~", ["Ref"])), ADMIN),
    ("users_f_name_contains_member_admin", path(f("name", "~", ["member"])), ADMIN),
    ("users_f_name_any_invalid_admin", path(f("name", "**", ["Ref"])), ADMIN),
    ("users_f_name_gt_invalid_admin", path(f("name", ">", ["Ref"])), ADMIN),
    ("users_f_name_blank_admin", path(f("name", "=", [""])), ADMIN),
    ("users_f_name_multi_admin", path(f("name", "=", ["OpenProject Admin", "Ref Member"])), ADMIN),
    ("users_f_name_no_match_admin", path(f("name", "~", ["zzzz"])), ADMIN),
    ("users_f_any_key_camel_admin", path(f("anyNameAttribute", "~", ["ref_member"])), ADMIN),
    ("users_f_any_key_snake_admin", path(f("any_name_attribute", "~", ["ref_member"])), ADMIN),
    ("users_f_any_contains_member_admin", path(f("anyNameAttribute", "~", ["ref_member"])), ADMIN),
    ("users_f_any_everywhere_admin", path(f("anyNameAttribute", "**", ["ref_member"])), ADMIN),
    ("users_f_any_not_contains_admin", path(f("anyNameAttribute", "!~", ["ref_member"])), ADMIN),
    ("users_f_any_contains_email_admin", path(f("anyNameAttribute", "~", ["ref_member@ref"])), ADMIN),
    ("users_f_any_contains_admin_name", path(f("anyNameAttribute", "~", ["OpenProject"])), ADMIN),
    ("users_f_any_eq_invalid_admin", path(f("anyNameAttribute", "=", ["ref_member"])), ADMIN),
    ("users_f_any_not_contains_ref_admin", path(f("anyNameAttribute", "!~", ["Ref"])), ADMIN),
    ("users_f_any_blank_admin", path(f("anyNameAttribute", "~", [""])), ADMIN),
    ("users_f_member_eq_1_admin", path(f("member", "=", ["1"])), ADMIN),
    ("users_f_member_eq_2_admin", path(f("member", "=", ["2"])), ADMIN),
    ("users_f_member_eq_3_admin", path(f("member", "=", ["3"])), ADMIN),
    ("users_f_member_eq_1_2_admin", path(f("member", "=", ["1", "2"])), ADMIN),
    ("users_f_member_not_1_admin", path(f("member", "!", ["1"])), ADMIN),
    ("users_f_member_any_admin", path(f("member", "*", [""])), ADMIN),
    ("users_f_member_none_admin", path(f("member", "!*", [""])), ADMIN),
    ("users_f_member_eq_999_admin", path(f("member", "=", ["999"])), ADMIN),
    ("users_f_member_blank_admin", path(f("member", "=", [""])), ADMIN),
    ("users_f_member_text_admin", path(f("member", "=", ["abc"])), ADMIN),
    ("users_f_member_bad_op_admin", path(f("member", "~", ["1"])), ADMIN),
    ("users_f_member_dup_admin", path(f("member", "=", ["1", "1"])), ADMIN),
    ("users_f_member_alias_unknown_admin", path(f("member_of_project", "=", ["1"])), ADMIN),
    ("users_f_group_eq_1_invalid_admin", path(f("group", "=", ["1"])), ADMIN),
    ("users_f_group_not_1_invalid_admin", path(f("group", "!", ["1"])), ADMIN),
    ("users_f_group_any_admin", path(f("group", "*", [""])), ADMIN),
    ("users_f_group_none_admin", path(f("group", "!*", [""])), ADMIN),
    ("users_f_blocked_eq_admin", path(f("blocked", "=", ["blocked"])), ADMIN),
    ("users_f_blocked_not_admin", path(f("blocked", "!", ["blocked"])), ADMIN),
    ("users_f_blocked_invalid_value_admin", path(f("blocked", "=", ["abc"])), ADMIN),
    ("users_f_blocked_blank_admin", path(f("blocked", "=", [""])), ADMIN),
    ("users_f_blocked_bad_op_admin", path(f("blocked", "*", [""])), ADMIN),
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
manifest = {"base_url": BASE, "tag": "users_list_filters", "cases": []}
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
