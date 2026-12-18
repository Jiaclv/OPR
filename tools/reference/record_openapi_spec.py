import hashlib, json, os, sys, urllib.parse, urllib.request, urllib.error
from concurrent.futures import ThreadPoolExecutor

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options", "allow", "etag"]
ADMIN = {"Authorization": "Bearer " + TOKENS["ref_auth_admin"]}
MEMBER = {"Authorization": "Bearer " + TOKENS["ref_auth_member"]}
EXPIRED = {"Authorization": "Bearer " + TOKENS["ref_auth_expired"]}
LOCKED = {"Authorization": "Bearer " + TOKENS["ref_auth_locked"]}
DELETED = {"Authorization": "Bearer " + TOKENS["ref_auth_deleted"]}
BADTOKEN = {"Authorization": "Bearer bogus"}
JSON_ETAG = 'W/"c77f3095008f627775a84e65e0ebc94b"'
YAML_ETAG = 'W/"7315437364d15e0c0ecf7fe9cb4522f2"'

CASES = [
    ("openapi_admin", "/api/v3/openapi.json", ADMIN),
    ("openapi_member", "/api/v3/openapi.json", MEMBER),
    ("openapi_slash_admin", "/api/v3/openapi.json/", ADMIN),
    ("openapi_query_admin", "/api/v3/openapi.json?filters=%5B%5D&sortBy=abc", ADMIN),
    ("spec_json_admin", "/api/v3/spec.json", ADMIN),
    ("spec_json_slash_admin", "/api/v3/spec.json/", ADMIN),
    ("spec_yml_admin", "/api/v3/spec.yml", ADMIN),
    ("spec_yml_slash_admin", "/api/v3/spec.yml/", ADMIN),
    ("openapi_etag_match_admin", "/api/v3/openapi.json", {**ADMIN, "If-None-Match": JSON_ETAG}),
    ("openapi_etag_other_admin", "/api/v3/openapi.json", {**ADMIN, "If-None-Match": 'W/"deadbeef"'}),
    ("openapi_etag_star_admin", "/api/v3/openapi.json", {**ADMIN, "If-None-Match": "*"}),
    ("spec_yml_etag_match_admin", "/api/v3/spec.yml", {**ADMIN, "If-None-Match": YAML_ETAG}),
    ("openapi_anonymous", "/api/v3/openapi.json", {}),
    ("openapi_expired", "/api/v3/openapi.json", EXPIRED),
    ("openapi_locked", "/api/v3/openapi.json", LOCKED),
    ("openapi_deleted", "/api/v3/openapi.json", DELETED),
    ("openapi_bad_token", "/api/v3/openapi.json", BADTOKEN),
    ("spec_json_anonymous", "/api/v3/spec.json", {}),
    ("spec_json_expired", "/api/v3/spec.json", EXPIRED),
    ("spec_yml_anonymous", "/api/v3/spec.yml", {}),
    ("spec_yml_expired", "/api/v3/spec.yml", EXPIRED),
    ("spec_yml_locked", "/api/v3/spec.yml", LOCKED),
    ("openapi_unknown_path", "/api/v3/openapi", ADMIN),
    ("openapi_anonymous_unknown_path", "/api/v3/openapi", {}),
    ("spec_yml_anonymous_query", "/api/v3/spec.yml?x=1", {}),
]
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
manifest = {"base_url": BASE, "tag": "openapi_spec", "cases": []}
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
