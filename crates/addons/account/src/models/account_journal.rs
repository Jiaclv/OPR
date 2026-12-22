//! Port of `odoo/addons/account/models/account_journal.py` —
//! `AccountJournalGroup` (`account.journal.group`) and `AccountJournal`
//! (`account.journal`), the journals that group the accounting entries.
//! (unit account-mdl-account_journal)
//!
//! `AccountJournal` (Python lines 37-1424) is split into topic submodules
//! under `account_journal/`:
//! - [`model`]: the `ModelDef` description (meta, fields, methods),
//! - [`defaults`]: the default helpers and the default-account domain (L51-82),
//! - [`compute`]: the compute and onchange methods (L300-597, 711-733, 1122-1130),
//! - [`checks`]: the `@api.constrains` methods (L599-709),
//! - [`payment_information`]: the payment-method machinery (L325-391, 625-688, 1090-1120, 1245-1270),
//! - [`crud`]: unlink/copy_data/write/create and the alias helpers (L734-1088),
//! - [`methods`]: the reporting and notification methods (L1132-1424).

#[path = "account_journal/model.rs"]
pub mod model;
#[path = "account_journal/defaults.rs"]
pub mod defaults;
#[path = "account_journal/compute.rs"]
pub mod compute;
#[path = "account_journal/checks.rs"]
pub mod checks;
#[path = "account_journal/payment_information.rs"]
pub mod payment_information;
#[path = "account_journal/crud.rs"]
pub mod crud;
#[path = "account_journal/methods.rs"]
pub mod methods;

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::model_class::{ModelMeta, SqlConstraint};
use odoo_orm::prelude::*;

// -------------------------------------------------------------------------
// Helpers shared by the submodules
// -------------------------------------------------------------------------

/// The record ids a dynamic-call argument stands for (an id, a list of ids or
/// a falsy value). Recordsets travel through dynamic calls as ids
/// (contract §14).
pub(crate) fn ids_of_value(value: &Value) -> Vec<Id> {
    let mut ids = Vec::new();
    match value {
        Value::Int(id) => ids.push(Id::Db(*id)),
        items @ (Value::Array(_) | Value::Tuple(_)) => {
            if let Some(items) = items.as_slice() {
                ids.extend(items.iter().filter_map(|v| v.as_i64().map(Id::Db)));
            }
        }
        _ => {}
    }
    ids
}

/// The ids of a recordset as the `Value` a dynamic call carries (an empty
/// recordset gives `False`; an unsaved id is an error, like passing a
/// not-yet-created record through RPC).
pub(crate) fn rec_ids_value_of(recs: &Records) -> OdooResult<Value> {
    let mut ids = Vec::with_capacity(recs.len());
    for id in recs.ids() {
        match id.as_i64() {
            Some(id) => ids.push(Value::Int(id)),
            None => {
                return Err(OdooError::internal(
                    "cannot pass a not-yet-saved recordset through a dynamic call",
                ));
            }
        }
    }
    if ids.is_empty() {
        return Ok(Value::Bool(false));
    }
    Ok(Value::from_vec(ids))
}

/// The value of a `Ret` known to carry one (`Ret::None` reads as the falsy
/// `False`; a recordset result reads as its ids — a `Records` cannot be
/// stored in a `Value`, contract §14).
pub(crate) fn into_value(ret: Ret) -> Value {
    match ret {
        Ret::Value(value) => value,
        Ret::None => Value::Bool(false),
        Ret::Records(recs) => rec_ids_value_of(&recs).unwrap_or(Value::Bool(false)),
    }
}

/// The recordset of a dynamic-call result that carries one. A value result is
/// read back as ids on ``model`` (the RPC shape of a recordset).
pub(crate) fn into_recs(ret: Ret, model: &Records) -> OdooResult<Records> {
    match ret {
        Ret::Records(recs) => Ok(recs),
        Ret::None => Ok(model.browse(())),
        Ret::Value(value) => Ok(model.browse(ids_of_value(&value))),
    }
}

/// `self.env.ref(xml_id)` (raising when the external id does not exist).
pub(crate) async fn env_ref(recs: &Records, xml_id: &str) -> OdooResult<Records> {
    recs.env()
        .ref_(xml_id, true)
        .await?
        .ok_or_else(|| OdooError::missing(format!("No matching record found for external id '{xml_id}'")))
}

