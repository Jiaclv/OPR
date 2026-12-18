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

def path(filters=None, sort=None, extra="pageSize=100"):
    parts = [extra]
    if filters is not None:
        parts.append("filters=" + enc(filters))
    if sort is not None:
        parts.append("sortBy=" + urllib.parse.quote(json.dumps(sort, separators=(",", ":")), safe=""))
    return "/api/v3/memberships?" + "&".join(parts)

CASES = [
    ("memberships_f_entity_type_eq_work_package_admin", path(f("entityType", "=", ["WorkPackage"])), ADMIN),
    ("memberships_f_entity_type_not_work_package_admin", path(f("entityType", "!", ["WorkPackage"])), ADMIN),
    ("memberships_f_entity_type_any_admin", path(f("entityType", "*", [""])), ADMIN),
    ("memberships_f_entity_type_none_admin", path(f("entityType", "!*", [""])), ADMIN),
    ("memberships_f_entity_type_snake_eq_work_package_admin", path(f("entity_type", "=", ["WorkPackage"])), ADMIN),
    ("memberships_f_entity_type_invalid_admin", path(f("entityType", "=", ["Bogus"])), ADMIN),
    ("memberships_f_entity_type_blank_admin", path(f("entityType", "=", [""])), ADMIN),
    ("memberships_f_entity_type_dup_admin", path(f("entityType", "=", ["WorkPackage", "WorkPackage"])), ADMIN),
    ("memberships_f_entity_type_bad_op_tilde_admin", path(f("entityType", "~", ["WorkPackage"])), ADMIN),
    ("memberships_f_entity_id_eq_38_admin", path(f("entityId", "=", ["38"])), ADMIN),
    ("memberships_f_entity_id_not_38_admin", path(f("entityId", "!", ["38"])), ADMIN),
    ("memberships_f_entity_id_ge_38_admin", path(f("entityId", ">=", ["38"])), ADMIN),
    ("memberships_f_entity_id_le_38_admin", path(f("entityId", "<=", ["38"])), ADMIN),
    ("memberships_f_entity_id_any_admin", path(f("entityId", "*", [""])), ADMIN),
    ("memberships_f_entity_id_none_admin", path(f("entityId", "!*", [""])), ADMIN),
    ("memberships_f_entity_id_snake_eq_38_admin", path(f("entity_id", "=", ["38"])), ADMIN),
    ("memberships_f_entity_id_invalid_abc_admin", path(f("entityId", "=", ["abc"])), ADMIN),
    ("memberships_f_entity_id_blank_admin", path(f("entityId", "=", [""])), ADMIN),
    ("memberships_f_only_project_member_eq_t_admin", path(f("onlyProjectMember", "=", ["t"])), ADMIN),
    ("memberships_f_only_project_member_eq_f_admin", path(f("onlyProjectMember", "=", ["f"])), ADMIN),
    ("memberships_f_only_project_member_not_t_admin", path(f("onlyProjectMember", "!", ["t"])), ADMIN),
    ("memberships_f_only_project_member_blank_admin", path(f("onlyProjectMember", "=", [""])), ADMIN),
    ("memberships_f_only_project_member_invalid_admin", path(f("onlyProjectMember", "=", ["yes"])), ADMIN),
    ("memberships_f_only_project_member_dup_admin", path(f("onlyProjectMember", "=", ["t", "t"])), ADMIN),
    ("memberships_f_also_project_member_eq_t_admin", path(f("alsoProjectMember", "=", ["t"])), ADMIN),
    ("memberships_f_also_project_member_eq_f_admin", path(f("alsoProjectMember", "=", ["f"])), ADMIN),
    ("memberships_f_also_project_member_not_t_admin", path(f("alsoProjectMember", "!", ["t"])), ADMIN),
    ("memberships_f_also_project_member_blank_admin", path(f("alsoProjectMember", "=", [""])), ADMIN),
    ("memberships_f_role_eq_1_admin", path(f("roleId", "=", ["1"])), ADMIN),
    ("memberships_f_role_not_1_admin", path(f("roleId", "!", ["1"])), ADMIN),
    ("memberships_f_role_any_admin", path(f("roleId", "*", [""])), ADMIN),
    ("memberships_f_role_none_admin", path(f("roleId", "!*", [""])), ADMIN),
    ("memberships_f_role_invalid_999_admin", path(f("roleId", "=", ["999"])), ADMIN),
    ("memberships_f_role_invalid_abc_admin", path(f("roleId", "=", ["abc"])), ADMIN),
    ("memberships_f_role_blank_admin", path(f("roleId", "=", [""])), ADMIN),
    ("memberships_f_role_dup_admin", path(f("roleId", "=", ["1", "1"])), ADMIN),
    ("memberships_f_role_snake_eq_5_admin", path(f("role_id", "=", ["5"])), ADMIN),
    ("memberships_f_principal_type_eq_user_admin", path(f("principalType", "=", ["User"])), ADMIN),
    ("memberships_f_principal_type_not_user_admin", path(f("principalType", "!", ["User"])), ADMIN),
    ("memberships_f_principal_type_eq_group_admin", path(f("principalType", "=", ["Group"])), ADMIN),
    ("memberships_f_principal_type_blank_admin", path(f("principalType", "=", [""])), ADMIN),
    ("memberships_f_principal_type_invalid_admin", path(f("principalType", "=", ["Admin"])), ADMIN),
    ("memberships_f_principal_type_dup_admin", path(f("principalType", "=", ["User", "User"])), ADMIN),
    ("memberships_f_created_at_eq_d_16_admin", path(f("createdAt", "=d", ["2026-12-16"])), ADMIN),
    ("memberships_f_updated_at_eq_d_16_admin", path(f("updatedAt", "=d", ["2026-12-16"])), ADMIN),
    ("memberships_f_updated_at_eq_d_17_admin", path(f("updatedAt", "=d", ["2026-12-17"])), ADMIN),
    ("memberships_f_updated_at_gt_d_16_admin", path(f("updatedAt", ">d", ["2026-12-16"])), ADMIN),
    ("memberships_f_created_at_between_15_17_admin", path(f("createdAt", "<>d", ["2026-12-15", "2026-12-17"])), ADMIN),
    ("memberships_f_created_at_bad_date_admin", path(f("createdAt", "=d", ["bad"])), ADMIN),
    ("memberships_f_created_at_blank_admin", path(f("createdAt", "=d", [""])), ADMIN),
    ("memberships_f_created_at_bad_op_eq_admin", path(f("createdAt", "=", ["2026-12-16"])), ADMIN),
    ("memberships_f_combo_entity_type_entity_id_admin", path([{"entityType": {"operator": "=", "values": ["WorkPackage"]}}, {"entityId": {"operator": "=", "values": ["38"]}}]), ADMIN),
    ("memberships_f_combo_role_principal_type_admin", path([{"roleId": {"operator": "!", "values": ["1"]}}, {"principalType": {"operator": "=", "values": ["User"]}}]), ADMIN),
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
manifest = {"base_url": BASE, "tag": "memberships_list_filters", "cases": []}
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
