import hashlib, json, os, sys, urllib.parse, urllib.request, urllib.error
from concurrent.futures import ThreadPoolExecutor

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options", "allow"]
ADMIN = {"Authorization": "Bearer " + TOKENS["ref_auth_admin"]}
MEMBER = {"Authorization": "Bearer " + TOKENS["ref_auth_member"]}
OUTSIDER = {"Authorization": "Bearer " + TOKENS["ref_auth_outsider"]}
SHARE = {"Authorization": "Bearer " + TOKENS["ref_auth_share"]}
EXPIRED = {"Authorization": "Bearer " + TOKENS["ref_auth_expired"]}
DELETED = {"Authorization": "Bearer " + TOKENS["ref_auth_deleted"]}
LOCKED = {"Authorization": "Bearer " + TOKENS["ref_auth_locked"]}
INVALID = {"Authorization": "Bearer invalid-token-value"}

CASES = []
def add(name, p, headers=ADMIN):
    CASES.append((name, p, headers))

base_open = "/api/v3/recurring_meetings/1/occurrences/open"
base_cancelled = "/api/v3/recurring_meetings/1/occurrences/cancelled"
add("mo_open_admin", base_open)
add("mo_cancelled_admin", base_cancelled)
add("mo_open_member", base_open, MEMBER)
add("mo_cancelled_member", base_cancelled, MEMBER)
add("mo_open_outsider", base_open, OUTSIDER)
add("mo_cancelled_outsider", base_cancelled, OUTSIDER)
add("mo_open_share", base_open, SHARE)
add("mo_open_anonymous", base_open, {})
add("mo_cancelled_anonymous", base_cancelled, {})
add("mo_open_expired", base_open, EXPIRED)
add("mo_cancelled_expired", base_cancelled, EXPIRED)
add("mo_open_deleted", base_open, DELETED)
add("mo_open_locked", base_open, LOCKED)
add("mo_open_invalid_token", base_open, INVALID)
add("mo_cancelled_invalid_token", base_cancelled, INVALID)

for tag, base in [("open", base_open), ("cancelled", base_cancelled)]:
    add("mo_" + tag + "_missing_admin", "/api/v3/recurring_meetings/999/occurrences/" + tag)
    add("mo_" + tag + "_missing_anon", "/api/v3/recurring_meetings/999/occurrences/" + tag, {})
    add("mo_" + tag + "_missing_member", "/api/v3/recurring_meetings/999/occurrences/" + tag, MEMBER)
    add("mo_" + tag + "_zero", "/api/v3/recurring_meetings/0/occurrences/" + tag)
    add("mo_" + tag + "_neg1", "/api/v3/recurring_meetings/-1/occurrences/" + tag)
    add("mo_" + tag + "_abc_admin", "/api/v3/recurring_meetings/abc/occurrences/" + tag)
    add("mo_" + tag + "_abc_anon", "/api/v3/recurring_meetings/abc/occurrences/" + tag, {})
    add("mo_" + tag + "_abc_member", "/api/v3/recurring_meetings/abc/occurrences/" + tag, MEMBER)
    add("mo_" + tag + "_float", "/api/v3/recurring_meetings/1.0/occurrences/" + tag)
    add("mo_" + tag + "_leading_zero", "/api/v3/recurring_meetings/001/occurrences/" + tag)
    add("mo_" + tag + "_plus1", "/api/v3/recurring_meetings/+1/occurrences/" + tag)
    add("mo_" + tag + "_trailing_slash", base + "/")
    add("mo_" + tag + "_page_ignored", base + "?pageSize=2&offset=2")
    add("mo_" + tag + "_limit_ignored", base + "?limit=abc")
    add("mo_" + tag + "_filters_ignored", base + "?filters=abc&sortBy=xyz")

add("mo_bad_action_admin", "/api/v3/recurring_meetings/1/occurrences/bogus", ADMIN)
add("mo_bad_action_member", "/api/v3/recurring_meetings/1/occurrences/bogus", MEMBER)
add("mo_bad_action_anon", "/api/v3/recurring_meetings/1/occurrences/bogus", {})
add("mo_occurrences_root_admin", "/api/v3/recurring_meetings/1/occurrences", ADMIN)
add("mo_occurrences_root_slash_admin", "/api/v3/recurring_meetings/1/occurrences/", ADMIN)
add("mo_occurrences_open_extra_admin", "/api/v3/recurring_meetings/1/occurrences/open/extra", ADMIN)
add("mo_recurring_abc_admin", "/api/v3/recurring_meetings/abc", ADMIN)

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
manifest = {"base_url": BASE, "tag": "meeting_occurrence_subresources", "cases": []}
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
