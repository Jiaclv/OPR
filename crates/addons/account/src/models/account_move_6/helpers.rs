//! The type predicates and report/journal helpers of
//! `odoo/addons/account/models/account_move.py` lines 7362-7468 (unit
//! account-mdl-account_move_6): `_get_available_action_reports`,
//! `_is_action_report_available`, `_get_suitable_journal_ids`,
//! `_get_invoice_filter_type_domain`, `get_invoice_types`, `is_invoice`,
//! `is_entry`, `is_receipt`, `get_sale_types`, `is_sale_document`,
//! `get_purchase_types`, `is_purchase_document`, `get_inbound_types`,
//! `is_inbound`, `get_outbound_types`, `is_outbound`, `is_refund`,
//! `_get_action_with_base_document_layout_configurator` and
//! `_get_installments_data`.

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::util::{call_bool, call_value, into_value, rec_ids_value};

// ---------------------------------------------------------------------------
// _get_available_action_reports / _is_action_report_available
// (account_move.py:7362-7384)
// ---------------------------------------------------------------------------

method! {
    /// `_get_available_action_reports(self, is_invoice_report=True)`: the
    /// `ir.actions.report` of `account.move` every record of `self` can
    /// render. (account_move.py:7362)
    pub(crate) async fn _get_available_action_reports(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let is_invoice_report: bool = p.get("is_invoice_report", true)?;
        p.done()?;
        let mut domain = vec![v!(["model", "=", "account.move"])];
        if is_invoice_report {
            domain.push(v!(["is_invoice_report", "=", true]));
        }

        let model_reports = recs.model("ir.actions.report").search(&Value::Array(domain), 0, None, None).await?;

        // available_reports = model_reports.filtered(
        //     lambda model_template: len(self.filtered_domain(
        //         ast.literal_eval(model_template.domain or '[]'))) == len(self))
        let available_reports = model_reports
            .filtered(|model_template| {
                let recs = recs.clone();
                Box::pin(async move {
                    // ast.literal_eval(model_template.domain or '[]')
                    let domain_expr = model_template.get("domain").await?;
                    let domain_expr = if domain_expr.is_truthy() {
                        domain_expr.to_string()
                    } else {
                        "[]".to_string()
                    };
                    let domain_value = odoo_tools::safe_eval::const_eval(&domain_expr)?;
                    let filtered = recs.filtered_domain(&domain_of(&domain_value)?).await?;
                    Ok(filtered.len() == recs.len())
                })
            })
            .await?;

        Ok(available_reports.into())
    }
}

method! {
    /// `_is_action_report_available(self, action_report, is_invoice_report=True)`
    /// (account_move.py:7376).
    pub(crate) async fn _is_action_report_available(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let action_report_ids: Value = p.get("action_report", Value::Bool(false))?;
        let is_invoice_report: bool = p.get("is_invoice_report", true)?;
        p.done()?;
        // the `action_report` argument travels as its ids (the RPC shape of a
        // recordset); Python asserts len(action_report) == 1
        let action_report = recs.model("ir.actions.report").browse(
            action_report_ids
                .as_i64()
                .map(Id::Db)
                .map(|id| vec![id])
                .or_else(|| {
                    action_report_ids.as_slice().map(|ids| {
                        ids.iter().filter_map(|id| id.as_i64().map(Id::Db)).collect::<Vec<_>>()
                    })
                })
                .unwrap_or_default(),
        );
        if action_report.len() != 1 {
            return Err(OdooError::internal("assertion failed: len(action_report) == 1"));
        }
        recs.ensure_one()?;

        // if available_report := action_report.filtered(
        //     lambda available_report: not (is_invoice_report ^ available_report.is_invoice_report)):
        let available_report = action_report
            .filtered(|report| {
                Box::pin(async move {
                    // not (is_invoice_report ^ available_report.is_invoice_report)
                    Ok(is_invoice_report != report.get("is_invoice_report").await?.is_truthy())
                })
            })
            .await?;
        if !available_report.is_empty() {
            // return bool(self.filtered_domain(ast.literal_eval(available_report.domain or '[]')))
            let domain_expr = available_report.at(0)?.get("domain").await?;
            let domain_expr = if domain_expr.is_truthy() {
                domain_expr.to_string()
            } else {
                "[]".to_string()
            };
            let domain_value = odoo_tools::safe_eval::const_eval(&domain_expr)?;
            let filtered = recs.filtered_domain(&domain_of(&domain_value)?).await?;
            return Ok(Value::Bool(!filtered.is_empty()).into());
        }
        Ok(Value::Bool(false).into())
    }
}

