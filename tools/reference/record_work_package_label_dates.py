import hashlib, json, os, sys, urllib.parse, urllib.request, urllib.error
from concurrent.futures import ThreadPoolExecutor

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options", "allow"]
ADMIN = {"Authorization": "Bearer " + TOKENS["ref_auth_admin"]}

def enc(filters):
    raw = json.dumps(filters, separators=(",", ":"))
    return urllib.parse.quote(raw, safe="")

def f(key, op, values):
    return [{key: {"operator": op, "values": values}}]

def path(filters, base="/api/v3/work_packages", extra="pageSize=2"):
    return base + "?" + extra + "&filters=" + enc(filters)

CASES = [
    ("wp_lbl_key_label_admin", path(f("label", "=", ["1"])), ADMIN),
    ("wp_lbl_key_label_id_admin", path(f("label_id", "=", ["1"])), ADMIN),
    ("wp_lbl_eq_1_admin", path(f("label", "=", ["1"])), ADMIN),
    ("wp_lbl_eq_1_2_admin", path(f("label", "=", ["1", "2"])), ADMIN),
    ("wp_lbl_not_1_admin", path(f("label", "!", ["1"])), ADMIN),
    ("wp_lbl_any_admin", path(f("label", "*", [""])), ADMIN),
    ("wp_lbl_none_admin", path(f("label", "!*", [""])), ADMIN),
    ("wp_lbl_invalid_value_admin", path(f("label", "=", ["999"])), ADMIN),
    ("wp_lbl_invalid_text_admin", path(f("label", "=", ["abc"])), ADMIN),
    ("wp_lbl_blank_admin", path(f("label", "=", [""])), ADMIN),
    ("wp_lbl_bad_op_admin", path(f("label", "~", ["1"])), ADMIN),
    ("wp_lbl_dup_eq_admin", path(f("label", "=", ["1", "1"])), ADMIN),
    ("wp_lbl_dup_not_admin", path(f("label", "!", ["1", "1"])), ADMIN),
    ("wp_lbl_minus1_admin", path(f("label", "=", ["-1"])), ADMIN),
    ("wp_lbl_not_minus1_admin", path(f("label", "!", ["-1"])), ADMIN),
    ("wp_lbl_ws1_eq_1_admin", path(f("label", "=", ["1"]), base="/api/v3/workspaces/1/work_packages"), ADMIN),
    ("wp_di_key_camel_admin", path(f("datesInterval", "<>d", ["2026-12-14", "2026-12-18"])), ADMIN),
    ("wp_di_key_snake_admin", path(f("dates_interval", "<>d", ["2026-12-14", "2026-12-18"])), ADMIN),
    ("wp_di_range_admin", path(f("datesInterval", "<>d", ["2026-12-14", "2026-12-18"])), ADMIN),
    ("wp_di_lower_blank_500_admin", path(f("datesInterval", "<>d", ["", "2026-12-18"])), ADMIN),
    ("wp_di_upper_blank_admin", path(f("datesInterval", "<>d", ["2026-12-14", ""])), ADMIN),
    ("wp_di_both_blank_admin", path(f("datesInterval", "<>d", ["", ""])), ADMIN),
    ("wp_di_single_blank_admin", path(f("datesInterval", "<>d", [""])), ADMIN),
    ("wp_di_bad_op_eq_admin", path(f("datesInterval", "=d", ["2026-12-14"])), ADMIN),
    ("wp_di_bad_op_tilde_admin", path(f("datesInterval", "~", ["x"])), ADMIN),
    ("wp_di_invalid_from_admin", path(f("datesInterval", "<>d", ["notadate", "2026-12-18"])), ADMIN),
    ("wp_di_invalid_to_admin", path(f("datesInterval", "<>d", ["2026-12-14", "bad"])), ADMIN),
    ("wp_di_single_day_admin", path(f("datesInterval", "<>d", ["2026-12-14", "2026-12-14"])), ADMIN),
    ("wp_di_ws1_range_admin", path(f("datesInterval", "<>d", ["2026-12-14", "2026-12-18"]), base="/api/v3/workspaces/1/work_packages"), ADMIN),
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
manifest = {"base_url": BASE, "tag": "work_package_label_dates", "cases": []}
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
