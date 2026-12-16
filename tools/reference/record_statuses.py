
import base64, hashlib, json, os, sys, urllib.request, urllib.error

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS_PATH = os.path.join(ROOT, "deploy", "reference", ".fixture-tokens.json")
tokens = json.load(open(TOKENS_PATH, encoding="utf-8"))

KEEP_HEADERS = [
    "content-type", "cache-control", "link", "www-authenticate", "vary",
    "x-content-type-options", "x-frame-options",
]

def call(method, path, role=None, extra_headers=None):
    req = urllib.request.Request(BASE + path, method=method)
    if role and role != "anonymous":
        tok = tokens[role]
        req.add_header("Authorization", "Basic " + base64.b64encode(("apikey:" + tok).encode()).decode())
    for k, v in (extra_headers or {}).items():
        req.add_header(k, v)
    try:
        with urllib.request.urlopen(req, timeout=30) as resp:
            status = resp.status
            hdrs = resp.headers
            raw = resp.read()
    except urllib.error.HTTPError as e:
        status = e.code
        hdrs = e.headers
        raw = e.read()
    headers = {}
    for h in KEEP_HEADERS:
        v = hdrs.get(h)
        if v is not None:
            headers[h] = v
    headers["csp_present"] = "yes" if hdrs.get("content-security-policy") else "no"
    try:
        text = raw.decode("utf-8")
    except UnicodeDecodeError:
        text = raw.decode("utf-8", "replace")
    body_json = None
    try:
        body_json = json.loads(text)
    except Exception:
        pass
    canon = json.dumps(body_json, sort_keys=True, ensure_ascii=False, separators=(",", ":")) if body_json is not None else None
    return {
        "method": method,
        "path": path,
        "role": role or "anonymous",
        "extra_headers": extra_headers or {},
        "status": status,
        "headers": headers,
        "raw_body": text,
        "body_json": body_json,
        "canonical_body_sha256": hashlib.sha256((canon or text).encode("utf-8")).hexdigest(),
    }

CASES = [
    ("S01_list_admin", "GET", "/api/v3/statuses", "admin", None),
    ("S01_list_member", "GET", "/api/v3/statuses", "ref_member", None),
    ("S01_list_p2member", "GET", "/api/v3/statuses", "ref_p2member", None),
    ("S05_list_share", "GET", "/api/v3/statuses", "ref_share", None),
    ("S03_list_outsider", "GET", "/api/v3/statuses", "ref_outsider", None),
    ("S04_list_anonymous", "GET", "/api/v3/statuses", None, None),
    ("S03_list_invalid_token", "GET", "/api/v3/statuses", None, {"Authorization": "Basic " + base64.b64encode(b"apikey:opapi-not-a-real-token").decode()}),
    ("S02_detail_admin_1", "GET", "/api/v3/statuses/1", "admin", None),
    ("S02_detail_admin_2", "GET", "/api/v3/statuses/2", "admin", None),
    ("S02_detail_admin_3", "GET", "/api/v3/statuses/3", "admin", None),
    ("S02_detail_admin_4", "GET", "/api/v3/statuses/4", "admin", None),
    ("S02_detail_admin_6", "GET", "/api/v3/statuses/6", "admin", None),
    ("S02_detail_member_1", "GET", "/api/v3/statuses/1", "ref_member", None),
    ("S02_detail_p2member_3", "GET", "/api/v3/statuses/3", "ref_p2member", None),
    ("S05_detail_share_1", "GET", "/api/v3/statuses/1", "ref_share", None),
    ("S03_detail_outsider_1", "GET", "/api/v3/statuses/1", "ref_outsider", None),
    ("S04_detail_anonymous_1", "GET", "/api/v3/statuses/1", None, None),
    ("S02_detail_missing_admin", "GET", "/api/v3/statuses/999999", "admin", None),
    ("S02_detail_invalid_admin", "GET", "/api/v3/statuses/abc", "admin", None),
    ("S02_detail_zero_admin", "GET", "/api/v3/statuses/0", "admin", None),
    ("S02_detail_negative_admin", "GET", "/api/v3/statuses/-1", "admin", None),
    ("S07_missing_admin_de", "GET", "/api/v3/statuses/999999", "admin", {"Accept-Language": "de"}),
    ("S07_missing_admin_zh", "GET", "/api/v3/statuses/999999", "admin", {"Accept-Language": "zh-CN"}),
    ("S07_missing_admin_fr", "GET", "/api/v3/statuses/999999", "admin", {"Accept-Language": "fr"}),
    ("S03_missing_permission_de", "GET", "/api/v3/statuses", "ref_outsider", {"Accept-Language": "de"}),
    ("S04_anonymous_accept_hal", "GET", "/api/v3/statuses", None, {"Accept": "application/hal+json"}),
]

out_dir = sys.argv[1]
tag = sys.argv[2] if len(sys.argv) > 2 else ""
os.makedirs(out_dir, exist_ok=True)
manifest = {"base_url": BASE, "tag": tag, "cases": []}
for name, method, path, role, extra in CASES:
    rec = call(method, path, role, extra)
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(rec, f, ensure_ascii=False, indent=2)
        f.write("\n")
    manifest["cases"].append({
        "case": name,
        "status": rec["status"],
        "content_type": rec["headers"].get("content-type"),
        "canonical_body_sha256": rec["canonical_body_sha256"],
    })
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
    json.dump(manifest, f, ensure_ascii=False, indent=2)
    f.write("\n")
print(json.dumps(manifest, ensure_ascii=False, indent=1))
