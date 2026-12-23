//! Port of `odoo/addons/account/wizard/account_move_send_batch_wizard.py`
//! (unit account-wiz-account_automatic_entry_wizard): the methods of
//! `AccountMoveSendBatchWizard` (`account.move.send.batch.wizard`), the
//! wizard that handles the sending of multiple invoices.
//!
//! The methods inherited from `account.move.send` (`_get_all_extra_edis`,
//! `_get_default_*`, `_get_applicable_sending_methods`, `_get_alerts`,
//! `_check_move_constraints`, `_raise_danger_alerts`,
//! `_generate_and_send_invoices`) are called dynamically, as Python does; the
//! moves travel as ids and the `moves_data` dict is keyed by the move id
//! (`move_data_key`, the convention of the `account.move.send` unit).

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::{
    command_set, ids_list_value_of, m2o_id_value, move_data_key, py_or, rec_ids_value_of, ret_value,
};

method! {
    /// `default_get(self, fields)` (account_move_send_batch_wizard.py:21),
    /// `@api.model` — extends 'base'.
    pub async fn send_batch_default_get(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fields: Vec<String> = p.opt("fields")?
            .ok_or_else(|| OdooError::internal("default_get() missing 1 required positional argument: 'fields'"))?;
        p.done()?;
        let mut results = match cx.call_super(recs, args, kwargs).await? {
            Ret::Value(value) => value.as_object().cloned().unwrap_or_default(),
            Ret::None => Object::new(),
            _ => return Err(OdooError::internal("default_get did not return a dict")),
        };
        if fields.iter().any(|name| name == "move_ids") && !results.contains_key("move_ids") {
            // `self.env.context.get('active_ids', [])`
            let active_ids = recs.env().context().get("active_ids").cloned().unwrap_or_else(|| v!([]));
            let ids: Vec<i64> = active_ids.as_slice().unwrap_or(&[]).iter().filter_map(Value::to_i64).collect();
            results.insert("move_ids".to_string(), Value::from_vec([command_set(ids)]));
        }
        Ok(Ret::Value(Value::Object(results)))
    }
}

/// `summary_data[key]` — the `defaultdict(lambda: {'count': 0, 'label': '',
/// 'moves': []})` entry, created on access.
fn summary_entry<'a>(summary_data: &'a mut Object, key: &str) -> &'a mut Object {
    if !summary_data.contains_key(key) {
        let mut entry = Object::new();
        entry.insert("count".to_string(), v!(0));
        entry.insert("label".to_string(), v!(""));
        entry.insert("moves".to_string(), v!([]));
        summary_data.insert(key.to_string(), Value::Object(entry));
    }
    summary_data.get_mut(key).and_then(Value::as_object_mut).expect("inserted above")
}

