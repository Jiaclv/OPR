//! The parameter / source validation methods of `mail.thread`
//! (`mail_thread.py:3275-3450`): the allowed field names of the message
//! creation and of the log / notify shortcuts, the source-ref resolution of
//! the template-based posting, the scheduled-notification check and the
//! generic invalid-parameter guard.

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::shared::{ret_value, recs_parts_of_value};

method! {
    /// `_get_message_create_valid_field_names(self)` (mail_thread.py:3275):
    /// some fields should not be given when creating a mail.message from
    /// mail.thread main API methods (in addition to some API specific check).
    /// Those fields are generally used through UI or dedicated methods. We
    /// therefore give an allowed field names list. Python returns a set; the
    /// port keeps the written order (see the status file).
    pub async fn _get_message_create_valid_field_names(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Value(Value::from_vec(
            super::messages::MESSAGE_CREATE_VALID_FIELD_NAMES.iter().map(|name| Value::from(*name)).collect::<Vec<_>>(),
        )))
    }
}

method! {
    /// `_get_message_create_ignore_field_names(self)` (mail_thread.py:3311):
    /// some fields should be silently ignored when creating a mail.message,
    /// without raising an exception. Those fields are generally handled in
    /// _message_post_after_hook, which also receives message values.
    pub async fn _get_message_create_ignore_field_names(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Value(v!(["tracking_values"])))
    }
}

method! {
    /// `_get_message_parameters_updated_for_rendering(self, source_ref,
    /// source_template=False, source_view=False, render_values=None,
    /// **kwargs)` (mail_thread.py:3317): ease custom behavior when posting
    /// from a source by enabling inheritance.
    ///
    /// :return: the `(render_values, kwargs)` pair, as the tuple `Value` of
    ///     the dynamic-call boundary (`render_values` is `null` when absent).
    pub async fn _get_message_parameters_updated_for_rendering(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _source_ref: Value = p.get("source_ref", Value::Null)?;
        let _source_template: Value = p.get("source_template", Value::Bool(false))?;
        let _source_view: Value = p.get("source_view", Value::Bool(false))?;
        let render_values: Option<Value> = p.opt("render_values")?;
        let (_, extra_kwargs) = p.remaining();
        Ok(Ret::Value(Value::Tuple(vec![
            render_values.unwrap_or(Value::Null),
            Value::Object(extra_kwargs),
        ])))
    }
}

method! {
    /// `_get_source_from_ref(self, source_ref)` (mail_thread.py:3324): from a
    /// source_reference, return either a mail template, either an ir ui view.
    ///
    /// :return: a 2-items tuple ``(template, view)`` where one is a recordset
    ///   (may be void if ``source_ref`` is a void recordset, or a singleton)
    ///   and the other one is ``False``. Always only one is set, as source is
    ///   either a template, either a view.
    ///
    /// The port encodes the recordsets as the `(model_name, [ids])` tuples of
    /// the dynamic-call boundary (`False` when not matched); an empty
    /// recordset keeps its model name, so the "empty source" error matches
    /// the Python one.
    pub async fn _get_source_from_ref(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let source_ref: Value = p.get("source_ref", Value::Null)?;
        p.done()?;
        let mut template = Value::Bool(false);
        let mut view = Value::Bool(false);
        // the recordset truthiness of `if not template and not view`
        let mut template_truthy = false;
        let mut view_truthy = false;
        if let Some(xmlid) = source_ref.as_str() {
            // elif isinstance(source_ref, str):
            //   self.env['ir.model.data']._xmlid_to_res_model_res_id(source_ref,
            //   raise_if_not_found=True)
            let resolved = match recs
                .env()
                .model("ir.model.data")
                .call(
                    "_xmlid_to_res_model_res_id",
                    &[v!(xmlid)],
                    &vals! {"raise_if_not_found": true},
                )
                .await
            {
                Ok(ret) => ret_value(ret, "ir.model.data._xmlid_to_res_model_res_id")?,
                // except ValueError as e: raise ValueError('Invalid template
                // or view source Xml ID %(source_ref)s does not exist anymore')
                Err(OdooError::Internal(_)) => {
                    return Err(OdooError::internal(format!(
                        "Invalid template or view source Xml ID {xmlid} does not exist anymore"
                    )));
                }
                Err(err) => return Err(err),
            };
            let items = resolved.as_slice().ok_or_else(|| {
                OdooError::internal("_xmlid_to_res_model_res_id did not return a (model, res_id) pair")
            })?;
            let res_model = items[0].to_string();
            let res_id = items
                .get(1)
                .and_then(Value::as_i64)
                .ok_or_else(|| OdooError::internal("_xmlid_to_res_model_res_id did not return an id"))?;
            if res_model == "mail.template" {
                template = Value::Tuple(vec![v!("mail.template"), v!([res_id])]);
                template_truthy = true;
            } else if res_model == "ir.ui.view" {
                // sudo: read access on 'model_ir_ui_view' restricted to admins by default
                view = Value::Tuple(vec![v!("ir.ui.view"), v!([res_id])]);
                view_truthy = true;
            } else {
                return Err(OdooError::internal(format!(
                    "Invalid template or view source reference {}, is {} instead",
                    source_ref.py_repr(),
                    res_model,
                )));
            }
        } else if let Some((model, ids)) = recs_parts_of_value(&source_ref)? {
            // isinstance(source_ref, models.BaseModel)
            if model == "mail.template" {
                template = source_ref.clone();
                template_truthy = !ids.is_empty();
            } else if model == "ir.ui.view" {
                view = source_ref.clone();
                view_truthy = !ids.is_empty();
            } else {
                return Err(OdooError::internal(format!(
                    "Invalid template or view source record {}, is {} instead",
                    source_ref.py_repr(),
                    model,
                )));
            }
        } else {
            // Python: `source_ref` is neither a BaseModel nor a str — the
            // `False` encoding cannot say which source type was meant (see
            // the status file).
            return Err(OdooError::internal(format!(
                "Invalid template or view source {} (type {}), should be a record or an XMLID",
                source_ref.py_repr(),
                py_type_name(&source_ref),
            )));
        }
        if !template_truthy && !view_truthy {
            // source_type=_('template') if template is not False else _('view')
            let source_type = if matches!(template, Value::Tuple(_)) { "template" } else { "view" };
            return Err(OdooError::internal(format!(
                "Mailing or posting with a source should not be called with an empty {source_type}"
            )));
        }
        Ok(Ret::Value(Value::Tuple(vec![template, view])))
    }
}

