import hashlib, json, os, sys, urllib.parse, urllib.request, urllib.error
from concurrent.futures import ThreadPoolExecutor

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options", "allow"]
ADMIN = {"Authorization": "Bearer " + TOKENS["ref_auth_admin"]}
MEMBER = {"Authorization": "Bearer " + TOKENS["ref_auth_member"]}
OUTSIDER = {"Authorization": "Bearer " + TOKENS["ref_auth_outsider"]}

def enc(value):
    return urllib.parse.quote(json.dumps(value, separators=(",", ":")), safe="")

def f(key, op, values):
    return [{key: {"operator": op, "values": values}}]

def path(filters=None, sort=None, raw_filters=None, raw_sort=None, extra="pageSize=20"):
    parts = [extra]
    if raw_filters is not None:
        parts.append("filters=" + urllib.parse.quote(raw_filters, safe=""))
    elif filters is not None:
        parts.append("filters=" + enc(filters))
    if raw_sort is not None:
        parts.append("sortBy=" + urllib.parse.quote(raw_sort, safe=""))
    elif sort is not None:
        parts.append("sortBy=" + enc(sort))
    return "/api/v3/placeholder_users?" + "&".join(parts)

CASES = []
def add(name, p, headers=ADMIN):
    CASES.append((name, p, headers))

# Auth / defaults
add("ph_default_admin", "/api/v3/placeholder_users?pageSize=20", ADMIN)
add("ph_default_member", "/api/v3/placeholder_users?pageSize=20", MEMBER)
add("ph_default_outsider", "/api/v3/placeholder_users?pageSize=20", OUTSIDER)
add("ph_anonymous_invalid_filter", path(f("name", "=", [""])), None)
add("ph_empty_filters", path([]), ADMIN)

# name filter
for name, key, op, values in [
    ("ph_name_eq", "name", "=", ["Alice"]),
    ("ph_name_tilde", "name", "~", ["Ali"]),
    ("ph_name_not", "name", "!", ["Alice"]),
    ("ph_name_nottilde", "name", "!~", ["Ali"]),
    ("ph_name_eq_multi", "name", "=", ["Alice", "Bob"]),
    ("ph_name_eq_dup", "name", "=", ["Alice", "Alice"]),
    ("ph_name_eq_blank_present", "name", "=", ["", "Alice"]),
    ("ph_name_tilde_blank_present", "name", "~", ["", "Ali"]),
    ("ph_name_star", "name", "*", ["x"]),
    ("ph_name_everywhere", "name", "**", ["x"]),
    ("ph_name_blank", "name", "=", [""]),
    ("ph_name_space", "name", "~", [" "]),
    ("ph_name_empty", "name", "=", []),
    ("ph_name_not_blank", "name", "!", [""]),
    ("ph_name_nottilde_blank", "name", "!~", [""]),
    ("ph_name_alias_nameId", "nameId", "=", ["Alice"]),
    ("ph_name_alias_cap_Name", "Name", "=", ["Alice"]),
]:
    add(name, path(f(key, op, values)))

# anyNameAttribute filter
for name, key, op, values in [
    ("ph_any_tilde", "anyNameAttribute", "~", ["Ali"]),
    ("ph_any_everywhere", "anyNameAttribute", "**", ["Ali"]),
    ("ph_any_nottilde", "anyNameAttribute", "!~", ["Ali"]),
    ("ph_any_eq", "anyNameAttribute", "=", ["Ali"]),
    ("ph_any_not", "anyNameAttribute", "!", ["Ali"]),
    ("ph_any_star", "anyNameAttribute", "*", ["x"]),
    ("ph_any_blank_tilde", "anyNameAttribute", "~", [""]),
    ("ph_any_blank_everywhere", "anyNameAttribute", "**", [""]),
    ("ph_any_space_everywhere", "anyNameAttribute", "**", [" "]),
    ("ph_any_blank_nottilde", "anyNameAttribute", "!~", [""]),
    ("ph_any_space_tilde", "anyNameAttribute", "~", [" "]),
    ("ph_any_space_nottilde", "anyNameAttribute", "!~", [" "]),
    ("ph_any_empty", "anyNameAttribute", "~", []),
    ("ph_any_multi", "anyNameAttribute", "~", ["Ali", "Bob"]),
    ("ph_any_tilde_blank_present", "anyNameAttribute", "~", ["", "Ali"]),
    ("ph_any_alias_snake", "any_name_attribute", "~", ["Ali"]),
    ("ph_any_alias_id", "anyNameAttributeId", "~", ["Ali"]),
    ("ph_any_alias_plain", "any_name_attribute_id", "~", ["Ali"]),
]:
    add(name, path(f(key, op, values)))

