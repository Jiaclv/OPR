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
    ("wp_watch_key_watcher_admin", path(f("watcher", "=", ["4"])), ADMIN),
    ("wp_watch_key_watcher_id_admin", path(f("watcher_id", "=", ["4"])), ADMIN),
    ("wp_watch_eq_4_admin", path(f("watcher", "=", ["4"])), ADMIN),
    ("wp_watch_eq_me_admin", path(f("watcher", "=", ["me"])), ADMIN),
    ("wp_watch_not_4_admin", path(f("watcher", "!", ["4"])), ADMIN),
    ("wp_watch_not_me_admin", path(f("watcher", "!", ["me"])), ADMIN),
    ("wp_watch_any_invalid_admin", path(f("watcher", "*", [""])), ADMIN),
    ("wp_watch_none_invalid_admin", path(f("watcher", "!*", [""])), ADMIN),
    ("wp_watch_tilde_invalid_admin", path(f("watcher", "~", ["4"])), ADMIN),
    ("wp_watch_invalid_value_admin", path(f("watcher", "=", ["999"])), ADMIN),
    ("wp_watch_invalid_text_admin", path(f("watcher", "=", ["abc"])), ADMIN),
    ("wp_watch_blank_admin", path(f("watcher", "=", [""])), ADMIN),
    ("wp_watch_dup_admin", path(f("watcher", "=", ["4", "4"])), ADMIN),
    ("wp_watch_multi_admin", path(f("watcher", "=", ["4", "5"])), ADMIN),
    ("wp_watch_ws1_eq_4_admin", path(f("watcher", "=", ["4"]), base="/api/v3/workspaces/1/work_packages"), ADMIN),
    ("wp_watch_ws1_not_4_admin", path(f("watcher", "!", ["4"]), base="/api/v3/workspaces/1/work_packages"), ADMIN),
    ("wp_watch_ws3_eq_5_admin", path(f("watcher", "=", ["5"]), base="/api/v3/workspaces/3/work_packages"), ADMIN),
    ("wp_watch_member_eq_me", path(f("watcher", "=", ["me"])), MEMBER),
    ("wp_watch_member_not_me", path(f("watcher", "!", ["me"])), MEMBER),
    ("wp_watch_member_5_invalid", path(f("watcher", "=", ["5"])), MEMBER),
    ("wp_watch_member_4_invalid", path(f("watcher", "=", ["4"])), MEMBER),
    ("wp_watch_member_999_invalid", path(f("watcher", "=", ["999"])), MEMBER),
    ("wp_watch_ws3_member_eq_me", path(f("watcher", "=", ["me"]), base="/api/v3/workspaces/3/work_packages"), MEMBER),
    ("wp_watch_ws3_member_5_invalid", path(f("watcher", "=", ["5"]), base="/api/v3/workspaces/3/work_packages"), MEMBER),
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
manifest = {"base_url": BASE, "tag": "work_package_watcher_filter", "cases": []}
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
