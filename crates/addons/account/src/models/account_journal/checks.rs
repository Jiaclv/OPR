//! Port of the `@api.constrains` methods of `AccountJournal`
//! (`odoo/addons/account/models/account_journal.py` lines 599-709).

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::method::{Params, Ret};

method! {
    /// `_check_bank_account(self)` (account_journal.py:600),
    /// `@api.constrains('type', 'bank_account_id')`.
    pub async fn _check_bank_account(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for journal in recs.iter() {
            let journal_type = journal.get("type").await?;
            let bank_account = journal.recs("bank_account_id").await?;
            if journal_type == v!("bank") && !bank_account.is_empty() {
                let company = journal.recs("company_id").await?;
                let bank_company = bank_account.recs("company_id").await?;
                if !bank_company.is_empty() && bank_company != company {
                    let company_name = if company.is_empty() {
                        String::new()
                    } else {
                        company.get("name").await?.to_string()
                    };
                    return Err(OdooError::validation(format!(
                        "The bank account of a bank journal must belong to the same company ({}).",
                        company_name,
                    )));
                }
                // A bank account can belong to a customer/supplier, in which case their partner_id is the customer/supplier.
                // Or they are part of a bank journal and their partner_id must be the company's partner_id.
                let holder = bank_account.recs("partner_id").await?;
                let company_partner = company.recs("partner_id").await?;
                if holder != company_partner {
                    let company_name = if company.is_empty() {
                        String::new()
                    } else {
                        company.get("name").await?.to_string()
                    };
                    return Err(OdooError::validation(format!(
                        "The holder of a journal's bank account must be the company ({}).",
                        company_name,
                    )));
                }
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_company_consistency(self)` (account_journal.py:611),
    /// `@api.constrains('company_id')`.
    pub async fn _check_company_consistency(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // `groupby(self, lambda journal: journal.company_id)` — the port's
        // `grouped_field` aggregates all the records of a key like
        // `odoo.tools.groupby`.
        let groups = recs.grouped_field("company_id").await?;
        for (_key_json, (company_value, journals)) in groups {
            let journal_ids: Vec<Value> = journals
                .ids()
                .iter()
                .map(|id| id.as_i64().map(Value::Int).unwrap_or(Value::Bool(false)))
                .collect();
            let journal_ids = Value::from_vec(journal_ids);
            let count = recs
                .model("account.move")
                .search_count(
                    &v!([
                        v!(["journal_id", "in", journal_ids]),
                        v!("!"),
                        v!(["company_id", "child_of", company_value]),
                    ]),
                    Some(1),
                )
                .await?;
            if count > 0 {
                return Err(OdooError::user(
                    "You can't change the company of your journal since there are some journal entries linked to it.",
                ));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_type_default_account_id_type(self)` (account_journal.py:620),
    /// `@api.constrains('type', 'default_account_id')`.
    pub async fn _check_type_default_account_id_type(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for journal in recs.iter() {
            let journal_type = journal.get("type").await?;
            let default_account = journal.recs("default_account_id").await?;
            let account_type = if default_account.is_empty() {
                Value::Bool(false)
            } else {
                default_account.get("account_type").await?
            };
            let is_sale_purchase = journal_type == v!("sale") || journal_type == v!("purchase");
            let is_receivable_payable =
                account_type == v!("asset_receivable") || account_type == v!("liability_payable");
            if is_sale_purchase && is_receivable_payable {
                return Err(OdooError::validation(
                    "The type of the journal's default credit/debit account shouldn't be 'receivable' or 'payable'.",
                ));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_auto_post_draft_entries(self)` (account_journal.py:691),
    /// `@api.constrains('active')`: constraint should be tested just after
    /// archiving a journal, but shouldn't be raised when unarchiving a journal
    /// containing draft entries.
    pub async fn _check_auto_post_draft_entries(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let inactive = recs
            .filtered(|journal| {
                Box::pin(async move {
                    let active = journal.get("active").await?;
                    Ok(!active.is_truthy())
                })
            })
            .await?;
        for journal in inactive.iter() {
            let journal_id = journal.id()?.to_value();
            let pending_moves = recs
                .model("account.move")
                .search(
                    &v!([
                        v!(["journal_id", "=", journal_id]),
                        v!(["state", "=", "draft"]),
                    ]),
                    0,
                    Some(1),
                    None,
                )
                .await?;
            if !pending_moves.is_empty() {
                return Err(OdooError::validation(
                    "You can not archive a journal containing draft journal entries.\n\n\
                     To proceed:\n\
                     1/ go to Accounting > Accounting > Journal Entries\n\
                     2/ filter on this journal and on 'Unposted' entries\n\
                     3/ select them all and post or delete them through the action menu",
                ));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_incoming_einvoice_notification_email(self)`
    /// (account_journal.py:707), `@api.constrains`: to remove in master.
    pub async fn _check_incoming_einvoice_notification_email(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        Ok(Ret::None)
    }
}
