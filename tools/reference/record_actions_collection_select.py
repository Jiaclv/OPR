import hashlib, json, os, sys, urllib.parse, urllib.request, urllib.error
from concurrent.futures import ThreadPoolExecutor

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options"]
def auth(role="admin"):
    return {"Authorization": "Bearer " + TOKENS["ref_auth_" + role]}

def q(raw):
    return urllib.parse.quote(raw, safe="")

A = "/api/v3/actions"
CASES = []
def add(name, path, role="admin"):
    CASES.append((name, path, auth(role) if role else {}))

add("acs_default", A + "?pageSize=2")
add("acs_star", A + "?pageSize=2&select=" + q("*"))
add("acs_elems_star", A + "?pageSize=2&select=" + q("elements/*"))
add("acs_elems_id", A + "?pageSize=2&select=" + q("elements/id"))
add("acs_elems_type", A + "?pageSize=2&select=" + q("elements/_type"))
add("acs_elems_self", A + "?pageSize=2&select=" + q("elements/self"))
add("acs_elems_id_type", A + "?pageSize=2&select=" + q("elements/id,elements/_type"))
add("acs_elems_id_self", A + "?pageSize=2&select=" + q("elements/id,elements/self"))
add("acs_elems_all3", A + "?pageSize=2&select=" + q("elements/_type,elements/id,elements/self"))
add("acs_elems_parent", A + "?pageSize=2&select=" + q("elements"))
add("acs_elems_parent_with_child", A + "?pageSize=2&select=" + q("elements,elements/id"))
add("acs_elems_trailing_slash", A + "?pageSize=2&select=" + q("elements/"))
add("acs_star_elems_id", A + "?pageSize=2&select=" + q("*,elements/id"))
add("acs_elems_star_dup", A + "?pageSize=2&select=" + q("elements/*,elements/id"))
add("acs_elems_bogus", A + "?pageSize=2&select=" + q("elements/bogus"))
add("acs_bogus", A + "?pageSize=2&select=bogus")
add("acs_bogus_mixed", A + "?pageSize=2&select=total,bogus")
add("acs_total", A + "?pageSize=2&select=total")
add("acs_count", A + "?pageSize=2&select=count")
add("acs_type", A + "?pageSize=2&select=_type")
add("acs_self", A + "?pageSize=2&select=self")
add("acs_self_total", A + "?pageSize=2&select=self,total")
add("acs_page_fields", A + "?pageSize=2&select=pageSize,offset")
add("acs_total_page2", A + "?pageSize=2&offset=2&select=total")
add("acs_bare", A + "?pageSize=2&select")
add("acs_empty", A + "?pageSize=2&select=")
add("acs_comma", A + "?pageSize=2&select=,")
add("acs_space", A + "?pageSize=2&select=%20")
add("acs_nested", A + "?pageSize=2&select=" + q("total/foo"))
add("acs_array", A + "?pageSize=2&select%5B%5D=*")
add("acs_page2", A + "?pageSize=2&offset=2&select=" + q("*,elements/id,elements/_type"))
add("acs_page2_elems", A + "?pageSize=2&offset=2&select=" + q("elements/*"))
add("acs_page_last", A + "?pageSize=100&select=" + q("elements/id"))
add("acs_filter_select", A + "?filters=" + q('[{"id":{"operator":"=","values":["activities/read"]}}]') + "&select=" + q("elements/*"))
add("acs_filter_bogus_select", A + "?filters=" + q('[{"id":{"operator":"=","values":["activities/read"]}}]') + "&select=bogus")
add("acs_member_star", A + "?pageSize=2&select=" + q("*"), "member")
add("acs_member_elems_star", A + "?pageSize=2&select=" + q("elements/*"), "member")
add("acs_share_elems_star", A + "?pageSize=2&select=" + q("elements/*"), "share")
add("acs_outsider_star", A + "?pageSize=2&select=" + q("*"), "outsider")
add("acs_outsider_elems_star", A + "?pageSize=2&select=" + q("elements/*"), "outsider")
add("acs_anonymous", A + "?pageSize=2&select=" + q("elements/*"), None)
add("acs_invalid_token", A + "?pageSize=2&select=" + q("elements/*"), None)

names = [c[0] for c in CASES]
assert len(names) == len(set(names)), "duplicate case name"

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

# override invalid token headers
CASES = [(n, p, ({"Authorization": "Bearer opapi-invalid-token" } if n == "acs_invalid_token" else h)) for n, p, h in CASES]

out_dir = sys.argv[1]
os.makedirs(out_dir, exist_ok=True)
manifest = {"base_url": BASE, "tag": "actions_collection_select", "cases": []}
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
