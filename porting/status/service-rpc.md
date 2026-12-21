# service-rpc
- Crate: odoo-service (unit crate `porting/tmp/units/service-rpc`)
- Source: odoo/service/common.py, odoo/service/model.py
- Status: partial (all symbols ported; the blocked integration points are
  `todo!()` and listed below)

## Ported
- common.rs: `RPC_VERSION_1` (`Lazy<Value>` built from `odoo::release`:
  server_version, server_version_info as the Python tuple
  `(20, 0, 0, 'final', 0)`, server_serie, protocol_version 1), `exp_login`,
  `exp_authenticate` (user_agent_env normalization, url from the RPC info,
  `Registry::get_or_new` + `cursor(readonly=false)` + `autoclose` as the
  `with Registry(db).cursor() as cr:` block, `except AccessDenied → False`),
  `exp_authenticate_with_cursor` (the with-block body, `todo!` — see below),
  `exp_version`, `dispatch` (match on the method name instead of the Python
  `globals()['exp_' + method]` lookup, with Python-shaped TypeError messages
  on wrong arity — including the singular "1 was given").
- model.rs: `RpcInfo` + `tokio::task_local!` + `with_rpc_info` / `rpc_info` /
  `update_rpc_info` (the `threading.current_thread()` attributes `uid`,
  `dbname`, `rpc_model_method`, `url`), `Params` (`new` + `Display` =
  `__str__`: positional `repr`s then `key=value!r` in sorted key order),
  `get_public_method` (local stand-in — see For the integrator), `call_kw`
  (`@api.model` vs ids popping, context popping + website_id/host_id merge via
  the `split_context` helper, `with_context(ContextReplace(...))` because a
  positional dict replaces the context, `recs.call(...)` dynamic call,
  create/`result.ids` result adaptation), `dispatch` (param destructuring,
  `int(uid)` coercion with Python's ValueError message, empty-passwd
  `AccessDenied`, uid set on the RPC info, execute/execute_kw splitting via
  the `split_method_params` helper, readonly cursor for
  `is_readonly_api_key`, superuser env + `_check_uid_passwd` + `execute_cr`
  inside `autoclose`), `execute_cr` (env creation, `env.get(obj)` →
  `try_model` with `UserError("Object {obj} doesn't exist")`,
  rpc_model_method on the RPC info, `todo!` at the `retrying` site),
  `execute_cr_call` (the `partial(call_kw, ...)` written in full for the
  integrator to wrap), `execute_cr_after` (the model.py:107-112 tail:
  None-check log, lazy-forcing loop dropped — see Dropped),
  `_traverse_containers` (predicate filter, owned atoms, mapping keys
  filtered like Python's `_traverse_containers(k, type_)`), and
  `ModelRpcServices` (the HTTP_DESIGN.md §6 hook as plain methods:
  `call` resets uid/dbname at the door like router.py:148-149 — in the
  ambient scope when there is one, else in a fresh `with_rpc_info` scope —
  then dispatches `object`/`model` → `model::dispatch`, `common` →
  `common::dispatch`, `db` → `todo!`, everything else → the ValueError
  "Invalid service name: ...").
- 21 `#[test]`s (no database needed; `Environment::detached` over a test
  registry with method chains): RPC_VERSION_1 contents, exp_version,
  common::dispatch arities + method-not-found, Params `__str__`,
  `_traverse_containers` (int/str/object filters, scalar/container/leaf
  shapes, tuples, bytes), `get_public_method` (private/unsafe/mixed-chain
  refusals with the exact Python messages, unknown method, flags),
  `call_kw` (model-method takes no ids, regular method takes ids —
  `should_panic` on the orm-records `todo!`, IndexError without ids, private
  refusal), `split_context` (popping, falsy→{}, website_id/host_id merge and
  precedence, falsy env values not merged, non-mapping error),
  `split_method_params` (execute/execute_kw, kw=None, both unpack errors,
  NameError), `dispatch` (AccessDenied on empty/null passwd before the method
  check, string-uid coercion + uid visible on the RPC info after the
  NameError, int() ValueError, unpack ValueError), RPC info accessors in and
  out of scope, `ModelRpcServices` (common/object/model dispatch,
  AccessDenied propagation, invalid service, uid/dbname reset at the door,
  db service `should_panic` todo), `execute_cr_after`.

## Not ported (todo!() in code)
- common.py:23 `env = odoo.api.Environment(cr, None, {})` — the Rust
  `odoo_orm::Environment` requires an `i64` uid; `None` is not representable
  (unit orm-core) — `exp_authenticate_with_cursor`.
- common.py:29 `env.transaction.default_env = env` — the orm-core snapshot
  has no setter for `Transaction.default_env` (unit orm-core) —
  `exp_authenticate_with_cursor`.
- common.py:24-27 the `hasattr(thread, 'url')` / host_id branch and
  common.py:31-32 the `res.users.authenticate(...)` call — written out in the
  doc comment of `exp_authenticate_with_cursor`, blocked by the two points
  above.
- model.py:100 `env.transaction.default_env = env` — same missing setter
  (unit orm-core) — `execute_cr`.
- model.py:105 `retrying(partial(call_kw, recs, method, args, kw), env)` —
  `odoo.http.retrying.retrying` is unit http-dispatch — `execute_cr`; the
  wrapped call (`execute_cr_call`) and the tail (`execute_cr_after`) are
  written in full.
- odoo/service/__init__.py the `db` service — `ModelRpcServices::
  dispatch_service` returns the required `todo!` for `service == "db"`
  (odoo.service.db: database RPC wrappers, not ported in this crate).

## Dropped (no Rust equivalent needed)
- model.py:108-109 the lazy-forcing loop
  (`for x in _traverse_containers(result, lazy): x._value`) — `Value` is
  always evaluated; `odoo.tools.lazy` has no Rust counterpart
  (`odoo_tools::func` lists it as Dropped).
- model.py:120 `from odoo.models import BaseModel` — the `isinstance(val,
  BaseModel)` leaf arm of `_traverse_containers`: a recordset is adapted to
  ids by `call_kw` before the result is traversed.
- model.py:215 (models.py:215) the classmethod/staticmethod branch of
  `get_public_method` (`if method == getattr(model, name, None)`) — no
  equivalent in the Rust calling convention (methods are registry entries,
  never class-level objects); the existence check + `_api_private` MRO scan
  cover the security-relevant part.
- Python's `globals()['exp_' + method]` reflection → an explicit `match`
  (same observable behaviour, including the error).
- `_logger = logging.getLogger(__name__)` → the `log` macros (logger name =
  module path).

## Deviations from the Python behaviour
- The thread attributes become a `tokio::task_local!` (`RpcInfo`, in
  model.rs, imported by common.rs): the info lives for the async task, not
  the OS thread. `update_rpc_info` (Python's attribute assignment) is a
  no-op returning `false` outside `with_rpc_info`; in Python the attribute
  would be set on the thread object regardless. `dispatch_rpc`
  (`ModelRpcServices::call`) therefore mutates the ambient scope when the
  HTTP layer already opened one and opens a fresh scope otherwise.
- `exp_authenticate` reads `url` from `rpc_info()` once at entry (Python
  reads `hasattr(thread, 'url')` inside the with-block; same observable
  result). Whether the HTTP layer can set `url`/`dbname` on this task-local
  at all is an integration question (odoo-http is *below* this crate — see
  For the integrator).
- `call_kw`'s `kwargs.pop('context')` + website_id/host_id merge lives in the
  private helper `split_context` (same logic, testable); the context replaces
  the environment context via `ContextReplace`, matching
  `with_context(ctx)` (orm/models.py:5508).
- The execute/execute_kw splitting lives in the private helper
  `split_method_params` (same logic and same Python-shaped error messages).
- A truthy non-mapping `context` kwarg raises
  `OdooError::internal("argument of type '...' is not iterable")` immediately
  where Python would fail a few lines later (at `dict(context)` in
  `with_context`, or at the first `context[...] = ...` assignment).
- `browse_ids` (the `ids` argument of `call_kw`): a single non-list value is
  accepted as a one-element list (`model.browse(3)` in Python) and the ids
  are converted with `Id::from_value` (error text differs from Python's
  int() failure).
- `RPC_VERSION_1` is a `Lazy<Value>`; `exp_version()` returns a clone
  (Python returns the shared dict, which callers could mutate).
- `dispatch`/`ModelRpcServices::call` are `async` (everything DB-touching is
  async in the port); the Python functions are sync.
- `dispatch` accepts the service name `model` next to Python's `object` (the
  task's wording; module name vs service name).

## Dependencies added
- none in `crates/core/odoo-service/Cargo.toml` (only `odoo`, `odoo-tools`,
  `odoo-orm`, `tokio`, `once_cell`, `log` are used, all already declared).
- `porting/tmp/units/service-rpc/Cargo.toml`: `odoo-orm = { path =
  "deps/odoo-orm" }` was added by hand (generator bug also fixed by the
  integrator's regeneration — the file now carries it).

## For the integrator
- Implement `odoo_http::router::RpcServices` for
  `odoo_service::model::ModelRpcServices`, delegating to its `call` method
  (docs/HTTP_DESIGN.md §6), and register it with
  `odoo_http::router::set_rpc_services` at server start.
- Replace the local `model::get_public_method` stand-in with the canonical
  `models_access::get_public_method` (unit orm-access); it keeps the same
  signature (`(&Records, &str) -> OdooResult<Arc<Method>>`) so the call site
  in `call_kw` only changes path.
- Unlock `execute_cr`: unit http-dispatch's `retrying` — compose
  `execute_cr_after(retrying(|| execute_cr_call(&recs, method, args, kw),
  &env).await?, method, obj)`; the Python commit/rollback-on-retry semantics
  (including the final commit) come from `retrying`.
- Unlock `exp_authenticate_with_cursor`: orm-core must (1) allow a `None`
  uid environment (`Environment(cr, None, {})`) and (2) add a
  `Transaction::default_env` setter; then follow the four steps in its doc
  comment.
- `Records::call`, `_get_host_id_from_domain`, `authenticate`,
  `_check_uid_passwd` are dynamic calls on recordsets — no import needed;
  they resolve once the ORM units implement the dispatcher (`recs.call` is
  the shim's `todo!` of unit orm-records, so every RPC call panics there
  until it lands).
- odoo.service.db (`exp_db_exist`, `exp_create_database`, ...) has no file in
  this crate; either port it as `odoo_service::db` and replace the `db` arm
  of `ModelRpcServices::dispatch_service`, or keep the `todo!`.
- The `url` / `dbname` of the RPC info are only set through
  `with_rpc_info` / `update_rpc_info` in this crate; the HTTP layer cannot
  reach them (odoo-http depends on nothing above it). If a path needs
  `thread.url` to be visible to `exp_authenticate` (Python sets it in
  requestlib.py:427 / router.py:274), the hook signature or the session
  layer must carry it over.
