import hashlib, json, os, sys, urllib.parse, urllib.request, urllib.error
from concurrent.futures import ThreadPoolExecutor

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options", "allow"]
ADMIN = {"Authorization": "Bearer " + TOKENS["ref_auth_admin"]}

def wp(qs):
    return "/api/v3/work_packages?pageSize=1" + ("&" + qs if qs else "")

def enc(values):
    return "&".join("columns%5B%5D=" + urllib.parse.quote(value, safe="") for value in values)

def ha_enc(values):
    return "&".join("highlightedAttributes%5B%5D=" + urllib.parse.quote(value, safe="") for value in values)

CASES = [
    ("columns_f_plain_columns", wp("columns=subject"), ADMIN),
    ("columns_f_plain_c", wp("c=subject"), ADMIN),
    ("columns_f_plain_column_names", wp("column_names=subject"), ADMIN),
    ("columns_f_plain_columns_two", wp("columns=subject&columns=status"), ADMIN),
    ("columns_f_bracket_then_plain", wp(enc(["subject"]) + "&columns=status"), ADMIN),
    ("columns_f_plain_then_bracket", wp("columns=status&" + enc(["subject"])), ADMIN),
    ("columns_f_alias_columns_then_c", wp(enc(["subject"]) + "&c%5B%5D=status"), ADMIN),
    ("columns_f_alias_c_then_columns", wp("c%5B%5D=subject&" + enc(["status"])), ADMIN),
    ("columns_f_alias_column_names_then_c", wp("column_names%5B%5D=subject&c%5B%5D=status"), ADMIN),
    ("columns_f_alias_c_then_column_names", wp("c%5B%5D=subject&column_names%5B%5D=status"), ADMIN),
    ("columns_f_alias_columns_then_column_names", wp(enc(["subject"]) + "&column_names%5B%5D=status"), ADMIN),
    ("columns_f_alias_column_names_then_columns", wp("column_names%5B%5D=subject&" + enc(["status"])), ADMIN),
    ("columns_f_upper_subject", wp(enc(["SUBJECT"])), ADMIN),
    ("columns_f_manual_sorting", wp(enc(["manualSorting"])), ADMIN),
    ("columns_f_cf_1", wp(enc(["cf_1"])), ADMIN),
    ("columns_f_custom_field_camel_1", wp(enc(["customField1"])), ADMIN),
    ("columns_f_custom_field_snake_1", wp(enc(["custom_field_1"])), ADMIN),
    ("columns_f_invalid_case_bogusOne", wp(enc(["BogusOne"])), ADMIN),
    ("columns_f_dup_invalid", wp(enc(["bogus", "bogus"])), ADMIN),
    ("columns_f_collide_invalid", wp(enc(["bogus1", "bogus_1"])), ADMIN),
    ("columns_f_multi_invalid_two", wp(enc(["bogus1", "bogus2"])), ADMIN),
    ("columns_f_multi_invalid_three", wp(enc(["bogus1", "bogus2", "bogus3"])), ADMIN),
    ("columns_f_empty_then_invalid", wp(enc(["", "bogus"])), ADMIN),
    ("columns_f_dup_valid", wp(enc(["subject", "subject"])), ADMIN),
    ("columns_f_empty", wp(enc([""])), ADMIN),
    ("columns_f_ha_invalid", wp(enc(["bogus"]) + "&" + ha_enc(["bogus"])), ADMIN),
    ("columns_f_two_invalid_and_ha", wp(enc(["bogus1", "bogus2"]) + "&" + ha_enc(["bogus"])), ADMIN),
    ("columns_f_invalid_and_two_ha", wp(enc(["bogus"]) + "&" + ha_enc(["bogus1", "bogus2"])), ADMIN),
    ("ha_f_empty_bracket", wp(ha_enc([""])), ADMIN),
    ("ha_f_two_empty_bracket", wp(ha_enc(["", ""])), ADMIN),
    ("ha_f_empty_then_valid", wp(ha_enc(["", "status"])), ADMIN),
    ("ha_f_valid_invalid", wp(ha_enc(["status", "bogus"])), ADMIN),
    ("ha_f_two_invalid", wp(ha_enc(["bogus1", "bogus2"])), ADMIN),
    ("ha_f_invalid_dup", wp(ha_enc(["bogus1", "bogus_1"])), ADMIN),
    ("ha_f_invalid_case", wp(ha_enc(["BogusOne"])), ADMIN),
    ("ha_f_plain_invalid", wp("highlightedAttributes=bogus"), ADMIN),
    ("ha_f_plain_empty", wp("highlightedAttributes="), ADMIN),
    ("ha_f_plain_repeat", wp("highlightedAttributes=status&highlightedAttributes=priority"), ADMIN),
    ("ha_f_bracket_then_plain", wp(ha_enc(["status"]) + "&highlightedAttributes=priority"), ADMIN),
    ("ha_f_plain_then_bracket", wp("highlightedAttributes=priority&" + ha_enc(["status"])), ADMIN),
    ("ha_f_plain_then_bracket_empty", wp("highlightedAttributes=priority&" + ha_enc([""])), ADMIN),
    ("ha_f_bracket_then_plain_empty", wp(ha_enc(["status"]) + "&highlightedAttributes="), ADMIN),
    ("ha_f_href_status", wp(ha_enc(["/api/v3/queries/columns/status"])), ADMIN),
    ("ha_f_href_bogus", wp(ha_enc(["/api/v3/queries/columns/bogus"])), ADMIN),
    ("ha_f_subject", wp(ha_enc(["subject"])), ADMIN),
    ("ha_f_due_date", wp(ha_enc(["due_date"])), ADMIN),
    ("ha_f_dueDate", wp(ha_enc(["dueDate"])), ADMIN),
    ("ha_f_upper_status", wp(ha_enc(["Status"])), ADMIN),
    ("ha_f_upper_href", wp(ha_enc(["/api/v3/queries/columns/Status"])), ADMIN),
    ("ha_f_valid", wp(ha_enc(["status"])), ADMIN),
    ("ha_f_bracket_valid_plain_invalid", wp(ha_enc(["status"]) + "&highlightedAttributes=bogus"), ADMIN),
    ("ha_f_bracket_invalid_plain_valid", wp(ha_enc(["bogus"]) + "&highlightedAttributes=status"), ADMIN),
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
manifest = {"base_url": BASE, "tag": "work_package_columns_edges", "cases": []}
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
