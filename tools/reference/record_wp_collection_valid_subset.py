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

W = "/api/v3/work_packages"
W1 = "/api/v3/workspaces/1/work_packages"
W3 = "/api/v3/workspaces/3/work_packages"
P1 = "/api/v3/projects/1/work_packages"
IDENT = "/api/v3/workspaces/demo-project/work_packages"
CAND = "/api/v3/work_packages/38/available_relation_candidates"
CASES = []
def add(name, path, headers=ADMIN):
    CASES.append((name, path, headers))

add("wpcv_base_page2", W + "?pageSize=2")
add("wpcv_subject_blank", W + "?filters=" + f("subject", "~", [""]) + "&pageSize=2")
add("wpcv_subject_space", W + "?filters=" + f("subject", "~", [" "]) + "&pageSize=2")
add("wpcv_subject_empty", W + "?filters=" + f("subject", "~", []) + "&pageSize=2")
add("wpcv_description_blank", W + "?filters=" + f("description", "~", [""]) + "&pageSize=2")
add("wpcv_description_empty", W + "?filters=" + f("description", "~", []) + "&pageSize=2")
add("wpcv_subject_valid", W + "?filters=" + f("subject", "~", ["a"]) + "&pageSize=2")
add("wpcv_status_o_x", W + "?filters=" + f("status", "o", ["x"]) + "&pageSize=2")
add("wpcv_highlight_mode_bad", W + "?highlightingMode=bogus&pageSize=2")
add("wpcv_timeline_zoom_bad", W + "?timelineZoomLevel=bogus&pageSize=2")
add("wpcv_timeline_zoom_weeks", W + "?timelineZoomLevel=weeks&pageSize=2")
add("wpcv_group_bad", W + "?groupBy=bogus&pageSize=2")
add("wpcv_sort_bad", W + "?sortBy=" + enc([["bogus", "asc"]]) + "&pageSize=2")
add("wpcv_col_bad", W + "?columns%5B%5D=bad&pageSize=2")
add("wpcv_highlight_bad", W + "?highlightedAttributes%5B%5D=bad&pageSize=2")

