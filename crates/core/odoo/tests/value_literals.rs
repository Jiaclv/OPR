use odoo::prelude::*;

#[test]
fn literals() {
    let _: Value = v!({"a": 1});
    let _: Value = v!({"a": null});
    let _: Value = v!({"a": String::from("y")});
    let _: Value = v!({"a": v!([1])});
    let _: Value = v!({"a": v!([1, v!({"k": null})])});
    let _: Value = v!({"a": 1.5, "b": true});
    let _: Value = v!({"a": 1, "b": "x"});
    let v: Value = v!({"q": 1 + 1, "r": vec![1i64, 2], "t": (1, "x")});
    assert_eq!(v.int("q").unwrap(), 2);
    assert_eq!(v.get("t").unwrap(), &Value::from((1, "x")));
    let _ = v!(null);
    let _ = v!([1, null]);
    let _ = v!({"a": Value::Null});
    assert!(matches!(v!({}), Value::Object(_)));
    assert!(matches!(v!([]), Value::Array(_)));
}

#[test]
fn vals_forms() {
    let a = vals! {"name": "desk", "qty": 2, "note": null};
    let b = vals!({"name": "desk", "qty": 2, "note": null});
    let c = vals!{"name": "desk", "qty": 2, "note": null,};
    let d: Vals = vals! {};
    let e = vals!({});
    assert_eq!(a, b);
    assert_eq!(a, c);
    assert!(d.is_empty());
    assert!(e.is_empty());
    assert_eq!(a.str("name").unwrap(), "desk");
    assert!(a.get("note").unwrap().is_null());
}
