//! Port of the post-load setup of `AccountChartTemplate`
//! (`odoo/addons/account/models/chart_template.py` lines 767-1156):
//! `_post_load_data`, the utility bank accounts (`_get_accounts_data_values`,
//! `_setup_utility_bank_accounts`, `_create_outstanding_accounts`,
//! `_get_bank_fees_reco_account`), the foreign taxes
//! (`_create_foreign_account`, `_instantiate_foreign_taxes`) and the account
//! parent helpers (`_get_account_parent_xmlid`, `_get_account_parent_id`,
//! `_get_template_models`).

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::{call_value, rec_ids_value, recs_of_value, ret_object};

// ---------------------------------------------------------------------------
// `_post_load_data` (chart_template.py:767).
// ---------------------------------------------------------------------------

method! {
    /// `_post_load_data(self, template_code, company, template_data)`
    /// (chart_template.py:767): the journals' suspense/profit/loss accounts,
    /// the company defaults, the product taxes, the caba flag and the
    /// reconciliation models.
    pub async fn _post_load_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let template_code_value: Value = p.get("template_code", Value::Null)?;
        let company_value: Value = p.get("company", Value::Null)?;
        let template_data_value: Value = p.get("template_data", Value::Null)?;
        p.done()?;
        let template_data = template_data_value.as_object().cloned().unwrap_or_default();
        // `company = (company or self.env.company)`
        let company = if company_value.is_truthy() {
            recs_of_value(&company_value, recs, "res.company")
        } else {
            recs.env().company().await?
        };
        let _ = &template_code_value;

        recs.call(
            "_setup_utility_bank_accounts",
            &[template_code_value.clone(), rec_ids_value(&company)?, Value::Object(template_data.clone())],
            &Object::new(),
        )
        .await?;

        // Unaffected earnings account on the company (if not present yet)
        company.call("get_unaffected_earnings_account", &[], &Object::new()).await?;

        // Set newly created Cash difference and Suspense accounts to the Cash
        // and Bank journals
        let journal_domain = v!([
            v!(["type", "in", v!(["cash", "bank", "credit"])]),
            v!(["company_id", "=", company.int_ids()?.first().copied().unwrap_or_default()]),
        ]);
        let journals = recs.env().model("account.journal").search(&journal_domain, 0, None, None).await?;
        for journal in journals.iter() {
            // `if journal:` — always true for an iterated record
            // `journal.suspense_account_id = journal.suspense_account_id or company...`
            let suspense = super::field_or_false(&journal, "suspense_account_id").await?;
            if !suspense.is_truthy() {
                journal
                    .set(
                        "suspense_account_id",
                        super::field_or_false(&company, "account_journal_suspense_account_id").await?,
                    )
                    .await?;
            }
            let profit = super::field_or_false(&journal, "profit_account_id").await?;
            if !profit.is_truthy() {
                journal
                    .set(
                        "profit_account_id",
                        super::field_or_false(&company, "default_cash_difference_income_account_id").await?,
                    )
                    .await?;
            }
            let loss = super::field_or_false(&journal, "loss_account_id").await?;
            if !loss.is_truthy() {
                journal
                    .set(
                        "loss_account_id",
                        super::field_or_false(&company, "default_cash_difference_expense_account_id").await?,
                    )
                    .await?;
            }
        }

        // Set newly created journals as defaults for the company
        // `if not company.tax_cash_basis_journal_id: company.tax_cash_basis_journal_id = self.ref('caba', raise_if_not_found=False)`
        if !super::field_or_false(&company, "tax_cash_basis_journal_id").await?.is_truthy() {
            let caba = call_value(recs, "ref", &[v!("caba"), v!(false)], &Object::new()).await?;
            company.set("tax_cash_basis_journal_id", caba).await?;
        }
        if !super::field_or_false(&company, "currency_exchange_journal_id").await?.is_truthy() {
            let exch = call_value(recs, "ref", &[v!("exch"), v!(false)], &Object::new()).await?;
            company.set("currency_exchange_journal_id", exch).await?;
        }

        // Setup default Income/Expense Accounts on new Sale/Purchase journals
        let sale_journal = call_value(recs, "ref", &[v!("sale"), v!(false)], &Object::new()).await?;
        let purchase_journal = call_value(recs, "ref", &[v!("purchase"), v!(false)], &Object::new()).await?;
        let income_account = company.get("income_account_id").await?;
        let expense_account = company.get("expense_account_id").await?;
        for (journal_value, account) in [
            (sale_journal, income_account),
            (purchase_journal, expense_account),
        ] {
            let journal = recs_of_value(&journal_value, recs, "account.journal");
            if journal.is_empty() || !account.is_truthy() {
                continue;
            }
            let default_account = super::field_or_false(&journal, "default_account_id").await?;
            if default_account.is_truthy() {
                continue;
            }
            // `journal.write_date == journal.create_date` — a journal that was
            // never written to
            let write_date = super::field_or_false(&journal, "write_date").await?;
            let create_date = super::field_or_false(&journal, "create_date").await?;
            if write_date.py_eq(&create_date) {
                journal.set("default_account_id", account).await?;
            }
        }

        // Set default Purchase and Sale taxes on the company
        if !super::field_or_false(&company, "account_sale_tax_id").await?.is_truthy() {
            let mut leaves = check_company_domain_of(recs, "account.tax", &company).await?;
            leaves.push(v!(["type_tax_use", "in", v!(["sale", "all"])]));
            let tax = recs.env().model("account.tax").search(&Value::from_vec(leaves), 0, Some(1), None).await?;
            company.set("account_sale_tax_id", super::id_or_false(&tax)?).await?;
        }
        if !super::field_or_false(&company, "account_purchase_tax_id").await?.is_truthy() {
            let mut leaves = check_company_domain_of(recs, "account.tax", &company).await?;
            leaves.push(v!(["type_tax_use", "in", v!(["purchase", "all"])]));
            let tax = recs.env().model("account.tax").search(&Value::from_vec(leaves), 0, Some(1), None).await?;
            company.set("account_purchase_tax_id", super::id_or_false(&tax)?).await?;
        }
        // Set default taxes on products (only on products having already a tax
        // set in another company, as some flows require no tax at all (e.g
        // TIPS in PoS)). We need to browse the product in sudo to check for the
        // taxes_id and supplier_taxes_id fields regardless of the companies
        // record rules that would, otherwise, just look empty all the time for
        // the current user/company
        let product_domain = check_company_domain_of(recs, "product.template", &company).await?;
        let sale_tax_id = super::field_or_false(&company, "account_sale_tax_id").await?;
        if sale_tax_id.is_truthy() {
            // `Domain.AND([company_domain, Domain('taxes_id', '!=', False),
            //  Domain('taxes_id', 'not any', company_domain)])` — the leaves
            // are all positive, the AND is implicit in the list form
            let domain = v!([
                Value::from_vec(product_domain.clone()),
                v!(["taxes_id", "!=", false]),
                v!(["taxes_id", "not any", Value::from_vec(product_domain.clone())]),
            ]);
            let products = recs
                .env()
                .model("product.template")
                .sudo(true)
                .search(&domain, 0, None, None)
                .await?;
            products.call("_force_default_sale_tax", &[rec_ids_value(&company)?], &Object::new()).await?;
        }
        let purchase_tax_id = super::field_or_false(&company, "account_purchase_tax_id").await?;
        if purchase_tax_id.is_truthy() {
            let domain = v!([
                Value::from_vec(product_domain.clone()),
                v!(["supplier_taxes_id", "!=", false]),
                v!(["supplier_taxes_id", "not any", Value::from_vec(product_domain.clone())]),
            ]);
            let products = recs
                .env()
                .model("product.template")
                .sudo(true)
                .search(&domain, 0, None, None)
                .await?;
            products.call("_force_default_purchase_tax", &[rec_ids_value(&company)?], &Object::new()).await?;
        }

        // Display caba fields if there are caba taxes
        if company.recs("parent_id").await?.is_empty()
            && recs
                .env()
                .model("account.tax")
                .search_count(&v!([v!(["tax_exigibility", "=", "on_payment"])]), Some(1))
                .await?
                > 0
        {
            company.set("tax_exigibility", v!(true)).await?;
        }

        // Set default transfer account on the internal transfer reconciliation
        // model
        let reco = call_value(recs, "ref", &[v!("internal_transfer_reco"), v!(false)], &Object::new()).await?;
        if reco.is_truthy() {
            let reco_recs = recs_of_value(&reco, recs, "account.reconcile.model");
            let transfer_account = company.recs("transfer_account_id").await?;
            reco_recs
                .recs("line_ids")
                .await?
                .sudo(true)
                .write(vals! {"account_id": super::id_or_false(&transfer_account)?})
                .await?;
        }

        let bank_fees = call_value(recs, "ref", &[v!("bank_fees_reco"), v!(false)], &Object::new()).await?;
        if bank_fees.is_truthy() {
            let bank_fees_recs = recs_of_value(&bank_fees, recs, "account.reconcile.model");
            let account = call_value(
                recs,
                "_get_bank_fees_reco_account",
                &[rec_ids_value(&company)?],
                &Object::new(),
            )
            .await?;
            bank_fees_recs
                .recs("line_ids")
                .await?
                .sudo(true)
                .write(vals! {"account_id": account})
                .await?;
        }

        company.call("_initiate_account_onboardings", &[], &Object::new()).await?;
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// `_get_bank_fees_reco_account` (chart_template.py:843).
// ---------------------------------------------------------------------------

method! {
    /// `_get_bank_fees_reco_account(self, company)` (chart_template.py:843):
    /// a bank fees account if possible and the first expense account as a
    /// fallback.
    pub async fn _get_bank_fees_reco_account(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let company_value: Value = p.get("company", Value::Null)?;
        p.done()?;
        let company = recs_of_value(&company_value, recs, "res.company");
        let account_model = recs.env().model("account.account");
        // `self.env['account.account']._check_company_domain(company.id)` — the
        // int id of the company
        let domain = check_company_domain_of(recs, "account.account", &company).await?;
        // `[... ('name', 'like', 'Bank Fees')] or [... ('account_type', '=', 'expense')]`
        let mut fees_domain = domain.clone();
        fees_domain.push(v!(["name", "like", "Bank Fees"]));
        let fees = account_model.search(&Value::from_vec(fees_domain), 0, Some(1), None).await?;
        if !fees.is_empty() {
            return Ok(Ret::Records(fees));
        }
        let mut expense_domain = domain;
        expense_domain.push(v!(["account_type", "=", "expense"]));
        let expense = account_model.search(&Value::from_vec(expense_domain), 0, Some(1), None).await?;
        Ok(Ret::Records(expense))
    }
}

// ---------------------------------------------------------------------------
// `_get_account_parent_xmlid` / `_get_account_parent_id`
// (chart_template.py:894-901).
// ---------------------------------------------------------------------------

method! {
    /// `_get_account_parent_xmlid(self, code_prefix, template_code)`
    /// (chart_template.py:894): the hook the l10n modules override to give
    /// the xml_id of the parent account of a prefix (the account module has
    /// none).
    pub async fn _get_account_parent_xmlid(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _code_prefix: Value = p.get("code_prefix", Value::Null)?;
        let _template_code: Value = p.get("template_code", Value::Null)?;
        p.done()?;
        let _ = recs;
        Ok(Ret::None)
    }
}

method! {
    /// `_get_account_parent_id(self, code_prefix)` (chart_template.py:897),
    /// `@api.model`.
    pub async fn _get_account_parent_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let code_prefix: Value = p.get("code_prefix", Value::Null)?;
        p.done()?;
        // `template_code = self.env.company.chart_template`
        let template_code = recs.env().company().await?.get("chart_template").await?;
        let xmlid = call_value(
            recs,
            "_get_account_parent_xmlid",
            &[code_prefix, template_code],
            &Object::new(),
        )
        .await?;
        // `xmlid and (parent := self.ref(xmlid, raise_if_not_found=False)) and parent.id`
        if !xmlid.is_truthy() {
            return Ok(Ret::Value(xmlid));
        }
        let Some(xmlid) = xmlid.as_str() else {
            return Err(OdooError::internal("the parent xmlid is not a string"));
        };
        let parent = call_value(recs, "ref", &[v!(xmlid), v!(false)], &Object::new()).await?;
        if !parent.is_truthy() {
            return Ok(Ret::Value(parent));
        }
        let parent = recs_of_value(&parent, recs, "account.account");
        Ok(Ret::Value(super::id_or_false(&parent)?))
    }
}