for name, text in [
    ("ph_raw_any_everywhere_empty", '[{"anyNameAttribute":{"operator":"**","values":[]}}]'),
    ("ph_raw_any_everywhere_no_values", '[{"anyNameAttribute":{"operator":"**"}}]'),
    ("ph_raw_any_everywhere_null_values", '[{"anyNameAttribute":{"operator":"**","values":null}}]'),
    ("ph_raw_any_everywhere_null_item", '[{"anyNameAttribute":{"operator":"**","values":[null]}}]'),
]:
    add(name, path(raw_filters=text))

# group filter
for name, key, op, values in [
    ("ph_group_eq_minus1", "group", "=", ["-1"]),
    ("ph_group_not_minus1", "group", "!", ["-1"]),
    ("ph_group_star", "group", "*", [""]),
    ("ph_group_none", "group", "!*", [""]),
    ("ph_group_eq1", "group", "=", ["1"]),
    ("ph_group_not1", "group", "!", ["1"]),
    ("ph_group_abc", "group", "=", ["abc"]),
    ("ph_group_blank", "group", "=", [""]),
    ("ph_group_space", "group", "=", [" "]),
    ("ph_group_empty", "group", "=", []),
    ("ph_group_dup", "group", "=", ["-1", "-1"]),
    ("ph_group_multi", "group", "=", ["-1", "1"]),
    ("ph_group_badop", "group", "~", ["-1"]),
    ("ph_group_badop_blank", "group", "~", [""]),
    ("ph_group_blank_mixed", "group", "=", ["", "-1"]),
    ("ph_group_not_blank_minus1", "group", "!", ["", "-1"]),
    ("ph_group_alias_groupId", "groupId", "=", ["-1"]),
    ("ph_group_alias_cap_Group", "Group", "=", ["-1"]),
    ("ph_group_alias_group_id", "group_id", "=", ["-1"]),
]:
    add(name, path(f(key, op, values)))

# status filter
for name, key, op, values in [
    ("ph_status_eq_active", "status", "=", ["active"]),
    ("ph_status_not_active", "status", "!", ["active"]),
    ("ph_status_eq_locked", "status", "=", ["locked"]),
    ("ph_status_eq_deleted", "status", "=", ["deleted"]),
    ("ph_status_multi", "status", "=", ["active", "locked"]),
    ("ph_status_not_multi", "status", "!", ["active", "locked"]),
    ("ph_status_minus1_eq", "status", "=", ["-1"]),
    ("ph_status_minus1_not", "status", "!", ["-1"]),
    ("ph_status_invalid", "status", "=", ["bogus"]),
    ("ph_status_star", "status", "*", [""]),
    ("ph_status_blank", "status", "=", [""]),
    ("ph_status_empty", "status", "=", []),
    ("ph_status_dup", "status", "=", ["active", "active"]),
    ("ph_status_blank_mixed", "status", "=", ["", "active"]),
    ("ph_status_not_minus1_blank", "status", "!", ["", "-1"]),
    ("ph_status_badop", "status", "~", ["active"]),
    ("ph_status_badop_bogus", "status", "~", ["bogus"]),
    ("ph_status_alias_statusId", "statusId", "=", ["active"]),
    ("ph_status_alias_status_id", "status_id", "=", ["active"]),
]:
    add(name, path(f(key, op, values)))

# hasUserFilter filter
for name, key, op, values in [
    ("ph_huf_eq_t", "hasUserFilter", "=", ["t"]),
    ("ph_huf_eq_f", "hasUserFilter", "=", ["f"]),
    ("ph_huf_not_t", "hasUserFilter", "!", ["t"]),
    ("ph_huf_not_f", "hasUserFilter", "!", ["f"]),
    ("ph_huf_minus1_eq", "hasUserFilter", "=", ["-1"]),
    ("ph_huf_minus1_not", "hasUserFilter", "!", ["-1"]),
    ("ph_huf_invalid", "hasUserFilter", "=", ["yes"]),
    ("ph_huf_blank", "hasUserFilter", "=", [""]),
    ("ph_huf_empty", "hasUserFilter", "=", []),
    ("ph_huf_star", "hasUserFilter", "*", [""]),
    ("ph_huf_multi", "hasUserFilter", "=", ["t", "f"]),
    ("ph_huf_dup", "hasUserFilter", "=", ["t", "t"]),
    ("ph_huf_blank_mixed", "hasUserFilter", "=", ["", "t"]),
    ("ph_huf_badop", "hasUserFilter", "~", ["t"]),
    ("ph_huf_badop_bogus", "hasUserFilter", "~", ["yes"]),
    ("ph_huf_badop_blank", "hasUserFilter", "~", [""]),
    ("ph_huf_alias_snake", "has_user_filter", "=", ["t"]),
    ("ph_huf_alias_id", "hasUserFilterId", "=", ["t"]),
]:
    add(name, path(f(key, op, values)))

