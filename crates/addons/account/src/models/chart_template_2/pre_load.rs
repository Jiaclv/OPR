//! Port of the data pre-processing of `AccountChartTemplate`
//! (`odoo/addons/account/models/chart_template.py` lines 302-605):
//! `_pre_reload_data` and `_pre_load_data`.

use std::collections::HashSet;

use odoo::prelude::*;
use odoo_orm::domains::Domain;
use odoo_orm::fields::FieldType;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_tools::float_utils::float_compare;

use super::{
    call_value, data_records_mut, into_value, is_command_code, rec_ids_value, recs_of_value,
    record_values_mut,
};

/// The unique-tax-name key of `_pre_reload_data`
/// (chart_template.py:361): `(name, type_tax_use, tax_scope, company_id)`.
type TaxKey = (Value, Value, Value, Value);

method! {
    /// `_pre_reload_data(self, company, template_data, data, force_create=True, force_update=False)`
    /// (chart_template.py:302).
    ///
    /// Pre-process the data in case of reloading the chart of accounts.
    ///
    /// When we reload the chart of accounts, we only want to update fields
    /// that are main configuration, like:
    /// - tax tags
    ///
    /// The Python method mutates the ``data`` dict of its caller in place and
    /// returns nothing; a dynamic call cannot mutate the caller's value, so
    /// the port returns the pre-processed data (see the status file).
    pub async fn _pre_reload_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let company_value: Value = p.get("company", Value::Null)?;
        let template_data_value: Value = p.get("template_data", Value::Null)?;
        let data_value: Value = p.get("data", Value::Null)?;
        let force_create: bool = p.get("force_create", true)?;
        let force_update: bool = p.get("force_update", false)?;
        p.done()?;
        let template_data = template_data_value.as_object().cloned().unwrap_or_default();
        let mut data = data_value
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("data must be a dict of model data"))?;
        let company = recs_of_value(&company_value, recs, "res.company");
        pre_reload_data_body(recs, &company, &template_data, &mut data, force_create, force_update).await?;
        Ok(Ret::Value(Value::Object(data)))
    }
}