/// The `Domain` object `filtered_domain` takes, built from the literal value
/// `ast.literal_eval` produced.
fn domain_of(domain: &Value) -> OdooResult<odoo_orm::domains::Domain> {
    odoo_orm::domains::Domain::new(domain)
}

// ---------------------------------------------------------------------------
// _get_suitable_journal_ids / _get_invoice_filter_type_domain
// (account_move.py:7386-7402)
// ---------------------------------------------------------------------------

method! {
    /// `_get_suitable_journal_ids(self, move_type, company=False)` —
    /// `@api.model`: return the suitable journals for the given move type and
    /// company (current company if False). (account_move.py:7386)
    pub(crate) async fn _get_suitable_journal_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let move_type: String = p.get("move_type", String::new())?;
        let company: Value = p.get("company", Value::Bool(false))?;
        p.done()?;
        // journal_type = self._get_invoice_filter_type_domain(move_type) or 'general'
        let journal_type = call_value(recs, "_get_invoice_filter_type_domain", &[Value::from(move_type.clone())], &Object::new()).await?;
        let journal_type = if journal_type.is_truthy() {
            journal_type.to_string()
        } else {
            "general".to_string()
        };
        let account_journal = recs.model("account.journal");
        // *self.env['account.journal']._check_company_domain(company or self.env.company)
        let company = if company.is_truthy() {
            company
        } else {
            rec_ids_value(&recs.env().company().await?)?
        };
        let company_domain = call_value(&account_journal, "_check_company_domain", &[company], &Object::new()).await?;
        let mut domain = company_domain.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
        domain.push(v!(["type", "=", journal_type]));
        let journals = account_journal.search(&Value::Array(domain), 0, None, None).await?;
        Ok(journals.into())
    }
}

method! {
    /// `_get_invoice_filter_type_domain(self, move_type)` — `@api.model`
    /// (account_move.py:7395).
    pub(crate) async fn _get_invoice_filter_type_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let move_type: Value = p.get("move_type", Value::Bool(false))?;
        p.done()?;
        if call_bool(recs, "is_sale_document", &[v!(true), move_type.clone()], &Object::new()).await? {
            return Ok(v!("sale").into());
        } else if call_bool(recs, "is_purchase_document", &[v!(true), move_type], &Object::new()).await? {
            return Ok(v!("purchase").into());
        }
        Ok(Value::Bool(false).into())
    }
}

// ---------------------------------------------------------------------------
// get_invoice_types / is_invoice / is_entry / is_receipt
// (account_move.py:7404-7415)
// ---------------------------------------------------------------------------

method! {
    /// `get_invoice_types(self, include_receipts=False)` — `@api.model`
    /// (account_move.py:7404).
    pub(crate) async fn get_invoice_types(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let include_receipts: bool = p.get("include_receipts", false)?;
        p.done()?;
        // self.get_sale_types(include_receipts) + self.get_purchase_types(include_receipts)
        let mut types = sale_types_value(include_receipts)?;
        types.extend(purchase_types_value(include_receipts)?);
        Ok(Value::from_vec(types).into())
    }
}

method! {
    /// `is_invoice(self, include_receipts=False)` (account_move.py:7408).
    pub(crate) async fn is_invoice(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let include_receipts: bool = p.get("include_receipts", false)?;
        p.done()?;
        let receipts = Value::from(include_receipts);
        let is_sale = call_bool(recs, "is_sale_document", &[receipts.clone()], &Object::new()).await?;
        let is_purchase = if is_sale {
            false
        } else {
            call_bool(recs, "is_purchase_document", &[receipts], &Object::new()).await?
        };
        Ok(Value::Bool(is_sale || is_purchase).into())
    }
}

method! {
    /// `is_entry(self)` (account_move.py:7411).
    pub(crate) async fn is_entry(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Value::Bool(recs.get("move_type").await?.as_str() == Some("entry")).into())
    }
}

method! {
    /// `is_receipt(self)` (account_move.py:7414).
    pub(crate) async fn is_receipt(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let move_type = recs.get("move_type").await?.as_str().map(str::to_string);
        Ok(Value::Bool(matches!(move_type.as_deref(), Some("out_receipt") | Some("in_receipt"))).into())
    }
}

// ---------------------------------------------------------------------------
// get_sale_types / is_sale_document / get_purchase_types /
// is_purchase_document (account_move.py:7417-7429)
// ---------------------------------------------------------------------------

method! {
    /// `get_sale_types(self, include_receipts=False)` — `@api.model`
    /// (account_move.py:7417).
    pub(crate) async fn get_sale_types(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let include_receipts: bool = p.get("include_receipts", false)?;
        p.done()?;
        Ok(Value::from_vec(sale_types_value(include_receipts)?).into())
    }
}

