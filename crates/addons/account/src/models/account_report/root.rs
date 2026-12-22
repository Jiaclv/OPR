//! Port of `AccountRoot`
//! (`odoo/addons/account/models/account_root.py`, 41 lines): the first two
//! digits of the account codes (`_name = 'account.root'`, `_auto = False`,
//! `_table_sql = SQL('(0)')`) — unit account-mdl-account_report.
//!
//! The record ids of this model are the *code strings* themselves (`'57'`,
//! `'5733'`, ...): Python browses them from strings and `_search` builds a
//! query from them. The port's recordset ids (`Id`) can only hold integers
//! and new-record identities, so the bodies that need a string-id recordset
//! keep their signatures and are `todo!()` (see the status file); the pure
//! code logic of the bodies (`accumulate`, the code slicing) is ported here
//! and tested.

use odoo::prelude::*;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

/// `class AccountRoot(models.Model)` (account_root.py:10): account codes
/// first 2 digits.
pub struct AccountRoot;

impl ModelDef for AccountRoot {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("account.root")              // _name
            .description("Account codes first 2 digits") // _description
            .auto(false)                            // _auto — no table is created
        // `_table_sql = SQL('(0)')` (account_root.py:14) has no `ModelMeta`
        // slot: the port's queries take the plain table name (see the status
        // file).
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").compute("_compute_root"),
            FieldDef::many2one("parent_id", "account.root").compute("_compute_root"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.private
            Method::new("browse", browse).private(),
            Method::new("_search", _search),
            // @api.model
            Method::new("_from_account_code", _from_account_code).model(),
            Method::new("_compute_root", _compute_root),
        ]
    }
}

// ---------------------------------------------------------------------------
// The pure code logic of the bodies (tested below).
// ---------------------------------------------------------------------------

/// `accumulate(_id)` of `_search` (account_root.py:30): Python accumulates
/// the characters of the string id — `'573302'` gives `'5'`, `'57'`, `'573'`,
/// `'5733'`, `'57330'`, `'573302'`.
pub(crate) fn accumulate_prefixes(code: &str) -> Vec<String> {
    let mut prefixes = Vec::new();
    let mut current = String::new();
    for c in code.chars() {
        current.push(c);
        prefixes.push(current.clone());
    }
    prefixes
}

/// The `[('id', 'parent_of', ids)]` arm of `_search` (account_root.py:30):
/// `sorted({s for _id in ids for s in accumulate(_id)})` — the deduplicated
/// prefixes of every id, sorted lexicographically.
pub(crate) fn parent_of_codes(ids: &[String]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    for id in ids {
        for prefix in accumulate_prefixes(id) {
            seen.insert(prefix);
        }
    }
    let mut sorted: Vec<String> = seen.into_iter().collect();
    sorted.sort();
    sorted
}

/// The `[(‘id’, ‘in’, ids)]` arm of `_search` (account_root.py:28):
/// `sorted(ids)`.
pub(crate) fn sorted_codes(ids: &[String]) -> Vec<String> {
    let mut sorted = ids.to_vec();
    sorted.sort();
    sorted
}

/// `code and code[:2]` of `_from_account_code` (account_root.py:35): the
/// falsy empty code gives nothing (an empty recordset through `browse`), the
/// other codes are truncated to their first two characters (a shorter code is
/// kept whole, like the Python slice).
pub(crate) fn root_code(code: &str) -> Option<&str> {
    if code.is_empty() {
        None
    } else {
        Some(&code[..code.char_indices().nth(2).map(|(i, _)| i).unwrap_or(code.len())])
    }
}

