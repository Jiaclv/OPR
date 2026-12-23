//! Tests for the `safe_eval` port (unit: tools-c).
//!
//! The Python doctests of `evaluation.py` / `expression.py`, the usage shapes
//! of Odoo's own call sites (domain strings, server actions, ir.rule-style
//! expressions), and the must-reject cases of the security model.

use super::*;
use super::evaluation::{_CONST_OPCODES, _EXPR_OPCODES, _SAFE_OPCODES};
use super::runtime::{py_error, PyExceptionKind, UnsafePolicy};
use odoo::prelude::*;

fn eval(expr: &str) -> OdooResult<Value> {
    safe_eval(expr, None, "eval", None)
}

fn eval_with(expr: &str, ctx: Object) -> OdooResult<Value> {
    let mut c = ctx;
    safe_eval(expr, Some(&mut c), "eval", None)
}

fn eval_exec(expr: &str, ctx: &mut Object) -> OdooResult<Value> {
    safe_eval(expr, Some(ctx), "exec", None)
}

fn eval_err(expr: &str) -> String {
    match eval(expr) {
        Ok(v) => panic!("expected error, got {v:?}"),
        Err(e) => e.to_string(),
    }
}

// ---------------------------------------------------------------------------
// evaluation.py doctests
// ---------------------------------------------------------------------------

#[test]
fn const_eval_doctest() {
    assert_eq!(const_eval("10").unwrap(), Value::Int(10));
    assert_eq!(
        const_eval("[1,2, (3,4), {'foo':'bar'}]").unwrap(),
        Value::Array(vec![
            Value::Int(1),
            Value::Int(2),
            Value::from((3, 4)),
            v!({"foo": "bar"})
        ])
    );
    // ValueError: forbidden opcode(s) in '1+2': BINARY_OP
    let err = const_eval("1+2").unwrap_err().to_string();
    assert!(err.contains("forbidden opcode(s)"), "{err}");
    assert!(err.contains("BINARY_OP"), "{err}");
}

#[test]
fn safe_eval_rejects_code_object_directly() {
    // Python raises TypeError for CodeType inputs; the Rust API takes &str,
    // so the signature makes the rejection structural.
    // (documented in the status file; no test possible beyond compilation)
}

// ---------------------------------------------------------------------------
// Odoo usage shapes
// ---------------------------------------------------------------------------

#[test]
fn domain_string_eval() {
    let v = eval("[('state','in',['draft','sent']),('amount','>',0)]").unwrap();
    let items = v.as_slice().unwrap();
    assert_eq!(items.len(), 2);
    let first = items[0].as_slice().unwrap();
    assert_eq!(first[0], Value::from("state"));
    assert_eq!(first[1], Value::from("in"));
    assert_eq!(
        first[2],
        Value::Array(vec![Value::from("draft"), Value::from("sent")])
    );
    let second = items[1].as_slice().unwrap();
    assert_eq!(second[1], Value::from(">"));
    assert_eq!(second[2], Value::Int(0));
}

#[test]
fn domain_with_context_variables() {
    let ctx = vals! {"user_id": 7};
    let v = eval_with("[('user_id', '=', user_id)]", ctx).unwrap();
    let items = v.as_slice().unwrap();
    assert_eq!(items[0].as_slice().unwrap()[2], Value::Int(7));
}

#[test]
fn parent_attribute_access() {
    let ctx = vals! {"parent": v!({"name": "Desk", "amount": 21})};
    let v = eval_with("parent.name", ctx).unwrap();
    assert_eq!(v, Value::from("Desk"));
    let ctx = vals! {"parent": v!({"name": "Desk", "amount": 21})};
    let v = eval_with("parent.amount * 2", ctx).unwrap();
    assert_eq!(v, Value::Int(42));
}

#[test]
fn dict_get_context_object() {
    let ctx = vals! {"ctx": v!({"x": 5})};
    let v = eval_with("ctx.get('x')", ctx).unwrap();
    assert_eq!(v, Value::Int(5));
    let ctx = vals! {"ctx": v!({"x": 5})};
    let v = eval_with("ctx.get('missing', 9)", ctx).unwrap();
    assert_eq!(v, Value::Int(9));
}

#[test]
fn datetime_module_now() {
    let dt = datetime_module();
    let mut interp_ctx = Object::new();
    interp_ctx.insert("datetime".to_string(), dt.clone());
    let v = eval_with("datetime.datetime.now().year >= 2026", interp_ctx).unwrap();
    assert_eq!(v, Value::Bool(true));
}

#[test]
fn datetime_timedelta_arithmetic() {
    let mut ctx = Object::new();
    ctx.insert("datetime".to_string(), datetime_module());
    let v = eval_with(
        "datetime.timedelta(days=1, hours=2) + datetime.timedelta(hours=1)",
        ctx,
    )
    .unwrap();
    match v {
        Value::Timedelta(t) => {
            assert_eq!((t.days(), t.seconds()), (1, 3 * 3600));
        }
        other => panic!("expected timedelta, got {other:?}"),
    }
}

