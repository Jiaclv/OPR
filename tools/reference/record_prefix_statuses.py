
import base64, hashlib, json, os, sys, urllib.request, urllib.error

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
tokens = json.load(open(os.path.join(ROOT, "deploy", "reference", ".prefix-tokens.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options"]

def call(method, path, role=None, extra_headers=None):
    req = urllib.request.Request(BASE + path, method=method)
    if role and role != "anonymous":
        tok = tokens[role]
        req.add_header("Authorization", "Basic " + base64.b64encode(("apikey:" + tok).encode()).decode())
    for k, v in (extra_headers or {}).items():
        req.add_header(k, v)
    try:
        with urllib.request.urlopen(req, timeout=30) as resp:
            status, hdrs, raw = resp.status, resp.headers, resp.read()
    except urllib.error.HTTPError as e:
        status, hdrs, raw = e.code, e.headers, e.read()
    headers = {h: hdrs.get(h) for h in KEEP_HEADERS if hdrs.get(h) is not None}
    headers["csp_present"] = "yes" if hdrs.get("content-security-policy") else "no"
    text = raw.decode("utf-8", "replace")
    try:
        body_json = json.loads(text)
    except Exception:
        body_json = None
    canon = json.dumps(body_json, sort_keys=True, ensure_ascii=False, separators=(",", ":")) if body_json is not None else text
    return {"method": method, "path": path, "role": role or "anonymous", "extra_headers": extra_headers or {},
            "status": status, "headers": headers, "raw_body": text, "body_json": body_json,
            "canonical_body_sha256": hashlib.sha256((canon or text).encode("utf-8")).hexdigest()}

CASES = [
    ("S07_prefix_list_admin", "GET", "/opref/api/v3/statuses", "admin", None),
    ("S07_prefix_detail_admin_2", "GET", "/opref/api/v3/statuses/2", "admin", None),
    ("S07_prefix_detail_missing_de", "GET", "/opref/api/v3/statuses/999999", "ref_lang_de", None),
    ("S07_prefix_list_outsider_zh", "GET", "/opref/api/v3/statuses", "ref_lang_zh_outsider", None),
    ("S07_prefix_detail_missing_zh", "GET", "/opref/api/v3/statuses/999999", "ref_lang_zh", None),
    ("S07_prefix_list_outsider_de", "GET", "/opref/api/v3/statuses", "ref_lang_de_outsider", None),
    ("S07_prefix_detail_invalid_id_de", "GET", "/opref/api/v3/statuses/abc", "ref_lang_de", None),
]

out_dir = sys.argv[1]
os.makedirs(out_dir, exist_ok=True)
manifest = {"base_url": BASE, "tag": "prefix", "cases": []}
for name, method, path, role, extra in CASES:
    rec = call(method, path, role, extra)
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(rec, f, ensure_ascii=False, indent=2); f.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
    json.dump(manifest, f, ensure_ascii=False, indent=2); f.write("\n")
print(json.dumps(manifest, ensure_ascii=False, indent=1))
