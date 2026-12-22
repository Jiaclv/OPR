//! Port of `odoo/addons/account/models/account_move_send.py`, the generation
//! entry points (lines 817-925) (unit
//! account-mdl-account_move_line_tax_details): `_check_sending_data`,
//! `_generate_and_send_invoices_post_commit`, the `@after_commit`
//! `_generate_and_send_pending_invoices` and `_generate_and_send_invoices`.

use odoo::prelude::*;

use odoo_orm::environments::Environment;
use odoo_orm::fields::{FieldArgs, SelectionSpec};
use odoo_orm::identifiers::Id;
use odoo_orm::method::{Params, Ret};
use odoo_orm::records::Records;

use super::shared::{browse_arg, call_optional_value, call_value, rec_ids_value, LOGGER_NAME, MovesData};

use super::documents::get_truthy;

// ---------------------------------------------------------------------------
// `_check_sending_data` (account_move_send.py:817).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_check_sending_data(self, moves, **custom_settings)` — no `@api.model`
    /// decorator in the Python source (account_move_send.py:817): assert the
    /// data provided to _generate_and_send_invoices are correct. This is a
    /// security in case the method is called directly without going through
    /// the wizards.
    pub async fn _check_sending_data(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let moves_value: Value = p.get("moves", Value::Bool(false))?;
        let (remaining_args, custom_settings) = p.remaining(); // **custom_settings
        if !remaining_args.is_empty() {
            return Err(OdooError::internal(format!(
                "_check_sending_data() got {} unexpected positional argument(s)",
                remaining_args.len()
            )));
        }
        let moves = browse_arg(recs, "account.move", &moves_value);
        let moves_ids = rec_ids_value(&moves)?;
        // self._check_move_constraints(moves)
        recs.call("_check_move_constraints", &[moves_ids.clone()], &Object::new()).await?;
        // self._check_invoice_report(moves, **custom_settings)
        recs.call("_check_invoice_report", &[moves_ids.clone()], &custom_settings).await?;
        // assert all(
        //     sending_method in dict(self.env['res.partner']._fields['invoice_sending_method'].selection)
        //     for sending_method in custom_settings.get('sending_methods', [])
        // ) if 'sending_methods' in custom_settings else True
        if custom_settings.contains_key("sending_methods") {
            let sending_methods = custom_settings.get("sending_methods").cloned().unwrap_or(Value::Null);
            let selection_values = invoice_sending_method_values(recs).await?;
            for sending_method in sending_methods.as_slice().unwrap_or_default() {
                if !selection_values.iter().any(|value| value.py_eq(sending_method)) {
                    return Err(OdooError::internal(format!(
                        "AssertionError: {} is not an invoice_sending_method of res.partner",
                        sending_method.py_repr()
                    )));
                }
            }
        }
        Ok(Ret::None)
    }
}

/// `dict(self.env['res.partner']._fields['invoice_sending_method'].selection)`:
/// the keys of the selection of the field (the method-named selections are
/// resolved through a call, as `fields.Selection._get_selection_values` does).
async fn invoice_sending_method_values(recs: &Records) -> OdooResult<Vec<Value>> {
    let partner_model = recs.model("res.partner");
    let field = partner_model.class().get_field("invoice_sending_method")?;
    let FieldArgs::Selection { selection, .. } = &field.args else {
        return Err(OdooError::internal(
            "res.partner._fields['invoice_sending_method'] is not a Selection field",
        ));
    };
    match selection {
        Some(SelectionSpec::Static(pairs)) => {
            Ok(pairs.iter().map(|(value, _label)| Value::from(value.as_str())).collect())
        }
        Some(SelectionSpec::Method(method_name)) => {
            let selection = call_value(partner_model.call(method_name, &[], &Object::new()).await?);
            Ok(selection
                .as_slice()
                .unwrap_or_default()
                .iter()
                .map(|pair| pair.idx(0).cloned().unwrap_or(Value::Null))
                .collect())
        }
        None => Err(OdooError::internal(
            "res.partner._fields['invoice_sending_method'] has no selection",
        )),
    }
}