/// The body of `_pre_reload_data` (chart_template.py:302-518).
async fn pre_reload_data_body(
    recs: &Records,
    company: &Records,
    template_data: &Object,
    data: &mut Object,
    force_create: bool,
    force_update: bool,
) -> OdooResult<()> {
    // `if not force_update: data.pop('account.reconcile.model', None)`
    if !force_update {
        data.shift_remove("account.reconcile.model");
    }
    // `if 'res.company' in data and not force_update:` — only the
    // `anglo_saxon_accounting` of the company is kept
    if data.contains_key("res.company") && !force_update {
        let company_id = company_key(company)?;
        let company_data = record_values_mut(data, "res.company", &company_id)?;
        company_data.clear();
        // `setdefault('anglo_saxon_accounting', company.anglo_saxon_accounting)`
        if !company_data.contains_key("anglo_saxon_accounting") {
            let anglo_saxon = company.get("anglo_saxon_accounting").await?;
            company_data.insert("anglo_saxon_accounting".into(), anglo_saxon);
        }
    }

    // The journals: an existing xml_id keeps its template only when it has no
    // `type`; a new one is matched by code or by name and its xml_id is
    // pointed at the existing journal
    let journal_entries: Vec<(String, Object)> = data
        .get("account.journal")
        .and_then(Value::as_object)
        .map(|records| {
            records
                .iter()
                .map(|(xmlid, values)| (xmlid.clone(), values.as_object().cloned().unwrap_or_default()))
                .collect()
        })
        .unwrap_or_default();
    for (xmlid, journal_data) in &journal_entries {
        // `if self.ref(xmlid, raise_if_not_found=False):`
        let existing = call_value(recs, "ref", &[v!(xmlid.as_str()), v!(false)], &Object::new()).await?;
        if existing.is_truthy() {
            if journal_data.contains_key("type") {
                if let Some(records) = data.get_mut("account.journal").and_then(Value::as_object_mut) {
                    records.shift_remove(xmlid);
                }
            }
            continue;
        }
        let lang = untranslatable_target_language(recs, company).await?;
        let translated_code = call_value(
            recs,
            "_get_field_translation",
            &[Value::Object(journal_data.clone()), v!("code"), v!(lang.as_str())],
            &Object::new(),
        )
        .await?;
        let mut journal: Option<Records> = None;
        if journal_data.contains_key("code") {
            // `journal_code = translated_code or journal_data['code']`
            let journal_code = if translated_code.is_truthy() {
                translated_code.clone()
            } else {
                journal_data.get("code").cloned().unwrap_or(Value::Bool(false))
            };
            let journal_model = recs.env().model("account.journal").with_context(vals! {"active_test": false});
            let mut leaves = check_company_domain_of(recs, "account.journal", company).await?;
            leaves.push(v!(["code", "=", journal_code]));
            journal = Some(journal_model.search(&Value::from_vec(leaves), 0, None, None).await?);
        }
        // Try to match by journal name to avoid conflict in the unique
        // constraint on the mail alias
        let translated_name = call_value(
            recs,
            "_get_field_translation",
            &[Value::Object(journal_data.clone()), v!("name"), v!(lang.as_str())],
            &Object::new(),
        )
        .await?;
        if journal.as_ref().map(Records::is_empty).unwrap_or(true)
            && journal_data.contains_key("name")
            && journal_data.contains_key("type")
        {
            let journal_model = recs.env().model("account.journal").with_context(vals! {"active_test": false});
            let mut leaves = check_company_domain_of(recs, "account.journal", company).await?;
            leaves.push(v!(["type", "=", journal_data.get("type").cloned().unwrap_or(Value::Bool(false))]));
            leaves.push(v!([
                "name",
                "in",
                v!([journal_data.get("name").cloned().unwrap_or(Value::Bool(false)), translated_name])
            ]));
            journal = Some(journal_model.search(&Value::from_vec(leaves), 0, Some(1), None).await?);
        }
        if journal.as_ref().map(|journal| !journal.is_empty()).unwrap_or(false) {
            if journal_data.contains_key("type") {
                if let Some(records) = data.get_mut("account.journal").and_then(Value::as_object_mut) {
                    records.shift_remove(xmlid);
                }
            }
            let journal = journal.expect("journal checked above");
            let update = vals! {
                "xml_id": company_xmlid_value(recs, xmlid, Some(company)).await?,
                "record": rec_ids_value(&journal)?,
                "noupdate": v!(true),
            };
            recs.model("ir.model.data").call("_update_xmlids", &[v!([update])], &Object::new()).await?;
        }
    }

    let (current_taxes, xmlid2tax) = records_and_xmlid_mapping(recs, company, "account.tax").await?;
    let (_current_fiscal_positions, xmlid2fiscal_position) =
        records_and_xmlid_mapping(recs, company, "account.fiscal.position").await?;
    let (_current_tax_groups, xmlid2tax_group) =
        records_and_xmlid_mapping(recs, company, "account.tax.group").await?;
    let (_current_accounts, xmlid2account) =
        records_and_xmlid_mapping(recs, company, "account.account").await?;

    // `unique_tax_name_keys = set(current_taxes.mapped(unique_tax_name_key))`
    let mut unique_tax_name_keys: Vec<TaxKey> = Vec::new();
    for tax in current_taxes.iter() {
        let key = unique_tax_name_key(&tax).await?;
        if !unique_tax_name_keys.iter().any(|existing| tax_keys_eq(existing, &key)) {
            unique_tax_name_keys.push(key);
        }
    }

    let mut obsolete_xmlid: HashSet<String> = HashSet::new();
    let mut skip_update: Vec<(String, String)> = Vec::new();
    let model_names: Vec<String> = data.keys().cloned().collect();
    for model_name in &model_names {
        let records_snapshot: Vec<(String, Object)> = data
            .get(model_name)
            .and_then(Value::as_object)
            .map(|records| {
                records
                    .iter()
                    .map(|(xmlid, values)| (xmlid.clone(), values.as_object().cloned().unwrap_or_default()))
                    .collect()
            })
            .unwrap_or_default();
        for (xmlid, values) in &records_snapshot {
            let mut values = values.clone();
            match model_name.as_str() {
                "account.fiscal.position" => {
                    // if xmlid is not in xmlid2fiscal_position and we do not
                    // force create so we will skip_update for that record
                    if !xmlid2fiscal_position.contains_key(xmlid) {
                        if !force_create {
                            skip_update.push((model_name.clone(), xmlid.clone()));
                        }
                        continue;
                    }
                    // Only add accounts mappings containing new records
                    if !force_create {
                        // there can't be new records if we don't create them
                        values.shift_remove("account_ids");
                    }
                    if let Some(old_ids) = values.shift_remove("account_ids").filter(Value::is_truthy) {
                        let mut new_ids: Vec<Value> = Vec::new();
                        if let Some(elements) = old_ids.as_slice() {
                            for element in elements {
                                // `case Command.CREATE, _, {'account_src_id': src_id,
                                //  'account_dest_id': dest_id} if (not ref(src_id) or
                                //  (dest_id and not ref(dest_id)))`
                                let Some((command, _id, Some(values))) = super::command_parts(element) else {
                                    continue;
                                };
                                if command != Command::Create.code() {
                                    continue;
                                }
                                let (Some(src_id), Some(dest_id)) =
                                    (values.get("account_src_id"), values.get("account_dest_id"))
                                else {
                                    continue;
                                };
                                let src_found = call_value(
                                    recs,
                                    "ref",
                                    &[src_id.clone(), v!(false)],
                                    &Object::new(),
                                )
                                .await?
                                .is_truthy();
                                let dest_missing = if dest_id.is_truthy() {
                                    !call_value(
                                        recs,
                                        "ref",
                                        &[dest_id.clone(), v!(false)],
                                        &Object::new(),
                                    )
                                    .await?
                                    .is_truthy()
                                } else {
                                    false
                                };
                                if !src_found || dest_missing {
                                    new_ids.push(element.clone());
                                }
                            }
                        }
                        if !new_ids.is_empty() {
                            values.insert("account_ids".into(), Value::from_vec(new_ids));
                        }
                    }
                }
                "account.tax.group" => {
                    if !xmlid2tax_group.contains_key(xmlid) && !force_create {
                        skip_update.push((model_name.clone(), xmlid.clone()));
                        continue;
                    }
                }
                "account.tax" => {
                    if !xmlid2tax.contains_key(xmlid) && !values.contains_key("name") {
                        skip_update.push((model_name.clone(), xmlid.clone()));
                        super::logger().warning(format!(
                            "Required field missing on non existing record while reloading the CoA for {:?}",
                            xmlid,
                        ));
                    } else if !xmlid2tax.contains_key(xmlid)
                        || (tax_template_changed(
                            require_key_record(&xmlid2tax, xmlid)?,
                            &values,
                        )
                        .await?
                            && !force_update)
                    {
                        if !force_create {
                            skip_update.push((model_name.clone(), xmlid.clone()));
                            continue;
                        }
                        if recs.env().context().get("force_new_tax_active").map(Value::is_truthy).unwrap_or(false) {
                            values.insert("active".into(), v!(true));
                        }
                        let oldtax = if let Some(oldtax) = xmlid2tax.get(xmlid) {
                            obsolete_xmlid.insert(xmlid.clone());
                            oldtax.clone()
                        } else {
                            // `current_taxes.filtered(lambda t: t.name == values.get('name')
                            //  and t.type_tax_use == values.get('type_tax_use')
                            //  and t.tax_scope == values.get('tax_scope', False))`
                            let name = values.get("name").cloned().unwrap_or(Value::Null);
                            let type_tax_use = values.get("type_tax_use").cloned().unwrap_or(Value::Null);
                            let tax_scope = values.get("tax_scope").cloned().unwrap_or(Value::Bool(false));
                            current_taxes
                                .filtered(|t| {
                                    let name = name.clone();
                                    let type_tax_use = type_tax_use.clone();
                                    let tax_scope = tax_scope.clone();
                                    Box::pin(async move {
                                        let name_matches =
                                            super::field_or_false(t, "name").await?.py_eq(&name);
                                        let type_matches =
                                            super::field_or_false(t, "type_tax_use").await?.py_eq(&type_tax_use);
                                        let scope_matches =
                                            super::field_or_false(t, "tax_scope").await?.py_eq(&tax_scope);
                                        Ok(name_matches && type_matches && scope_matches)
                                    })
                                })
                                .await?
                        };
                        // `uniq_key = unique_tax_name_key(oldtax[0] if len(oldtax) > 1 else oldtax)`
                        let uniq_key = if oldtax.len() > 1 {
                            unique_tax_name_key(&oldtax.slice(0, Some(1))).await?
                        } else {
                            unique_tax_name_key(&oldtax).await?
                        };
                        // `matching_names = len(list(filter(lambda t:
                        //  re.match(fr"^(?:\[old\d*\] |){uniq_key[0]}$", t[0])
                        //  and t[1:] == uniq_key[1:], unique_tax_name_keys)))`
                        let matching_names = count_matching_names(&unique_tax_name_keys, &uniq_key)?;
                        for (index, tax_to_rename) in oldtax.iter().enumerate() {
                            let rename_idx = index as i64 + matching_names;
                            if rename_idx != 0 {
                                // `tax_to_rename.name = f"[old{rename_idx - 1 if rename_idx > 1 else ''}] {tax_to_rename.name}"`
                                let old_marker =
                                    if rename_idx > 1 { format!("old{}", rename_idx - 1) } else { String::new() };
                                let name = tax_to_rename.get("name").await?.to_string();
                                tax_to_rename
                                    .set("name", Value::from(format!("[{old_marker}] {name}")))
                                    .await?;
                            }
                        }
                    } else {
                        // taxes will always be (re)linked to fiscal positions
                        // (unless the fp doesn't exist and won't be created)
                        let fiscal_position_ids = values.shift_remove("fiscal_position_ids");
                        let original_tax_ids = values.shift_remove("original_tax_ids");
                        let repartition_lines = values.shift_remove("repartition_line_ids");
                        if !force_update {
                            values.clear();
                        }
                        if let Some(fiscal_position_ids) =
                            fiscal_position_ids.filter(|value| value.is_truthy())
                        {
                            let Some(fiscal_position_ids) = fiscal_position_ids.as_str() else {
                                return Err(OdooError::internal("fiscal_position_ids must be a string"));
                            };
                            let link_commands: Vec<Value> = fiscal_position_ids
                                .split(',')
                                .filter(|xml_id| force_create || xmlid2fiscal_position.contains_key(*xml_id))
                                .map(|xml_id| v!([4, xml_id, 0])) // Command.link(xml_id)
                                .collect();
                            if !link_commands.is_empty() {
                                values.insert("fiscal_position_ids".into(), Value::from_vec(link_commands));
                            }
                        }
                        // Only add tax mappings containing new taxes
                        if force_create {
                            if let Some(original_tax_ids) =
                                original_tax_ids.filter(|value| value.is_truthy())
                            {
                                let Some(original_tax_ids) = original_tax_ids.as_str() else {
                                    return Err(OdooError::internal("original_tax_ids must be a string"));
                                };
                                let new_taxes: Vec<&str> = original_tax_ids
                                    .split(',')
                                    .filter(|xml_id| !xmlid2tax.contains_key(*xml_id))
                                    .collect();
                                if !new_taxes.is_empty() {
                                    let link_commands: Vec<Value> =
                                        new_taxes.iter().map(|xml_id| v!([4, *xml_id, 0])).collect();
                                    values
                                        .insert("original_tax_ids".into(), Value::from_vec(link_commands));
                                }
                            }
                        }
                        if let Some(repartition_lines) = repartition_lines.filter(|v| v.is_truthy()) {
                            values.insert("repartition_line_ids".into(), repartition_lines.clone());
                            if let Some(elements) = repartition_lines.as_slice() {
                                let mut new_elements: Vec<Value> = elements.to_vec();
                                for element in &mut new_elements {
                                    // `case int() as command, _, {'tag_ids': tags} as
                                    //  repartition_line_values if command in tuple(Command)`
                                    let Some((command, _id, Some(line_values))) =
                                        super::command_parts(element)
                                    else {
                                        continue;
                                    };
                                    if !is_command_code(command) {
                                        continue;
                                    }
                                    // `repartition_line_values.clear();
                                    //  repartition_line_values['tag_ids'] = tags or [Command.clear()]`
                                    let tag_ids = line_values.get("tag_ids");
                                    let mut cleared = Object::new();
                                    cleared.insert(
                                        "tag_ids".into(),
                                        match tag_ids {
                                            Some(tags) if tags.is_truthy() => tags.clone(),
                                            _ => v!([v!([5, 0, 0])]), // [Command.clear()]
                                        },
                                    );
                                    replace_command_values(element, cleared);
                                }
                                values
                                    .insert("repartition_line_ids".into(), Value::from_vec(new_elements));
                            }
                        }
                    }
                }
                "account.account" => {
                    // Point or create xmlid to existing record to avoid
                    // duplicate code
                    let mut account = xmlid2account.get(xmlid).cloned();
                    if values.contains_key("code") {
                        // Inactive accounts are typically parents — skip
                        // padding to avoid code collisions
                        let code_digits = template_data
                            .get("code_digits")
                            .and_then(Value::to_i64)
                            .unwrap_or(6);
                        let active = values.get("active").map(Value::is_truthy).unwrap_or(true);
                        let code = values.get("code").cloned().unwrap_or(Value::Bool(false));
                        let normalized_code = if active {
                            // `f'{values["code"]:<0{int(template_data.get("code_digits", 6))}}'`
                            Value::from(format!("{:<0width$}", code.to_string(), width = code_digits as usize))
                        } else {
                            code.clone()
                        };
                        let code_kept = match &account {
                            Some(account) if !account.is_empty() => {
                                let account_code = super::field_or_false(account, "code").await?;
                                account_code.is_truthy() && code_matches_padding(&code, &account_code)?
                            }
                            _ => false,
                        };
                        if !code_kept {
                            let account_model = recs
                                .env()
                                .model("account.account")
                                .with_context(vals! {"active_test": false});
                            let company_domain = check_company_domain_of(recs, "account.account", company).await?;
                            let domain = Domain::new(&Value::from_vec(company_domain))?;
                            let query = account_model._search(&domain, 0, None, None, true, false).await?;
                            // `account_code = self.with_company(company)
                            //  .env['account.account']._field_to_sql('account_account', 'code', query)`
                            let with_company = recs.with_company(company).await?;
                            let account_code = with_company
                                .env()
                                .model("account.account")
                                ._field_to_sql("account_account", "code", Some(&query))
                                .await?;
                            query.add_where(odoo_tools::sql::SQL::format(
                                "%s SIMILAR TO %s",
                                [account_code.into(), format!("{}0*", code.to_string()).as_str().into()],
                            )?)?;
                            let ids = query.get_result_ids().await?;
                            let accounts = recs.env().model("account.account").browse(ids);
                            // `existing_account = accounts.sorted(key=lambda x:
                            //  x.code != normalized_code)[0] if accounts else None`
                            let mut existing_account: Option<Records> = None;
                            if !accounts.is_empty() {
                                let sorted = accounts
                                    .sorted_by(
                                        |account| {
                                            let normalized_code = normalized_code.clone();
                                            async move {
                                                let account_code =
                                                    super::field_or_false(&account, "code").await?;
                                                Ok(Value::from(!account_code.py_eq(&normalized_code)))
                                            }
                                        },
                                        false,
                                    )
                                    .await?;
                                existing_account = Some(sorted.slice(0, Some(1)));
                            }
                            if let Some(existing_account) = existing_account {
                                let update = vals! {
                                    "xml_id": company_xmlid_value(recs, xmlid, Some(company)).await?,
                                    "record": rec_ids_value(&existing_account)?,
                                    "noupdate": v!(true),
                                };
                                recs
                                    .model("ir.model.data")
                                    .call("_update_xmlids", &[v!([update])], &Object::new())
                                    .await?;
                                account = Some(existing_account);
                            }
                        }
                    }
                    // Prevents overriding user setting & raising a partial
                    // reconcile error.
                    let has_account = account.as_ref().map(|account| !account.is_empty()).unwrap_or(false);
                    if has_account {
                        values.shift_remove("reconcile");
                    }
                    // on existing accounts, only tag_ids are to be updated
                    // using default data
                    if has_account && values.contains_key("tag_ids") {
                        let mut tag_only = Object::new();
                        tag_only.insert("tag_ids".into(), values.get("tag_ids").cloned().unwrap_or(Value::Bool(false)));
                        values = tag_only;
                    } else if (has_account && !force_update) || (!has_account && !force_create) {
                        skip_update.push((model_name.clone(), xmlid.clone()));
                    }
                }
                _ => {}
            }
            // write the processed values back (the Python dict is mutated in
            // place; a `continue` above left the stored values untouched)
            if let Ok(records) = data_records_mut(data, model_name) {
                records.insert(xmlid.clone(), Value::Object(values));
            }
        }
    }

    // `for skip_model, skip_xmlid in skip_update: data[skip_model].pop(skip_xmlid, None)`
    for (skip_model, skip_xmlid) in &skip_update {
        if let Some(records) = data.get_mut(skip_model).and_then(Value::as_object_mut) {
            records.shift_remove(skip_xmlid);
        }
    }

    if !obsolete_xmlid.is_empty() {
        let names: Vec<Value> = obsolete_xmlid
            .iter()
            .map(|xmlid| {
                let company_id = company_key(company)?;
                Ok(Value::from(format!("{company_id}_{xmlid}")))
            })
            .collect::<OdooResult<Vec<_>>>()?;
        let domain = v!([
            v!(["name", "in", Value::from_vec(names)]),
            v!(["module", "=", "account"]),
        ]);
        let imd = recs.env().model("ir.model.data").search(&domain, 0, None, None).await?;
        imd.unlink().await?;
    }

    // the x2many values: an existing record's lines turn the `create`
    // commands of the template into `update` commands
    let model_names: Vec<String> = data.keys().cloned().collect();
    for model_name in &model_names {
        // `self.env[model_name]._fields` — an unknown model is the `KeyError`
        // of the Python source
        let model_class = recs.env().try_model(model_name)?;
        let model_fields = &model_class.class().fields;
        let records_snapshot: Vec<(String, Object)> = data
            .get(model_name)
            .and_then(Value::as_object)
            .map(|records| {
                records
                    .iter()
                    .map(|(xmlid, values)| (xmlid.clone(), values.as_object().cloned().unwrap_or_default()))
                    .collect()
            })
            .unwrap_or_default();
        for (xmlid, values) in &records_snapshot {
            let mut values = values.clone();
            let x2manyfields: Vec<String> = values
                .keys()
                .filter(|fname| {
                    model_fields
                        .get(*fname)
                        .map(|field| matches!(field.ty, FieldType::One2many | FieldType::Many2many))
                        .unwrap_or(false)
                        && matches!(values.get(*fname), Some(Value::Array(_)) | Some(Value::Tuple(_)))
                })
                .cloned()
                .collect();
            if x2manyfields.is_empty() {
                continue;
            }
            // `rec = self.env[model_name].browse(xmlid).exists() if
            //  isinstance(xmlid, int) else self.ref(xmlid, raise_if_not_found=False)`
            let rec = match xmlid.parse::<i64>() {
                Ok(id) => {
                    let record = recs.env().model(model_name).browse(vec![Id::Db(id)]);
                    record.exists().await?
                }
                Err(_) => {
                    let found = call_value(recs, "ref", &[v!(xmlid.as_str()), v!(false)], &Object::new()).await?;
                    super::recs_of_value(&found, recs, model_name)
                }
            };
            if rec.is_empty() {
                continue;
            }
            for fname in &x2manyfields {
                let Some(commands) = values.get(fname).and_then(Value::as_slice).map(<[Value]>::to_vec) else {
                    continue;
                };
                // `zip(rec[fname], values[fname])` — the lines of the record
                // (the union of the x2many), paired with the commands
                let lines = rec.mapped_recs(fname).await?;
                let line_ids: Vec<Value> = lines
                    .ids()
                    .iter()
                    .map(|id| id.to_value())
                    .collect();
                let mut new_commands: Vec<Value> = commands.clone();
                for (i, (line_id, command)) in line_ids.iter().zip(commands.iter()).enumerate() {
                    // `if command == Command.CREATE: values[fname][i] =
                    //  Command.update(line.id, vals)`
                    let Some((code, _id, Some(command_values))) = super::command_parts(command) else {
                        continue;
                    };
                    if code != Command::Create.code() {
                        continue;
                    }
                    new_commands[i] = Value::from_vec(vec![
                        v!(1), // Command.update
                        line_id.clone(),
                        Value::Object(command_values.clone()),
                    ]);
                }
                values.insert(fname.clone(), Value::from_vec(new_commands));
            }
            if let Ok(records) = data_records_mut(data, model_name) {
                records.insert(xmlid.clone(), Value::Object(values));
            }
        }
    }
    Ok(())
}

