
import hashlib, json, os, subprocess, datetime
root = r'D:\电力\天网赛博坦\openproject-rs'
ref_src = r'D:\OpenProject\reference\src'
def sha256_file(p):
    h = hashlib.sha256()
    with open(p, 'rb') as f:
        for chunk in iter(lambda: f.read(1 << 20), b''):
            h.update(chunk)
    return h.hexdigest()
def count_files(p, exts=None):
    n = 0
    for dp, _, files in os.walk(p):
        for fn in files:
            if exts is None or any(fn.endswith(e) for e in exts):
                n += 1
    return n
def count_dirs(p):
    return len([d for d in os.listdir(p) if os.path.isdir(os.path.join(p, d))])
def run(args):
    return subprocess.run(args, capture_output=True, text=True, encoding='utf-8').stdout.strip()
ev = os.path.join(root, 'evidence')
reference_manifests = {}
for run_name in ['A_run1','A_run2','B_run1','B_run2','prefix_run1','prefix_run2']:
    mp = os.path.join(ev,'T02','reference',run_name,'manifest.json')
    m = json.load(open(mp, encoding='utf-8'))
    reference_manifests[run_name] = {'path': 'evidence/T02/reference/' + run_name + '/manifest.json', 'cases': len(m['cases']), 'sha256': sha256_file(mp)}
fixture_dumps = {}
for name in ['ref_a.dump','ref_b.dump']:
    p = os.path.join(root,'.data','fixtures',name)
    fixture_dumps[name] = {'path': '.data/fixtures/' + name, 'bytes': os.path.getsize(p), 'sha256': sha256_file(p)}
manifest = {
  'generated_on': '2026-12-16',
  'baseline': {
    'product_version': 'v18.0.2',
    'release_date': '2026-12-09T08:27:08Z',
    'upstream_git_tag': 'v18.0.2',
    'upstream_git_commit': 'c3bd360590c3dc5d07e7f460ee2d374d270abf37',
    'source_of_truth': 'Docker image openproject/openproject:18-slim@sha256:b7c033ec... + op-frontend git tag v18.0.2'
  },
  'images': {
    'openproject_18_slim': 'sha256:b7c033ec2140c86cb069713729d0f3e8dc4ad343cedde0441621f315a2b2b8d6',
    'openproject_proxy_production': 'sha256:2ad10b523c2776d51930c2f2244233bca30d631764ee87d93a69cef8a1cfc8b3',
    'opref_proxy_built': 'sha256:5d6b076a8ab91bc158098495b59f9deebb260d10df416a1b6143a814cf915b62',
    'openproject_postgres_18': 'sha256:89401cfe9b4f012aa50e4435c1d78e7e70aab0fe3d9bcd8ed4a32c0efb3883b1',
    'openproject_hocuspocus_18_0_2': 'sha256:408d869d65de726100331fdac9307f31e4fed8016dd1d79539d04acce563b644',
    'memcached': 'sha256:bb8bea16b4cd536df6d0953ee213ab00efcc9a054b3119992a7f57ba13aa91ff',
    'rust_builder_1_90': 'sha256:64232e656c058f4468e8d024e990acff04f0fd5a5c0a88a574dc37773d7325c9'
  },
  'source_snapshot': {
    'full_extracted_image_source': {'path': ref_src, 'files': count_files(ref_src)},
    'op_src_partial': {'path': r'D:\OpenProject\op-src', 'files': count_files(r'D:\OpenProject\op-src')},
    'op_frontend': {'path': r'D:\OpenProject\op-frontend', 'commit': run(['git','-C',r'D:\OpenProject\op-frontend','rev-parse','HEAD']), 'sparse_checkout': True},
    'modules_dirs': count_dirs(os.path.join(ref_src,'modules')),
    'core_api_v3_dirs': count_dirs(os.path.join(ref_src,'lib','api','v3')),
    'core_api_rb_files': sum(1 for dp,_,fs in os.walk(os.path.join(ref_src,'lib','api')) for f in fs if f.endswith('_api.rb')),
    'module_api_rb_files': sum(1 for dp,_,fs in os.walk(os.path.join(ref_src,'modules')) for f in fs if f.endswith('_api.rb'))
  },
  'isolated_environments': {
    'reference_project': 'opref',
    'reference_ports': ['127.0.0.1:18081', '127.0.0.1:15432'],
    'reference_resolved_config_sanitized': 'evidence/T01/reference-compose.resolved.sanitized.yml',
    'rust_compose_project': 'oprust',
    'rust_ports': ['127.0.0.1:18082'],
    'fixture_databases': ['oprs_fixture_a', 'oprs_fixture_b'],
    'read_only_role': 'rust_reader (default_transaction_read_only=on)'
  },
  'test_fixtures': {
    'reference_recordings': reference_manifests,
    'reference_dumps': fixture_dumps,
    'restored_dataset_a': {'tables': 261, 'statuses': 14, 'users': 8, 'members': 5, 'member_roles': 5, 'work_packages': 39, 'statuses_checksum_md5': '759ce04adbec40b9064ae3124c898dc8'}
  },
  'rust_workspace': {
    'path': root,
    'builder': 'oprs-builder:1.90 (rust:1.90-slim-bookworm, rustfmt + clippy + wasm32-unknown-unknown)',
    'members': ['domain','application','store','web','jobs','cli','collab','ui','compat-tests'],
    'lockfile': 'Cargo.lock (committed; all cargo commands run with --locked)'
  }
}
out = os.path.join(ev,'T01','version-manifest.json')
with open(out,'w',encoding='utf-8',newline='\n') as f:
    json.dump(manifest, f, ensure_ascii=False, indent=2); f.write('\n')
print(json.dumps(manifest['source_snapshot'], ensure_ascii=False, indent=1))
print(json.dumps(manifest['test_fixtures']['reference_recordings'], ensure_ascii=False, indent=1))
