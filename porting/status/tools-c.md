# tools-c
- Crate: odoo-tools (unit crate `porting/tmp/units/tools-c`)
- Source: odoo/tools/safe_eval/__init__.py, evaluation.py, runtime.py,
  expression.py
- Status: complete
## Ported
- mod.rs: `__init__.py` re-exports (`safe_eval`, `const_eval`, `test_python_expr`,
  `check_values`, `wrap_module`, `expr_eval`, `builtins()`, `assert_valid_codeobj`,
  `assert_no_dunder_name`, `to_opcodes`, `_UNSAFE_ATTRIBUTES`, `_BUBBLEUP_EXCEPTIONS`,
  the wrapped modules) + the module doc explaining the callable-marker design
- evaluation.rs: `safe_eval(expr, context, mode, filename)` (context write-back via
  `context.update(globals_dict)` semantics, `_BUBBLEUP_EXCEPTIONS` unwrapped,
  runtime failures wrapped as `ValueError('%r while evaluating\n%r')`),
  `const_eval` (CONST-level whitelist, doctest ported), `test_python_expr` (same
  message shape, SyntaxError `(filename, lineno, offset, error_line)` detail),
  `check_values`, `wrap_module`, `_import`, `_UNSAFE_ATTRIBUTES`, `_BLACKLIST`,
  `_CONST_OPCODES`/`_EXPR_OPCODES`/`_SAFE_OPCODES` as CPython opcode-*name* sets,
  `to_opcodes`, `assert_no_dunder_name`, `assert_valid_codeobj` (every AST node
  maps back to its CPython opcode names; forbidden constructs give the same
  `ValueError("forbidden opcode(s) in %r: ...")` message), the pre-wrapped
  `datetime`/`dateutil`/`json`/`time` modules
