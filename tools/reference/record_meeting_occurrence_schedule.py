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

UP = "/api/v3/recurring_meetings/1/occurrences/upcoming"
PAST = "/api/v3/recurring_meetings/1/occurrences/past"

# upcoming validation / id / auth error paths (valid upcoming response depends on current time)
for name, p, h in [
    ("ms_upcoming_limit_bad", UP + "?limit=abc", ADMIN),
    ("ms_upcoming_limit_float", UP + "?limit=1.0", ADMIN),
    ("ms_upcoming_limit_hex", UP + "?limit=0x2", ADMIN),
    ("ms_upcoming_limit_arr", UP + "?limit[]=1", ADMIN),
    ("ms_upcoming_limit_arr_empty", UP + "?limit[]=", ADMIN),
    ("ms_upcoming_limit_neg", UP + "?limit=-1", ADMIN),
    ("ms_upcoming_limit_neg5", UP + "?limit=-5", ADMIN),
    ("ms_upcoming_limit_neg_member", UP + "?limit=-1", MEMBER),
    ("ms_upcoming_limit_neg_anon", UP + "?limit=-1", {}),
    ("ms_upcoming_limit_bad_missing_admin", "/api/v3/recurring_meetings/999/occurrences/upcoming?limit=abc", ADMIN),
    ("ms_upcoming_limit_bad_missing_anon", "/api/v3/recurring_meetings/999/occurrences/upcoming?limit=abc", {}),
    ("ms_upcoming_limit_bad_member", UP + "?limit=abc", MEMBER),
    ("ms_upcoming_limit_bad_anon", UP + "?limit=abc", {}),
    ("ms_upcoming_limit_dup_last_bad", UP + "?limit=5&limit=abc", ADMIN),
    ("ms_upcoming_limit_dup_last_neg", UP + "?limit=abc&limit=-1", ADMIN),
    ("ms_upcoming_limit_arr_then_bad", UP + "?limit[]=1&limit=abc", ADMIN),
    ("ms_upcoming_limit_bad_then_arr", UP + "?limit=abc&limit[]=1", ADMIN),
    ("ms_upcoming_abc_admin", "/api/v3/recurring_meetings/abc/occurrences/upcoming", ADMIN),
    ("ms_upcoming_abc_anon", "/api/v3/recurring_meetings/abc/occurrences/upcoming", {}),
    ("ms_upcoming_abc_member", "/api/v3/recurring_meetings/abc/occurrences/upcoming", MEMBER),
    ("ms_upcoming_abc_limit_abc_admin", "/api/v3/recurring_meetings/abc/occurrences/upcoming?limit=abc", ADMIN),
    ("ms_upcoming_abc_limit_abc_anon", "/api/v3/recurring_meetings/abc/occurrences/upcoming?limit=abc", {}),
    ("ms_upcoming_dot_admin", "/api/v3/recurring_meetings/1.0/occurrences/upcoming", ADMIN),
    ("ms_upcoming_dot_anon", "/api/v3/recurring_meetings/1.0/occurrences/upcoming", {}),
    ("ms_upcoming_dot_member", "/api/v3/recurring_meetings/1.0/occurrences/upcoming", MEMBER),
    ("ms_upcoming_1_0_admin", "/api/v3/recurring_meetings/1_0/occurrences/upcoming", ADMIN),
    ("ms_upcoming_leading_zero_neg", "/api/v3/recurring_meetings/001/occurrences/upcoming?limit=-1", ADMIN),
    ("ms_upcoming_plus1_neg", "/api/v3/recurring_meetings/+1/occurrences/upcoming?limit=-1", ADMIN),
    ("ms_upcoming_leading_zero_badlimit", "/api/v3/recurring_meetings/001/occurrences/upcoming?limit=abc", ADMIN),
    ("ms_upcoming_trailing_neg", UP + "/?limit=-1", ADMIN),
    ("ms_upcoming_trailing_badlimit", UP + "/?limit=abc", ADMIN),
    ("ms_upcoming_missing_admin", "/api/v3/recurring_meetings/999/occurrences/upcoming", ADMIN),
    ("ms_upcoming_missing_member", "/api/v3/recurring_meetings/999/occurrences/upcoming", MEMBER),
    ("ms_upcoming_missing_anon", "/api/v3/recurring_meetings/999/occurrences/upcoming", {}),
    ("ms_upcoming_missing_neg", "/api/v3/recurring_meetings/999/occurrences/upcoming?limit=-1", ADMIN),
    ("ms_upcoming_member", UP, MEMBER),
    ("ms_upcoming_outsider", UP, OUTSIDER),
    ("ms_upcoming_share", UP, SHARE),
    ("ms_upcoming_anon", UP, {}),
    ("ms_upcoming_expired", UP, EXPIRED),
    ("ms_upcoming_deleted", UP, DELETED),
    ("ms_upcoming_locked", UP, LOCKED),
    ("ms_upcoming_invalid_token", UP, INVALID),
]:
    add(name, p, h)

# past has no query params; valid past response depends on current time
for name, p, h in [
    ("ms_past_member", PAST, MEMBER),
    ("ms_past_outsider", PAST, OUTSIDER),
    ("ms_past_share", PAST, SHARE),
    ("ms_past_anon", PAST, {}),
    ("ms_past_expired", PAST, EXPIRED),
    ("ms_past_deleted", PAST, DELETED),
    ("ms_past_locked", PAST, LOCKED),
    ("ms_past_invalid_token", PAST, INVALID),
    ("ms_past_missing_admin", "/api/v3/recurring_meetings/999/occurrences/past", ADMIN),
    ("ms_past_missing_anon", "/api/v3/recurring_meetings/999/occurrences/past", {}),
    ("ms_past_missing_member", "/api/v3/recurring_meetings/999/occurrences/past", MEMBER),
    ("ms_past_missing_badlimit_ignored", "/api/v3/recurring_meetings/999/occurrences/past?limit=abc", ADMIN),
    ("ms_past_abc_admin", "/api/v3/recurring_meetings/abc/occurrences/past", ADMIN),
    ("ms_past_abc_anon", "/api/v3/recurring_meetings/abc/occurrences/past", {}),
    ("ms_past_abc_member", "/api/v3/recurring_meetings/abc/occurrences/past", MEMBER),
    ("ms_past_trailing_abc", "/api/v3/recurring_meetings/abc/occurrences/past/", ADMIN),
    ("ms_past_dot_admin", "/api/v3/recurring_meetings/1.0/occurrences/past", ADMIN),
    ("ms_past_dot_anon", "/api/v3/recurring_meetings/1.0/occurrences/past", {}),
    ("ms_past_dot_member", "/api/v3/recurring_meetings/1.0/occurrences/past", MEMBER),
    ("ms_past_zero_admin", "/api/v3/recurring_meetings/0/occurrences/past", ADMIN),
    ("ms_past_neg1_admin", "/api/v3/recurring_meetings/-1/occurrences/past", ADMIN),
]:
    add(name, p, h)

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
manifest = {"base_url": BASE, "tag": "meeting_occurrence_schedule", "cases": []}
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
