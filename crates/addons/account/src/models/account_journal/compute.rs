//! Port of the compute and onchange methods of `AccountJournal`
//! (`odoo/addons/account/models/account_journal.py` lines 300-597, 711-733
//! and 1122-1130).

use std::collections::HashMap;
use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;

use odoo::prelude::*;
use odoo_orm::fields_temporal::date_context_today;
use odoo_orm::method;
use odoo_orm::method::{Params, Ret};
use odoo_orm::prelude::*;
use odoo_tools::mail::email_normalize_all;

use super::{into_recs, into_value, rec_ids_value_of};

method! {
    /// `_compute_has_invalid_statements(self)` (account_journal.py:300).
    pub async fn _compute_has_invalid_statements(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let journal_ids = Value::from_vec(recs.ids().iter().map(Id::to_value).collect::<Vec<Value>>());
        let journals_with_invalid_statements = recs
            .model("account.bank.statement")
            .search(
                &v!([
                    v!(["journal_id", "in", journal_ids]),
                    v!("|"),
                    v!(["is_valid", "=", false]),
                    v!(["is_complete", "=", false]),
                ]),
                0,
                None,
                None,
            )
            .await?
            .recs("journal_id")
            .await?;
        journals_with_invalid_statements
            .set("has_invalid_statements", Value::Bool(true))
            .await?;
        // (self - journals_with_invalid_statements)
        let others = recs.difference(&journals_with_invalid_statements)?;
        others
            .set("has_invalid_statements", Value::Bool(false))
            .await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_display_alias_fields(self)` (account_journal.py:310).
    pub async fn _compute_display_alias_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let count = recs.model("mail.alias.domain").search_count(&v!([]), Some(1)).await?;
        recs.set("display_alias_fields", Value::Bool(count > 0)).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_code(self)` (account_journal.py:314), `@api.depends('type',
    /// 'company_id')`.
    pub async fn _compute_code(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python keys the cache by the company recordset; the port keys it by
        // the canonical JSON of the company ids.
        let mut cache: HashMap<String, Vec<Value>> = HashMap::new();
        for record in recs.iter() {
            let code = record.get("code").await?;
            let journal_type = record.get("type").await?;
            if !code.is_truthy() && journal_type.is_truthy() {
                let company = record.recs("company_id").await?;
                let key = rec_ids_value_of(&company)?.to_json().to_string();
                let cached = cache.get(&key).cloned().unwrap_or_default();
                let new_code = into_value(
                    recs
                        .call(
                            "_get_next_journal_default_code",
                            &[journal_type, rec_ids_value_of(&company)?, Value::from_vec(cached)],
                            &Object::new(),
                        )
                        .await?,
                );
                record.set("code", new_code.clone()).await?;
                cache.entry(key).or_default().push(new_code);
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_default_account_type(self)` (account_journal.py:452),
    /// `@api.depends('type')`.
    pub async fn _compute_default_account_type(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let default_account_id_types = vals!({
            "bank": "asset_cash",
            "cash": "asset_cash",
            "sale": "income%",
            "purchase": "expense%",
            "credit": "liability_credit_card",
        });
        for journal in recs.iter() {
            let journal_type = journal.get("type").await?;
            let account_type = default_account_id_types
                .get(&journal_type.to_string())
                .cloned()
                .unwrap_or_else(|| v!("%"));
            journal.set("default_account_type", account_type).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_inbound_payment_method_line_ids(self)` (account_journal.py:465),
    /// `@api.depends('type', 'currency_id')`.
    pub async fn _compute_inbound_payment_method_line_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for journal in recs.iter() {
            let commands = payment_method_line_commands(&journal, "inbound").await?;
            journal
                .set("inbound_payment_method_line_ids", Value::from_vec(commands))
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_outbound_payment_method_line_ids(self)` (account_journal.py:483),
    /// `@api.depends('type', 'currency_id')`.
    pub async fn _compute_outbound_payment_method_line_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for journal in recs.iter() {
            let commands = payment_method_line_commands(&journal, "outbound").await?;
            journal
                .set("outbound_payment_method_line_ids", Value::from_vec(commands))
                .await?;
        }
        Ok(Ret::None)
    }
}

/// The body of `_compute_{inbound,outbound}_payment_method_line_ids`
/// (account_journal.py:465-498).
async fn payment_method_line_commands(journal: &Records, payment_type: &str) -> OdooResult<Vec<Value>> {
    let default_method_method = format!("_default_{payment_type}_payment_methods");
    let line_field = format!("{payment_type}_payment_method_line_ids");
    // [Command.clear()]
    let mut commands = vec![v!([5, 0, 0])];
    let journal_type = journal.get("type").await?;
    if journal_type == v!("bank") || journal_type == v!("cash") || journal_type == v!("credit") {
        let existing_method_lines = journal.recs(&line_field).await?;
        let default_methods = into_recs(
            journal.call(&default_method_method, &[], &Object::new()).await?,
            journal,
        )?;
        let existing_methods = existing_method_lines.recs("payment_method_id").await?;
        for pay_method_line in existing_method_lines.iter() {
            let payment_method_id = pay_method_line.recs("payment_method_id").await?;
            let payment_account_id = pay_method_line.recs("payment_account_id").await?;
            commands.push(v!([0, 0, vals! {
                "name": pay_method_line.get("name").await?,
                "payment_method_id": id_or_false(&payment_method_id),
                "payment_account_id": id_or_false(&payment_account_id),
            }]));
        }
        for pay_method in default_methods.iter() {
            if existing_methods.contains(&pay_method)? {
                continue;
            }
            commands.push(v!([0, 0, vals! {
                "name": pay_method.get("name").await?,
                "payment_method_id": id_or_false(&pay_method),
            }]));
        }
    }
    Ok(commands)
}

/// The id of a singleton as the value of a create command (`False` when the
/// many2one is empty).
fn id_or_false(recs: &Records) -> Value {
    recs.ids()
        .first()
        .map(Id::to_value)
        .unwrap_or(Value::Bool(false))
}

method! {
    /// `_compute_selected_payment_method_codes(self)` (account_journal.py:501),
    /// `@api.depends('outbound_payment_method_line_ids',
    /// 'inbound_payment_method_line_ids')`: set the selected payment method as
    /// a list of comma separated codes like: ,manual,check_printing,...
    /// These will be then used to display or not payment method specific fields
    /// in the view.
    pub async fn _compute_selected_payment_method_codes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for journal in recs.iter() {
            let inbound = journal.recs("inbound_payment_method_line_ids").await?;
            let outbound = journal.recs("outbound_payment_method_line_ids").await?;
            let lines = inbound.concat_one(&outbound)?;
            let mut codes = Vec::new();
            for line in lines.iter() {
                let code = line.get("code").await?;
                if code.is_truthy() {
                    codes.push(code.to_string());
                }
            }
            journal
                .set("selected_payment_method_codes", Value::from(format!(",{},", codes.join(","))))
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_suspense_account_id(self)` (account_journal.py:511),
    /// `@api.depends('company_id', 'type')`.
    pub async fn _compute_suspense_account_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for journal in recs.iter() {
            let journal_type = journal.get("type").await?;
            if journal_type != v!("bank") && journal_type != v!("cash") && journal_type != v!("credit") {
                journal.set("suspense_account_id", Value::Bool(false)).await?;
            } else {
                let suspense_account_id = journal.get("suspense_account_id").await?;
                if suspense_account_id.is_truthy() {
                    // `journal.suspense_account_id = journal.suspense_account_id`
                    journal.set("suspense_account_id", suspense_account_id).await?;
                } else {
                    let company = journal.recs("company_id").await?;
                    let company_suspense = if company.is_empty() {
                        Value::Bool(false)
                    } else {
                        company.get("account_journal_suspense_account_id").await?
                    };
                    journal.set("suspense_account_id", company_suspense).await?;
                }
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_accounting_date(self)` (account_journal.py:524),
    /// `@api.depends('company_id')` and `@api.depends_context('move_date',
    /// 'has_tax')`.
    pub async fn _compute_accounting_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // `self.env.context.get('move_date') or fields.Date.context_today(self)`
        let move_date = match recs.env().context().get("move_date").filter(|v| v.is_truthy()) {
            Some(move_date) => move_date.clone(),
            None => Value::from(date_context_today(recs, None).await?),
        };
        // `self.env.context.get('has_tax') or False`
        let has_tax = recs
            .env()
            .context()
            .get("has_tax")
            .filter(|v| v.is_truthy())
            .cloned()
            .unwrap_or(Value::Bool(false));
        for journal in recs.iter() {
            let journal_id = journal.id()?.to_value();
            let temp_move = recs
                .model("account.move")
                .new_record(
                    vals! {"journal_id": journal_id, "move_type": "entry"},
                    None,
                    None,
                )
                .await?;
            let accounting_date = into_value(
                temp_move
                    .call("_get_accounting_date", &[move_date.clone(), has_tax.clone()], &Object::new())
                    .await?,
            );
            journal.set("accounting_date", accounting_date).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_show_fetch_in_einvoices_button(self)` (account_journal.py:532),
    /// `@api.depends('type')`. TO OVERRIDE
    pub async fn _compute_show_fetch_in_einvoices_button(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.set("show_fetch_in_einvoices_button", Value::Bool(false)).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_show_refresh_out_einvoices_status_button(self)`
    /// (account_journal.py:537), `@api.depends('type')`. TO OVERRIDE
    pub async fn _compute_show_refresh_out_einvoices_status_button(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs
            .set("show_refresh_out_einvoices_status_button", Value::Bool(false))
            .await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_onchange_type(self)` (account_journal.py:542), `@api.onchange('type')`.
    pub async fn _onchange_type(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // self.filtered(lambda journal: journal.type not in {'sale', 'purchase'}).alias_name = False
        let not_sale_purchase = recs
            .filtered(|journal| {
                Box::pin(async move {
                    let journal_type = journal.get("type").await?;
                    Ok(journal_type != v!("sale") && journal_type != v!("purchase"))
                })
            })
            .await?;
        not_sale_purchase.set("alias_name", Value::Bool(false)).await?;
        let without_alias = recs
            .filtered(|journal| {
                Box::pin(async move {
                    let alias_name = journal.get("alias_name").await?;
                    let journal_type = journal.get("type").await?;
                    Ok(!alias_name.is_truthy() && (journal_type == v!("sale") || journal_type == v!("purchase")))
                })
            })
            .await?;
        for journal in without_alias.iter() {
            let name = journal.get("name").await?;
            let code = journal.get("code").await?;
            let journal_type = journal.get("type").await?;
            let company = journal.recs("company_id").await?;
            let alias_name = into_value(
                recs
                    .call(
                        "_alias_prepare_alias_name",
                        &[
                            Value::Bool(false),
                            name,
                            code,
                            journal_type,
                            rec_ids_value_of(&company)?,
                        ],
                        &Object::new(),
                    )
                    .await?,
            );
            journal.set("alias_name", alias_name).await?;
        }

        let journal_ids = Value::from_vec(recs.ids().iter().map(Id::to_value).collect::<Vec<Value>>());
        let hash_statements = recs
            .model("account.bank.statement")
            .search(
                &v!([
                    v!(["journal_id", "in", journal_ids]),
                    v!(["is_journal_hash", "=", true]),
                    v!(["is_statement_posted", "=", true]),
                ]),
                0,
                Some(1),
                None,
            )
            .await?;
        let has_hash_statement_per_journal = hash_statements.grouped_field("journal_id").await?;

        for journal in recs.iter() {
            // `has_hash_statement_per_journal.get(journal._origin)` — the map is
            // keyed by the canonical JSON of the grouped field value
            let origin_key = journal
                .origin_ids()
                .first()
                .map(|id| id.to_value().to_json().to_string());
            if origin_key.is_some_and(|key| has_hash_statement_per_journal.contains_key(&key)) {
                let code = journal.get("code").await?;
                return Err(OdooError::user(format!(
                    "The journal ({}) has some hashed statements so the type cannot be changed",
                    code.to_string(),
                )));
            }

            journal.set("code", Value::Bool(false)).await?;
            journal.set("default_account_id", Value::Bool(false)).await?;
            journal.set("profit_account_id", Value::Bool(false)).await?;
            journal.set("loss_account_id", Value::Bool(false)).await?;
            let company = journal.recs("company_id").await?;
            let journal_type = journal.get("type").await?;
            let income_active = company_account_is_active(&company, "income_account_id").await?;
            let expense_active = company_account_is_active(&company, "expense_account_id").await?;
            let income_difference_active =
                company_account_is_active(&company, "default_cash_difference_income_account_id").await?;
            let expense_difference_active =
                company_account_is_active(&company, "default_cash_difference_expense_account_id").await?;
            // Python walks the `if/elif` chain on the journal type
            if journal_type == v!("sale") && income_active {
                let account = company.recs("income_account_id").await?;
                journal.set("default_account_id", id_or_false(&account)).await?;
            } else if journal_type == v!("purchase") && expense_active {
                let account = company.recs("expense_account_id").await?;
                journal.set("default_account_id", id_or_false(&account)).await?;
            } else {
                let restrict_mode_hash_table = journal.get("restrict_mode_hash_table").await?;
                if journal_type == v!("bank") && restrict_mode_hash_table.is_truthy() {
                    journal.set("restrict_mode_hash_table", Value::Bool(false)).await?;
                } else if journal_type == v!("cash") || journal_type == v!("bank") {
                    if income_difference_active {
                        let account = company.recs("default_cash_difference_income_account_id").await?;
                        journal.set("profit_account_id", id_or_false(&account)).await?;
                    }
                    if expense_difference_active {
                        let account = company.recs("default_cash_difference_expense_account_id").await?;
                        journal.set("loss_account_id", id_or_false(&account)).await?;
                    }
                }
            }
        }

        // codes are reset and recomputed whenever the
        // journal type changes through the form view
        recs.call("_compute_code", &[], &Object::new()).await?;
        Ok(Ret::None)
    }
}

/// `company.<fname>.active` — `False` when the many2one is empty.
async fn company_account_is_active(company: &Records, fname: &str) -> OdooResult<bool> {
    let account = company.recs(fname).await?;
    Ok(!account.is_empty() && account.get("active").await?.is_truthy())
}

static CODE_SUFFIX_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[0-9]+$").unwrap());

method! {
    /// `_compute_name_placeholder(self)` (account_journal.py:582),
    /// `@api.depends('type')`.
    pub async fn _compute_name_placeholder(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let type_to_default_name = vals!({
            "sale": "Customer Invoices",
            "purchase": "Vendor Bills",
            "cash": "Cash",
            "bank": "Bank",
            "credit": "Credit Card",
            "general": "Miscellaneous Operations",
        });
        for journal in recs.iter() {
            let journal_type = journal.get("type").await?;
            if !journal_type.is_truthy() {
                journal.set("name_placeholder", v!("Select a type")).await?;
            } else {
                let code = journal.get("code").await?;
                let code = code.as_str().unwrap_or_default();
                let code_suffix = CODE_SUFFIX_RE
                    .find(code)
                    .map(|m| m.as_str().to_string())
                    .unwrap_or_else(|| "1".to_string());
                let default_name = type_to_default_name
                    .get(&journal_type.to_string())
                    .cloned()
                    .unwrap_or_else(|| v!(""));
                journal
                    .set(
                        "name_placeholder",
                        Value::from(format!("{} ({})", default_name.to_string(), code_suffix)),
                    )
                    .await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_onchange_incoming_einvoice_notification_email(self)`
    /// (account_journal.py:712), `@api.onchange`.
    pub async fn _onchange_incoming_einvoice_notification_email(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for journal in recs.iter() {
            let email = journal.get("incoming_einvoice_notification_email").await?;
            let incoming = if email.is_truthy() { email.to_string() } else { String::new() };
            let normalized = email_normalize_all(&incoming);
            journal
                .set(
                    "incoming_einvoice_notification_email",
                    Value::from(normalized.join(", ")),
                )
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_refund_sequence(self)` (account_journal.py:717),
    /// `@api.depends('type')`.
    pub async fn _compute_refund_sequence(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for journal in recs.iter() {
            let journal_type = journal.get("type").await?;
            journal
                .set("refund_sequence", Value::Bool(journal_type == v!("sale") || journal_type == v!("purchase")))
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_payment_sequence(self)` (account_journal.py:722),
    /// `@api.depends('type')`.
    pub async fn _compute_payment_sequence(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for journal in recs.iter() {
            let journal_type = journal.get("type").await?;
            journal
                .set(
                    "payment_sequence",
                    Value::Bool(
                        journal_type == v!("bank") || journal_type == v!("cash") || journal_type == v!("credit"),
                    ),
                )
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_available_invoice_template_pdf_report_ids(self)`
    /// (account_journal.py:726).
    pub async fn _compute_available_invoice_template_pdf_report_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let report_ids = into_value(
            recs
                .model("account.move")
                .call("_get_available_invoice_template_pdf_report_ids", &[], &Object::new())
                .await?,
        );
        for journal in recs.iter() {
            journal
                .set("available_invoice_template_pdf_report_ids", report_ids.clone())
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_display_invoice_template_pdf_report_id(self)`
    /// (account_journal.py:730).
    pub async fn _compute_display_invoice_template_pdf_report_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for journal in recs.iter() {
            let reports = journal.recs("available_invoice_template_pdf_report_ids").await?;
            journal
                .set(
                    "display_invoice_template_pdf_report_id",
                    Value::Bool(reports.len() > 1),
                )
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_display_name(self)` (account_journal.py:1123),
    /// `@api.depends('currency_id')`.
    pub async fn _compute_display_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let companies = recs.env().companies().await?;
        for journal in recs.iter() {
            let mut name = journal.get("name").await?.to_string();
            let currency_id = journal.get("currency_id").await?;
            let company = journal.recs("company_id").await?;
            let company_currency = if company.is_empty() {
                Value::Bool(false)
            } else {
                company.sudo(true).get("currency_id").await?
            };
            if currency_id.is_truthy() && currency_id != company_currency {
                let currency = journal.recs("currency_id").await?;
                let currency_name = if currency.is_empty() {
                    String::new()
                } else {
                    currency.get("name").await?.to_string()
                };
                name = format!("{name} ({currency_name})");
            }
            if companies.len() > 1 && recs.env().context().get("show_company_journal").is_some_and(Value::is_truthy) {
                let company_name = if company.is_empty() {
                    String::new()
                } else {
                    company.get("name").await?.to_string()
                };
                name = format!("{company_name} - {name}");
            }
            journal.set("display_name", Value::from(name)).await?;
        }
        Ok(Ret::None)
    }
}

/// The set of emails a notification method keeps (the callers of
/// `email_normalize_all` in Python build sets).
pub(crate) fn normalized_email_set(emails: &str) -> HashSet<String> {
    email_normalize_all(emails).into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::addon::ModelDef;
    use odoo_orm::fields::FieldDef;
    use std::sync::Arc as StdArc;

    use odoo_orm::environments::Environment;
    use odoo_orm::fields::SelectionSpec;
    use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
    use odoo_orm::registry::Registry;

    use super::super::model::AccountJournal;

    /// An `account.journal` class with this unit's methods and the two fields
    /// `_compute_default_account_type` reads and writes, in a detached
    /// environment (no database involved).
    fn journal_recs() -> Records {
        let mut registry = Registry::init("account_journal_compute", Vec::new());
        let mut class = ModelClass::new("account.journal", ModelMeta::new("account.journal"));
        class.fields.insert("id".into(), defined("account.journal", FieldDef::id()));
        class.fields.insert(
            "type".into(),
            defined(
                "account.journal",
                FieldDef::selection(
                    "type",
                    SelectionSpec::Static(vec![
                        ("sale".into(), "Sales".into()),
                        ("purchase".into(), "Purchase".into()),
                        ("bank".into(), "Bank".into()),
                        ("cash".into(), "Cash".into()),
                        ("credit".into(), "Credit Card".into()),
                        ("general".into(), "Miscellaneous".into()),
                    ]),
                ),
            ),
        );
        class.fields.insert(
            "default_account_type".into(),
            defined("account.journal", FieldDef::char("default_account_type")),
        );
        class.fields.insert(
            "refund_sequence".into(),
            defined("account.journal", FieldDef::boolean("refund_sequence")),
        );
        class.fields.insert(
            "payment_sequence".into(),
            defined("account.journal", FieldDef::boolean("payment_sequence")),
        );
        // the log-access columns the access checks fill the cache of
        for fname in ["create_uid", "write_uid"] {
            class.fields.insert(fname.into(), defined("account.journal", FieldDef::many2one(fname, "res.users")));
        }
        for fname in ["create_date", "write_date"] {
            class.fields.insert(fname.into(), defined("account.journal", FieldDef::datetime(fname)));
        }
        // the unit's methods (most-derived) plus the base method chains, like
        // the registry composition does (the `set` of the compute goes through
        // `check_access`)
        let mut chains: HashMap<String, Vec<Method>> = HashMap::new();
        for method in AccountJournal.methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for method in odoo_orm::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for (name, methods) in chains {
            class
                .methods
                .insert(name, StdArc::new(MethodChain::from_methods(methods)));
        }
        registry.set_model("account.journal", StdArc::new(class));
        let mut users = ModelClass::new("res.users", ModelMeta::new("res.users"));
        users.fields.insert("id".into(), defined("res.users", FieldDef::id()));
        registry.set_model("res.users", StdArc::new(users));
        register_empty_ir_default(&mut registry);
        let env = Environment::null_cursor(StdArc::new(registry));
        env.model("account.journal")
    }

    #[test]
    fn test_compute_default_account_type() {
        // account_journal.py:452-462: the account type per journal type, `%`
        // for the unknown ones
        block_on(async {
            let recs = journal_recs();
            let bank = recs.browse(Id::Db(1));
            bank.update_cache(vals! {"type": "bank"}, false).await.unwrap();
            let sale = recs.browse(Id::Db(2));
            sale.update_cache(vals! {"type": "sale"}, false).await.unwrap();
            let general = recs.browse(Id::Db(3));
            general
                .update_cache(vals! {"type": "general"}, false)
                .await
                .unwrap();
            let empty = recs.browse(Id::Db(4));
            empty
                .update_cache(vals! {"type": Value::Bool(false)}, false)
                .await
                .unwrap();

            let all = recs.browse(vec![Id::Db(1), Id::Db(2), Id::Db(3), Id::Db(4)]);
            all.call("_compute_default_account_type", &[], &Object::new()).await.unwrap();

            assert_eq!(bank.get("default_account_type").await.unwrap(), v!("asset_cash"));
            assert_eq!(sale.get("default_account_type").await.unwrap(), v!("income%"));
            assert_eq!(general.get("default_account_type").await.unwrap(), v!("%"));
            assert_eq!(empty.get("default_account_type").await.unwrap(), v!("%"));
        });
    }

    #[test]
    fn test_compute_refund_and_payment_sequence() {
        // account_journal.py:717-724
        block_on(async {
            let recs = journal_recs();
            let sale = recs.browse(Id::Db(1));
            sale.update_cache(vals! {"type": "sale"}, false).await.unwrap();
            let bank = recs.browse(Id::Db(2));
            bank.update_cache(vals! {"type": "bank"}, false).await.unwrap();

            let all = recs.browse(vec![Id::Db(1), Id::Db(2)]);
            all.call("_compute_refund_sequence", &[], &Object::new()).await.unwrap();
            all.call("_compute_payment_sequence", &[], &Object::new()).await.unwrap();

            assert_eq!(sale.get("refund_sequence").await.unwrap(), Value::Bool(true));
            assert_eq!(sale.get("payment_sequence").await.unwrap(), Value::Bool(false));
            assert_eq!(bank.get("refund_sequence").await.unwrap(), Value::Bool(false));
            assert_eq!(bank.get("payment_sequence").await.unwrap(), Value::Bool(true));
        });
    }

    /// A field of ``model`` with the attributes the registry composition
    /// computes ([`FieldDef::setup_attrs`]).
    fn defined(model: &str, field: FieldDef) -> FieldDef {
        let name = field.name.clone();
        let mut field = field;
        field.setup_attrs(model, &name);
        field
    }

    /// An `ir.default` model whose `_get_model_defaults` returns an empty dict
    /// (the base addon is not ported; the defaults then come from the
    /// context and the field defaults only).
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

    /// A minimal `block_on` for the async tests: the futures never await real
    /// I/O, so a poll loop with a no-op waker is enough.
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
}
