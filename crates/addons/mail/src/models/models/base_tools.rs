//! Port of the small tools of `odoo/addons/mail/models/models.py` (unit
//! mail-mdl-models): `_get_default_activity_view`, `_get_html_link`,
//! `_get_html_link_with_href`, `_get_backend_root_menu_ids`,
//! `_find_value_from_field_path` and `_mail_get_timezone`. They are registered
//! on `Base` by the sibling module `base`.

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::method::Ret;
use odoo_orm::prelude::*;

use super::ret_value;

/// `werkzeug.urls.url_encode(mapping)`: the query-string encoding of the
/// ported `_get_html_link_with_href` (quote-plus: space becomes `+`, the
/// unreserved characters stay, everything else is percent-encoded).
fn url_encode(mapping: &[(&str, String)]) -> String {
    let mut pairs = Vec::with_capacity(mapping.len());
    for (key, value) in mapping {
        pairs.push(format!("{}={}", quote_plus(key), quote_plus(value)));
    }
    pairs.join("&")
}

/// `urllib.parse.quote_plus` for one component.
fn quote_plus(text: &str) -> String {
    let mut encoded = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'.' | b'-' | b'*' | b'_' => {
                encoded.push(byte as char)
            }
            b' ' => encoded.push('+'),
            _ => encoded.push_str(&format!("%{byte:02X}")),
        }
    }
    encoded
}

/// The `Value` a `_find_value_from_field_path` selection export carries.
fn export_value_to_string(value: Value) -> String {
    value.to_string()
}

method! {
    /// `_get_default_activity_view(self)` (models.py:748), `@api.model`:
    /// generates an empty activity view.
    ///
    /// :returns: a activity view as an lxml document (the port returns the
    ///   serialized XML, the shape the ported view archs travel in).
    pub async fn _get_default_activity_view(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // field = E.field(name=self._rec_name_fallback())
        let rec_name = ret_value(
            recs.call("_rec_name_fallback", &[], &Object::new()).await?,
            "Base._rec_name_fallback",
        )?
        .to_string();
        // self._description
        let description = recs.class().description().to_string();
        // E.div(field, {'t-name': "activity-box"}) -> E.templates(...) ->
        // E.activity(templates, string=self._description) — the serialization
        // of the lxml builders, attribute values escaped like lxml does
        let activity = format!(
            "<activity string=\"{}\"><templates><div t-name=\"activity-box\"><field name=\"{}\"/></div></templates></activity>",
            xml_attr_escape(&description),
            xml_attr_escape(&rec_name),
        );
        Ok(Ret::Value(Value::from(activity)))
    }
}

/// The attribute escaping of the lxml serializer (`&`, `<`, `>` and `"`).
fn xml_attr_escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

method! {
    /// `_get_html_link(self, title=None, extra_classes=None)` (models.py:798):
    /// generate the record html reference for chatter use.
    ///
    /// :param str title: optional reference title, the record display_name is
    ///   used if not provided. The title/display_name will be escaped.
    /// :param str extra_classes: optional additional CSS classes to add to the
    ///   link
    /// :returns: generated html reference,
    ///   in the format <a href data-oe-model="..." data-oe-id="...">title</a>
    ///   (the port returns the plain HTML string, see the status file)
    pub async fn _get_html_link(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let title: Value = p.opt("title")?.unwrap_or(Value::Null);
        let extra_classes: Value = p.opt("extra_classes")?.unwrap_or(Value::Null);
        p.done()?;
        recs.ensure_one()?;
        // classes = f" class={extra_classes}" if extra_classes else ""
        let classes = if extra_classes.is_truthy() {
            format!(" class={}", extra_classes.to_string())
        } else {
            String::new()
        };
        // Markup(...) % (...) — markupsafe escapes every substituted value
        let title = if title.is_truthy() { title } else { recs.get("display_name").await? };
        Ok(Ret::Value(Value::from(format!(
            "<a href=# data-oe-model='{}' data-oe-id='{}'{}>{}</a>",
            html_escape_str(&recs.model_name().to_string()),
            html_escape_str(&record_id_label(recs)?),
            html_escape_str(&classes),
            html_escape_str(&title.to_string()),
        ))))
    }
}