/// The Python type name of a `Value` (`type(source_ref).__name__` of the
/// `stype=%(stype)s` error format).
fn py_type_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::Int(_) => "int",
        Value::Float(_) => "float",
        Value::Str(_) => "str",
        Value::Binary(_) => "bytes",
        Value::Date(_) => "date",
        Value::Datetime(_) => "datetime.datetime",
        Value::Timedelta(_) => "timedelta",
        Value::Array(_) => "list",
        Value::Tuple(_) => "tuple",
        Value::Object(_) => "dict",
    }
}

method! {
    /// `_get_log_valid_parameters(self)` (mail_thread.py:3380): some fields
    /// should not be given when creating a mail.message from logging shortcut
    /// (in addition to some API specific check). Those fields are generally
    /// dedicated to post / notify, not logs.
    pub async fn _get_log_valid_parameters(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Value(v!([])))
    }
}

method! {
    /// `_get_notify_valid_parameters(self)` (mail_thread.py:3386): several
    /// parameters exist for notification methods as business flows often want
    /// to customize the standard notification experience. In order to ease
    /// coding kwargs are frequently used. This method acts like a filter,
    /// allowing to spot parameters that are not supported. Python returns a
    /// set; the port keeps the written order (see the status file).
    pub async fn _get_notify_valid_parameters(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let mut valid: Vec<Value> = [
            "force_email_company",
            "force_email_lang",
            "force_footer",
            "force_header",
            "force_record_name",
            "force_send",
            "mail_auto_delete",
            "model_description",
            "notify_author",
            "notify_author_mention",
            "notify_skip_followers",
            "scheduled_date",
            "send_after_commit",
            "skip_existing",
            "subtitles",
        ]
        .iter()
        .map(|name| Value::from(*name))
        .collect();
        // limit mail headers to internal users
        let user_share = recs.env().user().get("share").await?;
        if !user_share.is_truthy() || recs.env().su() {
            valid.push(v!("mail_headers"));
        }
        Ok(Ret::Value(Value::from_vec(valid)))
    }
}