// ---------------------------------------------------------------------------
// `_generate_and_send_invoices_post_commit` (account_move_send.py:828).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_generate_and_send_invoices_post_commit(self, moves, **kwargs)`
    /// (`@api.model`, account_move_send.py:829): generate and send the moves
    /// once the current transaction is committed. The moves are flagged as
    /// being sent in the current transaction, so that the ones that could not
    /// be sent after the commit (locked or failing) are processed later by the
    /// sending cron. :param moves: account.move to process. :param kwargs: see
    /// `_generate_and_send_invoices`.
    pub async fn _generate_and_send_invoices_post_commit(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let moves_value: Value = p.get("moves", Value::Bool(false))?;
        let (remaining_args, call_kwargs) = p.remaining(); // **kwargs
        if !remaining_args.is_empty() {
            return Err(OdooError::internal(format!(
                "_generate_and_send_invoices_post_commit() got {} unexpected positional argument(s)",
                remaining_args.len()
            )));
        }
        let moves = browse_arg(recs, "account.move", &moves_value);
        // moves.filtered(lambda m: not m.sending_data).sending_data = {
        //     'author_user_id': self.env.user.id,
        //     'author_partner_id': self.env.user.partner_id.id,
        // }
        let mut without_sending_data: Vec<Id> = Vec::new();
        for move_ in moves.iter() {
            if !move_.get("sending_data").await?.is_truthy() {
                without_sending_data.extend(move_.ids().iter().cloned());
            }
        }
        let user = recs.env().user();
        let author_user_id = user.ids().first().map(Id::to_value).unwrap_or(Value::Bool(false));
        let author_partner_id = user
            .recs("partner_id")
            .await?
            .ids()
            .first()
            .map(Id::to_value)
            .unwrap_or(Value::Bool(false));
        let mut sending_data = Object::new();
        sending_data.insert("author_user_id".to_string(), author_user_id);
        sending_data.insert("author_partner_id".to_string(), author_partner_id);
        recs
            .model("account.move")
            .browse(without_sending_data)
            .set("sending_data", Value::Object(sending_data))
            .await?;
        // self._generate_and_send_pending_invoices(moves, **kwargs)
        recs.call("_generate_and_send_pending_invoices", &[rec_ids_value(&moves)?], &call_kwargs).await?;
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// `_generate_and_send_pending_invoices` (account_move_send.py:842-858), with
// the `@after_commit` decoration of `account/tools/after_commit.py`.
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_generate_and_send_pending_invoices(self, moves, from_cron=False, allow_raising=True, allow_fallback_pdf=False, **custom_settings)`
    /// (`@api.model` + `@after_commit`, account_move_send.py:844): the body
    /// runs in a new cursor after the current transaction is committed (or
    /// directly when committing is not allowed, like during the tests) — see
    /// `account/tools/after_commit.py`, whose decorator is ported here.
    pub async fn _generate_and_send_pending_invoices(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let moves_value: Value = p.get("moves", Value::Bool(false))?;
        let from_cron: bool = p.get("from_cron", false)?;
        let allow_raising: bool = p.get("allow_raising", true)?;
        let allow_fallback_pdf: bool = p.get("allow_fallback_pdf", false)?;
        let (remaining_args, custom_settings) = p.remaining(); // **custom_settings
        if !remaining_args.is_empty() {
            return Err(OdooError::internal(format!(
                "_generate_and_send_pending_invoices() got {} unexpected positional argument(s)",
                remaining_args.len()
            )));
        }
        let moves = browse_arg(recs, "account.move", &moves_value);
        if can_commit() {
            // @after_commit:
            // @self.env.cr.postcommit.add
            // def called_after(): ... func(with_cr(self), *(with_cr(arg) ...), ...)
            let recs = recs.clone();
            let env = recs.env().clone();
            let registry = recs.env().registry().clone();
            let postcommit = recs.env().cr().postcommit.clone();
            postcommit.add(move || {
                Box::pin(async move {
                    let result = run_after_commit(
                        &recs,
                        &env,
                        &registry,
                        &moves,
                        from_cron,
                        allow_raising,
                        allow_fallback_pdf,
                        &custom_settings,
                    )
                    .await;
                    // Errors are logged, not raised, as the transaction that
                    // triggered the call is already committed.
                    if let Err(err) = result {
                        odoo::logging::Logger::new(LOGGER_NAME).error(format!(
                            "Error in post-commit call of \
                             AccountMoveSend._generate_and_send_pending_invoices: {err}",
                        ));
                    }
                    Ok(())
                })
            });
            Ok(Ret::None)
        } else {
            generate_and_send_pending_invoices_body(recs, &moves, from_cron, allow_raising, allow_fallback_pdf, &custom_settings)
                .await?;
            Ok(Ret::None)
        }
    }
}

/// `if self.env['account.move']._can_commit()` of the `after_commit`
/// decorator (`account/tools/after_commit.py:22`).
fn can_commit() -> bool {
    super::documents::can_commit_impl()
}

/// The `with self.env.registry.cursor() as cr:` body of the `after_commit`
/// decorator: run the inner body on a new cursor of the registry, with the
/// recordsets bound to it, and commit (Python's `registry.cursor()`
/// context manager commits on a clean exit; an error rolls back).
#[allow(clippy::too_many_arguments)]
async fn run_after_commit(
    recs: &Records,
    env: &Environment,
    registry: &std::sync::Arc<odoo_orm::registry::Registry>,
    moves: &Records,
    from_cron: bool,
    allow_raising: bool,
    allow_fallback_pdf: bool,
    custom_settings: &Object,
) -> OdooResult<()> {
    // with self.env.registry.cursor() as cr:
    let cr = registry.cursor(false).await?;
    // def with_cr(value): if isinstance(value, models.BaseModel):
    //         return value.with_env(value.env(cr=cr))
    let new_env = Environment::new(
        cr,
        env.uid(),
        env.context().clone(),
        env.su(),
        std::sync::Arc::clone(registry),
    )?;
    let recs_on_cr = recs.with_env(new_env.clone());
    let moves_on_cr = moves.with_env(new_env.clone());
    let result = generate_and_send_pending_invoices_body(
        &recs_on_cr,
        &moves_on_cr,
        from_cron,
        allow_raising,
        allow_fallback_pdf,
        custom_settings,
    )
    .await;
    match result {
        Ok(()) => {
            // the `with registry.cursor()` context manager commits on a clean exit
            new_env.cr().commit().await?;
            Ok(())
        }
        Err(err) => Err(err),
    }
}

/// The body of `_generate_and_send_pending_invoices`
/// (account_move_send.py:844-858), under the `@after_commit` decoration.
pub(crate) async fn generate_and_send_pending_invoices_body(
    recs: &Records,
    moves: &Records,
    from_cron: bool,
    allow_raising: bool,
    allow_fallback_pdf: bool,
    custom_settings: &Object,
) -> OdooResult<()> {
    // moves = moves.try_lock_for_update().filtered('sending_data')
    let moves = moves.try_lock_for_update(false, None).await?;
    let moves = moves.filtered_field("sending_data").await?;
    if moves.is_empty() {
        return Ok(());
    }
    if allow_fallback_pdf {
        moves.set("is_move_sent", true).await?;
    }
    // self._generate_and_send_invoices(moves, from_cron=..., allow_raising=...,
    //         allow_fallback_pdf=..., **custom_settings)
    let mut call_kwargs = custom_settings.clone();
    call_kwargs.insert("from_cron".to_string(), Value::from(from_cron));
    call_kwargs.insert("allow_raising".to_string(), Value::from(allow_raising));
    call_kwargs.insert("allow_fallback_pdf".to_string(), Value::from(allow_fallback_pdf));
    recs.call("_generate_and_send_invoices", &[rec_ids_value(&moves)?], &call_kwargs).await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// `_generate_and_send_invoices` (account_move_send.py:860-925).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// `_generate_and_send_invoices(self, moves, from_cron=False, allow_raising=True, allow_fallback_pdf=False, **custom_settings)`
    /// (`@api.model`, account_move_send.py:861): generate and send the moves
    /// given custom_settings if provided, else their default configuration set
    /// on related partner/company. :param moves: account.move to process.
    /// :param from_cron: whether the processing comes from a cron. :param
    /// allow_raising: whether the process can raise errors, or should log them
    /// on the move's chatter. :param allow_fallback_pdf: In case of error when
    /// generating the documents for invoices, generate a proforma PDF report
    /// instead. :param custom_settings: settings to apply instead of related
    /// partner's defaults settings.
    pub async fn _generate_and_send_invoices(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let moves_value: Value = p.get("moves", Value::Bool(false))?;
        let from_cron: bool = p.get("from_cron", false)?;
        let allow_raising: bool = p.get("allow_raising", true)?;
        let allow_fallback_pdf: bool = p.get("allow_fallback_pdf", false)?;
        let (remaining_args, custom_settings) = p.remaining(); // **custom_settings
        if !remaining_args.is_empty() {
            return Err(OdooError::internal(format!(
                "_generate_and_send_invoices() got {} unexpected positional argument(s)",
                remaining_args.len()
            )));
        }
        let moves = browse_arg(recs, "account.move", &moves_value);

        // self._check_sending_data(moves, **custom_settings)
        recs.call("_check_sending_data", &[rec_ids_value(&moves)?], &custom_settings).await?;
        // moves_data = {move.sudo(): {**self._get_default_sending_settings(move,
        //         from_cron=from_cron, **custom_settings)} for move_ in moves}
        // (the sudo of the key records has no effect on the port's lookups,
        // which match by ids, like Python's recordset equality)
        let mut moves_data = MovesData::new();
        for move_ in moves.iter() {
            let mut settings_kwargs = custom_settings.clone();
            settings_kwargs.insert("from_cron".to_string(), Value::from(from_cron));
            let settings = call_value(
                recs.call("_get_default_sending_settings", &[rec_ids_value(&move_)?], &settings_kwargs).await?,
            );
            moves_data.insert(move_.clone(), Object::from_value(&settings)?);
        }

        // moves_without_sending_method = self.env['account.move']
        let mut without_sending_method_ids: Vec<Id> = Vec::new();
        if from_cron {
            // moves_without_sending_method = moves.filtered(
            //     lambda move: not moves_data[move]['extra_edis']
            //     and not self._get_applicable_sending_methods(move, moves_data[move]))
            for move_ in moves.iter() {
                let move_data = moves_data.get_or_err(&move_, "moves_data")?;
                if get_truthy(move_data, "extra_edis") {
                    continue;
                }
                let applicable = call_value(
                    recs
                        .call(
                            "_get_applicable_sending_methods",
                            &[rec_ids_value(&move_)?, Value::Object(move_data.clone())],
                            &Object::new(),
                        )
                        .await?,
                );
                if !applicable.is_truthy() {
                    without_sending_method_ids.extend(move_.ids().iter().cloned());
                }
            }
        }
        let moves_without_sending_method = recs.model("account.move").browse(without_sending_method_ids);

        // Generate all invoice documents (PDF and electronic documents if relevant).
        // self._generate_invoice_documents(moves_data, allow_fallback_pdf=allow_fallback_pdf)
        let mut documents_kwargs = Object::new();
        documents_kwargs.insert("allow_fallback_pdf".to_string(), Value::from(allow_fallback_pdf));
        let updated = call_optional_value(
            recs
                .call("_generate_invoice_documents", &[moves_data.to_value()?], &documents_kwargs)
                .await?,
        );
        if updated.is_truthy() {
            let refreshed = MovesData::from_value(&updated, &recs.model("account.move"))?;
            moves_data.merge(&refreshed);
        }

        // for move_ in moves_without_sending_method:
        //     if not moves_data[move].get('error'):
        //         moves_data[move]['error'] = {...}
        for move_ in moves_without_sending_method.iter() {
            let move_data = moves_data.get_mut_or_err(&move_, "moves_data")?;
            if !get_truthy(move_data, "error") {
                let mut error = Object::new();
                error.insert("error_title".to_string(), v!("Invoice generated but not sent."));
                error.insert(
                    "errors".to_string(),
                    v!([
                        "No valid sending method could be applied, so this invoice was not sent \
                         automatically. Please configure a sending method and send it manually."
                    ]),
                );
                move_data.insert("error".to_string(), Value::Object(error));
            }
        }

        // Manage errors.
        // errors = {move: move_data for move, move_data in moves_data.items()
        //         if move_data.get('error')}
        let error_selection: Vec<usize> = (0..moves_data.len())
            .filter(|&index| get_truthy(&moves_data.entry(index).1, "error"))
            .collect();
        // if errors:
        //     self._hook_if_errors(errors, allow_raising=not from_cron and not allow_fallback_pdf and allow_raising)
        if !error_selection.is_empty() {
            let mut errors_kwargs = Object::new();
            errors_kwargs.insert(
                "allow_raising".to_string(),
                Value::from(!from_cron && !allow_fallback_pdf && allow_raising),
            );
            recs
                .call("_hook_if_errors", &[moves_data.subset_value(&error_selection)?], &errors_kwargs)
                .await?;
        }

        // Fallback in case of error.
        // errors = {move: move_data for move, move_data in moves_data.items()
        //         if move_data.get('error')}
        let error_selection: Vec<usize> = (0..moves_data.len())
            .filter(|&index| get_truthy(&moves_data.entry(index).1, "error"))
            .collect();
        // if allow_fallback_pdf and errors:
        //     self._generate_invoice_fallback_documents(errors)
        if allow_fallback_pdf && !error_selection.is_empty() {
            let updated = call_optional_value(
                recs
                    .call("_generate_invoice_fallback_documents", &[moves_data.subset_value(&error_selection)?], &Object::new())
                    .await?,
            );
            if updated.is_truthy() {
                let refreshed = MovesData::from_value(&updated, &recs.model("account.move"))?;
                moves_data.merge(&refreshed);
            }
        }

        // Successfully generated a PDF - Process sending.
        // success = {move: move_data for move, move_data in moves_data.items()
        //         if not move_data.get('error')}
        let success_selection: Vec<usize> = (0..moves_data.len())
            .filter(|&index| !get_truthy(&moves_data.entry(index).1, "error"))
            .collect();
        // if success: self._hook_if_success(success, from_cron=from_cron)
        if !success_selection.is_empty() {
            let mut success_kwargs = Object::new();
            success_kwargs.insert("from_cron".to_string(), Value::from(from_cron));
            recs
                .call("_hook_if_success", &[moves_data.subset_value(&success_selection)?], &success_kwargs)
                .await?;
        }

        // Update sending data of moves
        // for move, move_data in moves_data.items():
        //     # We keep the sending_data, so it will be retried
        //     if from_cron and move_data.get('error', {}).get('retry'): continue
        //     move.sending_data = False
        for index in 0..moves_data.len() {
            let (move_, move_data) = moves_data.entry(index);
            let retry = move_data
                .get("error")
                .and_then(|error| error.get("retry"))
                .is_some_and(|value| value.is_truthy());
            if from_cron && retry {
                continue;
            }
            move_.set("sending_data", Value::Bool(false)).await?;
        }

        // Return generated attachments.
        // attachments = self.env['ir.attachment']
        let mut attachments = recs.model("ir.attachment").browse(());
        for &index in &success_selection {
            let (move_, move_data) = moves_data.entry(index);
            let move_ids = rec_ids_value(move_)?;
            // extra_attachments = self._get_invoice_extra_attachments(move)
            let extra_attachments = super::shared::call_recs(
                recs.call("_get_invoice_extra_attachments", &[move_ids], &Object::new()).await?,
                &recs.model("ir.attachment"),
            );
            // attachments += extra_attachments or move_data.get(
            //         'proforma_pdf_attachment', self.env['ir.attachment'])
            let to_add = if !extra_attachments.is_empty() {
                extra_attachments
            } else {
                match move_data.get("proforma_pdf_attachment") {
                    Some(value) => browse_arg(recs, "ir.attachment", value),
                    None => recs.model("ir.attachment").browse(()),
                }
            };
            attachments = attachments.concat_one(&to_add)?;
        }

        Ok(Ret::Records(attachments))
    }
}
