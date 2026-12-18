import hashlib, json, os, sys, urllib.parse, urllib.request, urllib.error
from concurrent.futures import ThreadPoolExecutor

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options", "allow"]
ADMIN = {"Authorization": "Bearer " + TOKENS["ref_auth_admin"]}
MEMBER = {"Authorization": "Bearer " + TOKENS["ref_auth_member"]}

def enc(filters):
    raw = json.dumps(filters, separators=(",", ":"))
    return urllib.parse.quote(raw, safe="")

def f(key, op, values):
    return [{key: {"operator": op, "values": values}}]

def path(filters=None, sort=None, extra="pageSize=100"):
    parts = [extra]
    if filters is not None:
        parts.append("filters=" + enc(filters))
    if sort is not None:
        parts.append("sortBy=" + urllib.parse.quote(json.dumps(sort, separators=(",", ":")), safe=""))
    return "/api/v3/memberships?" + "&".join(parts)

CASES = [
    # name
    ("memberships_f_name_eq_admin_full", path(f("name", "=", ["OpenProject Admin"])), ADMIN),
    ("memberships_f_name_eq_lower_p2member", path(f("name", "=", ["ref p2member"])), ADMIN),
    ("memberships_f_name_eq_multi", path(f("name", "=", ["Ref P2Member", "Ref Member"])), ADMIN),
    ("memberships_f_name_eq_case_upper", path(f("name", "=", ["OPENPROJECT ADMIN"])), ADMIN),
    ("memberships_f_name_eq_dup_values", path(f("name", "=", ["Ref Member", "Ref Member"])), ADMIN),
    ("memberships_f_name_not_eq_p2member", path(f("name", "!", ["Ref P2Member"])), ADMIN),
    ("memberships_f_name_contains_ref", path(f("name", "~", ["ref"])), ADMIN),
    ("memberships_f_name_not_contains_member", path(f("name", "!~", ["member"])), ADMIN),
    ("memberships_f_name_blank_value", path(f("name", "=", [""])), ADMIN),
    ("memberships_f_name_empty_values", path(f("name", "=", [])), ADMIN),
    ("memberships_f_name_space_blank", path(f("name", "=", [" "])), ADMIN),
    ("memberships_f_name_invalid_op_star", path(f("name", "*", [""])), ADMIN),
    ("memberships_f_name_invalid_op_everywhere", path(f("name", "**", ["admin"])), ADMIN),
    # anyNameAttribute
    ("memberships_f_any_name_contains_name", path(f("anyNameAttribute", "~", ["admin"])), ADMIN),
    ("memberships_f_any_name_contains_login", path(f("anyNameAttribute", "~", ["ref_p2member"])), ADMIN),
    ("memberships_f_any_name_contains_mail", path(f("anyNameAttribute", "~", ["ref.invalid"])), ADMIN),
    ("memberships_f_any_name_not_contains", path(f("anyNameAttribute", "!~", ["member"])), ADMIN),
    ("memberships_f_any_name_everywhere_hit", path(f("anyNameAttribute", "**", ["ref_p2member"])), ADMIN),
    ("memberships_f_any_name_everywhere_blank", path(f("anyNameAttribute", "**", [""])), ADMIN),
    ("memberships_f_any_name_eq_invalid", path(f("anyNameAttribute", "=", ["admin"])), ADMIN),
    ("memberships_f_any_name_blank", path(f("anyNameAttribute", "~", [""])), ADMIN),
    ("memberships_f_any_name_snake_alias", path(f("any_name_attribute", "~", ["admin"])), ADMIN),
    # project
    ("memberships_f_project_global_eq", path(f("project", "=", ["global"])), ADMIN),
    ("memberships_f_project_global_not", path(f("project", "!", ["global"])), ADMIN),
    ("memberships_f_project_mix_eq", path(f("project", "=", ["1", "global"])), ADMIN),
    ("memberships_f_project_mix_not", path(f("project", "!", ["1", "global"])), ADMIN),
    ("memberships_f_project_invalid_abc", path(f("project", "=", ["abc"])), ADMIN),
    ("memberships_f_project_blank_value", path(f("project", "=", [""])), ADMIN),
    ("memberships_f_project_empty_values", path(f("project", "=", [])), ADMIN),
    ("memberships_f_project_global_invalid", path(f("project", "=", ["global", "abc"])), ADMIN),
    ("memberships_f_project_global_blank", path(f("project", "=", ["global", ""])), ADMIN),
    ("memberships_f_project_minus1", path(f("project", "=", ["-1"])), ADMIN),
    ("memberships_f_project_any", path(f("project", "*", [""])), ADMIN),
    ("memberships_f_project_none", path(f("project", "!*", [""])), ADMIN),
    ("memberships_f_project_dup", path(f("project", "=", ["1", "1"])), ADMIN),
    ("memberships_f_project_bad_op", path(f("project", "~", ["1"])), ADMIN),
    ("memberships_f_project_star_invalid_value", path(f("project", "*", ["abc"])), ADMIN),
    ("memberships_f_project_snake_alias", path(f("project_id", "=", ["1"])), ADMIN),
    # status
    ("memberships_f_status_active", path(f("status", "=", ["active"])), ADMIN),
    ("memberships_f_status_not_active", path(f("status", "!", ["active"])), ADMIN),
    ("memberships_f_status_locked", path(f("status", "=", ["locked"])), ADMIN),
    ("memberships_f_status_multi", path(f("status", "=", ["active", "locked"])), ADMIN),
    ("memberships_f_status_minus1_eq", path(f("status", "=", ["-1"])), ADMIN),
    ("memberships_f_status_minus1_not", path(f("status", "!", ["-1"])), ADMIN),
    ("memberships_f_status_active_minus1_eq", path(f("status", "=", ["active", "-1"])), ADMIN),
    ("memberships_f_status_active_minus1_not", path(f("status", "!", ["active", "-1"])), ADMIN),
    ("memberships_f_status_invalid", path(f("status", "=", ["bogus"])), ADMIN),
    ("memberships_f_status_blank", path(f("status", "=", [""])), ADMIN),
    ("memberships_f_status_star", path(f("status", "*", [""])), ADMIN),
    ("memberships_f_status_dup", path(f("status", "=", ["active", "active"])), ADMIN),
    # blocked
    ("memberships_f_blocked_eq", path(f("blocked", "=", ["blocked"])), ADMIN),
    ("memberships_f_blocked_not", path(f("blocked", "!", ["blocked"])), ADMIN),
    ("memberships_f_blocked_minus1_eq", path(f("blocked", "=", ["-1"])), ADMIN),
    ("memberships_f_blocked_minus1_not", path(f("blocked", "!", ["-1"])), ADMIN),
    ("memberships_f_blocked_invalid", path(f("blocked", "=", ["yes"])), ADMIN),
    ("memberships_f_blocked_blank", path(f("blocked", "=", [""])), ADMIN),
    ("memberships_f_blocked_star", path(f("blocked", "*", [""])), ADMIN),
    # group
    ("memberships_f_group_eq_invalid", path(f("group", "=", ["1"])), ADMIN),
    ("memberships_f_group_any", path(f("group", "*", [""])), ADMIN),
    ("memberships_f_group_none", path(f("group", "!*", [""])), ADMIN),
    ("memberships_f_group_blank", path(f("group", "=", [""])), ADMIN),
    ("memberships_f_group_not_blank", path(f("group", "!", [""])), ADMIN),
    ("memberships_f_group_bad_op", path(f("group", "~", ["1"])), ADMIN),
    ("memberships_f_group_minus1_eq", path(f("group", "=", ["-1"])), ADMIN),
    ("memberships_f_group_minus1_not", path(f("group", "!", ["-1"])), ADMIN),
    ("memberships_f_group_star_invalid_value", path(f("group", "*", ["1"])), ADMIN),
    # groupHierarchy
    ("memberships_f_group_hierarchy_eq_invalid", path(f("groupHierarchy", "=", ["1"])), ADMIN),
    ("memberships_f_group_hierarchy_any", path(f("groupHierarchy", "*", [""])), ADMIN),
    ("memberships_f_group_hierarchy_none", path(f("groupHierarchy", "!*", [""])), ADMIN),
    ("memberships_f_group_hierarchy_minus1_eq", path(f("groupHierarchy", "=", ["-1"])), ADMIN),
    ("memberships_f_group_hierarchy_minus1_not", path(f("groupHierarchy", "!", ["-1"])), ADMIN),
    ("memberships_f_group_hierarchy_blank", path(f("groupHierarchy", "=", [""])), ADMIN),
    ("memberships_f_group_hierarchy_star_invalid_value", path(f("groupHierarchy", "*", ["1"])), ADMIN),
    ("memberships_f_group_hierarchy_snake_alias", path(f("group_hierarchy", "*", [""])), ADMIN),
    # principal
    ("memberships_f_principal_id_eq4", path(f("principalId", "=", ["4"])), ADMIN),
    ("memberships_f_principal_id_eq5", path(f("principalId", "=", ["5"])), ADMIN),
    ("memberships_f_principal_id_me", path(f("principalId", "=", ["me"])), ADMIN),
    ("memberships_f_principal_id_not4", path(f("principalId", "!", ["4"])), ADMIN),
    ("memberships_f_principal_id_notme", path(f("principalId", "!", ["me"])), ADMIN),
    ("memberships_f_principal_id_invalid999", path(f("principalId", "=", ["999"])), ADMIN),
    ("memberships_f_principal_id_blank", path(f("principalId", "=", [""])), ADMIN),
    ("memberships_f_principal_id_dup", path(f("principalId", "=", ["4", "4"])), ADMIN),
    ("memberships_f_principal_id_minus1", path(f("principalId", "=", ["-1"])), ADMIN),
    ("memberships_f_principal_id_minus1_not", path(f("principalId", "!", ["-1"])), ADMIN),
    ("memberships_f_principal_id_any", path(f("principalId", "*", [""])), ADMIN),
    ("memberships_f_principal_id_none", path(f("principalId", "!*", [""])), ADMIN),
    ("memberships_f_principal_id_me_and_4", path(f("principalId", "=", ["me", "4"])), ADMIN),
    ("memberships_f_principal_id_snake_alias", path(f("principal_id", "=", ["4"])), ADMIN),
    ("memberships_f_principal_id_me_member", path(f("principalId", "=", ["me"])), MEMBER),
    ("memberships_f_principal_id_4_member_invalid", path(f("principalId", "=", ["4"])), MEMBER),
    # orders
    ("memberships_sort_name_asc", path(None, [["name", "asc"]]), ADMIN),
    ("memberships_sort_name_desc", path(None, [["name", "desc"]]), ADMIN),
    ("memberships_sort_mail_asc", path(None, [["mail", "asc"]]), ADMIN),
    ("memberships_sort_mail_desc", path(None, [["mail", "desc"]]), ADMIN),
    ("memberships_sort_status_asc", path(None, [["status", "asc"]]), ADMIN),
    ("memberships_sort_status_desc", path(None, [["status", "desc"]]), ADMIN),
    ("memberships_sort_name_bad_direction", path(None, [["name", "up"]]), ADMIN),
    ("memberships_sort_name_and_id_asc", path(None, [["name", "asc"], ["id", "asc"]]), ADMIN),
    ("memberships_sort_status_and_name", path(None, [["status", "asc"], ["name", "asc"]]), ADMIN),
    ("memberships_sort_unknown_bogus", path(None, [["bogus", "asc"]]), ADMIN),
    ("memberships_sort_unknown_cf1", path(None, [["cf_1", "asc"]]), ADMIN),
    ("memberships_sort_unknown_email", path(None, [["email", "asc"]]), ADMIN),
    ("memberships_sort_updated_at_asc", path(None, [["updated_at", "asc"]]), ADMIN),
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
manifest = {"base_url": BASE, "tag": "memberships_filters_orders", "cases": []}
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
