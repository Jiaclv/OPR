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
    ("proj_f_latest_activity_eq_d_16_admin", path(f("latestActivityAt", "=d", ["2026-12-16"])), ADMIN),
    ("proj_f_latest_activity_eq_d_17_admin", path(f("latestActivityAt", "=d", ["2026-12-17"])), ADMIN),
    ("proj_f_latest_activity_gt_d_16_admin", path(f("latestActivityAt", ">d", ["2026-12-16"])), ADMIN),
    ("proj_f_latest_activity_gt_d_17_admin", path(f("latestActivityAt", ">d", ["2026-12-17"])), ADMIN),
    ("proj_f_latest_activity_lt_d_16_admin", path(f("latestActivityAt", "<d", ["2026-12-16"])), ADMIN),
    ("proj_f_latest_activity_lt_d_17_admin", path(f("latestActivityAt", "<d", ["2026-12-17"])), ADMIN),
    ("proj_f_latest_activity_between_d_16_admin", path(f("latestActivityAt", "<>d", ["2026-12-16"])), ADMIN),
    ("proj_f_latest_activity_between_d_15_17_admin", path(f("latestActivityAt", "<>d", ["2026-12-15", "2026-12-17"])), ADMIN),
    ("proj_f_latest_activity_between_blank_17_admin", path(f("latestActivityAt", "<>d", ["", "2026-12-17"])), ADMIN),
    ("proj_f_latest_activity_between_15_blank_admin", path(f("latestActivityAt", "<>d", ["2026-12-15", ""])), ADMIN),
    ("proj_f_latest_activity_between_blank_blank_admin", path(f("latestActivityAt", "<>d", ["", ""])), ADMIN),
    ("proj_f_latest_activity_gt_d_blank_admin", path(f("latestActivityAt", ">d", [""])), ADMIN),
    ("proj_f_latest_activity_eq_d_bad_admin", path(f("latestActivityAt", "=d", ["bad"])), ADMIN),
    ("proj_f_latest_activity_between_valid_plus_bad_admin", path(f("latestActivityAt", "<>d", ["2026-12-15", "bad"])), ADMIN),
    ("proj_f_latest_activity_bad_op_eq_admin", path(f("latestActivityAt", "=", ["2026-12-16"])), ADMIN),
    ("proj_f_latest_activity_bad_op_tilde_admin", path(f("latestActivityAt", "~", ["2026-12-16"])), ADMIN),
    ("proj_f_latest_activity_snake_eq_d_16_admin", path(f("latest_activity_at", "=d", ["2026-12-16"])), ADMIN),
    ("proj_f_latest_activity_eq_d_16_member", path(f("latestActivityAt", "=d", ["2026-12-16"])), MEMBER),
    ("proj_f_latest_activity_eq_d_17_member", path(f("latestActivityAt", "=d", ["2026-12-17"])), MEMBER),
    ("proj_f_latest_activity_combo_member_of_f_admin", path([{"memberOf": {"operator": "=", "values": ["f"]}}, {"latestActivityAt": {"operator": "=d", "values": ["2026-12-16"]}}]), ADMIN),
    ("proj_f_latest_activity_combo_created_at_admin", path([{"latestActivityAt": {"operator": ">d", "values": ["2026-12-16"]}}, {"createdAt": {"operator": "=d", "values": ["2026-12-16"]}}]), ADMIN),
    ("proj_s_latest_activity_asc_admin", path(sort=[["latestActivityAt", "asc"]]), ADMIN),
    ("proj_s_latest_activity_desc_admin", path(sort=[["latestActivityAt", "desc"]]), ADMIN),
    ("proj_s_latest_activity_snake_asc_admin", path(sort=[["latest_activity_at", "asc"]]), ADMIN),
    ("proj_s_latest_activity_desc_member_of_f_admin", path(f("memberOf", "=", ["f"]), sort=[["latestActivityAt", "desc"]]), ADMIN),
    ("proj_s_latest_activity_asc_member_of_f_admin", path(f("memberOf", "=", ["f"]), sort=[["latestActivityAt", "asc"]]), ADMIN),
    ("proj_s_latest_activity_desc_member_admin", path(sort=[["latestActivityAt", "desc"]]), MEMBER),
    ("proj_s_latest_activity_desc_filter_gt_d_16_admin", path(f("latestActivityAt", ">d", ["2026-12-16"]), sort=[["latestActivityAt", "desc"]]), ADMIN),
    ("proj_s_latest_activity_asc_filter_gt_d_16_admin", path(f("latestActivityAt", ">d", ["2026-12-16"]), sort=[["latestActivityAt", "asc"]]), ADMIN),
    ("proj_s_latest_activity_desc_name_desc_admin", path(sort=[["latestActivityAt", "desc"], ["name", "desc"]]), ADMIN),
    ("proj_s_bad_dir_latest_activity_up_admin", path(sort=[["latestActivityAt", "up"]]), ADMIN),
    ("proj_s_bad_dir_latest_activity_snake_up_admin", path(sort=[["latest_activity_at", "up"]]), ADMIN),
    ("proj_s_bad_key_latest_activity_admin", path(sort=[["latestActivity", "asc"]]), ADMIN),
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
manifest = {"base_url": BASE, "tag": "projects_latest_activity", "cases": []}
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
