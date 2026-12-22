//! The misc methods of `account.move.line` ported by this unit
//! (`odoo/addons/account/models/account_move_line.py` lines 2425-2529): the
//! display-name formatting, the invalid-analytics compute, the copy data, the
//! search-panel domain image and the reconciliation field-value helpers.

use odoo::prelude::*;
use odoo_orm::domains::Domain;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_tools::sql::{SqlArg, SQL};

use super::helpers::{is_invoice, is_purchase_document, is_sale_document, ret_value};

method! {
    /// `_format_aml_name(self, line_name, move_ref, move_name=None)`
    /// (account_move_line.py:2426) — `@api.model`: Format the display of an
    /// account.move.line record. As its very costly to fetch the
    /// account.move.line records, only line_name, move_ref, move_name are
    /// passed as parameters to deal with sql-queries more easily.
    ///
    /// :param line_name:   The name of the account.move.line record.
    /// :param move_ref:    The reference of the account.move record.
    /// :param move_name:   The name of the account.move record.
    /// :return:            The formatted name of the account.move.line record.
    pub async fn _format_aml_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let line_name: Value = p.get("line_name", Value::Null)?;
        let move_ref: Value = p.get("move_ref", Value::Null)?;
        let move_name: Value = p.get("move_name", Value::Null)?;
        p.done()?;
        let mut names: Vec<String> = Vec::new();
        // if move_name and move_name != '/':
        if move_name.is_truthy() && move_name != v!("/") {
            names.push(move_name.to_string());
        }
        // if move_ref and move_ref != '/':
        if move_ref.is_truthy() && move_ref != v!("/") {
            names.push(format!("({})", move_ref.to_string()));
        }
        // if line_name and line_name not in ['/', move_name,
        //         f"{move_ref} - {move_name}", move_ref]:
        // Python compares against the raw values (a `None` never equals a str)
        // and renders the pair with str() in the f-string.
        let line_name = if line_name.is_truthy() { line_name.to_string() } else { String::new() };
        let combined = format!("{} - {}", move_ref.to_string(), move_name.to_string());
        if !line_name.is_empty()
            && line_name != "/"
            && move_name.as_str() != Some(line_name.as_str())
            && combined != line_name
            && move_ref.as_str() != Some(line_name.as_str())
        {
            names.push(line_name);
        }
        // name = ' '.join(names)
        // return name or _('Draft Entry')
        let name = names.join(" ");
        Ok(Ret::Value(Value::from(if name.is_empty() { "Draft Entry".to_string() } else { name })))
    }
}

