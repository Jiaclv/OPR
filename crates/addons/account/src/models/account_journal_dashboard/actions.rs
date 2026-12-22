//! The dashboard button actions of
//! `odoo/addons/account/models/account_journal_dashboard.py` lines 1115-1415:
//! `_get_move_action_context`, `action_create_new`,
//! `_build_no_journal_error_msg`, `action_create_vendor_bill`, `to_check_ids`,
//! `_select_action_to_open`, `open_action`, `open_payments_action`,
//! `action_post_all_entries`, `open_action_with_context`,
//! `open_bank_difference_action`, `open_invalid_statements_action`,
//! `create_bank_statement`, `create_customer_payment` and
//! `create_supplier_payment`
//! (unit account-mdl-account_journal_dashboard).

use odoo::prelude::*;
use odoo_orm::fields_temporal::date_context_today;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_orm::records::ContextReplace;
use odoo_tools::safe_eval::const_eval;

use super::helpers::{call_object, call_value, id_value, into_value, ret_value};

// ---------------------------------------------------------------------------
// `_get_move_action_context` (account_journal_dashboard.py:1115-1129)
// ---------------------------------------------------------------------------

/// `_get_move_action_context(self)`: the context of the move actions opened
/// from the journal.
pub(crate) async fn get_move_action_context(recs: &Records) -> OdooResult<Object> {
    let mut ctx = recs.env().context().clone();
    let mut journal = recs.clone();
    let default_journal_id = ctx.get("default_journal_id").cloned().unwrap_or(Value::Bool(false));
    if !default_journal_id.is_truthy() {
        ctx.insert("default_journal_id".to_string(), id_value(recs)?);
    } else if journal.is_empty() {
        journal = recs
            .browse(default_journal_id.as_i64().map(Id::Db).map(|id| vec![id]).unwrap_or_default());
    }
    // `journal.type` of an empty recordset reads `False` in Python
    let journal_type = if journal.is_empty() {
        Value::Bool(false)
    } else {
        journal.get("type").await?
    };
    let refund = ctx.get("refund").cloned().unwrap_or(Value::Bool(false)).is_truthy();
    if journal_type.as_str() == Some("sale") {
        ctx.insert(
            "default_move_type".to_string(),
            Value::from(if refund { "out_refund" } else { "out_invoice" }),
        );
    } else if journal_type.as_str() == Some("purchase") {
        ctx.insert(
            "default_move_type".to_string(),
            Value::from(if refund { "in_refund" } else { "in_invoice" }),
        );
    } else {
        ctx.insert("default_move_type".to_string(), Value::from("entry"));
        ctx.insert("view_no_maturity".to_string(), Value::Bool(true));
    }
    Ok(ctx)
}

method! {
    /// `_get_move_action_context(self)`: the registered form returns the
    /// context dict.
    pub(crate) async fn _get_move_action_context(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::Value(Value::Object(get_move_action_context(recs).await?)))
    }
}

// ---------------------------------------------------------------------------
// `action_create_new` (account_journal_dashboard.py:1131-1139)
// ---------------------------------------------------------------------------

method! {
    /// `action_create_new(self)`: open a new invoice/bill form for the
    /// journal.
    pub(crate) async fn action_create_new(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let view = super::helpers::env_ref(recs, "account.view_move_form").await?;
        let view_id = id_value(&view)?;
        Ok(Ret::Value(v!({
            "name": "Create invoice/bill",
            "type": "ir.actions.act_window",
            "view_mode": "form",
            "res_model": "account.move",
            "view_id": view_id,
            "context": Value::Object(get_move_action_context(recs).await?),
        })))
    }
}

// ---------------------------------------------------------------------------
// `_build_no_journal_error_msg` (account_journal_dashboard.py:1141-1146)
// ---------------------------------------------------------------------------

