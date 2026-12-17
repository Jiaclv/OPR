import hashlib, json, os, sys, urllib.parse, urllib.request, urllib.error

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options", "allow"]

def bearer(name):
    return {"Authorization": "Bearer " + TOKENS[name]}

ADMIN = bearer("ref_auth_admin")
MEMBER = bearer("ref_auth_member")

def enc_list(prefix, values):
    return "&".join(prefix + urllib.parse.quote(value, safe="") for value in values)

PROPS = ["id","project","subject","type","parent","status","priority","author","assignee","responsible","updatedAt","category","targetVersions","observedInVersions","startDate","dueDate","estimatedTime","remainingTime","spentTime","percentageDone","createdAt","duration","sharedWithUsers","labels","budget","materialCosts","laborCosts","overallCosts","storyPoints","position"]
REL_OF = ["relationsOfTypeRelates","relationsOfTypePrecedes","relationsOfTypeFollows","relationsOfTypeDuplicated","relationsOfTypeDuplicates","relationsOfTypeBlocked","relationsOfTypeBlocks","relationsOfTypePartof","relationsOfTypeIncludes","relationsOfTypeRequired","relationsOfTypeRequires"]
REL_CHILD = ["relationChild"]
REL_TO = ["relationsToType%d" % i for i in range(1, 8)]
ALL_VALID = PROPS + REL_OF + REL_CHILD + REL_TO

SNAKE_ALIASES = ["assigned_to","estimated_hours","remaining_hours","spent_hours","done_ratio","updated_on","created_on","due_date","start_date","story_points","material_costs","shared_with_users","relations_of_type_relates","relation_child","relations_to_type_1"]
V3_ALIASES = ["assignedTo","estimatedHours","doneRatio","percentageDone","remainingHours","spentHours","updatedAt","createdAt","dueDate","storyPoints"]

CASES = [
    ("wp_columns_all_valid_admin", "/api/v3/work_packages?pageSize=1&" + enc_list("columns%5B%5D=", ALL_VALID), ADMIN),
    ("wp_columns_all_relations_admin", "/api/v3/work_packages?pageSize=1&" + enc_list("columns%5B%5D=", REL_OF + REL_CHILD + REL_TO), ADMIN),
    ("wp_columns_snake_aliases_admin", "/api/v3/work_packages?pageSize=1&" + enc_list("columns%5B%5D=", SNAKE_ALIASES), ADMIN),
    ("wp_columns_v3_aliases_admin", "/api/v3/work_packages?pageSize=1&" + enc_list("columns%5B%5D=", V3_ALIASES), ADMIN),
    ("wp_columns_alias_c_admin", "/api/v3/work_packages?pageSize=1&c%5B%5D=id&c%5B%5D=subject", ADMIN),
    ("wp_columns_alias_column_names_admin", "/api/v3/work_packages?pageSize=1&column_names%5B%5D=id&column_names%5B%5D=subject", ADMIN),
    ("wp_columns_alias_c_member", "/api/v3/work_packages?c%5B%5D=id&c%5B%5D=subject&pageSize=2", MEMBER),
    ("wp_columns_dup_admin", "/api/v3/work_packages?columns%5B%5D=id&columns%5B%5D=subject&columns%5B%5D=id&pageSize=1", ADMIN),
    ("wp_columns_empty_then_id_admin", "/api/v3/work_packages?columns%5B%5D=&columns%5B%5D=id&pageSize=1", ADMIN),
    ("wp_columns_empty_only_admin", "/api/v3/work_packages?columns%5B%5D=&pageSize=1", ADMIN),
    ("wp_columns_invalid_manual_sorting_admin", "/api/v3/work_packages?columns%5B%5D=manualSorting&pageSize=1", ADMIN),
    ("wp_columns_invalid_typeahead_admin", "/api/v3/work_packages?columns%5B%5D=typeahead&pageSize=1", ADMIN),
    ("wp_columns_invalid_exact_match_admin", "/api/v3/work_packages?columns%5B%5D=exactMatch&pageSize=1", ADMIN),
    ("wp_columns_invalid_semantic_admin", "/api/v3/work_packages?columns%5B%5D=semanticSimilarity&pageSize=1", ADMIN),
    ("wp_columns_invalid_material_cost_admin", "/api/v3/work_packages?columns%5B%5D=materialCost&pageSize=1", ADMIN),
    ("wp_columns_invalid_assigned_to_id_admin", "/api/v3/work_packages?columns%5B%5D=assigned_to_id&pageSize=1", ADMIN),
    ("wp_columns_invalid_status_id_admin", "/api/v3/work_packages?columns%5B%5D=status_id&pageSize=1", ADMIN),
    ("wp_columns_invalid_type_id_admin", "/api/v3/work_packages?columns%5B%5D=type_id&pageSize=1", ADMIN),
    ("wp_columns_invalid_relation_type99_admin", "/api/v3/work_packages?columns%5B%5D=relationsToType99&pageSize=1", ADMIN),
    ("wp_columns_invalid_relation_typeabc_admin", "/api/v3/work_packages?columns%5B%5D=relationsToTypeabc&pageSize=1", ADMIN),
    ("wp_columns_invalid_alias_c_admin", "/api/v3/work_packages?c%5B%5D=bogus&pageSize=1", ADMIN),
    ("wp_columns_relation_hyphen_admin", "/api/v3/work_packages?columns%5B%5D=relationsToType-1&pageSize=1", ADMIN),
    ("wp_highlight_plain_status_admin", "/api/v3/work_packages?highlightedAttributes=status&pageSize=1", ADMIN),
    ("wp_highlight_plain_repeated_admin", "/api/v3/work_packages?highlightedAttributes=status&highlightedAttributes=priority&pageSize=1", ADMIN),
    ("wp_highlight_plain_path_admin", "/api/v3/work_packages?highlightedAttributes=%2Fapi%2Fv3%2Fqueries%2Fcolumns%2FdueDate&pageSize=1", ADMIN),
    ("wp_highlight_plain_snake_admin", "/api/v3/work_packages?highlightedAttributes=due_date&pageSize=1", ADMIN),
    ("wp_highlight_plain_subject_admin", "/api/v3/work_packages?highlightedAttributes=subject&pageSize=1", ADMIN),
    ("wp_highlight_bracket_dup_admin", "/api/v3/work_packages?highlightedAttributes%5B%5D=status&highlightedAttributes%5B%5D=status&pageSize=1", ADMIN),
    ("wp_columns_c_highlight_plain_member", "/api/v3/work_packages?c%5B%5D=id&highlightedAttributes=status&pageSize=2", MEMBER),
    ("wp_columns_workspace_c_admin", "/api/v3/workspaces/1/work_packages?c%5B%5D=id&c%5B%5D=subject&pageSize=1", ADMIN),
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
manifest = {"base_url": BASE, "tag": "work_package_columns_full", "cases": []}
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
