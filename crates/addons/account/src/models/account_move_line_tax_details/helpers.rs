//! Port of `odoo/addons/account/models/account_move_send.py`, the HELPERS
//! (lines 332-407) section and the base sending-method applicability checks
//! (unit account-mdl-account_move_line_tax_details).

use odoo::prelude::*;

use odoo_orm::method::{Params, Ret};
use odoo_tools::misc::html_escape;

use super::shared::{call_value, value_list_contains};

// ---------------------------------------------------------------------------
// HELPERS (account_move_send.py:332-407).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_raise_danger_alerts(self, alerts)` (`@api.model`,
    /// account_move_send.py:337): raise the messages of the `danger` alerts,
    /// which are blocking.
    pub async fn _raise_danger_alerts(
        _recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let alerts: Value = p.get("alerts", Value::Bool(false))?;
        p.done()?;
        let alerts_object = alerts
            .as_object()
            .ok_or_else(|| OdooError::internal("alerts must be a dict"))?;
        // danger_alert_messages = [alert['message'] for _key, alert in alerts.items()
        //         if alert.get('level') == 'danger']
        let mut danger_alert_messages = Vec::new();
        for (_key, alert) in alerts_object {
            let level = alert.get("level");
            if level.is_some_and(|level| level.py_eq(&v!("danger"))) {
                danger_alert_messages.push(
                    alert
                        .get("message")
                        .ok_or_else(|| OdooError::internal("KeyError: 'message' in the alert"))?
                        .to_string(),
                );
            }
        }
        if !danger_alert_messages.is_empty() {
            return Err(OdooError::user(danger_alert_messages.join("\n")));
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_check_move_constraints(self, moves)` (`@api.model`,
    /// account_move_send.py:342): raise the first constraint of the first move
    /// that has one.
    pub async fn _check_move_constraints(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let moves_value: Value = p.get("moves", Value::Bool(false))?;
        p.done()?;
        let moves = recs.model("account.move").browse(super::shared::ids_of_value(&moves_value));
        for move_ in moves.iter() {
            let move_constraints = call_value(
                recs.call("_get_move_constraints", &[super::shared::rec_ids_value(&move_)?], &Object::new()).await?,
            );
            if move_constraints.is_truthy() {
                let constraints = move_constraints
                    .as_object()
                    .ok_or_else(|| OdooError::internal("_get_move_constraints did not return a dict"))?;
                // next(iter(move_constraints.values()), None)
                let message = constraints
                    .values()
                    .next()
                    .ok_or_else(|| OdooError::internal("KeyError: the move constraints are empty"))?;
                return Err(OdooError::user(message.to_string()));
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_get_move_constraints(self, move)` (`@api.model`,
    /// account_move_send.py:348): the reasons the move cannot be sent.
    pub async fn _get_move_constraints(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let move_value: Value = p.get("move", Value::Bool(false))?;
        p.done()?;
        let move_ = recs.model("account.move").browse(super::shared::ids_of_value(&move_value));
        move_.ensure_one()?;
        let mut constraints = Object::new();
        if move_.get("state").await? != v!("posted") {
            constraints.insert(
                "not_posted".to_string(),
                v!("You can't generate invoices that are not posted."),
            );
        }
        let is_sale_document = call_value(
            move_.call("is_sale_document", &[v!(true)], &Object::new()).await?,
        );
        if !is_sale_document.is_truthy() {
            constraints.insert(
                "not_sale_document".to_string(),
                v!("You can only generate sales documents or purchase documents for self-billing."),
            );
        }
        Ok(Ret::Value(Value::Object(constraints)))
    }
}

odoo_orm::method! {
    /// `_check_invoice_report(self, moves, **custom_settings)` (`@api.model`,
    /// account_move_send.py:357): make sure the report used for the invoices
    /// is an invoice report, available on every move.
    pub async fn _check_invoice_report(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let moves_value: Value = p.get("moves", Value::Bool(false))?;
        let (remaining_args, custom_settings) = p.remaining(); // **custom_settings
        if !remaining_args.is_empty() {
            return Err(OdooError::internal(format!(
                "_check_invoice_report() got {} unexpected positional argument(s)",
                remaining_args.len()
            )));
        }
        let moves = recs.model("account.move").browse(super::shared::ids_of_value(&moves_value));
        let custom_pdf_report = custom_settings.get("pdf_report").cloned().unwrap_or(Value::Null);
        // (custom_settings.get('pdf_report')
        //  and any(not move._is_action_report_available(custom_settings['pdf_report'])
        //          for move in moves))
        let mut custom_report_unavailable = false;
        if custom_pdf_report.is_truthy() {
            for move_ in moves.iter() {
                let is_available = call_value(
                    move_.call("_is_action_report_available", &[custom_pdf_report.clone()], &Object::new()).await?,
                );
                if !is_available.is_truthy() {
                    custom_report_unavailable = true;
                    break;
                }
            }
        }
        // or any(not self._get_default_pdf_report_id(move).is_invoice_report for move in moves)
        let mut default_report_not_invoice = false;
        for move_ in moves.iter() {
            let report = super::defaults::get_default_pdf_report_id_impl(recs, &move_).await?;
            if !report.get("is_invoice_report").await?.is_truthy() {
                default_report_not_invoice = true;
                break;
            }
        }
        if custom_report_unavailable || default_report_not_invoice {
            return Err(OdooError::user(
                "The sending of invoices is not set up properly, make sure the report used is set for invoices.",
            ));
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// `_format_error_text` / `_format_error_html` (account_move_send.py:367-387).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_format_error_text(self, error)` (`@api.model`,
    /// account_move_send.py:368): format the error that can be a dict
    /// (complex format needed). :param error: the error to format. :return: a
    /// text formatted error.
    pub async fn _format_error_text(
        _recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let error: Value = p.get("error", Value::Bool(false))?;
        p.done()?;
        Ok(Ret::Value(Value::from(format_error_text(&error)?)))
    }
}

/// The body of `_format_error_text` (account_move_send.py:368): the plain
/// text form of an error dict (`error_title` + the joined `errors`).
pub(crate) fn format_error_text(error: &Value) -> OdooResult<String> {
    let error = error
        .as_object()
        .ok_or_else(|| OdooError::internal("the error to format must be a dict"))?;
    // Python: errors = '\n- '.join(error.get('errors', '')) — a missing key
    // joins the characters of the empty string; a string value joins its
    // characters; a list joins its items.
    let errors = match error.get("errors") {
        None => String::new(),
        Some(Value::Str(s)) => s.chars().map(|c| c.to_string()).collect::<Vec<_>>().join("\n- "),
        Some(value @ (Value::Array(_) | Value::Tuple(_))) => value
            .as_slice()
            .unwrap_or_default()
            .iter()
            .map(|item| item.to_string())
            .collect::<Vec<_>>()
            .join("\n- "),
        // Python: '\n- '.join(None) raises TypeError
        Some(_) => {
            return Err(OdooError::internal(
                "TypeError: can only join an iterable (the 'errors' of the error dict)",
            ));
        }
    };
    let error_title = error
        .get("error_title")
        .ok_or_else(|| OdooError::internal("KeyError: 'error_title' in the error dict"))?
        .to_string();
    if errors.is_empty() {
        Ok(error_title)
    } else {
        Ok(format!("{error_title}\n- {errors}"))
    }
}

odoo_orm::method! {
    /// `_format_error_html(self, error)` (`@api.model`,
    /// account_move_send.py:378): format the error that can be a dict
    /// (complex format needed). :param error: the error to format. :return: a
    /// html formatted error.
    ///
    /// Python builds a `markupsafe.Markup`: the interpolated values are
    /// HTML-escaped (like `markupsafe.escape`, `odoo_tools::misc::html_escape`),
    /// the markup of the template is kept as-is.
    pub async fn _format_error_html(
        _recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let error: Value = p.get("error", Value::Bool(false))?;
        p.done()?;
        Ok(Ret::Value(Value::from(format_error_html(&error)?)))
    }
}

/// The body of `_format_error_html` (account_move_send.py:378): the HTML form
/// of an error dict — `<error_title><ul><li>…</li>…</ul>` with the escaped
/// interpolations.
pub(crate) fn format_error_html(error: &Value) -> OdooResult<String> {
    let error = error
        .as_object()
        .ok_or_else(|| OdooError::internal("the error to format must be a dict"))?;
    // if 'errors' not in error: return error['error_title'] — the plain title,
    // without escaping (Python returns the plain str).
    let Some(errors) = error.get("errors") else {
        return Ok(error
            .get("error_title")
            .ok_or_else(|| OdooError::internal("KeyError: 'error_title' in the error dict"))?
            .to_string());
    };
    // errors = Markup().join(Markup("<li>%s</li>") % error for error in error['errors'])
    let items = errors.as_slice().ok_or_else(|| {
        OdooError::internal("TypeError: 'NoneType' object is not iterable (the 'errors' of the error dict)")
    })?;
    let errors_markup = items
        .iter()
        .map(|item| format!("<li>{}</li>", html_escape(item)))
        .collect::<Vec<_>>()
        .join("");
    // return Markup("%s<ul>%s</ul>") % (error['error_title'], errors)
    let error_title = error
        .get("error_title")
        .ok_or_else(|| OdooError::internal("KeyError: 'error_title' in the error dict"))?
        .to_string();
    Ok(format!("{}<ul>{errors_markup}</ul>", html_escape(&Value::from(error_title))))
}

odoo_orm::method! {
    /// `_display_attachments_widget(self, edi_format, sending_methods)`
    /// (`@api.model`, account_move_send.py:390).
    pub async fn _display_attachments_widget(
        _recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _edi_format: Value = p.get("edi_format", Value::Null)?;
        let sending_methods: Value = p.get("sending_methods", v!([]))?;
        p.done()?;
        Ok(Ret::Value(Value::from(value_list_contains(&sending_methods, &v!("email")))))
    }
}

// ---------------------------------------------------------------------------
// SENDING METHODS (account_move_send.py:396-407).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_is_applicable_to_company(self, method, company)` (`@api.model`,
    /// account_move_send.py:398) — TO OVERRIDE, used to determine if we
    /// should display the sending method in the selection.
    pub async fn _is_applicable_to_company(
        _recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        Ok(Ret::Value(v!(true)))
    }
}

odoo_orm::method! {
    /// `_is_applicable_to_move(self, method, move, **move_data)` (`@api.model`,
    /// account_move_send.py:403) — TO OVERRIDE.
    pub async fn _is_applicable_to_move(
        _recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let method: Value = p.get("method", Value::Bool(false))?;
        let _move: Value = p.get("move", Value::Bool(false))?;
        let _rest = p.remaining(); // **move_data
        // if method == 'email' and 'mail_partner_ids' in move_data:
        if method == v!("email") && kwargs.contains_key("mail_partner_ids") {
            return Ok(Ret::Value(Value::from(
                kwargs.get("mail_partner_ids").is_some_and(|value| value.is_truthy()),
            )));
        }
        Ok(Ret::Value(v!(true)))
    }
}