add("wpcv_vs_only", W + "?valid_subset=true&pageSize=2")
add("wpcv_vs_false_bad_col", W + "?valid_subset=false&columns%5B%5D=bad&pageSize=2")
add("wpcv_vs_one_bad_col", W + "?valid_subset=1&columns%5B%5D=bad&pageSize=2")
add("wpcv_vs_empty_bad_col", W + "?valid_subset=&columns%5B%5D=bad&pageSize=2")
add("wpcv_vs_col_bad", W + "?valid_subset=true&columns%5B%5D=bad&pageSize=2")
add("wpcv_vs_col_mixed", W + "?valid_subset=true&columns%5B%5D=bad&columns%5B%5D=id&columns%5B%5D=status&pageSize=2")
add("wpcv_vs_col_empty_value", W + "?valid_subset=true&columns%5B%5D=&pageSize=2")
add("wpcv_vs_col_bad_ws1", W1 + "?valid_subset=true&columns%5B%5D=bad&pageSize=2")
add("wpcv_vs_col_bad_projects_alias", P1 + "?valid_subset=true&columns%5B%5D=bad&pageSize=2")
add("wpcv_vs_col_bad_identifier", IDENT + "?valid_subset=true&columns%5B%5D=bad&pageSize=2")
add("wpcv_vs_col_bad_member_w3", W3 + "?valid_subset=true&columns%5B%5D=bad&pageSize=2", MEMBER)
add("wpcv_vs_group_bad", W + "?valid_subset=true&groupBy=bogus&pageSize=2")
add("wpcv_vs_group_bad_showhier", W + "?valid_subset=true&groupBy=bogus&showHierarchies=true&pageSize=2")
add("wpcv_vs_group_status", W + "?valid_subset=true&groupBy=status&pageSize=2")
add("wpcv_vs_group_status_hlbad", W + "?valid_subset=true&groupBy=status&highlightedAttributes%5B%5D=bad&pageSize=2")
add("wpcv_vs_sort_bad_only", W + "?valid_subset=true&sortBy=" + enc([["bogus", "asc"]]) + "&pageSize=2")
add("wpcv_vs_sort_mixed", W + "?valid_subset=true&sortBy=" + enc([["bogus", "asc"], ["id", "desc"]]) + "&pageSize=2")
add("wpcv_vs_sort_id_desc", W + "?valid_subset=true&sortBy=" + enc([["id", "desc"]]) + "&pageSize=2")
add("wpcv_vs_filter_unknown", W + "?valid_subset=true&filters=" + f("bogus", "=", ["1"]) + "&pageSize=2")
add("wpcv_vs_filter_status_o_bad", W + "?valid_subset=true&filters=" + f("status", "o", ["x"]) + "&pageSize=2")
add("wpcv_vs_filter_status_eq_allbad", W + "?valid_subset=true&filters=" + f("status", "=", ["999999"]) + "&pageSize=2")
add("wpcv_vs_filter_status_eq_mixed", W + "?valid_subset=true&filters=" + f("status", "=", ["1", "999999"]) + "&pageSize=2")
add("wpcv_vs_filter_subject_blank", W + "?valid_subset=true&filters=" + f("subject", "~", [""]) + "&pageSize=2")
add("wpcv_vs_filter_desc_blank", W + "?valid_subset=true&filters=" + f("description", "~", [" "]) + "&pageSize=2")
add("wpcv_vs_filter_two_one_bad", W + "?valid_subset=true&filters=" + enc([{"subject": {"operator": "~", "values": ["a"]}}, {"bogus": {"operator": "=", "values": ["1"]}}]) + "&pageSize=2")
add("wpcv_vs_filter_bad_subject_op", W + "?valid_subset=true&filters=" + f("subject", "=", ["a"]) + "&pageSize=2")
add("wpcv_vs_filter_and_col", W + "?valid_subset=true&filters=" + f("bogus", "=", ["1"]) + "&columns%5B%5D=bad&pageSize=2")
add("wpcv_vs_filter_and_sort", W + "?valid_subset=true&filters=" + f("bogus", "=", ["1"]) + "&sortBy=" + enc([["id", "desc"]]) + "&pageSize=2")
add("wpcv_vs_highlight_bad_only", W + "?valid_subset=true&highlightedAttributes%5B%5D=bad&pageSize=2")
add("wpcv_vs_highlight_mixed", W + "?valid_subset=true&highlightedAttributes%5B%5D=bad&highlightedAttributes%5B%5D=status&pageSize=2")
add("wpcv_vs_highlight_good", W + "?valid_subset=true&highlightedAttributes%5B%5D=status&pageSize=2")
add("wpcv_vs_hl_mode_inline", W + "?valid_subset=true&highlightingMode=inline&pageSize=2")
add("wpcv_vs_hl_mode_none", W + "?valid_subset=true&highlightingMode=none&pageSize=2")
add("wpcv_vs_hl_mode_status_badhl", W + "?valid_subset=true&highlightingMode=status&highlightedAttributes%5B%5D=bad&pageSize=2")
add("wpcv_vs_hl_mode_none_goodhl", W + "?valid_subset=true&highlightingMode=none&highlightedAttributes%5B%5D=status&pageSize=2")
add("wpcv_vs_hl_mode_bad", W + "?valid_subset=true&highlightingMode=bogus&pageSize=2")
add("wpcv_vs_timestamps_bad", W + "?valid_subset=true&timestamps=bogus&pageSize=2")
add("wpcv_vs_timeline_zoom_bad", W + "?valid_subset=true&timelineZoomLevel=bogus&pageSize=2")
add("wpcv_vs_timeline_zoom_weeks", W + "?valid_subset=true&timelineZoomLevel=weeks&pageSize=2")
add("wpcv_cand_vs_true", CAND + "?valid_subset=true", MEMBER)
add("wpcv_cand_vs_false", CAND + "?valid_subset=false&pageSize=2", MEMBER)
add("wpcv_cand_vs_empty", CAND + "?valid_subset=&pageSize=2", MEMBER)
add("wpcv_cand_base", CAND + "?pageSize=2", MEMBER)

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
manifest = {"base_url": BASE, "tag": "work_package_collection_valid_subset", "cases": []}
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