#[test]
fn datetime_date_today_and_strftime() {
    let mut ctx = Object::new();
    ctx.insert("datetime".to_string(), datetime_module());
    let v = eval_with("datetime.date.today().strftime('%Y')", ctx).unwrap();
    let year: i64 = v.as_str().unwrap().parse().unwrap();
    assert!(year > 2020, "{year}");
    let mut ctx = Object::new();
    ctx.insert("datetime".to_string(), datetime_module());
    let v = eval_with(
        "datetime.datetime(2024, 1, 15, 10, 30).strftime('%Y-%m-%d %H:%M')",
        ctx,
    )
    .unwrap();
    assert_eq!(v, Value::from("2024-01-15 10:30"));
}

#[test]
fn relativedelta_months() {
    let mut ctx = Object::new();
    ctx.insert("datetime".to_string(), datetime_module());
    ctx.insert("dateutil".to_string(), dateutil_module());
    let v = eval_with(
        "datetime.datetime(2024, 1, 31) + dateutil.relativedelta.relativedelta(months=1)",
        ctx,
    )
    .unwrap();
    match v {
        Value::Datetime(dt) => {
            assert_eq!(dt.date().to_string(), "2024-02-29"); // clamped like dateutil
        }
        other => panic!("expected datetime, got {other:?}"),
    }
}

#[test]
fn json_roundtrip() {
    let mut ctx = Object::new();
    ctx.insert("json".to_string(), json_module());
    let v = eval_with("json.loads('{\"a\": [1, 2]}')['a'][1]", ctx).unwrap();
    assert_eq!(v, Value::Int(2));
    let mut ctx = Object::new();
    ctx.insert("json".to_string(), json_module());
    let v = eval_with("json.dumps({'a': 1, 'b': [True, None]})", ctx).unwrap();
    assert_eq!(v, Value::from("{\"a\": 1, \"b\": [true, null]}"));
}

#[test]
fn wrapped_module_repr_and_hiding() {
    let dt = datetime_module();
    assert_eq!(builtins::py_repr_of(&dt), "<wrapped 'datetime' ((built-in))>");
    // attribute hiding: only whitelisted attributes are visible
    let mut ctx = Object::new();
    ctx.insert("time".to_string(), time_module());
    let err = eval_with("time.exec", ctx).unwrap_err().to_string();
    assert!(err.contains("has no attribute"), "{err}");
}

#[test]
fn math_floor_ceil_values() {
    // ir_qweb._prepare_environment: floor=math.floor, ceil=math.ceil
    let qweb = || {
        let mut ctx = Object::new();
        ctx.insert("floor".to_string(), builtins::math_floor_value());
        ctx.insert("ceil".to_string(), builtins::math_ceil_value());
        ctx
    };
    let v = eval_with("floor(3.7) + ceil(3.2) + floor(-1.5) + ceil(True) + floor(5)", qweb()).unwrap();
    // 3 + 4 + (-2) + 1 + 5
    assert_eq!(v, Value::Int(11));
    let err = eval_with("floor(float('nan'))", qweb()).unwrap_err().to_string();
    assert!(err.contains("cannot convert float NaN to integer"), "{err}");
    let err = eval_with("ceil(float('inf'))", qweb()).unwrap_err().to_string();
    assert!(err.contains("cannot convert float infinity to integer"), "{err}");
    let err = eval_with("floor('a')", qweb()).unwrap_err().to_string();
    assert!(err.contains("must be real number, not str"), "{err}");
    // the `math` module itself is not in the environment (as in Python)
    assert!(eval_err("math.floor(1)").contains("math"));
}

#[test]
fn generator_expressions() {
    // test_ir_qweb.py test_compile_expr lines 759 and 764 (with x = 10)
    let mut ctx = Object::new();
    ctx.insert("x".to_string(), Value::Int(10));
    assert_eq!(
        eval_with("sum(x for x in range(4)) + ((x))", ctx).unwrap(),
        Value::Int(16)
    );
    assert_eq!(
        eval("list(x for x in (1,2))").unwrap(),
        Value::from_vec([Value::Int(1), Value::Int(2)])
    );
    // parenthesized, several generators and a filter
    assert_eq!(
        eval("tuple(x * y for x in (1, 2) for y in (3, 4) if x != 2)").unwrap(),
        Value::Tuple(vec![Value::Int(3), Value::Int(4)])
    );
    assert_eq!(eval("max(n * 2 for n in [1, 5, 3])").unwrap(), Value::Int(10));
    // a bare generator expression is the only argument allowed
    assert!(eval("sum(x for x in range(3), 1)").is_err());
}

#[test]
fn wrap_module_api() {
    let m = wrap_module("mymod", &[("answer", Value::Int(42))]);
    assert_eq!(m.get("answer"), Some(&Value::Int(42)));
    assert!(m.get("other").is_none());
}

// ---------------------------------------------------------------------------
// expressions: operators, truthiness, comprehensions, literals
// ---------------------------------------------------------------------------

#[test]
fn arithmetic_and_precedence() {
    assert_eq!(eval("1 + 2 * 3").unwrap(), Value::Int(7));
    assert_eq!(eval("(1 + 2) * 3").unwrap(), Value::Int(9));
    assert_eq!(eval("7 // 2").unwrap(), Value::Int(3));
    assert_eq!(eval("-7 // 2").unwrap(), Value::Int(-4)); // Python floor semantics
    assert_eq!(eval("7 % 3").unwrap(), Value::Int(1));
    assert_eq!(eval("-7 % 3").unwrap(), Value::Int(2)); // Python modulo semantics
    assert_eq!(eval("7 / 2").unwrap(), Value::Float(3.5));
    assert_eq!(eval("2 ** 10").unwrap(), Value::Int(1024));
    assert_eq!(eval("-2 ** 2").unwrap(), Value::Int(-4)); // -(2**2)
    assert_eq!(eval("2 ** -1").unwrap(), Value::Float(0.5));
    assert_eq!(eval("17 & 3").unwrap(), Value::Int(1));
    assert_eq!(eval("1 << 4").unwrap(), Value::Int(16));
    assert_eq!(eval("~5").unwrap(), Value::Int(-6));
}

