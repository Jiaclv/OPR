//! Port of `odoo/addons/account/models/account_reconcile_model.py`:
//! `AccountReconcileModelLine` (`account.reconcile.model.line`, the rules for
//! the reconciliation model) and `AccountReconcileModel`
//! (`account.reconcile.model`, the preset creating journal entries during the
//! invoices and payments matching).

use regex::Regex;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, IndexSpec, SelectionSpec};
use odoo_orm::method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

use super::{db_id, id_or_false};

// ---------------------------------------------------------------------------
// `AccountReconcileModelLine` (account_reconcile_model.py:7).
// ---------------------------------------------------------------------------

/// `class AccountReconcileModelLine(models.Model)`
/// (account_reconcile_model.py:7): one write-off line of a reconciliation
/// model (`_name = 'account.reconcile.model.line'`,
/// `_inherit = ['analytic.mixin']`, `_order = 'sequence, id'`,
/// `_check_company_auto = True`).
pub struct AccountReconcileModelLine;

impl ModelDef for AccountReconcileModelLine {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        let mut meta = ModelMeta::new("account.reconcile.model.line") // _name
            .description("Rules for the reconciliation model")         // _description
            .order("sequence, id");                                    // _order
        meta.inherit = vec!["analytic.mixin".to_string()]; // _inherit
        meta.check_company_auto = Some(true);              // _check_company_auto
        meta
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2one("model_id", "account.reconcile.model")
                .readonly(true)
                .index(IndexSpec::BTreeNotNull) // index='btree_not_null'
                .ondelete("cascade"),
            FieldDef::many2one("company_id", "res.company").related("model_id.company_id").store(true),
            FieldDef::integer("sequence").required(true).default(v!(10)),
            FieldDef::many2one("account_id", "account.account")
                .string("Account")
                .ondelete("cascade")
                .domain("[('account_type', '!=', 'off_balance')]")
                .check_company(true),
            FieldDef::many2one("partner_id", "res.partner").string("Partner"),
            FieldDef::char("label").string("Label").translate(true),
            FieldDef::selection(
                "amount_type",
                SelectionSpec::Static(vec![
                    ("fixed".into(), "Fixed".into()),
                    ("percentage".into(), "Percentage of balance".into()),
                    ("percentage_st_line".into(), "Percentage of transaction".into()),
                    ("regex".into(), "From label".into()),
                ]),
            )
            .required(true)
            .default(v!("percentage")),
            // technical shortcut to parse the amount to a float
            FieldDef::float("amount").string("Float Amount").compute("_compute_float_amount").store(true),
            FieldDef::char("amount_string")
                .string("Amount")
                .default(v!("100"))
                .required(true)
                .help(
                    "Value for the amount of the writeoff line\n    \
                     * Percentage: Percentage of the balance, between 0 and 100.\n    \
                     * Fixed: The fixed value of the writeoff. The amount will count as a debit if it is negative, as a credit if it is positive.\n    \
                     * From Label: There is no need for regex delimiter, only the regex is needed. For instance if you want to extract the amount from\nR:9672938 10/07 AX 9415126318 T:5L:NA BRT: 3358,07 C:\nYou could enter\nBRT: ([\\d,]+)\n    \
                     If the label is \"01870912 0009065 00115\" and you need the amount in decimal\n    \
                     format (e.g. 90.65), you can use a regex with capturing groups, for example:\n        \
                     \\s+0*(\\d+?)(\\d{2})(?=\\s)\n    \
                     In this case:\n    \
                     \u{2022} the first group captures the integer part\n    \
                     \u{2022} the second group captures the decimal part (last two digits)\n    ",
                ),
            FieldDef::many2many(
                "tax_ids",
                "account.tax",
                "account_reconcile_model_line_account_tax_rel",
                "account_reconcile_model_line_id",
                "account_tax_id",
            )
            .string("Taxes")
            .ondelete("restrict")
            .check_company(true),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.onchange('amount_type')
            Method::new("_onchange_amount_type", _onchange_amount_type).onchange(&["amount_type"]),
            // @api.depends('amount_string')
            Method::new("_compute_float_amount", _compute_float_amount).depends(&["amount_string"]),
            // @api.constrains('amount_string')
            Method::new("_validate_amount", _validate_amount).constrains(&["amount_string"]),
        ]
    }
}

