//! Port of `odoo/addons/account/models/account_move.py` lines 3889-4276 (unit
//! account-mdl-account_move_4), minus `create`/`write` and the review access
//! helpers (ported in `write.rs`): the low-level methods of `AccountMove` —
//! the read field filter, the copy hooks, the unlink guards, `_flush`, the
//! display name compute and the `onchange` filter.

use odoo::prelude::*;

use chrono::Duration;

use odoo_orm::fields_temporal::date_from_string;
use odoo_orm::identifiers::Id;
use odoo_orm::method::{Params, Ret};
use odoo_orm::records::Records;

use super::ret_value;

/// `_logger = logging.getLogger(__name__)` (account_move.py:46) — the logger
/// name of the Python module, transcribed from unit
/// account-mdl-account_move (`account_move.rs::LOGGER_NAME`), which is not
/// visible from a unit crate.
/// INTEGRATION: use `crate::models::account_move::LOGGER_NAME` instead.
const LOGGER_NAME: &str = "odoo.addons.account.models.account_move";

odoo_orm::method! {
    /// `_get_default_read_fields()` — `@api.model` (account_move.py:3894):
    /// every field but the ones the RPC layer must not read back.
    pub(crate) async fn _get_default_read_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        const WEIRDOS: [&str; 3] = ["needed_terms", "quick_encoding_vals", "payment_term_details"];
        // Python: `self.fields_get(attributes=())`
        let fields = recs.fields_get(None, Some(&[])).await?;
        Ok(Ret::Value(Value::from_vec(
            fields.keys().filter(|fname| !WEIRDOS.contains(&fname.as_str())).map(|fname| Value::from(fname.as_str())),
        )))
    }
}

odoo_orm::method! {
    /// `read(fields=None, load='_classic_read')` (account_move.py:3898):
    /// default the fields to `_get_default_read_fields`.
    pub(crate) async fn read(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fields: Option<Vec<String>> = p.opt("fields")?;
        let load: String = p.get("load", "_classic_read".to_string())?;
        p.done()?;
        // Python: `fields = fields or self._get_default_read_fields()`
        let fields_value = match fields.filter(|fields| !fields.is_empty()) {
            Some(fields) => Value::from_vec(fields.iter().map(|field| Value::from(field.as_str()))),
            None => ret_value(
                recs.call("_get_default_read_fields", &[], &Object::new()).await?,
                "_get_default_read_fields",
            )?,
        };
        cx.call_super(recs, &[fields_value, Value::from(load.as_str())], kwargs).await
    }
}

odoo_orm::method! {
    /// `search_read(domain=None, fields=None, offset=0, limit=None,
    /// order=None, **read_kwargs)` — `@api.model` (account_move.py:3903):
    /// default the fields to `_get_default_read_fields`.
    pub(crate) async fn search_read(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let domain: Option<Value> = p.opt("domain")?;
        let fields: Option<Vec<String>> = p.opt("fields")?;
        let offset: i64 = p.get("offset", 0)?;
        let limit: Option<Value> = p.opt("limit")?;
        let order: Option<String> = p.opt("order")?;
        let (read_args, read_kwargs) = p.remaining();
        if !read_args.is_empty() {
            return Err(OdooError::internal("search_read() takes no extra positional argument"));
        }
        // Python: `fields = fields or self._get_default_read_fields()`
        let fields_value = match fields.filter(|fields| !fields.is_empty()) {
            Some(fields) => Value::from_vec(fields.iter().map(|field| Value::from(field.as_str()))),
            None => ret_value(
                recs.call("_get_default_read_fields", &[], &Object::new()).await?,
                "_get_default_read_fields",
            )?,
        };
        cx.call_super(
            recs,
            &[
                domain.unwrap_or(null),
                fields_value,
                Value::Int(offset),
                limit.unwrap_or(null),
                order.map(Value::from).unwrap_or(null),
            ],
            &read_kwargs,
        )
        .await
    }
}