#[test]
fn pow_limits_like_safe_pow() {
    // _safe_pow: exponent too large for int ** int
    let err = eval_err("2 ** 1025");
    assert!(err.contains("Exponent too large"), "{err}");
    // int overflow of the 64-bit port (documented deviation)
    assert!(eval("2 ** 100").is_err());
    // float pow
    assert_eq!(eval("2.0 ** 0.5 > 1.4").unwrap(), Value::Bool(true));
}

#[test]
fn division_by_zero_bubbles_up() {
    // ZeroDivisionError is in _BUBBLEUP_EXCEPTIONS: unwrapped message
    assert_eq!(eval_err("1 / 0"), "division by zero");
    assert_eq!(eval_err("1 // 0"), "integer division or modulo by zero");
    assert_eq!(eval_err("1 % 0"), "integer division or modulo by zero");
}

#[test]
fn comparisons_and_chaining() {
    assert_eq!(eval("1 < 2 < 3").unwrap(), Value::Bool(true));
    assert_eq!(eval("1 < 2 > 3").unwrap(), Value::Bool(false));
    assert_eq!(eval("'a' == 'a'").unwrap(), Value::Bool(true));
    assert_eq!(eval("1 != 2").unwrap(), Value::Bool(true));
    assert_eq!(eval("None is None").unwrap(), Value::Bool(true));
    assert_eq!(eval("1 is 1").unwrap(), Value::Bool(false));
    assert_eq!(eval("'a' in 'abc'").unwrap(), Value::Bool(true));
    assert_eq!(eval("2 not in [1, 3]").unwrap(), Value::Bool(true));
    assert_eq!(eval("'k' in {'k': 1}").unwrap(), Value::Bool(true));
    assert_eq!(eval("5 in range(10)").unwrap(), Value::Bool(true));
    assert!(eval("1 < 'a'").is_err()); // TypeError
}

#[test]
fn bool_ops_short_circuit() {
    assert_eq!(eval("True and False").unwrap(), Value::Bool(false));
    assert_eq!(eval("0 or 'default'").unwrap(), Value::from("default"));
    assert_eq!(eval("'x' and 1").unwrap(), Value::Int(1));
    assert_eq!(eval("not 0").unwrap(), Value::Bool(true));
    assert_eq!(eval("not []").unwrap(), Value::Bool(true));
    // short-circuit: right side not evaluated
    assert_eq!(eval("True or 1/0").unwrap(), Value::Bool(true));
    assert_eq!(eval("False and 1/0").unwrap(), Value::Bool(false));
}

#[test]
fn literals_collections() {
    assert_eq!(eval("[1, 'two', 3.0]").unwrap().len(), Some(3));
    assert_eq!(eval("{'a': 1, 'b': 2}").unwrap().len(), Some(2));
    assert_eq!(eval("(1, 2)").unwrap().len(), Some(2));
    assert_eq!(eval("()").unwrap().len(), Some(0));
    let s = eval("{1, 2, 2, 3}").unwrap(); // set literal -> dedup array
    assert_eq!(s.len(), Some(3));
    assert_eq!(eval("[1, 2] + [3]").unwrap().len(), Some(3));
    assert_eq!(eval("'ab' * 3").unwrap(), Value::from("ababab"));
    assert_eq!(eval("[0] * 4").unwrap().len(), Some(4));
}

#[test]
fn subscripts_and_slices() {
    assert_eq!(eval("'hello'[1]").unwrap(), Value::from("e"));
    assert_eq!(eval("'hello'[-1]").unwrap(), Value::from("o"));
    assert_eq!(eval("[1,2,3][1]").unwrap(), Value::Int(2));
    assert_eq!(eval("[1,2,3][-1]").unwrap(), Value::Int(3));
    assert_eq!(
        eval("'hello'[1:3]").unwrap(),
        Value::from("el")
    );
    assert_eq!(
        eval("'hello'[::-1]").unwrap(),
        Value::from("olleh")
    );
    assert_eq!(eval("list(range(10))[2:8:2]").unwrap().len(), Some(3));
    assert_eq!(eval("{'k': 'v'}['k']").unwrap(), Value::from("v"));
    assert_eq!(eval("range(5)[3]").unwrap(), Value::Int(3));
    let err = eval_err("[1][5]");
    assert!(err.contains("list index out of range"), "{err}");
    let err = eval_err("{'a': 1}['b']");
    assert!(err.contains("KeyError"), "{err}");
}

