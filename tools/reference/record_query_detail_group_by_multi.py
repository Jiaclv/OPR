import hashlib, json, os, sys, urllib.parse, urllib.request, urllib.error
from concurrent.futures import ThreadPoolExecutor

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options"]
ADMIN = {"Authorization": "Bearer " + TOKENS["ref_auth_admin"]}

def enc(value):
    return urllib.parse.quote(json.dumps(value, separators=(",", ":")), safe="")

BASE_PATH = "/api/v3/queries/3"
CASES = [
    ("qdg2_labels_page5", BASE_PATH + "?groupBy=labels&pageSize=5"),
    ("qdg2_labels_page2", BASE_PATH + "?groupBy=labels&pageSize=2"),
    ("qdg2_labels_page5_offset2", BASE_PATH + "?groupBy=labels&pageSize=5&offset=2"),
    ("qdg2_labels_sums_page3", BASE_PATH + "?groupBy=labels&showSums=true&pageSize=3"),
    ("qdg2_labels_filter_empty", BASE_PATH + "?groupBy=labels&filters=" + enc([]) + "&pageSize=10"),
    ("qdg2_labels_sort_desc", BASE_PATH + "?groupBy=labels&sortBy=" + enc([["id", "desc"]]) + "&pageSize=3"),
    ("qdg2_labels_columns", BASE_PATH + "?groupBy=labels&columns%5B%5D=id&columns%5B%5D=subject&pageSize=2"),
    ("qdg2_labels_highlight_mode", BASE_PATH + "?groupBy=labels&highlightingMode=status&highlightedAttributes%5B%5D=status&pageSize=2"),
    ("qdg2_labels_valid_subset", BASE_PATH + "?groupBy=labels&valid_subset=true&pageSize=2"),
    ("qdg2_labels_hier_false", BASE_PATH + "?groupBy=labels&showHierarchies=false&pageSize=2"),
    ("qdg2_labels_hier_true_error", BASE_PATH + "?groupBy=labels&showHierarchies=true"),
    ("qdg2_target_versions_page5", BASE_PATH + "?groupBy=target_versions&pageSize=5"),
    ("qdg2_target_versions_filter_empty", BASE_PATH + "?groupBy=target_versions&filters=" + enc([]) + "&pageSize=5"),
    ("qdg2_target_versions_sums", BASE_PATH + "?groupBy=target_versions&filters=" + enc([]) + "&showSums=true&pageSize=3"),
    ("qdg2_target_versions_hier_true", BASE_PATH + "?groupBy=target_versions&showHierarchies=true"),
    ("qdg2_observed_versions_page5", BASE_PATH + "?groupBy=observed_in_versions&pageSize=5"),
    ("qdg2_observed_versions_filter_empty", BASE_PATH + "?groupBy=observed_in_versions&filters=" + enc([]) + "&pageSize=5"),
    ("qdg2_percentage_done_page5", BASE_PATH + "?groupBy=percentageDone&pageSize=5"),
    ("qdg2_done_ratio_alias_page5", BASE_PATH + "?groupBy=done_ratio&pageSize=5"),
    ("qdg2_assignee_page5", BASE_PATH + "?groupBy=assignee&pageSize=5"),
    ("qdg2_author_page5", BASE_PATH + "?groupBy=author&pageSize=5"),
    ("qdg2_responsible_page5", BASE_PATH + "?groupBy=responsible&pageSize=5"),
    ("qdg2_category_page5", BASE_PATH + "?groupBy=category&pageSize=5"),
    ("qdg2_assignee_sums", BASE_PATH + "?groupBy=assignee&showSums=true&pageSize=5"),
    ("qdg2_labels_with_status_filter", BASE_PATH + "?groupBy=labels&filters=" + enc([{"status": {"operator": "=", "values": ["1"]}}]) + "&pageSize=5"),
    ("qdg2_labels_trailing_slash", BASE_PATH + "/?groupBy=labels&pageSize=2"),
]

names = [c[0] for c in CASES]
assert len(names) == len(set(names)), "duplicate case name"
assert len(names) == len({n.lower() for n in names}), "duplicate case-insensitive name"

def call(path, headers):
    req = urllib.request.Request(BASE + path, method="GET")
    for k, v in (headers or {}).items():
        req.add_header(k, v)
    try:
        with urllib.request.urlopen(req, timeout=120) as resp:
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
manifest = {"base_url": BASE, "tag": "query_detail_group_by_multi", "cases": []}
with ThreadPoolExecutor(max_workers=4) as executor:
    results = list(executor.map(lambda item: call(item[1], ADMIN), CASES))
for (name, path_value), rec in zip(CASES, results):
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as fh:
        json.dump(rec, fh, ensure_ascii=False, indent=2); fh.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as fh:
    json.dump(manifest, fh, ensure_ascii=False, indent=2); fh.write("\n")
print("cases:", len(manifest["cases"]))
