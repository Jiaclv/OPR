
import base64, json, urllib.request, urllib.error
root = r'D:\电力\天网赛博坦\openproject-rs\deploy\reference'
t1 = json.load(open(root + r'\.prefix-tokens.json', encoding='utf-8'))
t2 = json.load(open(root + r'\.fixture-tokens.json', encoding='utf-8'))
admin = t1['admin']; member = t2['ref_member']
def req(label, headers):
    r = urllib.request.Request('http://localhost:18081/api/v3/statuses')
    for k, v in headers.items(): r.add_header(k, v)
    try:
        with urllib.request.urlopen(r, timeout=10) as resp: print(label, resp.status, len(resp.read()))
    except urllib.error.HTTPError as e: print(label, e.code, e.read().decode()[:100])
def basic(u, p): return {'Authorization': 'Basic ' + base64.b64encode((u + ':' + p).encode()).decode()}
req('basic_apikey_admin', basic('apikey', admin))
req('basic_oauth2_admin', basic('oauth2', admin))
req('basic_bearer_token_direct', basic(admin, 'x'))
req('basic_admin_password', basic('admin', 'RefAdmin_2026!Pass'))
req('basic_member_password', basic('ref_member', 'RefPass_member_2026!'))
req('basic_bad_password', basic('ref_member', 'wrong'))
req('bearer_admin', {'Authorization': 'Bearer ' + admin})
req('bearer_bad', {'Authorization': 'Bearer opapi-invalid'})
req('bearer_member', {'Authorization': 'Bearer ' + member})
