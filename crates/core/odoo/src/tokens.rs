//! Object tokens: the stand-in for a Python object that a dynamic call
//! returns. A registered method answers a `Ret::Value`; an `odoo_http`
//! `Stream` / `Response`, an asset bundle or any other Rust object is no
//! [`Value`], so it travels as `{"__odoo_token__": <number>}` and the caller
//! takes it back with [`from_token`]. (The ORM's `Query::to_token` is the
//! typed twin of this registry; the mechanism is the same.)

use std::any::Any;
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use crate::prelude::*;

/// The key of an object token value: `{"__odoo_token__": <number>}`.
pub const TOKEN_KEY: &str = "__odoo_token__";

type AnyObject = Arc<dyn Any + Send + Sync>;

/// The objects handed out as tokens: the next number and the live tokens.
fn tokens() -> &'static Mutex<(i64, HashMap<i64, AnyObject>)> {
    static TOKENS: OnceLock<Mutex<(i64, HashMap<i64, AnyObject>)>> = OnceLock::new();
    TOKENS.get_or_init(|| Mutex::new((0, HashMap::new())))
}

/// Forget the tokens nobody holds any more once this many are live: a token
/// that is never taken back would otherwise keep its object alive. The most
/// recent [`TOKEN_RECENT`] are kept — they may still be in transit between a
/// method and its caller.
const TOKEN_SWEEP: usize = 256;
const TOKEN_RECENT: i64 = 32;

fn sweep(tokens: &mut (i64, HashMap<i64, AnyObject>)) {
    let oldest_kept = tokens.0.saturating_sub(TOKEN_RECENT);
    tokens.1.retain(|number, object| *number > oldest_kept || Arc::strong_count(object) > 1);
}

/// A token standing for `object` in the result of a dynamic call (the
/// object is then held by the registry alone until the caller takes it back).
pub fn to_token<T: Any + Send + Sync>(object: T) -> Value {
    to_token_shared(Arc::new(object))
}

/// [`to_token`] on an existing shared handle (the object then also lives on
/// wherever the handle is held).
pub fn to_token_shared(object: Arc<dyn Any + Send + Sync>) -> Value {
    let mut tokens = tokens().lock().unwrap_or_else(|e| e.into_inner());
    if tokens.1.len() >= TOKEN_SWEEP {
        sweep(&mut tokens);
    }
    tokens.0 += 1;
    let number = tokens.0;
    tokens.1.insert(number, object);
    let mut token = Object::new();
    token.insert(TOKEN_KEY.to_string(), Value::Int(number));
    Value::Object(token)
}

/// Whether the value is an object token ([`to_token`]).
pub fn is_token(value: &Value) -> bool {
    token_number(value).is_some()
}

/// The number of the token value, `None` if it is no token.
pub fn token_number(value: &Value) -> Option<i64> {
    match value {
        Value::Object(object) => object.get(TOKEN_KEY).and_then(Value::as_i64),
        _ => None,
    }
}

/// The object a token stands for, downcast to `T`: `None` if the value is no
/// token, its object was swept, or it is of another type.
pub fn from_token<T: Any + Send + Sync>(value: &Value) -> Option<Arc<T>> {
    let number = token_number(value)?;
    let object = tokens().lock().unwrap_or_else(|e| e.into_inner()).1.get(&number)?.clone();
    object.downcast::<T>().ok()
}

/// Forget a token (its object lives on wherever it was taken).
pub fn release_token(value: &Value) {
    if let Some(number) = token_number(value) {
        tokens().lock().unwrap_or_else(|e| e.into_inner()).1.remove(&number);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Stream(String);

    #[test]
    fn token_round_trip() {
        let token = to_token(Stream("content".to_string()));
        assert!(is_token(&token));
        assert!(token_number(&token).is_some());
        // another type does not see the object
        assert!(from_token::<String>(&token).is_none());
        let stream = from_token::<Stream>(&token).expect("the object of the token");
        assert_eq!(stream.0, "content");
        // released: gone
        release_token(&token);
        assert!(from_token::<Stream>(&token).is_none());
        assert!(!is_token(&v!({"a": 1})));
    }

    #[test]
    fn token_sweep() {
        // unused tokens are swept once many pile up, the recent ones stay
        for _ in 0..TOKEN_SWEEP {
            let _ = to_token(0u8);
        }
        let last = to_token(7u8);
        let live = tokens().lock().unwrap().1.len();
        assert!(live <= TOKEN_SWEEP, "{live} tokens live");
        assert_eq!(*from_token::<u8>(&last).unwrap(), 7);
    }
}
