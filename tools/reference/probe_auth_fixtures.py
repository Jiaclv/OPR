
import base64, json, urllib.request, urllib.error
tokens = json.load(open(r'D:\电力\天网赛博坦\openproject-rs\.data\fixtures\auth_tokens.json', encoding='utf-8'))
def call(label, headers):
    r = urllib.request.Request('http://localhost:18081/api/v3/statuses')
    for k,v in headers.items(): r.add_header(k,v)
    try:
        with urllib.request.urlopen(r, timeout=10) as resp: print(label, resp.status, len(resp.read()))
    except urllib.error.HTTPError as e: print(label, e.code, e.read().decode()[:130])
def basic(u,p): return {'Authorization':'Basic ' + base64.b64encode((u+':'+p).encode()).decode()}
for name in ['ref_auth_admin','ref_auth_member','ref_auth_share','ref_auth_outsider','ref_auth_locked','ref_auth_expired','ref_auth_deleted','ref_auth_revoke_pre','ref_auth_unshare_pre']:
    call(name+'_bearer', {'Authorization':'Bearer '+tokens[name]})
call('locked_basic', basic('apikey', tokens['ref_auth_locked']))
call('expired_basic', basic('apikey', tokens['ref_auth_expired']))