// ---------------------------------------------------------------------------
// `_get_accounts_data_values` / `_get_template_models`
// (chart_template.py:903-949).
// ---------------------------------------------------------------------------

method! {
    /// `_get_accounts_data_values(self, company, template_data, bank_prefix='',
    /// code_digits=0)` (chart_template.py:903): the templates of the utility
    /// accounts stored on the company.
    pub async fn _get_accounts_data_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let company_value: Value = p.get("company", Value::Null)?;
        let template_data_value: Value = p.get("template_data", Value::Null)?;
        let bank_prefix_value: Value = p.get("bank_prefix", v!(""))?;
        let code_digits: i64 = p.get("code_digits", 0)?;
        p.done()?;
        let company = recs_of_value(&company_value, recs, "res.company");
        let template_data = template_data_value.as_object().cloned().unwrap_or_default();
        // `bank_prefix = bank_prefix or company.bank_account_code_prefix`
        let bank_prefix = if bank_prefix_value.is_truthy() {
            bank_prefix_value.to_string()
        } else {
            company.get("bank_account_code_prefix").await?.to_string()
        };
        // `code_digits = code_digits or int(template_data.get('code_digits', 6))`
        let code_digits =
            if code_digits != 0 { code_digits } else { template_data.get("code_digits").and_then(Value::to_i64).unwrap_or(6) };
        // `parent_id': self._get_account_parent_id(bank_prefix)` — an int id
        // or the falsy None of the Python source
        let bank_parent = call_value(recs, "_get_account_parent_id", &[v!(bank_prefix.as_str())], &Object::new()).await?;
        let transfer_prefix = company.get("transfer_account_code_prefix").await?.to_string();
        let transfer_parent =
            call_value(recs, "_get_account_parent_id", &[v!(transfer_prefix.as_str())], &Object::new()).await?;
        let tag_investing = call_value(recs, "ref", &[v!("account.account_tag_investing")], &Object::new()).await?;
        let investing_tag_ids = v!([v!([6, 0, tag_investing.as_slice().map(<[Value]>::to_vec).unwrap_or_default()])]);
        Ok(Ret::Value(Value::Object(vals! {
            "account_journal_suspense_account_id": vals! {
                "name": "Bank Suspense Account",
                "parent_id": bank_parent,
                "prefix": bank_prefix,
                "code_digits": code_digits,
                "account_type": "asset_current",
            },
            "account_journal_early_pay_discount_loss_account_id": vals! {
                "name": "Cash Discount Loss",
                "code": "999998",
                "account_type": "expense",
            },
            "account_journal_early_pay_discount_gain_account_id": vals! {
                "name": "Cash Discount Gain",
                "code": "999997",
                "account_type": "income_other",
            },
            "default_cash_difference_income_account_id": vals! {
                "name": "Cash Difference Gain",
                "prefix": "999",
                "code_digits": code_digits,
                "account_type": "income_other",
                "tag_ids": investing_tag_ids.clone(),
            },
            "default_cash_difference_expense_account_id": vals! {
                "name": "Cash Difference Loss",
                "prefix": "999",
                "code_digits": code_digits,
                "account_type": "expense",
                "tag_ids": investing_tag_ids,
            },
            "transfer_account_id": vals! {
                "name": "Funds in Transit",
                "parent_id": transfer_parent,
                "prefix": transfer_prefix,
                "code_digits": code_digits,
                "account_type": "asset_current",
                "reconcile": true,
            },
        })))
    }
}