method! {
    /// `_build_no_journal_error_msg(self, company_name, journal_types)`.
    pub(crate) async fn _build_no_journal_error_msg(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let company_name: String = p.get("company_name", String::new())?;
        let journal_types: Vec<String> = p.get("journal_types", Vec::<String>::new())?;
        p.done()?;
        Ok(Ret::Value(Value::from(format!(
            "No journal could be found in company {company_name} for any of those types: {}",
            journal_types.join(", "),
        ))))
    }
}

// ---------------------------------------------------------------------------
// `action_create_vendor_bill` (account_journal_dashboard.py:1148-1225)
// ---------------------------------------------------------------------------

method! {
    /// `action_create_vendor_bill(self)`: This function is called by the
    /// "try our sample" button of Vendor Bills, visible on dashboard if no
    /// bill has been created yet.
    pub(crate) async fn action_create_vendor_bill(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let mut context = recs.env().context().clone();
        // purchase_journal = self.browse(context.get('default_journal_id')) or self.search(
        //     [('type', '=', 'purchase')], limit=1)
        let mut purchase_journal = recs.browse(
            context
                .get("default_journal_id")
                .and_then(Value::as_i64)
                .map(Id::Db)
                .map(|id| vec![id])
                .unwrap_or_default(),
        );
        if purchase_journal.is_empty() {
            purchase_journal = recs
                .search(&v!([v!(["type", "=", "purchase"])]), 0, Some(1), None)
                .await?;
        }
        let partner = recs.env().ref_("base.res_partner_2", false).await?;
        if purchase_journal.is_empty() {
            let company_name = recs.env().company().await?.get("display_name").await?.to_string();
            let message = ret_value(
                recs.call(
                    "_build_no_journal_error_msg",
                    &[Value::from(company_name), v!(["purchase"])],
                    &Object::new(),
                )
                .await?,
                "_build_no_journal_error_msg",
            )
            .await?;
            return Err(OdooError::user(message.to_string()));
        }
        if partner.as_ref().map_or(true, |partner| partner.is_empty()) {
            return Err(OdooError::user(
                "You may only use samples in demo mode, try uploading one of your invoices instead.",
            ));
        }
        let partner = partner.expect("checked above");
        context.insert("default_move_type".to_string(), Value::from("in_invoice"));

        // invoice_date = fields.Date.context_today(self) - timedelta(days=12)
        let invoice_date = date_context_today(recs, None).await? - chrono::Duration::days(12);
        let company = purchase_journal.recs("company_id").await?;
        let default_expense_account = company.recs("expense_account_id").await?;
        // ref = 'DE%s' % invoice_date.strftime('%Y%m')
        let ref_ = format!("DE{}", invoice_date.format("%Y%m"));

        // 'account_id': purchase_journal.default_account_id.id or default_expense_account.id
        let journal_account_id = id_value(&purchase_journal.recs("default_account_id").await?)?;
        let account_id = if journal_account_id.is_truthy() {
            journal_account_id
        } else {
            id_value(&default_expense_account)?
        };
        let mut line1 = Object::new();
        line1.insert("name".to_string(), Value::from("[FURN_8999] Three-Seat Sofa"));
        line1.insert("account_id".to_string(), account_id.clone());
        line1.insert("quantity".to_string(), Value::Int(5));
        line1.insert("price_unit".to_string(), Value::Int(1500));
        let mut line2 = Object::new();
        line2.insert("name".to_string(), Value::from("[FURN_8220] Four Person Desk"));
        line2.insert("account_id".to_string(), account_id);
        line2.insert("quantity".to_string(), Value::Int(5));
        line2.insert("price_unit".to_string(), Value::Int(2350));
        let invoice_line_ids = Value::from_vec([
            Value::Tuple(vec![Value::Int(Command::Create.code()), Value::Int(0), Value::Object(line1)]),
            Value::Tuple(vec![Value::Int(Command::Create.code()), Value::Int(0), Value::Object(line2)]),
        ]);
        let bill_vals = vals! {
            "move_type": "in_invoice",
            "partner_id": id_value(&partner)?,
            "ref": ref_.clone(),
            "invoice_date": Value::Date(invoice_date),
            "invoice_date_due": Value::Date(invoice_date + chrono::Duration::days(30)),
            "journal_id": id_value(&purchase_journal)?,
            "invoice_line_ids": invoice_line_ids,
        };
        // bill = self.env['account.move'].with_context(default_extract_state='done').create({...})
        let bill = recs
            .model("account.move")
            .with_context(vals! {"default_extract_state": "done"})
            .create(vec![bill_vals])
            .await?;

        // In case of test environment, don't create the pdf
        if odoo::config::config().test_enable {
            bill.call("message_post", &[], &Object::new()).await?;
        } else {
            // addr = [x for x in [company.street, company.street2,
            //         ' '.join([x for x in [company.state_id.name, company.zip] if x]),
            //         company.country_id.name] if x]
            let street = company.get("street").await?;
            let street2 = company.get("street2").await?;
            let state_name = company.recs("state_id").await?;
            let state_name = if state_name.is_empty() { Value::Bool(false) } else { state_name.get("name").await? };
            let zip = company.get("zip").await?;
            let state_zip = [state_name, zip]
                .into_iter()
                .filter(Value::is_truthy)
                .map(|value| value.to_string())
                .collect::<Vec<_>>()
                .join(" ");
            let country_name = company.recs("country_id").await?;
            let country_name = if country_name.is_empty() { Value::Bool(false) } else { country_name.get("name").await? };
            let addr = [street, street2, Value::from(state_zip), country_name]
                .into_iter()
                .filter(Value::is_truthy)
                .map(|value| value.to_string())
                .collect::<Vec<_>>();

            let mut qweb_vals = Object::new();
            qweb_vals.insert("company_name".to_string(), company.get("name").await?);
            qweb_vals.insert(
                "company_street_address".to_string(),
                Value::from_vec(addr.into_iter().map(Value::from).collect::<Vec<_>>()),
            );
            qweb_vals.insert("invoice_name".to_string(), Value::from(format!("Invoice {ref_}")));
            qweb_vals.insert("invoice_ref".to_string(), Value::from(ref_.clone()));
            qweb_vals.insert("invoice_date".to_string(), Value::Date(invoice_date));
            qweb_vals.insert(
                "invoice_due_date".to_string(),
                Value::Date(invoice_date + chrono::Duration::days(30)),
            );
            // html = self.env['ir.qweb']._render('account.bill_preview', {...})
            let html = call_value(
                &recs.model("ir.qweb"),
                "_render",
                &[v!("account.bill_preview"), Value::Object(qweb_vals)],
                &Object::new(),
            )
            .await?;
            let report_service = recs.model("ir.actions.report");
            // bodies = report_service._prepare_html(html)[0]
            let prepared = call_value(&report_service, "_prepare_html", &[html], &Object::new()).await?;
            let bodies = prepared
                .as_slice()
                .and_then(|items| items.first().cloned())
                .ok_or_else(|| OdooError::internal("_prepare_html returned no result"))?;
            // report = self.env['account.move.send'].with_company(
            //     company)._get_default_pdf_report_id(bill)
            let account_move_send = recs.model("account.move.send");
            let account_move_send = account_move_send.with_company(&company).await?;
            let report = call_value(
                &account_move_send,
                "_get_default_pdf_report_id",
                &[id_value(&bill)?],
                &Object::new(),
            )
            .await?;
            // engine_name = report_service._get_pdf_engine(report)
            let engine_name = call_value(&report_service, "_get_pdf_engine", &[report], &Object::new()).await?;
            // content = report_service._run_pdf_engine_without_processing(engine_name, bodies)
            let content = call_value(
                &report_service,
                "_run_pdf_engine_without_processing",
                &[engine_name, bodies],
                &Object::new(),
            )
            .await?;
            let mut attachment_vals = Object::new();
            attachment_vals.insert("type".to_string(), Value::from("binary"));
            attachment_vals.insert(
                "name".to_string(),
                Value::from(format!("INV-{}-0001.pdf", invoice_date.format("%Y-%m"))),
            );
            attachment_vals.insert("res_model".to_string(), Value::from("mail.compose.message"));
            attachment_vals.insert("raw".to_string(), content);
            let attachment = recs.model("ir.attachment").create(vec![attachment_vals]).await?;
            bill.call(
                "message_post",
                &[],
                &vals! {"attachment_ids": Value::from_vec(attachment.int_ids()?)},
            )
            .await?;
        }
        Ok(Ret::Value(v!({
            "name": "Bills",
            "res_id": id_value(&bill)?,
            "view_mode": "form",
            "res_model": "account.move",
            "views": v!([v!([false, "form"])]),
            "type": "ir.actions.act_window",
            "context": Value::Object(context),
        })))
    }
}

