# Porting guide: Python (Odoo 20) → Rust (this repository)

How Python constructs in the Odoo source map onto Rust here. Follow it unless
your task says otherwise; when something is not covered, pick the closest idiom
already used in neighbouring code and mention it in your status file.

## 1. Files and names

- One Rust file per Python file, same name: `odoo/tools/misc.py` →
  `crates/core/odoo-tools/src/misc.rs` (`odoo_tools::misc`); a Python package
  `odoo/tools/safe_eval/` → `src/safe_eval/mod.rs` + `src/safe_eval/<file>.rs`.
- The first lines of every Rust file say which Python file it ports.
- Functions keep their name, parameter names, order and docstring (English).
- Classes → `struct` + `impl`. Class attributes → constants or fields.
  `@staticmethod`/`@classmethod` → associated functions.
- Dunders: `__str__`/`__repr__` → `Display`/`Debug` (use `Value::py_repr` where
  Python's `repr` shape matters), `__eq__` → `PartialEq`, `__hash__` → `Hash`,
  `__iter__` → `Iterator`, `__len__` → `len()`, `__contains__` → `contains()`,
  `__getitem__` → `get()`, `__bool__` → `is_truthy()`/`is_empty()`,
  `__enter__`/`__exit__` → a method that takes the body as a closure
  (`Cursor::in_savepoint(|cr| async move { .. })`).

## 2. Imports

```rust
use odoo::prelude::*;   // Value, Object, Vals, null, v!, vals!, ObjectExt, FromValue,
                        // TimeDelta, Command, OdooError, OdooResult, SqlError
```
Then the other crates you need (`odoo_tools::...`). Start every file with the prelude:
`null` in `v!`/`vals!` literals only resolves when it is in scope.

## 3. Values

Python code is full of variables that may hold anything; `Value` is their stand-in.

| Python | Rust |
|---|---|
| `None`, `True`, `3`, `2.5`, `"x"`, `b"..."` | `Value::Null` (`null`), `Value::from(true)`, `Value::from(3)`, `Value::from(2.5)`, `Value::from("x")`, `Value::binary(b)` |
| `{"a": 1, "b": [1, 2]}` | `v!({"a": 1, "b": v!([1, 2])})` (nested dict/list are wrapped in `v!` too) |
| `[1, "x"]`, `(1, 2)` | `v!([1, "x"])`, `Value::from((1, 2))` (a `Value::Tuple`) |
| a dict of field values for `create`/`write` | `vals!{"name": "x", "qty": 2, "note": null}` |
| `d["k"]`, `d.get("k")` | `d.get("k")` → `Option<&Value>`; `d.idx(0)` for a list |
| `d["k"]` expecting a type | `d.str("k")?`, `.string("k")?`, `.int("k")?`, `.float("k")?`, `.bool("k")?`, `.ids("k")?`, `.array("k")?`, `.object("k")?`, `.date("k")?`, `.datetime("k")?`, `.binary("k")?`, `.val::<T>("k")?` — error if missing or of another type |
| optional variant of the above | `.opt_str("k")?` → `Option<&str>`: `None` when missing or `null` |
| `if value:` / `if not value:` | `if value.is_truthy()` / `if !value.is_truthy()` (Python truthiness) |
| `value is None` | `value.is_null()` |
| `int(value)` | `value.to_i64()` → `Option<i64>` (`None` where Python raises) |
| `float(value)` | `value.to_f64()` |
| `bool(value)` | `value.is_truthy()` |
| `str(value)` | `value.to_string()` (Python `str` shapes: `True`, `None`, `1.0`) |
| `repr(value)` | `value.py_repr()` |
| `value == other` | `value.py_eq(other)` (numbers compare loosely: `True == 1`) |
| `value < other` | `value.py_cmp(other)` → `Option<Ordering>` |
| `isinstance(v, str)` | `v.as_str().is_some()` / `matches!(v, Value::Str(_))` |
| `isinstance(v, (int, float))` | `v.is_number()` |
| JSON | `value.to_json()` / `Value::from_json(j)` |

Typed locals are preferred where Python is de facto typed: `let qty: f64 = vals.float("qty")?;`.

## 4. Errors

| Python | Rust |
|---|---|
| `raise UserError(msg)` | `return Err(OdooError::user(msg))` |
| `ValidationError`, `AccessError`, `AccessDenied`, `MissingError` | `OdooError::validation(msg)`, `.access(msg)`, `.access_denied()`, `.missing(msg)` |
| `ValueError`, `KeyError`, `RuntimeError`, `TypeError`, `NotImplementedError` | `OdooError::internal(msg)` |
| `except UserError as e:` | `Err(e) if e.is_user_error() => ..` (covers the four subclasses) |
| `except Exception:` | `Err(_) => ..` |
| `assert cond, msg` | code callers rely on: `if !cond { return Err(OdooError::internal(msg)) }`; internal invariant: `debug_assert!(cond, "msg")` |
| fallible function | `-> OdooResult<T>` and `?` |

Messages stay as in the Python source (translated with `_()` → keep the English text).

## 5. Strings

- f-strings and `"%s" % x` → `format!("{x}")`; `"{a}{b}".format(..)` → `format!("{a}{b}")`.
- `_("Some text")` → `"Some text"`; `_("Hello %s") % name` → `format!("Hello {name}")`.
- `strip/lstrip/rstrip` → `trim/trim_start/trim_end`; `lower/upper` → `to_lowercase/to_uppercase`;
  `startswith/endswith` → `starts_with/ends_with`; `split`/`rsplit` → `splitn`/`rsplitn`/`split`;
  `find` → `find`; `replace` → `replace`; `join` → `join`.
- `re`: `regex::Regex`, compiled once: `static RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"..").unwrap());`
  (Python named groups `(?P<name>..)` → `(?<name>..)`).
- `html.escape`/`unescape` → `html_escape::{escape_str, decode_html_entities}`.

## 6. Collections

| Python | Rust |
|---|---|
| `list` of one type | `Vec<T>`; of anything `Vec<Value>` |
| `dict` | `IndexMap<String, T>` (`Object` is `IndexMap<String, Value>`); `HashMap` when order is irrelevant |
| `OrderedDict` | `IndexMap` |
| `set` | `HashSet` / `BTreeSet` (ordered) |
| `defaultdict(list)` | `HashMap<K, Vec<V>>` + `entry(k).or_default()` |
| comprehension | `iter().map(..).filter(..).collect::<Vec<_>>()` |
| generator | `impl Iterator<Item = T>` |
| `enumerate`, `zip`, `sorted(key=..)`, `any`, `all`, `sum` | same names (`sort_by_key`, `any`, `all`, `sum`) |
| `sorted(data, key=lambda r: (r[0], r[1]))` | `sort_by(|a, b| a.py_cmp(b).unwrap_or(Ordering::Equal))` on `Value`s |

## 7. Dates and times

| Python | Rust |
|---|---|
| `datetime.date` | `chrono::NaiveDate` (in a `Value`: `Value::Date`) |
| naive `datetime.datetime` | `chrono::NaiveDateTime` (`Value::Datetime`), always naive UTC like Odoo stores them |
| `datetime.timedelta` | `odoo::TimeDelta` (`Value::Timedelta`): microsecond resolution, Python-normalized (`days()`, `seconds()`, `total_seconds()`) |
| `date.today()` (`fields.Date.today()`) | `chrono::Local::now().date_naive()` |
| `datetime.now()` (`fields.Datetime.now()`) | `chrono::Local::now().naive_local()` |
| `relativedelta(months=.., days=.., ..)` | `odoo_tools::date_utils::RelativeDelta` (see that module) |
| `dt.strftime("%Y-%m-%d %H:%M:%S")` | `dt.format("%Y-%m-%d %H:%M:%S")` (chrono uses nearly the same letters; microseconds `%.6f`) |
| `datetime.strptime(s, fmt)` | `NaiveDateTime::parse_from_str(s, fmt)`; loose server-format parsing: `odoo::value::parse_datetime` / `parse_date` |
| `pytz.timezone(name)`, `zoneinfo.ZoneInfo(name)` | `chrono_tz::Tz::from_str(name)` |

## 8. Files, processes, environment

| Python | Rust |
|---|---|
| `open(p).read()` | `std::fs::read_to_string(p)?` |
| `open(p, 'rb').read()` | `std::fs::read(p)?` |
| `os.path.join` | `Path::new(a).join(b)`; `display()` to format |
| `os.makedirs(p, exist_ok=True)` | `std::fs::create_dir_all(p)?` |
| `tempfile.NamedTemporaryFile` | `tempfile::NamedTempFile` |
| `subprocess.run([...])` | `std::process::Command::new(..).args(..).output()?` |
| `os.environ.get("X")` | `std::env::var("X").ok()` |
| `config["db_host"]`, `config.get("x", default)` | `odoo::config::config().db_host` (typed fields), or `odoo::config::config().get("x")` → `Value` |
| `base64.b64encode(b)` | `base64::engine::general_purpose::STANDARD.encode(b)` |
| `hashlib.md5(b).hexdigest()` | `md5::Md5::digest(b)` (`format!("{:x}", digest)`) |
| `uuid.uuid4()` | `uuid::Uuid::new_v4()` |

## 9. SQL

Queries keep their Python text, placeholders included: they are rendered exactly like psycopg2 does.

```python
self.env.cr.execute("SELECT id FROM res_partner WHERE name = %s AND id IN %s", [name, tuple(ids)])
self.env.cr.execute("UPDATE t SET x = %(x)s", {'x': 3})
rows = self.env.cr.fetchall()        # list of tuples
row = self.env.cr.fetchone()         # tuple or None
data = self.env.cr.dictfetchall()    # list of dicts
n = self.env.cr.rowcount
```
```rust
let cr = env.cr();                                   // Cursor: cheap to clone, all methods &self
cr.execute("SELECT id FROM res_partner WHERE name = %s AND id IN %s",
           &[name.into(), Value::Tuple(ids)]).await?; // IN %s takes a tuple
cr.execute_named("UPDATE t SET x = %(x)s", &params).await?;
let rows: Vec<Vec<Value>> = cr.fetchall().await?;
let row: Option<Vec<Value>> = cr.fetchone().await?;
let data: Vec<Object> = cr.dictfetchall().await?;
let n = cr.rowcount().await;
let now = cr.now().await?;                            // cr.now()
cr.in_savepoint(|cr| async move { /* .. */ Ok(()) }).await?;   // with cr.savepoint():
```
- `%s` positional, `%(name)s` named, `%%` for a literal percent outside strings.
- Parameter kinds: `Value::Array` → `ARRAY[..]`, `Value::Tuple` → `(..)`, `Value::Object` → its JSON as a string,
  `Value::Binary` → `'\x..'::bytea`, `Date`/`Datetime`/`Timedelta` → quoted with a cast, `null` → `NULL`.
- Results are decoded by PostgreSQL column type: integers → `Value::Int`, `numeric`/floats → `Value::Float`
  (Odoo registers numeric as float), `bool`, `bytea`, `date`, `timestamp`, `json`/`jsonb`, arrays.
- `cr.execute_raw(sql)` runs already-rendered SQL; `odoo::sql_db::mogrify(sql, params)` only renders.

## 10. Logging

`_logger = logging.getLogger(__name__)` then `_logger.info("...")` → `log::info!("...")`
(the module path is the logger name). `odoo::netsvc::Logger::new("odoo.modules.loading")`
only when code needs a logger object.

## 11. Async

- Anything that touches the database or the network is `async fn` returning `OdooResult<T>`.
- Pure functions stay synchronous. Do not introduce blocking I/O in async code.

## 12. Tests

- Python doctests and the examples in docstrings → `#[cfg(test)] mod tests` next to the code.
- Odoo's test suites (`tests/` directories) are ported only when a task asks for them.

## 13. What is deliberately not ported

List these in the status file under "Dropped" rather than writing a stub:
- Python-specific machinery: monkeypatches (`odoo/_monkeypatches`), `upgrade_code/`
  (scripts that rewrite Python/JS sources between Odoo versions), `import` hooks, GC tuning,
  `sys.settrace` profiling, anything that exists only to make a Python library behave.
- Server-side rendering of the web client's build pipeline is out of scope until the
  asset bundle is ported; the web client's JavaScript is served as static files.

## 14. Models, controllers, the registry

ORM code and HTTP code have their own contracts, with the idiom tables to use
while porting:

- Models, fields, recordsets, environments, the registry: `docs/ORM_DESIGN.md`
  (§5 the calling convention, §6 the recordset API, §11 the idiom table).
- Requests, routes, dispatchers, sessions: `docs/HTTP_DESIGN.md`.
- Cross-crate cycles of the Python tree (registry ↔ module loader, http ↔ RPC
  services) are cut with hooks set once at server start; never add a dependency
  on a crate above yours.
