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
    return "/api/v3/meetings?" + "&".join(parts)

CASES = []
def add(name, p, headers=ADMIN):
    CASES.append((name, p, headers))

add("meet_default_admin", "/api/v3/meetings?pageSize=20", ADMIN)
add("meet_default_member", "/api/v3/meetings?pageSize=20", MEMBER)
add("meet_default_anonymous", "/api/v3/meetings?pageSize=20", None)
add("meet_empty_filters", path([]), ADMIN)
add("meet_empty_filters_param", "/api/v3/meetings?filters=", ADMIN)

# project filter
for name, key, op, values in [
    ("meet_proj_eq1", "project", "=", ["1"]),
    ("meet_proj_eq3", "project", "=", ["3"]),
    ("meet_proj_eq4", "project", "=", ["4"]),
    ("meet_proj_alias_projectId", "projectId", "=", ["1"]),
    ("meet_proj_alias_snake", "project_id", "=", ["1"]),
    ("meet_proj_alias_cap", "Project", "=", ["1"]),
    ("meet_proj_alias_extra_id", "projectIdId", "=", ["1"]),
    ("meet_proj_not1", "project", "!", ["1"]),
    ("meet_proj_star", "project", "*", [""]),
    ("meet_proj_none", "project", "!*", [""]),
    ("meet_proj_minus1", "project", "=", ["-1"]),
    ("meet_proj_multi", "project", "=", ["1", "3"]),
    ("meet_proj_dup", "project", "=", ["1", "1"]),
    ("meet_proj_ws", "project", "=", [" 1 "]),
    ("meet_proj_plus", "project", "=", ["+1"]),
    ("meet_proj_under", "project", "=", ["1_0"]),
    ("meet_proj_star_value", "project", "*", ["abc"]),
    ("meet_proj_none_blank", "project", "!*", [""]),
    ("meet_proj_abc", "project", "=", ["abc"]),
    ("meet_proj_blank", "project", "=", [""]),
    ("meet_proj_empty", "project", "=", []),
    ("meet_proj_float", "project", "=", ["1.0"]),
    ("meet_proj_badop", "project", "~", ["1"]),
    ("meet_proj_badop_blank", "project", "~", [""]),
]:
    add(name, path(f(key, op, values)))

# unknown/malformed filters
for name, key in [
    ("meet_f_bogus", "bogus"),
    ("meet_f_bogus_key", "bogus_key"),
    ("meet_f_bogusKey", "bogusKey"),
    ("meet_f_customField1", "customField1"),
    ("meet_f_cf_1", "cf_1"),
    ("meet_f_id", "id"),
    ("meet_f_createdOn", "createdOn"),
    ("meet_f_trailing", "trailing_"),
]:
    add(name, path(f(key, "=", ["x"])))

for name, text in [
    ("meet_raw_abc", "abc"),
    ("meet_raw_object", "{}"),
    ("meet_raw_empty_item", "[{}]"),
    ("meet_raw_null_item", "[null]"),
    ("meet_raw_not_array", '{"project":{"operator":"=","values":["1"]}}'),
    ("meet_raw_missing_op", '[{"project":{"values":["1"]}}]'),
    ("meet_raw_missing_values", '[{"project":{"operator":"="}}]'),
    ("meet_raw_null_op", '[{"project":{"operator":null,"values":["1"]}}]'),
    ("meet_raw_op_number", '[{"project":{"operator":1,"values":["1"]}}]'),
    ("meet_raw_unknown_op_number", '[{"bogus":{"operator":1,"values":["x"]}}]'),
    ("meet_raw_values_str", '[{"project":{"operator":"=","values":"1"}}]'),
    ("meet_raw_values_num", '[{"project":{"operator":"=","values":[1]}}]'),
    ("meet_raw_two_keys_proj_bogus", '[{"project":{"operator":"=","values":["1"]},"bogus":{"operator":"=","values":["x"]}}]'),
    ("meet_raw_two_keys_bogus_proj", '[{"bogus":{"operator":"=","values":["x"]},"project":{"operator":"=","values":["1"]}}]'),
]:
    add(name, path(raw_filters=text))

