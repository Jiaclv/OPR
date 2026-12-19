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

Q1 = "/api/v3/queries/1"
Q2 = "/api/v3/queries/2"
Q3 = "/api/v3/queries/3"
CASES = []
def add(name, path):
    CASES.append((name, path, ADMIN))

add("qms_q1_filters_empty", Q1 + "?filters=" + f([]) + "&pageSize=10")
add("qms_q1_filters_status_eq1", Q1 + "?filters=" + f([{"status": {"operator": "=", "values": ["1"]}}]) + "&pageSize=10")
add("qms_q1_vs_filter_bad", Q1 + "?valid_subset=true&filters=" + f([{"bogus": {"operator": "=", "values": ["1"]}}]) + "&pageSize=10")
add("qms_q1_vs_filter_mix", Q1 + "?valid_subset=true&filters=" + f([{"bogus": {"operator": "=", "values": ["1"]}}, {"status": {"operator": "=", "values": ["1"]}}]) + "&pageSize=10")
add("qms_q1_vs_all_clean", Q1 + "?valid_subset=true&columns%5B%5D=bad&filters=" + f([{"bogus": {"operator": "=", "values": ["1"]}}]) + "&sortBy=" + enc([["bogus", "asc"]]) + "&groupBy=bogus&highlightedAttributes%5B%5D=bad&pageSize=10")
add("qms_q1_sort_status_desc", Q1 + "?sortBy=" + enc([["status", "desc"]]) + "&pageSize=10")
add("qms_q1_sort_status_asc", Q1 + "?sortBy=" + enc([["status", "asc"]]) + "&pageSize=10")
add("qms_q1_sort_sprint_position", Q1 + "?sortBy=" + enc([["sprint", "asc"], ["position", "asc"]]) + "&pageSize=10")
add("qms_q1_sort_all_explicit", Q1 + "?sortBy=" + enc([["status", "desc"], ["sprint", "asc"], ["position", "asc"]]) + "&pageSize=10")
add("qms_q2_filters_empty", Q2 + "?filters=" + f([]) + "&pageSize=10")
add("qms_q2_sort_status_desc", Q2 + "?sortBy=" + enc([["status", "desc"]]) + "&pageSize=10")
add("qms_q2_vs_filter_bad", Q2 + "?valid_subset=true&filters=" + f([{"bogus": {"operator": "=", "values": ["1"]}}]) + "&pageSize=10")
add("qms_q3_sort_status_desc", Q3 + "?sortBy=" + enc([["status", "desc"]]) + "&pageSize=10")
add("qms_q3_sort_status_asc", Q3 + "?sortBy=" + enc([["status", "asc"]]) + "&pageSize=10")
add("qms_q3_sort_position_asc", Q3 + "?sortBy=" + enc([["position", "asc"]]) + "&pageSize=10")
add("qms_q3_sort_position_desc", Q3 + "?sortBy=" + enc([["position", "desc"]]) + "&pageSize=10")
add("qms_q3_sort_sprint_asc", Q3 + "?sortBy=" + enc([["sprint", "asc"]]) + "&pageSize=10")
add("qms_q3_sort_status_position", Q3 + "?sortBy=" + enc([["status", "desc"], ["position", "desc"]]) + "&pageSize=10")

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
manifest = {"base_url": BASE, "tag": "query_detail_multi_sort", "cases": []}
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
