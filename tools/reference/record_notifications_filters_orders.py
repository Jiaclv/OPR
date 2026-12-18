import hashlib, json, os, sys, urllib.parse, urllib.request, urllib.error
from concurrent.futures import ThreadPoolExecutor

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options", "allow"]
ADMIN = {"Authorization": "Bearer " + TOKENS["ref_auth_admin"]}
MEMBER = {"Authorization": "Bearer " + TOKENS["ref_auth_member"]}
SHARE = {"Authorization": "Bearer " + TOKENS["ref_auth_share"]}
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
    return "/api/v3/notifications?" + "&".join(parts)

def rawf(text):
    return path(raw_filters=text)

def raws(text):
    return path(raw_sort=text)

CASES = []
def add(name, p, headers=ADMIN):
    CASES.append((name, p, headers))

# Auth and defaults
add("notif_default_admin", "/api/v3/notifications?pageSize=20", ADMIN)
add("notif_default_member", "/api/v3/notifications?pageSize=20", MEMBER)
add("notif_default_anonymous", "/api/v3/notifications?pageSize=20", None)
add("notif_empty_filters", path([]), ADMIN)
add("notif_empty_filters_param", "/api/v3/notifications?filters=", ADMIN)

# Malformed and coercible filter payloads
for name, text in [
    ("notif_raw_abc", "abc"),
    ("notif_raw_object", "{}"),
    ("notif_raw_empty_item", "[{}]"),
    ("notif_raw_null_item", "[null]"),
    ("notif_raw_not_array", '{"id":{"operator":"=","values":["-1"]}}'),
    ("notif_raw_id_empty", '[{"id":{}}]'),
    ("notif_raw_id_missing_op", '[{"id":{"values":["-1"]}}]'),
    ("notif_raw_id_missing_values", '[{"id":{"operator":"="}}]'),
    ("notif_raw_id_null_op", '[{"id":{"operator":null,"values":["-1"]}}]'),
    ("notif_raw_id_op_number", '[{"id":{"operator":1,"values":["-1"]}}]'),
    ("notif_raw_id_op_bool", '[{"id":{"operator":true,"values":["-1"]}}]'),
    ("notif_raw_id_values_num", '[{"id":{"operator":"=","values":[-1]}}]'),
    ("notif_raw_id_values_str", '[{"id":{"operator":"=","values":"-1"}}]'),
    ("notif_raw_id_values_null", '[{"id":{"operator":"=","values":null}}]'),
    ("notif_raw_id_values_obj", '[{"id":{"operator":"=","values":{"a":1}}}]'),
    ("notif_raw_id_values_num1", '[{"id":{"operator":"=","values":[1]}}]'),
    ("notif_raw_id_values_float", '[{"id":{"operator":"=","values":[-1.0]}}]'),
    ("notif_raw_id_values_bool", '[{"id":{"operator":"=","values":[true]}}]'),
    ("notif_raw_id_values_nested", '[{"id":{"operator":"=","values":[["-1"]]}}]'),
    ("notif_raw_nonstring_spec", '[{"id":1}]'),
    ("notif_raw_unknown_op_num", '[{"bogus":{"operator":1,"values":["x"]}}]'),
    ("notif_raw_two_keys_id_reason", '[{"id":{"operator":"=","values":["-1"]},"reason":{"operator":"=","values":["mentioned"]}}]'),
    ("notif_raw_two_keys_reason_id", '[{"reason":{"operator":"=","values":["mentioned"]},"id":{"operator":"=","values":["-1"]}}]'),
]:
    add(name, rawf(text))

# id filter
add("notif_id_eq_minus1", path(f("id", "=", ["-1"])))
add("notif_id_not_minus1", path(f("id", "!", ["-1"])))
add("notif_id_eq1", path(f("id", "=", ["1"])))
add("notif_id_not1", path(f("id", "!", ["1"])))
add("notif_id_abc", path(f("id", "=", ["abc"])))
add("notif_id_blank", path(f("id", "=", [""])))
add("notif_id_empty", path(f("id", "=", [])))
add("notif_id_star", path(f("id", "*", [""])))
add("notif_id_none", path(f("id", "!*", [""])))
add("notif_id_dup", path(f("id", "=", ["-1", "-1"])))
add("notif_id_blank_minus1", path(f("id", "=", ["", "-1"])))
add("notif_id_badop_badval", path(f("id", "~", ["1"])))
add("notif_id_badop_blank", path(f("id", "~", [""])))
add("notif_id_alias_id_id", path(f("id_id", "=", ["-1"])))
add("notif_id_alias_ID", path(f("ID", "=", ["-1"])))

