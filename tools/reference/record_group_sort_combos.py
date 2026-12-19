import hashlib, json, os, sys, urllib.parse, urllib.request, urllib.error
from concurrent.futures import ThreadPoolExecutor

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options"]
ADMIN = {"Authorization": "Bearer " + TOKENS["ref_auth_admin"]}

def enc(value):
    return urllib.parse.quote(json.dumps(value, separators=(",", ":")), safe="")

Q1 = "/api/v3/queries/1"
Q3 = "/api/v3/queries/3"
D = "/api/v3/queries/default"
W = "/api/v3/work_packages"
W1 = "/api/v3/workspaces/1/work_packages"
CASES = []
def add(name, path, headers=ADMIN):
    CASES.append((name, path, headers))

add("gsc_q3_group_status_sort_id_desc", Q3 + "?groupBy=status&sortBy=" + enc([["id", "desc"]]) + "&pageSize=10")
add("gsc_q3_group_status_sort_subject_asc", Q3 + "?groupBy=status&sortBy=" + enc([["subject", "asc"]]) + "&pageSize=10")
add("gsc_q3_group_priority_sort_id_desc", Q3 + "?groupBy=priority&sortBy=" + enc([["id", "desc"]]) + "&pageSize=10")
add("gsc_q3_group_assignee_sort_subject_asc", Q3 + "?groupBy=assignee&sortBy=" + enc([["subject", "asc"]]) + "&pageSize=10")
add("gsc_q3_group_type_sort_duedate_asc", Q3 + "?groupBy=type&sortBy=" + enc([["dueDate", "asc"]]) + "&pageSize=10")
add("gsc_q3_group_status_sort_priority_id", Q3 + "?groupBy=status&sortBy=" + enc([["priority", "desc"], ["id", "desc"]]) + "&pageSize=10")
add("gsc_q3_group_status_sort_bogus", Q3 + "?groupBy=status&sortBy=" + enc([["bogus", "asc"]]) + "&pageSize=10")
add("gsc_q1_filters_empty_group_status_sort_priority_desc", Q1 + "?filters=" + enc([]) + "&groupBy=status&sortBy=" + enc([["priority", "desc"]]) + "&pageSize=10")
add("gsc_q1_filters_empty_group_status_sort_position_asc", Q1 + "?filters=" + enc([]) + "&groupBy=status&sortBy=" + enc([["position", "asc"]]) + "&pageSize=10")
add("gsc_q3_group_status_sort_id_desc_page2", Q3 + "?groupBy=status&sortBy=" + enc([["id", "desc"]]) + "&pageSize=2&offset=2")
add("gsc_q3_group_status_sort_id_desc_empty_filter", Q3 + "?filters=" + enc([]) + "&groupBy=status&sortBy=" + enc([["id", "desc"]]) + "&pageSize=10")
add("gsc_q3_group_priority_sort_priority_asc", Q3 + "?groupBy=priority&sortBy=" + enc([["priority", "asc"]]) + "&pageSize=10")

add("gsc_w_group_status_sort_priority_asc", W + "?groupBy=status&sortBy=" + enc([["priority", "asc"]]) + "&pageSize=5")
add("gsc_w_group_status_sort_subject_desc", W + "?groupBy=status&sortBy=" + enc([["subject", "desc"]]) + "&pageSize=5")
add("gsc_w_group_priority_sort_id_desc", W + "?groupBy=priority&sortBy=" + enc([["id", "desc"]]) + "&pageSize=5")
add("gsc_w_group_assignee_sort_subject_asc", W + "?groupBy=assignee&sortBy=" + enc([["subject", "asc"]]) + "&pageSize=5")
add("gsc_w_group_status_sort_type_asc", W + "?groupBy=status&sortBy=" + enc([["type", "asc"]]) + "&pageSize=5")
add("gsc_w1_group_status_sort_subject_asc", W1 + "?groupBy=status&sortBy=" + enc([["subject", "asc"]]) + "&pageSize=5")
add("gsc_w1_group_status_sort_priority_desc", W1 + "?groupBy=status&sortBy=" + enc([["priority", "desc"]]) + "&pageSize=5")
add("gsc_w_group_status_sort_bogus", W + "?groupBy=status&sortBy=" + enc([["bogus", "asc"]]) + "&pageSize=5")
add("gsc_w_vs_group_status_sort_bogus", W + "?groupBy=status&sortBy=" + enc([["bogus", "asc"]]) + "&valid_subset=true&pageSize=5")
add("gsc_w_vs_group_bogus_sort_bogus", W + "?groupBy=bogus&sortBy=" + enc([["bogus", "asc"]]) + "&valid_subset=true&pageSize=5")
add("gsc_w_group_status_showhier_true", W + "?groupBy=status&showHierarchies=true&sortBy=" + enc([["priority", "asc"]]) + "&pageSize=5")
add("gsc_w_group_status_sort_subject_desc_page2", W + "?groupBy=status&sortBy=" + enc([["subject", "desc"]]) + "&pageSize=2&offset=2")
add("gsc_def_group_status_sort_priority_asc", D + "?groupBy=status&sortBy=" + enc([["priority", "asc"]]) + "&pageSize=5")
add("gsc_def_group_priority_sort_subject_desc", D + "?groupBy=priority&sortBy=" + enc([["subject", "desc"]]) + "&pageSize=5")
add("gsc_def_group_status_sort_bogus", D + "?groupBy=status&sortBy=" + enc([["bogus", "asc"]]) + "&pageSize=5")
add("gsc_def_vs_group_bogus_sort_bogus", D + "?groupBy=bogus&sortBy=" + enc([["bogus", "asc"]]) + "&valid_subset=true&pageSize=5")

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
manifest = {"base_url": BASE, "tag": "group_sort_combos", "cases": []}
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