odoo_orm::method! {
    /// `copy_data(default=None)` (account_move.py:3907): prepare the values
    /// of a copy — keep the invoice lines but the cogs ones, clear the
    /// partner of reversed entries, move the date after the fiscal lock date
    /// and drop the journal of inactive journals.
    pub(crate) async fn copy_data(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let default_value: Value = p.get("default", Value::Bool(false))?;
        p.done()?;
        let default = match &default_value {
            Value::Null | Value::Bool(false) => Object::new(),
            value => Object::from_value(value)?,
        };
        // Python: `vals_list = super().copy_data(default)`
        let vals_list = ret_value(
            cx.call_super(recs, &[Value::Object(default.clone())], kwargs).await?,
            "super().copy_data()",
        )?;
        let mut vals_list = vals_list
            .as_slice()
            .map(<[Value]>::to_vec)
            .ok_or_else(|| OdooError::internal("super().copy_data() did not return a list"))?;
        // Python: `default_date = fields.Date.to_date(default.get('date'))`
        let default_date = match default.get("date") {
            Some(value) => date_from_string(value)?,
            None => None,
        };
        let move_vals: Vec<(Records, &mut Value)> = recs
            .iter()
            .zip(vals_list.iter_mut())
            .map(|(move_recs, vals)| (move_recs, vals))
            .collect();
        for (move_recs, vals) in move_vals {
            let vals = vals
                .as_object_mut()
                .ok_or_else(|| OdooError::internal("copy_data() entries must be dicts"))?;
            let move_type = move_recs.get("move_type").await?.to_string();
            if move_type == "out_invoice" || move_type == "in_invoice" {
                // Python: `vals['line_ids'] = [(command, _id, line_vals) for command, _id, line_vals in vals['line_ids']
                //            if command == Command.CREATE and line_vals.get('display_type') != 'cogs']`
                let line_ids = vals
                    .get("line_ids")
                    .ok_or_else(|| OdooError::internal("KeyError: 'line_ids'"))?
                    .as_slice()
                    .map(<[Value]>::to_vec)
                    .unwrap_or_default();
                let mut kept: Vec<Value> = Vec::new();
                for command in line_ids {
                    let parts = command
                        .as_slice()
                        .filter(|parts| !parts.is_empty())
                        .ok_or_else(|| OdooError::internal("line_ids entries must be command tuples"))?;
                    let command_code = parts[0].as_i64().unwrap_or(-1);
                    if command_code == Command::Create.code() {
                        let line_vals = parts.get(2).cloned().unwrap_or(Value::Object(Object::new()));
                        let display_type = line_vals
                            .as_object()
                            .and_then(|line_vals| line_vals.get("display_type"))
                            .map(Value::to_string)
                            .unwrap_or_default();
                        if display_type != "cogs" {
                            kept.push(command);
                        }
                    }
                }
                vals.insert("line_ids".to_string(), Value::from_vec(kept));
            } else if move_type == "entry" {
                // Python: `if 'partner_id' not in vals or not self.env.context.get('move_reverse_cancel', False)`
                let move_reverse_cancel = recs
                    .env()
                    .context()
                    .get("move_reverse_cancel")
                    .map(Value::is_truthy)
                    .unwrap_or(false);
                if !vals.contains_key("partner_id") || !move_reverse_cancel {
                    vals.insert("partner_id".to_string(), Value::Bool(false));
                }
            }
            // Python: `user_fiscal_lock_date = move.company_id._get_user_fiscal_lock_date(move.journal_id)`
            let journal = move_recs.recs("journal_id").await?;
            let user_fiscal_lock_date = ret_value(
                move_recs
                    .recs("company_id")
                    .await?
                    .call("_get_user_fiscal_lock_date", &[super::rec_ids_value_of(&journal)?], &Object::new())
                    .await?,
                "res.company._get_user_fiscal_lock_date",
            )?;
            // Python: `if (default_date or move.date) <= user_fiscal_lock_date:` — a
            // date comparison; Python raises TypeError on a falsy operand, the
            // port an internal error.
            let effective_date = match default_date {
                Some(date) => Some(date),
                None => move_recs.get("date").await?.as_date(),
            };
            let lock_date = user_fiscal_lock_date.as_date();
            let (Some(effective_date), Some(lock_date)) = (effective_date, lock_date) else {
                return Err(OdooError::internal(
                    "TypeError: '<=' not supported between instances of 'datetime.date' and 'bool'",
                ));
            };
            if effective_date <= lock_date {
                vals.insert("date".to_string(), Value::Date(lock_date + Duration::days(1)));
            }
            // Python: `if not move.journal_id.active and 'journal_id' in vals: del vals['journal_id']`
            let journal_active = journal.get("active").await?.is_truthy();
            if !journal_active {
                vals.shift_remove("journal_id");
            }
        }
        Ok(Ret::Value(Value::from_vec(vals_list)))
    }
}