method! {
    /// `_compute_display_name(self)` (account_move_line.py:2446),
    /// `@api.depends('move_id', 'ref', 'product_id')`.
    pub async fn _compute_display_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for line in recs.iter() {
            // line.display_name = line._format_aml_name(
            //     line.name or line.product_id.display_name, line.ref, line.move_id.name)
            let name = line.get("name").await?;
            let line_name = if name.is_truthy() {
                name
            } else {
                line.recs("product_id").await?.get("display_name").await?
            };
            let display_name = ret_value(
                recs
                    .call(
                        "_format_aml_name",
                        &[line_name, line.get("ref").await?, line.recs("move_id").await?.get("name").await?],
                        &Object::new(),
                    )
                    .await?,
                "_format_aml_name",
            )?;
            line.set("display_name", display_name).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_has_invalid_analytics(self)` (account_move_line.py:2451),
    /// `@api.depends('account_id', 'company_id', 'move_id', 'product_id',
    /// 'display_type', 'analytic_distribution')`.
    pub async fn _compute_has_invalid_analytics(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // SKIPPED_ACCOUNT_TYPES = {'asset_receivable', 'liability_payable', 'asset_cash',
        //                          'liability_credit_card'}
        let skipped_account_types = ["asset_receivable", "liability_payable", "asset_cash", "liability_credit_card"];
        // lines_to_validate = self.filtered(lambda line: (
        //     line.display_type == 'product' and
        //     line.account_id.account_type not in SKIPPED_ACCOUNT_TYPES))
        let lines_to_validate = recs
            .filtered(|line| {
                Box::pin(async move {
                    let account_type = line.recs("account_id").await?.get("account_type").await?.to_string();
                    Ok(line.get("display_type").await? == v!("product")
                        && !skipped_account_types.contains(&account_type.as_str()))
                })
            })
            .await?;
        // (self - lines_to_validate).has_invalid_analytics = False
        recs.difference(&lines_to_validate)?.set("has_invalid_analytics", false).await?;
        for line in lines_to_validate.iter() {
            line.set("has_invalid_analytics", false).await?;
            // try:
            //     business_domain = (
            //         'invoice' if line.move_id.is_sale_document(True)
            //         else 'bill' if line.move_id.is_purchase_document(True)
            //         else 'general')
            //     line.with_context(validate_analytic=True)._validate_distribution(...)
            // except ValidationError:
            //     line.has_invalid_analytics = True
            let move_recs = line.recs("move_id").await?;
            let business_domain = if is_sale_document(&move_recs, true).await? {
                "invoice"
            } else if is_purchase_document(&move_recs, true).await? {
                "bill"
            } else {
                "general"
            };
            let kwargs = vals! {
                "company_id": match line.recs("company_id").await?.ids().first() {
                    Some(id) => id.to_value(),
                    None => Value::Null,
                },
                "product": match line.recs("product_id").await?.ids().first() {
                    Some(id) => id.to_value(),
                    None => Value::Null,
                },
                "account": match line.recs("account_id").await?.ids().first() {
                    Some(id) => id.to_value(),
                    None => Value::Null,
                },
                "business_domain": business_domain,
            };
            let result = line
                .with_context(vals! {"validate_analytic": true})
                .call("_validate_distribution", &[], &kwargs)
                .await;
            match result {
                Ok(_) => {}
                // except ValidationError:
                Err(OdooError::ValidationError(_)) => {
                    line.set("has_invalid_analytics", true).await?;
                }
                Err(error) => return Err(error),
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `copy_data(self, default=None)` (account_move_line.py:2475).
    pub async fn copy_data(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let default: Option<Object> = p.opt("default")?;
        p.done()?;
        // vals_list = super().copy_data(default=default)
        let default_value = match &default {
            Some(default) => Value::Object(default.clone()),
            None => Value::Null,
        };
        let ret = cx.call_super(recs, &[default_value], &Object::new()).await?;
        let vals_list = match ret {
            Ret::Value(Value::Array(items)) => items,
            _ => return Err(OdooError::internal("copy_data did not return a list of dicts")),
        };
        // for line, vals in zip(self, vals_list):
        let mut vals_list = vals_list;
        for (line, vals) in recs.iter().zip(vals_list.iter_mut()) {
            let vals = match vals {
                Value::Object(vals) => vals,
                // Python `del vals['name']` on the None placeholders would
                // raise as well
                Value::Null => continue,
                other => {
                    return Err(OdooError::internal(format!(
                        "copy_data must return dicts, got {}",
                        other.py_repr()
                    )));
                }
            };
            let display_type = line.get("display_type").await?;
            let move_recs = line.recs("move_id").await?;
            // Don't copy the name of a payment term line.
            // if line.display_type == 'payment_term' and line.move_id.is_invoice(True):
            if display_type == v!("payment_term") && is_invoice(&move_recs, true).await? {
                vals.shift_remove("name");
            }
            // Don't copy restricted fields of notes
            // if line.display_type in ('line_section', 'line_subsection', 'line_note'):
            if display_type == v!("line_section")
                || display_type == v!("line_subsection")
                || display_type == v!("line_note")
            {
                vals.shift_remove("balance");
                vals.shift_remove("account_id");
            }
            // Will be recomputed from the price_unit
            // if line.display_type == 'product' and line.move_id.is_invoice(True):
            if display_type == v!("product") && is_invoice(&move_recs, true).await? {
                vals.shift_remove("balance");
            }
            // if self.env.context.get('include_business_fields'):
            //     line._copy_data_extend_business_fields(vals)
            // `_copy_data_extend_business_fields` (account_move_line.py:4193,
            // unit account-mdl-account_move_line_3) mutates the vals dict in
            // place in Python; a dynamic call passes values by copy, so the
            // port reads the extended dict back (the callee must return it —
            // see the status file).
            if recs.env().context().get("include_business_fields").is_some_and(Value::is_truthy) {
                let ret = line
                    .call(
                        "_copy_data_extend_business_fields",
                        &[Value::Object(vals.clone())],
                        &Object::new(),
                    )
                    .await?;
                if let Ret::Value(Value::Object(updated)) = ret {
                    *vals = updated;
                }
            }
        }
        Ok(Ret::Value(Value::Array(vals_list)))
    }
}

method! {
    /// `_search_panel_domain_image(self, field_name, domain, set_count=False,
    /// limit=None)` (account_move_line.py:2493): Override in order to not read
    /// the complete move line table and use the index instead.
    pub async fn _search_panel_domain_image(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field_name: String = p.get("field_name", String::new())?;
        let domain: Value = p.get("domain", Value::Null)?;
        let set_count: bool = p.get("set_count", false)?;
        let limit: Option<i64> = p.opt("limit")?;
        p.done()?;
        // if field_name != 'account_root_id' or set_count:
        //     return super()._search_panel_domain_image(field_name, domain, set_count, limit)
        if field_name != "account_root_id" || set_count {
            let mut super_kwargs = Object::new();
            super_kwargs.insert("limit".to_string(), limit.map(Value::Int).unwrap_or(Value::Null));
            return cx
                .call_super(recs, &[Value::from(field_name.as_str()), domain, Value::from(set_count)], &super_kwargs)
                .await;
        }

        // if domain is logically equivalent to false
        // domain = Domain(domain)
        // if domain.is_false():
        //     return {}
        let domain = Domain::new(&domain)?;
        if domain.is_false() {
            return Ok(Ret::Value(Value::Object(Object::new())));
        }

        // query_line = self._search(domain, limit=1)
        let query_line = recs._search(&domain, 0, Some(1), None, true, false).await?;
        // query_line.add_where(SQL('account_account.id = account_move_line.account_id'))
        query_line.add_where(SQL::new("account_account.id = account_move_line.account_id")?)?;

        // query_account = self.env['account.account']._search([
        //     ('company_ids', 'in', self.env.companies.ids),
        //     ('code', '!=', False),
        // ])
        let company_ids = recs.env().companies().await?;
        let account_domain = Value::from_vec([
            v!(["company_ids", "in", super::helpers::ids_list_value_of(&company_ids)]),
            v!(["code", "!=", false]),
        ]);
        let query_account = recs.model("account.account")._search(&Domain::new(&account_domain)?, 0, None, None, true, false).await?;
        // query_account.add_where(SQL('EXISTS(%s)', query_line.select()))
        query_account.add_where(SQL::format(
            "EXISTS(%s)",
            [SqlArg::Sql(query_line.select(&[])?)],
        )?)?;
        // account_codes = self.env.execute_query(
        //     query_account.select(SQL("DISTINCT %s", query_account.table.code)))
        let select = query_account.select(&[SQL::format(
            "DISTINCT %s",
            [SqlArg::Sql(query_account.table().get("code")?)],
        )?])?;
        let rows = recs.env().execute_query(&select).await?;

        // return {
        //     (root := self.env['account.root']._from_account_code(code)).id:
        //         {'id': root.id, 'display_name': root.display_name}
        //     for code, in account_codes
        // }
        let mut image = Object::new();
        for row in rows {
            let Some(code) = row.first() else { continue };
            // `self.env['account.root']._from_account_code(code)` — a record
            // result; the dict keys are the root ids in Python (int keys), the
            // port carries them as strings (the JSON convention).
            let root = super::helpers::call_recs(
                recs.model("account.root").call("_from_account_code", &[code.clone()], &Object::new()).await?,
                &recs.model("account.root"),
            );
            if root.is_empty() {
                continue;
            }
            let id = root.id()?;
            let mut values = Object::new();
            values.insert("id".to_string(), id.to_value());
            values.insert("display_name".to_string(), root.get("display_name").await?);
            image.insert(id.to_value().to_string(), Value::Object(values));
        }
        Ok(Ret::Value(Value::Object(image)))
    }
}

method! {
    /// `is_payment(self, aml)` (account_move_line.py:2521) — `@api.model`.
    ///
    /// Deviation: the `aml` recordset travels as its id (the RPC convention of
    /// the dynamic calls).
    pub async fn is_payment(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let aml: Value = p.get("aml", Value::Null)?;
        p.done()?;
        let aml = recs.browse(super::helpers::ids_of_value(&aml));
        // return aml.move_id.origin_payment_id or aml.move_id.statement_line_id
        let move_recs = aml.recs("move_id").await?;
        let origin_payment = move_recs.recs("origin_payment_id").await?;
        let result = if !origin_payment.is_empty() {
            origin_payment
        } else {
            move_recs.recs("statement_line_id").await?
        };
        Ok(Ret::Records(result))
    }
}

method! {
    /// `_get_reconciliation_aml_field_value(self, field, shadowed_aml_values)`
    /// (account_move_line.py:2524).
    ///
    /// Deviation: Python keys `shadowed_aml_values` by the recordsets; a
    /// recordset cannot travel through a dynamic call nor be a `Value`, so the
    /// map travels keyed by the record id (see the status file).
    pub async fn _get_reconciliation_aml_field_value(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret> {
        let mut p = Params::new(args, kwargs);
        let field: String = p.get("field", String::new())?;
        let shadowed_aml_values: Value = p.get("shadowed_aml_values", Value::Bool(false))?;
        p.done()?;
        recs.ensure_one()?;
        // if shadowed_aml_values and field in shadowed_aml_values.get(self, {}):
        //     return shadowed_aml_values[self][field]
        // else:
        //     return self[field]
        let id_key = match recs.ids().first() {
            Some(id) => id.to_value().to_string(),
            None => String::new(),
        };
        if shadowed_aml_values.is_truthy() {
            if let Some(shadowed) = shadowed_aml_values.as_object().and_then(|map| map.get(&id_key)) {
                if let Some(value) = shadowed.as_object().and_then(|vals| vals.get(&field)) {
                    return Ok(Ret::Value(value.clone()));
                }
            }
        }
        Ok(Ret::Value(recs.get(&field).await?))
    }
}
