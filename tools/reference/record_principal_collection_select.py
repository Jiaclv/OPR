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

U = "/api/v3/users"
P = "/api/v3/principals"
G = "/api/v3/groups"
PH = "/api/v3/placeholder_users"
N = "/api/v3/notifications"
AW = "/api/v3/work_packages/5/available_watchers"
W = "/api/v3/work_packages/5/watchers"
CASES = []
def add(name, path, role="admin"):
    CASES.append((name, path, auth(role)))

# Users (manage_user required)
add("pcs_users_star", U + "?select=" + q("*"))
add("pcs_users_elems_star", U + "?select=" + q("elements/*"))
add("pcs_users_elems_fields", U + "?select=" + q("elements/id,elements/name,elements/_type,elements/email,elements/firstname,elements/lastname"))
add("pcs_users_elems_self", U + "?select=" + q("elements/self,elements/name"))
add("pcs_users_page2", U + "?pageSize=2&offset=2&select=" + q("*,elements/id,elements/name"))
add("pcs_users_total", U + "?select=total")
add("pcs_users_bare", U + "?select")
add("pcs_users_empty", U + "?select=")
add("pcs_users_invalid", U + "?select=bogus")
add("pcs_users_elems_bogus", U + "?select=" + q("elements/bogus"))
add("pcs_users_member_star", U + "?select=" + q("*"), "member")

# Principals
add("pcs_principals_star", P + "?select=" + q("*"))
add("pcs_principals_elems_star", P + "?select=" + q("elements/*"))
add("pcs_principals_elems_fields", P + "?select=" + q("elements/id,elements/name,elements/_type,elements/email"))
add("pcs_principals_elems_self", P + "?select=" + q("elements/self,elements/name"))
add("pcs_principals_page2_elems", P + "?pageSize=2&offset=2&select=" + q("elements/id,elements/name"))
add("pcs_principals_bare", P + "?select")
add("pcs_principals_total", P + "?select=total")
add("pcs_principals_empty", P + "?select=")
add("pcs_principals_invalid", P + "?select=bogus")
add("pcs_principals_elems_bogus", P + "?select=" + q("elements/bogus"))
add("pcs_principals_elems_firstname", P + "?select=" + q("elements/firstname"))
add("pcs_principals_member_elems_star", P + "?select=" + q("elements/*"), "member")
add("pcs_principals_member_elems_email", P + "?select=" + q("elements/email"), "member")
add("pcs_principals_share_elems_star", P + "?select=" + q("elements/*"), "share")
add("pcs_principals_outsider_elems_star", P + "?select=" + q("elements/*"), "outsider")

# Groups
add("pcs_groups_star", G + "?select=" + q("*"))
add("pcs_groups_elems_star", G + "?select=" + q("elements/*"))
add("pcs_groups_elems_id", G + "?select=" + q("elements/id"))
add("pcs_groups_bare", G + "?select")
add("pcs_groups_empty", G + "?select=")
add("pcs_groups_invalid", G + "?select=bogus")
add("pcs_groups_elems_bogus", G + "?select=" + q("elements/bogus"))

# Placeholder users
add("pcs_placeholder_star", PH + "?select=" + q("*"))
add("pcs_placeholder_elems_star", PH + "?select=" + q("elements/*"))
add("pcs_placeholder_elems_id", PH + "?select=" + q("elements/id"))
add("pcs_placeholder_invalid", PH + "?select=bogus")
add("pcs_placeholder_elems_bogus", PH + "?select=" + q("elements/bogus"))

# Notifications (root select works, any elements select crashes)
add("pcs_notif_star", N + "?select=" + q("*"))
add("pcs_notif_total", N + "?select=total")
add("pcs_notif_self", N + "?select=self")
add("pcs_notif_bare", N + "?select")
add("pcs_notif_empty", N + "?select=")
add("pcs_notif_invalid", N + "?select=bogus")
add("pcs_notif_elems_star", N + "?select=" + q("elements/*"))
add("pcs_notif_elems_id", N + "?select=" + q("elements/id"))
add("pcs_notif_elems_parent", N + "?select=elements")
add("pcs_notif_elems_bogus", N + "?select=" + q("elements/bogus"))

# Available watchers (User SQL representer, self path /users)
add("pcs_aw_star", AW + "?select=" + q("*"))
add("pcs_aw_elems_star", AW + "?select=" + q("elements/*"))
add("pcs_aw_elems_fields", AW + "?select=" + q("elements/id,elements/name,elements/_type,elements/email,elements/firstname,elements/lastname"))
add("pcs_aw_total_self", AW + "?select=total,self")
add("pcs_aw_bare", AW + "?select")
add("pcs_aw_empty", AW + "?select=")
add("pcs_aw_invalid", AW + "?select=bogus")
add("pcs_aw_elems_bogus", AW + "?select=" + q("elements/bogus"))
add("pcs_aw_member_star", AW + "?select=" + q("*"), "member")
add("pcs_watchers_select_ignored", W + "?select=" + q("*"))

names = [c[0] for c in CASES]
assert len(names) == len(set(names)), "duplicate case name"
assert len(names) == len({n.lower() for n in names}), "duplicate case-insensitive name"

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
manifest = {"base_url": BASE, "tag": "principal_collection_select", "cases": []}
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
