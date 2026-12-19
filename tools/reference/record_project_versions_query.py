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
    return [{"name": {"operator": op, "values": values}}] if key == "name" else [{key: {"operator": op, "values": values}}]

W2 = "/api/v3/workspaces/2/versions"
W3 = "/api/v3/workspaces/3/versions"
CASES = []
def add(name, path, headers=ADMIN):
    CASES.append((name, path, headers))

add("pvq_admin_base_w2", W2)
add("pvq_admin_projects_filter", "/api/v3/projects/2/versions?filters=" + enc(f("name", "~", ["1"])))
add("pvq_admin_identifier_filter", "/api/v3/workspaces/your-scrum-project/versions?filters=" + enc(f("name", "~", ["1"])))
add("pvq_member_w3_filter", W3 + "?filters=" + enc(f("status", "=", ["open"])), MEMBER)
add("pvq_anonymous_filter", W2 + "?filters=" + enc(f("name", "~", ["1"])), None)

add("pvq_f_name_contains_1", W2 + "?filters=" + enc(f("name", "~", ["1"])))
add("pvq_f_name_eq_1_0", W2 + "?filters=" + enc(f("name", "=", ["1.0"])))
add("pvq_f_name_eq_multi", W2 + "?filters=" + enc(f("name", "=", ["1.0", "2.0"])))
add("pvq_f_name_not_eq", W2 + "?filters=" + enc(f("name", "!", ["1.0"])))
add("pvq_f_name_not_contains", W2 + "?filters=" + enc(f("name", "!~", ["1"])))
add("pvq_f_name_percent", W2 + "?filters=" + enc(f("name", "~", ["%"])))
add("pvq_f_name_underscore", W2 + "?filters=" + enc(f("name", "~", ["_"])))
add("pvq_f_name_blank_space", W2 + "?filters=" + enc(f("name", "~", [" "])))
add("pvq_f_name_empty", W2 + "?filters=" + enc(f("name", "~", [])))
add("pvq_f_name_starstar", W2 + "?filters=" + enc(f("name", "**", ["1"])))
add("pvq_f_name_blank_mixed", W2 + "?filters=" + enc(f("name", "~", ["1", ""])))
add("pvq_f_name_multi_contains", W2 + "?filters=" + enc(f("name", "~", ["1", "2"])))
add("pvq_f_name_dup_eq", W2 + "?filters=" + enc(f("name", "=", ["1.0", "1.0"])))
add("pvq_f_status_open", W2 + "?filters=" + enc(f("status", "=", ["open"])))
add("pvq_f_status_not_open", W2 + "?filters=" + enc(f("status", "!", ["open"])))
add("pvq_f_status_multi", W2 + "?filters=" + enc(f("status", "=", ["open", "locked"])))
add("pvq_f_status_minus1_eq", W2 + "?filters=" + enc(f("status", "=", ["-1"])))
add("pvq_f_status_minus1_not", W2 + "?filters=" + enc(f("status", "!", ["-1"])))
add("pvq_f_status_invalid", W2 + "?filters=" + enc(f("status", "=", ["bogus"])))
add("pvq_f_status_blank_mixed", W2 + "?filters=" + enc(f("status", "=", ["open", ""])))
add("pvq_f_status_all_bad", W2 + "?filters=" + enc(f("status", "=", ["bogus", "nope"])))
add("pvq_f_status_badop_valid", W2 + "?filters=" + enc(f("status", "~", ["open"])))
add("pvq_f_status_badop_bogus", W2 + "?filters=" + enc(f("status", "~", ["bogus"])))
add("pvq_f_sharing_none", W2 + "?filters=" + enc(f("sharing", "=", ["none"])))
add("pvq_f_sharing_not_none", W2 + "?filters=" + enc(f("sharing", "!", ["none"])))
add("pvq_f_sharing_multi", W2 + "?filters=" + enc(f("sharing", "=", ["none", "system"])))
add("pvq_f_sharing_minus1", W2 + "?filters=" + enc(f("sharing", "=", ["-1"])))
add("pvq_f_sharing_invalid", W2 + "?filters=" + enc(f("sharing", "=", ["bogus"])))
add("pvq_f_sharing_badop_none", W2 + "?filters=" + enc(f("sharing", "~", ["none"])))
add("pvq_f_combo_name_status", W2 + "?filters=" + enc([{"name": {"operator": "~", "values": ["1"]}}, {"status": {"operator": "=", "values": ["open"]}}]))
add("pvq_f_combo_sharing_status", W2 + "?filters=" + enc([{"sharing": {"operator": "=", "values": ["none"]}}, {"status": {"operator": "=", "values": ["open"]}}]))
add("pvq_f_dup_same_key", W2 + "?filters=" + enc([{"name": {"operator": "=", "values": ["1.0"]}}, {"name": {"operator": "=", "values": ["2.0"]}}]))
add("pvq_f_two_keys_obj", W2 + "?filters=" + enc([{"name": {"operator": "~", "values": ["1"]}, "status": {"operator": "=", "values": ["open"]}}]))
add("pvq_f_unknown", W2 + "?filters=" + enc(f("bogus", "=", ["x"])))
add("pvq_f_op_missing", W2 + "?filters=" + urllib.parse.quote(json.dumps([{"name": {"values": ["1"]}}], separators=(",", ":")), safe=""))
add("pvq_f_values_missing", W2 + "?filters=" + urllib.parse.quote(json.dumps([{"name": {"operator": "~"}}], separators=(",", ":")), safe=""))
add("pvq_f_values_null", W2 + "?filters=" + urllib.parse.quote(json.dumps([{"name": {"operator": "~", "values": None}}], separators=(",", ":")), safe=""))
add("pvq_f_values_string", W2 + "?filters=" + urllib.parse.quote(json.dumps([{"name": {"operator": "~", "values": "1"}}], separators=(",", ":")), safe=""))
add("pvq_f_values_number", W2 + "?filters=" + urllib.parse.quote(json.dumps([{"name": {"operator": "=", "values": 1}}], separators=(",", ":")), safe=""))
add("pvq_f_empty_array", W2 + "?filters=" + enc([]))
add("pvq_f_malformed", W2 + "?filters=notjson")
add("pvq_f_empty_string", W2 + "?filters=")
add("pvq_f_bad_object", W2 + "?filters=" + enc({}))