method! {
    /// `_compute_summary_data(self)` (account_move_send_batch_wizard.py:34),
    /// `@api.depends('move_ids')`.
    pub async fn _compute_summary_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let extra_edis = ret_value(
            recs.call("_get_all_extra_edis", &[], &Object::new()).await?,
            "_get_all_extra_edis",
        )?;
        // `dict(self.env['res.partner']._fields['invoice_sending_method']._description_selection(self.env))`
        let partner_class = recs.env().registry().get_model("res.partner")?;
        let field = partner_class.get_field("invoice_sending_method")?;
        let selection = odoo_orm::fields_selection::selection_description_selection(field, recs).await?;
        let mut sending_methods: Object = Object::new();
        for (key, label) in selection {
            sending_methods.insert(key, Value::from(label));
        }
        // in batch sending, everything is done asynchronously, we never "Download"
        sending_methods.insert("manual".to_string(), v!("Manually"));

        for wizard in recs.iter() {
            let moves = wizard.recs("move_ids").await?.origin().with_prefetch(None);
            let mut summary_data: Object = Object::new();

            if moves.is_empty() {
                wizard.set("summary_data", Value::Object(summary_data)).await?;
                continue;
            }

            for move_ in moves.iter() {
                let move_ids = rec_ids_value_of(&move_)?;
                let mut move_info = Object::new();
                move_info.insert("id".to_string(), move_.get("id").await?);
                move_info.insert("name".to_string(), py_or(&move_.get("name").await?, &v!("Draft")));
                move_info.insert(
                    "partner_name".to_string(),
                    py_or(&move_.recs("partner_id").await?.get("name").await?, &v!("No Partner")),
                );
                let move_info = Value::Object(move_info);

                // `for edi in self._get_default_extra_edis(move):`
                let edis = ret_value(
                    recs.call("_get_default_extra_edis", &[move_ids.clone()], &Object::new()).await?,
                    "_get_default_extra_edis",
                )?;
                for edi in edis.as_slice().unwrap_or(&[]) {
                    let entry = summary_entry(&mut summary_data, &edi.to_string());
                    let count = entry.get("count").and_then(Value::as_i64).unwrap_or(0) + 1;
                    entry.insert("count".to_string(), Value::Int(count));
                    if let Some(moves) = entry.get_mut("moves").and_then(Value::as_array_mut) {
                        moves.push(move_info.clone());
                    }
                    let label_empty = entry.get("label").map(|label| !label.is_truthy()).unwrap_or(true);
                    if label_empty {
                        // `_("by %s", extra_edis[edi]['label'])`
                        let edi_label = extra_edis
                            .get(&edi.to_string())
                            .and_then(|edi_data| edi_data.get("label"))
                            .cloned()
                            .unwrap_or(Value::Bool(false));
                        entry.insert(
                            "label".to_string(),
                            Value::from(format!("by {}", edi_label.to_string())),
                        );
                    }
                }

                let sending_methods_for_move = ret_value(
                    recs.call("_get_default_sending_methods", &[move_ids.clone()], &Object::new()).await?,
                    "_get_default_sending_methods",
                )?;
                let extra_edis_for_move = ret_value(
                    recs.call("_get_default_extra_edis", &[move_ids.clone()], &Object::new()).await?,
                    "_get_default_extra_edis",
                )?;
                let invoice_edi_format = ret_value(
                    recs.call(
                        "_get_default_invoice_edi_format",
                        &[move_ids.clone()],
                        &vals! {"sending_methods": sending_methods_for_move.clone()},
                    )
                    .await?,
                    "_get_default_invoice_edi_format",
                )?;
                let mut lightweight_settings = Object::new();
                lightweight_settings.insert("sending_methods".to_string(), sending_methods_for_move.clone());
                lightweight_settings.insert("extra_edis".to_string(), extra_edis_for_move);
                lightweight_settings.insert("invoice_edi_format".to_string(), invoice_edi_format);
                if sending_methods_for_move
                    .as_slice()
                    .unwrap_or(&[])
                    .iter()
                    .any(|method| method.as_str() == Some("email"))
                {
                    // `'mail_partner_ids': move.partner_id.ids if move.partner_id.email else []`
                    let partner = move_.recs("partner_id").await?;
                    let ids = if partner.get("email").await?.is_truthy() {
                        Value::from_vec(ids_list_value_of(&partner))
                    } else {
                        v!([])
                    };
                    lightweight_settings.insert("mail_partner_ids".to_string(), ids);
                }

                // `for sending_method in self._get_applicable_sending_methods(move, lightweight_settings):`
                let applicable = ret_value(
                    recs
                        .call(
                            "_get_applicable_sending_methods",
                            &[move_ids, Value::Object(lightweight_settings)],
                            &Object::new(),
                        )
                        .await?,
                    "_get_applicable_sending_methods",
                )?;
                for sending_method in applicable.as_slice().unwrap_or(&[]) {
                    let entry = summary_entry(&mut summary_data, &sending_method.to_string());
                    let count = entry.get("count").and_then(Value::as_i64).unwrap_or(0) + 1;
                    entry.insert("count".to_string(), Value::Int(count));
                    if let Some(moves) = entry.get_mut("moves").and_then(Value::as_array_mut) {
                        moves.push(move_info.clone());
                    }
                    let label_empty = entry.get("label").map(|label| !label.is_truthy()).unwrap_or(true);
                    if label_empty {
                        entry.insert(
                            "label".to_string(),
                            sending_methods.get(&sending_method.to_string()).cloned().unwrap_or(Value::Bool(false)),
                        );
                    }
                }
            }

            wizard.set("summary_data", Value::Object(summary_data)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_alerts(self)` (account_move_send_batch_wizard.py:78),
    /// `@api.depends('summary_data')`.
    pub async fn _compute_alerts(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            let moves = wizard.recs("move_ids").await?.origin().with_prefetch(None);
            // `moves_data[move] = {...}` — the Python dict is keyed by
            // recordsets; the port keys it by the move id (`move_data_key`)
            let mut moves_data = Object::new();
            for move_ in moves.iter() {
                let move_ids = rec_ids_value_of(&move_)?;
                let sending_methods_for_move = ret_value(
                    recs.call("_get_default_sending_methods", &[move_ids.clone()], &Object::new()).await?,
                    "_get_default_sending_methods",
                )?;
                let extra_edis = ret_value(
                    recs.call("_get_default_extra_edis", &[move_ids.clone()], &Object::new()).await?,
                    "_get_default_extra_edis",
                )?;
                let invoice_edi_format = ret_value(
                    recs.call(
                        "_get_default_invoice_edi_format",
                        &[move_ids],
                        &vals! {"sending_methods": sending_methods_for_move.clone()},
                    )
                    .await?,
                    "_get_default_invoice_edi_format",
                )?;
                let mut data = Object::new();
                data.insert("sending_methods".to_string(), sending_methods_for_move);
                data.insert("extra_edis".to_string(), extra_edis);
                data.insert("invoice_edi_format".to_string(), invoice_edi_format);
                moves_data.insert(move_data_key(&move_)?, Value::Object(data));
            }
            // `wizard.alerts = self._get_alerts(wizard.move_ids._origin, moves_data)`
            let alerts = ret_value(
                recs.call("_get_alerts", &[rec_ids_value_of(&moves)?, Value::Object(moves_data)], &Object::new())
                    .await?,
                "_get_alerts",
            )?;
            wizard.set("alerts", alerts).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_move_ids_constraints(self)` (account_move_send_batch_wizard.py:96),
    /// `@api.constrains('move_ids')`.
    pub async fn _check_move_ids_constraints(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for wizard in recs.iter() {
            recs.call(
                "_check_move_constraints",
                &[rec_ids_value_of(&wizard.recs("move_ids").await?)?],
                &Object::new(),
            )
            .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `action_send_and_print(self, force_synchronous=False, allow_fallback_pdf=False)`
    /// (account_move_send_batch_wizard.py:104): launch asynchronously the
    /// generation and sending of invoices.
    pub async fn batch_action_send_and_print(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let force_synchronous: bool = p.get("force_synchronous", false)?;
        let allow_fallback_pdf: bool = p.get("allow_fallback_pdf", false)?;
        p.done()?;
        recs.ensure_one()?;
        let alerts = recs.get("alerts").await?;
        if alerts.is_truthy() {
            recs.call("_raise_danger_alerts", &[alerts], &Object::new()).await?;
        }
        if force_synchronous {
            recs
                .model("account.move.send")
                .call(
                    "_generate_and_send_invoices",
                    &[rec_ids_value_of(&recs.recs("move_ids").await?)?],
                    &vals! {"allow_fallback_pdf": allow_fallback_pdf},
                )
                .await?;
            return Ok(Ret::None);
        }

        let cron = recs
            .env()
            .ref_("account.ir_cron_account_move_send", true)
            .await?
            .ok_or_else(|| OdooError::internal("No record found for unique ID account.ir_cron_account_move_send."))?;
        if !cron.sudo(true).get("active").await?.is_truthy() {
            let has_group = ret_value(
                recs.env().user().call("has_group", &[v!("base.group_system")], &Object::new()).await?,
                "res.users.has_group",
            )?;
            if has_group.is_truthy() {
                return Err(OdooError::RedirectWarning {
                    message: "Batch invoice sending is unavailable. Please, activate the cron to enable batch sending of invoices."
                        .to_string(),
                    action: v!({
                        "views": v!([v!([false, "form"])]),
                        "res_model": "ir.cron",
                        "type": "ir.actions.act_window",
                        "res_id": m2o_id_value(&cron),
                        "target": "current",
                    }),
                    button_text: "Go to cron configuration".to_string(),
                    additional_context: Value::Null,
                });
            }
            return Err(OdooError::user(
                "Batch invoice sending is unavailable. Please, contact your system administrator to activate the cron to enable batch sending of invoices.",
            ));
        }

        // `self.move_ids.sending_data = {...}`
        let mut sending_data = Object::new();
        sending_data.insert("author_user_id".to_string(), Value::Int(recs.env().uid()));
        sending_data.insert(
            "author_partner_id".to_string(),
            m2o_id_value(&recs.env().user().recs("partner_id").await?),
        );
        recs.recs("move_ids").await?.set("sending_data", Value::Object(sending_data)).await?;
        cron.call("_trigger", &[], &Object::new()).await?;
        let mut params = Object::new();
        params.insert("type".to_string(), v!("info"));
        params.insert("title".to_string(), v!("Sending invoices"));
        params.insert("message".to_string(), v!("Invoices are being sent in the background."));
        params.insert("next".to_string(), v!({"type": "ir.actions.act_window_close"}));
        let mut action = Object::new();
        action.insert("type".to_string(), v!("ir.actions.client"));
        action.insert("tag".to_string(), v!("display_notification"));
        action.insert("params".to_string(), Value::Object(params));
        Ok(Ret::Value(Value::Object(action)))
    }
}
