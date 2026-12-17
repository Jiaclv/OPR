import hashlib, json, os, sys, urllib.request, urllib.error

BASE = "http://localhost:18081"
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
TOKENS = json.load(open(os.path.join(ROOT, ".data", "fixtures", "auth_tokens.json"), encoding="utf-8"))
SESSIONS = json.load(open(os.path.join(ROOT, "evidence", "T03", "fixtures", "session_info.json"), encoding="utf-8"))
KEEP_HEADERS = ["content-type", "cache-control", "link", "www-authenticate", "vary", "x-content-type-options", "x-frame-options", "allow"]

def bearer(name):
    return {"Authorization": "Bearer " + TOKENS[name]}

def session_cookie(name):
    return {"Cookie": "_open_project_session=" + SESSIONS[name]["cookie"]}

CASES = [
    ("val_start_admin", "/api/v3/values/schemas/startDate", bearer("ref_auth_admin")),
    ("val_due_admin", "/api/v3/values/schemas/dueDate", bearer("ref_auth_admin")),
    ("val_date_admin", "/api/v3/values/schemas/date", bearer("ref_auth_admin")),
    ("val_note_admin", "/api/v3/values/schemas/note", bearer("ref_auth_admin")),
    ("val_start_member", "/api/v3/values/schemas/startDate", bearer("ref_auth_member")),
    ("val_due_outsider", "/api/v3/values/schemas/dueDate", bearer("ref_auth_outsider")),
    ("val_foo_admin", "/api/v3/values/schemas/foo", bearer("ref_auth_admin")),
    ("val_upper_admin", "/api/v3/values/schemas/StartDate", bearer("ref_auth_admin")),
    ("val_underscore_admin", "/api/v3/values/schemas/start_date", bearer("ref_auth_admin")),
    ("val_anonymous", "/api/v3/values/schemas/startDate", None),
    ("val_invalid_token", "/api/v3/values/schemas/startDate", {"Authorization": "Bearer opapi-invalid"}),
    ("val_session_member", "/api/v3/values/schemas/startDate", session_cookie("valid_member")),
    ("val_session_expired", "/api/v3/values/schemas/startDate", session_cookie("expired_member")),
    ("rem_admin", "/api/v3/reminders", bearer("ref_auth_admin")),
    ("rem_member", "/api/v3/reminders", bearer("ref_auth_member")),
    ("rem_share", "/api/v3/reminders", bearer("ref_auth_share")),
    ("rem_outsider", "/api/v3/reminders", bearer("ref_auth_outsider")),
    ("rem_page_params", "/api/v3/reminders?pageSize=5&offset=2", bearer("ref_auth_admin")),
    ("rem_filters", "/api/v3/reminders?filters=%5B%5D", bearer("ref_auth_admin")),
    ("rem_anonymous", "/api/v3/reminders", None),
    ("rem_invalid_token", "/api/v3/reminders", {"Authorization": "Bearer opapi-invalid"}),
    ("rem_session_member", "/api/v3/reminders", session_cookie("valid_member")),
    ("rem_session_expired", "/api/v3/reminders", session_cookie("expired_member")),
    ("notif_admin", "/api/v3/notifications", bearer("ref_auth_admin")),
    ("notif_member", "/api/v3/notifications", bearer("ref_auth_member")),
    ("notif_share", "/api/v3/notifications", bearer("ref_auth_share")),
    ("notif_outsider", "/api/v3/notifications", bearer("ref_auth_outsider")),
    ("notif_page", "/api/v3/notifications?pageSize=5&offset=2", bearer("ref_auth_admin")),
    ("notif_ps_neg", "/api/v3/notifications?pageSize=-1", bearer("ref_auth_admin")),
    ("notif_ps_0", "/api/v3/notifications?pageSize=0", bearer("ref_auth_admin")),
    ("notif_ps_abc", "/api/v3/notifications?pageSize=abc", bearer("ref_auth_admin")),
    ("notif_offset_0", "/api/v3/notifications?offset=0", bearer("ref_auth_admin")),
    ("notif_offset_abc", "/api/v3/notifications?offset=abc", bearer("ref_auth_admin")),
    ("notif_filters_empty", "/api/v3/notifications?filters=%5B%5D", bearer("ref_auth_admin")),
    ("notif_filters_badjson", "/api/v3/notifications?filters=abc", bearer("ref_auth_admin")),
    ("notif_filters_emptyval", "/api/v3/notifications?filters=", bearer("ref_auth_admin")),
    ("notif_filters_unknown", "/api/v3/notifications?filters=%5B%7B%22foo%22%3A%7B%22operator%22%3A%22%3D%22%2C%22values%22%3A%5B%5D%7D%7D%5D", bearer("ref_auth_admin")),
    ("notif_sort_id", "/api/v3/notifications?sortBy=%5B%5B%22id%22%2C%22asc%22%5D%5D", bearer("ref_auth_admin")),
    ("notif_sort_read", "/api/v3/notifications?sortBy=%5B%5B%22readIAN%22%2C%22asc%22%5D%5D", bearer("ref_auth_admin")),
    ("notif_sort_empty", "/api/v3/notifications?sortBy=%5B%5D", bearer("ref_auth_admin")),
    ("notif_sort_bad", "/api/v3/notifications?sortBy=abc", bearer("ref_auth_admin")),
    ("notif_sort_foo", "/api/v3/notifications?sortBy=%5B%5B%22foo%22%2C%22asc%22%5D%5D", bearer("ref_auth_admin")),
    ("notif_sort_baddir", "/api/v3/notifications?sortBy=%5B%5B%22id%22%2C%22up%22%5D%5D", bearer("ref_auth_admin")),
    ("notif_anonymous", "/api/v3/notifications", None),
    ("notif_invalid_token", "/api/v3/notifications", {"Authorization": "Bearer opapi-invalid"}),
    ("notif_session_member", "/api/v3/notifications", session_cookie("valid_member")),
    ("notif_session_expired", "/api/v3/notifications", session_cookie("expired_member")),
    ("notif_detail_admin", "/api/v3/notifications/1", bearer("ref_auth_admin")),
    ("notif_detail_member", "/api/v3/notifications/1", bearer("ref_auth_member")),
    ("notif_detail_abc", "/api/v3/notifications/abc", bearer("ref_auth_admin")),
    ("notif_detail_anonymous", "/api/v3/notifications/1", None),
    ("notif_detail_invalid_token", "/api/v3/notifications/1", {"Authorization": "Bearer opapi-invalid"}),
    ("notif_detail_session_member", "/api/v3/notifications/1", session_cookie("valid_member")),
    ("notif_detail_session_expired", "/api/v3/notifications/1", session_cookie("expired_member")),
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
manifest = {"base_url": BASE, "tag": "values_reminders_notifications", "cases": []}
for name, path, headers in CASES:
    rec = call(path, headers)
    rec["case"] = name
    with open(os.path.join(out_dir, name + ".json"), "w", encoding="utf-8", newline="\n") as f:
        json.dump(rec, f, ensure_ascii=False, indent=2); f.write("\n")
    manifest["cases"].append({"case": name, "status": rec["status"], "content_type": rec["headers"].get("content-type"), "canonical_body_sha256": rec["canonical_body_sha256"]})
with open(os.path.join(out_dir, "manifest.json"), "w", encoding="utf-8", newline="\n") as f:
    json.dump(manifest, f, ensure_ascii=False, indent=2); f.write("\n")
print("cases:", len(manifest["cases"]))