add("pvq_s_id_asc", W2 + "?sortBy=" + enc({"id": "asc"}))
add("pvq_s_name_desc", W2 + "?sortBy=" + enc({"name": "desc"}))
add("pvq_s_pairs_name_id", W2 + "?sortBy=" + enc([["name", "asc"], ["id", "desc"]]))
add("pvq_s_upper_name_dir", W2 + "?sortBy=" + enc({"Name": "ASC"}))
add("pvq_s_name_up", W2 + "?sortBy=" + enc({"name": "up"}))
add("pvq_s_id_up", W2 + "?sortBy=" + enc({"id": "up"}))
add("pvq_s_unknown_foo", W2 + "?sortBy=" + enc({"foo": "asc"}))
add("pvq_s_name_foo", W2 + "?sortBy=" + enc({"name": "asc", "foo": "desc"}))
add("pvq_s_foo_name_up", W2 + "?sortBy=" + enc({"foo": "asc", "name": "up"}))
add("pvq_s_malformed", W2 + "?sortBy=abc")
add("pvq_s_empty_obj", W2 + "?sortBy=" + enc({}))
add("pvq_s_empty_arr", W2 + "?sortBy=" + enc([]))
add("pvq_s_num_dir", W2 + "?sortBy=" + enc({"name": 1}))
add("pvq_s_bad_pair", W2 + "?sortBy=" + enc([["name", "asc", "x"]]))
add("pvq_s_with_filter", W2 + "?filters=" + enc(f("name", "~", ["1"])) + "&sortBy=" + enc({"name": "desc"}))

add("pvq_g_name", W2 + "?groupBy=name")
add("pvq_g_created_camel", W2 + "?groupBy=createdAt")
add("pvq_g_empty", W2 + "?groupBy=")
add("pvq_g_bogus_with_filter", W2 + "?filters=" + enc(f("status", "=", ["open"])) + "&groupBy=bogus")

add("pvq_multi_filter_err", W2 + "?filters=" + enc([{"name": {"operator": "o", "values": ["1"]}}, {"status": {"operator": "=", "values": ["bogus"]}}]))
add("pvq_multi_filter_sort", W2 + "?filters=" + enc(f("name", "o", ["1"])) + "&sortBy=" + enc({"foo": "asc"}))
add("pvq_multi_sort_keys", W2 + "?sortBy=" + enc({"foo": "asc", "name": "up"}))
add("pvq_multi_sort_group", W2 + "?sortBy=" + enc({"foo": "asc"}) + "&groupBy=name")
add("pvq_multi_all", W2 + "?filters=" + enc(f("name", "o", ["1"])) + "&sortBy=" + enc({"foo": "asc"}) + "&groupBy=name")
add("pvq_multi_filter_sort_badjson", W2 + "?filters=" + enc(f("name", "o", ["1"])) + "&sortBy=abc")
add("pvq_multi_badjson_filter_badsort", W2 + "?filters=abc&sortBy=" + enc({"foo": "asc"}))

add("pvq_self_order", W2 + "?sortBy=" + enc({"name": "asc"}) + "&foo=bar&filters=" + enc(f("name", "~", ["1"])) + "&pageSize=1&offset=3&id=99")
add("pvq_self_id_only", W2 + "?id=99")
add("pvq_self_empty_extra", W2 + "?foo=")
add("pvq_self_unknown_value", W2 + "?foo=a%20b&bar=c%2Fd")
add("pvq_self_comma_space", W2 + "?filters=" + urllib.parse.quote(json.dumps([{"name": {"operator": "~", "values": ["1 2"]}}], separators=(",", ":")), safe=""))
add("pvq_self_plus_input", W2 + "?foo=a+b&bar=c%2Fd")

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
manifest = {"base_url": BASE, "tag": "project_versions_query", "cases": []}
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