method! {
    /// `_get_template_models(self)` (chart_template.py:948): the models the
    /// chart templates fill, in load order.
    pub async fn _get_template_models(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        Ok(Ret::Value(Value::from_vec(
            super::TEMPLATE_MODELS.iter().map(|model| Value::from(*model)).collect::<Vec<Value>>(),
        )))
    }
}

// ---------------------------------------------------------------------------
// `_setup_utility_bank_accounts` / `_create_outstanding_accounts`
// (chart_template.py:951-1011).
// ---------------------------------------------------------------------------

method! {
    /// `_setup_utility_bank_accounts(self, template_code, company, template_data)`
    /// (chart_template.py:951).
    ///
    /// Define basic bank accounts for the company.
    ///
    /// - Suspense Account
    /// - Outstanding Receipts/Payments Accounts
    /// - Cash Difference Gain/Loss Accounts
    /// - Liquidity Transfer Account
    pub async fn _setup_utility_bank_accounts(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let template_code_value: Value = p.get("template_code", Value::Null)?;
        let company_value: Value = p.get("company", Value::Null)?;
        let template_data_value: Value = p.get("template_data", Value::Null)?;
        p.done()?;
        let company = recs_of_value(&company_value, recs, "res.company");
        let template_data = template_data_value.as_object().cloned().unwrap_or_default();
        // Create utility bank_accounts
        let bank_prefix = company.get("bank_account_code_prefix").await?.to_string();
        let code_digits = template_data.get("code_digits").and_then(Value::to_i64).unwrap_or(6);
        let accounts_data = ret_object(
            recs
                .call(
                    "_get_accounts_data_values",
                    &[
                        rec_ids_value(&company)?,
                        Value::Object(template_data.clone()),
                        v!(bank_prefix.as_str()),
                        v!(code_digits),
                    ],
                    &Object::new(),
                )
                .await?,
            "_get_accounts_data_values",
        )?;
        // `for fname in list(accounts_data): if company[fname]: del accounts_data[fname]`
        let mut accounts_data_kept = Object::new();
        for (fname, values) in accounts_data {
            if !super::field_or_false(&company, &fname).await?.is_truthy() {
                accounts_data_kept.insert(fname, values);
            }
        }
        let parent = company.recs("parent_id").await?;
        if !parent.is_empty() {
            // `for company_attr_name in accounts_data:
            //  company[company_attr_name] = company.parent_ids[0][company_attr_name]`
            let first_parent = parent.slice(0, Some(1));
            for (fname, _) in &accounts_data_kept {
                let value = super::field_or_false(&first_parent, fname).await?;
                company.set(fname, value).await?;
            }
        } else {
            // `self.env['account.account']._load_records([...])`
            let data_list = load_records_list(recs, &accounts_data_kept, &company).await?;
            let accounts = recs.env().model("account.account")._load_records(data_list, false).await?;
            // `for company_attr_name, account in zip(accounts_data.keys(), accounts):
            //  company[company_attr_name] = account`
            let fnames: Vec<String> = accounts_data_kept.keys().cloned().collect();
            for (fname, account) in fnames.into_iter().zip(accounts.iter()) {
                company.set(&fname, super::id_or_false(&account)?).await?;
            }
        }

        // No fields on company
        if parent.is_empty() {
            recs
                .call(
                    "_create_outstanding_accounts",
                    &[rec_ids_value(&company)?, v!(bank_prefix.as_str()), v!(code_digits)],
                    &Object::new(),
                )
                .await?;
        }
        let _ = template_code_value;
        Ok(Ret::None)
    }
}

