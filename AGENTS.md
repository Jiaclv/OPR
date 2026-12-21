# OPR — Odoo 20 ported to Rust

This repository is a Rust port of Odoo 20 (enterprise source tree `odoo_20.0+e.20261219`).
It is being built by many agents in parallel, so the rules below are about not
getting in each other's way and about being honest about what is done.

## Where things are

- **Python source (read-only, never modify):** `E:\Toys\ODOO\ODOO20_RAW\odoo-20.0+e.20261219\odoo`
  Every Rust module mirrors a Python file there; see `docs/ARCHITECTURE.md` for the crate map.
- **Rules for translating Python to Rust:** `docs/PORTING_GUIDE.md`. Read it before writing code.
- **Per-unit status files:** `porting/status/<unit>.md` (format below). The progress report is generated from them.
- **Build wrapper:** `c.cmd` runs cargo with the toolchain set up (`c.cmd check -p <crate>`). Always use it.

## Hard rules

1. **Only touch what your task assigns to you.** Other agents are editing the same
   repository right now. Never edit a file your task did not name — not the root
   `Cargo.toml`, not `AGENTS.md`, not another unit's sources. If a change outside
   your files is required, stop, describe it in your report and write the status file.
2. **Dependencies:** take them from `[workspace.dependencies]` as `name = { workspace = true }`
   in *your own crate's* `Cargo.toml`. If a dependency is missing from the workspace list,
   add it to your crate's `Cargo.toml` with an explicit version and say so in your report.
3. **Verify as you go.** Run `c.cmd check -p <crate>` after every few functions, and
   `c.cmd test -p <crate>` before finishing. Your files must have zero errors and zero
   new warnings. Never run `cargo clean`, never run `--workspace` builds, never commit.
   If other units' files in the same crate are temporarily broken, filter the output to
   your own files (`c.cmd check -p <crate> 2>&1 | findstr /c:"your_file.rs"`) and say so.
4. **Do not invent logic.** Translate what the Python does. When a function cannot be
   ported yet (missing dependency, Python feature with no equivalent, out of scope),
   keep its signature and make the body
   `todo!("TODO(port): <python file>:<line> <one-line reason>")`,
   and list it in the status file. A `todo!` is an honest gap; a plausible-looking
   implementation that behaves differently is a bug that is very hard to find later.
5. **Keep the correspondence visible.** In every Rust file, the header comment names the
   Python file it ports. Keep function names, argument names, order and docstrings
   (translated to English if needed) close to the original. Python idioms that make no
   sense in Rust are dropped and listed under "Not ported" in the status file.
6. **Windows machine, `cmd.exe` shell.** Use `dir`, `type`, `findstr`; there is no `ls`,
   `grep`, `cat`. Quote paths. Paths contain no spaces here, but quote anyway.
7. **Tests:** port the relevant Python doctests/examples as `#[test]`s next to the code.
   Tests that need PostgreSQL are allowed only when your task says a database is available.

## Status file: `porting/status/<unit>.md`

```markdown
# <unit>
- Crate: <crate name>
- Source: <python files, relative to the odoo package>
- Status: complete | partial | scaffolded
## Ported
- <file.rs>: <what, one line>
## Not ported (todo!() in code)
- <symbol> — <reason> (<python file>:<line>)
## Dropped (no Rust equivalent needed)
- <symbol> — <why>
## Deviations from the Python behaviour
- <what and why>
## Dependencies added
- <crate> (<where>)
## For the integrator
- <anything outside your files that has to change>
```

## Report (your final message)

Short, in Chinese, no code blocks longer than five lines: what you ported, what is
`todo!()` and why, how you verified (exact commands and their results), and what the
integrator has to do. Never claim a check you did not run.
