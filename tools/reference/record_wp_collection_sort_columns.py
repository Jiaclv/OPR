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

W = "/api/v3/work_packages"
W1 = "/api/v3/workspaces/1/work_packages"
W2 = "/api/v3/workspaces/2/work_packages"
W3 = "/api/v3/workspaces/3/work_packages"
CASES = []
def add(name, path, headers=ADMIN):
    CASES.append((name, path, headers))

columns = [
    ("subject", "subject"), ("type", "type"), ("priority", "priority"),
    ("assignee", "assignee"), ("author", "author"), ("responsible", "responsible"),
    ("category", "category"), ("project", "project"), ("startdate", "startDate"),
    ("duedate", "dueDate"), ("percentagedone", "percentageDone"), ("estimatedtime", "estimatedTime"),
    ("remainingtime", "remainingTime"), ("createdat", "createdAt"), ("updatedat", "updatedAt"),
    ("duration", "duration"), ("storypoints", "storyPoints"), ("targetversions", "targetVersions"),
    ("observedinversions", "observedInVersions"), ("labels", "labels"), ("position", "position"),
    ("sprint", "sprint"),
]
for name, col in columns:
    for direction in ["asc", "desc"]:
        add("wcs_%s_%s" % (name, direction), W + "?sortBy=" + enc([[col, direction]]) + "&pageSize=3")

add("wcs_p1_sprint_asc", W1 + "?sortBy=" + enc([["sprint", "asc"]]) + "&pageSize=2")
add("wcs_p1_position_asc", W1 + "?sortBy=" + enc([["position", "asc"]]) + "&pageSize=2")
add("wcs_p1_storypoints_asc", W1 + "?sortBy=" + enc([["storyPoints", "asc"]]) + "&pageSize=2")
add("wcs_p2_sprint_asc", W2 + "?sortBy=" + enc([["sprint", "asc"]]) + "&pageSize=2")
add("wcs_p2_position_asc", W2 + "?sortBy=" + enc([["position", "asc"]]) + "&pageSize=2")
add("wcs_p2_storypoints_asc", W2 + "?sortBy=" + enc([["storyPoints", "asc"]]) + "&pageSize=2")
add("wcs_p3_member_sprint_asc", W3 + "?sortBy=" + enc([["sprint", "asc"]]) + "&pageSize=2", MEMBER)
add("wcs_p3_member_position_asc", W3 + "?sortBy=" + enc([["position", "asc"]]) + "&pageSize=2", MEMBER)
add("wcs_p3_member_storypoints_asc", W3 + "?sortBy=" + enc([["storyPoints", "asc"]]) + "&pageSize=2", MEMBER)
add("wcs_alias_assignedto_asc", W + "?sortBy=" + enc([["assignedTo", "asc"]]) + "&pageSize=2")
add("wcs_alias_start_date_desc", W + "?sortBy=" + enc([["start_date", "desc"]]) + "&pageSize=2")
add("wcs_alias_doneratio_desc", W + "?sortBy=" + enc([["doneRatio", "desc"]]) + "&pageSize=2")
add("wcs_bogus", W + "?sortBy=" + enc([["bogus", "asc"]]) + "&pageSize=2")
add("wcs_mixed_valid_bogus", W + "?sortBy=" + enc([["subject", "asc"], ["bogus", "asc"]]) + "&pageSize=2")
add("wcs_empty_arr", W + "?sortBy=" + enc([]) + "&pageSize=2")
add("wcs_bad_direction", W + "?sortBy=" + enc([["subject", "up"]]) + "&pageSize=2")
add("wcs_bad_json", W + "?sortBy=abc&pageSize=2")
add("wcs_vs_bogus", W + "?valid_subset=true&sortBy=" + enc([["bogus", "asc"]]) + "&pageSize=2")
add("wcs_vs_mixed", W + "?valid_subset=true&sortBy=" + enc([["bogus", "asc"], ["subject", "desc"]]) + "&pageSize=2")
add("wcs_vs_p1_sprint", W1 + "?valid_subset=true&sortBy=" + enc([["sprint", "asc"]]) + "&pageSize=2")
add("wcs_multi_subject_id_desc", W + "?sortBy=" + enc([["subject", "asc"], ["id", "desc"]]) + "&pageSize=3")
add("wcs_querydefault_sort_priority", "/api/v3/queries/default?sortBy=" + enc([["priority", "asc"]]) + "&pageSize=2")
add("wcs_querydefault_sort_subject_desc", "/api/v3/queries/default?sortBy=" + enc([["subject", "desc"]]) + "&pageSize=2")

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
manifest = {"base_url": BASE, "tag": "wp_collection_sort_columns", "cases": []}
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
