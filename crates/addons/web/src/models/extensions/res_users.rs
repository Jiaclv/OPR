//! Port of `odoo/addons/web/models/res_users.py` (unit web-extensions).

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::domains::Domain;
use odoo_orm::method::Method;
use odoo_orm::prelude::*;

/// `SKIP_CAPTCHA_LOGIN = object()` (res_users.py:7): the sentinel the login
/// flow puts in the request context
/// (`request.update_context(skip_captcha_login=SKIP_CAPTCHA_LOGIN)`, see the
/// `auth_signup` controllers). Python compares it by identity; the port uses
/// a marker value compared with Python equality.
#[allow(non_snake_case)]
pub fn SKIP_CAPTCHA_LOGIN() -> Value {
    v!("SKIP_CAPTCHA_LOGIN")
}

/// `res.users` extension (`models.Model`, `_inherit = "res.users"`).
pub struct ResUsers;

impl ModelDef for ResUsers {
    fn module(&self) -> &'static str {
        "web"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["res.users"])
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("name_search", name_search).model(),
            Method::new("_on_webclient_bootstrap", _on_webclient_bootstrap),
            Method::new("_should_captcha_login", _should_captcha_login),
        ]
    }
}

odoo_orm::method! {
    /// `name_search(name='', domain=None, operator='ilike', limit=100)`
    /// (res_users.py:14): if we have a search with a limit, move the current
    /// user as the first result.
    async fn name_search(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let name: String = p.get("name", String::new())?;
        let domain: Option<Value> = p.opt("domain")?;
        let operator: String = p.get("operator", "ilike".to_string())?;
        // Python: `limit=100`, and `None` only when passed explicitly
        let limit: Option<i64> = match p.opt("limit")? {
            None if !kwargs.contains_key("limit") => Some(100), // omitted: the default
            other => other,
        };
        let effective_limit = limit.unwrap_or(100);

        // domain = Domain(domain or Domain.TRUE); user_list = super().name_search(...)
        // (the base method normalizes a falsy domain to `Domain.TRUE` too)
        let user_list = match cx.call_super(recs, args, kwargs).await? {
            Ret::Value(user_list) => {
                user_list
                    .as_slice()
                    .map(|rows| {
                        rows.iter()
                            .map(|row| match row.as_slice() {
                                Some([user_id, display_name]) => (user_id.clone(), display_name.clone()),
                                _ => (row.clone(), null),
                            })
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default()
            }
            _ => return Err(OdooError::internal("super().name_search() did not return a value")),
        };
        let mut user_list = user_list;
        let uid = recs.env().uid();

        // index 0 is correct not Falsy in this case, use None to avoid ignoring it
        // if (index := next(...)) is not None: move found user first
        // (elif limit is not None and len(user_list) == limit: try to find the
        // user again)
        let moved = move_user_first(&mut user_list, uid);
        if !moved && limit.is_some() && user_list.len() as i64 == effective_limit {
            // user not found and limit reached, try to find the user again
            // user_tuple = super().name_search(name, domain & Domain('id', '=', uid),
            //                                  operator, limit=1)
            // Deviation: the fallback searches with the base implementation
            // (`Records::name_search`); Python's `super()` would run any
            // override between this class and the base one (see the status
            // file).
            let domain_value = domain.unwrap_or_else(|| v!([]));
            let domain = Domain::new(&domain_value)?.and_(Domain::leaf(&v!("id"), &v!("="), &Value::from(uid))?);
            let fallback = recs
                .name_search(&name, Some(&Value::from_vec(domain.iter_legacy())), &operator, 1)
                .await?;
            if let Some((user_id, display_name)) = fallback.into_iter().next() {
                // user_list = [user_tuple[0], *user_list[:-1]]
                user_list.pop();
                user_list.insert(0, (user_id, display_name));
            }
        }
        let rows = user_list
            .into_iter()
            .map(|(user_id, display_name)| Value::from_vec([user_id, display_name]))
            .collect::<Vec<_>>();
        Ok(Ret::Value(Value::from_vec(rows)))
    }
}

odoo_orm::method! {
    /// `_on_webclient_bootstrap(self)` (res_users.py:30).
    async fn _on_webclient_bootstrap(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        recs.ensure_one()?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_should_captcha_login(self, credential)` (res_users.py:33).
    async fn _should_captcha_login(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let credential: Object = p.get("credential", Object::new())?;
        p.done()?;

        // if request and request.env.context.get('skip_captcha_login') is SKIP_CAPTCHA_LOGIN:
        //     return False
        if let Some(request) = odoo_http::root::request_opt() {
            let skip_captcha_login = request.context()?.get("skip_captcha_login").cloned();
            if skip_captcha_login.as_ref() == Some(&SKIP_CAPTCHA_LOGIN()) {
                return Ok(Ret::Value(v!(false)));
            }
        }
        Ok(Ret::Value(Value::from(
            credential.get("type").and_then(Value::as_str).is_some_and(|type_| type_ == "password"),
        )))
    }
}

/// The classes of this file, for `extensions::defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(ResUsers)]
}

/// Move the entry of `user_list` whose id is `uid` to the front (the pure
/// part of `name_search`, res_users.py:20-23). Returns whether the list was
/// changed.
fn move_user_first(user_list: &mut Vec<(Value, Value)>, uid: i64) -> bool {
    let Some(index) = user_list.iter().position(|(user_id, _name)| user_id == &Value::Int(uid)) else {
        return false;
    };
    let user_tuple = user_list.remove(index);
    user_list.insert(0, user_tuple);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user(id: i64) -> (Value, Value) {
        (Value::Int(id), v!("user"))
    }

    #[test]
    fn test_move_user_first_reorders() {
        // index 0 is correct not Falsy in this case: the found user is moved
        // first
        let mut user_list = vec![user(1), user(2), user(3)];
        assert!(move_user_first(&mut user_list, 2));
        assert_eq!(user_list, vec![user(2), user(1), user(3)]);

        // uid in first position stays first
        let mut user_list = vec![user(1), user(2)];
        assert!(move_user_first(&mut user_list, 1));
        assert_eq!(user_list, vec![user(1), user(2)]);

        // user not found: nothing changes (the fallback branch of the method)
        let mut user_list = vec![user(1), user(2)];
        assert!(!move_user_first(&mut user_list, 9));
        assert_eq!(user_list, vec![user(1), user(2)]);

        // empty search result
        let mut user_list = Vec::new();
        assert!(!move_user_first(&mut user_list, 1));
    }
}
