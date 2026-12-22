//! Port of `odoo/addons/account/models/account_move_send.py`, the ALERTS
//! section (lines 117-166) (unit account-mdl-account_move_line_tax_details).

use odoo::prelude::*;

use odoo_orm::method::{Params, Ret};
use odoo_orm::records::Records;

use super::shared::{browse_arg, call_value, value_list_contains, MovesData};

odoo_orm::method! {
    /// `_get_alerts(self, moves, moves_data)` (`@api.model`,
    /// account_move_send.py:122): returns a dict of all alerts corresponding
    /// to moves with the given context (sending method, edi format to
    /// generate, extra_edi to generate). An alert can have some information:
    /// - level (danger, info, warning, ...)  (! danger alerts are considered
    ///   blocking and will be raised)
    /// - message to display
    /// - action_text for the text to show on the clickable link
    /// - action the action to run when the link is clicked
    ///
    /// `moves_data` travels as the list of `(move_ids, vals)` pairs of
    /// [`MovesData`].
    pub async fn _get_alerts(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let moves_value: Value = p.get("moves", Value::Bool(false))?;
        let moves_data_value: Value = p.get("moves_data", Value::Bool(false))?;
        p.done()?;
        let moves = browse_arg(recs, "account.move", &moves_value);
        let moves_data = MovesData::from_value(&moves_data_value, &recs.model("account.move"))?;
        let alerts = get_alerts_impl(recs, &moves, &moves_data).await?;
        Ok(Ret::Value(Value::Object(alerts)))
    }
}

/// The body of `_get_alerts` (account_move_send.py:122), on the typed shapes.
pub(crate) async fn get_alerts_impl(
    recs: &Records,
    moves: &Records,
    moves_data: &MovesData,
) -> OdooResult<Object> {
    let mut alerts = Object::new();
    // send_cron = self.env.ref('account.ir_cron_account_move_send', raise_if_not_found=False)
    let send_cron = recs.env().ref_("account.ir_cron_account_move_send", false).await?;
    if moves.len() > 1
        && send_cron.as_ref().is_some_and(|cron| !cron.is_empty())
        && !send_cron.as_ref().unwrap().sudo(true).get("active").await?.is_truthy()
    {
        let send_cron = send_cron.as_ref().unwrap();
        let has_cron_access = send_cron.has_access("write").await?;
        let has_access_message = "The scheduled action 'Send Invoices automatically' is archived. \
You won't be able to send invoices in batch.";
        let no_access_addendum = "\nPlease contact your administrator.";
        // 'message': has_access_message if has_cron_access
        //         else has_access_message + no_access_addendum
        let message = if has_cron_access {
            has_access_message.to_string()
        } else {
            format!("{has_access_message}{no_access_addendum}")
        };
        // 'action': send_cron._get_records_action() if has_cron_access else None
        let action = if has_cron_access {
            call_value(send_cron.call("_get_records_action", &[], &Object::new()).await?)
        } else {
            Value::Null
        };
        let mut cron_alert = Object::new();
        cron_alert.insert("level".to_string(), v!("warning"));
        cron_alert.insert("message".to_string(), Value::from(message));
        cron_alert.insert(
            "action_text".to_string(),
            if has_cron_access { Value::from("Check") } else { Value::Null },
        );
        cron_alert.insert("action".to_string(), action);
        alerts.insert("account_send_cron_archived".to_string(), Value::Object(cron_alert));
    }
    // Filter moves that are trying to send via email
    // email_moves = moves.filtered(lambda m: 'email' in moves_data[m]['sending_methods'])
    let mut email_ids: Vec<odoo_orm::identifiers::Id> = Vec::new();
    for move_ in moves.iter() {
        let move_data = moves_data.get_or_err(&move_, "_get_alerts(moves_data)")?;
        let sending_methods = move_data
            .get("sending_methods")
            .ok_or_else(|| OdooError::internal("KeyError: 'sending_methods' in the move data"))?;
        if value_list_contains(sending_methods, &v!("email")) {
            email_ids.extend(move_.ids().iter().cloned());
        }
    }
    let email_moves = moves.browse(email_ids);
    if !email_moves.is_empty() {
        // if is_batch := len(moves) > 1:
        let is_batch = moves.len() > 1;
        // Identify partners without email depending on batch/single send
        let partners_without_mail = if is_batch {
            // Batch sending
            // email_moves.filtered(lambda m: not m.partner_id.email).mapped('partner_id')
            let mut partner_ids: Vec<odoo_orm::identifiers::Id> = Vec::new();
            for move_ in email_moves.iter() {
                let partner = move_.recs("partner_id").await?;
                if !partner.get("email").await?.is_truthy() {
                    if let Some(id) = partner.ids().first() {
                        if !partner_ids.contains(id) {
                            partner_ids.push(id.clone());
                        }
                    }
                }
            }
            recs.model("res.partner").browse(partner_ids)
        } else {
            // Single sending
            // moves_data[email_moves]['mail_partner_ids'].filtered(lambda p: not p.email)
            email_moves.ensure_one()?;
            let move_data = moves_data.get_or_err(&email_moves, "_get_alerts(moves_data)")?;
            let mail_partner_ids = move_data
                .get("mail_partner_ids")
                .ok_or_else(|| OdooError::internal("KeyError: 'mail_partner_ids' in the move data"))?;
            let partners = recs.model("res.partner").browse(super::shared::ids_of_value(mail_partner_ids));
            let mut without_mail_ids: Vec<odoo_orm::identifiers::Id> = Vec::new();
            for partner in partners.iter() {
                if !partner.get("email").await?.is_truthy() {
                    without_mail_ids.extend(partner.ids().iter().cloned());
                }
            }
            partners.browse(without_mail_ids)
        };
        // If there are partners without email, add an alert
        if !partners_without_mail.is_empty() {
            // 'action': partners_without_mail._get_records_action(
            //         name=_("Check Partner(s) Email(s)")) if is_batch else False
            let mut action_kwargs = Object::new();
            action_kwargs.insert("name".to_string(), v!("Check Partner(s) Email(s)"));
            let action = if is_batch {
                call_value(
                    partners_without_mail
                        .call("_get_records_action", &[], &action_kwargs)
                        .await?,
                )
            } else {
                Value::Bool(false)
            };
            let mut missing_email_alert = Object::new();
            missing_email_alert.insert(
                "level".to_string(),
                if is_batch { Value::from("warning") } else { Value::from("danger") },
            );
            missing_email_alert.insert("message".to_string(), v!("Partner(s) should have an email address."));
            missing_email_alert.insert(
                "action_text".to_string(),
                if is_batch { Value::from("View Partner(s)") } else { Value::Bool(false) },
            );
            missing_email_alert.insert("action".to_string(), action);
            alerts.insert("account_missing_email".to_string(), Value::Object(missing_email_alert));
        }
    }
    Ok(alerts)
}