/// `urllib.parse.urlencode(params)`: percent-encode the values the way
/// `quote_plus` does (space as `+`, everything outside the unreserved set
/// escaped), enough for the query strings this file builds.
pub(crate) fn urlencode(params: &[(&str, &str)]) -> String {
    let mut encoded = Vec::with_capacity(params.len());
    for (key, value) in params {
        encoded.push(format!("{}={}", quote_plus(key), quote_plus(value)));
    }
    encoded.join("&")
}

/// `urllib.parse.quote_plus(string)`.
fn quote_plus(string: &str) -> String {
    let mut out = String::with_capacity(string.len());
    for byte in string.bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'_' | b'.' | b'-' | b'~' => {
                out.push(byte as char);
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

// -------------------------------------------------------------------------
// AccountJournalGroup — `class AccountJournalGroup(models.Model)`
// (account_journal.py:17-34)
// -------------------------------------------------------------------------

/// `account.journal.group`: a ledger group the journals can be attached to.
pub struct AccountJournalGroup;

impl ModelDef for AccountJournalGroup {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("account.journal.group")
            .description("Account Journal Group")
            .sql_constraint(SqlConstraint::new(
                "_uniq_name",
                "unique(name)",
                "A Ledger group name must be unique.",
            ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name")
                .string("Ledger group")
                .required(true)
                .translate(true),
            FieldDef::one2many("included_journal_ids", "account.journal", "journal_group_id")
                .string("Included Journals")
                .context(vals! {"active_test": false}),
            FieldDef::integer("sequence").default(v!(10)),
        ]
    }
}

/// The model classes of this unit file, in the order of the Python file.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(AccountJournalGroup), Arc::new(model::AccountJournal)]
}

// -------------------------------------------------------------------------
// Tests
// -------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_describes_the_python_classes() {
        let group = AccountJournalGroup;
        assert_eq!(group.module(), "account");
        let meta = group.meta();
        assert_eq!(meta.name.as_deref(), Some("account.journal.group"));
        assert_eq!(meta.description.as_deref(), Some("Account Journal Group"));
        assert_eq!(meta.sql_constraints.len(), 1);
        assert_eq!(meta.sql_constraints[0].name, "_uniq_name");
        assert_eq!(meta.sql_constraints[0].definition, "unique(name)");
        let names: Vec<String> = group.fields().iter().map(|f| f.name.clone()).collect();
        assert_eq!(names, vec!["name", "included_journal_ids", "sequence"]);
    }

    #[test]
    fn test_defs_lists_the_classes_in_file_order() {
        let defs = defs();
        let names: Vec<Option<String>> = defs
            .iter()
            .map(|def| def.meta().name.clone())
            .collect();
        assert_eq!(
            names,
            vec![Some("account.journal.group".to_string()), Some("account.journal".to_string())]
        );
    }

    #[test]
    fn test_urlencode_matches_urllib() {
        assert_eq!(urlencode(&[("token", "abc")]), "token=abc");
        // the base64url alphabet of `hash_sign` passes through
        assert_eq!(urlencode(&[("token", "a-b_1.2~3")]), "token=a-b_1.2~3");
        // spaces become '+' and the rest is percent-escaped, like quote_plus
        assert_eq!(urlencode(&[("token", "a b&c")]), "token=a+b%26c");
        assert_eq!(urlencode(&[("a", "1"), ("b", "2")]), "a=1&b=2");
    }

    #[test]
    fn test_ids_of_value_shapes() {
        assert_eq!(ids_of_value(&v!(42)), vec![Id::Db(42)]);
        assert_eq!(ids_of_value(&v!([1, 2])), vec![Id::Db(1), Id::Db(2)]);
        assert!(ids_of_value(&Value::Bool(false)).is_empty());
        assert!(ids_of_value(&Value::Null).is_empty());
    }

    #[test]
    fn test_into_value_shapes() {
        assert_eq!(into_value(Ret::None), Value::Bool(false));
        assert_eq!(into_value(Ret::Value(v!("x"))), v!("x"));
    }
}