method! {
    /// `_is_notification_scheduled(self, notify_scheduled_date)`
    /// (mail_thread.py:3415), ``@api.model``: helper to check if notification
    /// are about to be scheduled. Eases overrides.
    ///
    /// :param notify_scheduled_date: value of 'scheduled_date' given in
    ///   notification parameters: arbitrary datetime (as a date, datetime or
    ///   a string), may be void. See 'MailMail._parse_scheduled_datetime()';
    ///
    /// :return: True if a valid datetime has been found and is in the future;
    ///   False otherwise.
    pub async fn _is_notification_scheduled(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mut notify_scheduled_date: Value = p.get("notify_scheduled_date", Value::Null)?;
        p.done()?;
        if notify_scheduled_date.is_truthy() {
            let parsed = ret_value(
                recs.env()
                    .model("mail.mail")
                    .call("_parse_scheduled_datetime", &[notify_scheduled_date.clone()], &Object::new())
                    .await?,
                "mail.mail._parse_scheduled_datetime",
            )?;
            // parsed_datetime.replace(tzinfo=None) if parsed_datetime else
            // False — the port's datetimes are naive UTC already, so the
            // replace is a no-op
            notify_scheduled_date = if parsed.is_truthy() { parsed } else { Value::Bool(false) };
        }
        // return notify_scheduled_date if notify_scheduled_date and
        // notify_scheduled_date > self.env.cr.now() else False
        if notify_scheduled_date.is_truthy() {
            let now = recs.env().cr().now().await?;
            if notify_scheduled_date.as_datetime().is_some_and(|parsed| parsed > now) {
                return Ok(Ret::Value(notify_scheduled_date));
            }
        }
        Ok(Ret::Value(Value::Bool(false)))
    }
}

method! {
    /// `_raise_for_invalid_parameters(self, parameter_names,
    /// forbidden_names=None, restricting_names=None)` (mail_thread.py:3432):
    /// helper to warn about invalid parameters (or fields).
    ///
    /// :param set parameter_names: a set of parameter names;
    /// :param set forbidden_names: set of parameter name that should not be
    ///   present in parameter_names;
    /// :param set restricting_names: set of parameters restricting given
    ///   parameter_names, parameters not belonging to this list are rejected;
    ///
    /// The sets travel as arrays of names (the Python set order is not
    /// observable through the joined message anyway).
    pub async fn _raise_for_invalid_parameters(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let parameter_names: Value = p.get("parameter_names", Value::Null)?;
        let forbidden: Option<Value> = p.opt("forbidden_names")?;
        let restricting: Option<Value> = p.opt("restricting_names")?;
        p.done()?;
        invalid_parameters_error(&parameter_names, forbidden.as_ref(), restricting.as_ref())?;
        Ok(Ret::None)
    }
}

/// The body of `_raise_for_invalid_parameters` (mail_thread.py:3441-3450) —
/// the guard does not use ``self``.
pub(crate) fn invalid_parameters_error(
    parameter_names: &Value,
    forbidden: Option<&Value>,
    restricting: Option<&Value>,
) -> OdooResult<()> {
    let names_of =
        |value: Option<&Value>| -> Vec<String> {
            value
                .and_then(Value::as_slice)
                .map(|items| items.iter().filter_map(Value::as_str).map(str::to_string).collect())
                .unwrap_or_default()
        };
    let parameter_names = names_of(Some(parameter_names));
    let forbidden = names_of(forbidden);
    let restricting = names_of(restricting);
    let mut conflicting_names: Vec<String> = Vec::new();
    if !forbidden.is_empty() {
        // conflicting_names = parameter_names & forbidden_names
        for name in &parameter_names {
            if forbidden.contains(name) && !conflicting_names.contains(name) {
                conflicting_names.push(name.clone());
            }
        }
    } else if !restricting.is_empty() {
        // conflicting_names = parameter_names - restricting_names
        for name in &parameter_names {
            if !restricting.contains(name) && !conflicting_names.contains(name) {
                conflicting_names.push(name.clone());
            }
        }
    }
    if !conflicting_names.is_empty() {
        return Err(OdooError::internal(format!(
            "Those values are not supported when posting or notifying: {}",
            conflicting_names.join(", ")
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_raise_for_invalid_parameters_shapes() {
        // the intersection branch (forbidden_names)
        let error = invalid_parameters_error(&v!(["a", "b"]), Some(&v!(["a"])), None)
            .expect_err("the forbidden name conflicts");
        assert!(format!("{error}").contains("a"));
        // the difference branch (restricting_names)
        let error = invalid_parameters_error(&v!(["a", "b"]), None, Some(&v!(["a"])))
            .expect_err("the unlisted name conflicts");
        assert!(format!("{error}").contains("b"));
        assert!(!format!("{error}").contains("b, a"));
        // no conflict: the message is not raised
        assert!(invalid_parameters_error(&v!(["a"]), Some(&v!(["b"])), None).is_ok());
        // an empty restricting list is falsy in Python: no rejection
        assert!(invalid_parameters_error(&v!(["a"]), None, Some(&v!([]))).is_ok());
        // the Python type names of the source error format
        assert_eq!(py_type_name(&Value::Null), "NoneType");
        assert_eq!(py_type_name(&Value::Bool(false)), "bool");
        assert_eq!(py_type_name(&v!([1])), "list");
        assert_eq!(py_type_name(&Value::Tuple(vec![v!(1)])), "tuple");
        assert_eq!(py_type_name(&v!({})), "dict");
    }
}
