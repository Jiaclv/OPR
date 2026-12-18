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
    return "/api/v3/project_phase_definitions?" + "&".join(parts)

CASES = []
def add(name, p, headers=ADMIN):
    CASES.append((name, p, headers))

add("pd_default_admin", "/api/v3/project_phase_definitions?pageSize=20", ADMIN)
add("pd_default_member", "/api/v3/project_phase_definitions?pageSize=20", MEMBER)
add("pd_default_outsider", "/api/v3/project_phase_definitions?pageSize=20", OUTSIDER)
add("pd_default_anonymous", "/api/v3/project_phase_definitions?pageSize=20", None)
add("pd_empty_filters", path([]), ADMIN)
add("pd_empty_filters_param", "/api/v3/project_phase_definitions?filters=", ADMIN)
add("pd_member_invalid_filter", path([{"bogus": {"operator": "=", "values": ["x"]}}]), MEMBER)

for name, key in [
    ("pd_f_bogus", "bogus"),
    ("pd_f_bogus_key", "bogus_key"),
    ("pd_f_bogusKey", "bogusKey"),
    ("pd_f_customField1", "customField1"),
    ("pd_f_cf_1", "cf_1"),
    ("pd_f_id", "id"),
    ("pd_f_created_at", "created_at"),
    ("pd_f_created_on", "created_on"),
    ("pd_f_updated_at", "updated_at"),
    ("pd_f_updated_on", "updated_on"),
    ("pd_f_name", "name"),
    ("pd_f_projectId", "projectId"),
    ("pd_f_group_id", "group_id"),
    ("pd_f_trailing", "trailing_"),
    ("pd_f_number", "1"),
]:
    add(name, path([{key: {"operator": "=", "values": ["x"]}}]))

for name, text in [
    ("pd_raw_abc", "abc"),
    ("pd_raw_object", "{}"),
    ("pd_raw_empty_item", "[{}]"),
    ("pd_raw_null_item", "[null]"),
    ("pd_raw_not_array", '{"bogus":{"operator":"=","values":["x"]}}'),
    ("pd_raw_missing_op", '[{"bogus":{"values":["x"]}}]'),
    ("pd_raw_missing_values", '[{"bogus":{"operator":"="}}]'),
    ("pd_raw_null_op", '[{"bogus":{"operator":null,"values":["x"]}}]'),
    ("pd_raw_op_number", '[{"bogus":{"operator":1,"values":["x"]}}]'),
    ("pd_raw_two_keys", '[{"bogus":{"operator":"=","values":["x"]},"status":{"operator":"=","values":["y"]}}]'),
]:
    add(name, path(raw_filters=text))

add("pd_f_two_invalid", path([{"bogus": {"operator": "=", "values": ["x"]}}, {"nope": {"operator": "=", "values": ["y"]}}]))
add("pd_f_dup_unknown", path([{"bogus": {"operator": "=", "values": ["x"]}}, {"bogus": {"operator": "!", "values": ["y"]}}]))
add("pd_f_bad_sort", path([{"bogus": {"operator": "=", "values": ["x"]}}], [["id", "asc"]]))
add("pd_f_two_bad_sort", path([{"bogus": {"operator": "=", "values": ["x"]}}], [["bad1", "asc"], ["bad2", "desc"]]))

for name, sort in [
    ("pd_sort_id_asc", [["id", "asc"]]),
    ("pd_sort_id_desc", [["id", "desc"]]),
    ("pd_sort_name", [["name", "asc"]]),
    ("pd_sort_created_at", [["created_at", "asc"]]),
    ("pd_sort_createdAt", [["createdAt", "desc"]]),
    ("pd_sort_updated_at", [["updated_at", "desc"]]),
    ("pd_sort_updatedAt", [["updatedAt", "asc"]]),
    ("pd_sort_position", [["position", "asc"]]),
    ("pd_sort_upper_alias_ID", [["ID", "desc"]]),
    ("pd_sort_empty", []),
    ("pd_sort_upper_dir", [["id", "ASC"]]),
    ("pd_sort_multi", [["created_at", "asc"], ["name", "desc"]]),
    ("pd_sort_dup", [["id", "asc"], ["id", "desc"]]),
    ("pd_sort_dup_bad_good", [["id", "up"], ["id", "asc"]]),
    ("pd_sort_baddir_id", [["id", "up"]]),
    ("pd_sort_baddir_name", [["name", "up"]]),
    ("pd_sort_baddir_created", [["created_at", "up"]]),
    ("pd_sort_baddir_createdAt", [["createdAt", "up"]]),
    ("pd_sort_unknown_bogus", [["bogus", "asc"]]),
    ("pd_sort_unknown_cf1", [["cf_1", "asc"]]),
    ("pd_sort_unknown_customField1", [["customField1", "asc"]]),
    ("pd_sort_unknown_projectId", [["projectId", "asc"]]),
    ("pd_sort_unknown_group_id", [["group_id", "asc"]]),
    ("pd_sort_unknown_created_on", [["created_on", "asc"]]),
    ("pd_sort_unknown_createdOn", [["createdOn", "asc"]]),
    ("pd_sort_unknown_updated_on", [["updated_on", "asc"]]),
    ("pd_sort_unknown_updatedOn", [["updatedOn", "asc"]]),
    ("pd_sort_unknown_first_name", [["firstName", "asc"]]),
    ("pd_sort_unknown_trailing", [["trailing_", "asc"]]),
    ("pd_sort_unknown_x_y_z", [["x_y_z", "asc"]]),
    ("pd_sort_unknown_A_B", [["A_B", "asc"]]),
    ("pd_sort_unknown_baddir", [["bogus", "up"]]),
    ("pd_sort_two_bad", [["bad1", "asc"], ["bad2", "desc"]]),
    ("pd_sort_bad_then_good", [["bogus", "asc"], ["id", "asc"]]),
    ("pd_sort_good_then_bad", [["id", "asc"], ["bogus", "asc"]]),
]:
    add(name, path(None, sort))

add("pd_sort_with_empty_filter", path([], [["id", "asc"]]))
for name, text in [
    ("pd_sort_obj", '{"id":"asc"}'),
    ("pd_sort_obj_empty", "{}"),
    ("pd_sort_obj_bad", '{"id":"up"}'),
    ("pd_sort_malformed_abc", "abc"),
    ("pd_sort_malformed_num", '[["id",1]]'),
    ("pd_sort_malformed_short", '[["id"]]'),
    ("pd_sort_malformed_long", '[["id","asc","x"]]'),
    ("pd_sort_malformed_null", "null"),
    ("pd_sort_malformed_obj_num", '{"id":1}'),
]:
    add(name, path(raw_sort=text))
add("pd_sort_empty_param", "/api/v3/project_phase_definitions?sortBy=", ADMIN)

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
manifest = {"base_url": BASE, "tag": "phase_definitions_filters_orders", "cases": []}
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
