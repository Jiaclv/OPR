import hashlib, json, os, sys, urllib.parse, urllib.request, urllib.error
from concurrent.futures import ThreadPoolExecutor

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options"]
ADMIN = {"Authorization": "Bearer " + TOKENS["ref_auth_admin"]}
MEMBER = {"Authorization": "Bearer " + TOKENS["ref_auth_member"]}
SHARE = {"Authorization": "Bearer " + TOKENS["ref_auth_share"]}
OUTSIDER = {"Authorization": "Bearer " + TOKENS["ref_auth_outsider"]}
EXPIRED = {"Authorization": "Bearer " + TOKENS["ref_auth_expired"]}
INVALID = {"Authorization": "Bearer opapi-invalid"}

def enc(value):
    return urllib.parse.quote(json.dumps(value, separators=(",", ":")), safe="")

def f(key, op, values):
    return [{key: {"operator": op, "values": values}}]

LIST = "/api/v3/memberships"

CASES = []
def add(name, p, headers=ADMIN):
    CASES.append((name, p, headers))

for name, p, h in [
    ("mv_list_admin_default", LIST, ADMIN),
    ("mv_list_admin_page2", LIST + "?offset=2&pageSize=3", ADMIN),
    ("mv_list_member_default", LIST, MEMBER),
    ("mv_list_share_default", LIST, SHARE),
    ("mv_list_outsider_default", LIST, OUTSIDER),
    ("mv_list_anonymous", LIST, {}),
    ("mv_list_expired", LIST, EXPIRED),
    ("mv_list_invalid_token", LIST, INVALID),
    ("mv_list_member_project3", LIST + "?filters=" + enc(f("project", "=", ["3"])), MEMBER),
    ("mv_list_member_project1", LIST + "?filters=" + enc(f("project", "=", ["1"])), MEMBER),
    ("mv_list_member_principal6", LIST + "?filters=" + enc(f("principal", "=", ["6"])), MEMBER),
    ("mv_list_member_entity_wp", LIST + "?filters=" + enc(f("entityType", "=", ["WorkPackage"])), MEMBER),
    ("mv_list_member_entity_wp_project3", LIST + "?filters=" + enc([{"project": {"operator": "=", "values": ["3"]}}, {"entityType": {"operator": "=", "values": ["WorkPackage"]}}]), MEMBER),
    ("mv_list_member_sort_id", LIST + "?sortBy=" + enc([["id", "desc"]]), MEMBER),
    ("mv_list_member_bad_filter", LIST + "?filters=" + enc(f("bogus", "=", ["x"])), MEMBER),
    ("mv_list_member_malformed_filter", LIST + "?filters=abc", MEMBER),
    ("mv_list_admin_entity_wp", LIST + "?filters=" + enc(f("entityType", "=", ["WorkPackage"])), ADMIN),
    ("mv_list_share_project3", LIST + "?filters=" + enc(f("project", "=", ["3"])), SHARE),
    ("mv_list_outsider_project3", LIST + "?filters=" + enc(f("project", "=", ["3"])), OUTSIDER),
    ("mv_detail_admin_1", LIST + "/1", ADMIN),
    ("mv_detail_admin_5", LIST + "/5", ADMIN),
    ("mv_detail_member_5", LIST + "/5", MEMBER),
    ("mv_detail_member_1", LIST + "/1", MEMBER),
    ("mv_detail_member_3", LIST + "/3", MEMBER),
    ("mv_detail_member_6", LIST + "/6", MEMBER),
    ("mv_detail_member_12", LIST + "/12", MEMBER),
    ("mv_detail_share_3", LIST + "/3", SHARE),
    ("mv_detail_share_5", LIST + "/5", SHARE),
    ("mv_detail_share_6", LIST + "/6", SHARE),
    ("mv_detail_outsider_3", LIST + "/3", OUTSIDER),
    ("mv_detail_outsider_5", LIST + "/5", OUTSIDER),
    ("mv_detail_member_999", LIST + "/999", MEMBER),
    ("mv_detail_member_abc", LIST + "/abc", MEMBER),
    ("mv_detail_member_0", LIST + "/0", MEMBER),
    ("mv_detail_member_negative", LIST + "/-1", MEMBER),
    ("mv_detail_member_5_slash", LIST + "/5/", MEMBER),
    ("mv_detail_anonymous_5", LIST + "/5", {}),
    ("mv_detail_expired_5", LIST + "/5", EXPIRED),
    ("mv_detail_invalid_token_5", LIST + "/5", INVALID),
]:
    add(name, p, h)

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
manifest = {"base_url": BASE, "tag": "memberships_visibility", "cases": []}
with ThreadPoolExecutor(max_workers=4) as executor:
    results = list(executor.map(lambda item: call(item[1], item[2]), CASES))
for (name, path_value, headers), rec in zip(CASES, results):
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as fh:
        json.dump(rec, fh, ensure_ascii=False, indent=2); fh.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as fh:
    json.dump(manifest, fh, ensure_ascii=False, indent=2); fh.write("\n")
print("cases:", len(manifest["cases"]))