method! {
    /// `_pre_load_data(self, template_code, company, template_data, data)`
    /// (chart_template.py:520).
    ///
    /// Pre-process the data and preload some values.
    ///
    /// Some of the data needs special pre_process before being fed to the
    /// database. e.g. the account codes' width must be standardized to the
    /// code_digits applied. The fiscal country code must be put in place
    /// before taxes are generated.
    pub async fn _pre_load_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let template_code: String = p.get("template_code", String::new())?;
        let company_value: Value = p.get("company", Value::Null)?;
        let template_data_value: Value = p.get("template_data", Value::Null)?;
        let data_value: Value = p.get("data", Value::Null)?;
        p.done()?;
        let mut template_data = template_data_value.as_object().cloned().unwrap_or_default();
        let mut data = data_value
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("data must be a dict of model data"))?;
        let company = recs_of_value(&company_value, recs, "res.company");

        if !company.is_empty() && company.recs("parent_id").await?.len() > 0 {
            // Branches follow the fiscal country of their parent, not the one
            // of the template
            // `data.get('res.company', {}).get(company.id, {}).pop('account_fiscal_country_id', None)`
            let company_id = company_key(&company)?;
            if let Ok(company_data) = record_values_mut(&mut data, "res.company", &company_id) {
                company_data.shift_remove("account_fiscal_country_id");
            }
        }
        // `if 'account_fiscal_country_id' in data.get('res.company', {}).get(company.id, {})`
        let fiscal_country = if !company.is_empty() {
            let company_id = company_key(&company)?;
            let company_data = data.get("res.company").and_then(Value::as_object);
            let company_data = company_data.and_then(|records| records.get(&company_id)).and_then(Value::as_object);
            match company_data.and_then(|values| values.get("account_fiscal_country_id")) {
                Some(xmlid) => {
                    // `self.ref(...)` with raise
                    let record = call_value(recs, "ref", &[xmlid.clone()], &Object::new()).await?;
                    super::recs_of_value(&record, recs, "res.country")
                }
                None => company.recs("account_fiscal_country_id").await?,
            }
        } else {
            recs.env().model("res.country").browse(())
        };

        // Set the currency to the fiscal country's currency
        let mut vals = Object::new();
        // `if not company.root_id._existing_accounting():`
        let root_id = company.recs("root_id").await?;
        let existing_accounting = into_value(root_id.call("_existing_accounting", &[], &Object::new()).await?);
        if !existing_accounting.is_truthy() {
            let parent = company.recs("parent_id").await?;
            let currency_id = if !parent.is_empty() {
                parent.recs("currency_id").await?
            } else {
                fiscal_country.recs("currency_id").await?
            };
            vals.insert("currency_id".into(), super::id_or_false(&currency_id)?);
        }
        // `if not company.country_id:`
        if !company.get("country_id").await?.is_truthy() {
            vals.insert("country_id".into(), super::id_or_false(&fiscal_country)?);
        }

        if !template_data.is_empty() {
            // Ensure that we write on 'anglo_saxon_accounting' when changing
            // to a CoA that relies on the default of `False`.
            vals.entry("anglo_saxon_accounting".to_string()).or_insert(v!(false));
        }

        // This write method is important because it's overridden and has
        // additional triggers e.g it activates the currency
        company.write(vals).await?;

        // Normalize the code_digits of the accounts
        let code_digits = template_data.get("code_digits").and_then(Value::to_i64).unwrap_or(6);
        let account_entries: Vec<(String, Object)> = data
            .get("account.account")
            .and_then(Value::as_object)
            .map(|records| {
                records
                    .iter()
                    .map(|(xmlid, values)| (xmlid.clone(), values.as_object().cloned().unwrap_or_default()))
                    .collect()
            })
            .unwrap_or_default();
        for (key, account_data) in &account_entries {
            if account_data.contains_key("code") {
                // Inactive accounts are typically parents — skip padding to
                // avoid code collisions
                let active = account_data.get("active").map(Value::is_truthy).unwrap_or(true);
                let code = account_data.get("code").cloned().unwrap_or(Value::Bool(false));
                let padded = if active {
                    Value::from(format!("{:<0width$}", code.to_string(), width = code_digits as usize))
                } else {
                    code
                };
                if let Ok(account_values) = record_values_mut(&mut data, "account.account", key) {
                    account_values.insert("code".into(), padded);
                }
            }
        }

        // `for model in ('account.fiscal.position', 'account.reconcile.model'):
        //  if model in data: data[model] = data.pop(model)` — moves the
        // sections to the end, like the Python dict reassignment
        super::object_move_to_end(&mut data, "account.fiscal.position");
        super::object_move_to_end(&mut data, "account.reconcile.model");

        // Validate template_data keys
        let invalid_template_data_keys: Vec<String> = template_data
            .keys()
            .filter(|key| !super::TEMPLATE_DATA_KEYS.contains(&key.as_str()))
            .cloned()
            .collect();
        if !invalid_template_data_keys.is_empty() {
            if recs.env().context().get("l10n_check_fields_complete").map(Value::is_truthy).unwrap_or(false) {
                let mut sorted = invalid_template_data_keys.clone();
                sorted.sort();
                return Err(OdooError::internal(format!(
                    "Invalid key(s) in template_data: {}. Company-specific settings must go \
                     in the 'res.company' template section.",
                    sorted.join(", ")
                )));
            }
            for key in &invalid_template_data_keys {
                template_data.shift_remove(key);
            }
        }

        // Exclude data of unknown fields present in the template
        if !recs.env().context().get("l10n_check_fields_complete").map(Value::is_truthy).unwrap_or(false) {
            let model_names: Vec<String> = data.keys().cloned().collect();
            for model_name in &model_names {
                let model_class = recs.env().try_model(model_name)?;
                let model_fields = &model_class.class().fields;
                let records_snapshot: Vec<String> = data
                    .get(model_name)
                    .and_then(Value::as_object)
                    .map(|records| records.keys().cloned().collect())
                    .unwrap_or_default();
                for xmlid in &records_snapshot {
                    let Ok(values) = record_values_mut(&mut data, model_name, xmlid) else {
                        continue;
                    };
                    let keys_to_delete: Vec<String> = values
                        .keys()
                        .filter(|key| {
                            if key.as_str() == "__translation_module__" {
                                return false;
                            }
                            let fname = key.split('@').next().unwrap_or(key);
                            !model_fields.contains_key(fname)
                        })
                        .cloned()
                        .collect();
                    for key in &keys_to_delete {
                        values.shift_remove(key);
                    }
                }
            }
        }

        // Translate the untranslatable fields we want to translate anyway
        let untranslatable_model_fields = super::ret_object(
            recs.call("_get_untranslatable_fields_to_translate", &[], &Object::new()).await?,
            "_get_untranslatable_fields_to_translate",
        )?;
        let untranslatable_target_lang_value = call_value(
            recs,
            "_get_untranslatable_fields_target_language",
            &[v!(template_code.as_str()), rec_ids_value(&company)?],
            &Object::new(),
        )
        .await?;
        let untranslatable_target_lang =
            untranslatable_target_lang_value.as_str().unwrap_or_default().to_string();
        let model_names: Vec<String> = data.keys().cloned().collect();
        for model_name in &model_names {
            let Some(untranslatable_fields) =
                untranslatable_model_fields.get(model_name).and_then(Value::as_slice)
            else {
                continue;
            };
            if untranslatable_fields.is_empty() {
                continue;
            }
            let records_snapshot: Vec<String> = data
                .get(model_name)
                .and_then(Value::as_object)
                .map(|records| records.keys().cloned().collect())
                .unwrap_or_default();
            for xmlid in &records_snapshot {
                let Ok(values) = record_values_mut(&mut data, model_name, xmlid) else {
                    continue;
                };
                for field in untranslatable_fields.iter().filter_map(Value::as_str) {
                    if !values.contains_key(field) {
                        continue;
                    }
                    let translation = call_value(
                        recs,
                        "_get_field_translation",
                        &[Value::Object(values.clone()), v!(field), v!(untranslatable_target_lang.as_str())],
                        &Object::new(),
                    )
                    .await?;
                    if translation.is_truthy() {
                        values.insert(field.to_string(), translation);
                    }
                }
            }
        }

        Ok(Ret::Value(Value::Object(data)))
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// The data key of a company (`data['res.company'][company.id]`); an empty
/// company is the `KeyError` of an absent key in the Python source.
fn company_key(company: &Records) -> OdooResult<String> {
    let id = company
        .int_ids()?
        .first()
        .copied()
        .ok_or_else(|| OdooError::internal("KeyError: the company record is empty"))?;
    Ok(id.to_string())
}

