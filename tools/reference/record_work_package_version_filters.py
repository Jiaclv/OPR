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
    ("wp_ver_tv_key_targetVersion_admin", path(f("targetVersion", "=", ["1"])), ADMIN),
    ("wp_ver_tv_key_target_version_admin", path(f("target_version", "=", ["1"])), ADMIN),
    ("wp_ver_tv_key_target_version_id_admin", path(f("target_version_id", "=", ["1"])), ADMIN),
    ("wp_ver_tv_key_version_admin", path(f("version", "=", ["1"])), ADMIN),
    ("wp_ver_tv_key_version_id_admin", path(f("version_id", "=", ["1"])), ADMIN),
    ("wp_ver_tv_eq_1_admin", path(f("targetVersion", "=", ["1"])), ADMIN),
    ("wp_ver_tv_eq_multi_admin", path(f("targetVersion", "=", ["1", "2"])), ADMIN),
    ("wp_ver_tv_not_1_admin", path(f("targetVersion", "!", ["1"])), ADMIN),
    ("wp_ver_tv_any_admin", path(f("targetVersion", "*", [""])), ADMIN),
    ("wp_ver_tv_none_admin", path(f("targetVersion", "!*", [""])), ADMIN),
    ("wp_ver_tv_open_admin", path(f("targetVersion", "o", [""])), ADMIN),
    ("wp_ver_tv_closed_admin", path(f("targetVersion", "c", [""])), ADMIN),
    ("wp_ver_tv_locked_admin", path(f("targetVersion", "l", [""])), ADMIN),
    ("wp_ver_tv_bad_op_admin", path(f("targetVersion", "~", ["1"])), ADMIN),
    ("wp_ver_tv_invalid_value_admin", path(f("targetVersion", "=", ["999"])), ADMIN),
    ("wp_ver_tv_invalid_text_admin", path(f("targetVersion", "=", ["abc"])), ADMIN),
    ("wp_ver_tv_blank_admin", path(f("targetVersion", "=", [""])), ADMIN),
    ("wp_ver_tv_duplicate_admin", path(f("targetVersion", "=", ["1", "1"])), ADMIN),
    ("wp_ver_tv_minus1_admin", path(f("targetVersion", "=", ["-1"])), ADMIN),
    ("wp_ver_tv_open_values_admin", path(f("targetVersion", "o", ["1"])), ADMIN),
    ("wp_ver_tv_ws2_eq_1_admin", path(f("targetVersion", "=", ["1"]), base="/api/v3/workspaces/2/work_packages"), ADMIN),
    ("wp_ver_tv_ws2_any_admin", path(f("targetVersion", "*", [""]), base="/api/v3/workspaces/2/work_packages"), ADMIN),
    ("wp_ver_tv_ws1_invalid_1_admin", path(f("targetVersion", "=", ["1"]), base="/api/v3/workspaces/1/work_packages"), ADMIN),
    ("wp_ver_tv_member_invalid_1", path(f("targetVersion", "=", ["1"])), MEMBER),
    ("wp_ver_obs_key_observedInVersion_admin", path(f("observedInVersion", "=", ["1"])), ADMIN),
    ("wp_ver_obs_key_snake_admin", path(f("observed_in_version", "=", ["1"])), ADMIN),
    ("wp_ver_obs_eq_1_admin", path(f("observedInVersion", "=", ["1"])), ADMIN),
    ("wp_ver_obs_eq_multi_admin", path(f("observedInVersion", "=", ["1", "2"])), ADMIN),
    ("wp_ver_obs_not_1_admin", path(f("observedInVersion", "!", ["1"])), ADMIN),
    ("wp_ver_obs_any_admin", path(f("observedInVersion", "*", [""])), ADMIN),
    ("wp_ver_obs_none_admin", path(f("observedInVersion", "!*", [""])), ADMIN),
    ("wp_ver_obs_open_admin", path(f("observedInVersion", "o", [""])), ADMIN),
    ("wp_ver_obs_closed_admin", path(f("observedInVersion", "c", [""])), ADMIN),
    ("wp_ver_obs_locked_admin", path(f("observedInVersion", "l", [""])), ADMIN),
    ("wp_ver_obs_bad_op_admin", path(f("observedInVersion", "~", ["1"])), ADMIN),
    ("wp_ver_obs_invalid_value_admin", path(f("observedInVersion", "=", ["999"])), ADMIN),
    ("wp_ver_obs_blank_admin", path(f("observedInVersion", "=", [""])), ADMIN),
    ("wp_ver_obs_duplicate_admin", path(f("observedInVersion", "=", ["1", "1"])), ADMIN),
    ("wp_ver_obs_ws2_eq_1_admin", path(f("observedInVersion", "=", ["1"]), base="/api/v3/workspaces/2/work_packages"), ADMIN),
    ("wp_ver_obs_member_invalid_1", path(f("observedInVersion", "=", ["1"])), MEMBER),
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
manifest = {"base_url": BASE, "tag": "work_package_version_filters", "cases": []}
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
