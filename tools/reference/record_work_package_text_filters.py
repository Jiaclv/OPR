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

def path(filters, extra="pageSize=2"):
    return "/api/v3/work_packages?" + extra + "&filters=" + enc(filters)

CASES = [
    ("wp_text_so_key_camel_admin", path(f("subjectOr", "**", ["conference"])), ADMIN),
    ("wp_text_so_key_snake_admin", path(f("subject_or_id", "**", ["conference"])), ADMIN),
    ("wp_text_so_key_camel_id_admin", path(f("subjectOrId", "**", ["conference"])), ADMIN),
    ("wp_text_so_conference_admin", path(f("subjectOr", "**", ["conference"])), ADMIN),
    ("wp_text_so_id_admin", path(f("subjectOr", "**", ["5"])), ADMIN),
    ("wp_text_so_words_admin", path(f("subjectOr", "**", ["conference 5"])), ADMIN),
    ("wp_text_so_no_match_admin", path(f("subjectOr", "**", ["zzzz"])), ADMIN),
    ("wp_text_so_bad_op_tilde_admin", path(f("subjectOr", "~", ["conference"])), ADMIN),
    ("wp_text_so_bad_op_eq_admin", path(f("subjectOr", "=", ["conference"])), ADMIN),
    ("wp_text_so_blank_admin", path(f("subjectOr", "**", [""])), ADMIN),
    ("wp_text_comment_contains_admin", path(f("comment", "~", ["hello"])), ADMIN),
    ("wp_text_comment_not_contains_admin", path(f("comment", "!~", ["hello"])), ADMIN),
    ("wp_text_comment_bad_op_admin", path(f("comment", "**", ["hello"])), ADMIN),
    ("wp_text_comment_blank_admin", path(f("comment", "~", [""])), ADMIN),
    ("wp_text_search_conference_admin", path(f("search", "**", ["conference"])), ADMIN),
    ("wp_text_search_open_admin", path(f("search", "**", ["open"])), ADMIN),
    ("wp_text_search_no_match_admin", path(f("search", "**", ["zzzz"])), ADMIN),
    ("wp_text_search_bad_op_admin", path(f("search", "~", ["conference"])), ADMIN),
    ("wp_text_search_blank_admin", path(f("search", "**", [""])), ADMIN),
    ("wp_text_attfn_contains_admin", path(f("attachmentFileName", "~", ["png"])), ADMIN),
    ("wp_text_attfn_not_contains_admin", path(f("attachmentFileName", "!~", ["png"])), ADMIN),
    ("wp_text_attfn_key_snake_admin", path(f("attachment_file_name", "~", ["png"])), ADMIN),
    ("wp_text_attfn_bad_op_admin", path(f("attachmentFileName", "**", ["png"])), ADMIN),
    ("wp_text_attfn_blank_admin", path(f("attachmentFileName", "~", [""])), ADMIN),
    ("wp_text_attc_contains_admin", path(f("attachmentContent", "~", ["hello"])), ADMIN),
    ("wp_text_attc_not_contains_admin", path(f("attachmentContent", "!~", ["hello"])), ADMIN),
    ("wp_text_attc_key_snake_admin", path(f("attachment_content", "~", ["hello"])), ADMIN),
    ("wp_text_attc_bad_op_admin", path(f("attachmentContent", "**", ["hello"])), ADMIN),
    ("wp_text_attc_blank_admin", path(f("attachmentContent", "~", [""])), ADMIN),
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
manifest = {"base_url": BASE, "tag": "work_package_text_filters", "cases": []}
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