/// `xmlid2records[xmlid]` — the `KeyError` of the Python source.
fn require_key_record<'a>(map: &'a std::collections::HashMap<String, Records>, key: &str) -> OdooResult<&'a Records> {
    map.get(key).ok_or_else(|| OdooError::internal(format!("KeyError: {key:?}")))
}

/// `self.env[model]._check_company_domain(company)`, as the domain `Value` the
/// dynamic call carries.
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

/// `_get_untranslatable_fields_target_language(company.chart_template, company)`
/// (chart_template.py:320), the string the helpers take.
async fn untranslatable_target_language(recs: &Records, company: &Records) -> OdooResult<String> {
    let template_code = super::field_or_false(company, "chart_template").await?;
    let lang = call_value(
        recs,
        "_get_untranslatable_fields_target_language",
        &[template_code, rec_ids_value(company)?],
        &Object::new(),
    )
    .await?;
    Ok(lang.as_str().unwrap_or_default().to_string())
}

/// `self.company_xmlid(xmlid, company)`, as the string.
async fn company_xmlid_value(recs: &Records, xmlid: &str, company: Option<&Records>) -> OdooResult<Value> {
    let mut kwargs = Object::new();
    if let Some(company) = company {
        kwargs.insert("company".into(), rec_ids_value(company)?);
    }
    call_value(recs, "company_xmlid", &[v!(xmlid)], &kwargs).await
}