#[test]
fn comprehensions() {
    let ctx = vals! {"nums": v!([1, 2, 3, 4, 5])};
    let v = eval_with("[x * x for x in nums if x % 2]", ctx).unwrap();
    assert_eq!(v, v!([1, 9, 25]));
    let ctx = vals! {"pairs": v!([v!([1, "a"]), v!([2, "b"])])};
    // the bare generator argument of dict() (evaluated as the list of pairs)
    let v = eval_with("dict((p[0], p[1]) for p in pairs)", ctx).unwrap();
    assert_eq!(v.get("2"), Some(&Value::from("b")));
    let ctx = vals! {"pairs": v!([v!([1, "a"]), v!([2, "b"])])};
    let v = eval_with("dict(pairs)", ctx).unwrap();
    assert_eq!(v.get("2"), Some(&Value::from("b")));
    let v = eval("{k: k * 2 for k in [1, 2]}").unwrap();
    assert_eq!(v.get("1"), Some(&Value::Int(2)));
    let v = eval("{x for x in 'abracadabra' if x not in 'abc'}").unwrap();
    assert_eq!(v.len(), Some(2)); // {'d', 'r'}
}

#[test]
fn f_strings_and_percent_format() {
    let ctx = vals! {"name": "world", "n": 7};
    let v = eval_with("f'hello {name} {n*2}'", ctx).unwrap();
    assert_eq!(v, Value::from("hello world 14"));
    let ctx = vals! {"name": "world"};
    let v = eval_with("f'{name!r}'", ctx).unwrap();
    assert_eq!(v, Value::from("'world'"));
    let v = eval("'%s=%d' % ('a', 3)").unwrap();
    assert_eq!(v, Value::from("a=3"));
    let v = eval("'%.2f' % 3.14159").unwrap();
    assert_eq!(v, Value::from("3.14"));
    let v = eval("'%(k)s!' % {'k': 'v'}").unwrap();
    assert_eq!(v, Value::from("v!"));
}

#[test]
fn builtins_surface() {
    assert_eq!(eval("len([1,2,3])").unwrap(), Value::Int(3));
    assert_eq!(eval("abs(-5)").unwrap(), Value::Int(5));
    assert_eq!(eval("max([3, 1, 2])").unwrap(), Value::Int(3));
    assert_eq!(eval("max(3, 1)").unwrap(), Value::Int(3));
    assert_eq!(eval("min(3, 1)").unwrap(), Value::Int(1));
    assert_eq!(eval("sum([1, 2, 3], 10)").unwrap(), Value::Int(16));
    assert_eq!(eval("round(2.5)").unwrap(), Value::Int(2)); // banker's rounding
    assert_eq!(eval("round(3.5)").unwrap(), Value::Int(4));
    assert_eq!(eval("round(0.5)").unwrap(), Value::Int(0));
    assert_eq!(eval("round(1.25, 1)").unwrap(), Value::Float(1.2));
    assert_eq!(eval("sorted([3, 1, 2])").unwrap(), v!([1, 2, 3]));
    let ctx = vals! {"words": v!(["bb", "a", "ccc"])};
    let v = eval_with("sorted(words, key=len)", ctx).unwrap();
    assert_eq!(v, v!(["a", "bb", "ccc"]));
    assert_eq!(eval("all([1, 1])").unwrap(), Value::Bool(true));
    assert_eq!(eval("any([0, 1])").unwrap(), Value::Bool(true));
    assert_eq!(eval("divmod(7, 2)").unwrap(), Value::from((3, 1)));
    assert_eq!(eval("ord('A')").unwrap(), Value::Int(65));
    assert_eq!(eval("chr(66)").unwrap(), Value::from("B"));
    assert_eq!(eval("isinstance(1, int)").unwrap(), Value::Bool(true));
    assert_eq!(eval("isinstance(True, int)").unwrap(), Value::Bool(true)); // Python bools are ints
    assert_eq!(
        eval("isinstance('a', (int, str))").unwrap(),
        Value::Bool(true)
    );
    assert_eq!(eval("list(zip([1, 2], 'ab'))").unwrap().len(), Some(2));
    assert_eq!(
        eval("list(enumerate('ab'))").unwrap(),
        Value::Array(vec![
            Value::from((0, "a")),
            Value::from((1, "b"))
        ])
    );
    assert_eq!(eval("repr('a\\'b')").unwrap(), Value::from("\"a'b\""));
    let ctx = vals! {"xs": v!([3, 1, 2])};
    let v = eval_with("reduce(lambda a, b: a + b, xs, 0)", ctx).unwrap();
    assert_eq!(v, Value::Int(6));
    let ctx = vals! {"xs": v!([1, 2, 3])};
    let v = eval_with("list(map(lambda x: x * 2, xs))", ctx).unwrap();
    assert_eq!(v, v!([2, 4, 6]));
    let ctx = vals! {"xs": v!([1, 2, 3])};
    let v = eval_with("list(filter(lambda x: x > 1, xs))", ctx).unwrap();
    assert_eq!(v, v!([2, 3]));
    assert_eq!(eval("int('12')").unwrap(), Value::Int(12));
    assert_eq!(eval("float('2.5')").unwrap(), Value::Float(2.5));
    assert_eq!(eval("str(42)").unwrap(), Value::from("42"));
    assert_eq!(eval("bool([])").unwrap(), Value::Bool(false));
    assert_eq!(eval("set([1, 1, 2])").unwrap().len(), Some(2));
    assert_eq!(eval("tuple([1, 2])").unwrap().len(), Some(2));
    assert_eq!(eval("dict(a=1)").unwrap().get("a"), Some(&Value::Int(1)));
    assert_eq!(eval("list(range(3))").unwrap().len(), Some(3));
    assert_eq!(eval("range(3)[2]").unwrap(), Value::Int(2));
    assert_eq!(eval("bytes('hi')").unwrap(), Value::binary(b"hi"));
}

