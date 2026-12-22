//! Port of `odoo/addons/account/models/account_account.py`: the
//! `@api.constrains` methods of `AccountAccount` (lines 34-312) and the
//! `_ensure_code_is_unique` helper (lines 1119-1157) (unit
//! account-mdl-account_account).

use odoo::prelude::*;
use odoo_orm::method::Params;
use odoo_orm::prelude::*;

// ---------------------------------------------------------------------------
// `_check_reconcile` (account_account.py:34).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_check_reconcile(self)` (account_account.py:35): a receivable/payable
    /// account must be reconcilable.
    pub async fn _check_reconcile(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for account in recs.iter() {
            let account_type = account.get("account_type").await?;
            let reconcile = account.get("reconcile").await?;
            if (account_type == v!("asset_receivable") || account_type == v!("liability_payable"))
                && !reconcile.is_truthy()
            {
                let code = account.get("code").await?;
                return Err(OdooError::validation(format!(
                    "You cannot have a receivable/payable account that is not reconcilable. (account code: {code})"
                )));
            }
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// `_constrains_reconcile` (account_account.py:166).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_constrains_reconcile(self)` (account_account.py:167): an Off-Balance
    /// account can neither be reconcilable nor have taxes.
    pub async fn _constrains_reconcile(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for record in recs.iter() {
            if record.get("account_type").await? == v!("off_balance") {
                if record.get("reconcile").await?.is_truthy() {
                    return Err(OdooError::user("An Off-Balance account can not be reconcilable"));
                }
                if !record.recs("tax_ids").await?.is_empty() {
                    return Err(OdooError::user("An Off-Balance account can not have taxes"));
                }
            }
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// `_check_journal_consistency` (account_account.py:175).
// ---------------------------------------------------------------------------

/// The SQL of `_check_journal_consistency` (account_account.py:192): the
/// (account, journal) pairs whose journal currency disagrees with the
/// account currency, through the journal default account or the payment
/// method lines of each payment type.
static CHECK_JOURNAL_CONSISTENCY_SQL: &str = r#"
    SELECT
        account.id,
        journal.id
    FROM account_journal journal
    JOIN res_company company ON company.id = journal.company_id
    JOIN account_account account ON account.id = journal.default_account_id
    WHERE journal.currency_id IS NOT NULL
    AND journal.currency_id != company.currency_id
    AND account.currency_id != journal.currency_id
    AND account.id IN %(accounts)s

    UNION ALL

    SELECT
        account.id,
        journal.id
    FROM account_journal journal
    JOIN res_company company ON company.id = journal.company_id
    JOIN account_payment_method_line apml ON apml.journal_id = journal.id
    JOIN account_payment_method apm on apm.id = apml.payment_method_id
    JOIN account_account account ON account.id = apml.payment_account_id
    WHERE journal.currency_id IS NOT NULL
    AND journal.currency_id != company.currency_id
    AND account.currency_id != journal.currency_id
    AND apm.payment_type = 'inbound'
    AND account.id IN %(accounts)s

    UNION ALL

    SELECT
        account.id,
        journal.id
    FROM account_journal journal
    JOIN res_company company ON company.id = journal.company_id
    JOIN account_payment_method_line apml ON apml.journal_id = journal.id
    JOIN account_payment_method apm on apm.id = apml.payment_method_id
    JOIN account_account account ON account.id = apml.payment_account_id
    WHERE journal.currency_id IS NOT NULL
    AND journal.currency_id != company.currency_id
    AND account.currency_id != journal.currency_id
    AND apm.payment_type = 'outbound'
    AND account.id IN %(accounts)s
"#;

odoo_orm::method! {
    /// `_check_journal_consistency(self)` (account_account.py:176): ensure the
    /// currency set on the journal is the same as the currency set on the
    /// linked accounts.
    pub async fn _check_journal_consistency(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        if recs.is_empty() {
            return Ok(Ret::None);
        }

        // self.env['...'].flush_model([...])
        recs.model("account.account").flush_model(Some(&["currency_id"])).await?;
        recs.model("account.journal")
            .flush_model(Some(&["currency_id", "default_account_id", "suspense_account_id"]))
            .await?;
        recs.model("account.payment.method").flush_model(Some(&["payment_type"])).await?;
        recs.model("account.payment.method.line")
            .flush_model(Some(&["payment_method_id", "payment_account_id"]))
            .await?;

        let cr = recs.env().cr();
        cr.execute_named(CHECK_JOURNAL_CONSISTENCY_SQL, &vals! {"accounts": ids_tuple(recs)?})
            .await?;
        let res: Option<Vec<Value>> = cr.fetchone().await?;
        if let Some(res) = res {
            let account_id = res.first().and_then(Value::as_i64);
            let journal_id = res.get(1).and_then(Value::as_i64);
            let account = recs.model("account.account").browse(account_id.into_iter().collect::<Vec<_>>());
            let journal = recs.model("account.journal").browse(journal_id.into_iter().collect::<Vec<_>>());
            let journal_name = journal.get("display_name").await?;
            let account_name = account.get("display_name").await?;
            return Err(OdooError::validation(format!(
                "The foreign currency set on the journal '{journal_name}' and the account '{account_name}' must be the same.",
            )));
        }
        Ok(Ret::None)
    }
}

/// The database ids of the recordset, as a `Value::Tuple` (Python
/// `tuple(self.ids)`).
fn ids_tuple(recs: &Records) -> OdooResult<Value> {
    Ok(Value::Tuple(recs.int_ids()?.into_iter().map(Value::Int).collect()))
}

// ---------------------------------------------------------------------------
// `_check_company_consistency` (account_account.py:248).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_check_company_consistency(self)` (account_account.py:249): every
    /// account has at least one company; bank & cash accounts are not shared;
    /// a company can only be unlinked from an account without journal items.
    pub async fn _check_company_consistency(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.invalidate_recordset(Some(&["company_ids"]), true).await?;
        // if accounts_without_company := self.filtered(lambda a: not a.sudo().company_ids)
        let accounts_without_company = recs
            .filtered(|account| {
                Box::pin(async move {
                    Ok(account.sudo(true).recs("company_ids").await?.is_empty())
                })
            })
            .await?;
        if !accounts_without_company.is_empty() {
            let mut names = Vec::with_capacity(accounts_without_company.len());
            for account in accounts_without_company.iter() {
                let display_name = account.get("display_name").await?;
                names.push(format!("- {display_name}"));
            }
            return Err(OdooError::validation(format!(
                "The following accounts must be assigned to at least one company:\n{}",
                names.join("\n"),
            )));
        }

        // if self.filtered(lambda a: a.account_type == 'asset_cash' and len(a.sudo().company_ids) > 1)
        let shared_cash = recs
            .filtered(|account| {
                Box::pin(async move {
                    let account_type = account.get("account_type").await?;
                    let company_ids = account.sudo(true).recs("company_ids").await?;
                    Ok(account_type == v!("asset_cash") && company_ids.len() > 1)
                })
            })
            .await?;
        if !shared_cash.is_empty() {
            return Err(OdooError::validation("Bank & Cash accounts cannot be shared between companies."));
        }

        // for companies, accounts in self.grouped(lambda a: a.sudo().company_ids).items()
        for (_key, (company_ids_value, accounts)) in recs
            .grouped(|account| async move {
                Ok::<Value, OdooError>(Value::from_vec(
                    account.sudo(true).recs("company_ids").await?.ids().iter().map(Id::to_value).collect::<Vec<_>>(),
                ))
            })
            .await?
        {
            // Python: self.env['account.move.line'].sudo().search_count([...], limit=1)
            let domain = v!([
                v!(["account_id", "in", Value::from_vec(accounts.ids().iter().map(Id::to_value).collect::<Vec<_>>())]),
                v!("!"),
                v!(["company_id", "child_of", company_ids_value]),
            ]);
            let has_items = recs
                .model("account.move.line")
                .sudo(true)
                .search_count(&domain, Some(1))
                .await?;
            if has_items > 0 {
                return Err(OdooError::user(
                    "You can't unlink this company from this account since there are some journal items linked to it.",
                ));
            }
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// `_check_account_type_sales_purchase_journal` (account_account.py:269).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_check_account_type_sales_purchase_journal(self)` (account_account.py:270):
    /// an account used as the default account of a sale/purchase journal
    /// cannot become receivable/payable.
    pub async fn _check_account_type_sales_purchase_journal(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        if recs.is_empty() {
            return Ok(Ret::None);
        }

        recs.model("account.account").flush_model(Some(&["account_type"])).await?;
        recs.model("account.journal").flush_model(Some(&["type", "default_account_id"])).await?;
        let cr = recs.env().cr();
        cr.execute(
            r#"
            SELECT account.id
            FROM account_account account
            JOIN account_journal journal ON journal.default_account_id = account.id
            WHERE account.id IN %s
            AND account.account_type IN ('asset_receivable', 'liability_payable')
            AND journal.type IN ('sale', 'purchase')
            LIMIT 1;
        "#,
            &[ids_tuple(recs)?],
        )
        .await?;

        if cr.fetchone().await?.is_some() {
            return Err(OdooError::validation(
                "The account is already in use in a 'sale' or 'purchase' journal. This means that the account's type couldn't be 'receivable' or 'payable'.",
            ));
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// `_check_account_code` (account_account.py:289).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_check_account_code(self)` (account_account.py:290): the code uses
    /// only alphanumerical characters, dots and dashes.
    pub async fn _check_account_code(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for account in recs.iter() {
            let code = account.get("code").await?;
            if code.is_truthy()
                && !super::ACCOUNT_CODE_REGEX.is_match(code.as_str().unwrap_or_default())
            {
                return Err(OdooError::validation(format!(
                    "The account code can only contain alphanumeric characters, dots, and dashes. (account code: {code})",
                )));
            }
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// `_check_account_is_bank_journal_bank_account` (account_account.py:298).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_check_account_is_bank_journal_bank_account(self)` (account_account.py:299):
    /// the type of an account set as Bank Account on a journal cannot become
    /// receivable/payable.
    pub async fn _check_account_is_bank_journal_bank_account(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.model("account.account").flush_model(Some(&["account_type"])).await?;
        recs.model("account.journal").flush_model(Some(&["type", "default_account_id"])).await?;
        let cr = recs.env().cr();
        cr.execute(
            r#"
            SELECT journal.id
              FROM account_journal journal
              JOIN account_account account ON journal.default_account_id = account.id
             WHERE account.account_type IN ('asset_receivable', 'liability_payable')
               AND account.id IN %s
             LIMIT 1;
        "#,
            &[ids_tuple(recs)?],
        )
        .await?;

        if cr.fetchone().await?.is_some() {
            return Err(OdooError::validation(
                "You cannot change the type of an account set as Bank Account on a journal to Receivable or Payable.",
            ));
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// `_check_company_domain = models.check_companies_domain_parent_of`
// (account_account.py:32).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_check_company_domain(companies)` — the class attribute of
    /// account_account.py:32: `models.check_companies_domain_parent_of`,
    /// registered as the model's implementation (the pattern of the ported
    /// base units).
    pub async fn _check_company_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let companies: Value = p.get("companies", Value::Null)?;
        p.done()?;
        Ok(Ret::Value(
            odoo_orm::models_company::check_companies_domain_parent_of(recs, &companies).await?,
        ))
    }
}

// ---------------------------------------------------------------------------
// `_ensure_code_is_unique` (account_account.py:1119).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_ensure_code_is_unique(self)` (account_account.py:1120): check that no
    /// child or parent companies have another account with the same code as
    /// the account. The definition of availability is the same as the one
    /// used by `_search_new_account_code` and both methods need to be kept
    /// in sync.
    pub async fn _ensure_code_is_unique(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Do a grouping by companies in `company_ids` (Python: a
        // defaultdict(list) keyed by the company recordset; the port keys by
        // the company id, keeping the recordset next to the ids, in the
        // insertion order of the Python dict).
        let mut account_ids_to_check_by_company: Vec<(i64, Records, Vec<Id>)> = Vec::new();
        for account in recs.sudo(true).iter() {
            let companies_to_check = account.recs("company_ids").await?;
            for company in companies_to_check.iter() {
                let company_id = company.id()?.as_i64().unwrap_or_default();
                match account_ids_to_check_by_company.iter_mut().find(|(id, _, _)| *id == company_id) {
                    Some((_, _, account_ids)) => account_ids.push(account.ids()[0].clone()),
                    None => account_ids_to_check_by_company.push((
                        company_id,
                        company.clone(),
                        vec![account.ids()[0].clone()],
                    )),
                }
            }
        }

        for (_company_id, company, account_ids) in account_ids_to_check_by_company {
            let accounts = recs.browse(account_ids).sudo(true);

            // Check 1: Check that there are no duplicates in the given recordset.
            // Python: accounts.with_company(company).filtered('code').grouped('code')
            let accounts_with_company = accounts.with_company(&company).await?;
            let filtered = accounts_with_company.filtered_field("code").await?;
            let accounts_by_code = filtered.grouped_field("code").await?;
            let mut duplicate_codes: Option<Vec<String>> = None;
            if accounts_by_code.len() < accounts.len() {
                duplicate_codes = Some(
                    accounts_by_code
                        .iter()
                        .filter(|(_, (_code, group))| group.len() > 1)
                        .map(|(_, (code, _))| code.to_string())
                        .collect(),
                );
            }
            // Check 2: Check that there are no duplicates in database
            else {
                let code_keys: Vec<Value> = accounts_by_code.iter().map(|(_, (code, _))| code.clone()).collect();
                let company_ids = Value::from_vec(company.ids().iter().map(Id::to_value).collect::<Vec<_>>());
                let domain = v!([
                    v!(["code", "in", Value::from_vec(code_keys)]),
                    v!(["id", "not in", Value::from_vec(recs.ids().iter().map(Id::to_value).collect::<Vec<_>>())]),
                    v!("|"),
                    v!(["company_ids", "parent_of", company_ids.clone()]),
                    v!(["company_ids", "child_of", company_ids]),
                ]);
                let duplicates = recs
                    .with_company(&company)
                    .await?
                    .sudo(true)
                    .with_context(vals! {"active_test": false})
                    .search_fetch(&domain, Some(&["code_store"]), 0, None, None)
                    .await?;
                if !duplicates.is_empty() {
                    duplicate_codes = Some(
                        duplicates
                            .mapped("code")
                            .await?
                            .into_iter()
                            .map(|code| code.to_string())
                            .collect(),
                    );
                }
            }
            if let Some(duplicate_codes) = duplicate_codes {
                return Err(OdooError::validation(format!(
                    "Account codes must be unique. You can't create accounts with these duplicate codes: {}",
                    duplicate_codes.join(", "),
                )));
            }
        }
        Ok(Ret::None)
    }
}