// ---------------------------------------------------------------------------
// `to_check_ids` (account_journal_dashboard.py:1227-1234)
// ---------------------------------------------------------------------------

method! {
    /// `to_check_ids(self)`: the statement lines to check of the journal.
    pub(crate) async fn to_check_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let lines = recs
            .model("account.bank.statement.line")
            .search(
                &v!([
                    v!(["journal_id", "=", id_value(recs)?]),
                    v!(["move_id.company_id", "in", Value::from_vec(recs.env().companies().await?.int_ids()?)]),
                    v!(["move_id.review_state", "in", v!(["todo", "anomaly"])]),
                    v!(["move_id.state", "=", "posted"]),
                ]),
                0,
                None,
                None,
            )
            .await?;
        Ok(Ret::Records(lines))
    }
}

// ---------------------------------------------------------------------------
// `_select_action_to_open` (account_journal_dashboard.py:1236-1251)
// ---------------------------------------------------------------------------

method! {
    /// `_select_action_to_open(self)`: the name of the action to open for the
    /// journal type.
    pub(crate) async fn _select_action_to_open(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        // if self.env.context.get('action_name'):
        if let Some(action_name) = recs.env().context().get("action_name").filter(|value| value.is_truthy()) {
            return Ok(Ret::Value(action_name.clone()));
        }
        let action_name = match recs.get("type").await?.as_str() {
            Some("bank") => "action_bank_statement_tree",
            Some("credit") => "action_credit_statement_tree",
            Some("cash") => "action_view_bank_statement_tree",
            Some("sale") => "action_move_out_invoice_type",
            Some("purchase") => "action_move_in_invoice_type",
            _ => "action_move_journal_line",
        };
        Ok(Ret::Value(Value::from(action_name)))
    }
}