/// `get_records_and_xmlid_mapping(model)` (chart_template.py:345): the current
/// records of one template model of the company, and their xml_ids under
/// module `account` (with the company prefix stripped).
async fn records_and_xmlid_mapping(
    recs: &Records,
    company: &Records,
    model: &str,
) -> OdooResult<(Records, std::collections::HashMap<String, Records>)> {
    let model_recs = recs.env().model(model).with_context(vals! {"active_test": false});
    let company_domain = check_company_domain_of(recs, model, company).await?;
    let current_records = model_recs.search(&Value::from_vec(company_domain), 0, None, None).await?;
    let mut xmlid2records = std::collections::HashMap::new();
    for (id, xml_id) in current_records.get_external_id().await? {
        if !xml_id.starts_with("account.") {
            continue;
        }
        // `xml_id.split('.')[1].split('_', maxsplit=1)[1]` — an xml_id
        // without the company prefix has no `_` separator (Python
        // `IndexError`)
        let after_module = xml_id
            .split('.')
            .nth(1)
            .ok_or_else(|| OdooError::internal(format!("IndexError: {xml_id:?}")))?;
        let key = after_module
            .split_once('_')
            .map(|(_, rest)| rest.to_string())
            .ok_or_else(|| OdooError::internal(format!("IndexError: {after_module:?}")))?;
        xmlid2records.insert(key, recs.env().model(model).browse(vec![id]));
    }
    Ok((current_records, xmlid2records))
}

