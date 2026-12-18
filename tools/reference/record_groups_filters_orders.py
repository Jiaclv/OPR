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
    return "/api/v3/groups?" + "&".join(parts)

CASES = []
def add(name, p, headers=ADMIN):
    CASES.append((name, p, headers))

add("groups_default_admin", "/api/v3/groups?pageSize=20", ADMIN)
add("groups_default_member_forbidden", "/api/v3/groups?pageSize=20", MEMBER)
add("groups_default_anonymous", "/api/v3/groups?pageSize=20", None)
add("groups_empty_filters", path([]), ADMIN)
add("groups_empty_filters_param", "/api/v3/groups?filters=", ADMIN)
add("groups_member_invalid_filter", path([{"bogus": {"operator": "=", "values": ["x"]}}]), MEMBER)

for name, key in [
    ("groups_f_bogus", "bogus"),
    ("groups_f_bogus_key", "bogus_key"),
    ("groups_f_bogusKey", "bogusKey"),
    ("groups_f_customField1", "customField1"),
    ("groups_f_cf_1", "cf_1"),
    ("groups_f_id", "id"),
    ("groups_f_created_at", "created_at"),
    ("groups_f_created_on", "created_on"),
    ("groups_f_updated_at", "updated_at"),
    ("groups_f_updated_on", "updated_on"),
    ("groups_f_name", "name"),
    ("groups_f_projectId", "projectId"),
    ("groups_f_group_id", "group_id"),
    ("groups_f_trailing", "trailing_"),
    ("groups_f_number", "1"),
]:
    add(name, path([{key: {"operator": "=", "values": ["x"]}}]))

for name, text in [
    ("groups_raw_abc", "abc"),
    ("groups_raw_object", "{}"),
    ("groups_raw_empty_item", "[{}]"),
    ("groups_raw_null_item", "[null]"),
    ("groups_raw_not_array", '{"bogus":{"operator":"=","values":["x"]}}'),
    ("groups_raw_missing_op", '[{"bogus":{"values":["x"]}}]'),
    ("groups_raw_missing_values", '[{"bogus":{"operator":"="}}]'),
    ("groups_raw_null_op", '[{"bogus":{"operator":null,"values":["x"]}}]'),
    ("groups_raw_op_number", '[{"bogus":{"operator":1,"values":["x"]}}]'),
    ("groups_raw_two_keys", '[{"bogus":{"operator":"=","values":["x"]},"status":{"operator":"=","values":["y"]}}]'),
]:
    add(name, path(raw_filters=text))

add("groups_f_two_invalid", path([{"bogus": {"operator": "=", "values": ["x"]}}, {"nope": {"operator": "=", "values": ["y"]}}]))
add("groups_f_dup_unknown", path([{"bogus": {"operator": "=", "values": ["x"]}}, {"bogus": {"operator": "!", "values": ["y"]}}]))
add("groups_f_bad_sort", path([{"bogus": {"operator": "=", "values": ["x"]}}], [["id", "asc"]]))
add("groups_f_two_bad_sort", path([{"bogus": {"operator": "=", "values": ["x"]}}], [["bad1", "asc"], ["bad2", "desc"]]))

for name, sort in [
    ("groups_sort_id_asc", [["id", "asc"]]),
    ("groups_sort_id_desc", [["id", "desc"]]),
    ("groups_sort_created_at", [["created_at", "asc"]]),
    ("groups_sort_createdAt", [["createdAt", "desc"]]),
    ("groups_sort_updated_at", [["updated_at", "desc"]]),
    ("groups_sort_updatedAt", [["updatedAt", "asc"]]),
    ("groups_sort_upper_alias_ID", [["ID", "desc"]]),
    ("groups_sort_empty", []),
    ("groups_sort_upper_dir", [["id", "ASC"]]),
    ("groups_sort_multi", [["created_at", "asc"], ["id", "desc"], ["updated_at", "asc"]]),
    ("groups_sort_dup", [["id", "asc"], ["id", "desc"]]),
    ("groups_sort_dup_bad_good", [["id", "up"], ["id", "asc"]]),
    ("groups_sort_baddir_id", [["id", "up"]]),
    ("groups_sort_baddir_created", [["created_at", "up"]]),
    ("groups_sort_baddir_updated", [["updated_at", "up"]]),
    ("groups_sort_baddir_createdAt", [["createdAt", "up"]]),
    ("groups_sort_unknown_name", [["name", "asc"]]),
    ("groups_sort_unknown_bogus", [["bogus", "asc"]]),
    ("groups_sort_unknown_cf1", [["cf_1", "asc"]]),
    ("groups_sort_unknown_customField1", [["customField1", "asc"]]),
    ("groups_sort_unknown_projectId", [["projectId", "asc"]]),
    ("groups_sort_unknown_group_id", [["group_id", "asc"]]),
    ("groups_sort_unknown_created_on", [["created_on", "asc"]]),
    ("groups_sort_unknown_createdOn", [["createdOn", "asc"]]),
    ("groups_sort_unknown_updated_on", [["updated_on", "asc"]]),
    ("groups_sort_unknown_updatedOn", [["updatedOn", "asc"]]),
    ("groups_sort_unknown_first_name", [["firstName", "asc"]]),
    ("groups_sort_unknown_trailing", [["trailing_", "asc"]]),
    ("groups_sort_unknown_x_y_z", [["x_y_z", "asc"]]),
    ("groups_sort_unknown_A_B", [["A_B", "asc"]]),
    ("groups_sort_unknown_baddir", [["bogus", "up"]]),
    ("groups_sort_two_bad", [["bad1", "asc"], ["bad2", "desc"]]),
    ("groups_sort_bad_then_good", [["bogus", "asc"], ["id", "asc"]]),
    ("groups_sort_good_then_bad", [["id", "asc"], ["bogus", "asc"]]),
]:
    add(name, path(None, sort))

add("groups_sort_with_empty_filter", path([], [["id", "asc"]]))
for name, text in [
    ("groups_sort_obj", '{"id":"asc"}'),
    ("groups_sort_obj_empty", "{}"),
    ("groups_sort_obj_bad", '{"id":"up"}'),
    ("groups_sort_malformed_abc", "abc"),
    ("groups_sort_malformed_num", '[["id",1]]'),
    ("groups_sort_malformed_short", '[["id"]]'),
    ("groups_sort_malformed_long", '[["id","asc","x"]]'),
    ("groups_sort_malformed_null", "null"),
    ("groups_sort_malformed_obj_num", '{"id":1}'),
]:
    add(name, path(raw_sort=text))
add("groups_sort_empty_param", "/api/v3/groups?sortBy=", ADMIN)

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
manifest = {"base_url": BASE, "tag": "groups_filters_orders", "cases": []}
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