// ---------------------------------------------------------------------------
// `open_action` (account_journal_dashboard.py:1253-1286)
// ---------------------------------------------------------------------------

method! {
    /// `open_action(self)`: return action based on type for related journals.
    pub(crate) async fn open_action(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let action_name = ret_value(
            recs.call("_select_action_to_open", &[], &Object::new()).await?,
            "_select_action_to_open",
        )
        .await?;
        let mut action_name = action_name.to_string();

        // Set 'account.' prefix if missing.
        if !action_name.starts_with("account.") {
            action_name = format!("account.{action_name}");
        }

        let mut action = call_object(
            &recs.model("ir.actions.act_window"),
            "_for_xml_id",
            &[Value::from(action_name)],
            &Object::new(),
        )
        .await?;

        // if 'context' in action and isinstance(action['context'], str):
        //     action_context = ast.literal_eval(action['context'])
        // else:
        //     action_context = action.get('context', {})
        let context_value = action.get("context").cloned().unwrap_or(Value::Bool(false));
        let action_context = if context_value.as_str().is_some() {
            const_eval(context_value.as_str().unwrap_or("dict()"))?
        } else {
            context_value
        };
        let mut merged_context = action_context.as_object().cloned().unwrap_or_default();
        for (key, value) in recs.env().context().iter() {
            merged_context.insert(key.clone(), value.clone());
        }
        merged_context.insert("default_journal_id".to_string(), id_value(recs)?);
        action.insert("context".to_string(), Value::Object(merged_context));

        // domain_type_field = action['res_model'] == 'account.move.line' and
        //     'move_id.move_type' or 'move_type'
        let res_model = action.get("res_model").cloned().unwrap_or(Value::Bool(false));
        let domain_type_field = if res_model.as_str() == Some("account.move.line") {
            "move_id.move_type"
        } else {
            "move_type"
        };

        // Override the domain only if the action was not explicitly specified
        // in order to keep the original action domain.
        // if action.get('domain') and isinstance(action['domain'], str):
        //     action['domain'] = ast.literal_eval(action['domain'] or '[]')
        let domain_value = action.get("domain").cloned().unwrap_or(Value::Bool(false));
        if domain_value.is_truthy() {
            if let Some(domain_str) = domain_value.as_str() {
                let domain = const_eval(if domain_str.is_empty() { "[]" } else { domain_str })?;
                action.insert("domain".to_string(), domain);
            }
        }
        // if not self.env.context.get('action_name'):
        let no_action_name = !recs
            .env()
            .context()
            .get("action_name")
            .map(Value::is_truthy)
            .unwrap_or(false);
        if no_action_name {
            let journal_type = recs.get("type").await?.to_string();
            let domain = match journal_type.as_str() {
                "sale" => Some(v!(["out_invoice", "out_refund", "out_receipt", "entry"])),
                "purchase" => Some(v!(["in_invoice", "in_refund", "in_receipt", "entry"])),
                _ => None,
            };
            if let Some(move_types) = domain {
                action.insert(
                    "domain".to_string(),
                    v!([v!([domain_type_field, "in", move_types])]),
                );
            }
        }
        // action['domain'] = (action['domain'] or []) + [('journal_id', '=', self.id)]
        let mut domain = action
            .get("domain")
            .and_then(Value::as_slice)
            .map(<[Value]>::to_vec)
            .unwrap_or_default();
        domain.push(v!(["journal_id", "=", id_value(recs)?]));
        action.insert("domain".to_string(), Value::from_vec(domain));
        Ok(Ret::Value(Value::Object(action)))
    }
}

