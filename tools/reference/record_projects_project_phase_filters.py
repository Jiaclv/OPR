import hashlib, json, os, sys, urllib.parse, urllib.request, urllib.error
from concurrent.futures import ThreadPoolExecutor

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options", "allow"]
ADMIN = {"Authorization": "Bearer " + TOKENS["ref_auth_admin"]}
MEMBER = {"Authorization": "Bearer " + TOKENS["ref_auth_member"]}
SHARE = {"Authorization": "Bearer " + TOKENS["ref_auth_share"]}

def enc(filters):
    raw = json.dumps(filters, separators=(",", ":"))
    return urllib.parse.quote(raw, safe="")

def f(key, op, values):
    return [{key: {"operator": op, "values": values}}]

def path(filters, sort=None, extra="pageSize=20"):
    parts = [extra, "filters=" + enc(filters)]
    if sort is not None:
        parts.append("sortBy=" + urllib.parse.quote(json.dumps(sort, separators=(",", ":")), safe=""))
    return "/api/v3/projects?" + "&".join(parts)

CASES = [
    ("proj_f_phase_any_snake_eq_d_16_admin", path(f("project_phase_any", "=d", ["2026-12-16"])), ADMIN),
    ("proj_f_phase_any_camel_eq_d_16_admin", path(f("projectPhaseAny", "=d", ["2026-12-16"])), ADMIN),
    ("proj_f_phase_any_eq_d_17_admin", path(f("projectPhaseAny", "=d", ["2027-01-13"])), ADMIN),
    ("proj_f_phase_any_eq_d_12_admin", path(f("projectPhaseAny", "=d", ["2027-01-12"])), ADMIN),
    ("proj_f_phase_any_eq_d_outside_admin", path(f("projectPhaseAny", "=d", ["2025-01-01"])), ADMIN),
    ("proj_f_phase_any_between_admin", path(f("projectPhaseAny", "<>d", ["2026-12-15", "2027-01-15"])), ADMIN),
    ("proj_f_phase_any_between_blank_start_admin", path(f("projectPhaseAny", "<>d", ["", "2027-01-15"])), ADMIN),
    ("proj_f_phase_any_between_blank_end_admin", path(f("projectPhaseAny", "<>d", ["2027-01-01", ""])), ADMIN),
    ("proj_f_phase_any_between_tight_admin", path(f("projectPhaseAny", "<>d", ["2027-01-01", "2027-01-10"])), ADMIN),
    ("proj_f_phase_any_between_single_day_admin", path(f("projectPhaseAny", "<>d", ["2027-01-13"])), ADMIN),
    ("proj_f_phase_any_none_admin", path(f("projectPhaseAny", "!*", [""])), ADMIN),
    ("proj_f_phase_any_bad_date_admin", path(f("projectPhaseAny", "=d", ["bad"])), ADMIN),
    ("proj_f_phase_any_bad_date_13_40_admin", path(f("projectPhaseAny", "=d", ["2026-13-40"])), ADMIN),
    ("proj_f_phase_any_bad_date_blank_admin", path(f("projectPhaseAny", "=d", ["bad", ""])), ADMIN),
    ("proj_f_phase_any_bad_op_gt_admin", path(f("projectPhaseAny", ">d", ["2026-12-16"])), ADMIN),
    ("proj_f_phase_any_bad_op_tilde_admin", path(f("projectPhaseAny", "~", ["2026-12-16"])), ADMIN),
    ("proj_f_phase_any_blank_admin", path(f("projectPhaseAny", "=d", [""])), ADMIN),
    ("proj_f_phase_any_empty_values_admin", path(f("projectPhaseAny", "=d", [])), ADMIN),
    ("proj_f_phase_any_between_blank_blank_admin", path(f("projectPhaseAny", "<>d", ["", ""])), ADMIN),
    ("proj_f_phase_any_eq_d_16_member", path(f("projectPhaseAny", "=d", ["2026-12-16"])), MEMBER),
    ("proj_f_phase_any_eq_d_16_share", path(f("projectPhaseAny", "=d", ["2026-12-16"])), SHARE),
    ("proj_f_phase_any_eq_d_16_sort_name_desc_admin", path(f("projectPhaseAny", "=d", ["2026-12-16"]), sort=[["name", "desc"]]), ADMIN),
    ("proj_f_phase_1_snake_eq_d_16_admin", path(f("project_phase_1", "=d", ["2026-12-16"])), ADMIN),
    ("proj_f_phase_1_camel_eq_d_16_admin", path(f("projectPhase1", "=d", ["2026-12-16"])), ADMIN),
    ("proj_f_phase_1_eq_d_last_admin", path(f("projectPhase1", "=d", ["2027-01-12"])), ADMIN),
    ("proj_f_phase_1_eq_d_after_admin", path(f("projectPhase1", "=d", ["2027-01-13"])), ADMIN),
    ("proj_f_phase_2_eq_d_13_admin", path(f("projectPhase2", "=d", ["2027-01-13"])), ADMIN),
    ("proj_f_phase_2_eq_d_12_admin", path(f("projectPhase2", "=d", ["2027-01-12"])), ADMIN),
    ("proj_f_phase_1_between_admin", path(f("projectPhase1", "<>d", ["2026-12-15", "2027-01-15"])), ADMIN),
    ("proj_f_phase_2_between_admin", path(f("projectPhase2", "<>d", ["2026-12-15", "2027-01-15"])), ADMIN),
    ("proj_f_phase_1_between_blank_end_admin", path(f("projectPhase1", "<>d", ["2027-01-01", ""])), ADMIN),
    ("proj_f_phase_1_none_admin", path(f("projectPhase1", "!*", [""])), ADMIN),
    ("proj_f_phase_1_bad_date_admin", path(f("projectPhase1", "=d", ["bad"])), ADMIN),
    ("proj_f_phase_2_bad_op_gt_admin", path(f("projectPhase2", ">d", ["2027-01-13"])), ADMIN),
    ("proj_f_phase_2_blank_admin", path(f("projectPhase2", "=d", [""])), ADMIN),
    ("proj_f_phase_999_admin", path(f("project_phase_999", "=d", ["2026-12-16"])), ADMIN),
    ("proj_f_phase_0_admin", path(f("project_phase_0", "=d", ["2026-12-16"])), ADMIN),
    ("proj_f_phase_any_combo_parent_none_admin", path([{"projectPhaseAny": {"operator": "=d", "values": ["2026-12-16"]}}, {"parent": {"operator": "!*", "values": [""]}}]), ADMIN),
    ("proj_f_phase_1_combo_name_filter_admin", path([{"projectPhase1": {"operator": "=d", "values": ["2026-12-16"]}}, {"name": {"operator": "~", "values": ["demo"]}}]), ADMIN),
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
manifest = {"base_url": BASE, "tag": "projects_project_phase_filters", "cases": []}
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