odoo_orm::method! {
    /// `copy(default=None)` (account_move.py:3928): copy the moves and log
    /// the origin in the chatter of each new move.
    pub(crate) async fn copy(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let default_value: Value = p.get("default", Value::Bool(false))?;
        p.done()?;
        let default = match &default_value {
            Value::Null | Value::Bool(false) => Object::new(),
            value => Object::from_value(value)?,
        };
        let new_moves_ret = cx.call_super(recs, &[Value::Object(default.clone())], kwargs).await?;
        let new_moves = super::ret_records(new_moves_ret, "super().copy()")?;
        let mut bodies = Object::new();
        for (old_move, new_move) in recs.iter().zip(new_moves.iter()) {
            // Python: `message_origin = '' if not new_move.auto_post_origin_id else
            //            (Markup('<br/>') + _('This recurring entry originated from %s', ...))`
            let auto_post_origin = new_move.recs("auto_post_origin_id").await?;
            let message_origin = if auto_post_origin.is_empty() {
                String::new()
            } else {
                let link = ret_value(
                    auto_post_origin.call("_get_html_link", &[], &Object::new()).await?,
                    "mail.thread._get_html_link",
                )?;
                format!("<br/>This recurring entry originated from {}", link.to_string())
            };
            let message_content = ret_value(
                old_move
                    .call("_get_copy_message_content", &[Value::Object(default.clone())], &Object::new())
                    .await?,
                "_get_copy_message_content",
            )?
            .to_string();
            // Python: `bodies[new_move.id] = ...` — the dict is keyed by the
            // int ids; a `Value::Object` has string keys.
            bodies.insert(new_move.id()?.to_value().to_string(), Value::from(format!("{message_content}{message_origin}")));
        }
        let mut log_kwargs = Object::new();
        log_kwargs.insert("bodies".to_string(), Value::Object(bodies));
        new_moves.call("_message_log_batch", &[], &log_kwargs).await?;
        Ok(Ret::Records(new_moves))
    }
}

odoo_orm::method! {
    /// `_get_copy_message_content(default)` (account_move.py:3940): hook
    /// method to customize the message content when copying a move. This
    /// method can be overridden by other modules to add custom logic.
    ///
    /// :param default: The default values dict passed to copy method
    /// :return: The message content string
    pub(crate) async fn _get_copy_message_content(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let default_value: Value = p.get("default", Value::Bool(false))?;
        p.done()?;
        let default = match &default_value {
            Value::Null | Value::Bool(false) => Object::new(),
            value => Object::from_value(value)?,
        };
        let link = ret_value(
            recs.call("_get_html_link", &[], &Object::new()).await?,
            "mail.thread._get_html_link",
        )?
        .to_string();
        if default.get("reversed_entry_id").map(Value::is_truthy).unwrap_or(false) {
            Ok(Ret::Value(Value::from(format!("This entry has been reversed from {link}"))))
        } else {
            Ok(Ret::Value(Value::from(format!("This entry has been duplicated from {link}"))))
        }
    }
}

