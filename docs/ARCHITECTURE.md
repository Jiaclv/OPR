# Architecture

## What this is

Odoo 20's server, ported from Python to Rust, module for module. The Python
tree stays next to the port as the reference (and, at run time, as the source of
data files, views, translations and the web client's static files):

```
ODOO20_RAW/odoo-20.0+e.20261219/odoo/     ← Python source (read-only)
    orm/ fields, models, registry, domains      → crates/core/odoo-orm
    http/ routing, request, session             → crates/core/odoo-http
    modules/ manifests, graph, loading          → crates/core/odoo-modules
    service/ server, RPC entry points           → crates/core/odoo-service
    cli/                                        → crates/core/odoo-server (binary `odoo`)
    sql_db.py, exceptions.py, config, logging   → crates/core/odoo (the base crate)
    tools/                                      → crates/core/odoo-tools (+ base crate for config)
    addons/<name>/                              → crates/addons/<name>
```

## Layering

Dependencies point downwards only; a crate never depends on the one above it.

```
odoo            values, errors, config, logging, sql_db          (no Odoo dependencies)
odoo-tools      odoo/tools/*: utilities, safe_eval, sql builder, dates …
odoo-domain     orm/domains.py: domain parsing, normalisation, optimisation, filtering
odoo-orm        orm/*, api.py: fields, records, environments, registry, models
odoo-http       http/*: router, controllers, request/response, sessions, dispatchers
odoo-modules    modules/* + tools/convert.py + tools/translate.py: manifests, graph, data loading
odoo-service    service/* + cli/*: server start, RPC services, commands   → binary `odoo`
odoo-tests      tests/*: the test harness addons' tests are written with
odoo_addon_<m>  one crate per Odoo addon (base, web, account, …), depending on its manifest's depends
```

Rust module names mirror Python file names, so `odoo/orm/fields_relational.py`
is `odoo_orm::fields_relational` and `odoo/addons/base/models/ir_rule.py` is
`odoo_addon_base::models::ir_rule`. Where a Python file is split across the
layering (for example `tools/config.py` needs to sit below `sql_db.py`), the
module comment says so. `odoo/tools/parse_version.py` lives in the base crate as
`odoo::parse_version` and is re-exported as `odoo_tools::parse_version`.

## Runtime model

- **Async everywhere I/O happens**: tokio; HTTP with axum; every database or
  network call is an `async fn` returning `OdooResult<T>`.
- **One error type**: `OdooError` (the RPC layer's exception classes as variants).
- **Dynamic values**: `odoo::Value` is the stand-in for Python values, with
  Python's truthiness, loose equality and conversions. `v!`/`vals!` build literals.
- **PostgreSQL through `odoo::sql_db`**: cursors keep psycopg2's interface
  (`execute("... %s", params)`, `fetchone`, `dictfetchall`, savepoints, commit
  hooks). Parameters are rendered client-side and statements go through the
  simple query protocol, so the SQL of the Python source is used verbatim.
  A `Cursor` is a cheap handle on one transaction; all its methods take `&self`.
- **The ORM is registry-driven**, like Odoo's: models are *described* (name,
  fields, methods) by each addon and composed at load time — that is what makes
  `_inherit` extension, mixins, computed fields and RPC-by-name work. The
  contract is in `docs/ORM_DESIGN.md`.
- **Addons declare, the registry composes**: an addon crate exposes its model
  definitions, routes and hooks; nothing is registered by link-time magic.

## What stays as it is

Data files (XML/CSV/JSON), QWeb views, translations (`.po`) and the web
client's JavaScript/SCSS are not translated: they are data and front-end code.
The Rust server loads them from the addons path (the extracted source tree, or
any other addons directory) exactly like the Python server does.

## Build and verification

- `c.cmd check -p <crate>`, `c.cmd test -p <crate>` (wrapper that finds cargo on
  this machine). Workspace members are every directory under `crates/core/*` and
  `crates/addons/*`.
- Unit tests live next to the code (`#[cfg(test)]`); they need no database unless
  stated.
- `porting/` holds the porting infrastructure, not server code: the inventory of
  the Python tree (`inventory.json`), per-unit status files (`status/`), helper
  scripts and the toolchain wrapper.

## Windows GNU toolchain

rustc on `x86_64-pc-windows-gnu` needs `dlltool` and `as` to link `raw-dylib`
libraries (windows-sys, pulled in by tokio and most web/database crates). The
copies bundled with rustup cannot do that on this machine, and with only LLVM's
dlltool the binaries crash before `main`. The repository therefore carries a
portable MinGW-w64 in `porting/toolchain/mingw64` (not committed; downloaded by
`porting\toolchain\setup.cmd`) and `.cargo/config.toml` points cargo at
`porting/toolchain/bin/rustc-wrap.exe`, which puts that toolchain on PATH for
rustc only. Nothing outside the project is modified. On another platform delete
the `[build] rustc = ...` entry from `.cargo/config.toml`.