method! {
    /// `_onchange_amount_type(self)` (account_reconcile_model.py:62),
    /// `@api.onchange('amount_type')`.
    pub async fn _onchange_amount_type(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let amount_type = recs.get("amount_type").await?;
        let amount_string = if amount_type == v!("percentage") || amount_type == v!("percentage_st_line") {
            v!("100")
        } else if amount_type == v!("regex") || amount_type == v!("from_transaction_details") {
            v!("([\\d,]+)")
        } else {
            v!("")
        };
        recs.set("amount_string", amount_string).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_float_amount(self)` (account_reconcile_model.py:70),
    /// `@api.depends('amount_string')`: `float(record.amount_string)`, 0 on a
    /// `ValueError` (a falsy `amount_string` is `False`, which `float()`
    /// accepts as 0).
    pub async fn _compute_float_amount(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let raw = record.get("amount_string").await?;
            let amount = match &raw {
                Value::Null => {
                    return Err(OdooError::internal(
                        "float() argument must be a string or a real number, not 'NoneType'",
                    ))
                }
                other => other.to_f64().unwrap_or(0.0),
            };
            record.set("amount", Value::from(amount)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_validate_amount(self)` (account_reconcile_model.py:78),
    /// `@api.constrains('amount_string')`.
    pub async fn _validate_amount(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let amount_type = record.get("amount_type").await?;
            let amount = record
                .get("amount")
                .await?
                .to_f64()
                .ok_or_else(|| OdooError::internal("amount is not a float"))?;
            if amount_type == v!("fixed") && amount == 0.0 {
                return Err(OdooError::user("The amount is not a number"));
            }
            if amount_type == v!("percentage_st_line") && amount == 0.0 {
                return Err(OdooError::user("Transaction percentage can't be 0"));
            }
            if amount_type == v!("percentage") && amount == 0.0 {
                return Err(OdooError::user("Balance percentage can't be 0"));
            }
            if amount_type == v!("regex") {
                let pattern = match record.get("amount_string").await? {
                    Value::Str(pattern) => pattern,
                    other => {
                        return Err(OdooError::internal(format!(
                            "re.compile: expected a string pattern, got {}",
                            other.py_repr()
                        )))
                    }
                };
                if Regex::new(&pattern).is_err() {
                    return Err(OdooError::user("The regex is not valid"));
                }
            }
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// `AccountReconcileModel` (account_reconcile_model.py:93).
// ---------------------------------------------------------------------------

/// `class AccountReconcileModel(models.Model)` (account_reconcile_model.py:93):
/// a preset creating journal entries during the invoices and payments matching
/// (`_name = 'account.reconcile.model'`, `_inherit = ['mail.thread']`,
/// `_order = 'sequence, id'`, `_check_company_auto = True`).
pub struct AccountReconcileModel;

impl ModelDef for AccountReconcileModel {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        let mut meta = ModelMeta::new("account.reconcile.model") // _name
            .description("Preset to create journal entries during a invoices and payments matching") // _description
            .order("sequence, id");                                     // _order
        meta.inherit = vec!["mail.thread".to_string()]; // _inherit
        meta.check_company_auto = Some(true);           // _check_company_auto
        meta
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // == Base fields ==
            FieldDef::boolean("active").default(v!(true)),
            FieldDef::char("name").string("Name").required(true).translate(true),
            FieldDef::integer("sequence").required(true).default(v!(10)),
            // `default=lambda self: self.env.company` — the port spells the
            // lambda `default="_default_company"` (contract §13)
            FieldDef::many2one("company_id", "res.company")
                .string("Company")
                .required(true)
                .readonly(true)
                .default("_default_company"),
            FieldDef::selection(
                "trigger",
                SelectionSpec::Static(vec![
                    ("manual".into(), "Manual".into()),
                    ("auto_reconcile".into(), "Automated".into()),
                ]),
            )
            .compute("_compute_trigger")
            .required(true)
            .store(true)
            .readonly(false)
            .precompute(true)
            .tracking(true) // `tracking=True` (account_reconcile_model.py:114)
            .help("Validate the transaction automatically (reconciliation based on your rule)."),
            FieldDef::many2one("next_activity_type_id", "mail.activity.type").string("Next Activity"),

            // ===== Conditions =====
            FieldDef::boolean("can_be_proposed").compute("_compute_can_be_proposed").store(true).copy(false),
            FieldDef::many2one("mapped_partner_id", "res.partner")
                .compute("_compute_partner_mapping")
                .store(true)
                .copy(false),
            FieldDef::many2many("match_journal_ids", "account.journal", "account_reconcile_model_account_journal_rel", "account_reconcile_model_id", "account_journal_id")
                .string("Journals")
                .domain("[('type', 'in', ('bank', 'cash', 'credit'))]")
                .check_company(true)
                .help("The reconciliation model will only be available from the selected journals."),
            FieldDef::selection(
                "match_amount",
                SelectionSpec::Static(vec![
                    ("lower".into(), "Is lower than or equal to".into()),
                    ("greater".into(), "Is greater than or equal to".into()),
                    ("between".into(), "Is between".into()),
                ]),
            )
            .string("Amount")
            .tracking(true) // `tracking=True` (account_reconcile_model.py:139)
            .help("The reconciliation model will only be applied when the amount being lower than, greater than or between specified amount(s)."),
            FieldDef::float("match_amount_min").string("Amount Min Parameter").tracking(true), // `tracking=True` (account_reconcile_model.py:141)
            FieldDef::float("match_amount_max").string("Amount Max Parameter").tracking(true), // `tracking=True` (account_reconcile_model.py:142)
            FieldDef::selection(
                "match_label",
                SelectionSpec::Static(vec![
                    ("contains".into(), "Contains".into()),
                    ("not_contains".into(), "Not Contains".into()),
                    ("match_regex".into(), "Match Regex".into()),
                ]),
            )
            .string("Label")
            .tracking(true) // `tracking=True` (account_reconcile_model.py:147)
            .help(
                "The reconciliation model will only be applied when either the transaction label, the transaction details or the note matches the following:\n        \
                 * Contains: The transaction must contain this string (case insensitive).\n        \
                 * Not Contains: Negation of \"Contains\".\n        \
                 * Match Regex: Define your own regular expression.",
            ),
            FieldDef::char("match_label_param").string("Label Parameter").tracking(true), // `tracking=True` (account_reconcile_model.py:151)
            FieldDef::many2many("match_partner_ids", "res.partner", "account_reconcile_model_res_partner_rel", "account_reconcile_model_id", "res_partner_id")
                .string("Partners")
                .help("The reconciliation model will only be applied to the selected customers/vendors."),
            FieldDef::float("payment_tolerance").string("Payment Tolerance").required(true).default(v!(0.0)).tracking(true), // `tracking=True` (account_reconcile_model.py:158)
            FieldDef::selection(
                "payment_tolerance_type",
                SelectionSpec::Static(vec![
                    ("amount".into(), "In amount".into()),
                    ("percentage".into(), "In percentage".into()),
                ]),
            )
            .required(true)
            .default(v!("percentage"))
            .tracking(true), // `tracking=True` (account_reconcile_model.py:163)
            FieldDef::selection(
                "matching_order",
                SelectionSpec::Static(vec![
                    ("new_first".into(), "Newest first".into()),
                    ("old_first".into(), "Oldest first".into()),
                ]),
            )
            .required(true)
            .default(v!("old_first"))
            .tracking(true), // `tracking=True` (account_reconcile_model.py:167)
            FieldDef::selection(
                "rule_type",
                SelectionSpec::Static(vec![
                    ("matching_rule".into(), "Matching rule".into()),
                    ("reco_model".into(), "Reconciliation model".into()),
                ]),
            )
            .default(v!("reco_model")),
            FieldDef::one2many("line_ids", "account.reconcile.model.line", "model_id").copy(true),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.constrains('payment_tolerance', 'payment_tolerance_type', 'rule_type')
            Method::new("_check_matching_rules", _check_matching_rules)
                .constrains(&["payment_tolerance", "payment_tolerance_type", "rule_type"]),
            // @api.constrains('match_label', 'match_label_param')
            Method::new("_check_match_label_param", _check_match_label_param)
                .constrains(&["match_label", "match_label_param"]),
            Method::new("_default_company", _default_company),
            // @api.depends('mapped_partner_id', 'match_label', 'match_amount', 'match_partner_ids', 'trigger')
            Method::new("_compute_can_be_proposed", _compute_can_be_proposed).depends(&[
                "mapped_partner_id",
                "match_label",
                "match_amount",
                "match_partner_ids",
                "trigger",
            ]),
            // @api.depends('match_label', 'line_ids.partner_id', 'line_ids.account_id')
            Method::new("_compute_partner_mapping", _compute_partner_mapping)
                .depends(&["match_label", "line_ids.partner_id", "line_ids.account_id"]),
            // @api.depends('rule_type')
            Method::new("_compute_trigger", _compute_trigger).depends(&["rule_type"]),
            Method::new("action_set_manual", action_set_manual),
            Method::new("action_set_auto_reconcile", action_set_auto_reconcile),
            Method::new("action_reconcile_stat", action_reconcile_stat),
        ]
    }
}

method! {
    /// `_check_matching_rules(self)` (account_reconcile_model.py:176),
    /// `@api.constrains('payment_tolerance', 'payment_tolerance_type', 'rule_type')`.
    pub async fn _check_matching_rules(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for model in recs.iter() {
            let tolerance_type = model.get("payment_tolerance_type").await?;
            let tolerance = model
                .get("payment_tolerance")
                .await?
                .to_f64()
                .ok_or_else(|| OdooError::internal("payment_tolerance is not a float"))?;
            if tolerance_type == v!("amount") && tolerance < 0.0 {
                return Err(OdooError::validation("The payment tolerance must be positive."));
            }
            if tolerance_type == v!("percentage") && !(0.0..=100.0).contains(&tolerance) {
                return Err(OdooError::validation("The percentage tolerance must be between 0 and 100."));
            }
            let rule_type = model.get("rule_type").await?;
            let trigger = model.get("trigger").await?;
            if rule_type == v!("matching_rule") && trigger != v!("auto_reconcile") {
                return Err(OdooError::validation("Matching rules must be automatic."));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_match_label_param(self)` (account_reconcile_model.py:186),
    /// `@api.constrains('match_label', 'match_label_param')`.
    pub async fn _check_match_label_param(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let match_label = record.get("match_label").await?;
            if match_label == v!("match_regex") {
                let pattern = match record.get("match_label_param").await? {
                    Value::Str(pattern) => pattern,
                    other => {
                        return Err(OdooError::internal(format!(
                            "re.compile: expected a string pattern, got {}",
                            other.py_repr()
                        )))
                    }
                };
                if Regex::new(&pattern).is_err() {
                    return Err(OdooError::user("The regex is not valid"));
                }
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_default_company(self)` (account_reconcile_model.py:107): the port
    /// spells the Python lambda `default=lambda self: self.env.company` as the
    /// `default="_default_company"` method, returning the company id (a
    /// default method returns a `Value` in the port).
    pub async fn _default_company(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let company = recs.env().company().await?;
        Ok(Ret::Value(id_or_false(&company)?))
    }
}

method! {
    /// `_compute_can_be_proposed(self)` (account_reconcile_model.py:195),
    /// `@api.depends('mapped_partner_id', 'match_label', 'match_amount',
    /// 'match_partner_ids', 'trigger')`.
    pub async fn _compute_can_be_proposed(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for model in recs.iter() {
            let mapped_partner_id = model.recs("mapped_partner_id").await?;
            let match_label = model.get("match_label").await?.is_truthy();
            let match_amount = model.get("match_amount").await?.is_truthy();
            let match_partner_ids = model.recs("match_partner_ids").await?;
            let trigger = model.get("trigger").await?;
            let can_be_proposed = mapped_partner_id.is_empty()
                && (match_label
                    || match_amount
                    || !match_partner_ids.is_empty()
                    || trigger == v!("auto_reconcile"));
            model.set("can_be_proposed", Value::Bool(can_be_proposed)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_partner_mapping(self)` (account_reconcile_model.py:200),
    /// `@api.depends('match_label', 'line_ids.partner_id', 'line_ids.account_id')`.
    pub async fn _compute_partner_mapping(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for model in recs.iter() {
            let match_label = model.get("match_label").await?.is_truthy();
            let line_ids = model.recs("line_ids").await?;
            let mut mapped_partner_id = Value::Bool(false);
            // `is_partner_mapping and model.line_ids[0].partner_id.id`
            if match_label && line_ids.len() == 1 {
                let line = line_ids.browse(line_ids.ids()[0].clone());
                let partner = line.recs("partner_id").await?;
                let account = line.recs("account_id").await?;
                if !partner.is_empty() && account.is_empty() {
                    mapped_partner_id = id_or_false(&partner)?;
                }
            }
            model.set("mapped_partner_id", mapped_partner_id).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_trigger(self)` (account_reconcile_model.py:206),
    /// `@api.depends('rule_type')`.
    pub async fn _compute_trigger(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for model in recs.iter() {
            let rule_type = model.get("rule_type").await?;
            let trigger = if rule_type == v!("matching_rule") { "auto_reconcile" } else { "manual" };
            model.set("trigger", v!(trigger)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `action_set_manual(self)` (account_reconcile_model.py:210).
    pub async fn action_set_manual(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.set("trigger", v!("manual")).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `action_set_auto_reconcile(self)` (account_reconcile_model.py:213).
    pub async fn action_set_auto_reconcile(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.set("trigger", v!("auto_reconcile")).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `action_reconcile_stat(self)` (account_reconcile_model.py:216): the
    /// action opening the moves the model created.
    pub async fn action_reconcile_stat(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        // `action = self.env["ir.actions.actions"]._for_xml_id("account.action_move_journal_line")`
        let mut action = super::ret_object(
            recs
                .model("ir.actions.actions")
                .call("_for_xml_id", &[v!("account.action_move_journal_line")], &Object::new())
                .await?,
            "ir.actions.actions._for_xml_id",
        )?;
        // `self.env.cr.execute('SELECT ARRAY_AGG(DISTINCT move_id) FROM
        //   account_move_line WHERE reconcile_model_id = %s', [self.id])`
        let id = recs.id()?;
        let id_value = Value::Int(db_id(&id)?);
        recs.env()
            .cr()
            .execute(
                "SELECT ARRAY_AGG(DISTINCT move_id) FROM account_move_line WHERE reconcile_model_id = %s",
                &[id_value],
            )
            .await?;
        let row: Option<Vec<Value>> = recs.env().cr().fetchone().await?;
        // Python: `self.env.cr.fetchone()[0]` — an `IndexError`/`TypeError`
        // without a row
        let move_ids = row
            .and_then(|row| row.into_iter().next())
            .ok_or_else(|| OdooError::internal("the reconcile stat query returned no row"))?;
        action.insert("context".into(), Value::Object(Object::new()));
        action.insert("domain".into(), v!([v!(["id", "in", move_ids])]));
        action.insert(
            "help".into(),
            v!("<p class=\"o_view_nocontent_empty_folder\">This reconciliation model has created no entry so far</p>"),
        );
        Ok(Ret::Value(Value::Object(action)))
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Arc as StdArc;

    use odoo_orm::environments::Environment;
    use odoo_orm::fields::SelectionSpec as TestSelectionSpec;
    use odoo_orm::model_class::{MethodChain, ModelClass};
    use odoo_orm::registry::Registry;

    /// A field of ``model`` with the attributes the registry composition
    /// computes ([`FieldDef::setup_attrs`]).
    fn defined(model: &str, field: FieldDef) -> FieldDef {
        let name = field.name.clone();
        let mut field = field;
        field.setup_attrs(model, &name);
        field
    }

    /// An `ir.default` model whose `_get_model_defaults` returns an empty dict.
    fn register_empty_ir_default(registry: &mut Registry) {
        odoo_orm::method! {
            async fn _get_model_defaults(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
                -> OdooResult<Ret>
            {
                Ok(Ret::Value(Value::Object(Object::new())))
            }
        }
        let mut ir_default = ModelClass::new("ir.default", ModelMeta::new("ir.default"));
        ir_default.methods.insert(
            "_get_model_defaults".to_string(),
            StdArc::new(MethodChain::from_methods(vec![Method::new("_get_model_defaults", _get_model_defaults)])),
        );
        registry.set_model("ir.default", StdArc::new(ir_default));
    }

    /// A `block_on` for the async tests: the futures never await real I/O, so
    /// a poll loop with a no-op waker is enough.
    fn block_on<F: std::future::Future>(fut: F) -> F::Output {
        use std::task::{Context, Poll, Wake, Waker};
        struct NoopWake;
        impl Wake for NoopWake {
            fn wake(self: StdArc<Self>) {}
        }
        let waker = Waker::from(StdArc::new(NoopWake));
        let mut cx = Context::from_waker(&waker);
        let mut fut = Box::pin(fut);
        loop {
            match fut.as_mut().poll(&mut cx) {
                Poll::Ready(output) => return output,
                Poll::Pending => std::thread::yield_now(),
            }
        }
    }

    /// `account.reconcile.model` and `account.reconcile.model.line` classes
    /// with the fields the tested methods read, in a null-cursor environment.
    fn model_recs() -> Records {
        let mut registry = Registry::init("account_reconcile_model", Vec::new());

        let mut line = ModelClass::new("account.reconcile.model.line", ModelMeta::new("account.reconcile.model.line"));
        line.fields.insert("id".into(), defined("account.reconcile.model.line", FieldDef::id()));
        line.fields.insert(
            "amount_type".into(),
            defined(
                "account.reconcile.model.line",
                FieldDef::selection(
                    "amount_type",
                    TestSelectionSpec::Static(vec![
                        ("fixed".into(), "Fixed".into()),
                        ("percentage".into(), "Percentage of balance".into()),
                        ("percentage_st_line".into(), "Percentage of transaction".into()),
                        ("regex".into(), "From label".into()),
                    ]),
                ),
            ),
        );
        line.fields.insert(
            "amount".into(),
            defined("account.reconcile.model.line", FieldDef::float("amount")),
        );
        line.fields.insert(
            "amount_string".into(),
            defined("account.reconcile.model.line", FieldDef::char("amount_string")),
        );
        line.fields.insert(
            "partner_id".into(),
            defined("account.reconcile.model.line", FieldDef::many2one("partner_id", "res.partner")),
        );
        line.fields.insert(
            "account_id".into(),
            defined("account.reconcile.model.line", FieldDef::many2one("account_id", "account.account")),
        );
        line.fields.insert(
            "model_id".into(),
            defined(
                "account.reconcile.model.line",
                FieldDef::many2one("model_id", "account.reconcile.model"),
            ),
        );
        for fname in ["create_uid", "write_uid"] {
            line.fields.insert(
                fname.into(),
                defined("account.reconcile.model.line", FieldDef::many2one(fname, "res.users")),
            );
        }
        for fname in ["create_date", "write_date"] {
            line.fields
                .insert(fname.into(), defined("account.reconcile.model.line", FieldDef::datetime(fname)));
        }
        let mut chains: HashMap<String, Vec<Method>> = HashMap::new();
        for method in AccountReconcileModelLine.methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for method in odoo_orm::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for (name, methods) in chains {
            line.methods.insert(name, StdArc::new(MethodChain::from_methods(methods)));
        }
        registry.set_model("account.reconcile.model.line", StdArc::new(line));

        let mut class = ModelClass::new("account.reconcile.model", ModelMeta::new("account.reconcile.model"));
        class.fields.insert("id".into(), defined("account.reconcile.model", FieldDef::id()));
        class.fields.insert(
            "trigger".into(),
            defined(
                "account.reconcile.model",
                FieldDef::selection(
                    "trigger",
                    TestSelectionSpec::Static(vec![
                        ("manual".into(), "Manual".into()),
                        ("auto_reconcile".into(), "Automated".into()),
                    ]),
                ),
            ),
        );
        class.fields.insert(
            "rule_type".into(),
            defined(
                "account.reconcile.model",
                FieldDef::selection(
                    "rule_type",
                    TestSelectionSpec::Static(vec![
                        ("matching_rule".into(), "Matching rule".into()),
                        ("reco_model".into(), "Reconciliation model".into()),
                    ]),
                ),
            ),
        );
        class.fields.insert(
            "match_label".into(),
            defined(
                "account.reconcile.model",
                FieldDef::selection(
                    "match_label",
                    TestSelectionSpec::Static(vec![
                        ("contains".into(), "Contains".into()),
                        ("not_contains".into(), "Not Contains".into()),
                        ("match_regex".into(), "Match Regex".into()),
                    ]),
                ),
            ),
        );
        class.fields.insert(
            "match_label_param".into(),
            defined("account.reconcile.model", FieldDef::char("match_label_param")),
        );
        class.fields.insert(
            "match_amount".into(),
            defined(
                "account.reconcile.model",
                FieldDef::selection(
                    "match_amount",
                    TestSelectionSpec::Static(vec![
                        ("lower".into(), "Is lower than or equal to".into()),
                        ("greater".into(), "Is greater than or equal to".into()),
                        ("between".into(), "Is between".into()),
                    ]),
                ),
            ),
        );
        class.fields.insert(
            "payment_tolerance".into(),
            defined("account.reconcile.model", FieldDef::float("payment_tolerance")),
        );
        class.fields.insert(
            "payment_tolerance_type".into(),
            defined(
                "account.reconcile.model",
                FieldDef::selection(
                    "payment_tolerance_type",
                    TestSelectionSpec::Static(vec![
                        ("amount".into(), "In amount".into()),
                        ("percentage".into(), "In percentage".into()),
                    ]),
                ),
            ),
        );
        class.fields.insert(
            "can_be_proposed".into(),
            defined("account.reconcile.model", FieldDef::boolean("can_be_proposed")),
        );
        class.fields.insert(
            "mapped_partner_id".into(),
            defined("account.reconcile.model", FieldDef::many2one("mapped_partner_id", "res.partner")),
        );
        class.fields.insert(
            "match_partner_ids".into(),
            defined(
                "account.reconcile.model",
                FieldDef::many2many(
                    "match_partner_ids",
                    "res.partner",
                    "account_reconcile_model_res_partner_rel",
                    "account_reconcile_model_id",
                    "res_partner_id",
                ),
            ),
        );
        class.fields.insert(
            "line_ids".into(),
            defined(
                "account.reconcile.model",
                FieldDef::one2many("line_ids", "account.reconcile.model.line", "model_id"),
            ),
        );
        for fname in ["create_uid", "write_uid"] {
            class.fields.insert(
                fname.into(),
                defined("account.reconcile.model", FieldDef::many2one(fname, "res.users")),
            );
        }
        for fname in ["create_date", "write_date"] {
            class.fields.insert(fname.into(), defined("account.reconcile.model", FieldDef::datetime(fname)));
        }
        let mut chains: HashMap<String, Vec<Method>> = HashMap::new();
        for method in AccountReconcileModel.methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for method in odoo_orm::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for (name, methods) in chains {
            class.methods.insert(name, StdArc::new(MethodChain::from_methods(methods)));
        }
        registry.set_model("account.reconcile.model", StdArc::new(class));

        let mut users = ModelClass::new("res.users", ModelMeta::new("res.users"));
        users.fields.insert("id".into(), defined("res.users", FieldDef::id()));
        registry.set_model("res.users", StdArc::new(users));
        let mut partners = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        partners.fields.insert("id".into(), defined("res.partner", FieldDef::id()));
        registry.set_model("res.partner", StdArc::new(partners));
        let mut accounts = ModelClass::new("account.account", ModelMeta::new("account.account"));
        accounts.fields.insert("id".into(), defined("account.account", FieldDef::id()));
        registry.set_model("account.account", StdArc::new(accounts));
        register_empty_ir_default(&mut registry);
        let env = Environment::null_cursor(StdArc::new(registry));
        env.model("account.reconcile.model")
    }

    #[test]
    fn test_onchange_amount_type() {
        // account_reconcile_model.py:62-67 (a method of the line model)
        for (amount_type, expected) in
            [("percentage", "100"), ("percentage_st_line", "100"), ("regex", "([\\d,]+)"), ("fixed", "")]
        {
            let recs = model_recs();
            let line = recs.env().model("account.reconcile.model.line").browse(Id::Db(1));
            block_on(async {
                line.update_cache(vals! {"amount_type": amount_type}, false).await.unwrap();
                line.call("_onchange_amount_type", &[], &Object::new()).await.unwrap();
                assert_eq!(
                    line.get("amount_string").await.unwrap(),
                    v!(expected),
                    "amount_type {amount_type}"
                );
            });
        }
    }

    #[test]
    fn test_compute_float_amount() {
        // account_reconcile_model.py:70-75: `float(amount_string)`, 0 on a
        // ValueError (a falsy string is False, float(False) == 0.0)
        block_on(async {
            let recs = model_recs();
            let lines = recs.env().model("account.reconcile.model.line");
            let good = lines.browse(Id::Db(1));
            good.update_cache(vals! {"amount_string": "100"}, false).await.unwrap();
            good.call("_compute_float_amount", &[], &Object::new()).await.unwrap();
            assert_eq!(good.get("amount").await.unwrap(), Value::from(100.0));

            let negative = lines.browse(Id::Db(2));
            negative.update_cache(vals! {"amount_string": "-12.5"}, false).await.unwrap();
            negative.call("_compute_float_amount", &[], &Object::new()).await.unwrap();
            assert_eq!(negative.get("amount").await.unwrap(), Value::from(-12.5));

            let bad = lines.browse(Id::Db(3));
            bad.update_cache(vals! {"amount_string": "abc"}, false).await.unwrap();
            bad.call("_compute_float_amount", &[], &Object::new()).await.unwrap();
            assert_eq!(bad.get("amount").await.unwrap(), Value::from(0.0));
        });
    }

    #[test]
    fn test_validate_amount() {
        // account_reconcile_model.py:78-90 (a method of the line model)
        block_on(async {
            let recs = model_recs();
            let lines = recs.env().model("account.reconcile.model.line");
            // a valid percentage and a valid regex
            let ok = lines.browse(Id::Db(1));
            ok.update_cache(
                vals! {"amount_type": "percentage", "amount": 100.0, "amount_string": "100"},
                false,
            )
            .await
            .unwrap();
            ok.call("_validate_amount", &[], &Object::new()).await.unwrap();

            // a zero fixed amount is not a number
            let zero_fixed = lines.browse(Id::Db(2));
            zero_fixed
                .update_cache(vals! {"amount_type": "fixed", "amount": 0.0, "amount_string": "abc"}, false)
                .await
                .unwrap();
            let error = zero_fixed.call("_validate_amount", &[], &Object::new()).await.unwrap_err();
            assert!(error.to_string().contains("The amount is not a number"), "{error}");

            // a zero percentage is refused
            let zero_percent = lines.browse(Id::Db(3));
            zero_percent
                .update_cache(
                    vals! {"amount_type": "percentage_st_line", "amount": 0.0, "amount_string": "0"},
                    false,
                )
                .await
                .unwrap();
            let error = zero_percent.call("_validate_amount", &[], &Object::new()).await.unwrap_err();
            assert!(error.to_string().contains("Transaction percentage can't be 0"), "{error}");

            // an invalid regex is refused
            let bad_regex = lines.browse(Id::Db(4));
            bad_regex
                .update_cache(vals! {"amount_type": "regex", "amount": 1.0, "amount_string": "([unclosed"}, false)
                .await
                .unwrap();
            let error = bad_regex.call("_validate_amount", &[], &Object::new()).await.unwrap_err();
            assert!(error.to_string().contains("The regex is not valid"), "{error}");
        });
    }

    #[test]
    fn test_check_matching_rules_and_label_param() {
        // account_reconcile_model.py:176-192
        block_on(async {
            let recs = model_recs();
            let ok = recs.browse(Id::Db(1));
            ok.update_cache(
                vals! {
                    "payment_tolerance": 5.0,
                    "payment_tolerance_type": "percentage",
                    "rule_type": "reco_model",
                    "trigger": "manual",
                },
                false,
            )
            .await
            .unwrap();
            ok.call("_check_matching_rules", &[], &Object::new()).await.unwrap();

            let negative = recs.browse(Id::Db(2));
            negative
                .update_cache(vals! {"payment_tolerance": -1.0, "payment_tolerance_type": "amount"}, false)
                .await
                .unwrap();
            let error = negative.call("_check_matching_rules", &[], &Object::new()).await.unwrap_err();
            assert!(error.to_string().contains("The payment tolerance must be positive"), "{error}");

            let too_big = recs.browse(Id::Db(3));
            too_big
                .update_cache(vals! {"payment_tolerance": 150.0, "payment_tolerance_type": "percentage"}, false)
                .await
                .unwrap();
            let error = too_big.call("_check_matching_rules", &[], &Object::new()).await.unwrap_err();
            assert!(error.to_string().contains("The percentage tolerance must be between 0 and 100"), "{error}");

            let manual_rule = recs.browse(Id::Db(4));
            manual_rule
                .update_cache(
                    vals! {
                        "payment_tolerance": 0.0,
                        "payment_tolerance_type": "percentage",
                        "rule_type": "matching_rule",
                        "trigger": "manual",
                    },
                    false,
                )
                .await
                .unwrap();
            let error = manual_rule.call("_check_matching_rules", &[], &Object::new()).await.unwrap_err();
            assert!(error.to_string().contains("Matching rules must be automatic"), "{error}");

            // an invalid regex parameter is refused
            let bad_param = recs.browse(Id::Db(5));
            bad_param
                .update_cache(vals! {"match_label": "match_regex", "match_label_param": "[invalid"}, false)
                .await
                .unwrap();
            let error = bad_param.call("_check_match_label_param", &[], &Object::new()).await.unwrap_err();
            assert!(error.to_string().contains("The regex is not valid"), "{error}");
        });
    }

    #[test]
    fn test_compute_trigger_and_actions() {
        // account_reconcile_model.py:206-214
        block_on(async {
            let recs = model_recs();
            let rule = recs.browse(Id::Db(1));
            rule.update_cache(vals! {"rule_type": "matching_rule"}, false).await.unwrap();
            let model = recs.browse(Id::Db(2));
            model.update_cache(vals! {"rule_type": "reco_model"}, false).await.unwrap();
            let all = recs.browse(vec![Id::Db(1), Id::Db(2)]);
            all.call("_compute_trigger", &[], &Object::new()).await.unwrap();
            assert_eq!(rule.get("trigger").await.unwrap(), v!("auto_reconcile"));
            assert_eq!(model.get("trigger").await.unwrap(), v!("manual"));

            model.call("action_set_auto_reconcile", &[], &Object::new()).await.unwrap();
            assert_eq!(model.get("trigger").await.unwrap(), v!("auto_reconcile"));
            rule.call("action_set_manual", &[], &Object::new()).await.unwrap();
            assert_eq!(rule.get("trigger").await.unwrap(), v!("manual"));
        });
    }

    #[test]
    fn test_compute_partner_mapping_and_can_be_proposed() {
        // account_reconcile_model.py:195-203
        block_on(async {
            let recs = model_recs();
            let model1 = recs.browse(Id::Db(1));
            let model2 = recs.browse(Id::Db(2));
            let line = recs.env().model("account.reconcile.model.line").browse(Id::Db(1));
            // one line with a partner and no account: the partner mapping
            model1
                .update_cache(
                    vals! {
                        "match_label": "contains",
                        "match_amount": Value::Bool(false),
                        "trigger": "manual",
                        "line_ids": v!([1]),
                    },
                    false,
                )
                .await
                .unwrap();
            line.update_cache(vals! {"partner_id": v!(7), "account_id": Value::Bool(false)}, false).await.unwrap();
            model1.call("_compute_partner_mapping", &[], &Object::new()).await.unwrap();
            assert_eq!(model1.get("mapped_partner_id").await.unwrap(), v!(7));

            // without a match label the mapping stays empty (the port's m2o
            // cache value of an empty recordset is `Null`, Python's is False)
            model2
                .update_cache(
                    vals! {
                        "match_label": Value::Bool(false),
                        "match_amount": Value::Bool(false),
                        "trigger": "manual",
                        "mapped_partner_id": Value::Bool(false),
                        "match_partner_ids": v!([]),
                    },
                    false,
                )
                .await
                .unwrap();
            model2.call("_compute_partner_mapping", &[], &Object::new()).await.unwrap();
            assert!(model2.get("mapped_partner_id").await.unwrap().is_null());

            // can_be_proposed: a mapped partner blocks, an automated trigger allows
            model1.call("_compute_can_be_proposed", &[], &Object::new()).await.unwrap();
            assert_eq!(model1.get("can_be_proposed").await.unwrap(), Value::Bool(false));
            model2.call("_compute_can_be_proposed", &[], &Object::new()).await.unwrap();
            assert_eq!(model2.get("can_be_proposed").await.unwrap(), Value::Bool(false)); // manual, no condition
            model2.update_cache(vals! {"match_amount": "between"}, false).await.unwrap();
            model2.call("_compute_can_be_proposed", &[], &Object::new()).await.unwrap();
            assert_eq!(model2.get("can_be_proposed").await.unwrap(), Value::Bool(true));
        });
    }

    #[test]
    fn test_meta_describes_the_python_classes() {
        let line = AccountReconcileModelLine;
        assert_eq!(line.module(), "account");
        let meta = line.meta();
        assert_eq!(meta.name.as_deref(), Some("account.reconcile.model.line"));
        assert_eq!(meta.description.as_deref(), Some("Rules for the reconciliation model"));
        assert_eq!(meta.order.as_deref(), Some("sequence, id"));
        assert_eq!(meta.inherit, vec!["analytic.mixin".to_string()]);
        assert!(meta.check_company_auto.unwrap_or(false));
        let fields = line.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "model_id", "company_id", "sequence", "account_id", "partner_id", "label", "amount_type",
                "amount", "amount_string", "tax_ids",
            ]
        );
        let tax_ids = fields.iter().find(|f| f.name == "tax_ids").unwrap();
        assert_eq!(tax_ids.comodel().map(str::to_string), Some("account.tax".to_string()));

        let model = AccountReconcileModel;
        let meta = model.meta();
        assert_eq!(meta.name.as_deref(), Some("account.reconcile.model"));
        assert_eq!(
            meta.description.as_deref(),
            Some("Preset to create journal entries during a invoices and payments matching")
        );
        assert_eq!(meta.order.as_deref(), Some("sequence, id"));
        assert_eq!(meta.inherit, vec!["mail.thread".to_string()]);
        assert!(meta.check_company_auto.unwrap_or(false));
        let fields = model.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "active", "name", "sequence", "company_id", "trigger", "next_activity_type_id",
                "can_be_proposed", "mapped_partner_id", "match_journal_ids", "match_amount",
                "match_amount_min", "match_amount_max", "match_label", "match_label_param",
                "match_partner_ids", "payment_tolerance", "payment_tolerance_type", "matching_order",
                "rule_type", "line_ids",
            ]
        );
    }
}