add("meet_f_two_invalid", path([{"bogus": {"operator": "=", "values": ["x"]}}, {"nope": {"operator": "=", "values": ["y"]}}]))
add("meet_f_dup_project", path([{"project": {"operator": "=", "values": ["1"]}}, {"projectId": {"operator": "=", "values": ["3"]}}]))
add("meet_f_dup_invalid_valid", path([{"project": {"operator": "~", "values": ["1"]}}, {"project": {"operator": "=", "values": ["1"]}}]))
add("meet_f_bad_sort", path(f("project", "=", ["1"]), [["bogus", "asc"]]))
add("meet_f_invalid_sort_422", path(f("project", "=", ["abc"]), [["bogus", "asc"]]))
add("meet_combo_malformed_both", path(raw_filters="abc") + "&sortBy=xyz")
add("meet_combo_badfilter_malformed_sort", "/api/v3/meetings?filters=" + enc(f("project", "=", ["abc"])) + "&sortBy=xyz")
add("meet_page_project1_offset2_size2", path(f("project", "=", ["1"]), extra="offset=2&pageSize=2"))
add("meet_page_project3_offset2_size2", path(f("project", "=", ["3"]), extra="offset=2&pageSize=2"))

# sorting
for name, sort in [
    ("meet_sort_id_asc", [["id", "asc"]]),
    ("meet_sort_id_desc", [["id", "desc"]]),
    ("meet_sort_start_time_asc", [["start_time", "asc"]]),
    ("meet_sort_start_time_desc", [["start_time", "desc"]]),
    ("meet_sort_startTime_asc", [["startTime", "asc"]]),
    ("meet_sort_upper_alias_ID", [["ID", "desc"]]),
    ("meet_sort_empty", []),
    ("meet_sort_upper_dir", [["id", "ASC"]]),
    ("meet_sort_multi", [["start_time", "asc"], ["id", "desc"]]),
    ("meet_sort_dup", [["id", "asc"], ["id", "desc"]]),
    ("meet_sort_dup_bad_good", [["id", "up"], ["id", "asc"]]),
    ("meet_sort_baddir_id", [["id", "up"]]),
    ("meet_sort_baddir_start", [["start_time", "up"]]),
    ("meet_sort_baddir_startTime", [["startTime", "up"]]),
    ("meet_sort_unknown_name", [["name", "asc"]]),
    ("meet_sort_unknown_bogus", [["bogus", "asc"]]),
    ("meet_sort_unknown_cf1", [["cf_1", "asc"]]),
    ("meet_sort_unknown_customField1", [["customField1", "asc"]]),
    ("meet_sort_unknown_projectId", [["projectId", "asc"]]),
    ("meet_sort_unknown_created_at", [["created_at", "asc"]]),
    ("meet_sort_unknown_createdOn", [["createdOn", "asc"]]),
    ("meet_sort_unknown_updatedAt", [["updatedAt", "asc"]]),
    ("meet_sort_unknown_first_name", [["firstName", "asc"]]),
    ("meet_sort_unknown_trailing", [["trailing_", "asc"]]),
    ("meet_sort_unknown_x_y_z", [["x_y_z", "asc"]]),
    ("meet_sort_unknown_A_B", [["A_B", "asc"]]),
    ("meet_sort_unknown_baddir", [["bogus", "up"]]),
    ("meet_sort_two_bad", [["bogus", "asc"], ["nope", "desc"]]),
    ("meet_sort_bad_then_good", [["bogus", "asc"], ["id", "asc"]]),
    ("meet_sort_good_then_bad", [["id", "asc"], ["bogus", "asc"]]),
    ("meet_sort_start_asc_with_project", [["start_time", "asc"]]),
]:
    filt = enc(f("project", "=", ["1"])) if name == "meet_sort_start_asc_with_project" else None
    add(name, path(filters=filt, sort=sort))

for name, text in [
    ("meet_sort_obj", '{"id":"asc"}'),
    ("meet_sort_obj_empty", "{}"),
    ("meet_sort_obj_bad", '{"id":"up"}'),
    ("meet_sort_malformed_abc", "abc"),
    ("meet_sort_malformed_num", '[["id",1]]'),
    ("meet_sort_malformed_short", '[["id"]]'),
    ("meet_sort_malformed_long", '[["id","asc","x"]]'),
    ("meet_sort_malformed_null", "null"),
    ("meet_sort_malformed_obj_num", '{"id":1}'),
]:
    add(name, path(raw_sort=text))
add("meet_sort_empty_param", "/api/v3/meetings?sortBy=", ADMIN)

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
manifest = {"base_url": BASE, "tag": "meetings_sort_project", "cases": []}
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