/// `unique_tax_name_key = lambda t: (t.name, t.type_tax_use, t.tax_scope,
/// t.company_id)` (chart_template.py:361); an empty recordset reads every
/// field as the falsy `False` in Python.
async fn unique_tax_name_key(tax: &Records) -> OdooResult<TaxKey> {
    Ok((
        super::field_or_false(tax, "name").await?,
        super::field_or_false(tax, "type_tax_use").await?,
        super::field_or_false(tax, "tax_scope").await?,
        super::field_or_false(tax, "company_id").await?,
    ))
}

/// Tuple equality of tax keys (`t == other` in Python).
fn tax_keys_eq(a: &TaxKey, b: &TaxKey) -> bool {
    a.0.py_eq(&b.0) && a.1.py_eq(&b.1) && a.2.py_eq(&b.2) && a.3.py_eq(&b.3)
}

/// `matching_names = len(list(filter(lambda t: re.match(fr"^(?:\[old\d*\] |)
/// {uniq_key[0]}$", t[0]) and t[1:] == uniq_key[1:],
/// unique_tax_name_keys)))` (chart_template.py:423).
fn count_matching_names(unique_tax_name_keys: &[TaxKey], uniq_key: &TaxKey) -> OdooResult<i64> {
    let uniq_name = uniq_key.0.as_str().unwrap_or_default();
    let mut count = 0i64;
    for key in unique_tax_name_keys {
        let Some(name) = key.0.as_str() else {
            continue;
        };
        // `re.match(fr"^(?:\[old\d*\] |){uniq_key[0]}$", t[0])` — the
        // `match` anchors at the start, the `$` at the end
        let pattern = format!("^(?:\\[old\\d*\\] |){uniq_name}$");
        let re = regex::Regex::new(&pattern)
            .map_err(|err| OdooError::internal(format!("the tax name is not a valid regex: {err}")))?;
        if re.is_match(name) && key.1.py_eq(&uniq_key.1) && key.2.py_eq(&uniq_key.2) && key.3.py_eq(&uniq_key.3) {
            count += 1;
        }
    }
    Ok(count)
}