method! {
    /// `_get_html_link_with_href(self, title=None)` (models.py:813).
    pub async fn _get_html_link_with_href(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let title: Value = p.opt("title")?.unwrap_or(Value::Null);
        p.done()?;
        recs.ensure_one()?;
        let id = record_id_label(recs)?;
        let params = url_encode(&[("model", recs.model_name().to_string()), ("res_id", id.clone())]);
        let title = if title.is_truthy() { title } else { recs.get("display_name").await? };
        Ok(Ret::Value(Value::from(format!(
            "<a href='/mail/view?{params}' data-oe-model='{}' data-oe-id='{id}'>{}</a>",
            html_escape_str(&recs.model_name().to_string()),
            html_escape_str(&title.to_string()),
        ))))
    }
}

/// `markupsafe.escape`: the HTML escaping the `Markup` substitutions apply.
fn html_escape_str(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&#34;").replace('\'', "&#39;")
}

/// The `f"{self.id}"` label of one record (a database id as a string, the
/// NewId repr for an unsaved record).
fn record_id_label(recs: &Records) -> OdooResult<String> {
    match recs.id()? {
        odoo_orm::identifiers::Id::Db(id) => Ok(id.to_string()),
        odoo_orm::identifiers::Id::New(new_id) => Ok(format!("{new_id}")),
    }
}

method! {
    /// `_get_backend_root_menu_ids(self)` (models.py:825), `@api.model`:
    /// method meant to be overridden to define the root menu for the model.
    ///
    /// When overriding this method, call super and then add the menu id of
    /// your module so that the menu id related to the most specialized will be
    /// at the end of the list.
    pub async fn _get_backend_root_menu_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        Ok(Ret::Value(v!([])))
    }
}

method! {
    /// `_find_value_from_field_path(self, field_path)` (models.py:835): get
    /// the value of field, returning display_name(s) if the field is a model.
    /// Can be called on a void recordset, in which case it mainly serves as a
    /// field path validation.
    pub async fn _find_value_from_field_path(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field_path: String = p.get("field_path", String::new())?;
        p.done()?;
        if !recs.is_empty() {
            recs.ensure_one()?;
        }

        // as we use mapped(False) returns record, better return a void string
        if field_path.is_empty() {
            return Ok(Ret::Value(v!("")));
        }

        // try:
        //     field_value = self.mapped(field_path)
        // except KeyError: -> "... does not seem to be a valid field path"
        // except Exception: -> "We were not able to fetch value of field '...'"
        let field_values: Vec<Value> = match recs.mapped(&field_path).await {
            Ok(values) => values,
            Err(err) => {
                return if format!("{err}").contains("has no field") {
                    Err(OdooError::user(format!(
                        "{}.{} does not seem to be a valid field path",
                        recs.model_name(),
                        field_path
                    )))
                } else {
                    Err(OdooError::user(format!(
                        "We were not able to fetch value of field '{}'",
                        field_path
                    )))
                };
            }
        };
        // find last field / last model when having chained fields
        // e.g. 'partner_id.country_id.state' -> ['partner_id.country_id', 'state']
        let (last_field_expr, last_fname) = match field_path.rsplit_once('.') {
            Some((last_model_path, fname)) => (Some(last_model_path.to_string()), fname.to_string()),
            None => (None, field_path.clone()),
        };
        let last_field = match &last_field_expr {
            Some(last_model_path) => {
                let last_model = recs.mapped_recs(last_model_path).await?;
                if last_model.is_empty() {
                    // Python reads `last_model._fields[last_fname]` off the
                    // recordset class; an empty mapped recordset has the same
                    // class, read the field off `self`'s comodel chain through
                    // the mapped values' model — for an empty result the field
                    // is looked up on the current class like Python does on
                    // the (possibly empty) recordset
                    recs.class().field(&last_fname).map(|field| field.clone())
                } else {
                    last_model.class().field(&last_fname).map(|field| field.clone())
                }
            }
            None => recs.class().field(&last_fname).map(|field| field.clone()),
        };

        // if isinstance(field_value, models.Model): the mapped result is a
        // recordset when the last resolved field is relational
        let is_relational =
            last_field.as_ref().map(|field| field.ty.is_relational()).unwrap_or(false);
        if is_relational {
            let field_value = recs.mapped_recs(&field_path).await?;
            let mut display_names: Vec<String> = Vec::new();
            for value in field_value.iter() {
                let display_name = value.get("display_name").await?;
                // (value.display_name or '')
                display_names.push(if display_name.is_truthy() { display_name.to_string() } else { String::new() });
            }
            return Ok(Ret::Value(Value::from(display_names.join(" "))));
        }
        // if any(isinstance(value, datetime) for value in field_value)
        let any_datetime = field_values
            .iter()
            .any(|value| value.is_truthy() && value.as_datetime().is_some());
        if any_datetime {
            // tz = (self and self._mail_get_timezone()) or self.env.user.tz or 'UTC'
            let record_tz = if recs.is_empty() {
                Value::Null
            } else {
                ret_value(
                    recs.call("_mail_get_timezone", &[], &Object::new()).await?,
                    "Base._mail_get_timezone",
                )?
            };
            let tz = if record_tz.is_truthy() {
                record_tz.to_string()
            } else {
                let user_tz = recs.env().user().get("tz").await?;
                if user_tz.is_truthy() { user_tz.to_string() } else { "UTC".to_string() }
            };
            let mut formatted: Vec<String> = Vec::new();
            for value in &field_values {
                // ... for value in field_value if value and isinstance(value, datetime)
                if value.is_truthy() && value.as_datetime().is_some() {
                    let formatted_value = odoo_orm::lang::format_datetime(recs, value, Some(&tz), "medium", None).await?;
                    formatted.push(format!("{formatted_value} {tz}"));
                }
            }
            return Ok(Ret::Value(Value::from(formatted.join(" "))));
        }
        // if selection -> return value, not the key
        if let Some(last_field) = &last_field {
            if last_field.ty == odoo_orm::fields::FieldType::Selection {
                let mut exported: Vec<String> = Vec::new();
                let last_model = match &last_field_expr {
                    Some(last_model_path) => recs.mapped_recs(last_model_path).await?,
                    None => recs.clone(),
                };
                for value in &field_values {
                    exported.push(export_value_to_string(
                        last_field.convert_to_export(value, &last_model).await?,
                    ));
                }
                return Ok(Ret::Value(Value::from(exported.join(" "))));
            }
        }
        // return ' '.join(str(value if value is not False and value is not None else ''))
        let joined: Vec<String> = field_values
            .iter()
            .map(|value| {
                if matches!(value, Value::Bool(false)) || value.is_null() {
                    String::new()
                } else {
                    value.to_string()
                }
            })
            .collect();
        Ok(Ret::Value(Value::from(joined.join(" "))))
    }
}

