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
    return "/api/v3/labels?" + "&".join(parts)

CASES = []
def add(name, p, headers=ADMIN):
    CASES.append((name, p, headers))

# defaults / auth
add("labels_default_admin", "/api/v3/labels?pageSize=20", ADMIN)
add("labels_member_filter_e", path(f("name", "~", ["e"])), MEMBER)
add("labels_outsider_filter", path(f("name", "~", ["e"])), OUTSIDER)
add("labels_anonymous_filter", path(f("name", "~", ["e"])), None)
add("labels_empty_filters", path([]), ADMIN)
add("labels_empty_filters_param", "/api/v3/labels?filters=", ADMIN)

# name filter operations and actual results
for name, key, op, values in [
    ("labels_name_tilde_e", "name", "~", ["e"]),
    ("labels_name_tilde_case", "name", "~", ["MARK"]),
    ("labels_name_tilde_none", "name", "~", ["zzz"]),
    ("labels_name_everywhere_e", "name", "**", ["e"]),
    ("labels_name_everywhere_none", "name", "**", ["zzz"]),
    ("labels_name_nottilde_e", "name", "!~", ["e"]),
    ("labels_name_nottilde_mark", "name", "!~", ["mark"]),
    ("labels_name_pct", "name", "~", ["%"]),
    ("labels_name_under", "name", "~", ["_"]),
    ("labels_name_backslash", "name", "~", ["\\"]),
    ("labels_name_everywhere_pct", "name", "**", ["%"]),
    ("labels_name_everywhere_under", "name", "**", ["_"]),
    ("labels_name_nottilde_pct", "name", "!~", ["%"]),
    ("labels_name_eq", "name", "=", ["UX"]),
    ("labels_name_not", "name", "!", ["UX"]),
    ("labels_name_star", "name", "*", ["x"]),
    ("labels_name_tilde_blank", "name", "~", [""]),
    ("labels_name_tilde_space", "name", "~", [" "]),
    ("labels_name_tilde_empty", "name", "~", []),
    ("labels_name_everywhere_blank", "name", "**", [""]),
    ("labels_name_everywhere_space", "name", "**", [" "]),
    ("labels_name_nottilde_blank", "name", "!~", [""]),
    ("labels_name_nottilde_space", "name", "!~", [" "]),
    ("labels_name_nottilde_empty", "name", "!~", []),
    ("labels_name_tilde_multi", "name", "~", ["e", "a"]),
    ("labels_name_everywhere_multi", "name", "**", ["e", "a"]),
    ("labels_name_tilde_dup", "name", "~", ["e", "e"]),
    ("labels_name_tilde_blank_present", "name", "~", ["", "e"]),
    ("labels_name_alias_nameId", "nameId", "~", ["e"]),
    ("labels_name_alias_cap_Name", "Name", "~", ["e"]),
    ("labels_name_alias_snake", "name_id", "~", ["e"]),
    ("labels_name_alias_extra_id", "name_id_id", "~", ["e"]),
]:
    add(name, path(f(key, op, values)))

# unknown filters
for name, key in [
    ("labels_unknown_bogus", "bogus"),
    ("labels_unknown_bogus_key", "bogus_key"),
    ("labels_unknown_bogusKey", "bogusKey"),
    ("labels_unknown_customField1", "customField1"),
    ("labels_unknown_cf_1", "cf_1"),
    ("labels_unknown_cf_2", "cf_2"),
    ("labels_unknown_customField12", "customField12"),
    ("labels_unknown_id", "id"),
    ("labels_unknown_created_at", "created_at"),
    ("labels_unknown_updated_at", "updated_at"),
    ("labels_unknown_group", "group"),
    ("labels_unknown_group_id", "group_id"),
    ("labels_unknown_projectId", "projectId"),
    ("labels_unknown_status", "status"),
    ("labels_unknown_readian", "readian"),
    ("labels_unknown_member", "member"),
    ("labels_unknown_x_y_z", "x_y_z"),
    ("labels_unknown_trailing", "trailing_"),
    ("labels_unknown_number_key", "1"),
]:
    add(name, path(f(key, "~", ["x"])))

# malformed / coercion payloads
for name, text in [
    ("labels_raw_abc", "abc"),
    ("labels_raw_object", "{}"),
    ("labels_raw_empty_item", "[{}]"),
    ("labels_raw_null_item", "[null]"),
    ("labels_raw_not_array", '{"name":{"operator":"~","values":["e"]}}'),
    ("labels_raw_missing_op", '[{"name":{"values":["e"]}}]'),
    ("labels_raw_missing_values", '[{"name":{"operator":"~"}}]'),
    ("labels_raw_null_op", '[{"name":{"operator":null,"values":["e"]}}]'),
    ("labels_raw_op_number", '[{"name":{"operator":1,"values":["e"]}}]'),
    ("labels_raw_unknown_op_number", '[{"bogus":{"operator":1,"values":["x"]}}]'),
    ("labels_raw_values_num", '[{"name":{"operator":"~","values":[1]}}]'),
    ("labels_raw_values_str", '[{"name":{"operator":"~","values":"e"}}]'),
    ("labels_raw_values_null", '[{"name":{"operator":"~","values":null}}]'),
    ("labels_raw_values_obj", '[{"name":{"operator":"~","values":{"a":1}}}]'),
    ("labels_raw_values_nested", '[{"name":{"operator":"~","values":[["e"]]}}]'),
    ("labels_raw_everywhere_empty", '[{"name":{"operator":"**","values":[]}}]'),
    ("labels_raw_everywhere_no_values", '[{"name":{"operator":"**"}}]'),
    ("labels_raw_everywhere_null_values", '[{"name":{"operator":"**","values":null}}]'),
    ("labels_raw_everywhere_null_item", '[{"name":{"operator":"**","values":[null]}}]'),
    ("labels_raw_two_keys_name_bogus", '[{"name":{"operator":"~","values":["e"]},"bogus":{"operator":"~","values":["x"]}}]'),
    ("labels_raw_two_keys_bogus_name", '[{"bogus":{"operator":"~","values":["x"]},"name":{"operator":"~","values":["e"]}}]'),
]:
    add(name, path(raw_filters=text))