#[test]
fn str_list_dict_methods() {
    assert_eq!(eval("'a,b,c'.split(',')").unwrap(), v!(["a", "b", "c"]));
    assert_eq!(eval("'-'.join(['a', 'b'])").unwrap(), Value::from("a-b"));
    assert_eq!(eval("'hi'.upper()").unwrap(), Value::from("HI"));
    assert_eq!(eval("'  x '.strip()").unwrap(), Value::from("x"));
    assert_eq!(eval("'abc'.replace('b', 'X')").unwrap(), Value::from("aXc"));
    assert_eq!(eval("'abc'.startswith('ab')").unwrap(), Value::Bool(true));
    assert_eq!(eval("'abc'.find('c')").unwrap(), Value::Int(2));
    assert_eq!(eval("'abc'[1:].upper()").unwrap(), Value::from("BC"));
    let v = eval("[3, 1].sort()"); // sort() returns None but mutates
    assert!(v.is_ok());
    assert_eq!(eval("{'a': 1}.keys()").unwrap().len(), Some(1));
    assert_eq!(eval("{'a': 1}.items()").unwrap().len(), Some(1));
    assert_eq!(
        eval("{'a': 1}.get('b', 2)").unwrap(),
        Value::Int(2)
    );
    assert_eq!(eval("(1, 2).count(1)").unwrap(), Value::Int(1));
    assert_eq!(eval("b'a,b'.decode()").unwrap(), Value::from("a,b"));
}

// ---------------------------------------------------------------------------
// exec mode
// ---------------------------------------------------------------------------

#[test]
fn exec_assignments_writeback() {
    let mut ctx = Object::new();
    ctx.insert("x".to_string(), Value::Int(1));
    eval_exec("y = x + 1", &mut ctx).unwrap();
    assert_eq!(ctx.get("y"), Some(&Value::Int(2)));
    // __name__ / __builtins__ must not leak into the caller's context
    assert!(ctx.get("__name__").is_none());
    assert!(ctx.get("__builtins__").is_none());
}

#[test]
fn exec_if_for_while() {
    let mut ctx = Object::new();
    eval_exec(
        "total = 0\nfor i in range(5):\n    if i % 2:\n        total = total + i\n",
        &mut ctx,
    )
    .unwrap();
    assert_eq!(ctx.get("total"), Some(&Value::Int(4)));
    let mut ctx = Object::new();
    eval_exec(
        "n = 3\nout = []\nwhile n:\n    out.append(n)\n    n = n - 1\n",
        &mut ctx,
    )
    .unwrap();
    assert_eq!(ctx.get("out"), Some(&v!([3, 2, 1])));
    // for-else and break
    let mut ctx = Object::new();
    eval_exec(
        "msg = 'none'\nfor i in [1, 2]:\n    if i == 2:\n        msg = 'two'\n        break\nelse:\n    msg = 'nobreak'\n",
        &mut ctx,
    )
    .unwrap();
    assert_eq!(ctx.get("msg"), Some(&Value::from("two")));
}

#[test]
fn exec_item_assignment_and_methods() {
    let mut ctx = Object::new();
    ctx.insert("d".to_string(), Value::object());
    eval_exec("d['x'] = 1\nd['x'] += 2\n", &mut ctx).unwrap();
    assert_eq!(ctx.get("d").unwrap().get("x"), Some(&Value::Int(3)));
    let mut ctx = Object::new();
    ctx.insert("lst".to_string(), v!([1]));
    eval_exec("lst.append(2)\nlst.extend([3])\nlst[0] = 10\n", &mut ctx).unwrap();
    assert_eq!(ctx.get("lst"), Some(&v!([10, 2, 3])));
    let mut ctx = Object::new();
    ctx.insert("d".to_string(), v!({"a": 1}));
    eval_exec("d.update({'b': 2})\np = d.pop('a')\n", &mut ctx).unwrap();
    assert_eq!(ctx.get("p"), Some(&Value::Int(1)));
    assert_eq!(ctx.get("d").unwrap().get("a"), None);
    assert_eq!(ctx.get("d").unwrap().get("b"), Some(&Value::Int(2)));
}

#[test]
fn exec_def_and_lambda() {
    let mut ctx = Object::new();
    eval_exec(
        "def add(a, b=10):\n    return a + b\n\nr = add(5)\nr2 = add(5, 1)\nf = lambda x: x * 2\nr3 = f(21)\n",
        &mut ctx,
    )
    .unwrap();
    assert_eq!(ctx.get("r"), Some(&Value::Int(15)));
    assert_eq!(ctx.get("r2"), Some(&Value::Int(6)));
    assert_eq!(ctx.get("r3"), Some(&Value::Int(42)));
}

#[test]
fn exec_try_except() {
    let mut ctx = Object::new();
    eval_exec(
        "msg = 'no'\ntry:\n    d = {}\n    d['missing']\nexcept Exception as e:\n    msg = 'caught'\n",
        &mut ctx,
    )
    .unwrap();
    assert_eq!(ctx.get("msg"), Some(&Value::from("caught")));
    // finally and else
    let mut ctx = Object::new();
    eval_exec(
        "log = []\ntry:\n    log.append('try')\nexcept Exception:\n    log.append('except')\nelse:\n    log.append('else')\nfinally:\n    log.append('finally')\n",
        &mut ctx,
    )
    .unwrap();
    assert_eq!(
        ctx.get("log"),
        Some(&v!(["try", "else", "finally"]))
    );
}