method! {
    /// `_create_outstanding_accounts(self, company, bank_prefix, code_digits)`
    /// (chart_template.py:985).
    pub async fn _create_outstanding_accounts(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let company_value: Value = p.get("company", Value::Null)?;
        let bank_prefix_value: Value = p.get("bank_prefix", Value::Null)?;
        let code_digits: i64 = p.get("code_digits", 0)?;
        p.done()?;
        let company = recs_of_value(&company_value, recs, "res.company");
        let bank_prefix = bank_prefix_value.to_string();
        let bank_parent = call_value(recs, "_get_account_parent_id", &[v!(bank_prefix.as_str())], &Object::new()).await?;
        let accounts_data_no_fields = vals! {
            "account_journal_payment_debit_account_id": vals! {
                "name": "Outstanding Receipts",
                "parent_id": bank_parent.clone(),
                "prefix": bank_prefix.clone(),
                "code_digits": code_digits,
                "account_type": "asset_current",
                "reconcile": true,
            },
            "account_journal_payment_credit_account_id": vals! {
                "name": "Outstanding Payments",
                "parent_id": bank_parent,
                "prefix": bank_prefix,
                "code_digits": code_digits,
                "account_type": "asset_current",
                "reconcile": true,
            },
        };
        let data_list = load_records_list(recs, &accounts_data_no_fields, &company).await?;
        recs.env().model("account.account")._load_records(data_list, false).await?;
        Ok(Ret::None)
    }
}

