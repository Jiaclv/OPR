//! Port of `odoo/addons/account/models/mail_message.py` (unit
//! account-mdl-decimal_precision): the `MailMessage` extension backing the
//! restricted audit logs — the computed fields pointing at the audited record
//! of a tracking message, and the delete/write guard.

use std::sync::Arc;

use odoo::prelude::*;

use odoo_orm::addon::ModelDef;
use odoo_orm::domains::{CondValue, Domain};
use odoo_orm::fields::FieldDef;
use odoo_orm::identifiers::Id;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::query::Query;
use odoo_orm::records::Records;

// ---------------------------------------------------------------------------
// Module level: `bypass_token`, `_subselect_domain` and `DOMAINS`
// ---------------------------------------------------------------------------

/// `bypass_token = object()` (mail_message.py:12): the unique identity
/// `_except_audit_log` looks for in the context. Python compares with `is` on
/// an `object()`; the port uses this private marker string (the same trick as
/// the base unit's `ir.attachment` port — RPC could forge it, nothing outside
/// this module passes it).
pub(crate) const BYPASS_AUDIT_TOKEN: &str = "\u{0}account.mail_message.bypass_audit";

/// The value `with_context(bypass_audit=..)` carries.
pub(crate) fn bypass_token() -> Value {
    Value::from(BYPASS_AUDIT_TOKEN)
}

/// `self.env.context.get('bypass_audit') is bypass_token`.
pub(crate) fn is_bypass_audit(recs: &Records) -> bool {
    matches!(recs.env().context().get("bypass_audit"), Some(value) if value.as_str() == Some(BYPASS_AUDIT_TOKEN))
}

/// The models of the `DOMAINS` table, in the order of the Python dict.
pub(crate) const AUDIT_LOG_DOMAIN_MODELS: [&str; 5] =
    ["res.company", "account.move", "account.account", "account.tax", "res.partner"];

/// `_subselect_domain(model, field_name, domain)` (mail_message.py:7): the
/// `('id', 'in', <subselect>)` domain selecting the records of ``model``
/// linked to records satisfying ``domain``.
async fn subselect_domain(model: &Records, field_name: &str, domain: Domain) -> OdooResult<Domain> {
    // `model._search(Domain(field_name, '!=', False) & domain, active_test=False,
    //                bypass_access=True)`
    let guarded = Domain::condition(field_name, "!=", CondValue::from_value(v!(false))).and_(domain);
    let query = model._search(&guarded, 0, None, None, false, true).await?;
    // `Domain('id', 'in', query.subselect(query.table[field_name]))`
    let field_sql = query.table().get_field_sql(field_name).await?;
    let subselect = query.subselect(&[field_sql])?;
    Ok(Domain::condition("id", "in", CondValue::Sql(subselect)))
}

/// The `DOMAINS` table (mail_message.py:13): for each model, the domain
/// factory `(rec, operator, value) -> domain` selecting the records an
/// audit-trail message points at.
async fn audit_log_domain_factory(recs: &Records, model: &str, operator: &str, value: &Value) -> OdooResult<Domain> {
    let condition = |field_expr: &str| Domain::condition(field_expr, operator, CondValue::from_value(value.clone()));
    match model {
        "res.company" => {
            subselect_domain(&recs.model("account.move.line"), "company_id", condition("company_id.restrictive_audit_trail"))
                .await
        }
        "account.move" => Ok(condition("company_id.restrictive_audit_trail")),
        "account.account" => Ok(condition("used").and_(condition("company_ids.restrictive_audit_trail"))),
        "account.tax" => {
            subselect_domain(&recs.model("account.move.line"), "tax_line_id", condition("company_id.restrictive_audit_trail"))
                .await
        }
        "res.partner" => {
            subselect_domain(&recs.model("account.move.line"), "partner_id", condition("company_id.restrictive_audit_trail"))
                .await
        }
        other => Err(OdooError::internal(format!("DOMAINS: no audit-log domain factory for {other}"))),
    }
}

