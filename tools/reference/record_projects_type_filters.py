import hashlib, json, os, sys, urllib.parse, urllib.request, urllib.error
from concurrent.futures import ThreadPoolExecutor

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options", "allow"]
ADMIN = {"Authorization": "Bearer " + TOKENS["ref_auth_admin"]}
MEMBER = {"Authorization": "Bearer " + TOKENS["ref_auth_member"]}

def enc(filters):
    raw = json.dumps(filters, separators=(",", ":"))
    return urllib.parse.quote(raw, safe="")

def f(key, op, values):
    return [{key: {"operator": op, "values": values}}]

def path(filters, extra="pageSize=20"):
    return "/api/v3/projects?" + extra + "&filters=" + enc(filters)

CASES = [
    ("proj_f_type_eq_1_admin", path(f("type", "=", ["1"])), ADMIN),
    ("proj_f_type_eq_2_admin", path(f("type", "=", ["2"])), ADMIN),
    ("proj_f_type_eq_4_admin", path(f("type", "=", ["4"])), ADMIN),
    ("proj_f_type_eq_7_admin", path(f("type", "=", ["7"])), ADMIN),
    ("proj_f_type_eq_1_7_admin", path(f("type", "=", ["1", "7"])), ADMIN),
    ("proj_f_type_not_1_admin", path(f("type", "!", ["1"])), ADMIN),
    ("proj_f_type_not_7_admin", path(f("type", "!", ["7"])), ADMIN),
    ("proj_f_type_eq_minus1_admin", path(f("type", "=", ["-1"])), ADMIN),
    ("proj_f_type_not_minus1_admin", path(f("type", "!", ["-1"])), ADMIN),
    ("proj_f_type_snake_id_eq_1_admin", path(f("type_id", "=", ["1"])), ADMIN),
    ("proj_f_type_camel_id_eq_1_admin", path(f("typeId", "=", ["1"])), ADMIN),
    ("proj_f_type_eq_1_member", path(f("type", "=", ["1"])), MEMBER),
    ("proj_f_type_invalid_999_admin", path(f("type", "=", ["999"])), ADMIN),
    ("proj_f_type_invalid_abc_admin", path(f("type", "=", ["abc"])), ADMIN),
    ("proj_f_type_blank_admin", path(f("type", "=", [""])), ADMIN),
    ("proj_f_type_not_blank_admin", path(f("type", "!", [""])), ADMIN),
    ("proj_f_type_dup_admin", path(f("type", "=", ["1", "1"])), ADMIN),
    ("proj_f_type_bad_op_star_admin", path(f("type", "*", [""])), ADMIN),
    ("proj_f_type_bad_op_none_admin", path(f("type", "!*", [""])), ADMIN),
    ("proj_f_type_bad_op_tilde_admin", path(f("type", "~", ["1"])), ADMIN),
    ("proj_f_type_variant_eq_1_admin", path(f("typeVariant", "=", ["1"])), ADMIN),
    ("proj_f_type_variant_snake_eq_7_admin", path(f("type_variant", "=", ["7"])), ADMIN),
    ("proj_f_type_variant_snake_id_eq_7_admin", path(f("type_variant_id", "=", ["7"])), ADMIN),
    ("proj_f_type_variant_camel_id_eq_7_admin", path(f("typeVariantId", "=", ["7"])), ADMIN),
    ("proj_f_type_variant_eq_4_admin", path(f("typeVariant", "=", ["4"])), ADMIN),
    ("proj_f_type_variant_eq_1_7_admin", path(f("typeVariant", "=", ["1", "7"])), ADMIN),
    ("proj_f_type_variant_not_1_admin", path(f("typeVariant", "!", ["1"])), ADMIN),
    ("proj_f_type_variant_not_7_admin", path(f("typeVariant", "!", ["7"])), ADMIN),
    ("proj_f_type_variant_eq_minus1_admin", path(f("typeVariant", "=", ["-1"])), ADMIN),
    ("proj_f_type_variant_eq_1_member", path(f("typeVariant", "=", ["1"])), MEMBER),
    ("proj_f_type_variant_invalid_999_admin", path(f("typeVariant", "=", ["999"])), ADMIN),
    ("proj_f_type_variant_invalid_abc_admin", path(f("typeVariant", "=", ["abc"])), ADMIN),
    ("proj_f_type_variant_blank_admin", path(f("typeVariant", "=", [""])), ADMIN),
    ("proj_f_type_variant_not_blank_admin", path(f("typeVariant", "!", [""])), ADMIN),
    ("proj_f_type_variant_dup_admin", path(f("typeVariant", "=", ["1", "1"])), ADMIN),
    ("proj_f_type_variant_bad_op_star_admin", path(f("typeVariant", "*", [""])), ADMIN),
    ("proj_f_type_variant_bad_op_tilde_admin", path(f("typeVariant", "~", ["1"])), ADMIN),
    ("proj_f_type_and_type_variant_combo_admin", path([{"type": {"operator": "=", "values": ["1"]}}, {"typeVariant": {"operator": "=", "values": ["7"]}}]), ADMIN),
    ("proj_f_type_combo_public_admin", path([{"type": {"operator": "=", "values": ["7"]}}, {"public": {"operator": "=", "values": ["f"]}}]), ADMIN),
    ("proj_f_type_variant_combo_name_admin", path([{"typeVariant": {"operator": "=", "values": ["1"]}}, {"name": {"operator": "~", "values": ["Scrum"]}}]), ADMIN),
]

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
manifest = {"base_url": BASE, "tag": "projects_type_filters", "cases": []}
with ThreadPoolExecutor(max_workers=4) as executor:
    results = list(executor.map(lambda item: call(item[1], item[2]), CASES))
for (name, path, headers), rec in zip(CASES, results):
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as fh:
        json.dump(rec, fh, ensure_ascii=False, indent=2); fh.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
    print(name, rec["status"], len(rec["raw_body"]))
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as fh:
    json.dump(manifest, fh, ensure_ascii=False, indent=2); fh.write("\n")
print("cases:", len(manifest["cases"]))