# project filter
add("notif_project_eq1", path(f("project", "=", ["1"])))
add("notif_project_eq3", path(f("project", "=", ["3"])))
add("notif_project_not1", path(f("project", "!", ["1"])))
add("notif_project_minus1", path(f("project", "=", ["-1"])))
add("notif_project_any", path(f("project", "*", [""])))
add("notif_project_none", path(f("project", "!*", [""])))
add("notif_project_multi", path(f("project", "=", ["1", "3"])))
add("notif_project_dup", path(f("project", "=", ["1", "1"])))
add("notif_project_ws", path(f("project", "=", [" 1 "])))
add("notif_project_plus", path(f("project", "=", ["+1"])))
add("notif_project_underscore", path(f("project", "=", ["1_0"])))
add("notif_project_float", path(f("project", "=", ["1.0"])))
add("notif_project_abc", path(f("project", "=", ["abc"])))
add("notif_project_blank", path(f("project", "=", [""])))
add("notif_project_space", path(f("project", "=", [" "])))
add("notif_project_empty", path(f("project", "=", [])))
add("notif_project_badop", path(f("project", "~", ["1"])))
add("notif_project_badop_blank", path(f("project", "~", [""])))
add("notif_project_badop_abc", path(f("project", "~", ["abc"])))
add("notif_project_star_value", path(f("project", "*", ["abc"])))
add("notif_project_none_blank", path(f("project", "!*", [""])))
add("notif_project_alias_projectId", path(f("projectId", "=", ["1"])))
add("notif_project_alias_project_id", path(f("project_id", "=", ["1"])))
add("notif_project_alias_Project", path(f("Project", "=", ["1"])))
add("notif_project_alias_projectIdId", path(f("projectIdId", "=", ["1"])))
add("notif_project_alias_project_not_blank", f_path := path(f("projectId", "!", [])))

# reason filter
add("notif_reason_mentioned", path(f("reason", "=", ["mentioned"])))
add("notif_reason_dateAlert", path(f("reason", "=", ["dateAlert"])))
add("notif_reason_reminder", path(f("reason", "=", ["reminder"])))
add("notif_reason_not_mentioned", path(f("reason", "!", ["mentioned"])))
add("notif_reason_multi", path(f("reason", "=", ["mentioned", "assigned"])))
add("notif_reason_minus1", path(f("reason", "=", ["-1"])))
add("notif_reason_not_minus1", path(f("reason", "!", ["-1"])))
add("notif_reason_multi_minus1", path(f("reason", "=", ["mentioned", "-1"])))
add("notif_reason_invalid", path(f("reason", "=", ["bogus"])))
add("notif_reason_blank", path(f("reason", "=", [""])))
add("notif_reason_empty", path(f("reason", "=", [])))
add("notif_reason_star", path(f("reason", "*", [""])))
add("notif_reason_none", path(f("reason", "!*", [""])))
add("notif_reason_badop_valid", path(f("reason", "~", ["mentioned"])))
add("notif_reason_badop_bogus", path(f("reason", "~", ["bogus"])))
add("notif_reason_blank_mixed", path(f("reason", "=", ["", "mentioned"])))
add("notif_reason_alias_reasonId", path(f("reasonId", "=", ["mentioned"])))
add("notif_reason_alias_upper_ReasonID", path(f("ReasonID", "=", ["mentioned"])))

