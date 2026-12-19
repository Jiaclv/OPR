import hashlib, json, os, sys, urllib.parse, urllib.request, urllib.error
from concurrent.futures import ThreadPoolExecutor

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options"]
ADMIN = {"Authorization": "Bearer " + TOKENS["ref_auth_admin"]}
MEMBER = {"Authorization": "Bearer " + TOKENS["ref_auth_member"]}

def enc(value):
    return urllib.parse.quote(json.dumps(value, separators=(",", ":")), safe="")

def f(key, op, values):
    return enc([{key: {"operator": op, "values": values}}])

V = "/api/v3/versions"
CASES = []
def add(name, path, headers=ADMIN):
    CASES.append((name, path, headers))

add("vqp_base", V)
add("vqp_group_name", V + "?groupBy=name")
add("vqp_group_bogus", V + "?groupBy=bogus")
add("vqp_group_empty", V + "?groupBy=")
add("vqp_group_created_camel", V + "?groupBy=createdAt")
add("vqp_group_id", V + "?groupBy=id")
add("vqp_group_status", V + "?groupBy=status")
add("vqp_multi_filter_errors", V + "?filters=" + enc([{"name": {"operator": "o", "values": ["1"]}}, {"status": {"operator": "=", "values": ["bogus"]}}]))
add("vqp_multi_filter_sort", V + "?filters=" + f("bogus", "=", ["1"]) + "&sortBy=" + enc({"foo": "asc"}))
add("vqp_multi_sort_keys", V + "?sortBy=" + enc({"foo": "asc", "name": "up"}))
add("vqp_multi_filter_group", V + "?filters=" + f("name", "o", ["1"]) + "&groupBy=name")
add("vqp_multi_sort_group", V + "?sortBy=" + enc({"foo": "asc"}) + "&groupBy=bogus")
add("vqp_multi_all", V + "?filters=" + f("name", "o", ["1"]) + "&sortBy=" + enc({"foo": "asc"}) + "&groupBy=name")
add("vqp_f_values_string", V + "?filters=" + urllib.parse.quote(json.dumps([{"name": {"operator": "~", "values": "1"}}], separators=(",", ":")), safe=""))
add("vqp_f_values_number", V + "?filters=" + urllib.parse.quote(json.dumps([{"name": {"operator": "=", "values": 1}}], separators=(",", ":")), safe=""))
add("vqp_f_values_null", V + "?filters=" + urllib.parse.quote(json.dumps([{"name": {"operator": "~", "values": None}}], separators=(",", ":")), safe=""))
add("vqp_f_values_missing", V + "?filters=" + urllib.parse.quote(json.dumps([{"name": {"operator": "~"}}], separators=(",", ":")), safe=""))
add("vqp_f_op_missing", V + "?filters=" + urllib.parse.quote(json.dumps([{"name": {"values": ["1"]}}], separators=(",", ":")), safe=""))
add("vqp_f_values_array_mixed_types", V + "?filters=" + urllib.parse.quote(json.dumps([{"name": {"operator": "=", "values": ["1.0", 2]}}], separators=(",", ":")), safe=""))
add("vqp_f_dup_same_key", V + "?filters=" + enc([{"name": {"operator": "=", "values": ["1.0"]}}, {"name": {"operator": "=", "values": ["2.0"]}}]))
add("vqp_f_two_keys_obj", V + "?filters=" + enc([{"name": {"operator": "~", "values": ["1"]}, "status": {"operator": "=", "values": ["open"]}}]))
add("vqp_f_empty_array", V + "?filters=" + enc([]))
add("vqp_f_bad_object", V + "?filters=" + enc({}))
add("vqp_f_empty_string", V + "?filters=")
add("vqp_f_malformed", V + "?filters=notjson")
add("vqp_s_object_name_desc", V + "?sortBy=" + enc({"name": "desc"}))
add("vqp_s_pairs_name_id", V + "?sortBy=" + enc([["name", "desc"], ["id", "asc"]]))
add("vqp_s_upper_key_dir", V + "?sortBy=" + enc({"Name": "ASC"}))
add("vqp_s_empty_obj", V + "?sortBy=" + enc({}))
add("vqp_s_empty_arr", V + "?sortBy=" + enc([]))
add("vqp_s_malformed", V + "?sortBy=abc")
add("vqp_s_unknown_foo", V + "?sortBy=" + enc({"foo": "asc"}))
add("vqp_s_valid_then_bad", V + "?sortBy=" + enc([["name", "asc"], ["foo", "asc"]]))
add("vqp_s_bad_dir", V + "?sortBy=" + enc({"name": "up"}))
add("vqp_structural_sort_malformed_with_filter_error", V + "?filters=" + f("name", "o", ["1"]) + "&sortBy=abc")
add("vqp_structural_filter_malformed_with_sort_error", V + "?filters=abc&sortBy=" + enc({"foo": "asc"}))
add("vqp_extra_params_ignored", V + "?foo=bar&pageSize=1&offset=2")
add("vqp_id_only", V + "?id=99")
add("vqp_filter_and_sort", V + "?filters=" + f("name", "~", ["1"]) + "&sortBy=" + enc({"name": "desc"}))
add("vqp_filter_and_group_error", V + "?filters=" + f("status", "=", ["open"]) + "&groupBy=status")
add("vqp_member_filter", V + "?filters=" + f("status", "=", ["open"]), MEMBER)
add("vqp_member_group_error", V + "?groupBy=name", MEMBER)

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
manifest = {"base_url": BASE, "tag": "versions_query_parity", "cases": []}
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
