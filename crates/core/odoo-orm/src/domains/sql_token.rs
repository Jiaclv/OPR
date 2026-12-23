//! SQL tokens: an `SQL` object that has to travel through a `Value` in the
//! legacy list form of a domain. Python keeps the `SQL` object in the leaf
//! (`[('res_id', 'in', subselect(SQL('company_id')))]`, the `company_logo`
//! of web/controllers/binary.py:274); the port hands it out as
//! `{"__odoo_sql__": <number>}` and `Domain` takes it back as a
//! [`CondValue::Sql`] — the twin of the `Query` token of `crate::query`.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use odoo::prelude::*;
use odoo_tools::sql::SQL;

/// The key of an SQL token value: `{"__odoo_sql__": <number>}`.
pub const SQL_TOKEN_KEY: &str = "__odoo_sql__";

/// The statements handed out as tokens: the next number and the live tokens.
fn tokens() -> &'static Mutex<(i64, HashMap<i64, Arc<SQL>>)> {
    static TOKENS: OnceLock<Mutex<(i64, HashMap<i64, Arc<SQL>>)>> = OnceLock::new();
    TOKENS.get_or_init(|| Mutex::new((0, HashMap::new())))
}

/// Forget the tokens nobody holds any more once this many are live: a token
/// that is never taken back would otherwise keep its statement alive. The
/// most recent [`TOKEN_RECENT`] are kept — they may still be in transit
/// between a caller and the domain parser.
const TOKEN_SWEEP: usize = 256;
const TOKEN_RECENT: i64 = 32;

fn sweep(tokens: &mut (i64, HashMap<i64, Arc<SQL>>)) {
    let oldest_kept = tokens.0.saturating_sub(TOKEN_RECENT);
    tokens.1.retain(|number, sql| *number > oldest_kept || Arc::strong_count(sql) > 1);
}

/// A token standing for `sql` in the legacy list form of a domain.
pub fn to_token(sql: SQL) -> Value {
    let mut tokens = tokens().lock().unwrap_or_else(|e| e.into_inner());
    if tokens.1.len() >= TOKEN_SWEEP {
        sweep(&mut tokens);
    }
    tokens.0 += 1;
    let number = tokens.0;
    tokens.1.insert(number, Arc::new(sql));
    let mut token = Object::new();
    token.insert(SQL_TOKEN_KEY.to_string(), Value::Int(number));
    Value::Object(token)
}

/// Whether the value is an SQL token ([`to_token`]).
pub fn is_token(value: &Value) -> bool {
    matches!(value, Value::Object(object) if object.contains_key(SQL_TOKEN_KEY))
}

/// The statement a token stands for, `None` if the value is not a token or
/// its statement was swept.
pub fn from_token(value: &Value) -> Option<SQL> {
    let number = match value {
        Value::Object(object) => object.get(SQL_TOKEN_KEY).and_then(Value::as_i64),
        _ => None,
    }?;
    Some(tokens().lock().unwrap_or_else(|e| e.into_inner()).1.get(&number)?.as_ref().clone())
}

/// Forget a token.
pub fn release_token(value: &Value) {
    if let Some(number) = match value {
        Value::Object(object) => object.get(SQL_TOKEN_KEY).and_then(Value::as_i64),
        _ => None,
    } {
        tokens().lock().unwrap_or_else(|e| e.into_inner()).1.remove(&number);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sql_token_round_trip() {
        let token = to_token(SQL::new("SELECT company_id FROM res_users WHERE id = 1").unwrap());
        assert!(is_token(&token));
        let sql = from_token(&token).expect("the statement of the token");
        assert_eq!(sql.sql_tuple().0, "SELECT company_id FROM res_users WHERE id = 1");
        release_token(&token);
        assert!(from_token(&token).is_none());
        assert!(!is_token(&v!(1)));
    }

    #[test]
    fn sql_token_sweep() {
        for _ in 0..TOKEN_SWEEP {
            let _ = to_token(SQL::new("1").unwrap());
        }
        let last = to_token(SQL::new("2").unwrap());
        let live = tokens().lock().unwrap().1.len();
        assert!(live <= TOKEN_SWEEP, "{live} tokens live");
        assert!(from_token(&last).is_some());
    }
}
