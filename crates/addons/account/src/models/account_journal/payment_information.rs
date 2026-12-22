//! Port of the payment-method machinery of `AccountJournal`
//! (`odoo/addons/account/models/account_journal.py` lines 325-391, 625-688,
//! 1090-1120 and 1245-1270).

use std::collections::HashMap;
use std::collections::HashSet;

use odoo::prelude::*;
use odoo_orm::domains::Domain;
use odoo_orm::method;
use odoo_orm::method::{Params, Ret};
use odoo_orm::prelude::*;

use super::{ids_of_value, into_value, rec_ids_value_of};

method! {
    /// `_get_journals_payment_method_information(self)` (account_journal.py:325).
    ///
    /// Deviation: Python returns a dict holding recordsets (``pay_methods``,
    /// ``payment_method``); the port replaces them with their ids (a
    /// `Records` cannot be stored in a `Value`, contract §14) — the callers
    /// browse them again.
    pub async fn _get_journals_payment_method_information(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let mut unique_electronic_ids: Vec<Value> = Vec::new();
        let mut unique_electronic_ids_set: HashSet<String> = HashSet::new();
        let mut electronic_names: Vec<Value> = Vec::new();
        let mut electronic_names_set: HashSet<String> = HashSet::new();
        let mut method_information_mapping: Object = Object::new();

        // method_information = self.env['account.payment.method']._get_payment_method_information()
        let method_information = into_value(
            recs
                .model("account.payment.method")
                .call("_get_payment_method_information", &[], &Object::new())
                .await?,
        );
        let method_information = method_information.as_object().cloned().unwrap_or_default();
        let codes: Vec<Value> = method_information
            .keys()
            .map(|code| Value::from(code.as_str()))
            .collect();
        // pay_methods = self.env['account.payment.method'].sudo().search([('code', 'in', list(method_information.keys()))])
        let pay_methods = recs
            .model("account.payment.method")
            .sudo(true)
            .search(&v!([v!(["code", "in", Value::from_vec(codes)])]), 0, None, None)
            .await?;
        // manage_providers = 'payment_provider_id' in self.env['account.payment.method.line']._fields
        let manage_providers = recs
            .model("account.payment.method.line")
            .contains_field("payment_provider_id");

        // Split the payment method information per id.
        for pay_method in pay_methods.iter() {
            let code = pay_method.get("code").await?;
            let pay_method_id = pay_method.id()?.to_value();
            let mut values = method_information
                .get(code.as_str().unwrap_or_default())
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            values.insert("payment_method".into(), pay_method_id.clone());
            values.insert("company_journals".into(), v!({}));
            let mode = values.get("mode").cloned().unwrap_or(Value::Bool(false));
            let id_key = pay_method_id.to_json().to_string();
            if mode == v!("unique") {
                if unique_electronic_ids_set.insert(id_key.clone()) {
                    unique_electronic_ids.push(pay_method_id.clone());
                }
            } else if manage_providers && mode == v!("electronic") {
                if unique_electronic_ids_set.insert(id_key.clone()) {
                    unique_electronic_ids.push(pay_method_id.clone());
                }
                if electronic_names_set.insert(code.to_string()) {
                    electronic_names.push(code.clone());
                }
            }
            method_information_mapping.insert(id_key, Value::Object(values));
        }

        // Load the provider to manage 'electronic' payment methods.
        let mut providers_per_code: HashMap<String, HashMap<String, Vec<Value>>> = HashMap::new();
        if manage_providers {
            let companies = recs.recs("company_id").await?;
            let company_domain = into_value(
                recs
                    .model("payment.provider")
                    .call("_check_company_domain", &[rec_ids_value_of(&companies)?], &Object::new())
                    .await?,
            );
            let mut domain_items = company_domain.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
            domain_items.push(v!(["code", "in", Value::Tuple(electronic_names.clone())]));
            let providers = recs
                .model("payment.provider")
                .sudo(true)
                .search(&Value::from_vec(domain_items), 0, None, None)
                .await?;
            for provider in providers.iter() {
                let company = provider.recs("company_id").await?;
                let company_key = rec_ids_value_of(&company)?.to_json().to_string();
                let code = into_value(provider.call("_get_code", &[], &Object::new()).await?).to_string();
                let provider_id = provider.id()?.to_value();
                providers_per_code
                    .entry(company_key)
                    .or_default()
                    .entry(code)
                    .or_default()
                    .push(provider_id);
            }
        }

        // Collect the existing unique/electronic payment method lines.
        if !unique_electronic_ids.is_empty() {
            let mut fnames = vec!["payment_method_id", "journal_id"];
            if manage_providers {
                fnames.push("payment_provider_id");
            }
            recs.model("account.payment.method.line").flush_model(Some(&fnames)).await?;

            let provider_column = if manage_providers { "apml.payment_provider_id" } else { "NULL" };
            let sql = format!(
                "\n                    SELECT\n                        apm.id,\n                        journal.company_id,\n                        journal.id,\n                        {provider_column}\n                    FROM account_payment_method_line apml\n                    JOIN account_journal journal ON journal.id = apml.journal_id\n                    JOIN account_payment_method apm ON apm.id = apml.payment_method_id\n                    WHERE apm.id IN %s\n                "
            );
            recs.env()
                .cr()
                .execute(&sql, &[Value::Tuple(unique_electronic_ids.clone())])
                .await?;
            for row in recs.env().cr().fetchall().await? {
                let parts = row.as_slice();
                if parts.len() < 4 {
                    continue;
                }
                let (pay_method_id, _company_id, journal_id, provider_id) =
                    (parts[0].clone(), parts[1].clone(), parts[2].clone(), parts[3].clone());
                let Some(values) = method_information_mapping.get_mut(&pay_method_id.to_json().to_string()) else {
                    continue;
                };
                let mode = values.get("mode").cloned().unwrap_or(Value::Bool(false));
                let is_electronic = manage_providers && mode == v!("electronic");
                // values['company_journals'].setdefault(company_id, {}).setdefault(provider_id, [])
                let Some(values_obj) = values.as_object_mut() else { continue };
                let company_journals = match values_obj.get_mut("company_journals") {
                    Some(Value::Object(company_journals)) => company_journals,
                    _ => continue,
                };
                let journal_ids = if is_electronic {
                    company_journals
                        .entry(_company_id.to_json().to_string())
                        .or_insert_with(|| v!({}))
                        .as_object_mut()
                        .expect("company_journals of an electronic method is a dict")
                        .entry(provider_id.to_json().to_string())
                        .or_insert_with(|| v!([]))
                        .as_array_mut()
                        .expect("journal ids of a provider is a list")
                } else {
                    company_journals
                        .entry(_company_id.to_json().to_string())
                        .or_insert_with(|| v!([]))
                        .as_array_mut()
                        .expect("journal ids of a unique method is a list")
                };
                journal_ids.push(journal_id);
            }
        }

        // The sets of `providers_per_code` serialize as arrays
        let providers_per_code_value: Value = Value::Object(
            providers_per_code
                .into_iter()
                .map(|(company_key, per_code)| {
                    (
                        company_key,
                        Value::Object(
                            per_code
                                .into_iter()
                                .map(|(code, ids)| (code, Value::from_vec(ids)))
                                .collect(),
                        ),
                    )
                })
                .collect(),
        );
        Ok(Ret::Value(v!({
            "pay_methods": rec_ids_value_of(&pay_methods)?,
            "manage_providers": manage_providers,
            "method_information_mapping": Value::Object(method_information_mapping),
            "providers_per_code": providers_per_code_value,
        })))
    }
}