// ---------------------------------------------------------------------------
// `open_payments_action` (account_journal_dashboard.py:1288-1306)
// ---------------------------------------------------------------------------

method! {
    /// `open_payments_action(self, payment_type=False, mode='list')`.
    pub(crate) async fn open_payments_action(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let payment_type: Value = p.get("payment_type", Value::Bool(false))?;
        let mode: String = p.get("mode", "list".to_string())?;
        p.done()?;
        let action_ref = match payment_type.as_str() {
            Some("outbound") => "account.action_account_payments_payable",
            Some("transfer") => "account.action_account_payments_transfer",
            Some("inbound") => "account.action_account_payments",
            _ => "account.action_account_all_payments",
        };
        let mut action = call_object(
            &recs.model("ir.actions.act_window"),
            "_for_xml_id",
            &[v!(action_ref)],
            &Object::new(),
        )
        .await?;
        // action['context'] = dict(ast.literal_eval(action.get('context')),
        //                          default_journal_id=self.id, search_default_journal_id=self.id)
        let context_str = action.get("context").cloned().unwrap_or(Value::Bool(false));
        let evaluated = if context_str.as_str().is_some() {
            const_eval(context_str.as_str().unwrap_or("dict()"))?
        } else {
            context_str
        };
        let mut context = evaluated.as_object().cloned().unwrap_or_default();
        context.insert("default_journal_id".to_string(), id_value(recs)?);
        context.insert("search_default_journal_id".to_string(), id_value(recs)?);
        if payment_type.as_str() == Some("transfer") {
            let partner = recs.recs("company_id").await?.recs("partner_id").await?;
            context.insert("default_partner_id".to_string(), id_value(&partner)?);
            context.insert("default_is_internal_transfer".to_string(), Value::Bool(true));
        }
        action.insert("context".to_string(), Value::Object(context));
        if mode == "form" {
            action.insert("views".to_string(), v!([v!([false, "form"])]));
        }
        Ok(Ret::Value(Value::Object(action)))
    }
}

