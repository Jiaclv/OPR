
import hashlib, json, os, sys, urllib.parse, urllib.request, urllib.error

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
SESSIONS = json.load(open(os.path.join(ROOT, "evidence", "T03", "fixtures", "session_info.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options"]

def bearer(name):
    return {"Authorization": "Bearer " + TOKENS[name]}

def session_cookie(name):
    return {"Cookie": "_open_project_session=" + SESSIONS[name]["cookie"]}

def q(value):
    return urllib.parse.quote(value, safe="~")

def filters_param(items):
    return q(json.dumps(items, separators=(",", ":")))

def sort_param(items):
    return q(json.dumps(items, separators=(",", ":")))

CASES = [
    ("wiki_admin_1", "/api/v3/wiki_pages/1", bearer("ref_auth_admin")),
    ("wiki_admin_2", "/api/v3/wiki_pages/2", bearer("ref_auth_admin")),
    ("wiki_admin_3", "/api/v3/wiki_pages/3", bearer("ref_auth_admin")),
    ("wiki_member_1", "/api/v3/wiki_pages/1", bearer("ref_auth_member")),
    ("wiki_share_1", "/api/v3/wiki_pages/1", bearer("ref_auth_share")),
    ("wiki_outsider_1", "/api/v3/wiki_pages/1", bearer("ref_auth_outsider")),
    ("wiki_admin_999", "/api/v3/wiki_pages/999", bearer("ref_auth_admin")),
    ("wiki_admin_abc", "/api/v3/wiki_pages/abc", bearer("ref_auth_admin")),
    ("wiki_anonymous_1", "/api/v3/wiki_pages/1", None),
    ("wiki_invalid_1", "/api/v3/wiki_pages/1", {"Authorization": "Bearer opapi-invalid"}),
    ("wiki_session_member_1", "/api/v3/wiki_pages/1", session_cookie("valid_member")),
    ("wiki_session_expired_1", "/api/v3/wiki_pages/1", session_cookie("expired_member")),
    ("news_admin_default", "/api/v3/news", bearer("ref_auth_admin")),
    ("news_admin_filters_empty", "/api/v3/news?filters=%5B%5D", bearer("ref_auth_admin")),
    ("news_admin_page2_size1", "/api/v3/news?offset=2&pageSize=1", bearer("ref_auth_admin")),
    ("news_admin_offset_abc_size1", "/api/v3/news?offset=abc&pageSize=1", bearer("ref_auth_admin")),
    ("news_admin_size0", "/api/v3/news?pageSize=0", bearer("ref_auth_admin")),
    ("news_admin_filter_project_eq", "/api/v3/news?filters=" + filters_param([{"project": {"operator": "=", "values": ["1"]}}]), bearer("ref_auth_admin")),
    ("news_admin_filter_project_not", "/api/v3/news?filters=" + filters_param([{"project": {"operator": "!", "values": ["1"]}}]), bearer("ref_auth_admin")),
    ("news_admin_filter_unknown", "/api/v3/news?filters=" + filters_param([{"bogus": {"operator": "=", "values": ["x"]}}]), bearer("ref_auth_admin")),
    ("news_admin_filters_malformed", "/api/v3/news?filters=notjson", bearer("ref_auth_admin")),
    ("news_admin_sort_id_asc", "/api/v3/news?sortBy=" + sort_param([["id", "asc"]]), bearer("ref_auth_admin")),
    ("news_admin_sort_created_desc", "/api/v3/news?sortBy=" + sort_param([["createdAt", "desc"]]), bearer("ref_auth_admin")),
    ("news_admin_sort_unknown", "/api/v3/news?sortBy=" + sort_param([["bogus", "asc"]]), bearer("ref_auth_admin")),
    ("news_admin_sort_malformed", "/api/v3/news?sortBy=abc", bearer("ref_auth_admin")),
    ("news_member_default", "/api/v3/news", bearer("ref_auth_member")),
    ("news_share_default", "/api/v3/news", bearer("ref_auth_share")),
    ("news_outsider_default", "/api/v3/news", bearer("ref_auth_outsider")),
    ("news_anonymous", "/api/v3/news", None),
    ("news_invalid_token", "/api/v3/news", {"Authorization": "Bearer opapi-invalid"}),
    ("news_session_member", "/api/v3/news", session_cookie("valid_member")),
    ("news_session_expired", "/api/v3/news", session_cookie("expired_member")),
    ("news_admin_1", "/api/v3/news/1", bearer("ref_auth_admin")),
    ("news_admin_2", "/api/v3/news/2", bearer("ref_auth_admin")),
    ("news_admin_999", "/api/v3/news/999", bearer("ref_auth_admin")),
    ("news_admin_abc", "/api/v3/news/abc", bearer("ref_auth_admin")),
    ("news_member_1", "/api/v3/news/1", bearer("ref_auth_member")),
    ("news_share_1", "/api/v3/news/1", bearer("ref_auth_share")),
    ("news_outsider_1", "/api/v3/news/1", bearer("ref_auth_outsider")),
    ("news_anonymous_1", "/api/v3/news/1", None),
    ("news_invalid_token_1", "/api/v3/news/1", {"Authorization": "Bearer opapi-invalid"}),
    ("news_session_member_1", "/api/v3/news/1", session_cookie("valid_member")),
    ("news_session_expired_1", "/api/v3/news/1", session_cookie("expired_member")),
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

out_dir = sys.argv[1]
os.makedirs(out_dir, exist_ok=True)
manifest = {"base_url": BASE, "tag": "wiki_news", "cases": []}
for name, path, headers in CASES:
    rec = call(path, headers)
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(rec, f, ensure_ascii=False, indent=2); f.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
    json.dump(manifest, f, ensure_ascii=False, indent=2); f.write("\n")
print("cases:", len(manifest["cases"]))