- runtime.rs: `UnsafePolicy` (DISABLE/LOG/RAISE/TERMINATE, read from
  `odoo::config["unsafe_policy"]`), `unsafe_policy()` (cached), the `UnsafeError`
  family as `PyExceptionKind::Unsafe*`, `handle_unsafe_error`, `safe_call`,
  `PyError` (the SyntaxError/ValueError/NameError/... stand-ins, with `repr()`
  shaped like Python's `%r` of an exception and the SyntaxError detail tuple)
- expression.rs: `expr_eval` with the `_ExprEval` whitelist: `_safe_pow`
  (exponent > 1024 -> `ValueError("Exponent too large")`), `_BIN_OPS`
  (Add/Sub/Mult/Div/Mod/Pow/FloorDiv), `_UNARY_OPS` (Not/UAdd/USub),
  `_COMPARE_OPS` (incl. In/NotIn/Is/IsNot, chained), `_ALLOWED_CALLS`
  (max/min/round/float/int/set only, no kwargs, Name-only callee),
  `_BOOL_OP_SHORT_CIRCUIT_TEST` semantics, Dict/Set/List/Tuple/Subscript/Slice,
  IfExp, Name (KeyError -> `NameError(node.id)`), Constant type check, and the
  exact error kinds/messages ("Unsupported operator: BitAnd",
  "Unsupported syntax: Lambda", "Dict unpacking is not supported",
  "Expression cannot be empty", ...)
- lexer.rs / parser.rs / ast.rs: the Python-subset tokenizer (INDENT/DEDENT,
  bracket continuation, line joins, all string flavours incl. raw/bytes/f-strings,
  int/hex/oct/bin/float literals) and recursive-descent parser for the whitelisted
  grammar; constructs CPython compiles but blacklists (`import`, `class`,
  `global`, `x.y = ...`, `with`, `del d[k]`, `async`) are *parsed* and rejected by
  `assert_valid_codeobj` with their opcode names, exactly like the Python source
- eval.rs / ops.rs / builtins.rs: the evaluator — Python-semantics operators
  (floor-division/modulo signs, `str % tuple|dict` formatting, f-string format
  spec subset, date/datetime/timedelta arithmetic), statement execution
  (assign/aug-assign/if/while/for[-else]/break/continue/pass/def/lambda/decorators/
  return/raise/try-except-else-finally/assert/del, unpacking incl. starred),
  comprehensions (list/set/dict), closures with late binding, defaults evaluated
  at def time, `*args`/`**kwargs`, and the `_BUILTINS` whitelist
  (abs/min/max/sum/round/len/repr/sorted/all/any/ord/chr/divmod/isinstance/range/
  xrange/map/filter/reduce/enumerate/zip + constructors str/unicode/int/float/
  bool/bytes/list/tuple/dict/set/Exception + `datetime.date/datetime/timedelta`,
  `time.struct_time`, `dateutil.relativedelta.relativedelta`, MO..SU,
  `json.loads/dumps`, `time.time/strptime/strftime/sleep`,
  `dateutil.parser.parse/isoparse`, `dateutil.tz.gettz`) plus the attribute/method
  surface of dict/str/list/tuple/set/bytes/date/datetime/timedelta values,
  `range`, `struct_time` and the minimal `relativedelta` (months with day
  clamping, weeks/days/hours/minutes/seconds/microseconds, weekday jump)
- tests.rs: 57 tests — the `const_eval` doctest, the `expr_eval` doctest examples,
  Odoo usage shapes (domain strings, `parent.name`, `ctx.get(...)`,
  `datetime.datetime.now()`, `context`-module expressions), operators, literals,
  comprehensions, f-strings/`%`-formatting, builtins, str/list/dict methods,
  exec mode (assignments with write-back, if/for/while[-else], def/lambda/
  closures, try/except/else/finally, raise/Exception args, unpacking, del),
  and the must-reject set (`__import__`, `().__class__`, `_UNSAFE_ATTRIBUTES`,
  `open`/`eval`/`exec`/`getattr`/..., `import`/`class`/`global`/STORE_ATTR/
  DELETE_SUBSCR/SETUP_WITH/GET_AWAITABLE, forged callable markers, complex
  literals, infinite recursion)
## Not ported (todo!() in code)
- none — every symbol has an implementation, a Drop note below, or is covered by
  a documented structural replacement
## Dropped (no Rust equivalent needed)
- `unsafe_eval = eval` — the alias for the real Python `eval`; the Rust
  interpreter *is* the evaluator
- `_ALLOWED_MODULES` + the `sys.modules` pre-import of `_ALLOWED_MODULES` — no
  module registry exists; `_import` therefore always raises the ImportError
  message (Python succeeded for the pre-imported `math`/`time`/`_strptime`)
- runtime.py `_SafeTransformer` (`_safe_eval_call` rewriting), `_SafeChecker`
  (JSON-encoder object checks), `_SafeWhitelist` (qualified-name regexes),
  `_SafeGenerator`/`safe_gen_wrapper`, `sys.monitoring` registration,
  `add_monitoring`, `_MONITORING_BUILTINS`, `assert_safe_context`,
  `monitoring_call` — their job is validating *arbitrary Python objects* by
  qualified name; Rust values are plain `Value`s and every callable is
  whitelisted by construction, so there is nothing to check. `safe_transform`
  was also dropped (identity on the Rust AST); `visit_Try`'s bare-except rule is
  not enforced (bare `except:` is allowed, as with the default DISABLE policy)
- evaluation.py `__all__` list — Rust module visibility replaces it
- Python `map`/`filter`/`zip`/`enumerate` laziness — eager lists (no `next`/`iter`
  builtins in `_BUILTINS`, so the difference is not observable in safe_eval)
- `sys.monitoring`/`functools.cache`-style machinery in `unsafe_policy()` —
  replaced by `once_cell::Lazy` reading `odoo::config`
## Deviations from the Python behaviour
- **Bytecode checks are structural**: `to_opcodes` yields opcode *names* (no
  bytecode numbers); `compile_codeobj` parses; `assert_valid_codeobj` walks the
  AST and rejects nodes whose CPython opcodes are outside the whitelist, with the
  same messages (`forbidden opcode(s) in %r: BINARY_OP`, `Access to forbidden
  name %r (%r)`). The parser accepts a slightly stricter superset: dunder names
  are rejected in *all* identifiers (CPython only checks `co_names`, so a dunder
  parameter name inside a function would slip through there — stricter is safer).
- **Callable values**: `Value` has no callable variant; lambdas, `def`s, bound
  methods and whitelisted builtins are marked `Value::Object`s
  (`{"__odoo_builtin__": <fq-name>}`, `{"__odoo_function__": [<idx>, <name>]}`,
  `{"__odoo_method__": [<receiver>, <method-id>]}`). A forged marker can only
  reach entries of the (whitelisted) builtin registry or the interpreter's
  function table, so it grants nothing beyond direct name access. Functions
  defined in one `safe_eval` call do not survive into the next (the function
  table is per-interpreter).
- **Values are trees, not aliased objects**: variable reads copy. Item
  assignment (`d['x'] = 1`, `d['a'][0] = v`) and mutating method calls
  (`lst.append`, `d.update`, ...) write back through the *name path* of the
  receiver, so the common patterns behave like Python, but two names bound to
  the same list are independent (`e = d; d['x'] = 1` leaves `e` unchanged).
  Mutations on temporaries (`f().append(x)`) are invisible — as in Python.
- **dict keys are strings**: `Value::Object` keys are `String`; non-string keys
  are normalised (`1` and `"1"` collide, iteration yields strings). Odoo's
  safe_eval payloads use string keys.
- **ints are i64**: Python bignums are not emulated; overflow raises an
  `OverflowError`-style error ("integer result too large"). `2 ** 100` fails
  where Python succeeds; `_safe_pow`'s exponent>1024 limit and complex-result
  TypeError are ported exactly.
- **Recursion caps**: `MAX_CALL_DEPTH = 24` / `MAX_EVAL_DEPTH = 48` (Python's
  limit is ~1000). The tree-walking evaluator has much fatter Rust frames per
  Python frame and runtime threads have 2 MiB stacks; the caps make the guard
  ("maximum recursion depth exceeded") fire long before the Rust stack dies.
- **Generators are not supported**: `yield`/`yield from`/generator expressions
  parse but raise `RuntimeError("generators are not supported (Rust safe_eval)")`
  when executed. Everything else in `_SAFE_OPCODES` (calls, try/except, closures,
  f-strings, comprehensions) is supported.
- **Aware datetimes / `datetime.time`**: `Value` has no time-of-day or tzinfo
  representation. `datetime.time`/`tzinfo`/`timezone(...)` raise a TypeError;
  `datetime.timezone.utc` / `dateutil.tz.UTC` / `gettz(name)` produce tz markers,
  `astimezone(tz)` converts the naive-UTC datetime to the zone's wall clock
  (chrono-tz), `now(tz)` likewise; `replace(tzinfo=...)` ignores the argument.
- **`set` is a deduplicated `Value::Array`** (also for set literals and
  `expr_eval`'s `OrderedSet`); repr shows `[...]` not `{...}`.
- **`__import__`**: reachable only as a dunder-forbidden name in CPython too;
  in the port it always raises ImportError with the Python message (no
  `sys.modules`).
- **Exception bubbling**: `ZeroDivisionError` bubbles out of `safe_eval`
  unwrapped (message preserved: "division by zero"); the `odoo.exceptions`
  user errors can only come from Rust-side callables and are carried as
  `OdooError`s (never wrapped). All other runtime failures are wrapped as
  `ValueError('%r while evaluating\n%r')` — the message embeds the exception
  repr (`KeyError('k') while evaluating\n"expr"`).
- **`safe_eval` signature**: the Odoo 20 source is authoritative
  (`safe_eval(expr, /, context=None, *, mode="eval", filename=None)`); the
  pre-17 `globals/locals/nocopy/locals_builtins` parameters mentioned in the
  task description do not exist in this source and were not invented.
- **`check_values`** is a no-op: Python rejects `types.ModuleType` values;
  Rust has no module objects (wrapped modules are the allowed stand-ins).
- **`test_python_expr`** returns `Option<String>` (`None` = Python's `False`);
  SyntaxError messages keep the `%s : %s at line %d\n%s` shape.
- **`expr_eval` attributes**: `visit_Attribute` in Python requires an ORM
  recordset (`odoo.models.BaseModel` — above this crate in the layering); the
  port reads keys of `Value::Object` (how record field caches travel here),
  with `_name` used in the AttributeError message when present.
- **`wrap_module`** takes `(module_name, [(attribute, Value)])` instead of the
  live module object; the pre-wrapped modules are functions `datetime_module()`,
  `dateutil_module()`, `json_module()`, `time_module()`. `rrule`/`rruleset`/
  `rrulestr` are exposed as attributes (whitelist fidelity) but calling them
  raises "dateutil.rrule is not supported in the Rust safe_eval" (full rrule is
  out of scope; the task asked for a minimal relativedelta).
- **`str %` / f-string specs**: a common subset of CPython's formatting
  (`%s %r %d %f %.Nf %e %g %x %X %o %c %%`, `%(name)s`, width/zero-pad/left
  align; format specs: fill/align/sign/0/width/comma/.precision/d/f/e/g/x/X/o/b/%).
- `time.strptime` returns a `struct_time` marked object supporting index,
  iteration and `tm_*` attributes (Python's tuple subclass).
## Dependencies added
- none beyond the unit crate's list (chrono, chrono-tz, once_cell, indexmap,
  serde_json, odoo — all already declared in both Cargo.tomls)
## For the integrator
- The `relativedelta` implementation is minimal (relative fields + weekday jump
  approximation); `odoo_tools::date_utils::RelativeDelta` (unit tools-a) should
  replace `builtins::apply_relativedelta` when available. — Update
  (tools-integration): `rendering_tools::relativedelta_proxy` now builds the
  real `date_utils::RelativeDelta`; the interpreter-internal
  `apply_relativedelta` is intentionally kept (the evaluator works on marked
  `Value` objects, not on `RelativeDelta` values).
- `expr_eval`'s `visit_Attribute` is Object-key based; revisit once a real
  recordset value exists in the ORM crate (Python checks `isinstance(obj,
  BaseModel)` and calls `field.__get__(obj)`).
- Wrapped modules are per-call constructed values; if another unit needs to
  detect them, use `eval::marker(v, eval::M_MODULE)`.
- `unsafe_policy()` reads `config().get("unsafe_policy")` once per process
  (`once_cell::Lazy`); a config change after first use is not observed (Python
  caches with `functools.cache` too).
- Verified with: `u.cmd tools-c check` (zero errors, zero warnings) and
  `u.cmd tools-c test` (57 passed, 0 failed).
