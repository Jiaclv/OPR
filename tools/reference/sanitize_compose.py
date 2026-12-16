
import re, subprocess, sys
root = r'D:\电力\天网赛博坦\openproject-rs'
out = subprocess.run(['docker','compose','config'], cwd=root+r'\deploy\reference', capture_output=True, text=True, encoding='utf-8')
text = out.stdout
text = re.sub(r'(POSTGRES_PASSWORD: ).*', r'\1<redacted>', text)
text = re.sub(r'(SECRET_KEY_BASE: ).*', r'\1<redacted>', text)
text = re.sub(r'(DATABASE_URL: ).*', r'\1<redacted>', text)
open(root+r'\evidence\T01\reference-compose.resolved.sanitized.yml','w',encoding='utf-8',newline='\n').write(text)
print('exit', out.returncode, 'lines', len(text.splitlines()), 'secret_leak', any(s in text for s in ['RefOnly_', 'H0DKI7', 'todTXIs']))
