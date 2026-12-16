
import base64, hashlib, json, os, sys, urllib.request, urllib.error

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options"]

def basic(u, p):
    return {"Authorization": "Basic " + base64.b64encode((u + ":" + p).encode()).decode()}

def bearer(tok):
    return {"Authorization": "Bearer " + tok}

PRE_CASES = [
    ("S04_valid_admin_basic", "/api/v3/statuses", basic("apikey", TOKENS["ref_auth_admin"])),
    ("S04_valid_admin_bearer", "/api/v3/statuses", bearer(TOKENS["ref_auth_admin"])),
    ("S04_valid_member_basic", "/api/v3/statuses", basic("apikey", TOKENS["ref_auth_member"])),
    ("S04_valid_member_bearer", "/api/v3/statuses", bearer(TOKENS["ref_auth_member"])),
    ("S04_valid_member_lowercase_bearer", "/api/v3/statuses", {"Authorization": "bearer " + TOKENS["ref_auth_member"]}),
    ("S04_valid_share_bearer", "/api/v3/statuses", bearer(TOKENS["ref_auth_share"])),
    ("S04_valid_outsider_bearer", "/api/v3/statuses", bearer(TOKENS["ref_auth_outsider"])),
    ("S04_basic_oauth2_prefix", "/api/v3/statuses", basic("oauth2", TOKENS["ref_auth_admin"])),
    ("S04_basic_userpass", "/api/v3/statuses", basic("ref_member", "RefPass_member_2026!")),
    ("S04_basic_invalid_token", "/api/v3/statuses", basic("apikey", "opapi-invalid")),
    ("S04_bearer_invalid_token", "/api/v3/statuses", bearer("opapi-invalid")),
    ("S04_bearer_empty", "/api/v3/statuses", {"Authorization": "Bearer "}),
    ("S04_basic_malformed", "/api/v3/statuses", {"Authorization": "Basic !!!notbase64"}),
    ("S04_digest_scheme", "/api/v3/statuses", {"Authorization": "Digest foo"}),
    ("S04_anonymous_no_header", "/api/v3/statuses", None),
    ("S04_locked_bearer", "/api/v3/statuses", bearer(TOKENS["ref_auth_locked"])),
    ("S04_locked_basic", "/api/v3/statuses", basic("apikey", TOKENS["ref_auth_locked"])),
    ("S04_expired_bearer", "/api/v3/statuses", bearer(TOKENS["ref_auth_expired"])),
    ("S04_expired_basic", "/api/v3/statuses", basic("apikey", TOKENS["ref_auth_expired"])),
    ("S04_deleted_bearer", "/api/v3/statuses", bearer(TOKENS["ref_auth_deleted"])),
    ("S04_deleted_basic", "/api/v3/statuses", basic("apikey", TOKENS["ref_auth_deleted"])),
    ("S04_revoke_before_bearer", "/api/v3/statuses", bearer(TOKENS["ref_auth_revoke"])),
    ("S04_unshare_before_bearer", "/api/v3/statuses", bearer(TOKENS["ref_auth_unshare"])),
    ("S04_revoke_pre_control_bearer", "/api/v3/statuses", bearer(TOKENS["ref_auth_revoke_pre"])),
    ("S04_unshare_pre_control_bearer", "/api/v3/statuses", bearer(TOKENS["ref_auth_unshare_pre"])),
]

POST_CASES = [
    ("S04_revoked_token_basic", "/api/v3/statuses", basic("apikey", TOKENS["ref_auth_revoke"])),
    ("S04_revoked_token_bearer", "/api/v3/statuses", bearer(TOKENS["ref_auth_revoke"])),
    ("S04_revoked_token_detail", "/api/v3/statuses/1", bearer(TOKENS["ref_auth_revoke"])),
    ("S04_revoked_membership_bearer", "/api/v3/statuses", bearer(TOKENS["ref_auth_unshare"])),
    ("S04_revoke_pre_control_post_bearer", "/api/v3/statuses", bearer(TOKENS["ref_auth_revoke_pre"])),
    ("S04_unshare_pre_control_post_bearer", "/api/v3/statuses", bearer(TOKENS["ref_auth_unshare_pre"])),
    ("S04_valid_member_post_bearer", "/api/v3/statuses", bearer(TOKENS["ref_auth_member"])),
    ("S04_unshare_pre_control_detail", "/api/v3/statuses/1", bearer(TOKENS["ref_auth_unshare_pre"])),
]

def call(path, headers):
    req = urllib.request.Request(BASE + path, method="GET")
    for k, v in (headers or {}).items():
        req.add_header(k, v)
    try:
        with urllib.request.urlopen(req, timeout=30) as resp:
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

out_dir, phase = sys.argv[1], sys.argv[2]
cases = PRE_CASES if phase == "pre" else POST_CASES
os.makedirs(out_dir, exist_ok=True)
manifest = {"base_url": BASE, "tag": phase, "cases": []}
for name, path, headers in cases:
    rec = call(path, headers)
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(rec, f, ensure_ascii=False, indent=2); f.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
    json.dump(manifest, f, ensure_ascii=False, indent=2); f.write("\n")
print(json.dumps(manifest, ensure_ascii=False, indent=1))