// ---------------------------------------------------------------------------
// `action_post_all_entries` (account_journal_dashboard.py:1308-1311)
// ---------------------------------------------------------------------------

method! {
    /// `action_post_all_entries(self)`: validate and post every draft move of
    /// the journal.
    pub(crate) async fn action_post_all_entries(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // ctx = dict(self.env.context, active_model='account.journal', active_id=self.id)
        let mut ctx = recs.env().context().clone();
        ctx.insert("active_model".to_string(), Value::from("account.journal"));
        ctx.insert("active_id".to_string(), id_value(recs)?);
        let moves = recs
            .model("account.move")
            .search(&v!([v!(["journal_id", "=", id_value(recs)?])]), 0, None, None)
            .await?;
        let ret = moves
            .with_context(ContextReplace(ctx))
            .call("action_validate_moves_with_confirmation", &[], &Object::new())
            .await?;
        Ok(match ret {
            Ret::Records(recs) => Ret::Records(recs),
            other => Ret::Value(into_value(other)),
        })
    }
}

// ---------------------------------------------------------------------------
// `open_action_with_context` (account_journal_dashboard.py:1313-1331)
// ---------------------------------------------------------------------------

method! {
    /// `open_action_with_context(self)`: open the action named in the
    /// context, for the journal.
    pub(crate) async fn open_action_with_context(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // action_name = self.env.context.get('action_name', False)
        let action_name = recs.env().context().get("action_name").cloned().unwrap_or(Value::Bool(false));
        if !action_name.is_truthy() {
            return Ok(Ret::Value(Value::Bool(false)));
        }
        // ctx = dict(self.env.context, default_journal_id=self.id, from_statement_view=True)
        let mut ctx = recs.env().context().clone();
        ctx.insert("default_journal_id".to_string(), id_value(recs)?);
        ctx.insert("from_statement_view".to_string(), Value::Bool(true));
        // if ctx.get('search_default_journal', False):
        if ctx.get("search_default_journal").map(Value::is_truthy).unwrap_or(false) {
            ctx.insert("search_default_journal_id".to_string(), id_value(recs)?);
            // otherwise it will do a useless groupby in bank statements
            ctx.insert("search_default_journal".to_string(), Value::Bool(false));
        }
        ctx.shift_remove("group_by");

        let mut action = call_object(
            &recs.model("ir.actions.act_window"),
            "_for_xml_id",
            &[Value::from(format!("account.{}", action_name.to_string()))],
            &Object::new(),
        )
        .await?;
        action.insert("context".to_string(), Value::Object(ctx.clone()));
        // if ctx.get('use_domain', False):
        if ctx.get("use_domain").map(Value::is_truthy).unwrap_or(false) {
            let use_domain = ctx.get("use_domain").cloned().unwrap_or(Value::Bool(false));
            // isinstance(ctx['use_domain'], list) and ctx['use_domain']
            //     or ['|', ('journal_id', '=', self.id), ('journal_id', '=', False)]
            let domain = match use_domain {
                Value::Array(_) => use_domain,
                _ => v!([
                    "|",
                    v!(["journal_id", "=", id_value(recs)?]),
                    v!(["journal_id", "=", false]),
                ]),
            };
            action.insert("domain".to_string(), domain);
            let journal_name = recs.get("name").await?.to_string();
            let action_name_str = action.get("name").cloned().unwrap_or(Value::Bool(false)).to_string();
            action.insert(
                "name".to_string(),
                Value::from(format!("{action_name_str} for journal {journal_name}")),
            );
        }
        Ok(Ret::Value(Value::Object(action)))
    }
}