# Unknown filters
for name, key in [
    ("ph_unknown_bogus", "bogus"),
    ("ph_unknown_bogus_key", "bogus_key"),
    ("ph_unknown_bogusKey", "bogusKey"),
    ("ph_unknown_customField1", "customField1"),
    ("ph_unknown_cf_1", "cf_1"),
    ("ph_unknown_readian", "readian"),
    ("ph_unknown_member", "member"),
    ("ph_unknown_number_key", "1"),
    ("ph_unknown_trailing", "trailing_"),
]:
    add(name, path(f(key, "=", ["x"])))

# Malformed payloads
for name, text in [
    ("ph_raw_abc", "abc"),
    ("ph_raw_object", "{}"),
    ("ph_raw_empty_item", "[{}]"),
    ("ph_raw_null_item", "[null]"),
    ("ph_raw_not_array", '{"name":{"operator":"=","values":["Alice"]}}'),
    ("ph_raw_missing_op", '[{"name":{"values":["x"]}}]'),
    ("ph_raw_missing_values", '[{"name":{"operator":"="}}]'),
    ("ph_raw_null_op", '[{"name":{"operator":null,"values":["x"]}}]'),
    ("ph_raw_op_number", '[{"name":{"operator":1,"values":["x"]}}]'),
    ("ph_raw_values_num", '[{"name":{"operator":"=","values":[1]}}]'),
    ("ph_raw_values_str", '[{"name":{"operator":"=","values":"x"}}]'),
    ("ph_raw_values_null", '[{"name":{"operator":"=","values":null}}]'),
    ("ph_raw_values_obj", '[{"name":{"operator":"=","values":{"a":1}}}]'),
    ("ph_raw_values_nested", '[{"name":{"operator":"=","values":[["x"]]}}]'),
    ("ph_raw_unknown_op_number", '[{"bogus":{"operator":1,"values":["x"]}}]'),
    ("ph_raw_two_keys_name_status", '[{"name":{"operator":"=","values":["x"]},"status":{"operator":"=","values":["active"]}}]'),
    ("ph_raw_two_keys_status_name", '[{"status":{"operator":"=","values":["active"]},"name":{"operator":"=","values":["x"]}}]'),
]:
    add(name, path(raw_filters=text))
add("ph_raw_empty_param", "/api/v3/placeholder_users?filters=", ADMIN)

# Combined filters and duplicates
add("ph_combo_two_valid", path([{"name": {"operator": "=", "values": ["Alice"]}}, {"status": {"operator": "=", "values": ["active"]}}]))
add("ph_combo_dup_name", path([{"name": {"operator": "=", "values": ["Alice"]}}, {"status": {"operator": "=", "values": ["active"]}}, {"nameId": {"operator": "~", "values": ["Al"]}}]))
add("ph_combo_dup_invalid_then_valid", path([{"name": {"operator": "*", "values": ["x"]}}, {"name": {"operator": "=", "values": ["Alice"]}}]))
add("ph_combo_dup_valid_then_invalid", path([{"name": {"operator": "=", "values": ["Alice"]}}, {"name": {"operator": "*", "values": ["x"]}}]))
add("ph_combo_all_five", path([
    {"name": {"operator": "=", "values": ["Alice"]}},
    {"anyNameAttribute": {"operator": "**", "values": ["Ali"]}},
    {"group": {"operator": "=", "values": ["-1"]}},
    {"status": {"operator": "=", "values": ["active"]}},
    {"hasUserFilter": {"operator": "=", "values": ["t"]}},
]))
add("ph_combo_multi_error", path([{"name": {"operator": "=", "values": [""]}}, {"bogus": {"operator": "=", "values": ["x"]}}]))
add("ph_combo_multi_error_sort", path([{"name": {"operator": "=", "values": [""]}}, {"bogus": {"operator": "=", "values": ["x"]}}], [["name", "up"], ["bogus", "asc"]]))
add("ph_combo_bad_filter_bad_sort", path(f("name", "=", [""]), [["bogus", "asc"]]))
add("ph_combo_malformed_both", path(raw_filters="abc") + "&sortBy=xyz")
add("ph_combo_badfilter_malformed_sort", "/api/v3/placeholder_users?filters=" + enc(f("name", "=", [""])) + "&sortBy=xyz")
add("ph_combo_validfilter_bad_sort_value", path(f("name", "=", ["Alice"]), [["bogus", "asc"]]))