/// The `_load_records` data list of a `{xml_id: values}` template section
/// (`[{'xml_id': self.company_xmlid(xml_id, company), 'values': values,
/// 'noupdate': True} for xml_id, values in ...]`).
async fn load_records_list(recs: &Records, records: &Object, company: &Records) -> OdooResult<Vec<Object>> {
    let mut data_list = Vec::with_capacity(records.len());
    for (xml_id, values) in records {
        let kwargs = vals! {"company": rec_ids_value(company)?};
        let xml_id_value = call_value(recs, "company_xmlid", &[v!(xml_id.as_str())], &kwargs).await?;
        let values = values.as_object().cloned().unwrap_or_default();
        data_list.push(vals! {
            "xml_id": xml_id_value,
            "values": values,
            "noupdate": v!(true),
        });
    }
    Ok(data_list)
}

// ---------------------------------------------------------------------------
// `_create_foreign_account` / `_instantiate_foreign_taxes`
// (chart_template.py:1013-1156).
// ---------------------------------------------------------------------------

method! {
    /// `_create_foreign_account(self, company, existing_account,
    /// additional_label, reconcilable=False)` (chart_template.py:1013),
    /// `@api.model`.
    pub async fn _create_foreign_account(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let company_value: Value = p.get("company", Value::Null)?;
        let existing_account_value: Value = p.get("existing_account", Value::Null)?;
        let additional_label: String = p.get("additional_label", String::new())?;
        let reconcilable: bool = p.get("reconcilable", false)?;
        p.done()?;
        let company = recs_of_value(&company_value, recs, "res.company");
        let existing_account = recs_of_value(&existing_account_value, recs, "account.account");
        // `f"{existing_account.name} - {additional_label}"`
        let name = format!(
            "{} - {}",
            super::field_or_false(&existing_account, "name").await?,
            additional_label
        );
        // `self.env['account.account'].with_company(company)._search_new_account_code(existing_account.code)`
        let account_model = recs.env().model("account.account").with_company(&company).await?;
        let code = call_value(
            &account_model,
            "_search_new_account_code",
            &[super::field_or_false(&existing_account, "code").await?],
            &Object::new(),
        )
        .await?;
        let created = recs.env().model("account.account").create(vec![vals! {
            "name": name,
            "code": code,
            "account_type": super::field_or_false(&existing_account, "account_type").await?,
            "reconcile": reconcilable || super::field_or_false(&existing_account, "reconcile").await?.is_truthy(),
            "non_trade": super::field_or_false(&existing_account, "non_trade").await?,
            "company_ids": v!([v!([4, company.int_ids()?.first().copied().unwrap_or_default(), 0])]),
        }]).await?;
        Ok(Ret::Records(created))
    }
}