method! {
    /// `_mail_get_timezone(self)` (models.py:879): to be overridden to get
    /// desired timezone of the model.
    ///
    /// :returns: selected timezone (e.g. 'UTC' or 'Asia/Kolkata')
    pub async fn _mail_get_timezone(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        // next(filter(None, (self[tz_field] for tz_field in ('date_tz', 'tz',
        // 'timezone') if tz_field in self)), None)
        for tz_field in ["date_tz", "tz", "timezone"] {
            if recs.contains_field(tz_field) {
                let value = recs.get(tz_field).await?;
                if value.is_truthy() {
                    return Ok(Ret::Value(value));
                }
            }
        }
        Ok(Ret::Value(Value::Null))
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_url_encode_quotes_like_werkzeug() {
        assert_eq!(url_encode(&[("model", "sale.order".to_string()), ("res_id", "42".to_string())]),
            "model=sale.order&res_id=42");
        // spaces become '+', the reserved characters are percent-encoded
        assert_eq!(url_encode(&[("q", "a b&c".to_string())]), "q=a+b%26c");
    }

    #[test]
    fn test_xml_attr_escape_escapes_the_serializer_characters() {
        assert_eq!(xml_attr_escape("a<b>&\"c\""), "a&lt;b&gt;&amp;&quot;c&quot;");
        assert_eq!(html_escape_str("it's"), "it&#39;s");
    }

    #[test]
    fn test_quote_plus_leaves_the_unreserved_characters() {
        assert_eq!(quote_plus("abcXYZ019.-*_"), "abcXYZ019.-*_");
        assert_eq!(quote_plus("a b"), "a+b");
        assert_eq!(quote_plus("é"), "%C3%A9");
    }
}
