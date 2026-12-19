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

W = "/api/v3/work_packages"
W1 = "/api/v3/workspaces/1/work_packages"
C = "/api/v3/work_packages/5/available_relation_candidates"
CASES = []
def add(name, path, headers=ADMIN):
    CASES.append((name, path, headers))

# Top-level collection selection
add("wps_star_p2", W + "?pageSize=2&select=" + q("*"))
add("wps_star_p2_offset2", W + "?pageSize=2&offset=2&select=" + q("*"))
add("wps_star_full", W + "?pageSize=100&select=" + q("*"))
add("wps_star_filters_empty", W + "?pageSize=2&filters=" + q("[]") + "&select=" + q("*"))
add("wps_star_sort_desc", W + "?pageSize=2&select=" + q("*") + "&sortBy=" + q('[["id","desc"]]'))
add("wps_star_sums", W + "?pageSize=2&showSums=true&select=" + q("*"))
add("wps_star_group_status", W + "?pageSize=2&groupBy=status&select=" + q("*"))
add("wps_star_columns", W + "?pageSize=2&columns%5B%5D=subject&columns%5B%5D=status&select=" + q("*"))
add("wps_star_valid_subset", W + "?pageSize=2&valid_subset=true&select=" + q("*"))
add("wps_star_array_syntax", W + "?pageSize=2&select=" + q('["*"]'))
add("wps_star_quotes", W + "?pageSize=2&select=" + q("'*'"))
add("wps_star_dup", W + "?pageSize=2&select=" + q("* , *"))
add("wps_total_only", W + "?pageSize=2&select=total")
add("wps_count_total", W + "?pageSize=2&select=count,total")
add("wps_type_count", W + "?pageSize=2&select=_type,count")
add("wps_offset_page", W + "?pageSize=2&select=offset,pageSize")
add("wps_all_props_order", W + "?pageSize=2&select=offset,pageSize,total,count,_type")
add("wps_self_only", W + "?pageSize=2&select=self")
add("wps_links_names", W + "?pageSize=2&select=total,jumpTo,changeSize,nextByOffset")
add("wps_prev_only_p1", W + "?pageSize=2&select=previousByOffset")
add("wps_next_only_full", W + "?pageSize=100&select=nextByOffset")
add("wps_prev_only_p2", W + "?pageSize=2&offset=2&select=previousByOffset")
add("wps_self_prev_p2", W + "?pageSize=2&offset=2&select=self,previousByOffset")
add("wps_prev_next_p1", W + "?pageSize=2&select=previousByOffset,nextByOffset")
add("wps_order_total_self_count", W + "?pageSize=2&select=total,self,count")
add("wps_order_self_total_count", W + "?pageSize=2&select=self,total,count")
add("wps_dup_scalar_select", W + "?pageSize=2&select=total&select=self")