odoo_orm::method! {
    /// `check_move_sequence_chain()` (account_move.py:4168): whether the
    /// named moves of ``self`` are the last ones of their sequence chain.
    pub(crate) async fn check_move_sequence_chain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let named = recs
            .filtered(|move_recs| {
                Box::pin(async move {
                    let name = move_recs.get("name").await?;
                    Ok(!name.py_eq(&v!("/")))
                })
            })
            .await?;
        let is_end = ret_value(
            named.call("_is_end_of_seq_chain", &[], &Object::new()).await?,
            "sequence.mixin._is_end_of_seq_chain",
        )?;
        Ok(Ret::Value(is_end))
    }
}

odoo_orm::method! {
    /// `_set_links_to_new_tab(narration_html)` — `@api.model`
    /// (account_move.py:4172): parse the given HTML string and add
    /// `target="_blank"` to all `<a>` tags to ensure they open in a new tab.
    /// The Python implementation is built on `lxml.html`, which the port has
    /// no equivalent of.
    pub(crate) async fn _set_links_to_new_tab(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = recs;
        let mut p = Params::new(args, kwargs);
        let narration_html: Value = p.get("narration_html", Value::Bool(false))?;
        p.done()?;
        // Python: `if not isinstance(narration_html, (str, bytes)): return narration_html`
        if !matches!(narration_html, Value::Str(_) | Value::Binary(_)) {
            return Ok(Ret::Value(narration_html));
        }
        todo!(
            "TODO(port): account_move.py:4180 needs an HTML parser (Python lxml.html: html.fromstring/xpath/tostring; no such dependency in the workspace)"
        )
    }
}

odoo_orm::method! {
    /// `_get_unlink_logger_message()` (account_move.py:4187): before unlink,
    /// get a log message for audit trail if restricted. Logger is added here
    /// because in api ondelete, account.move.line is deleted, and we can't
    /// get total amount. `None` when there is nothing to log.
    pub(crate) async fn _get_unlink_logger_message(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let mut moves_details: Vec<String> = Vec::new();
        let restricted = recs
            .filtered(|move_recs| {
                Box::pin(async move {
                    let posted_before = move_recs.get("posted_before").await?;
                    let restrictive = move_recs.recs("company_id").await?.get("restrictive_audit_trail").await?;
                    Ok(posted_before.is_truthy() && restrictive.is_truthy())
                })
            })
            .await?;
        for move_recs in restricted.iter() {
            let currency_name = move_recs.recs("currency_id").await?.get("name").await?.to_string();
            let partner_display_name = move_recs.recs("partner_id").await?.get("display_name").await?.to_string();
            let amount_total = move_recs.get("amount_total").await?.to_f64().unwrap_or(0.0);
            let entry_details = format!(
                "{} ({}) amount {} {} and partner {}",
                move_recs.get("name").await?.to_string(),
                move_recs.id()?.to_value(),
                odoo::value::py_float_repr(amount_total),
                currency_name,
                partner_display_name,
            );
            // Python: `account_balances_per_account = defaultdict(float)` — the
            // insertion order of the accounts is kept.
            let mut account_balances: Vec<(Id, f64)> = Vec::new();
            for line in move_recs.recs("line_ids").await?.iter() {
                let account = line.recs("account_id").await?;
                let account_id = account.id()?;
                let balance = line.get("balance").await?.to_f64().unwrap_or(0.0);
                match account_balances.iter_mut().find(|(id, _balance)| id == &account_id) {
                    Some((_id, existing)) => *existing += balance,
                    None => account_balances.push((account_id, balance)),
                }
            }
            let mut account_details_lines: Vec<String> = Vec::new();
            for (account_id, balance) in &account_balances {
                let account = recs.env().model("account.account").browse(vec![account_id.clone()]);
                account_details_lines.push(format!(
                    "- {} ({}) with balance {} {}",
                    account.get("name").await?.to_string(),
                    account_id.to_value(),
                    odoo::value::py_float_repr(*balance),
                    currency_name,
                ));
            }
            moves_details.push(format!("{entry_details}\n{}", account_details_lines.join("\n")));
        }

        if moves_details.is_empty() {
            return Ok(Ret::None);
        }
        let user = recs.env().user();
        Ok(Ret::Value(Value::from(format!(
            "\nForce deleted Journal Entries by {} ({})\nEntries\n{}",
            user.get("name").await?.to_string(),
            user.id()?.to_value(),
            moves_details.join("\n"),
        ))))
    }
}

