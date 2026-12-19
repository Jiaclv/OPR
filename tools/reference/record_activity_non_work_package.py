import hashlib, json, os, sys, urllib.request, urllib.error
from concurrent.futures import ThreadPoolExecutor

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options"]

def bearer(name):
    return {"Authorization": "Bearer " + TOKENS[name]}

ROLES = [
    ("admin", bearer("ref_auth_admin")),
    ("member", bearer("ref_auth_member")),
    ("share", bearer("ref_auth_share")),
    ("outsider", bearer("ref_auth_outsider")),
]
JOURNAL_IDS = [1, 2, 3, 4, 19, 20, 22, 24, 26, 28, 30, 31, 32, 33, 57, 58, 59, 60]
CASES = []
for journal_id in JOURNAL_IDS:
    for role, headers in ROLES:
        CASES.append(("anw_%s_%d" % (role, journal_id), "/api/v3/activities/%d" % journal_id, headers))
CASES.extend([
    ("anw_anonymous_59", "/api/v3/activities/59", None),
    ("anw_missing_999", "/api/v3/activities/999", bearer("ref_auth_admin")),
    ("anw_zero_0", "/api/v3/activities/0", bearer("ref_auth_admin")),
    ("anw_neg_1", "/api/v3/activities/-1", bearer("ref_auth_admin")),
    ("anw_invalid_abc", "/api/v3/activities/abc", bearer("ref_auth_admin")),
    ("anw_meeting_cause_21_admin", "/api/v3/activities/21", bearer("ref_auth_admin")),
    ("anw_meeting_cause_23_admin", "/api/v3/activities/23", bearer("ref_auth_admin")),
    ("anw_wp_5_admin", "/api/v3/activities/5", bearer("ref_auth_admin")),
    ("anw_wp_5_member", "/api/v3/activities/5", bearer("ref_auth_member")),
])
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
manifest = {"base_url": BASE, "tag": "activity_non_work_package", "cases": []}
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
