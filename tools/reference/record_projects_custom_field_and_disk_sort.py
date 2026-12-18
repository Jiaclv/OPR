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

def path(filters=None, sort=None, extra="pageSize=20"):
    parts = [extra]
    if filters is not None:
        parts.append("filters=" + enc(filters))
    if sort is not None:
        parts.append("sortBy=" + urllib.parse.quote(json.dumps(sort, separators=(",", ":")), safe=""))
    return "/api/v3/projects?" + "&".join(parts)

CASES = [
    ("proj_f_avail_attr_eq_1_admin", path(f("availableProjectAttributes", "=", ["1"])), ADMIN),
    ("proj_f_avail_attr_eq_minus1_admin", path(f("availableProjectAttributes", "=", ["-1"])), ADMIN),
    ("proj_f_avail_attr_not_minus1_admin", path(f("availableProjectAttributes", "!", ["-1"])), ADMIN),
    ("proj_f_avail_attr_not_minus1_member", path(f("availableProjectAttributes", "!", ["-1"])), MEMBER),
    ("proj_f_avail_attr_eq_minus1_member", path(f("availableProjectAttributes", "=", ["-1"])), MEMBER),
    ("proj_f_avail_attr_not_1_admin", path(f("availableProjectAttributes", "!", ["1"])), ADMIN),
    ("proj_f_avail_attr_snake_eq_minus1_admin", path(f("available_project_attributes", "=", ["-1"])), ADMIN),
    ("proj_f_avail_attr_blank_admin", path(f("availableProjectAttributes", "=", [""])), ADMIN),
    ("proj_f_avail_attr_empty_admin", path(f("availableProjectAttributes", "=", [])), ADMIN),
    ("proj_f_avail_attr_dup_admin", path(f("availableProjectAttributes", "=", ["-1", "-1"])), ADMIN),
    ("proj_f_avail_attr_bad_op_tilde_admin", path(f("availableProjectAttributes", "~", ["-1"])), ADMIN),
    ("proj_f_avail_attr_invalid_abc_admin", path(f("availableProjectAttributes", "=", ["abc"])), ADMIN),
    ("proj_f_avail_cf_eq_1_admin", path(f("availableCustomFieldsProjects", "=", ["1"])), ADMIN),
    ("proj_f_avail_cf_eq_minus1_admin", path(f("availableCustomFieldsProjects", "=", ["-1"])), ADMIN),
    ("proj_f_avail_cf_not_minus1_admin", path(f("availableCustomFieldsProjects", "!", ["-1"])), ADMIN),
    ("proj_f_avail_cf_not_minus1_member", path(f("availableCustomFieldsProjects", "!", ["-1"])), MEMBER),
    ("proj_f_avail_cf_not_1_admin", path(f("availableCustomFieldsProjects", "!", ["1"])), ADMIN),
    ("proj_f_avail_cf_snake_eq_minus1_admin", path(f("available_custom_fields_projects", "=", ["-1"])), ADMIN),
    ("proj_f_avail_cf_blank_admin", path(f("availableCustomFieldsProjects", "=", [""])), ADMIN),
    ("proj_f_avail_cf_dup_admin", path(f("availableCustomFieldsProjects", "=", ["-1", "-1"])), ADMIN),
    ("proj_f_avail_cf_bad_op_star_admin", path(f("availableCustomFieldsProjects", "*", [""])), ADMIN),
    ("proj_f_avail_cf_invalid_abc_admin", path(f("availableCustomFieldsProjects", "=", ["abc"])), ADMIN),
    ("proj_f_proj_spec_eq_1_admin", path(f("projectSpecificValues", "=", ["1"])), ADMIN),
    ("proj_f_proj_spec_eq_minus1_admin", path(f("projectSpecificValues", "=", ["-1"])), ADMIN),
    ("proj_f_proj_spec_not_1_admin", path(f("projectSpecificValues", "!", ["1"])), ADMIN),
    ("proj_f_proj_spec_not_minus1_admin", path(f("projectSpecificValues", "!", ["-1"])), ADMIN),
    ("proj_f_proj_spec_bad_op_tilde_admin", path(f("projectSpecificValues", "~", ["-1"])), ADMIN),
    ("proj_f_proj_spec_eq_1_member", path(f("projectSpecificValues", "=", ["1"])), MEMBER),
    ("proj_f_proj_spec_eq_minus1_member", path(f("projectSpecificValues", "=", ["-1"])), MEMBER),
    ("proj_f_proj_spec_not_minus1_member", path(f("projectSpecificValues", "!", ["-1"])), MEMBER),
    ("proj_f_proj_spec_blank_member", path(f("projectSpecificValues", "=", [""])), MEMBER),
    ("proj_f_proj_spec_blank_admin", path(f("projectSpecificValues", "=", [""])), ADMIN),
    ("proj_f_proj_spec_snake_eq_minus1_admin", path(f("project_specific_values", "=", ["-1"])), ADMIN),
    ("proj_f_proj_spec_dup_admin", path(f("projectSpecificValues", "=", ["-1", "-1"])), ADMIN),
    ("proj_f_custom_field_1_admin", path(f("customField1", "=", ["x"])), ADMIN),
    ("proj_s_required_disk_asc_admin", path(sort=[["requiredDiskSpace", "asc"]]), ADMIN),
    ("proj_s_required_disk_desc_admin", path(sort=[["requiredDiskSpace", "desc"]]), ADMIN),
    ("proj_s_required_disk_snake_asc_admin", path(sort=[["required_disk_space", "asc"]]), ADMIN),
    ("proj_s_required_disk_bad_dir_up_admin", path(sort=[["requiredDiskSpace", "up"]]), ADMIN),
    ("proj_s_required_disk_asc_member", path(sort=[["requiredDiskSpace", "asc"]]), MEMBER),
    ("proj_s_required_disk_desc_member_of_f_admin", path(f("memberOf", "=", ["f"]), sort=[["requiredDiskSpace", "desc"]]), ADMIN),
    ("proj_s_required_disk_asc_name_desc_admin", path(sort=[["requiredDiskSpace", "asc"], ["name", "desc"]]), ADMIN),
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
manifest = {"base_url": BASE, "tag": "projects_custom_field_and_disk_sort", "cases": []}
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