odoo_orm::method! {
    /// `_unlink_forbid_parts_of_chain()` — `@api.ondelete(at_uninstall=False)`
    /// (account_move.py:4213): for a user with Billing/Bookkeeper rights,
    /// when the fidu mode is deactivated, moves with a sequence number can
    /// only be deleted if they are the last element of a chain of sequence.
    /// If they are not, deleting them would create a gap. If the user really
    /// wants to do this, he still can explicitly empty the 'name' field of
    /// the move; but we discourage that practice. If a user is a Billing
    /// Administrator/Accountant or if fidu mode is activated, we show a
    /// warning, but they can delete the moves even if it creates a sequence
    /// gap.
    pub(crate) async fn _unlink_forbid_parts_of_chain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `self.env.user.has_group('account.group_account_manager')`
        let is_manager = ret_value(
            recs.env().user().call("has_group", &[v!("account.group_account_manager")], &Object::new()).await?,
            "res.users.has_group",
        )?
        .is_truthy();
        // Python: `any(self.company_id.mapped('document_sequence_editable'))`
        let any_editable = recs
            .recs("company_id")
            .await?
            .mapped("document_sequence_editable")
            .await?
            .iter()
            .any(Value::is_truthy);
        let force_delete = recs.env().context().get("force_delete").map(Value::is_truthy).unwrap_or(false);
        let chain_ok = ret_value(
            recs.call("check_move_sequence_chain", &[], &Object::new()).await?,
            "check_move_sequence_chain",
        )?
        .is_truthy();
        if !(is_manager || any_editable || force_delete || chain_ok) {
            return Err(OdooError::user(
                "You cannot delete this entry, as it has already consumed a sequence number and is not the last one in the chain. \
                 You should probably revert it instead.",
            ));
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_unlink_account_audit_trail_except_once_post()` —
    /// `@api.ondelete(at_uninstall=False)` (account_move.py:4233).
    pub(crate) async fn _unlink_account_audit_trail_except_once_post(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let force_delete = recs.env().context().get("force_delete").map(Value::is_truthy).unwrap_or(false);
        if !force_delete {
            let any_restricted = recs
                .filtered(|move_recs| {
                    Box::pin(async move {
                        let posted_before = move_recs.get("posted_before").await?;
                        let restrictive = move_recs.recs("company_id").await?.get("restrictive_audit_trail").await?;
                        Ok(posted_before.is_truthy() && restrictive.is_truthy())
                    })
                })
                .await?;
            if !any_restricted.is_empty() {
                return Err(OdooError::user(
                    "To keep the restrictive audit trail, you can not delete journal entries once they have been posted.\n\
                     Instead, you can cancel the journal entry.",
                ));
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `unlink()` (account_move.py:4243): no need to sync to delete
    /// everything; the lines are removed first and the sequence gap
    /// bookkeeping runs before.
    pub(crate) async fn unlink(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.call("_update_sequence_made_gap", &[], &vals! {"invalidate_current": true}).await?;
        // Python: `self = self.with_context(skip_invoice_sync=True, dynamic_unlink=True)`
        let self_with_context = recs.with_context(vals! {"skip_invoice_sync": true, "dynamic_unlink": true});
        let logger_message = ret_value(
            self_with_context.call("_get_unlink_logger_message", &[], &Object::new()).await?,
            "_get_unlink_logger_message",
        )?;
        let line_ids = self_with_context.recs("line_ids").await?;
        line_ids.call("remove_move_reconcile", &[], &Object::new()).await?;
        line_ids.call("unlink", &[], &Object::new()).await?;
        let res = cx.call_super(&self_with_context, args, kwargs).await?;
        // Python: `if logger_message: _logger.info(logger_message)`
        if logger_message.is_truthy() {
            odoo::logging::Logger::new(LOGGER_NAME).info(logger_message.to_string());
        }
        Ok(res)
    }
}

odoo_orm::method! {
    /// `_flush()` (account_move.py:4254): `_flush` writes every dirty
    /// `move_type`, `_check_document_tax_mode_set` needs their tax mode
    /// computed first.
    pub(crate) async fn _flush(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `self._fields['move_type'] in self.env._field_dirty`
        let move_type_dirty = recs
            .env()
            .field_dirty()
            .contains_key(&(recs.model_name().to_string(), "move_type".to_string()));
        if move_type_dirty {
            recs.call("_recompute_model", &[v!(["document_tax_mode"])], &Object::new()).await?;
        }
        cx.call_super(recs, args, kwargs).await
    }
}

odoo_orm::method! {
    /// `_compute_display_name()` —
    /// `@api.depends('partner_id', 'date', 'state', 'move_type')
    ///  @api.depends_context('input_full_display_name')` (account_move.py:4262).
    pub(crate) async fn _compute_display_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for move_recs in recs.iter() {
            let display_name = ret_value(
                move_recs
                    .call("_get_move_display_name", &[], &vals! {"show_ref": true})
                    .await?,
                "_get_move_display_name",
            )?;
            move_recs.set("display_name", display_name).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `onchange(values, field_names, fields_spec)` (account_move.py:4266):
    /// since only one field can be changed at the same time (the record is
    /// saved when changing tabs) we can avoid building the snapshots for the
    /// other field.
    pub(crate) async fn onchange(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let values: Object = p.get("values", Object::new())?;
        let field_names: Vec<String> = p.get("field_names", Vec::new())?;
        let fields_spec: Object = p.get("fields_spec", Object::new())?;
        p.done()?;

        let has_line_ids = field_names.iter().any(|name| name == "line_ids");
        let has_invoice_line_ids = field_names.iter().any(|name| name == "invoice_line_ids");
        let other = if has_line_ids {
            "invoice_line_ids"
        } else if has_invoice_line_ids {
            "line_ids"
        } else {
            ""
        };
        let (values, fields_spec) = if other.is_empty() {
            (values, fields_spec)
        } else {
            let mut values = values;
            values.shift_remove(other);
            let mut fields_spec = fields_spec;
            fields_spec.shift_remove(other);
            (values, fields_spec)
        };
        cx.call_super(
            recs,
            &[Value::Object(values), Value::from_vec(field_names.iter().map(|name| Value::from(name.as_str()))), Value::Object(fields_spec)],
            kwargs,
        )
        .await
    }
}

// The date parsing helper of `copy_data` and the logger name are tested here;
// the pieces of the file that need no ORM state.
#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    #[test]
    fn test_logger_name_matches_the_python_module() {
        // `_logger = logging.getLogger(__name__)` — the module path
        assert_eq!(LOGGER_NAME, "odoo.addons.account.models.account_move");
    }

    #[test]
    fn test_date_from_string_parses_server_dates() -> OdooResult<()> {
        // `fields.Date.to_date('2024-02-29')` of copy_data
        let date = date_from_string(&Value::from("2024-02-29"))?;
        assert_eq!(date, Some(NaiveDate::from_ymd_opt(2024, 2, 29).unwrap()));
        // `fields.Date.to_date(False)` is falsy
        assert_eq!(date_from_string(&Value::Bool(false))?, None);
        assert_eq!(date_from_string(&Value::Null)?, None);
        Ok(())
    }
}