// ---------------------------------------------------------------------------
// `open_bank_difference_action` (account_journal_dashboard.py:1333-1349)
// ---------------------------------------------------------------------------

method! {
    /// `open_bank_difference_action(self)`: the journal items of the default
    /// account since the last statement, for the bank difference report.
    pub(crate) async fn open_bank_difference_action(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let mut action = call_object(
            &recs.model("ir.actions.act_window"),
            "_for_xml_id",
            &[v!("account.action_account_moves_all_a")],
            &Object::new(),
        )
        .await?;
        let default_account = recs.recs("default_account_id").await?;
        let mut context = Object::new();
        context.insert("search_default_account_id".to_string(), id_value(&default_account)?);
        context.insert("search_default_group_by_move".to_string(), Value::Bool(false));
        context.insert("search_default_no_st_line_id".to_string(), Value::Bool(true));
        context.insert("search_default_posted".to_string(), Value::Bool(false));

        // date_from = self.last_statement_id.date or self.company_id.fiscalyear_lock_date
        let statement = recs.recs("last_statement_id").await?;
        let statement_date = if statement.is_empty() {
            Value::Bool(false)
        } else {
            statement.get("date").await?
        };
        let date_from = if statement_date.is_truthy() {
            statement_date
        } else {
            recs.recs("company_id").await?.get("fiscalyear_lock_date").await?
        };
        if date_from.is_truthy() {
            context.insert("date_from".to_string(), date_from);
            context.insert(
                "date_to".to_string(),
                Value::Date(date_context_today(recs, None).await?),
            );
            context.insert("search_default_date_between".to_string(), Value::Bool(true));
        }
        action.insert("context".to_string(), Value::Object(context));
        Ok(Ret::Value(Value::Object(action)))
    }
}

// ---------------------------------------------------------------------------
// `open_invalid_statements_action` (account_journal_dashboard.py:1351-1353)
// ---------------------------------------------------------------------------

method! {
    /// `open_invalid_statements_action(self)`.
    pub(crate) async fn open_invalid_statements_action(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let action = call_object(
            &recs.model("ir.actions.act_window"),
            "_for_xml_id",
            &[v!("account.action_bank_statement_tree")],
            &Object::new(),
        )
        .await?;
        Ok(Ret::Value(Value::Object(action)))
    }
}

// ---------------------------------------------------------------------------
// `create_bank_statement` and the payment shortcuts
// (account_journal_dashboard.py:1400-1415)
// ---------------------------------------------------------------------------

method! {
    /// `create_bank_statement(self)`: return action to create a bank
    /// statements. This button should be called only on journals with type
    /// =='bank'.
    pub(crate) async fn create_bank_statement(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let mut action = call_object(
            &recs.model("ir.actions.actions"),
            "_for_xml_id",
            &[v!("account.action_bank_statement_tree")],
            &Object::new(),
        )
        .await?;
        // 'context': "{'default_journal_id': " + str(self.id) + "}"
        action.insert(
            "views".to_string(),
            v!([v!([false, "form"])]),
        );
        action.insert(
            "context".to_string(),
            Value::from(format!("{{'default_journal_id': {}}}", id_value(recs)?.to_string())),
        );
        Ok(Ret::Value(Value::Object(action)))
    }
}

method! {
    /// `create_customer_payment(self)`: return action to create a customer
    /// payment.
    pub(crate) async fn create_customer_payment(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let ret = recs
            .call("open_payments_action", &[v!("inbound")], &vals! {"mode": "form"})
            .await?;
        Ok(ret)
    }
}

method! {
    /// `create_supplier_payment(self)`: return action to create a supplier
    /// payment.
    pub(crate) async fn create_supplier_payment(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let ret = recs
            .call("open_payments_action", &[v!("outbound")], &vals! {"mode": "form"})
            .await?;
        Ok(ret)
    }
}