method! {
    /// `_instantiate_foreign_taxes(self, country, company)`
    /// (chart_template.py:1024).
    ///
    /// Create and configure foreign taxes from the provided country.
    ///
    /// Instantiate the taxes as they would be for the foreign localization
    /// only replacing the accounts used by the most probable account we can
    /// retrieve from the company's localization. This method is intended as a
    /// shortcut for instantiation, accelerating it, not as an
    /// out-of-the-box solution 100% correct solution.
    pub async fn _instantiate_foreign_taxes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let country_value: Value = p.get("country", Value::Null)?;
        let company_value: Value = p.get("company", Value::Null)?;
        p.done()?;
        let country = recs_of_value(&country_value, recs, "res.country");
        let country_id = country.int_ids()?.first().copied().unwrap_or_default();
        let company = recs_of_value(&company_value, recs, "res.company");

        // Check if there is any tax for this country and stop the process if yes
        let mut taxes_domain = check_company_domain_of(recs, "account.tax", &company).await?;
        taxes_domain.push(v!(["country_id", "=", country_id]));
        let taxes_in_country = recs.env().model("account.tax").search(&Value::from_vec(taxes_domain), 0, None, None).await?;
        if !taxes_in_country.is_empty() {
            return Ok(Ret::None);
        }

        // `existing_accounts = {'': None, None: None}` — keeps track of the
        // created account by foreign xml_id (the `None` key is the absent
        // xml_id)
        let mut existing_accounts: Vec<(Option<String>, Option<i64>)> =
            vec![(Some(String::new()), None), (None, None)];
        // `default_company_taxes = company.account_sale_tax_id + company.account_purchase_tax_id`
        let sale_tax = super::field_or_false(&company, "account_sale_tax_id").await?;
        let purchase_tax = super::field_or_false(&company, "account_purchase_tax_id").await?;
        let mut default_tax_ids: Vec<Id> = Vec::new();
        if let Some(id) = sale_tax.as_i64() {
            default_tax_ids.push(Id::Db(id));
        }
        if let Some(id) = purchase_tax.as_i64() {
            default_tax_ids.push(Id::Db(id));
        }
        let default_company_taxes = recs.env().model("account.tax").browse(default_tax_ids);
        // Retrieve the tax group and tax template data
        let chart_template_code = call_value(
            recs,
            "_guess_chart_template",
            &[],
            &vals! {"country": rec_ids_value(&country)?},
        )
        .await?;
        let chart_template_code = chart_template_code.as_str().unwrap_or_default().to_string();
        let chart_data = ret_object(
            recs.call("_get_chart_template_data", &[v!(chart_template_code.as_str())], &Object::new()).await?,
            "_get_chart_template_data",
        )?;
        // `chart_template_data['account.tax.group']` / `['account.tax']` — the
        // KeyError of the Python source when the templates carry none
        let tax_group_data = chart_data
            .get("account.tax.group")
            .and_then(Value::as_object)
            .cloned()
            .ok_or_else(|| OdooError::internal("KeyError: 'account.tax.group'"))?;
        let mut tax_data = chart_data
            .get("account.tax")
            .and_then(Value::as_object)
            .cloned()
            .ok_or_else(|| OdooError::internal("KeyError: 'account.tax'"))?;

        // Try to create repartition lines account if not mapped
        let country_code = super::field_or_false(&country, "code").await?.to_string();
        for tax_template in tax_data.values() {
            let Some(tax_template) = tax_template.as_object() else {
                continue;
            };
            let Some(repartition_lines) = tax_template.get("repartition_line_ids").and_then(Value::as_slice) else {
                continue;
            };
            for element in repartition_lines {
                let Some((_command, _id, Some(rep_line))) = super::command_parts(element) else {
                    continue;
                };
                // `if 'account_id' in rep_line and rep_line['repartition_type'] == 'tax'`
                let Some(account_template_xml_id) = rep_line.get("account_id") else {
                    continue;
                };
                if rep_line.get("repartition_type").and_then(Value::as_str) != Some("tax") {
                    continue;
                }
                let type_tax_use = tax_template.get("type_tax_use").cloned().unwrap_or(Value::Bool(false));
                let account_template_xml_id = account_template_xml_id.as_str().map(str::to_string);
                if existing_accounts.iter().any(|(key, _)| *key == account_template_xml_id) {
                    continue;
                }
                // `sign_comparator = '<' if float(foreign_tax_rep_line.get('factor_percent', 100)) < 0 else '>'`
                let factor_percent = rep_line.get("factor_percent").and_then(Value::to_f64).unwrap_or(100.0);
                let sign_comparator = if factor_percent < 0.0 { "<" } else { ">" };
                let mut minimal_domain = check_company_domain_of(recs, "account.tax.repartition.line", &company).await?;
                minimal_domain.push(v!(["account_id", "!=", false]));
                minimal_domain.push(v!(["factor_percent", sign_comparator, 0]));
                let fiscal_country_id = super::field_or_false(&company, "account_fiscal_country_id")
                    .await?
                    .as_i64()
                    .unwrap_or_default();
                let mut additional_domain: Vec<Value> = vec![
                    v!(["tax_id.type_tax_use", "=", type_tax_use]),
                    v!(["tax_id.country_id", "=", fiscal_country_id]),
                    v!(["tax_id", "in", rec_ids_value(&default_company_taxes)?]),
                ];

                // Trying to find an account being less restrictive on each
                // iteration until the minimum acceptable is reached. If nothing
                // is found, don't fill it to avoid setting a wrong account
                let mut similar_repartition_line: Option<Records> = None;
                while similar_repartition_line.is_none() && !additional_domain.is_empty() {
                    let mut search_domain = minimal_domain.clone();
                    search_domain.extend(additional_domain.iter().cloned());
                    let found = recs
                        .env()
                        .model("account.tax.repartition.line")
                        .search(&Value::from_vec(search_domain), 0, Some(1), None)
                        .await?;
                    if !found.is_empty() {
                        similar_repartition_line = Some(found.slice(0, Some(1)));
                    }
                    additional_domain.pop();
                }

                if let Some(similar_repartition_line) = similar_repartition_line {
                    let local_tax_account = similar_repartition_line.recs("account_id").await?;
                    let similar_account = ret_recs_value(
                        recs
                            .call(
                                "_create_foreign_account",
                                &[
                                    rec_ids_value(&company)?,
                                    rec_ids_value(&local_tax_account)?,
                                    v!(format!("Foreign tax account ({country_code})")),
                                ],
                                &Object::new(),
                            )
                            .await?,
                    )?;
                    upsert_existing_account(
                        &mut existing_accounts,
                        account_template_xml_id,
                        record_id(&similar_account)?,
                    );
                }
            }
        }

        // Try to create cash basis account if not mapped
        let fiscal_country_id = super::field_or_false(&company, "account_fiscal_country_id")
            .await?
            .as_i64()
            .unwrap_or_default();
        let local_cash_basis_tax = recs
            .env()
            .model("account.tax")
            .search(
                &v!([
                    Value::from_vec(check_company_domain_of(recs, "account.tax", &company).await?),
                    v!(["country_id", "=", fiscal_country_id]),
                    v!(["tax_exigibility", "=", "on_payment"]),
                    v!(["cash_basis_transition_account_id", "!=", false]),
                ]),
                0,
                Some(1),
                None,
            )
            .await?;
        let mut has_cash_basis = false;
        // `sorted(tax_data.values(), key=lambda x: any(rep_line.get('account_id')
        //  for ... in x.get('repartition_line_ids', [])), reverse=True)`
        let mut sorted_templates: Vec<&Value> = tax_data.values().collect();
        sorted_templates.sort_by(|a, b| {
            let has_account = |template: &Value| -> bool {
                template
                    .as_object()
                    .and_then(|template| template.get("repartition_line_ids"))
                    .and_then(Value::as_slice)
                    .map(|elements| {
                        elements.iter().any(|element| {
                            super::command_parts(element)
                                .and_then(|(_, _, values)| values.and_then(|values| values.get("account_id")).cloned())
                                .map(|value| value.is_truthy())
                                .unwrap_or(false)
                        })
                    })
                    .unwrap_or(false)
            };
            has_account(b).cmp(&has_account(a)) // reverse=True
        });
        for tax_template in sorted_templates {
            let Some(tax_template) = tax_template.as_object() else {
                continue;
            };
            if tax_template.get("tax_exigibility").and_then(Value::as_str) != Some("on_payment") {
                continue;
            }
            has_cash_basis = true;
            // `account_xml_id = tax_template.get('cash_basis_transition_account_id')`
            // — a missing key and a None value are the same `None` key of the
            // Python dict
            let account_xml_id = tax_template
                .get("cash_basis_transition_account_id")
                .and_then(|value| value.as_str().map(str::to_string));
            if existing_accounts.iter().any(|(key, _)| *key == account_xml_id) {
                continue;
            }
            if !local_cash_basis_tax.is_empty() {
                let transition_account = local_cash_basis_tax.recs("cash_basis_transition_account_id").await?;
                let created = ret_recs_value(
                    recs
                        .call(
                            "_create_foreign_account",
                            &[
                                rec_ids_value(&company)?,
                                rec_ids_value(&transition_account)?,
                                v!("Cash basis transition account"),
                            ],
                            &vals! {"reconcilable": v!(true)},
                        )
                        .await?,
                )?;
                upsert_existing_account(&mut existing_accounts, account_xml_id, record_id(&created)?);
            } else {
                // `account_ids := [rep_line['account_id'] for ... if rep_line.get('account_id')]`
                let account_ids: Vec<String> = tax_template
                    .get("repartition_line_ids")
                    .and_then(Value::as_slice)
                    .map(|elements| {
                        elements
                            .iter()
                            .filter_map(|element| {
                                super::command_parts(element)
                                    .and_then(|(_, _, values)| values.and_then(|values| values.get("account_id")).cloned())
                                    .filter(Value::is_truthy)
                                    .and_then(|value| value.as_str().map(str::to_string))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let first_known = account_ids
                    .first()
                    .and_then(|xml_id| existing_accounts_value(&existing_accounts, &Some(xml_id.clone())));
                if !account_ids.is_empty() && first_known.is_some() {
                    let local_account = recs
                        .env()
                        .model("account.account")
                        .browse(vec![Id::Db(first_known.expect("checked above"))]);
                    let created = ret_recs_value(
                        recs
                            .call(
                                "_create_foreign_account",
                                &[
                                    rec_ids_value(&company)?,
                                    rec_ids_value(&local_account)?,
                                    v!("Cash basis transition account"),
                                ],
                                &vals! {"reconcilable": v!(true)},
                            )
                            .await?,
                    )?;
                    upsert_existing_account(&mut existing_accounts, account_xml_id, record_id(&created)?);
                } else {
                    upsert_existing_account(&mut existing_accounts, account_xml_id, None);
                }
            }
        }
        if has_cash_basis {
            company.set("tax_exigibility", v!(true)).await?;
        }

        // Assign the accounts to the templates
        for (xml_id, tax_template_value) in tax_data.iter_mut() {
            let _ = xml_id;
            let Some(tax_template) = tax_template_value.as_object_mut() else {
                continue;
            };
            // This is required because the country isn't provided directly by
            // the template
            tax_template.insert("country_id".into(), v!(country_id));

            if tax_template.get("tax_group_id").map(Value::is_truthy).unwrap_or(false) {
                let group_id = tax_template.get("tax_group_id").cloned().unwrap_or(Value::Bool(false));
                tax_template.insert(
                    "tax_group_id".into(),
                    Value::from(format!("{chart_template_code}_{}", group_id.to_string())),
                );
            }

            if let Some(elements) = tax_template.get_mut("repartition_line_ids").and_then(Value::as_array_mut) {
                for element in elements {
                    let Some((_, _, Some(rep_line))) = super::command_parts(element) else {
                        continue;
                    };
                    // `rep_line['account_id'] = existing_accounts.get(rep_line.get('account_id'))`
                    let account_xml_id =
                        rep_line.get("account_id").map(|value| value.as_str().map(str::to_string)).flatten();
                    let mapped = existing_accounts_value(&existing_accounts, &account_xml_id);
                    let mut new_values = rep_line.clone();
                    new_values.insert("account_id".into(), mapped.map(Value::Int).unwrap_or(Value::Null));
                    set_command_part(element, new_values);
                }
            }

            // Template fiscal positions should not be applied, and the tax
            // mappings cannot be determined
            tax_template.shift_remove("fiscal_position_ids");
            tax_template.shift_remove("original_tax_ids");

            if tax_template.get("cash_basis_transition_account_id").map(Value::is_truthy).unwrap_or(false) {
                let account_xml_id = tax_template
                    .get("cash_basis_transition_account_id")
                    .and_then(|value| value.as_str().map(str::to_string));
                let mapped = existing_accounts_value(&existing_accounts, &account_xml_id);
                tax_template.insert(
                    "cash_basis_transition_account_id".into(),
                    mapped.map(Value::Int).unwrap_or(Value::Null),
                );
            }
        }

        let mut data = Object::new();
        data.insert("account.tax.group".into(), Value::Object(tax_group_data));
        data.insert("account.tax".into(), Value::Object(tax_data));
        // prefix the xml_id with the chart template code to avoid collision
        // because since 16.2 xml_ids are regrouped under module account
        let mut prefixed = Object::new();
        for (model, records) in data {
            let Some(records) = records.as_object() else {
                continue;
            };
            let mut prefixed_records = Object::new();
            for (xml_id, template) in records {
                prefixed_records.insert(format!("{chart_template_code}_{xml_id}"), template.clone());
            }
            prefixed.insert(model, Value::Object(prefixed_records));
        }
        // add the prefix to the "children_tax_ids" value for group-type taxes
        if let Some(tax_records) = prefixed.get_mut("account.tax").and_then(Value::as_object_mut) {
            for (_, tax_template_value) in tax_records.iter_mut() {
                let Some(tax_template) = tax_template_value.as_object_mut() else {
                    continue;
                };
                if tax_template.get("amount_type").and_then(Value::as_str) == Some("group")
                    && tax_template.contains_key("children_tax_ids")
                {
                    let children = tax_template
                        .get("children_tax_ids")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .split(',')
                        .map(|child| format!("{chart_template_code}_{child}"))
                        .collect::<Vec<_>>()
                        .join(",");
                    tax_template.insert("children_tax_ids".into(), Value::from(children));
                }
            }
        }
        // `return self.with_context(chart_template_load=True)._load_data(data)`
        let with_load_context = recs.with_context(vals! {"chart_template_load": true});
        let loaded = call_value(
            &with_load_context,
            "_load_data",
            &[Value::Object(prefixed)],
            &Object::new(),
        )
        .await?;
        Ok(Ret::Value(loaded))
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// `self.env[model]._check_company_domain(company)`, as the domain leaves.
async fn check_company_domain_of(recs: &Records, model: &str, company: &Records) -> OdooResult<Vec<Value>> {
    let domain = call_value(
        &recs.env().model(model),
        "_check_company_domain",
        &[rec_ids_value(company)?],
        &Object::new(),
    )
    .await?;
    Ok(domain.as_slice().map(<[Value]>::to_vec).unwrap_or_default())
}

/// The `Ret` of a `_create_foreign_account` call, as a recordset.
fn ret_recs_value(ret: Ret) -> OdooResult<Records> {
    super::ret_recs(ret, "_create_foreign_account")
}

/// `account.id` of a created account.
fn record_id(account: &Records) -> OdooResult<Option<i64>> {
    if account.is_empty() {
        return Ok(None);
    }
    Ok(Some(account.int_ids()?.first().copied().unwrap_or_default()))
}

/// `existing_accounts[xml_id] = value` on the dict that seeds the `None` key
/// (an upsert keeps the insertion order Python dict updates give).
fn upsert_existing_account(
    existing_accounts: &mut Vec<(Option<String>, Option<i64>)>,
    xml_id: Option<String>,
    value: Option<i64>,
) {
    if let Some(entry) = existing_accounts.iter_mut().find(|(key, _)| *key == xml_id) {
        entry.1 = value;
    } else {
        existing_accounts.push((xml_id, value));
    }
}

/// `existing_accounts.get(xml_id)`.
fn existing_accounts_value(existing_accounts: &[(Option<String>, Option<i64>)], xml_id: &Option<String>) -> Option<i64> {
    existing_accounts
        .iter()
        .find(|(key, _)| key == xml_id)
        .and_then(|(_, value)| *value)
}

/// Replace the values part of a command triple in place.
fn set_command_part(element: &mut Value, new_values: Object) {
    if let Some(items) = element.as_array_mut() {
        if items.len() == 3 {
            items[2] = Value::Object(new_values);
        }
    }
}
