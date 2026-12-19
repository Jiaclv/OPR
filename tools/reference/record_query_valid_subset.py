import hashlib, json, os, sys, urllib.parse, urllib.request, urllib.error
from concurrent.futures import ThreadPoolExecutor

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options"]
ADMIN = {"Authorization": "Bearer " + TOKENS["ref_auth_admin"]}

def enc(value):
    return urllib.parse.quote(json.dumps(value, separators=(",", ":")), safe="")

def f(entries):
    return enc(entries)

D = "/api/v3/queries/default"
Q1 = "/api/v3/queries/1"
Q3 = "/api/v3/queries/3"
CASES = []
def add(name, path):
    CASES.append((name, path, ADMIN))

def addp(name, path):
    CASES.append((name, path, ADMIN))

add("qvs_def_base", D + "?pageSize=2")
add("qvs_def_cols_bad", D + "?columns%5B%5D=bad&pageSize=2")
add("qvs_def_vs_cols_bad", D + "?valid_subset=true&columns%5B%5D=bad&pageSize=2")
add("qvs_def_vs_cols_mixed", D + "?valid_subset=true&columns%5B%5D=bad&columns%5B%5D=id&columns%5B%5D=status&pageSize=2")
add("qvs_def_vs_cols_empty_value", D + "?valid_subset=true&columns%5B%5D=&pageSize=2")
add("qvs_def_vs_filter_bad", D + "?valid_subset=true&filters=" + f([{"bogus": {"operator": "=", "values": ["1"]}}]) + "&pageSize=2")
add("qvs_def_vs_filter_mix", D + "?valid_subset=true&filters=" + f([{"bogus": {"operator": "=", "values": ["1"]}}, {"status": {"operator": "=", "values": ["1"]}}]) + "&pageSize=2")
add("qvs_def_vs_sort_bad", D + "?valid_subset=true&sortBy=" + enc([["bogus", "asc"]]) + "&pageSize=2")
add("qvs_def_vs_sort_mixed", D + "?valid_subset=true&sortBy=" + enc([["bogus", "asc"], ["id", "desc"]]) + "&pageSize=2")
add("qvs_def_vs_group_bad", D + "?valid_subset=true&groupBy=bogus&pageSize=2")
add("qvs_def_vs_group_good", D + "?valid_subset=true&groupBy=status&pageSize=2")
add("qvs_def_vs_group_bad_showhier", D + "?valid_subset=true&groupBy=bogus&showHierarchies=true&pageSize=2")
add("qvs_def_vs_hl_bad", D + "?valid_subset=true&highlightedAttributes%5B%5D=bad&pageSize=2")
add("qvs_def_vs_hl_mixed", D + "?valid_subset=true&highlightedAttributes%5B%5D=bad&highlightedAttributes%5B%5D=status&pageSize=2")
add("qvs_def_vs_all_clean", D + "?valid_subset=true&columns%5B%5D=bad&filters=" + f([{"bogus": {"operator": "=", "values": ["1"]}}]) + "&sortBy=" + enc([["bogus", "asc"]]) + "&groupBy=bogus&highlightedAttributes%5B%5D=bad&pageSize=2")
add("qvs_def_vs_false_cols_bad", D + "?valid_subset=false&columns%5B%5D=bad&pageSize=2")
add("qvs_def_vs_0_cols_bad", D + "?valid_subset=0&columns%5B%5D=bad&pageSize=2")
add("qvs_def_vs_no_cols_bad", D + "?valid_subset=no&columns%5B%5D=bad&pageSize=2")
add("qvs_def_vs_empty_cols_bad", D + "?valid_subset=&columns%5B%5D=bad&pageSize=2")
add("qvs_def_vs_1_cols_bad", D + "?valid_subset=1&columns%5B%5D=bad&pageSize=2")
add("qvs_def_vs_yes_cols_bad", D + "?valid_subset=yes&columns%5B%5D=bad&pageSize=2")
add("qvs_def_vs_upper_cols_bad", D + "?valid_subset=TRUE&columns%5B%5D=bad&pageSize=2")
add("qvs_def_vs_abc", D + "?valid_subset=abc")
add("qvs_def_vs_ws1_cols_bad", "/api/v3/workspaces/1/queries/default?valid_subset=true&columns%5B%5D=bad&pageSize=2")
add("qvs_def_vs_proj1_cols_bad", "/api/v3/projects/1/queries/default?valid_subset=true&columns%5B%5D=bad&pageSize=2")