method! {
    /// `is_sale_document(self, include_receipts=False, move_type=False)`
    /// (account_move.py:7421).
    pub(crate) async fn is_sale_document(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let include_receipts: bool = p.get("include_receipts", false)?;
        let move_type: Value = p.get("move_type", Value::Bool(false))?;
        p.done()?;
        Ok(Value::Bool(is_sale_document_value(recs, include_receipts, move_type).await?).into())
    }
}

method! {
    /// `get_purchase_types(self, include_receipts=False)` — `@api.model`
    /// (account_move.py:7424).
    pub(crate) async fn get_purchase_types(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let include_receipts: bool = p.get("include_receipts", false)?;
        p.done()?;
        Ok(Value::from_vec(purchase_types_value(include_receipts)?).into())
    }
}

method! {
    /// `is_purchase_document(self, include_receipts=False, move_type=False)`
    /// (account_move.py:7428).
    pub(crate) async fn is_purchase_document(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let include_receipts: bool = p.get("include_receipts", false)?;
        let move_type: Value = p.get("move_type", Value::Bool(false))?;
        p.done()?;
        Ok(Value::Bool(is_purchase_document_value(recs, include_receipts, move_type).await?).into())
    }
}

// ---------------------------------------------------------------------------
// get_inbound_types / is_inbound / get_outbound_types / is_outbound /
// is_refund (account_move.py:7431-7446)
// ---------------------------------------------------------------------------

method! {
    /// `get_inbound_types(self, include_receipts=True)` — `@api.model`
    /// (account_move.py:7431).
    pub(crate) async fn get_inbound_types(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let include_receipts: bool = p.get("include_receipts", true)?;
        p.done()?;
        Ok(Value::from_vec(inbound_types_value(include_receipts)?).into())
    }
}

method! {
    /// `is_inbound(self, include_receipts=True)` (account_move.py:7435).
    pub(crate) async fn is_inbound(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let include_receipts: bool = p.get("include_receipts", true)?;
        p.done()?;
        let move_type = recs.get("move_type").await?.as_str().map(str::to_string);
        Ok(Value::Bool(
            inbound_types_value(include_receipts)?
                .iter()
                .any(|t| move_type.as_deref() == t.as_str()),
        )
        .into())
    }
}

method! {
    /// `get_outbound_types(self, include_receipts=True)` — `@api.model`
    /// (account_move.py:7438).
    pub(crate) async fn get_outbound_types(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let include_receipts: bool = p.get("include_receipts", true)?;
        p.done()?;
        Ok(Value::from_vec(outbound_types_value(include_receipts)?).into())
    }
}

method! {
    /// `is_outbound(self, include_receipts=True)` (account_move.py:7442).
    pub(crate) async fn is_outbound(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let include_receipts: bool = p.get("include_receipts", true)?;
        p.done()?;
        let move_type = recs.get("move_type").await?.as_str().map(str::to_string);
        Ok(Value::Bool(
            outbound_types_value(include_receipts)?
                .iter()
                .any(|t| move_type.as_deref() == t.as_str()),
        )
        .into())
    }
}

method! {
    /// `is_refund(self)` (account_move.py:7445).
    pub(crate) async fn is_refund(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Value::Bool(matches!(
            recs.get("move_type").await?.as_str(),
            Some("out_refund") | Some("in_refund")
        ))
        .into())
    }
}

/// `get_sale_types(include_receipts)` as the list of strings.
pub(crate) fn sale_types_value(include_receipts: bool) -> OdooResult<Vec<Value>> {
    // ['out_invoice', 'out_refund'] + (include_receipts and ['out_receipt'] or [])
    let mut types = vec![Value::from("out_invoice"), Value::from("out_refund")];
    if include_receipts {
        types.push(Value::from("out_receipt"));
    }
    Ok(types)
}

/// `get_purchase_types(include_receipts)` as the list of strings.
pub(crate) fn purchase_types_value(include_receipts: bool) -> OdooResult<Vec<Value>> {
    // ['in_invoice', 'in_refund'] + (include_receipts and ['in_receipt'] or [])
    let mut types = vec![Value::from("in_invoice"), Value::from("in_refund")];
    if include_receipts {
        types.push(Value::from("in_receipt"));
    }
    Ok(types)
}