// ---------------------------------------------------------------------------
// `class MailMessage(models.Model)` (mail_message.py:33)
// ---------------------------------------------------------------------------

/// `class MailMessage(models.Model)` (mail_message.py:33): `_inherit = 'mail.message'`.
pub struct MailMessage;

impl ModelDef for MailMessage {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["mail.message"]) // _inherit, no _name
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // account_audit_log_move_id = fields.Many2one(
            //     comodel_name='account.move', string="Journal Entry",
            //     compute=..., search=...)
            FieldDef::many2one("account_audit_log_move_id", "account.move")
                .string("Journal Entry")
                .compute("_compute_account_audit_log_move_id")
                .search("_search_account_audit_log_move_id"),
            FieldDef::many2one("account_audit_log_partner_id", "res.partner")
                .string("Partner")
                .compute("_compute_account_audit_log_partner_id")
                .search("_search_account_audit_log_partner_id"),
            FieldDef::many2one("account_audit_log_account_id", "account.account")
                .string("Account")
                .compute("_compute_account_audit_log_account_id")
                .search("_search_account_audit_log_account_id"),
            FieldDef::many2one("account_audit_log_tax_id", "account.tax")
                .string("Tax")
                .compute("_compute_account_audit_log_tax_id")
                .search("_search_account_audit_log_tax_id"),
            FieldDef::many2one("account_audit_log_company_id", "res.company")
                .string("Company ")
                .compute("_compute_account_audit_log_company_id")
                .search("_search_account_audit_log_company_id"),
            FieldDef::boolean("account_audit_log_restricted")
                .string("Protected by restricted Audit Logs")
                .compute("_compute_account_audit_log_restricted")
                .search("_search_account_audit_log_restricted"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_compute_account_audit_log_move_id", compute_account_audit_log_move_id),
            Method::new("_search_account_audit_log_move_id", search_account_audit_log_move_id),
            Method::new("_compute_account_audit_log_account_id", compute_account_audit_log_account_id),
            Method::new("_search_account_audit_log_account_id", search_account_audit_log_account_id),
            Method::new("_compute_account_audit_log_tax_id", compute_account_audit_log_tax_id),
            Method::new("_search_account_audit_log_tax_id", search_account_audit_log_tax_id),
            Method::new("_compute_account_audit_log_company_id", compute_account_audit_log_company_id),
            Method::new("_search_account_audit_log_company_id", search_account_audit_log_company_id),
            Method::new("_compute_account_audit_log_partner_id", compute_account_audit_log_partner_id),
            Method::new("_search_account_audit_log_partner_id", search_account_audit_log_partner_id),
            Method::new("_compute_account_audit_log_restricted", compute_account_audit_log_restricted),
            Method::new("_search_account_audit_log_restricted", search_account_audit_log_restricted),
            Method::new("_compute_audit_log_related_record_id", compute_audit_log_related_record_id_method),
            Method::new("_search_audit_log_related_record_id", search_audit_log_related_record_id_method),
            // @api.ondelete(at_uninstall=False)
            Method::new("_except_audit_log", except_audit_log).ondelete(false),
            Method::new("write", write),
        ]
    }
}

// ---------------------------------------------------------------------------
// Small dynamic-call helpers
// ---------------------------------------------------------------------------

