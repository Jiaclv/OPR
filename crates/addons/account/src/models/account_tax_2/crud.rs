//! `_sanitize_vals`, `create` and `write` of `account_tax.py` (lines 598-652).

use std::sync::LazyLock;

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_orm::records::ContextReplace;
use regex::Regex;

/// `r'<[^>]+>'` (account_tax.py:608): any HTML tag, to detect a description
/// already carrying markup.
static HTML_TAG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").expect("html tag regex"));

method! {
    /// `_sanitize_vals(vals)`: normalize the create/write values.
    /// (account_tax.py:598)
    pub async fn _sanitize_vals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Value = p.get("vals", Value::Null)?;
        p.done()?;
        Ok(Ret::Value(sanitize_vals(recs, &vals).await?))
    }
}

/// The body of `_sanitize_vals`.
async fn sanitize_vals(recs: &Records, vals: &Value) -> OdooResult<Value> {
    let mut sanitized = match vals {
        Value::Object(sanitized) => sanitized.clone(),
        _ => return Err(OdooError::internal("_sanitize_vals() expects a dict of values")),
    };

    // Wrap plain text in <div> if description has no HTML tags to avoid the
    // padding with automatically added <p>
    if sanitized.get("description").map(Value::is_truthy).unwrap_or(false) {
        let description = sanitized.get("description").cloned().unwrap_or(Value::Null);
        let adapted = adapt_translated_field_value(recs, &description).await?;
        sanitized.insert("description".to_string(), adapted);
    }

    // Allow to provide invoice_repartition_line_ids and
    // refund_repartition_line_ids by dispatching them correctly in the
    // repartition_line_ids
    if sanitized.contains_key("repartition_line_ids")
        && (sanitized.contains_key("invoice_repartition_line_ids")
            || sanitized.contains_key("refund_repartition_line_ids"))
    {
        sanitized.shift_remove("repartition_line_ids");
    }
    for doc_type in ["invoice", "refund"] {
        let fname = format!("{doc_type}_repartition_line_ids");
        if !sanitized.contains_key(&fname) {
            continue;
        }
        let commands_value = sanitized.get(&fname).cloned().unwrap_or(Value::Null);
        {
            let repartition = sanitized
                .entry("repartition_line_ids".to_string())
                .or_insert_with(|| Value::Array(Vec::new()));
            let Value::Array(repartition_items) = repartition else {
                return Err(OdooError::internal("repartition_line_ids must be a list of commands"));
            };
            for command_vals in commands_value.as_slice().unwrap_or(&[]) {
                let items = command_vals.as_slice().ok_or_else(|| {
                    OdooError::internal(format!("invalid one2many command {}", command_vals.py_repr()))
                })?;
                let code = items.first().and_then(Value::as_i64).unwrap_or(-1);
                if code == Command::Create.code() {
                    let mut merged = Object::new();
                    merged.insert("document_type".to_string(), Value::from(doc_type));
                    let values = items.get(2).and_then(Value::as_object).cloned().unwrap_or_default();
                    for (key, value) in values {
                        merged.insert(key, value);
                    }
                    repartition_items.push(Value::from_vec(vec![
                        Value::Int(Command::Create.code()),
                        Value::Int(0),
                        Value::Object(merged),
                    ]));
                } else if code == Command::Update.code() {
                    let mut merged = Object::new();
                    merged.insert("document_type".to_string(), Value::from(doc_type));
                    let values = items.get(2).and_then(Value::as_object).cloned().unwrap_or_default();
                    for (key, value) in values {
                        merged.insert(key, value);
                    }
                    repartition_items.push(Value::from_vec(vec![
                        Value::Int(Command::Update.code()),
                        items.get(1).cloned().unwrap_or(Value::Bool(false)),
                        Value::Object(merged),
                    ]));
                } else {
                    repartition_items.push(command_vals.clone());
                }
            }
        }
        sanitized.insert(fname, Value::Array(Vec::new()));
    }
    Ok(Value::Object(sanitized))
}