/// `root.id[:-1] if len(root.id) > 1 else False` of `_compute_root`
/// (account_root.py:40): the parent code, `None` for the falsy `False`.
/// Kept for the integrator: the body that uses it needs a string-id recordset
/// (see the `_compute_root` `todo!`).
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn parent_code(code: &str) -> Option<String> {
    let chars: Vec<char> = code.chars().collect();
    if chars.len() > 1 {
        Some(chars[..chars.len() - 1].iter().collect())
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// The methods (the string-id parts stay `todo!()`, see the header).
// ---------------------------------------------------------------------------

method! {
    /// `browse(self, ids=())` (account_root.py:20), `@api.private`:
    /// `if isinstance(ids, str): ids = (ids,)` then `super().browse(ids)` —
    /// the ids are code strings, which the port's `Id` cannot hold.
    pub async fn browse(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let ids: Value = p.get("ids", Value::Bool(false))?;
        p.done()?;
        let _ = (recs, cx, ids);
        todo!("TODO(port): account_root.py:20 account.root ids are code strings ('57'); the port's Id enum cannot hold them (needs a string-id recordset)")
    }
}

method! {
    /// `_search(self, domain, offset=0, limit=None, order=None, **kw)`
    /// (account_root.py:25): the two id-domain arms build a query from the
    /// (string) ids, every other domain is refused.
    pub async fn _search(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let domain: Value = p.get("domain", Value::Bool(false))?;
        p.done()?;
        let _ = recs;
        let leaves = domain.as_slice().map(|items| items.to_vec()).unwrap_or_default();
        if leaves.len() == 1 {
            if let Some(leaf) = leaves[0].as_slice() {
                if leaf.len() == 3 && leaf[0].py_eq(&v!("id")) && leaf[1].py_eq(&v!("in")) {
                    let ids: Vec<String> = leaf[2]
                        .as_slice()
                        .map(|items| items.iter().map(Value::to_string).collect())
                        .unwrap_or_default();
                    let _ = sorted_codes(&ids);
                    todo!("TODO(port): account_root.py:28 account.root ids are code strings; `browse(sorted(ids))._as_query()` needs a string-id recordset")
                }
                if leaf.len() == 3 && leaf[0].py_eq(&v!("id")) && leaf[1].py_eq(&v!("parent_of")) {
                    let ids: Vec<String> = leaf[2]
                        .as_slice()
                        .map(|items| items.iter().map(Value::to_string).collect())
                        .unwrap_or_default();
                    let _ = parent_of_codes(&ids);
                    todo!("TODO(port): account_root.py:30 account.root ids are code strings; the accumulated prefixes cannot be browsed (the port's Id enum has no string variant)")
                }
            }
        }
        Err(OdooError::user("Filter on the Account or its Display Name instead"))
    }
}

method! {
    /// `_from_account_code(self, code)` (account_root.py:34), `@api.model`:
    /// `self.browse(code and code[:2])` (see [`root_code`] for the pure
    /// logic).
    pub async fn _from_account_code(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let code: Value = p.get("code", Value::Bool(false))?;
        p.done()?;
        let _ = recs;
        // `self.browse(code and code[:2])` — the pure code logic is
        // [`root_code`]; the string id cannot be browsed
        let root = code.as_str().and_then(root_code);
        let _ = root;
        todo!("TODO(port): account_root.py:35 account.root ids are code strings; `browse` cannot hold them (see root_code())")
    }
}

method! {
    /// `_compute_root(self)` (account_root.py:37): `root.name = root.id` and
    /// `root.parent_id = self.browse(root.id[:-1] if len(root.id) > 1 else
    /// False)` — the ids are code strings (see [`parent_code`]).
    pub async fn _compute_root(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        todo!("TODO(port): account_root.py:37 account.root ids are code strings; the name/parent compute needs a string-id recordset (see parent_code())")
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_describes_the_python_class() {
        let def = AccountRoot;
        assert_eq!(def.module(), "account");
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("account.root"));
        assert_eq!(meta.description.as_deref(), Some("Account codes first 2 digits"));
        // `_auto = False`
        assert!(!meta.auto);
        let fields = AccountRoot.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["name", "parent_id"]);
        let parent_id = fields.iter().find(|f| f.name == "parent_id").unwrap();
        assert_eq!(parent_id.comodel(), Some("account.root"));
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = AccountRoot.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(names, vec!["browse", "_search", "_from_account_code", "_compute_root"]);
        assert!(methods.iter().find(|m| m.name == "browse").unwrap().flags.private_);
        assert!(methods.iter().find(|m| m.name == "_from_account_code").unwrap().flags.model);
    }

    #[test]
    fn test_accumulate_prefixes() {
        // `accumulate('573302')` in the `parent_of` arm of `_search`
        assert_eq!(
            accumulate_prefixes("573302"),
            vec!["5", "57", "573", "5733", "57330", "573302"],
        );
        assert_eq!(accumulate_prefixes(""), Vec::<String>::new());
    }

    #[test]
    fn test_parent_of_codes_sorted_and_deduplicated() {
        // `sorted({s for _id in ids for s in accumulate(_id)})`
        assert_eq!(
            parent_of_codes(&["30".to_string(), "4".to_string()]),
            vec!["3", "30", "4"],
        );
        assert_eq!(
            parent_of_codes(&["57".to_string(), "5700".to_string()]),
            vec!["5", "57", "570", "5700"],
        );
        assert_eq!(parent_of_codes(&[]), Vec::<String>::new());
    }

    #[test]
    fn test_sorted_codes() {
        assert_eq!(
            sorted_codes(&["707".to_string(), "41".to_string(), "41".to_string()]),
            vec!["41", "41", "707"],
        );
    }

    #[test]
    fn test_root_code_takes_the_first_two_digits() {
        // `code and code[:2]` of `_from_account_code`
        assert_eq!(root_code("573302"), Some("57"));
        assert_eq!(root_code("5"), Some("5"));
        assert_eq!(root_code(""), None);
    }

    #[test]
    fn test_parent_code_drops_the_last_digit() {
        // `root.id[:-1] if len(root.id) > 1 else False` of `_compute_root`
        assert_eq!(parent_code("573302"), Some("57330".to_string()));
        assert_eq!(parent_code("57"), Some("5".to_string()));
        assert_eq!(parent_code("5"), None);
        assert_eq!(parent_code(""), None);
    }

    #[test]
    fn test_search_refuses_other_domains() {
        // account_root.py:31: `raise UserError(self.env._("Filter on the
        // Account or its Display Name instead"))`
        let registry = std::sync::Arc::new(super::super::test_fixture::fixture_registry());
        let env = odoo_orm::environments::Environment::null_cursor(registry);
        let recs = env.model("account.root");
        let domain = Value::from_vec([Value::from_vec([v!("name"), v!("="), v!("x")])]);
        let error = super::super::test_fixture::block_on(async {
            recs.call("_search", &[domain], &Object::new()).await
        });
        let message = error.expect_err("only the id domains are supported").to_string();
        assert!(message.contains("Filter on the Account or its Display Name instead"), "{message}");
    }
}