/// The `results` dict of `_get_journals_payment_method_information`, with
/// `pay_methods` browsed again (the port stores its ids, see the method).
struct JournalsPaymentMethodInformation {
    pay_methods: Records,
    manage_providers: bool,
    method_information_mapping: Object,
    providers_per_code: Value,
}

async fn journals_payment_method_information(recs: &Records) -> OdooResult<JournalsPaymentMethodInformation> {
    let results = into_value(
        recs
            .call("_get_journals_payment_method_information", &[], &Object::new())
            .await?,
    );
    let pay_methods = recs.model("account.payment.method");
    let pay_methods = pay_methods.browse(ids_of_value(results.get("pay_methods").unwrap_or(&Value::Bool(false))));
    let mapping = results
        .get("method_information_mapping")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    Ok(JournalsPaymentMethodInformation {
        pay_methods,
        manage_providers: results
            .get("manage_providers")
            .map(Value::is_truthy)
            .unwrap_or(false),
        method_information_mapping: mapping,
        providers_per_code: results.get("providers_per_code").cloned().unwrap_or_else(|| v!({})),
    })
}

method! {
    /// `_compute_available_payment_method_ids(self)` (account_journal.py:394),
    /// `@api.depends('outbound_payment_method_line_ids',
    /// 'inbound_payment_method_line_ids')`: compute the available payment
    /// methods id by respecting the following rules:
    /// - Methods of mode 'unique' cannot be used twice on the same company.
    /// - Methods of mode 'electronic' cannot be used twice on the same company
    ///   for the same 'payment_provider_id'.
    /// - Methods of mode 'multi' can be duplicated on the same journal.
    pub async fn _compute_available_payment_method_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let results = journals_payment_method_information(recs).await?;
        let JournalsPaymentMethodInformation {
            pay_methods,
            manage_providers,
            method_information_mapping,
            providers_per_code,
        } = results;

        let journal_bank_cash = recs
            .filtered(|journal| {
                Box::pin(async move {
                    let journal_type = journal.get("type").await?;
                    Ok(journal_type == v!("bank") || journal_type == v!("cash") || journal_type == v!("credit"))
                })
            })
            .await?;
        let journal_other = recs.difference(&journal_bank_cash)?;
        journal_other
            .set("available_payment_method_ids", Value::Bool(false))
            .await?;

        // Compute the candidates for each bank/cash journal.
        for journal in journal_bank_cash.iter() {
            // [Command.clear()]
            let mut commands: Vec<Value> = vec![v!([5, 0, 0])];
            let company = journal.recs("company_id").await?;
            let company_key = rec_ids_value_of(&company)?.to_json().to_string();

            // Exclude the 'unique' / 'electronic' values that are already set on the journal.
            let mut protected_provider_ids: HashSet<String> = HashSet::new();
            let mut protected_payment_method_ids: HashSet<String> = HashSet::new();
            for payment_type in ["inbound", "outbound"] {
                let lines = journal.recs(&format!("{payment_type}_payment_method_line_ids")).await?;
                for line in lines.iter() {
                    let payment_method = line.recs("payment_method_id").await?;
                    let payment_method_key = rec_ids_value_of(&payment_method)?.to_json().to_string();
                    if !method_information_mapping.contains_key(&payment_method_key) {
                        continue;
                    }
                    protected_payment_method_ids.insert(payment_method_key.clone());
                    if manage_providers {
                        let mode = method_information_mapping
                            .get(&payment_method_key)
                            .and_then(|values| values.get("mode"))
                            .cloned()
                            .unwrap_or(Value::Bool(false));
                        if mode == v!("electronic") {
                            let provider = line.recs("payment_provider_id").await?;
                            protected_provider_ids.insert(rec_ids_value_of(&provider)?.to_json().to_string());
                        }
                    }
                }
            }

            let origin_id = journal.origin_ids().first().map(Id::to_value);

            for pay_method in pay_methods.iter() {
                // Check the partial domain of the payment method to make sure the type matches the current journal
                let code = pay_method.get("code").await?;
                let available = into_value(
                    journal
                        .call(
                            "_is_payment_method_available",
                            &[code.clone()],
                            &vals! {"complete_domain": false},
                        )
                        .await?,
                );
                if !available.is_truthy() {
                    continue;
                }

                let pay_method_key = rec_ids_value_of(&pay_method)?.to_json().to_string();
                let values = method_information_mapping.get(&pay_method_key);
                let Some(values) = values else { continue };
                let mode = values.get("mode").cloned().unwrap_or(Value::Bool(false));
                let company_journals = values.get("company_journals").and_then(Value::as_object);

                if mode == v!("unique") {
                    // 'unique' are linked to a single journal per company.
                    let linked = company_journals
                        .and_then(|journals| journals.get(&company_key))
                        .and_then(Value::as_slice)
                        .map(<[Value]>::to_vec)
                        .unwrap_or_default();
                    let origin_json = origin_id.as_ref().map(|id| id.to_json().to_string());
                    let already_linked_journal_ids: HashSet<String> = linked
                        .iter()
                        .map(|id| id.to_json().to_string())
                        .filter(|id| origin_json.as_deref() != Some(id.as_str()))
                        .collect();
                    if already_linked_journal_ids.is_empty()
                        && !protected_payment_method_ids.contains(&pay_method_key)
                    {
                        let pay_method_id = pay_method.id()?.as_i64().unwrap_or(0);
                        commands.push(v!([4, pay_method_id, 0])); // Command.link
                    }
                } else if manage_providers && mode == v!("electronic") {
                    // 'electronic' are linked to a single journal per company per provider.
                    let per_code = providers_per_code
                        .get(&company_key)
                        .and_then(Value::as_object)
                        .cloned()
                        .unwrap_or_default();
                    for provider_id in per_code
                        .get(&code.to_string())
                        .and_then(Value::as_slice)
                        .map(<[Value]>::to_vec)
                        .unwrap_or_default()
                    {
                        let provider_key = provider_id.to_json().to_string();
                        let linked = company_journals
                            .and_then(|journals| journals.get(&provider_key))
                            .and_then(Value::as_slice)
                            .map(<[Value]>::to_vec)
                            .unwrap_or_default();
                        let already_linked_journal_ids: HashSet<String> = linked
                            .iter()
                            .map(|id| id.to_json().to_string())
                            .collect();
                        let origin_json = origin_id.as_ref().map(|id| id.to_json().to_string());
                        let already_linked_journal_ids: HashSet<String> = match origin_json {
                            Some(origin) => already_linked_journal_ids
                                .into_iter()
                                .filter(|id| *id != origin)
                                .collect(),
                            None => already_linked_journal_ids,
                        };
                        if already_linked_journal_ids.is_empty()
                            && !protected_provider_ids.contains(&provider_key)
                        {
                            let pay_method_id = pay_method.id()?.as_i64().unwrap_or(0);
                            commands.push(v!([4, pay_method_id, 0])); // Command.link
                        }
                    }
                } else if mode == v!("multi") {
                    // 'multi' are unlimited.
                    let pay_method_id = pay_method.id()?.as_i64().unwrap_or(0);
                    commands.push(v!([4, pay_method_id, 0])); // Command.link
                }
            }

            journal
                .set("available_payment_method_ids", Value::from_vec(commands))
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_payment_method_line_ids_multiplicity(self)` (account_journal.py:626),
    /// `@api.constrains('inbound_payment_method_line_ids',
    /// 'outbound_payment_method_line_ids')`: check and ensure that the payment
    /// method lines multiplicity is respected.
    pub async fn _check_payment_method_line_ids_multiplicity(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let results = journals_payment_method_information(recs).await?;
        let JournalsPaymentMethodInformation {
            pay_methods,
            manage_providers,
            method_information_mapping,
            providers_per_code,
        } = results;

        let mut failing_unicity_payment_methods = recs.model("account.payment.method");
        for journal in recs.iter() {
            let company = journal.recs("company_id").await?;
            let company_key = rec_ids_value_of(&company)?.to_json().to_string();

            // Exclude the 'unique' / 'electronic' values that are already set on the journal.
            let mut protected_provider_ids: HashSet<String> = HashSet::new();
            let mut protected_payment_method_ids: HashSet<String> = HashSet::new();
            for payment_type in ["inbound", "outbound"] {
                let lines = journal.recs(&format!("{payment_type}_payment_method_line_ids")).await?;

                // Ensure you don't have the same payment_method/name combination twice on the same journal.
                let mut counter: HashMap<String, i64> = HashMap::new();
                for line in lines.iter() {
                    let payment_method = line.recs("payment_method_id").await?;
                    let payment_method_key = rec_ids_value_of(&payment_method)?.to_json().to_string();
                    let mode = method_information_mapping
                        .get(&payment_method_key)
                        .and_then(|values| values.get("mode"))
                        .cloned()
                        .unwrap_or(Value::Bool(false));
                    if mode != v!("electronic") && mode != v!("unique") {
                        continue;
                    }

                    let name = line.get("name").await?;
                    let key = v!([Value::Str(payment_method_key.clone()), name.clone()])
                        .to_json()
                        .to_string();
                    let count = counter.entry(key).or_insert(0);
                    *count += 1;
                    if *count > 1 {
                        return Err(OdooError::validation(format!(
                            "You can't have two payment method lines of the same payment type ({payment_type}) \
                             and with the same name ({}) on a single journal.",
                            name.to_string(),
                        )));
                    }
                }

                for line in lines.iter() {
                    let payment_method = line.recs("payment_method_id").await?;
                    let payment_method_key = rec_ids_value_of(&payment_method)?.to_json().to_string();
                    if !method_information_mapping.contains_key(&payment_method_key) {
                        continue;
                    }
                    protected_payment_method_ids.insert(payment_method_key.clone());
                    if manage_providers {
                        let mode = method_information_mapping
                            .get(&payment_method_key)
                            .and_then(|values| values.get("mode"))
                            .cloned()
                            .unwrap_or(Value::Bool(false));
                        if mode == v!("electronic") {
                            let provider = line.recs("payment_provider_id").await?;
                            protected_provider_ids.insert(rec_ids_value_of(&provider)?.to_json().to_string());
                        }
                    }
                }
            }

            for pay_method in pay_methods.iter() {
                let pay_method_key = rec_ids_value_of(&pay_method)?.to_json().to_string();
                let Some(values) = method_information_mapping.get(&pay_method_key) else {
                    continue;
                };
                let mode = values.get("mode").cloned().unwrap_or(Value::Bool(false));
                let company_journals = values.get("company_journals").and_then(Value::as_object);

                if mode == v!("unique") {
                    // 'unique' are linked to a single journal per company.
                    let already_linked_journal_ids = company_journals
                        .and_then(|journals| journals.get(&company_key))
                        .and_then(Value::as_slice)
                        .map(<[Value]>::to_vec)
                        .unwrap_or_default();
                    if already_linked_journal_ids.len() > 1 {
                        failing_unicity_payment_methods = failing_unicity_payment_methods.union_one(&pay_method)?;
                    }
                } else if manage_providers && mode == v!("electronic") {
                    // 'electronic' are linked to a single journal per company per provider.
                    let code = pay_method.get("code").await?;
                    let per_code = providers_per_code
                        .get(&company_key)
                        .and_then(Value::as_object)
                        .cloned()
                        .unwrap_or_default();
                    for provider_id in per_code
                        .get(&code.to_string())
                        .and_then(Value::as_slice)
                        .map(<[Value]>::to_vec)
                        .unwrap_or_default()
                    {
                        let already_linked_journal_ids = company_journals
                            .and_then(|journals| journals.get(&provider_id.to_json().to_string()))
                            .and_then(Value::as_slice)
                            .map(<[Value]>::to_vec)
                            .unwrap_or_default();
                        if already_linked_journal_ids.len() > 1 {
                            failing_unicity_payment_methods = failing_unicity_payment_methods.union_one(&pay_method)?;
                        }
                    }
                }
            }
        }

        if !failing_unicity_payment_methods.is_empty() {
            let display_names = failing_unicity_payment_methods
                .mapped("display_name")
                .await?
                .iter()
                .map(Value::to_string)
                .collect::<Vec<_>>()
                .join(", ");
            return Err(OdooError::validation(format!(
                "Some payment methods supposed to be unique already exists somewhere else.\n({display_names})",
            )));
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_assign_outstanding_account_to_payment_method_lines(self,
    /// payment_type, payment_method_codes=None, chart_template=None)`
    /// (account_journal.py:1090): link bank journal payment method lines to
    /// their corresponding outstanding account for the specified chart
    /// template.
    ///
    /// :param payment_type: Payment direction, either ``'inbound'`` or ``'outbound'``.
    /// :param payment_method_codes: Optional list of payment method codes used to restrict
    ///     the payment method lines that are updated.
    /// :param chart_template: Chart template used to select the relevant bank journals
    ///     and determine the outstanding account.
    pub async fn _assign_outstanding_account_to_payment_method_lines(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let payment_type: String = p.get("payment_type", String::new())?;
        let payment_method_codes: Option<Vec<String>> = p.opt("payment_method_codes")?;
        let chart_template: Value = p.get("chart_template", Value::Bool(false))?;
        p.done()?;
        let bank_journals = recs
            .filtered(|journal| {
                let chart_template = chart_template.clone();
                Box::pin(async move {
                    let journal_type = journal.get("type").await?;
                    let company = journal.recs("company_id").await?;
                    let journal_chart_template = if company.is_empty() {
                        Value::Bool(false)
                    } else {
                        company.get("chart_template").await?
                    };
                    Ok(journal_type == v!("bank") && journal_chart_template.py_eq(&chart_template))
                })
            })
            .await?;
        if bank_journals.is_empty() {
            return Ok(Ret::None);
        }

        // bank_journals[f"{payment_type}_payment_method_line_ids"]
        let mut lines_to_update = bank_journals.recs(&format!("{payment_type}_payment_method_line_ids")).await?;
        if let Some(payment_method_codes) = &payment_method_codes {
            lines_to_update = lines_to_update
                .filtered(|line| {
                    let codes = payment_method_codes.clone();
                    Box::pin(async move {
                        let payment_method = line.recs("payment_method_id").await?;
                        let code = if payment_method.is_empty() {
                            Value::Bool(false)
                        } else {
                            payment_method.get("code").await?
                        };
                        Ok(code
                            .as_str()
                            .map(|code| codes.iter().any(|c| c == code))
                            .unwrap_or(false))
                    })
                })
                .await?;
        }
        if lines_to_update.is_empty() {
            return Ok(Ret::None);
        }

        let account_xmlid = if payment_type == "inbound" {
            "account_journal_payment_debit_account_id"
        } else {
            "account_journal_payment_credit_account_id"
        };
        let companies = lines_to_update.recs("company_id").await?;
        let mut account_company_map: Vec<(Value, Value)> = Vec::new();
        for company in companies.iter() {
            let company_value = rec_ids_value_of(&company)?;
            let chart_template_recs = recs.model("account.chart.template").with_company(&company).await?;
            // `.ref(account_xmlid, raise_if_not_found=False)`
            let account = match chart_template_recs.env().ref_(account_xmlid, false).await? {
                Some(account) => rec_ids_value_of(&account)?,
                None => Value::Bool(false),
            };
            account_company_map.push((company_value, account));
        }
        let lines_by_company = lines_to_update.grouped_field("company_id").await?;
        for (_key_json, (company_value, lines)) in lines_by_company {
            let account = account_company_map
                .iter()
                .find(|(key, _)| key.py_eq(&company_value))
                .map(|(_, account)| account.clone())
                .unwrap_or(Value::Bool(false));
            if account.is_truthy() {
                // lines.payment_account_id = account
                let account_id = account.as_i64().map(Value::Int).unwrap_or(Value::Bool(false));
                lines.set("payment_account_id", account_id).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_available_payment_method_lines(self, payment_type)` (account_journal.py:1245):
    /// this getter is here to allow filtering the payment method lines if
    /// needed in other modules. It does NOT serve as a general getter to get
    /// the lines.
    ///
    /// For example, it'll be extended to filter out lines from inactive payment
    /// providers in the payment module.
    /// :param payment_type: either inbound or outbound, used to know which lines to return
    /// :return: Either the inbound or outbound payment method lines
    pub async fn _get_available_payment_method_lines(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let payment_type: String = p.get("payment_type", String::new())?;
        p.done()?;
        if recs.is_empty() {
            return Ok(Ret::Records(recs.model("account.payment.method.line")));
        }
        recs.ensure_one()?;
        if payment_type == "inbound" {
            Ok(Ret::Records(recs.recs("inbound_payment_method_line_ids").await?))
        } else {
            Ok(Ret::Records(recs.recs("outbound_payment_method_line_ids").await?))
        }
    }
}

method! {
    /// `_is_payment_method_available(self, payment_method_code,
    /// complete_domain=True)` (account_journal.py:1262): check if the payment
    /// method is available on this journal.
    pub async fn _is_payment_method_available(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let payment_method_code: String = p.get("payment_method_code", String::new())?;
        let complete_domain: bool = p.get("complete_domain", true)?;
        p.done()?;
        recs.ensure_one()?;
        let method_domain = into_value(
            recs
                .model("account.payment.method")
                .call(
                    "_get_payment_method_domain",
                    &[],
                    &vals! {
                        "code": payment_method_code,
                        "with_country": complete_domain,
                        "with_currency": complete_domain,
                    },
                )
                .await?,
        );
        let domain = Domain::new(&method_domain)?;
        Ok(Ret::Records(recs.filtered_domain(&domain).await?))
    }
}