/// `get_inbound_types(include_receipts)` as the list of strings.
pub(crate) fn inbound_types_value(include_receipts: bool) -> OdooResult<Vec<Value>> {
    // ['out_invoice', 'in_refund'] + (include_receipts and ['out_receipt'] or [])
    let mut types = vec![Value::from("out_invoice"), Value::from("in_refund")];
    if include_receipts {
        types.push(Value::from("out_receipt"));
    }
    Ok(types)
}

/// `get_outbound_types(include_receipts)` as the list of strings.
pub(crate) fn outbound_types_value(include_receipts: bool) -> OdooResult<Vec<Value>> {
    // ['in_invoice', 'out_refund'] + (include_receipts and ['in_receipt'] or [])
    let mut types = vec![Value::from("in_invoice"), Value::from("out_refund")];
    if include_receipts {
        types.push(Value::from("in_receipt"));
    }
    Ok(types)
}

/// `(move_type or self.move_type) in self.get_sale_types(include_receipts)`.
async fn is_sale_document_value(recs: &Records, include_receipts: bool, move_type: Value) -> OdooResult<bool> {
    // move_type or self.move_type
    let move_type = if move_type.is_truthy() {
        move_type
    } else {
        recs.get("move_type").await?
    };
    let types = sale_types_value(include_receipts)?;
    Ok(types.iter().any(|t| t.py_eq(&move_type)))
}

/// `(move_type or self.move_type) in self.get_purchase_types(include_receipts)`.
async fn is_purchase_document_value(recs: &Records, include_receipts: bool, move_type: Value) -> OdooResult<bool> {
    // move_type or self.move_type
    let move_type = if move_type.is_truthy() {
        move_type
    } else {
        recs.get("move_type").await?
    };
    let types = purchase_types_value(include_receipts)?;
    Ok(types.iter().any(|t| t.py_eq(&move_type)))
}

// ---------------------------------------------------------------------------
// _get_action_with_base_document_layout_configurator
// (account_move.py:7448-7463)
// ---------------------------------------------------------------------------

method! {
    /// `_get_action_with_base_document_layout_configurator(self,
    /// report_action)`: route through the document-layout configurator when
    /// the company has no external report layout yet.
    /// (account_move.py:7448)
    pub(crate) async fn _get_action_with_base_document_layout_configurator(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let report_action: Object = p.get("report_action", Object::new())?;
        p.done()?;
        // (self.env.is_admin() or self.env.user.has_group('account.group_account_basic'))
        let is_admin = recs.env().is_admin().await?
            || call_bool(&recs.env().user(), "has_group", &[v!("account.group_account_basic")], &Object::new()).await?;
        if is_admin
            && !recs.env().company().await?.get("external_report_layout_id").await?.is_truthy()
            && recs.env().context().get("discard_logo_check").map(Value::is_truthy) != Some(true)
        {
            // report_action = self.env['ir.actions.report']._action_configure_external_report_layout(
            //     report_action, "account.action_base_document_layout_configurator")
            let report_action = into_value(
                recs.model("ir.actions.report")
                    .call(
                        "_action_configure_external_report_layout",
                        &[Value::Object(report_action), v!("account.action_base_document_layout_configurator")],
                        &Object::new(),
                    )
                    .await?,
            );
            // report_action['context']['can_configure_later'] = True
            // report_action['context']['default_from_invoice'] = self.move_type == 'out_invoice'
            let Value::Object(mut report_action) = report_action else {
                return Err(OdooError::internal(
                    "_action_configure_external_report_layout() did not return a dict",
                ));
            };
            let mut context = match report_action.get("context") {
                Some(Value::Object(context)) => context.clone(),
                Some(other) => {
                    return Err(OdooError::internal(format!(
                        "report action context must be a dict, got {}",
                        other.py_repr()
                    )));
                }
                None => Object::new(),
            };
            context.insert("can_configure_later".to_string(), Value::Bool(true));
            context.insert(
                "default_from_invoice".to_string(),
                Value::Bool(recs.get("move_type").await?.as_str() == Some("out_invoice")),
            );
            report_action.insert("context".to_string(), Value::Object(context));
            return Ok(Value::Object(report_action).into());
        }
        Ok(Value::Object(report_action).into())
    }
}

// ---------------------------------------------------------------------------
// _get_installments_data (account_move.py:7465-7468)
// ---------------------------------------------------------------------------

method! {
    /// `_get_installments_data(self)` (account_move.py:7465).
    pub(crate) async fn _get_installments_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        let term_lines = recs
            .recs("line_ids")
            .await?
            .filtered(|l| Box::pin(async move { Ok(l.get("display_type").await?.as_str() == Some("payment_term")) }))
            .await?;
        let data = call_value(&term_lines, "_get_installments_data", &[], &Object::new()).await?;
        Ok(data.into())
    }
}