# Nested elements selection
add("wps_elements_id", W + "?pageSize=2&select=" + q("elements/id"))
add("wps_elements_id_out_of_range", W + "?pageSize=2&offset=100&select=" + q("elements/id"))
add("wps_elements_star_p2", W + "?pageSize=2&select=" + q("elements/*"))
add("wps_elements_star_full", W + "?pageSize=100&select=" + q("elements/*"))
add("wps_star_elements_p2", W + "?pageSize=2&select=" + q("*,elements/*"))
add("wps_star_elements_full", W + "?pageSize=100&select=" + q("*,elements/*"))
add("wps_star_elements_id", W + "?pageSize=2&select=" + q("*,elements/*,elements/id"))
add("wps_elements_links", W + "?pageSize=2&select=" + q("elements/self,elements/project,elements/status,elements/type,elements/author,elements/assignee,elements/responsible"))
add("wps_elements_props", W + "?pageSize=2&select=" + q("elements/subject,elements/startDate,elements/dueDate,elements/date,elements/displayId,elements/_type,elements/id"))
add("wps_elements_unassigned", W + "?pageSize=2&filters=" + enc_json([{"id":{"operator":"=","values":["38"]}}]) + "&select=" + q("elements/assignee,elements/responsible,elements/self,elements/startDate,elements/dueDate,elements/date"))
add("wps_elements_milestone_dates", W + "?pageSize=2&filters=" + enc_json([{"id":{"operator":"=","values":["10"]}}]) + "&select=" + q("elements/startDate,elements/dueDate,elements/date,elements/self,elements/subject"))
add("wps_elements_task_dates", W + "?pageSize=2&filters=" + enc_json([{"id":{"operator":"=","values":["5"]}}]) + "&select=" + q("elements/startDate,elements/dueDate,elements/date,elements/self,elements/subject"))
add("wps_elements_space", W + "?pageSize=2&select=" + q("elements/id, elements/displayId"))
add("wps_elements_order_rev", W + "?pageSize=2&select=" + q("*,elements/_type,elements/id"))
add("wps_elements_root_order", W + "?pageSize=2&select=" + q("elements/id,elements/displayId,*"))
add("wps_elements_nested_extra", W + "?pageSize=2&select=" + q("elements/id/foo"))
add("wps_nested_nonroot_total_foo", W + "?pageSize=2&select=" + q("total/foo"))
add("wps_root_nested_total_self", W + "?pageSize=2&select=" + q("total,self"))

# Project workspace and relation candidates share the projection path
add("wps_w1_star", W1 + "?pageSize=2&select=" + q("*"))
add("wps_w1_total_self", W1 + "?pageSize=2&select=total,self")
add("wps_w1_elements_id", W1 + "?pageSize=2&select=" + q("elements/id"))
add("wps_w1_elements_full", W1 + "?pageSize=5&select=" + q("*,elements/*"))
add("wps_cand_star", C + "?pageSize=2&select=" + q("*"))
add("wps_cand_total_self", C + "?pageSize=2&select=total,self")
add("wps_cand_elements_id", C + "?pageSize=2&select=" + q("elements/id"))
add("wps_cand_bogus", C + "?pageSize=2&select=bogus")

# Invalid signals, malformed forms, and query parser edge cases
add("wps_invalid_links", W + "?pageSize=2&select=" + q("_links"))
add("wps_invalid_bogus", W + "?pageSize=2&select=bogus")
add("wps_invalid_mixed", W + "?pageSize=2&select=total,bogus")
add("wps_invalid_elements_parent", W + "?pageSize=2&select=elements")
add("wps_invalid_elements_dot", W + "?pageSize=2&select=" + q("elements.*"))
add("wps_invalid_upper", W + "?pageSize=2&select=Total")
add("wps_invalid_element_fields_root", W + "?pageSize=2&select=" + q("elements/id,displayId,subject,startDate,dueDate,date"))
add("wps_invalid_element_links_root", W + "?pageSize=2&select=" + q("elements/id,project,status,type,author,assignee,responsible"))
add("wps_invalid_elements_bogus", W + "?pageSize=2&select=" + q("elements/bogus"))
add("wps_invalid_both_orders", W + "?pageSize=2&select=" + q("elements/bogus,bogus"))
add("wps_invalid_with_valid_subset", W + "?pageSize=2&valid_subset=true&select=bogus")
add("wps_invalid_filter_and_select", W + "?pageSize=2&filters=" + q("notjson") + "&select=bogus")
add("wps_array_select_star", W + "?pageSize=2&select%5B%5D=*")
add("wps_array_select_bogus", W + "?pageSize=2&select%5B%5D=bogus")
add("wps_hash_select_foo", W + "?pageSize=2&select%5Bfoo%5D=*")
add("wps_hash_select_zero", W + "?pageSize=2&select%5B0%5D=*")
add("wps_empty_select", W + "?pageSize=2&select=")
add("wps_comma_select", W + "?pageSize=2&select=,")
add("wps_space_select", W + "?pageSize=2&select=%20")
add("wps_bare_select", W + "?pageSize=2&select")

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
manifest = {"base_url": BASE, "tag": "wp_collection_select_projection", "cases": []}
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
