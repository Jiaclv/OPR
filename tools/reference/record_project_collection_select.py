import hashlib, json, os, sys, urllib.parse, urllib.request, urllib.error
from concurrent.futures import ThreadPoolExecutor

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options"]
ADMIN = {"Authorization": "Bearer " + TOKENS["ref_auth_admin"]}

def q(raw):
    return urllib.parse.quote(raw, safe="")

def enc_json(value):
    return q(json.dumps(value, separators=(",", ":")))

P = "/api/v3/projects"
W = "/api/v3/workspaces"
PF = "/api/v3/portfolios"
PR = "/api/v3/programs"
AP = "/api/v3/projects/available_parent_projects"
WPA = "/api/v3/work_packages/available_projects"
WPE = "/api/v3/work_packages/5/available_projects"
TE = "/api/v3/time_entries/available_projects"
CASES = []
def add(name, path, headers=ADMIN):
    CASES.append((name, path, headers))

add("pc_proj_star", P + "?select=" + q("*"))
add("pc_proj_star_p2", P + "?pageSize=2&select=" + q("*"))
add("pc_proj_star_p1_offset2", P + "?pageSize=1&offset=2&select=" + q("*"))
add("pc_proj_star_filter_active", P + "?filters=" + enc_json([{"active":{"operator":"=","values":["t"]}}]) + "&select=" + q("*"))
add("pc_proj_star_sort_name", P + "?sortBy=" + enc_json([["name", "desc"]]) + "&select=" + q("*"))
add("pc_workspaces_star", W + "?select=" + q("*"))
add("pc_workspaces_star_elements", W + "?select=" + q("*,elements/id"))
add("pc_portfolios_star", PF + "?select=" + q("*"))
add("pc_portfolios_elements_id", PF + "?select=" + q("elements/id"))
add("pc_programs_star", PR + "?select=" + q("*"))
add("pc_programs_elements_id", PR + "?select=" + q("elements/id"))
add("pc_avail_parent_star", AP + "?select=" + q("*"))
add("pc_avail_parent_elements_fields", AP + "?select=" + q("elements/id,elements/name,elements/_type"))
add("pc_wp_avail_star", WPA + "?select=" + q("*"))
add("pc_wp_avail_elements_links", WPA + "?select=" + q("elements/self,elements/ancestors"))
add("pc_wp5_avail_star", WPE + "?select=" + q("*"))
add("pc_wp5_avail_total_self", WPE + "?select=total,self")
add("pc_te_avail_select_ignored", TE + "?select=" + q("*"))

add("pc_total_only", P + "?select=total")
add("pc_count_total", P + "?select=count,total")
add("pc_type_count", P + "?select=_type,count")
add("pc_offset_page", P + "?select=offset,pageSize")
add("pc_self_only", P + "?select=self")
add("pc_links_names", P + "?select=total,jumpTo,changeSize,nextByOffset")
add("pc_prev_only_p1", P + "?select=previousByOffset")
add("pc_next_only_full", P + "?pageSize=100&select=nextByOffset")
add("pc_prev_next_p1", P + "?select=previousByOffset,nextByOffset")
add("pc_self_prev_offset2", P + "?pageSize=2&offset=2&select=self,previousByOffset")
add("pc_order_total_self_count", P + "?select=total,self,count")
add("pc_order_self_total_count", P + "?select=self,total,count")

add("pc_elems_star", P + "?select=" + q("elements/*"))
add("pc_elems_id", P + "?select=" + q("elements/id"))
add("pc_star_elems", P + "?select=" + q("*,elements/*"))
add("pc_elems_fields", P + "?select=" + q("elements/id,elements/name,elements/identifier,elements/active,elements/public,elements/_type"))
add("pc_elems_links", P + "?select=" + q("elements/self,elements/ancestors"))
add("pc_elems_id_oob", P + "?offset=100&select=" + q("elements/id"))
add("pc_elems_order_rev", P + "?select=" + q("*,elements/_type,elements/id"))
add("pc_elems_root_order", P + "?select=" + q("elements/id,elements/name,*"))
add("pc_elems_nested_extra", P + "?select=" + q("elements/id/foo"))
add("pc_nested_total_foo", P + "?select=" + q("total/foo"))
add("pc_root_nested_total_self", P + "?select=" + q("total,self"))

add("pc_invalid_links", P + "?select=_links")
add("pc_invalid_bogus", P + "?select=bogus")
add("pc_invalid_mixed", P + "?select=total,bogus")
add("pc_invalid_elements_parent", P + "?select=elements")
add("pc_invalid_elements_dot", P + "?select=" + q("elements.*"))
add("pc_invalid_upper", P + "?select=Total")
add("pc_invalid_element_fields_root", P + "?select=" + q("elements/id,name,identifier,active,public"))
add("pc_invalid_elements_bogus", P + "?select=" + q("elements/bogus"))
add("pc_invalid_both_orders", P + "?select=" + q("elements/bogus,bogus"))
add("pc_invalid_filter_and_select", P + "?filters=" + q("notjson") + "&select=bogus")
add("pc_array_select_star", P + "?select%5B%5D=*")
add("pc_hash_select_foo", P + "?select%5Bfoo%5D=*")
add("pc_empty_select", P + "?select=")
add("pc_comma_select", P + "?select=,")
add("pc_space_select", P + "?select=%20")
add("pc_bare_select", P + "?select")
add("pc_dup_scalar_select", P + "?select=total&select=self")
add("pc_star_array_syntax", P + "?select=" + q('["*"]'))
add("pc_star_quotes", P + "?select=" + q("'*'"))
add("pc_star_dup", P + "?select=" + q("* , *"))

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
manifest = {"base_url": BASE, "tag": "project_collection_select", "cases": []}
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