/// The ids a dynamic-call value stands for (an id, a list of ids or a falsy
/// value).
fn ids_of_value(value: &Value) -> Vec<Id> {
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

/// `' '.join(s.split())`: the string with its whitespace runs collapsed.
fn normalize_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

// ---------------------------------------------------------------------------
// The compute methods
// ---------------------------------------------------------------------------

/// `_compute_audit_log_related_record_id(self, model, fname)` — the plain
/// body (mail_message.py:117), shared by the five related-record computes.
async fn compute_audit_log_related_record_id(recs: &Records, model: &str, fname: &str) -> OdooResult<()> {
    // `messages_of_related = self.filtered(lambda m: m.model == model and m.res_id)`
    let model_name = model.to_string();
    let messages_of_related = recs
        .filtered(|message| {
            let expected_model = model_name.clone();
            Box::pin(async move {
                Ok(message.get("model").await?.to_string() == expected_model
                    && message.get("res_id").await?.is_truthy())
            })
        })
        .await?;
    // `(self - messages_of_related)[fname] = False`
    recs.difference(&messages_of_related)?.set(fname, v!(false)).await?;
    for message in messages_of_related.iter() {
        // `message[fname] = message.res_id`
        let res_id = message.get("res_id").await?;
        message.set(fname, res_id).await?;
    }
    Ok(())
}

odoo_orm::method! {
    /// `_compute_audit_log_related_record_id(self, model, fname)`
    /// (mail_message.py:117) — the registered form of the shared body.
    pub async fn compute_audit_log_related_record_id_method(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model: String = p.get("model", String::new())?;
        let fname: String = p.get("fname", String::new())?;
        p.done()?;
        compute_audit_log_related_record_id(recs, &model, &fname).await?;
        Ok(Ret::None)
    }
}

macro_rules! compute_related_method {
    ($fn_name:ident, $model:expr, $field:expr, $doc:literal) => {
        odoo_orm::method! {
            #[doc = $doc]
            pub async fn $fn_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
                -> OdooResult<Ret>
            {
                Params::new(args, kwargs).done()?;
                compute_audit_log_related_record_id(recs, $model, $field).await?;
                Ok(Ret::None)
            }
        }
    };
}

compute_related_method!(
    compute_account_audit_log_move_id,
    "account.move",
    "account_audit_log_move_id",
    "_compute_account_audit_log_move_id(self) (mail_message.py:72)."
);
compute_related_method!(
    compute_account_audit_log_partner_id,
    "res.partner",
    "account_audit_log_partner_id",
    "_compute_account_audit_log_partner_id(self) (mail_message.py:96)."
);
compute_related_method!(
    compute_account_audit_log_account_id,
    "account.account",
    "account_audit_log_account_id",
    "_compute_account_audit_log_account_id(self) (mail_message.py:78)."
);
compute_related_method!(
    compute_account_audit_log_tax_id,
    "account.tax",
    "account_audit_log_tax_id",
    "_compute_account_audit_log_tax_id(self) (mail_message.py:84)."
);
compute_related_method!(
    compute_account_audit_log_company_id,
    "res.company",
    "account_audit_log_company_id",
    "_compute_account_audit_log_company_id(self) (mail_message.py:90)."
);

// ---------------------------------------------------------------------------
// The search methods
// ---------------------------------------------------------------------------

/// `_search_audit_log_related_record_id(self, model, operator, value)`
/// (mail_message.py:123): the body of the five related-record searches, as a
/// `Domain`.
async fn search_audit_log_related_record_id(recs: &Records, model: &str, operator: &str, value: &Value) -> OdooResult<Domain> {
    let value_is_string = value.as_str().is_some();
    let value_has_string = value
        .as_slice()
        .is_some_and(|items| items.iter().any(|item| item.as_str().is_some()));
    let res_id_domain = if (["like", "ilike", "not ilike", "not like"].contains(&operator) && value_is_string)
        || ((operator == "in" || operator == "not in") && value_has_string)
    {
        // `res_id_domain = [('res_id', 'in',
        //     self.env[model]._search([('display_name', operator, value)]))]`
        let display_name_domain =
            Domain::new(&v!([v!(["display_name", operator.to_string(), value.clone()])]))?;
        let query = recs.env().model(model)._search(&display_name_domain, 0, None, None, true, false).await?;
        Domain::condition("res_id", "in", CondValue::Query(query))
    } else if ["any", "not any", "any!", "not any!"].contains(&operator) {
        // `if isinstance(value, Domain): query = self.env[model]._search(value)
        //  else: query = value`
        let query = match Query::from_token(value) {
            Some(query) => query,
            None => {
                let domain = Domain::new(value)?;
                recs.env().model(model)._search(&domain, 0, None, None, true, false).await?
            }
        };
        // `'in' if operator in ('any', 'any!') else 'not in'`
        let in_operator = if operator == "any" || operator == "any!" { "in" } else { "not in" };
        Domain::condition("res_id", in_operator, CondValue::Query(query))
    } else if operator == "in" || operator == "not in" {
        // `res_id_domain = [('res_id', operator, value)]`
        Domain::condition("res_id", operator, CondValue::from_value(value.clone()))
    } else {
        // Python returns NotImplemented
        return Err(OdooError::internal(format!(
            "_search_audit_log_related_record_id: NotImplemented for operator {operator:?} on {model}"
        )));
    };
    // `return [('model', '=', model)] + res_id_domain`
    Ok(Domain::condition("model", "=", CondValue::from_value(v!(model))).and_(res_id_domain))
}

macro_rules! search_related_method {
    ($fn_name:ident, $model:expr, $doc:literal) => {
        odoo_orm::method! {
            #[doc = $doc]
            pub async fn $fn_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
                -> OdooResult<Ret>
            {
                let mut p = Params::new(args, kwargs);
                let operator: String = p.get("operator", String::new())?;
                let value: Value = p.get("value", Value::Null)?;
                p.done()?;
                let domain = search_audit_log_related_record_id(recs, $model, &operator, &value).await?;
                Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
            }
        }
    };
}

search_related_method!(
    search_account_audit_log_move_id,
    "account.move",
    "_search_account_audit_log_move_id(self, operator, value) (mail_message.py:75)."
);
search_related_method!(
    search_account_audit_log_partner_id,
    "res.partner",
    "_search_account_audit_log_partner_id(self, operator, value) (mail_message.py:99)."
);
search_related_method!(
    search_account_audit_log_account_id,
    "account.account",
    "_search_account_audit_log_account_id(self, operator, value) (mail_message.py:81)."
);
search_related_method!(
    search_account_audit_log_tax_id,
    "account.tax",
    "_search_account_audit_log_tax_id(self, operator, value) (mail_message.py:87)."
);
search_related_method!(
    search_account_audit_log_company_id,
    "res.company",
    "_search_account_audit_log_company_id(self, operator, value) (mail_message.py:93)."
);

/// `_search_account_audit_log_restricted(self, operator, value)` — the body
/// (mail_message.py:108): the tracking messages pointing at records of the
/// `DOMAINS` models restricted by the audit trail.
async fn search_audit_log_restricted_domain(recs: &Records, operator: &str, value: &Value) -> OdooResult<Domain> {
    // `if operator not in ('in', 'not in'): return NotImplemented`
    if operator != "in" && operator != "not in" {
        return Err(OdooError::internal(format!(
            "_search_account_audit_log_restricted: NotImplemented for operator {operator:?} (expected 'in' or 'not in')"
        )));
    }
    let mut branches = Vec::new();
    for model in AUDIT_LOG_DOMAIN_MODELS.iter().copied() {
        // `[('model', '=', model), ('res_id', 'in',
        //    self.env[model]._search(domain_factory(self, operator, value)))]`
        let domain = audit_log_domain_factory(recs, model, operator, value).await?;
        let query = recs.env().model(model)._search(&domain, 0, None, None, true, false).await?;
        branches.push(Domain::and_all([
            Domain::condition("model", "=", CondValue::from_value(v!(model))),
            Domain::condition("res_id", "in", CondValue::Query(query)),
        ]));
    }
    // `Domain('message_type', '=', 'tracking') & Domain.OR(...)`
    Ok(Domain::condition("message_type", "=", CondValue::from_value(v!("tracking")))
        .and_(Domain::or_all(branches)))
}

odoo_orm::method! {
    /// `_search_account_audit_log_restricted(self, operator, value)`
    /// (mail_message.py:108).
    pub async fn search_account_audit_log_restricted(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let value: Value = p.get("value", Value::Null)?;
        p.done()?;
        let domain = search_audit_log_restricted_domain(recs, &operator, &value).await?;
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }
}

odoo_orm::method! {
    /// `_search_audit_log_related_record_id(self, model, operator, value)`
    /// (mail_message.py:123) — the registered form of the shared body.
    pub async fn search_audit_log_related_record_id_method(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model: String = p.get("model", String::new())?;
        let operator: String = p.get("operator", String::new())?;
        let value: Value = p.get("value", Value::Null)?;
        p.done()?;
        let domain = search_audit_log_related_record_id(recs, &model, &operator, &value).await?;
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }
}

odoo_orm::method! {
    /// `_compute_account_audit_log_restricted(self)` (mail_message.py:102):
    /// mark the messages pointing at restricted records.
    pub async fn compute_account_audit_log_restricted(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // `self.account_audit_log_restricted = False`
        recs.set("account_audit_log_restricted", v!(false)).await?;
        // `potentially_restricted := self.filtered(lambda r: r.model in DOMAINS)`
        let potentially_restricted = recs
            .filtered(|message| {
                Box::pin(async move {
                    let model = message.get("model").await?.to_string();
                    Ok(AUDIT_LOG_DOMAIN_MODELS.contains(&model.as_str()))
                })
            })
            .await?;
        if !potentially_restricted.is_empty() {
            // `restricted = self.search(Domain('id', 'in', potentially_restricted.ids)
            //                          + self._search_account_audit_log_restricted('in', [True]))`
            let restricted_domain = search_audit_log_restricted_domain(recs, "in", &v!([true])).await?;
            let ids = Value::from_vec(potentially_restricted.ids().iter().map(Id::to_value).collect::<Vec<_>>());
            let combined = Domain::condition("id", "in", CondValue::from_value(ids)).and_(restricted_domain);
            let restricted = recs.search(&Value::from_vec(combined.iter_legacy()), 0, None, None).await?;
            // `restricted.account_audit_log_restricted = True`
            restricted.set("account_audit_log_restricted", v!(true)).await?;
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// The delete and write guards
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_except_audit_log(self)` (mail_message.py:143),
    /// `@api.ondelete(at_uninstall=False)`.
    pub async fn except_audit_log(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // `if self.env.context.get('bypass_audit') is bypass_token
        //     or 'account' in self.pool.uninstalling_modules: return`
        if is_bypass_audit(recs) || recs.env().registry().uninstalling_modules.contains("account") {
            return Ok(Ret::None);
        }
        for message in recs.iter() {
            // `if message.account_audit_log_move_id
            //     and not message.account_audit_log_move_id.posted_before: continue`
            let move_id = message.get("account_audit_log_move_id").await?;
            if move_id.is_truthy() {
                let move_ = recs.env().model("account.move").browse(ids_of_value(&move_id));
                if !move_.get("posted_before").await?.is_truthy() {
                    continue;
                }
            }
            // `if message.account_audit_log_restricted: raise UserError(...)`
            if message.get("account_audit_log_restricted").await?.is_truthy() {
                return Err(OdooError::user(
                    "You cannot remove parts of a restricted audit trail. Archive the record instead.",
                ));
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `write(self, vals)` (mail_message.py:152): run the audit-log guard when
    /// a protected field or the subject/body changes. We allow any whitespace
    /// modifications in the subject.
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p
            .get::<Value>("vals", Value::Null)?
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("write() expects a dict of values"))?;
        p.done()?;

        // `normalized_subject = ' '.join(vals['subject'].split()) if vals.get('subject') else None`
        let normalized_subject =
            vals.get("subject").filter(|subject| subject.is_truthy()).map(|subject| normalize_whitespace(&subject.to_string()));

        // `vals.keys() & {'res_id', 'res_model', 'message_type', 'subtype_id'}`
        let mut must_check = ["res_id", "res_model", "message_type", "subtype_id"]
            .iter()
            .any(|key| vals.contains_key(*key));
        // `('subject' in vals and any(' '.join(s.subject.split()) != normalized_subject
        //                             for s in self if s.subject))`
        if !must_check && vals.contains_key("subject") {
            for record in recs.iter() {
                let subject = record.get("subject").await?;
                if subject.is_truthy()
                    && Some(normalize_whitespace(&subject.to_string())) != normalized_subject
                {
                    must_check = true;
                    break;
                }
            }
        }
        // `('body' in vals and any(self.mapped('body')))`
        if !must_check && vals.contains_key("body") {
            must_check = recs.mapped("body").await?.iter().any(Value::is_truthy);
        }
        if must_check {
            // `self._except_audit_log()`
            recs.call("_except_audit_log", &[], &Object::new()).await?;
        }
        cx.call_super(recs, args, kwargs).await
    }
}

/// The classes of this Python file, for the unit's `defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(MailMessage)]
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_fields_and_methods_match_the_python_extension() {
        let def = MailMessage;
        assert_eq!(def.module(), "account");
        let meta = def.meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["mail.message".to_string()]);

        let fields = def.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "account_audit_log_move_id",
                "account_audit_log_partner_id",
                "account_audit_log_account_id",
                "account_audit_log_tax_id",
                "account_audit_log_company_id",
                "account_audit_log_restricted",
            ]
        );
        // each computed field declares its search method
        let move_field = fields.iter().find(|f| f.name == "account_audit_log_move_id").unwrap();
        assert_eq!(move_field.string.as_deref(), Some("Journal Entry"));
        assert_eq!(move_field.compute.as_ref().and_then(odoo_orm::fields::MethodSpec::as_name), Some("_compute_account_audit_log_move_id"));
        assert_eq!(move_field.search.as_ref().and_then(odoo_orm::fields::MethodSpec::as_name), Some("_search_account_audit_log_move_id"));
        let restricted = fields.iter().find(|f| f.name == "account_audit_log_restricted").unwrap();
        assert_eq!(restricted.string.as_deref(), Some("Protected by restricted Audit Logs"));
        assert_eq!(restricted.ty, odoo_orm::fields::FieldType::Boolean);

        let methods = def.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_compute_account_audit_log_move_id",
                "_search_account_audit_log_move_id",
                "_compute_account_audit_log_account_id",
                "_search_account_audit_log_account_id",
                "_compute_account_audit_log_tax_id",
                "_search_account_audit_log_tax_id",
                "_compute_account_audit_log_company_id",
                "_search_account_audit_log_company_id",
                "_compute_account_audit_log_partner_id",
                "_search_account_audit_log_partner_id",
                "_compute_account_audit_log_restricted",
                "_search_account_audit_log_restricted",
                "_compute_audit_log_related_record_id",
                "_search_audit_log_related_record_id",
                "_except_audit_log",
                "write",
            ]
        );
        // @api.ondelete(at_uninstall=False)
        let ondelete = methods
            .iter()
            .find(|m| m.name == "_except_audit_log")
            .map(|m| m.flags.ondelete.map(|flag| flag.at_uninstall))
            .flatten();
        assert_eq!(ondelete, Some(false));
    }

    #[test]
    fn test_bypass_token_is_the_private_marker() {
        // the token the merge wizard puts in the context and the guard reads
        assert_eq!(bypass_token().as_str(), Some(BYPASS_AUDIT_TOKEN));
        assert_ne!(BYPASS_AUDIT_TOKEN, "");
    }

    #[test]
    fn test_normalize_whitespace_is_python_split_join() {
        // `' '.join(s.split())`
        assert_eq!(normalize_whitespace("hello   world\n\tfoo"), "hello world foo");
        assert_eq!(normalize_whitespace("  padded  "), "padded");
        assert_eq!(normalize_whitespace(""), "");
        assert_eq!(normalize_whitespace("   "), "");
    }

    #[test]
    fn test_audit_log_domain_models_match_the_domains_dict() {
        // the keys of the Python DOMAINS dict, in order
        assert_eq!(AUDIT_LOG_DOMAIN_MODELS, ["res.company", "account.move", "account.account", "account.tax", "res.partner"]);
    }
}