# readIAN filter
add("notif_readian_eq_t", path(f("readIAN", "=", ["t"])))
add("notif_readian_eq_f", path(f("readIAN", "=", ["f"])))
add("notif_readian_not_t", path(f("readIAN", "!", ["t"])))
add("notif_readian_not_f", path(f("readIAN", "!", ["f"])))
add("notif_readian_alias_readIan", path(f("readIan", "=", ["t"])))
add("notif_readian_alias_read_ian", path(f("read_ian", "=", ["t"])))
add("notif_readian_alias_upper_ReadIAN", path(f("ReadIAN", "=", ["t"])))
add("notif_readian_alias_readIanId", path(f("readIanId", "=", ["t"])))
add("notif_readian_invalid", path(f("readIAN", "=", ["yes"])))
add("notif_readian_blank", path(f("readIAN", "=", [""])))
add("notif_readian_empty", path(f("readIAN", "=", [])))
add("notif_readian_star", path(f("readIAN", "*", [""])))
add("notif_readian_multi", path(f("readIAN", "=", ["t", "f"])))
add("notif_readian_not_multi", path(f("readIAN", "!", ["t", "f"])))
add("notif_readian_dup", path(f("readIAN", "=", ["t", "t"])))
add("notif_readian_minus1_eq", path(f("readIAN", "=", ["-1"])))
add("notif_readian_minus1_not", path(f("readIAN", "!", ["-1"])))
add("notif_readian_t_minus1", path(f("readIAN", "=", ["t", "-1"])))
add("notif_readian_blank_t", path(f("readIAN", "=", ["", "t"])))
add("notif_readian_f_space", path(f("readIAN", "=", ["f", " "])))
add("notif_readian_not_blank_minus1", path(f("readIAN", "!", ["", "-1"])))
add("notif_readian_badop_valid", path(f("readIAN", "~", ["t"])))
add("notif_readian_badop_blank", path(f("readIAN", "~", [""])))
add("notif_readian_badop_bogus", path(f("readIAN", "~", ["bogus"])))

# resourceType filter
add("notif_rtype_wp", path(f("resourceType", "=", ["WorkPackage"])))
add("notif_rtype_not_wp", path(f("resourceType", "!", ["WorkPackage"])))
add("notif_rtype_minus1_eq", path(f("resourceType", "=", ["-1"])))
add("notif_rtype_minus1_not", path(f("resourceType", "!", ["-1"])))
add("notif_rtype_invalid", path(f("resourceType", "=", ["News"])))
add("notif_rtype_blank", path(f("resourceType", "=", [""])))
add("notif_rtype_space", path(f("resourceType", "=", [" "])))
add("notif_rtype_dup", path(f("resourceType", "=", ["WorkPackage", "WorkPackage"])))
add("notif_rtype_star", path(f("resourceType", "*", [""])))
add("notif_rtype_badop_bogus", path(f("resourceType", "~", ["Bogus"])))
add("notif_rtype_badop_blank", path(f("resourceType", "~", [""])))
add("notif_rtype_blank_mixed", path(f("resourceType", "=", ["", "WorkPackage"])))
add("notif_rtype_alias_snake", path(f("resource_type", "=", ["WorkPackage"])))
add("notif_rtype_alias_ResourceTypeId", path(f("ResourceTypeId", "=", ["WorkPackage"])))

# resourceId filter
add("notif_rid_38_admin", path(f("resourceId", "=", ["38"])))
add("notif_rid_not_38_admin", path(f("resourceId", "!", ["38"])))
add("notif_rid_minus1", path(f("resourceId", "=", ["-1"])))
add("notif_rid_38_minus1", path(f("resourceId", "=", ["38", "-1"])))
add("notif_rid_not_38_minus1", path(f("resourceId", "!", ["38", "-1"])))
add("notif_rid_1_admin", path(f("resourceId", "=", ["1"])))
add("notif_rid_999_admin", path(f("resourceId", "=", ["999"])))
add("notif_rid_abc", path(f("resourceId", "=", ["abc"])))
add("notif_rid_blank", path(f("resourceId", "=", [""])))
add("notif_rid_empty", path(f("resourceId", "=", [])))
add("notif_rid_dup", path(f("resourceId", "=", ["38", "38"])))
add("notif_rid_star", path(f("resourceId", "*", [""])))
add("notif_rid_blank_38", path(f("resourceId", "=", ["", "38"])))
add("notif_rid_badop_38", path(f("resourceId", "~", ["38"])))
add("notif_rid_alias_resource", path(f("resource", "=", ["38"])))
add("notif_rid_alias_resource_id", path(f("resource_id", "=", ["38"])))
add("notif_rid_alias_cap_Resource", path(f("Resource", "=", ["38"])))
add("notif_rid_alias_cap_ResourceID", path(f("ResourceID", "=", ["38"])))
add("notif_rid_member_38", path(f("resourceId", "=", ["38"])), MEMBER)
add("notif_rid_member_39", path(f("resourceId", "=", ["39"])), MEMBER)
add("notif_rid_member_1", path(f("resourceId", "=", ["1"])), MEMBER)
add("notif_rid_share_38", path(f("resourceId", "=", ["38"])), SHARE)
add("notif_rid_share_39", path(f("resourceId", "=", ["39"])), SHARE)
add("notif_rid_outsider_38", path(f("resourceId", "=", ["38"])), OUTSIDER)