# combinations, duplicates and pagination
add("labels_combo_dup_name", path([{"name": {"operator": "~", "values": ["e"]}}, {"nameId": {"operator": "**", "values": ["mark"]}}]))
add("labels_combo_dup_invalid_then_valid", path([{"name": {"operator": "=", "values": ["x"]}}, {"name": {"operator": "~", "values": ["e"]}}]))
add("labels_combo_dup_valid_then_invalid", path([{"name": {"operator": "~", "values": ["e"]}}, {"name": {"operator": "=", "values": ["x"]}}]))
add("labels_combo_multi_error", path([{"name": {"operator": "~", "values": [""]}}, {"bogus": {"operator": "~", "values": ["x"]}}]))
add("labels_combo_multi_error_sort", path([{"name": {"operator": "~", "values": [""]}}, {"bogus": {"operator": "~", "values": ["x"]}}], [["bogus", "up"], ["nope", "asc"]]))
add("labels_combo_filter_bad_sort", path(f("name", "~", ["e"]), [["id", "asc"]]))
add("labels_combo_malformed_both", path(raw_filters="abc") + "&sortBy=xyz")
add("labels_combo_badfilter_malformed_sort", "/api/v3/labels?filters=" + enc(f("name", "~", [""])) + "&sortBy=xyz")
add("labels_page_filter_e_size2", path(f("name", "~", ["e"]), extra="pageSize=2"))
add("labels_page_filter_e_page2_size2", path(f("name", "~", ["e"]), extra="offset=2&pageSize=2"))
add("labels_page_filter_e_page3_size2", path(f("name", "~", ["e"]), extra="offset=3&pageSize=2"))
add("labels_page_filter_none", path(f("name", "~", ["zzz"]), extra="pageSize=5"))
add("labels_page_filter_nottilde_size2", path(f("name", "!~", ["mark"]), extra="pageSize=2"))

# sorting (LabelQuery registers no orders; all sort keys error, empty is allowed)
for name, sort in [
    ("labels_sort_id_asc", [["id", "asc"]]),
    ("labels_sort_name_asc", [["name", "asc"]]),
    ("labels_sort_created_at_asc", [["created_at", "asc"]]),
    ("labels_sort_updated_at_desc", [["updated_at", "desc"]]),
    ("labels_sort_baddir_id", [["id", "up"]]),
    ("labels_sort_baddir_name", [["name", "up"]]),
    ("labels_sort_baddir_created", [["created_at", "up"]]),
    ("labels_sort_baddir_updated", [["updated_at", "up"]]),
    ("labels_sort_baddir_bogus", [["bogus", "up"]]),
    ("labels_sort_empty", []),
    ("labels_sort_upper_dir", [["id", "ASC"]]),
    ("labels_sort_dup", [["id", "asc"], ["id", "desc"]]),
    ("labels_sort_dup_bad_then_good", [["id", "up"], ["id", "asc"]]),
    ("labels_sort_two_bad", [["bogus", "asc"], ["nope", "desc"]]),
    ("labels_sort_multi", [["id", "asc"], ["name", "asc"]]),
]:
    add(name, path(None, sort))
add("labels_sort_with_filter_empty", path(f("name", "~", ["e"]), []))
add("labels_sort_obj", path(raw_sort='{"id":"asc"}'))
add("labels_sort_obj_empty", path(raw_sort="{}"))
add("labels_sort_obj_bad", path(raw_sort='{"id":"up"}'))
add("labels_sort_malformed_abc", path(raw_sort="abc"))
add("labels_sort_malformed_num", path(raw_sort='[["id",1]]'))
add("labels_sort_malformed_short", path(raw_sort='[["id"]]'))
add("labels_sort_malformed_long", path(raw_sort='[["id","asc","x"]]'))
add("labels_sort_malformed_null", path(raw_sort="null"))
add("labels_sort_malformed_obj_num", path(raw_sort='{"id":1}'))
add("labels_sort_empty_param", "/api/v3/labels?sortBy=", ADMIN)

for name, key in [
    ("labels_sort_unknown_name", "name"),
    ("labels_sort_unknown_created_on", "createdOn"),
    ("labels_sort_unknown_updatedOn", "updatedOn"),
    ("labels_sort_unknown_projectId", "projectId"),
    ("labels_sort_unknown_group_id", "group_id"),
    ("labels_sort_unknown_cf1", "cf_1"),
    ("labels_sort_unknown_customField1", "customField1"),
    ("labels_sort_unknown_cf2", "cf_2"),
    ("labels_sort_unknown_customField12", "customField12"),
    ("labels_sort_unknown_bogusKey", "bogusKey"),
    ("labels_sort_unknown_URLValue", "URLValue"),
    ("labels_sort_unknown_leading", "_leading"),
    ("labels_sort_unknown_trailing", "trailing_"),
    ("labels_sort_unknown_x_y_z", "x_y_z"),
    ("labels_sort_unknown_A_B", "A_B"),
]:
    add(name, path(None, [[key, "asc"]]))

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
manifest = {"base_url": BASE, "tag": "labels_filters_orders", "cases": []}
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