/// `adapt_translated_field_value(self.env, self._fields["description"],
/// value, adapter)` (tools/translate.py:930): apply the `<div>` adapter to a
/// translated field value — a plain string (single language) or a dict of
/// `{lang: value}`; `None`/`False` pass through. The `StoredTranslations`
/// cache-validation branch of the Python helper belongs to the not-yet-ported
/// translation machinery; the port keeps the dict/str cases.
async fn adapt_translated_field_value(recs: &Records, val: &Value) -> OdooResult<Value> {
    if val.is_null() || val == &Value::Bool(false) {
        return Ok(val.clone());
    }
    let adapter = |_lang: &str, value: &str| -> String {
        if HTML_TAG_RE.is_match(value) {
            value.to_string()
        } else {
            format!("<div>{value}</div>")
        }
    };
    match val {
        Value::Str(value) => {
            let lang = recs.env().lang().await?.unwrap_or_else(|| "en_US".to_string());
            Ok(Value::from(adapter(&lang, value)))
        }
        Value::Object(values) => {
            let mut adapted = Object::new();
            for (lang, value) in values {
                let value = value.as_str().ok_or_else(|| {
                    OdooError::internal("adapt_translated_field_value: translation values must be strings")
                })?;
                let valid = lang == "en_US"
                    || super::call_value(
                        recs.model("res.lang")
                            .call("_lang_get", &[Value::from(lang.as_str())], &Object::new())
                            .await?,
                    )
                    .is_truthy();
                if valid {
                    adapted.insert(lang.clone(), Value::from(adapter(lang, value)));
                }
            }
            Ok(Value::Object(adapted))
        }
        _ => Err(OdooError::internal(
            "adapt_translated_field_value: unsupported value (expected a string or a dict of languages)",
        )),
    }
}

method! {
    /// `create(vals_list)` — `@api.model_create_multi` (account_tax.py:632).
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list: Value = p.get("vals_list", Value::Null)?;
        p.done()?;
        // self.env.cr.cache.pop('retrieved_tax_map', None)
        recs.env()
            .cr()
            .cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove("retrieved_tax_map");
        // Remove all 'default_*' keys from the context except
        // 'default_type_tax_use' so that taxes quick-created from views retain
        // the expected tax type.
        let mut context = Object::new();
        for (key, value) in recs.env().context() {
            if !key.starts_with("default_") || key == "default_type_tax_use" {
                context.insert(key.clone(), value.clone());
            }
        }
        context.insert(
            "mail_create_nosubscribe".to_string(),
            v!(true), // At create or message_post, do not subscribe the current user to the record thread
        );
        context.insert(
            "mail_auto_subscribe_no_notify".to_string(),
            v!(true), // Do no notify users set as followers of the mail thread
        );
        context.insert(
            "mail_create_nolog".to_string(),
            v!(true), // At create, do not log the automatic "<Document> created" message
        );
        context.insert(
            "from_account_tax_creation".to_string(),
            v!(true), // At create, skip some usage consistency checks
        );
        let vals_list = match &vals_list {
            Value::Object(_) => vec![vals_list.clone()],
            Value::Array(_) | Value::Tuple(_) => vals_list
                .as_slice()
                .map(<[Value]>::to_vec)
                .unwrap_or_default(),
            _ => {
                return Err(OdooError::internal(
                    "create() expects a dict or a list of dicts of values",
                ));
            }
        };
        let mut sanitized_list = Vec::new();
        for vals in &vals_list {
            sanitized_list.push(sanitize_vals(recs, vals).await?);
        }
        // taxes = super(AccountTax, self.with_context(context)).create(...)
        let taxes = cx
            .call_super(
                &recs.with_context(ContextReplace(context)),
                &[Value::Array(sanitized_list)],
                kwargs,
            )
            .await?;
        let taxes = match taxes {
            Ret::Records(taxes) => taxes,
            _ => return Err(OdooError::internal("super().create() did not return a recordset")),
        };
        // return taxes.with_context(self.env.context)
        Ok(Ret::Records(taxes.with_context(ContextReplace(recs.env().context().clone()))))
    }
}

method! {
    /// `write(vals)` (account_tax.py:650).
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Value = p.get("vals", Value::Null)?;
        p.done()?;
        // self.env.cr.cache.pop('retrieved_tax_map', None)
        recs.env()
            .cr()
            .cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove("retrieved_tax_map");
        let sanitized = sanitize_vals(recs, &vals).await?;
        cx.call_super(recs, &[sanitized], kwargs).await
    }
}