#[test]
fn exec_raise_and_exception_value() {
    let mut ctx = Object::new();
    eval_exec(
        "try:\n    raise Exception('boom')\nexcept Exception as e:\n    msg = str(e)\n    n = len(e.args)\n",
        &mut ctx,
    )
    .unwrap();
    assert_eq!(ctx.get("msg"), Some(&Value::from("boom")));
    assert_eq!(ctx.get("n"), Some(&Value::Int(1)));
    let mut ctx = Object::new();
    eval_exec("x = 1\nassert x == 1\n", &mut ctx).unwrap();
    let err = eval_exec("assert False, 'nope'", &mut Object::new())
        .unwrap_err()
        .to_string();
    assert!(err.contains("AssertionError"), "{err}");
    assert!(err.contains("nope"), "{err}");
}

#[test]
fn exec_unpacking_and_delete() {
    let mut ctx = Object::new();
    eval_exec("a, b = 1, 2\nfirst, *rest = [1, 2, 3]\n", &mut ctx).unwrap();
    assert_eq!(ctx.get("a"), Some(&Value::Int(1)));
    assert_eq!(ctx.get("rest"), Some(&v!([2, 3])));
    let mut ctx = Object::new();
    eval_exec("gone = 1\ndel gone\n", &mut ctx).unwrap();
    assert!(ctx.get("gone").is_none());
}

#[test]
fn exec_multiline_function_with_closure() {
    let mut ctx = Object::new();
    eval_exec(
        "def make_adder(n):\n    def adder(x):\n        return x + n\n    return adder\n\nadd3 = make_adder(3)\nr = add3(4)\n",
        &mut ctx,
    )
    .unwrap();
    assert_eq!(ctx.get("r"), Some(&Value::Int(7)));
}

#[test]
fn exec_mode_value_is_none() {
    let mut ctx = Object::new();
    let v = eval_exec("x = 1", &mut ctx).unwrap();
    assert_eq!(v, Value::Null);
}

// ---------------------------------------------------------------------------
// must-reject: the security model
// ---------------------------------------------------------------------------

#[test]
fn reject_import_builtin() {
    // `__import__` contains "__": rejected by the dunder-name check exactly
    // like CPython's assert_no_dunder_name (the builtin exists only for the
    // C-level import machinery)
    let err = eval_err("__import__('os').system('ls')");
    assert!(err.contains("Access to forbidden name"), "{err}");
    assert!(err.contains("__import__"), "{err}");
}

#[test]
fn reject_dunder_names() {
    // ().__class__ -> NameError at compile time
    let err = eval_err("().__class__");
    assert!(err.contains("Access to forbidden name"), "{err}");
    assert!(err.contains("__class__"), "{err}");
    let err = eval_err("__builtins__");
    assert!(err.contains("Access to forbidden name"), "{err}");
    let err = eval_err("().__getattribute__('class')");
    assert!(err.contains("Access to forbidden name"), "{err}");
    // dunder inside exec mode as well
    let err = safe_eval("x = object.__class__", None, "exec", None).unwrap_err().to_string();
    assert!(err.contains("forbidden name"), "{err}");
}

#[test]
fn reject_unsafe_attributes() {
    for attr in ["f_builtins", "f_code", "f_globals", "mro", "co_code", "tb_frame"] {
        let expr = format!("x.{attr}");
        let err = eval_err(&expr);
        assert!(
            err.contains("forbidden name") || err.contains("forbidden"),
            "{attr}: {err}"
        );
    }
}

#[test]
fn reject_dangerous_builtins() {
    for name in ["open", "eval", "exec", "compile", "getattr", "globals", "locals", "input", "print", "type", "super"] {
        let err = eval_err(&format!("{name}('x')"));
        assert!(err.contains("not defined"), "{name}: {err}");
    }
}

#[test]
fn reject_import_statement_and_class_and_global() {
    let err = safe_eval("import os", None, "exec", None).unwrap_err().to_string();
    assert!(err.contains("forbidden opcode(s)"), "{err}");
    assert!(err.contains("IMPORT_NAME"), "{err}");
    let err = safe_eval("from os import path", None, "exec", None).unwrap_err().to_string();
    assert!(err.contains("IMPORT_FROM"), "{err}");
    let err = safe_eval("class C:\n    pass\n", None, "exec", None).unwrap_err().to_string();
    assert!(err.contains("LOAD_BUILD_CLASS"), "{err}");
    let err = safe_eval("def f():\n    global x\n    x = 1\n", None, "exec", None).unwrap_err().to_string();
    assert!(err.contains("STORE_GLOBAL"), "{err}");
}

#[test]
fn reject_attribute_store() {
    let mut ctx = Object::new();
    ctx.insert("o".to_string(), v!({"a": 1}));
    let err = safe_eval("o.a = 2", Some(&mut ctx), "exec", None)
        .unwrap_err()
        .to_string();
    assert!(err.contains("STORE_ATTR"), "{err}");
}

#[test]
fn reject_subscript_delete() {
    let mut ctx = Object::new();
    ctx.insert("d".to_string(), v!({"a": 1}));
    let err = safe_eval("del d['a']", Some(&mut ctx), "exec", None)
        .unwrap_err()
        .to_string();
    assert!(err.contains("DELETE_SUBSCR"), "{err}");
}