/// `tax_template_changed(tax, template)` (chart_template.py:364).
async fn tax_template_changed(tax: &Records, template: &Object) -> OdooResult<bool> {
    // `template_line_ids = [x for x in template.get('repartition_line_ids', [])
    //  if x[0] != Command.CLEAR]`
    let template_line_ids = template
        .get("repartition_line_ids")
        .and_then(Value::as_slice)
        .map(|elements| {
            elements
                .iter()
                .filter(|element| {
                    super::command_parts(element).map(|(command, _, _)| command != Command::Clear.code()).unwrap_or(true)
                })
                .count()
        })
        .unwrap_or(0);
    let amount_type = super::field_or_false(tax, "amount_type").await?;
    let template_amount_type =
        template.get("amount_type").cloned().unwrap_or_else(|| v!("percent"));
    if !amount_type.py_eq(&template_amount_type) {
        return Ok(true);
    }
    // `float_compare(tax.amount, template.get('amount', 0), precision_digits=4) != 0`
    let tax_amount = super::field_or_false(tax, "amount").await?.to_f64().unwrap_or(0.0);
    let template_amount = template.get("amount").and_then(Value::to_f64).unwrap_or(0.0);
    if float_compare(tax_amount, template_amount, Some(4), None)? != 0 {
        return Ok(true);
    }
    // Taxes that don't have repartition lines in their templates get theirs
    // created by default
    let tax_lines = tax.recs("repartition_line_ids").await?.len();
    Ok(template_line_ids != 0 && template_line_ids != tax_lines)
}

/// `re.match(f'^{values["code"]}0*$', account.code)` (chart_template.py:465):
/// the account code is the template code followed by zeros only.
fn code_matches_padding(code: &Value, account_code: &Value) -> OdooResult<bool> {
    let pattern = format!("^{}0*$", code.to_string());
    let re = regex::Regex::new(&pattern)
        .map_err(|err| OdooError::internal(format!("the account code is not a valid regex: {err}")))?;
    Ok(account_code.as_str().map(|code| re.is_match(code)).unwrap_or(false))
}

/// Replace the values part of a command triple in place (the values dict the
/// `match` statement binds and mutates).
fn replace_command_values(element: &mut Value, new_values: Object) {
    if let Some(items) = element.as_array_mut() {
        if items.len() == 3 {
            items[2] = Value::Object(new_values);
        }
    }
}
