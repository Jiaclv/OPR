
import base64, json, urllib.request, urllib.error
root = r'D:\电力\天网赛博坦\openproject-rs\deploy\reference'
t1 = json.load(open(root + r'\.prefix-tokens.json', encoding='utf-8'))
admin = t1['admin']
def show(label, headers):
    r = urllib.request.Request('http://localhost:18081/api/v3/statuses')
    for k, v in headers.items(): r.add_header(k, v)
    try:
        with urllib.request.urlopen(r, timeout=10) as resp: print(label, resp.status, dict(resp.headers), resp.read().decode()[:120])
    except urllib.error.HTTPError as e:
        h = {k: v for k, v in e.headers.items() if k.lower() in ('www-authenticate','content-type','cache-control','link')}
        print(label, e.code, h, e.read().decode()[:160])
def basic(u, p): return {'Authorization': 'Basic ' + base64.b64encode((u + ':' + p).encode()).decode()}
show('invalid_bearer', {'Authorization': 'Bearer opapi-invalid'})
show('invalid_basic', basic('apikey', 'opapi-invalid'))
show('oauth2_basic', basic('oauth2', admin))
show('lower_bearer', {'Authorization': 'bearer ' + admin})
show('empty_bearer', {'Authorization': 'Bearer '})
show('malformed_basic', {'Authorization': 'Basic !!!notbase64'})
show('digest_scheme', {'Authorization': 'Digest foo'})