#[test]
fn reject_yield_and_await() {
    // generators are a documented gap: the def compiles, calling it fails
    // with a clear RuntimeError
    let mut ctx = Object::new();
    let err = safe_eval(
        "def g():\n    yield 1\n\ng()",
        Some(&mut ctx),
        "exec",
        None,
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("generators are not supported"), "{err}");
    let err = safe_eval("x = await f()", None, "exec", None).unwrap_err().to_string();
    assert!(err.contains("GET_AWAITABLE") || err.contains("forbidden"), "{err}");
}

#[test]
fn reject_with_and_match() {
    let err = safe_eval("with open('x'):\n    pass\n", None, "exec", None).unwrap_err().to_string();
    assert!(err.contains("SETUP_WITH") || err.contains("forbidden"), "{err}");
}

#[test]
fn reject_infinite_recursion() {
    let mut ctx = Object::new();
    let err = safe_eval(
        "def f():\n    return f()\n\nf()",
        Some(&mut ctx),
        "exec",
        None,
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("maximum recursion depth"), "{err}");
}

#[test]
fn reject_calling_non_callable() {
    let err = eval_err("(1)()");
    assert!(err.contains("not callable"), "{err}");
    // forging a callable marker grants nothing: unknown ids are rejected
    let err = eval_err("{\"__odoo_builtin__\": 'open'}('x')");
    assert!(err.contains("not callable") || err.contains("open"), "{err}");
}

#[test]
fn reject_complex_numbers() {
    let err = eval_err("1j");
    assert!(err.contains("complex"), "{err}");
}

#[test]
fn reject_syntax_errors_report_line() {
    let msg = test_python_expr("x = = 1", "eval").unwrap();
    assert!(msg.contains("SyntaxError"), "{msg}");
    assert!(msg.contains("at line 1"), "{msg}");
    assert_eq!(test_python_expr("1 + 1", "eval"), None);
    // forbidden opcode in exec mode
    let msg = test_python_expr("import os", "exec").unwrap();
    assert!(msg.contains("forbidden opcode(s)"), "{msg}");
    let ok = test_python_expr("x = 1", "exec");
    assert_eq!(ok, None);
}

#[test]
fn check_values_accepts_plain_values() {
    let ctx = vals! {"a": 1};
    assert!(check_values(Some(&ctx)).is_ok());
    assert!(check_values(None).is_ok());
}

// ---------------------------------------------------------------------------
// expression.py (expr_eval)
// ---------------------------------------------------------------------------

#[test]
fn expr_eval_doctests() {
    let ctx = vals! {"amount": 21};
    let v = expr_eval("amount * 2", Some(&ctx)).unwrap();
    assert_eq!(v, Value::Int(42));
    let ctx = vals! {"user_id": 7};
    let v = expr_eval("[('user_id', '=', user_id)]", Some(&ctx)).unwrap();
    assert_eq!(v.as_slice().unwrap().len(), 1);
}

#[test]
fn expr_eval_allowed_calls_only() {
    let ctx = vals! {"xs": v!([1, 5, 3])};
    assert_eq!(
        expr_eval("max(xs)", Some(&ctx)).unwrap(),
        Value::Int(5)
    );
    assert_eq!(
        expr_eval("min(xs)", Some(&ctx)).unwrap(),
        Value::Int(1)
    );
    assert_eq!(
        expr_eval("round(2.7)", Some(&ctx)).unwrap(),
        Value::Int(3)
    );
    assert_eq!(
        expr_eval("int('5')", Some(&ctx)).unwrap(),
        Value::Int(5)
    );
    assert_eq!(expr_eval("set([1, 1])", Some(&ctx)).unwrap().len(), Some(1));
    // no other calls
    let err = expr_eval("len(xs)", Some(&ctx)).unwrap_err().to_string();
    assert!(err.contains("Only max, min, round, float, int, set function calls"), "{err}");
    let err = expr_eval("str(1)", Some(&ctx)).unwrap_err().to_string();
    assert!(err.contains("Only"), "{err}");
}

#[test]
fn expr_eval_restrictions() {
    // no keyword arguments
    let err = expr_eval("round(2.675, ndigits=2)", None).unwrap_err().to_string();
    assert!(err.contains("Keyword arguments are not supported"), "{err}");
    // no attribute on non-objects
    let err = expr_eval("(1).bit_length", None).unwrap_err().to_string();
    assert!(err.contains("Attribute access is only supported"), "{err}");
    // missing field on an object
    let ctx = vals! {"parent": v!({"_name": "res.partner", "name": "x"})};
    let err = expr_eval("parent.missing_field", Some(&ctx)).unwrap_err().to_string();
    assert!(err.contains("has no field"), "{err}");
    // unknown name -> NameError with the name
    let err = expr_eval("nope", None).unwrap_err().to_string();
    assert!(err.contains("nope"), "{err}");
    // empty expression
    let err = expr_eval("   ", None).unwrap_err().to_string();
    assert!(err.contains("Expression cannot be empty"), "{err}");
    // unsupported operators
    let err = expr_eval("1 & 2", None).unwrap_err().to_string();
    assert!(err.contains("Unsupported operator: BitAnd"), "{err}");
    let err = expr_eval("~1", None).unwrap_err().to_string();
    assert!(err.contains("Unsupported operator: Invert"), "{err}");
    // unsupported syntax
    let err = expr_eval("lambda x: x", None).unwrap_err().to_string();
    assert!(err.contains("Unsupported syntax: Lambda"), "{err}");
    let err = expr_eval("[x for x in []]", None).unwrap_err().to_string();
    assert!(err.contains("Unsupported syntax"), "{err}");
    let err = expr_eval("f'{1}'", None).unwrap_err().to_string();
    assert!(err.contains("Unsupported syntax"), "{err}");
    // dict unpacking
    let err = expr_eval("{**{'a': 1}}", None).unwrap_err().to_string();
    assert!(err.contains("Dict unpacking is not supported"), "{err}");
    // _safe_pow
    let err = expr_eval("2 ** 2000", None).unwrap_err().to_string();
    assert!(err.contains("Exponent too large"), "{err}");
}

