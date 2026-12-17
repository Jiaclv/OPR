import hashlib, json, os, sys, urllib.parse, urllib.request, urllib.error
from concurrent.futures import ThreadPoolExecutor

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options", "allow"]

def bearer(name):
    return {"Authorization": "Bearer " + TOKENS[name]}

ADMIN = bearer("ref_auth_admin")
MEMBER = bearer("ref_auth_member")

def enc(filters):
    raw = json.dumps(filters, separators=(",", ":"))
    return urllib.parse.quote(raw, safe="")

def f(key, op, values):
    return [{key: {"operator": op, "values": values}}]

def path(filters, base="/api/v3/work_packages", extra="pageSize=2"):
    return base + "?" + extra + "&filters=" + enc(filters)

CASES = [
    ("wp_num_pd_eq_admin", path(f("percentageDone", "=", ["50"])), ADMIN),
    ("wp_num_pd_ge_admin", path(f("percentageDone", ">=", ["50"])), ADMIN),
    ("wp_num_pd_le_admin", path(f("percentageDone", "<=", ["0"])), ADMIN),
    ("wp_num_pd_not_admin", path(f("percentageDone", "!", ["0"])), ADMIN),
    ("wp_num_pd_any_admin", path(f("percentageDone", "*", [""])), ADMIN),
    ("wp_num_pd_none_admin", path(f("percentageDone", "!*", [""])), ADMIN),
    ("wp_num_pd_alias_doneRatio_admin", path(f("doneRatio", "=", ["50"])), ADMIN),
    ("wp_num_pd_alias_done_ratio_admin", path(f("done_ratio", "=", ["50"])), ADMIN),
    ("wp_num_pd_multi_eq_admin", path(f("percentageDone", "=", ["0", "50"])), ADMIN),
    ("wp_num_pd_invalid_value_admin", path(f("percentageDone", "=", ["abc"])), ADMIN),
    ("wp_num_pd_blank_admin", path(f("percentageDone", "=", [""])), ADMIN),
    ("wp_num_pd_decimal_admin", path(f("percentageDone", "=", ["50.5"])), ADMIN),
    ("wp_num_pd_invalid_operator_admin", path(f("percentageDone", ">", ["50"])), ADMIN),
    ("wp_num_pd_any_member", path(f("percentageDone", "*", [""])), MEMBER),
    ("wp_num_est_eq_admin", path(f("estimatedTime", "=", ["8"])), ADMIN),
    ("wp_num_est_ge_admin", path(f("estimatedTime", ">=", ["16"])), ADMIN),
    ("wp_num_est_le_admin", path(f("estimatedTime", "<=", ["8"])), ADMIN),
    ("wp_num_est_not_admin", path(f("estimatedTime", "!", ["8"])), ADMIN),
    ("wp_num_est_any_admin", path(f("estimatedTime", "*", [""])), ADMIN),
    ("wp_num_est_none_admin", path(f("estimatedTime", "!*", [""])), ADMIN),
    ("wp_num_est_alias_estimatedHours_admin", path(f("estimatedHours", "=", ["8"])), ADMIN),
    ("wp_num_est_alias_estimated_hours_admin", path(f("estimated_hours", "=", ["8"])), ADMIN),
    ("wp_num_est_alias_estimated_time_admin", path(f("estimated_time", "=", ["8"])), ADMIN),
    ("wp_num_est_invalid_value_admin", path(f("estimatedTime", "=", ["abc"])), ADMIN),
    ("wp_num_est_blank_admin", path(f("estimatedTime", "=", [""])), ADMIN),
    ("wp_num_est_invalid_operator_admin", path(f("estimatedTime", ">", ["8"])), ADMIN),
    ("wp_num_est_ge_ws1_admin", path(f("estimatedTime", ">=", ["8"]), base="/api/v3/workspaces/1/work_packages"), ADMIN),
    ("wp_num_dur_eq_admin", path(f("duration", "=", ["1"])), ADMIN),
    ("wp_num_dur_not_admin", path(f("duration", "!", ["1"])), ADMIN),
    ("wp_num_dur_ge_admin", path(f("duration", ">=", ["10"])), ADMIN),
    ("wp_num_dur_le_admin", path(f("duration", "<=", ["1"])), ADMIN),
    ("wp_num_dur_any_admin", path(f("duration", "*", [""])), ADMIN),
    ("wp_num_dur_none_admin", path(f("duration", "!*", [""])), ADMIN),
    ("wp_num_dur_invalid_value_admin", path(f("duration", "=", ["abc"])), ADMIN),
    ("wp_num_dur_blank_admin", path(f("duration", "=", [""])), ADMIN),
    ("wp_num_dur_invalid_operator_admin", path(f("duration", ">", ["1"])), ADMIN),
    ("wp_num_dur_eq_ws1_admin", path(f("duration", "=", ["1"]), base="/api/v3/workspaces/1/work_packages"), ADMIN),
    ("wp_num_dur_any_member", path(f("duration", "*", [""])), MEMBER),
    ("wp_num_ms_eq_true_admin", path(f("isMilestone", "=", ["t"])), ADMIN),
    ("wp_num_ms_eq_false_admin", path(f("isMilestone", "=", ["f"])), ADMIN),
    ("wp_num_ms_not_true_admin", path(f("isMilestone", "!", ["t"])), ADMIN),
    ("wp_num_ms_not_false_admin", path(f("isMilestone", "!", ["f"])), ADMIN),
    ("wp_num_ms_alias_snake_admin", path(f("is_milestone", "=", ["t"])), ADMIN),
    ("wp_num_ms_invalid_value_admin", path(f("isMilestone", "=", ["yes"])), ADMIN),
    ("wp_num_ms_blank_admin", path(f("isMilestone", "=", [""])), ADMIN),
    ("wp_num_ms_two_values_admin", path(f("isMilestone", "=", ["t", "f"])), ADMIN),
    ("wp_num_ms_invalid_operator_any_admin", path(f("isMilestone", "*", [""])), ADMIN),
    ("wp_num_ms_invalid_operator_tilde_admin", path(f("isMilestone", "~", ["t"])), ADMIN),
    ("wp_num_combo_ws1_admin", path([{"assignee": {"operator": "=", "values": ["4"]}}, {"percentageDone": {"operator": "*", "values": [""]}}], base="/api/v3/workspaces/1/work_packages"), ADMIN),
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
manifest = {"base_url": BASE, "tag": "work_package_numeric_filters", "cases": []}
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