# Sorting valid keys
for name, sort in [
    ("ph_sort_id_asc", [["id", "asc"]]),
    ("ph_sort_id_desc", [["id", "desc"]]),
    ("ph_sort_name_asc", [["name", "asc"]]),
    ("ph_sort_name_desc", [["name", "desc"]]),
    ("ph_sort_created_at_asc", [["created_at", "asc"]]),
    ("ph_sort_createdAt_desc", [["createdAt", "desc"]]),
    ("ph_sort_updated_at_desc", [["updated_at", "desc"]]),
    ("ph_sort_updatedAt_asc", [["updatedAt", "asc"]]),
    ("ph_sort_group_asc", [["group", "asc"]]),
    ("ph_sort_group_desc", [["group", "desc"]]),
    ("ph_sort_upper_alias_ID_desc", [["ID", "desc"]]),
    ("ph_sort_empty", []),
    ("ph_sort_upper_dir", [["id", "ASC"]]),
    ("ph_sort_multi", [["created_at", "asc"], ["name", "desc"]]),
    ("ph_sort_dup", [["name", "asc"], ["name", "desc"]]),
    ("ph_sort_dup_bad_then_good", [["name", "up"], ["name", "asc"]]),
    ("ph_sort_dup_good_then_bad", [["name", "asc"], ["name", "up"]]),
]:
    add(name, path(None, sort))
add("ph_sort_with_filter", path(f("name", "=", ["Alice"]), [["name", "asc"]]))
add("ph_sort_multi_with_filter", path([{"status": {"operator": "=", "values": ["active"]}}, {"name": {"operator": "~", "values": ["Al"]}}], [["updated_at", "asc"], ["created_at", "desc"], ["group", "asc"]]))
add("ph_sort_obj", path(raw_sort='{"name":"asc"}'))
add("ph_sort_obj_empty", path(raw_sort="{}"))
add("ph_sort_obj_bad_dir", path(raw_sort='{"name":"up"}'))
add("ph_sort_multi_obj_unknown", path(raw_sort='{"reason":"asc","id":"desc"}'))

# Sorting invalid directions and unknown keys
for key, suffix in [
    ("id", "id"), ("name", "name"), ("created_at", "created_at"),
    ("updated_at", "updated_at"), ("group", "group"),
]:
    add("ph_sort_baddir_" + suffix, path(None, [[key, "up"]]))
add("ph_sort_baddir_alias_ID", path(None, [["ID", "up"]]))

for name, key in [
    ("ph_sort_unknown_bogus", "bogus"),
    ("ph_sort_unknown_nope", "nope"),
    ("ph_sort_unknown_cf1", "cf_1"),
    ("ph_sort_unknown_customField1", "customField1"),
    ("ph_sort_unknown_created_on", "created_on"),
    ("ph_sort_unknown_updatedOn", "updatedOn"),
    ("ph_sort_unknown_projectId", "projectId"),
    ("ph_sort_unknown_groupId", "groupId"),
    ("ph_sort_unknown_group_id", "group_id"),
    ("ph_sort_unknown_name_id", "name_id"),
    ("ph_sort_unknown_bogus_key", "bogus_key"),
    ("ph_sort_unknown_URLValue", "URLValue"),
    ("ph_sort_unknown_leading", "_leading"),
    ("ph_sort_unknown_trailing", "trailing_"),
    ("ph_sort_unknown_x_y_z", "x_y_z"),
]:
    add(name, path(None, [[key, "asc"]]))
add("ph_sort_unknown_baddir", path(None, [["bogus", "up"]]))
add("ph_sort_two_bad", path(None, [["bogus", "asc"], ["nope", "desc"]]))
add("ph_sort_bad_then_good", path(None, [["bogus", "asc"], ["id", "asc"]]))
add("ph_sort_good_then_bad", path(None, [["id", "asc"], ["bogus", "asc"]]))
add("ph_sort_malformed_abc", path(raw_sort="abc"))
add("ph_sort_malformed_num", path(raw_sort='[["id",1]]'))
add("ph_sort_malformed_short", path(raw_sort='[["id"]]'))
add("ph_sort_malformed_long", path(raw_sort='[["id","asc","x"]]'))
add("ph_sort_malformed_null", path(raw_sort="null"))
add("ph_sort_malformed_obj_num", path(raw_sort='{"id":1}'))
add("ph_sort_empty_param", "/api/v3/placeholder_users?sortBy=", ADMIN)

names = [c[0] for c in CASES]
assert len(names) == len(set(names)), "duplicate case name"
assert len(names) == len({n.lower() for n in names}), "duplicate case-insensitive name"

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
manifest = {"base_url": BASE, "tag": "placeholder_users_filters_orders", "cases": []}
with ThreadPoolExecutor(max_workers=4) as executor:
    results = list(executor.map(lambda item: call(item[1], item[2]), CASES))
for (name, path, headers), rec in zip(CASES, results):
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as fh:
        json.dump(rec, fh, ensure_ascii=False, indent=2); fh.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as fh:
    json.dump(manifest, fh, ensure_ascii=False, indent=2); fh.write("\n")
print("cases:", len(manifest["cases"]))