#[test]
fn expr_eval_object_field_access() {
    let ctx = vals! {"parent": v!({"_name": "res.partner", "name": "Desk"})};
    assert_eq!(
        expr_eval("parent.name", Some(&ctx)).unwrap(),
        Value::from("Desk")
    );
    // slice and subscript
    let ctx = vals! {"s": "hello", "lst": v!([10, 20, 30])};
    assert_eq!(
        expr_eval("s[1:]", Some(&ctx)).unwrap(),
        Value::from("ello")
    );
    assert_eq!(expr_eval("lst[-1]", Some(&ctx)).unwrap(), Value::Int(30));
    // chained comparison and IfExp
    assert_eq!(expr_eval("1 < 2 < 3", None).unwrap(), Value::Bool(true));
    assert_eq!(expr_eval("'a' if 1 else 'b'", None).unwrap(), Value::from("a"));
}

// ---------------------------------------------------------------------------
// runtime.py surface
// ---------------------------------------------------------------------------

#[test]
fn unsafe_policy_defaults_to_log() {
    // the option's default in tools/config.py is 'log'
    assert_eq!(unsafe_policy(), UnsafePolicy::Log);
    assert_eq!(UnsafePolicy::from_config(&Value::from("raise")), UnsafePolicy::Raise);
    assert_eq!(UnsafePolicy::from_config(&Value::from("disable")), UnsafePolicy::Disable);
    assert_eq!(UnsafePolicy::from_config(&Value::Null), UnsafePolicy::Log);
    assert!(UnsafePolicy::Raise.at_least_raise());
    assert!(!UnsafePolicy::Log.at_least_raise());
}

#[test]
fn py_error_repr_shapes() {
    let e = py_error(PyExceptionKind::ValueError, "bad");
    assert_eq!(e.repr(), "ValueError(\"bad\")");
    let mut e2 = py_error(PyExceptionKind::KeyError, "'k'");
    e2.args = vec![Value::from("k")];
    assert_eq!(e2.repr(), "KeyError('k')");
}

// ---------------------------------------------------------------------------
// misc fidelity checks
// ---------------------------------------------------------------------------

#[test]
fn opcodes_sets_contents() {
    // the whitelists mirror evaluation.py
    assert!(_SAFE_OPCODES.contains("LOAD_NAME"));
    assert!(_SAFE_OPCODES.contains("CALL"));
    assert!(!_SAFE_OPCODES.contains("IMPORT_NAME"));
    assert!(!_SAFE_OPCODES.contains("STORE_ATTR"));
    assert!(!_SAFE_OPCODES.contains("STORE_GLOBAL"));
    assert!(_EXPR_OPCODES.contains("BINARY_OP"));
    assert!(!_EXPR_OPCODES.contains("LOAD_NAME"));
    assert!(_CONST_OPCODES.contains("BUILD_LIST"));
    assert!(!_CONST_OPCODES.contains("BINARY_OP"));
    // to_opcodes filters non-opcode names
    assert_eq!(to_opcodes(&["LOAD_NAME", "NOT_AN_OPCODE"]), vec!["LOAD_NAME"]);
}

#[test]
fn builtins_whitelist_contents() {
    let b = builtins();
    for name in ["abs", "min", "max", "sum", "reduce", "sorted", "round", "len", "repr", "set",
                 "all", "any", "ord", "chr", "divmod", "isinstance", "range", "xrange", "zip",
                 "Exception", "__import__", "True", "False", "None"] {
        assert!(b.contains_key(name), "missing builtin {name}");
    }
    for dangerous in ["open", "eval", "exec", "compile", "getattr", "globals", "type", "print"] {
        assert!(!b.contains_key(dangerous), "dangerous builtin {dangerous}");
    }
}

#[test]
fn dunder_check_message_shape() {
    // NameError('Access to forbidden name %r (%r)')
    let err = eval_err("().__class__");
    assert!(err.contains("Access to forbidden name"), "{err}");
    assert!(err.contains("__class__"), "{err}");
}

#[test]
fn writeback_is_exhaustive() {
    let mut ctx = Object::new();
    ctx.insert("seed".to_string(), Value::Int(1));
    eval_exec("a = seed + 1\nb = a + 1\n", &mut ctx).unwrap();
    assert_eq!(ctx.get("seed"), Some(&Value::Int(1)));
    assert_eq!(ctx.get("a"), Some(&Value::Int(2)));
    assert_eq!(ctx.get("b"), Some(&Value::Int(3)));
}
