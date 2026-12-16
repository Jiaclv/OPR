
import json, os, shutil, sys
root = r'D:\电力\天网赛博坦\openproject-rs'
src = os.path.join(root, 'evidence', 'T02', 'reference')
dst = os.path.join(root, '.data', 'mutation', 'reference')
if os.path.isdir(dst):
    shutil.rmtree(dst)
os.makedirs(dst, exist_ok=True)
for run in ('A_run1', 'A_run2', 'B_run1', 'B_run2'):
    shutil.copytree(os.path.join(src, run), os.path.join(dst, run))
p = os.path.join(dst, 'A_run1', 'S01_list_admin.json')
data = json.load(open(p, encoding='utf-8'))
old = data['raw_body']
new = old.replace('A-03 Closed no color', 'MUTATED-03 Expected difference', 1)
assert old != new
data['raw_body'] = new
json.dump(data, open(p, 'w', encoding='utf-8', newline='\n'), ensure_ascii=False, indent=2)
print('mutated', p)