# Unknown filters
for name, key in [
    ("notif_unknown_bogus", "bogus"),
    ("notif_unknown_bogus_key", "bogus_key"),
    ("notif_unknown_bogusKey", "bogusKey"),
    ("notif_unknown_customField1", "customField1"),
    ("notif_unknown_cf_1", "cf_1"),
    ("notif_unknown_readian", "readian"),
    ("notif_unknown_cap_Readian", "Readian"),
    ("notif_unknown_trailing", "trailing_"),
    ("notif_unknown_x_y_z", "x_y_z"),
    ("notif_unknown_number_key", "1"),
]:
    add(name, path(f(key, "=", ["x"])))

# Combined filters and duplicate replacement
add("notif_combo_two_valid", path([{"project": {"operator": "=", "values": ["1"]}}, {"reason": {"operator": "=", "values": ["mentioned"]}}]))
add("notif_combo_dup_project", path([{"project": {"operator": "=", "values": ["1"]}}, {"reason": {"operator": "=", "values": ["mentioned"]}}, {"projectId": {"operator": "!", "values": ["3"]}}]))
add("notif_combo_dup_reason", path([{"reason": {"operator": "=", "values": ["mentioned"]}}, {"reason": {"operator": "!", "values": ["assigned"]}}]))
add("notif_combo_dup_invalid_then_valid", path([{"id": {"operator": "=", "values": ["1"]}}, {"id": {"operator": "=", "values": ["-1"]}}]))
add("notif_combo_dup_valid_then_invalid", path([{"id": {"operator": "=", "values": ["-1"]}}, {"id": {"operator": "=", "values": ["1"]}}]))
add("notif_combo_valid_bad_valid", path([{"reason": {"operator": "=", "values": ["mentioned"]}}, {"bogus": {"operator": "=", "values": ["x"]}}, {"resourceType": {"operator": "~", "values": ["Bogus", ""]}}]))
add("notif_combo_two_invalid", path([{"id": {"operator": "=", "values": ["1"]}}, {"project": {"operator": "=", "values": ["abc"]}}]))
add("notif_combo_unknown_plus_bad", path([{"bogus": {"operator": "=", "values": ["x"]}}, {"id": {"operator": "=", "values": ["1"]}}]))
add("notif_combo_all_six", path([
    {"id": {"operator": "=", "values": ["-1"]}},
    {"project": {"operator": "=", "values": ["1"]}},
    {"reason": {"operator": "=", "values": ["mentioned"]}},
    {"readIAN": {"operator": "=", "values": ["t"]}},
    {"resourceType": {"operator": "=", "values": ["WorkPackage"]}},
    {"resourceId": {"operator": "=", "values": ["38"]}},
]))
add("notif_combo_bad_filter_bad_sort", path(f("id", "=", ["1"]), [["name", "asc"]]))
add("notif_combo_unknown_bad_sort", path(f("bogus", "=", ["x"]), [["name", "asc"]]))
add("notif_combo_multi_errors", path([{"id": {"operator": "=", "values": ["1"]}}, {"project": {"operator": "=", "values": ["abc"]}}], [["name", "asc"], ["updated", "desc"]]))
add("notif_combo_malformed_both", rawf("abc") + "&sortBy=xyz")
add("notif_combo_badfilter_malformed_sort", "/api/v3/notifications?filters=" + enc(f("id", "=", ["1"])) + "&sortBy=xyz")
add("notif_combo_validfilter_bad_sort_value", path(f("id", "=", ["-1"]), [["name", "asc"]]))