add("qvs_q1_base", Q1)
add("qvs_q1_cols_bad", Q1 + "?columns%5B%5D=bad")
add("qvs_q1_vs_cols_bad", Q1 + "?valid_subset=true&columns%5B%5D=bad")
add("qvs_q1_vs_cols_mixed", Q1 + "?valid_subset=true&columns%5B%5D=bad&columns%5B%5D=id&columns%5B%5D=status")
add("qvs_q1_vs_filter_bad", Q1 + "?valid_subset=true&filters=" + f([{"bogus": {"operator": "=", "values": ["1"]}}]) + "&sortBy=" + enc([["id", "asc"]]))
add("qvs_q1_vs_filter_mix", Q1 + "?valid_subset=true&filters=" + f([{"bogus": {"operator": "=", "values": ["1"]}}, {"status": {"operator": "=", "values": ["1"]}}]) + "&sortBy=" + enc([["id", "asc"]]))
add("qvs_q1_vs_sort_bad", Q1 + "?valid_subset=true&sortBy=" + enc([["bogus", "asc"]]))
add("qvs_q1_vs_sort_mixed", Q1 + "?valid_subset=true&sortBy=" + enc([["bogus", "asc"], ["status", "asc"]]))
add("qvs_q1_vs_group_bad", Q1 + "?valid_subset=true&groupBy=bogus")
add("qvs_q1_vs_group_good", Q1 + "?valid_subset=true&groupBy=status")
add("qvs_q1_vs_group_bad_showhier", Q1 + "?valid_subset=true&groupBy=bogus&showHierarchies=true")
add("qvs_q1_vs_hl_bad", Q1 + "?valid_subset=true&highlightedAttributes%5B%5D=bad")
add("qvs_q1_vs_hl_mixed", Q1 + "?valid_subset=true&highlightedAttributes%5B%5D=bad&highlightedAttributes%5B%5D=status")
add("qvs_q1_vs_all_clean", Q1 + "?valid_subset=true&columns%5B%5D=bad&filters=" + f([{"bogus": {"operator": "=", "values": ["1"]}}]) + "&sortBy=" + enc([["bogus", "asc"], ["id", "asc"]]) + "&groupBy=bogus&highlightedAttributes%5B%5D=bad")
add("qvs_q1_vs_false_cols_bad", Q1 + "?valid_subset=false&columns%5B%5D=bad")
add("qvs_q1_vs_0_cols_bad", Q1 + "?valid_subset=0&columns%5B%5D=bad")
add("qvs_q1_vs_empty_cols_bad", Q1 + "?valid_subset=&columns%5B%5D=bad")
add("qvs_q1_vs_1_cols_bad", Q1 + "?valid_subset=1&columns%5B%5D=bad")
add("qvs_q1_vs_yes_cols_bad", Q1 + "?valid_subset=yes&columns%5B%5D=bad")
add("qvs_q1_vs_abc", Q1 + "?valid_subset=abc")

add("qvs_q3_base", Q3)
add("qvs_q3_vs_cols_bad", Q3 + "?valid_subset=true&columns%5B%5D=bad")
add("qvs_q3_vs_sort_bad", Q3 + "?valid_subset=true&sortBy=" + enc([["bogus", "asc"]]))
add("qvs_q3_vs_sort_mixed", Q3 + "?valid_subset=true&sortBy=" + enc([["bogus", "asc"], ["id", "desc"]]))
add("qvs_q3_vs_filter_bad", Q3 + "?valid_subset=true&filters=" + f([{"bogus": {"operator": "=", "values": ["1"]}}]))
add("qvs_q3_vs_group_bad", Q3 + "?valid_subset=true&groupBy=bogus")
add("qvs_q3_vs_hl_bad", Q3 + "?valid_subset=true&highlightedAttributes%5B%5D=bad")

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
manifest = {"base_url": BASE, "tag": "query_valid_subset", "cases": []}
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
