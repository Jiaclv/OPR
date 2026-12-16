# Reference nondeterminism: unauthenticated errors with Accept-Language

Date: 2026-12-16. Isolated reference v18.0.2 (/opref relative URL root, production Puma cluster).

Observed while recording S07: GET /opref/api/v3/statuses without credentials and with
Accept-Language: de or zh-CN returned different localized messages on two consecutive runs:

- Run 1 (same Puma worker threads had just served zh-CN user requests):
  both anonymous requests returned body hash 7dc31cd8... with Chinese message 你需要被授权访问该资源。
- Run 2 (fresh worker state after no prior localized request):
  both anonymous requests returned body hash 6b981876... with English message You need to be authenticated to access this resource.

Cause hypothesis: authentication failure happens before per-request localization is applied,
so I18n.locale retains the thread-local value of a previous request (Puma worker reuse).
Authenticated users with their own language preference (ref_lang_de -> de, ref_lang_zh -> zh-CN)
were deterministic across both runs and are retained as S07 expectations.

Handling: these two anonymous Accept-Language cases are excluded from the recorded expectation
set and marked mutable/non-deterministic. T03 real authentication tests must cover anonymous
default-language behavior; the Rust implementation resolves locale deterministically from
Accept-Language when no user is present (documented improvement over the reference thread leak).


Additional observation (second re-record): the same thread-local locale leak affects the
invalid-credential failure handler. GET /opref/api/v3/statuses with an invalid Basic token and
Accept-Language: de returned on consecutive runs:
- Run 1: German message "Die von Ihnen benutzten Zugangsdaten sind nicht korrekt."
- Run 2: Chinese message "你没有提供正确的凭据。"
Both differ from the header and show the previous request's locale bleeding through.
S07_prefix_list_invalid_token_de is therefore also excluded from deterministic expectations.
The stable no-header invalid-token case (S03_list_invalid_token, English) is retained.

Note: raw JSON files for excluded cases may remain on disk from earlier recording passes; only the case lists in each run's manifest.json are authoritative for tests and evidence.
