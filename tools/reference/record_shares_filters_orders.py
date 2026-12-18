import hashlib, json, os, sys, urllib.parse, urllib.request, urllib.error
from concurrent.futures import ThreadPoolExecutor

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options", "allow"]
ADMIN = {"Authorization": "Bearer " + TOKENS["ref_auth_admin"]}
MEMBER = {"Authorization": "Bearer " + TOKENS["ref_auth_member"]}

def enc(value):
    return urllib.parse.quote(json.dumps(value, separators=(",", ":")), safe="")

def f(key, op, values):
    return [{key: {"operator": op, "values": values}}]

def path(filters=None, sort=None, extra="pageSize=20"):
    parts = [extra]
    if filters is not None:
        parts.append("filters=" + enc(filters))
    if sort is not None:
        parts.append("sortBy=" + enc(sort))
    return "/api/v3/shares?" + "&".join(parts)

CASES = [
    ("shares_f_project_eq3", path(f("project", "=", ["3"])), ADMIN),
    ("shares_f_projectId_eq3", path(f("projectId", "=", ["3"])), ADMIN),
    ("shares_f_project_id_eq3", path(f("project_id", "=", ["3"])), ADMIN),
    ("shares_f_project_eq1", path(f("project", "=", ["1"])), ADMIN),
    ("shares_f_project_not3", path(f("project", "!", ["3"])), ADMIN),
    ("shares_f_project_any", path(f("project", "*", [""])), ADMIN),
    ("shares_f_project_none", path(f("project", "!*", [""])), ADMIN),
    ("shares_f_project_invalid", path(f("project", "=", ["abc"])), ADMIN),
    ("shares_f_project_blank", path(f("project", "=", [""])), ADMIN),
    ("shares_f_project_empty", path(f("project", "=", [])), ADMIN),
    ("shares_f_project_bad_op", path(f("project", "~", ["3"])), ADMIN),
    ("shares_f_project_dup", path(f("project", "=", ["3", "3"])), ADMIN),
    ("shares_f_project_multi", path(f("project", "=", ["3", "1"])), ADMIN),
    ("shares_f_project_star_abc", path(f("project", "*", ["abc"])), ADMIN),
    ("shares_f_entity_type_wp", path(f("entityType", "=", ["WorkPackage"])), ADMIN),
    ("shares_f_entity_type_pq", path(f("entityType", "=", ["ProjectQuery"])), ADMIN),
    ("shares_f_entity_type_not_wp", path(f("entityType", "!", ["WorkPackage"])), ADMIN),
    ("shares_f_entity_type_any", path(f("entityType", "*", [""])), ADMIN),
    ("shares_f_entity_type_none", path(f("entityType", "!*", [""])), ADMIN),
    ("shares_f_entity_type_invalid", path(f("entityType", "=", ["Bogus"])), ADMIN),
    ("shares_f_entity_id_38", path(f("entityId", "=", ["38"])), ADMIN),
    ("shares_f_entity_id_1", path(f("entityId", "=", ["1"])), ADMIN),
    ("shares_f_entity_id_ge38", path(f("entityId", ">=", ["38"])), ADMIN),
    ("shares_f_entity_id_le38", path(f("entityId", "<=", ["38"])), ADMIN),
    ("shares_f_entity_id_any", path(f("entityId", "*", [""])), ADMIN),
    ("shares_f_entity_id_none", path(f("entityId", "!*", [""])), ADMIN),
    ("shares_f_entity_id_invalid", path(f("entityId", "=", ["abc"])), ADMIN),
    ("shares_f_only_project_member_t", path(f("onlyProjectMember", "=", ["t"])), ADMIN),
    ("shares_f_only_project_member_f", path(f("onlyProjectMember", "=", ["f"])), ADMIN),
    ("shares_f_also_project_member_t", path(f("alsoProjectMember", "=", ["t"])), ADMIN),
    ("shares_f_also_project_member_f", path(f("alsoProjectMember", "=", ["f"])), ADMIN),
    ("shares_f_role_eq8", path(f("roleId", "=", ["8"])), ADMIN),
    ("shares_f_role_eq1", path(f("roleId", "=", ["1"])), ADMIN),
    ("shares_f_role_not8", path(f("roleId", "!", ["8"])), ADMIN),
    ("shares_f_role_any", path(f("roleId", "*", [""])), ADMIN),
    ("shares_f_role_none", path(f("roleId", "!*", [""])), ADMIN),
    ("shares_f_principal_type_user", path(f("principalType", "=", ["User"])), ADMIN),
    ("shares_f_principal_type_group", path(f("principalType", "=", ["Group"])), ADMIN),
    ("shares_f_principal_type_not_user", path(f("principalType", "!", ["User"])), ADMIN),
    ("shares_f_created_at_16", path(f("createdAt", "=d", ["2026-12-16"])), ADMIN),
    ("shares_f_updated_at_16", path(f("updatedAt", "=d", ["2026-12-16"])), ADMIN),
    ("shares_f_name_contains_ref", path(f("name", "~", ["ref"])), ADMIN),
    ("shares_f_name_eq_share", path(f("name", "=", ["Ref Share"])), ADMIN),
    ("shares_f_name_eq_none", path(f("name", "=", ["Nobody"])), ADMIN),
    ("shares_f_status_active", path(f("status", "=", ["active"])), ADMIN),
    ("shares_f_status_locked", path(f("status", "=", ["locked"])), ADMIN),
    ("shares_f_blocked_eq", path(f("blocked", "=", ["blocked"])), ADMIN),
    ("shares_f_blocked_not", path(f("blocked", "!", ["blocked"])), ADMIN),
    ("shares_f_group_any", path(f("group", "*", [""])), ADMIN),
    ("shares_f_group_none", path(f("group", "!*", [""])), ADMIN),
    ("shares_f_principal_id_6", path(f("principalId", "=", ["6"])), ADMIN),
    ("shares_f_principal_id_5", path(f("principalId", "=", ["5"])), ADMIN),
    ("shares_f_principal_id_me", path(f("principalId", "=", ["me"])), ADMIN),
    ("shares_f_principal_id_not6", path(f("principalId", "!", ["6"])), ADMIN),
    ("shares_f_combo_project_entity", path([{"project": {"operator": "=", "values": ["3"]}}, {"entityType": {"operator": "=", "values": ["WorkPackage"]}}]), ADMIN),
    ("shares_f_member_project_eq3", path(f("project", "=", ["3"])), MEMBER),
    ("shares_f_member_name_contains", path(f("name", "~", ["ref"])), MEMBER),
    ("shares_f_unknown_filter", path(f("bogus", "=", ["x"])), ADMIN),
    ("shares_f_malformed", "/api/v3/shares?filters=notjson", ADMIN),
    ("shares_sort_id_asc", path(None, [["id", "asc"]]), ADMIN),
    ("shares_sort_id_desc", path(None, [["id", "desc"]]), ADMIN),
    ("shares_sort_name_asc", path(None, [["name", "asc"]]), ADMIN),
    ("shares_sort_name_desc", path(None, [["name", "desc"]]), ADMIN),
    ("shares_sort_mail_asc", path(None, [["mail", "asc"]]), ADMIN),
    ("shares_sort_status_asc", path(None, [["status", "asc"]]), ADMIN),
    ("shares_sort_created_at", path(None, [["created_at", "asc"]]), ADMIN),
    ("shares_sort_updated_at", path(None, [["updatedAt", "desc"]]), ADMIN),
    ("shares_sort_empty", path(None, []), ADMIN),
    ("shares_sort_unknown", path(None, [["bogus", "asc"]]), ADMIN),
    ("shares_sort_bad_dir", path(None, [["id", "up"]]), ADMIN),
    ("shares_sort_cf1", path(None, [["cf_1", "asc"]]), ADMIN),
    ("shares_sort_malformed", "/api/v3/shares?sortBy=abc", ADMIN),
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
manifest = {"base_url": BASE, "tag": "shares_filters_orders", "cases": []}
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