# Sorting valid keys and aliases
for name, sort in [
    ("notif_sort_id_asc", [["id", "asc"]]),
    ("notif_sort_id_desc", [["id", "desc"]]),
    ("notif_sort_upper_alias_ID_desc", [["ID", "desc"]]),
    ("notif_sort_created_at_asc", [["created_at", "asc"]]),
    ("notif_sort_createdAt_desc", [["createdAt", "desc"]]),
    ("notif_sort_updated_at_desc", [["updated_at", "desc"]]),
    ("notif_sort_updatedAt_asc", [["updatedAt", "asc"]]),
    ("notif_sort_project_asc", [["project", "asc"]]),
    ("notif_sort_reason_desc", [["reason", "desc"]]),
    ("notif_sort_readIAN_asc", [["readIAN", "asc"]]),
    ("notif_sort_readIan_desc", [["readIan", "desc"]]),
    ("notif_sort_read_ian_asc", [["read_ian", "asc"]]),
    ("notif_sort_title_alias_ReadIan_asc", [["ReadIan", "asc"]]),
    ("notif_sort_multi", [["created_at", "asc"], ["id", "asc"]]),
    ("notif_sort_dup_same", [["id", "asc"], ["id", "desc"]]),
    ("notif_sort_dup_alias", [["readIAN", "asc"], ["read_ian", "desc"]]),
    ("notif_sort_dup_bad_then_good", [["id", "up"], ["id", "asc"]]),
    ("notif_sort_dup_good_then_bad", [["id", "asc"], ["id", "up"]]),
    ("notif_sort_empty", []),
    ("notif_sort_upper_dir", [["id", "ASC"]]),
]:
    add(name, path(None, sort))

add("notif_sort_obj", raws('{"id":"asc"}'))
add("notif_sort_obj_empty", raws("{}"))
add("notif_sort_obj_bad_dir", raws('{"id":"up"}'))
add("notif_sort_with_filter", path(f("project", "=", ["1"]), [["id", "desc"]]))
add("notif_sort_multi_with_filter", path([{"reason": {"operator": "=", "values": ["mentioned"]}}, {"project": {"operator": "=", "values": ["1"]}}], [["updated_at", "asc"], ["created_at", "desc"], ["readIAN", "asc"]]))

# Sorting invalid directions and unknown keys
for key, suffix in [
    ("id", "id"), ("created_at", "created_at"), ("updated_at", "updated_at"),
    ("project", "project"), ("reason", "reason"), ("readIAN", "readian"),
    ("ID", "upper_ID"), ("createdAt", "createdAt"), ("projectId", "projectId"),
]:
    add("notif_sort_baddir_" + suffix, path(None, [[key, "up"]]))

for name, key in [
    ("notif_sort_unknown_name", "name"),
    ("notif_sort_unknown_updated", "updated"),
    ("notif_sort_unknown_cf1", "cf_1"),
    ("notif_sort_unknown_customField1", "customField1"),
    ("notif_sort_unknown_created_on", "created_on"),
    ("notif_sort_unknown_updatedOn", "updatedOn"),
    ("notif_sort_unknown_projectId", "projectId"),
    ("notif_sort_unknown_project_id", "project_id"),
    ("notif_sort_unknown_reason_id", "reason_id"),
    ("notif_sort_unknown_read_ian_id", "read_ian_id"),
    ("notif_sort_unknown_readian", "readian"),
    ("notif_sort_unknown_cap_Readian", "Readian"),
    ("notif_sort_unknown_bogus_key", "bogus_key"),
    ("notif_sort_unknown_x_y_z", "x_y_z"),
    ("notif_sort_unknown_URLValue", "URLValue"),
    ("notif_sort_unknown_leading", "_leading"),
    ("notif_sort_unknown_trailing", "trailing_"),
    ("notif_sort_unknown_name_baddir", "name"),
]:
    if name.endswith("_baddir"):
        add(name, path(None, [[key, "up"]]))
    else:
        add(name, path(None, [[key, "asc"]]))

add("notif_sort_bad_then_good", path(None, [["name", "asc"], ["id", "asc"]]))
add("notif_sort_good_then_bad", path(None, [["id", "asc"], ["name", "asc"]]))
add("notif_sort_two_bad", path(None, [["name", "asc"], ["updated", "desc"]]))
add("notif_sort_malformed_abc", raws("abc"))
add("notif_sort_malformed_num", raws('[["id",1]]'))
add("notif_sort_malformed_short", raws('[["id"]]'))
add("notif_sort_malformed_long", raws('[["id","asc","x"]]'))
add("notif_sort_malformed_null", raws("null"))
add("notif_sort_malformed_obj_num", raws('{"id":1}'))
add("notif_sort_empty_param", "/api/v3/notifications?sortBy=")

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
manifest = {"base_url": BASE, "tag": "notifications_filters_orders", "cases": []}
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
