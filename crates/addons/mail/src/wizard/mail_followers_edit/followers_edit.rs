//! Port of `odoo/addons/mail/wizard/mail_followers_edit.py` (unit
//! mail-wiz-mail_followers_edit): `MailFollowersEdit`
//! (`mail.followers.edit`), the wizard to edit partners (or channels) to
//! add/remove them to/from followers list. The `parse_res_ids` helper the
//! Python file imports from `odoo/addons/mail/tools/parser.py` is ported at
//! the end of this module (no mail-tools unit exists yet — see the status
//! file).

use odoo::prelude::*;
use odoo_orm::fields::{FieldDef, SelectionSpec};
use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

use super::{model_of, rec_ids_value, ret_object, ret_records};

/// `class MailFollowersEdit(models.TransientModel)`
/// (mail_followers_edit.py:6): wizard to edit partners (or channels) to
/// add/remove them to/from followers list. `_name = 'mail.followers.edit'`.
pub struct MailFollowersEdit;

impl ModelDef for MailFollowersEdit {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("mail.followers.edit")            // _name
            .description("Followers edit wizard")         // _description
            .transient()                                  // models.TransientModel
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("res_model")
                .string("Related Document Model")
                .required(true)
                .help("Model of the followed resource"),
            FieldDef::char("res_ids")
                .string("Related Document IDs")
                .help("Ids of the followed resources"),
            FieldDef::selection(
                "operation",
                SelectionSpec::Static(vec![
                    ("add".to_string(), "Add".to_string()),
                    ("remove".to_string(), "Remove".to_string()),
                ]),
            )
            .string("Operation")
            .required(true)
            .default(v!("add")),
            FieldDef::many2many("partner_ids", "res.partner", "", "", "")
                .required(true)
                .string("Followers"),
            FieldDef::html("message").string("Message"),
            FieldDef::boolean("notify").string("Notify Recipients").default(v!(false)),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("edit_followers", edit_followers),
            Method::new("_prepare_message_values", _prepare_message_values),
        ]
    }
}

method! {
    /// `edit_followers(self)` (mail_followers_edit.py:29): add/remove the
    /// wizard partners to/from the followers of the target documents, and
    /// notify them when asked.
    pub(crate) async fn edit_followers(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python reads the loop variable `wizard` in the notification below
        // the loop: it stands for the last record of `self` (so `len(wizard)`
        // of that singleton never triggers the "Followers updated" branch).
        // The port keeps the last iterated wizard for that message.
        let mut last_wizard: Option<Records> = None;
        for wizard in recs.iter() {
            last_wizard = Some(wizard.clone());
            // res_ids = parse_res_ids(wizard.res_ids, self.env)
            let res_ids = parse_res_ids(&wizard.get("res_ids").await?)?;
            // documents = self.env[wizard.res_model].browse(res_ids)
            let res_model_value = wizard.get("res_model").await?;
            let Some(res_model) = res_model_value.as_str() else {
                return Err(OdooError::internal(
                    "mail.followers.edit.res_model should hold a model name",
                ));
            };
            let documents = model_of(&wizard, res_model)?.browse(res_ids);
            if documents.is_empty() {
                return Err(OdooError::user("No documents found for the selected records."));
            }
            let partner_ids = wizard.recs("partner_ids").await?;
            // `wizard.partner_ids.ids` as the dynamic calls carry it
            let partner_ids_value = rec_ids_value(&partner_ids)?;
            if wizard.get("operation").await?.py_eq(&v!("remove")) {
                // documents.message_unsubscribe(partner_ids=wizard.partner_ids.ids)
                documents
                    .call("message_unsubscribe", &[], &vals! {"partner_ids": partner_ids_value.clone()})
                    .await?;
            } else {
                if !wizard.env().user().get("email").await?.is_truthy() {
                    return Err(OdooError::user(
                        "Unable to post message, please configure the sender's email address.",
                    ));
                }
                // documents.message_subscribe(partner_ids=wizard.partner_ids.ids)
                documents
                    .call("message_subscribe", &[], &vals! {"partner_ids": partner_ids_value.clone()})
                    .await?;
                if wizard.get("notify").await?.is_truthy() {
                    // model_name = self.env['ir.model']._get(wizard.res_model).display_name
                    let ir_model = ret_records(
                        recs.model("ir.model").call("_get", &[v!(res_model)], &Object::new()).await?,
                        &recs.model("ir.model"),
                        "ir.model._get",
                    )?;
                    let model_name = ir_model.get("display_name").await?;
                    // message_values = wizard._prepare_message_values(documents, model_name)
                    let message_values = ret_object(
                        wizard
                            .call(
                                "_prepare_message_values",
                                &[rec_ids_value(&documents)?, model_name.clone()],
                                &Object::new(),
                            )
                            .await?,
                        "mail.followers.edit._prepare_message_values",
                    )?;
                    // message_values['partner_ids'] = wizard.partner_ids.ids
                    let mut message_values = message_values;
                    message_values.insert("partner_ids".to_string(), partner_ids_value.clone());
                    // documents[0].message_notify(**message_values)
                    let first = documents
                        .ids()
                        .first()
                        .cloned()
                        .ok_or_else(|| OdooError::internal("documents should hold one record here"))?;
                    documents.browse(vec![first]).call("message_notify", &[], &message_values).await?;
                }
            }
        }
        let wizard = last_wizard.ok_or_else(|| {
            OdooError::internal("edit_followers: the loop variable `wizard` is unbound (an empty recordset)")
        })?;
        // "message": "Followers updated" if len(wizard) > 1 else
        //   ("Followers added" if wizard.operation == "add" else "Followers removed")
        let message = if wizard.len() > 1 {
            "Followers updated"
        } else if wizard.get("operation").await?.py_eq(&v!("add")) {
            "Followers added"
        } else {
            "Followers removed"
        };
        Ok(Ret::Value(vals! {
            "type": "ir.actions.client",
            "tag": "display_notification",
            "params": vals! {
                "type": "success",
                "message": message,
                "sticky": false,
                "next": vals! {"type": "ir.actions.act_window_close"},
            },
        }
        .into()))
    }
}

method! {
    /// `_prepare_message_values(self, documents, model_name)`
    /// (mail_followers_edit.py:63): the `message_notify` values inviting the
    /// new followers. `documents` travels through the dynamic call as its
    /// ids; it is rebuilt on the wizard's `res_model`, as the caller
    /// (`edit_followers`) built it.
    pub(crate) async fn _prepare_message_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let documents_value: Value = p.get("documents", Value::Null)?;
        let model_name: String = p.get("model_name", String::new())?;
        p.done()?;
        let res_model_value = recs.get("res_model").await?;
        let Some(res_model) = res_model_value.as_str() else {
            return Err(OdooError::internal(
                "mail.followers.edit.res_model should hold a model name",
            ));
        };
        let documents = model_of(recs, res_model)?.browse(super::ids_of_value(&documents_value));

        // "body": (len(documents) > 1 and (", ".join(documents.mapped('display_name')) + "\n") or "")
        //         + (self.message or "")
        let mut body = String::new();
        if documents.len() > 1 {
            let display_names = documents.mapped("display_name").await?;
            body.push_str(
                &display_names.iter().map(Value::to_string).collect::<Vec<_>>().join(", "),
            );
            body.push('\n');
        }
        let message = recs.get("message").await?;
        if message.is_truthy() {
            body.push_str(&message.to_string());
        }

        // "email_layout_xmlid": len(documents) > 1 and
        //     "mail.mail_notification_multi_invite" or "mail.mail_notification_invite"
        let email_layout_xmlid = if documents.len() > 1 {
            "mail.mail_notification_multi_invite"
        } else {
            "mail.mail_notification_invite"
        };

        // "subject": "You’ve been added as a follower of %(count)s
        // %(document_model)s." for several documents, else "You’ve been added
        // as a follower of %(document_name)s"
        let subject = if documents.len() > 1 {
            format!(
                "You\u{2019}ve been added as a follower of {count} {model_name}.",
                count = documents.len(),
            )
        } else {
            format!(
                "You\u{2019}ve been added as a follower of {name}",
                name = documents.get("display_name").await?.to_string(),
            )
        };

        let email_formatted = recs.env().user().get("email_formatted").await?;
        Ok(Ret::Value(vals! {
            "body": body,
            "email_add_signature": false,
            "email_from": email_formatted.clone(),
            "email_layout_xmlid": email_layout_xmlid,
            "model": res_model,
            "reply_to": email_formatted,
            "reply_to_force_new": true,
            "subject": subject,
        }
        .into()))
    }
}

// ---------------------------------------------------------------------------
// Port of `odoo/addons/mail/tools/parser.py` (`parse_res_ids`), imported by
// the Python file above. Kept next to its only user of this unit until a
// mail-tools unit exists (see the status file, "For the integrator").
// ---------------------------------------------------------------------------

/// `is_list_of(values, int)` (tools/misc.py:1941): whether the value is a
/// list / tuple of integers.
fn is_list_of_int(value: &Value) -> bool {
    value
        .as_slice()
        .is_some_and(|items| items.iter().all(|item| matches!(item, Value::Int(_))))
}

/// The integers of a list / tuple value (empty for anything else).
fn ints_of_value(value: &Value) -> Vec<i64> {
    value
        .as_slice()
        .map(|items| items.iter().filter_map(Value::as_i64).collect())
        .unwrap_or_default()
}

/// The `ValidationError` `parse_res_ids` raises (`env._(...)` — the port
/// keeps the English text).
fn invalid_res_ids(res_ids: &Value) -> OdooError {
    OdooError::validation(format!(
        "Invalid res_ids {} (type {})",
        res_ids.to_string(),
        res_ids.type_name(),
    ))
}

/// `parse_res_ids(res_ids, env)` (tools/parser.py:8): returns the already
/// valid list/tuple of int or returns the literal eval of the string as a
/// list/tuple of int. Void strings / missing values are evaluated as an
/// empty list.
///
/// :param str|tuple|list res_ids: a list of ids, tuple or list;
///
/// :raise: ValidationError if the provided res_ids is an incorrect type or
///   invalid format;
///
/// :return list: list of ids
pub(crate) fn parse_res_ids(res_ids: &Value) -> OdooResult<Vec<i64>> {
    // `if is_list_of(res_ids, int) or not res_ids: return res_ids`
    if is_list_of_int(res_ids) || !res_ids.is_truthy() {
        return Ok(ints_of_value(res_ids));
    }
    // `res_ids = ast.literal_eval(res_ids)` — a str value only
    let Some(text) = res_ids.as_str() else {
        return Err(invalid_res_ids(res_ids));
    };
    let parsed = match literal_eval(text) {
        Ok(parsed) => parsed,
        // `except Exception: raise ValidationError(error_msg) from e`
        Err(_) => return Err(invalid_res_ids(res_ids)),
    };
    // `if not is_list_of(res_ids, int): raise ValidationError(error_msg)`
    if !is_list_of_int(&parsed) {
        return Err(invalid_res_ids(res_ids));
    }
    Ok(ints_of_value(&parsed))
}

/// `ast.literal_eval(source)` for the value shapes Python literals may take
/// without evaluating anything: numbers (with an optional unary +/-), short
/// strings, `True`/`False`/`None`, lists, tuples and dicts. Any other node
/// (names, calls, operators...) is an error, like `literal_eval` in Python.
pub(crate) fn literal_eval(source: &str) -> OdooResult<Value> {
    let mut parser = LiteralParser { chars: source.chars().peekable() };
    let value = parser.parse_node()?;
    parser.skip_spaces();
    if parser.chars.peek().is_some() {
        return Err(OdooError::internal(format!(
            "malformed node or string: {source:?}"
        )));
    }
    Ok(value)
}

/// The recursive-descent reader of [`literal_eval`].
struct LiteralParser<'a> {
    chars: std::iter::Peekable<std::str::Chars<'a>>,
}

impl<'a> LiteralParser<'a> {
    fn skip_spaces(&mut self) {
        while self.chars.peek().is_some_and(|ch: &char| ch.is_whitespace()) {
            self.chars.next();
        }
    }

    fn eat(&mut self, expected: char) -> OdooResult<()> {
        self.skip_spaces();
        match self.chars.next() {
            Some(ch) if ch == expected => Ok(()),
            Some(ch) => Err(OdooError::internal(format!(
                "malformed node or string: expected {expected:?}, got {ch:?}"
            ))),
            None => Err(OdooError::internal(format!(
                "malformed node or string: expected {expected:?}, got end of input"
            ))),
        }
    }

    fn parse_node(&mut self) -> OdooResult<Value> {
        self.skip_spaces();
        match self.chars.peek().copied() {
            Some('[') => self.parse_seq('[', ']'),
            Some('(') => self.parse_seq('(', ')'),
            Some('{') => self.parse_dict_or_set(),
            Some('\'') | Some('"') => self.parse_string(),
            _ => self.parse_atom(),
        }
    }

    /// The elements of a list or tuple, until the closing bracket
    /// (`ast.literal_eval` accepts a trailing comma).
    fn parse_seq(&mut self, opening: char, closing: char) -> OdooResult<Value> {
        self.eat(opening)?;
        let mut items: Vec<Value> = Vec::new();
        loop {
            self.skip_spaces();
            if self.chars.peek() == Some(&closing) {
                self.chars.next();
                break;
            }
            items.push(self.parse_node()?);
            self.skip_spaces();
            match self.chars.peek() {
                Some(',') => {
                    self.chars.next();
                }
                Some(&ch) if ch == closing => {
                    self.chars.next();
                    break;
                }
                Some(ch) => {
                    return Err(OdooError::internal(format!(
                        "malformed node or string: unexpected {ch:?}"
                    )));
                }
                None => {
                    return Err(OdooError::internal(
                        "malformed node or string: unexpected end of input",
                    ));
                }
            }
        }
        Ok(match closing {
            ')' => Value::Tuple(items),
            _ => Value::Array(items),
        })
    }

    /// A `{...}` literal: a dict when it holds `key: value` pairs, a set of
    /// the elements otherwise.
    fn parse_dict_or_set(&mut self) -> OdooResult<Value> {
        self.eat('{')?;
        let mut object = Object::new();
        let mut items: Vec<Value> = Vec::new();
        let mut is_dict: Option<bool> = None;
        loop {
            self.skip_spaces();
            if self.chars.peek() == Some(&'}') {
                self.chars.next();
                break;
            }
            let first = self.parse_node()?;
            self.skip_spaces();
            if self.chars.peek() == Some(&':') {
                self.chars.next();
                let value = self.parse_node()?;
                object.insert(first.to_string(), value);
                is_dict = Some(true);
            } else {
                items.push(first);
                is_dict = Some(false);
            }
            self.skip_spaces();
            match self.chars.peek() {
                Some(',') => {
                    self.chars.next();
                }
                Some('}') => {
                    self.chars.next();
                    break;
                }
                Some(ch) => {
                    return Err(OdooError::internal(format!(
                        "malformed node or string: unexpected {ch:?}"
                    )));
                }
                None => {
                    return Err(OdooError::internal(
                        "malformed node or string: unexpected end of input",
                    ));
                }
            }
        }
        match is_dict {
            // `{}` is an empty dict in Python, not a set
            Some(true) | None => Ok(Value::Object(object)),
            // a set reads back as its elements (the port keeps no set shape)
            _ => Ok(Value::Tuple(items)),
        }
    }

    /// A short quoted string, with the `\\` escapes Python understands.
    fn parse_string(&mut self) -> OdooResult<Value> {
        let quote = self.chars.next().unwrap_or('\'');
        let mut text = String::new();
        loop {
            match self.chars.next() {
                Some('\\') => match self.chars.next() {
                    Some('n') => text.push('\n'),
                    Some('t') => text.push('\t'),
                    Some('r') => text.push('\r'),
                    Some(escaped) => text.push(escaped),
                    None => {
                        return Err(OdooError::internal(
                            "malformed node or string: unexpected end of input",
                        ));
                    }
                },
                Some(ch) if ch == quote => break,
                Some(ch) => text.push(ch),
                None => {
                    return Err(OdooError::internal(
                        "malformed node or string: unexpected end of input",
                    ));
                }
            }
        }
        Ok(Value::from(text))
    }

    /// A number, `True`, `False` or `None` (an unary +/- before a number).
    fn parse_atom(&mut self) -> OdooResult<Value> {
        self.skip_spaces();
        let mut token = String::new();
        while let Some(&ch) = self.chars.peek() {
            if ch.is_alphanumeric() || ch == '_' || ch == '.' || ch == '-' || ch == '+' {
                token.push(ch);
                self.chars.next();
            } else {
                break;
            }
        }
        if (token.starts_with('-') || token.starts_with('+')) && token.len() > 1 {
            let (sign, rest) = token.split_at(1);
            let number = Self::atom_of(rest)?;
            return match number {
                Value::Int(value) => Ok(Value::Int(if sign == "-" { -value } else { value })),
                Value::Float(value) => Ok(Value::Float(if sign == "-" { -value } else { value })),
                other => Ok(other),
            };
        }
        Self::atom_of(&token)
    }

    fn atom_of(token: &str) -> OdooResult<Value> {
        match token {
            "True" => return Ok(Value::Bool(true)),
            "False" => return Ok(Value::Bool(false)),
            "None" => return Ok(Value::Null),
            "" => {
                return Err(OdooError::internal(
                    "malformed node or string: unexpected end of input",
                ));
            }
            _ => {}
        }
        if let Ok(int) = token.parse::<i64>() {
            return Ok(Value::Int(int));
        }
        if let Ok(float) = token.parse::<f64>() {
            return Ok(Value::Float(float));
        }
        Err(OdooError::internal(format!(
            "malformed node or string: {token:?}"
        )))
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::fields::{FieldArgs, MethodSpec};

    #[test]
    fn test_meta_describes_the_python_class() {
        let def = MailFollowersEdit;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("mail.followers.edit"));
        assert_eq!(meta.description.as_deref(), Some("Followers edit wizard"));
        assert!(meta.transient);
    }

    #[test]
    fn test_fields_match_the_python_definitions() {
        let fields = MailFollowersEdit.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec!["res_model", "res_ids", "operation", "partner_ids", "message", "notify"]
        );
        let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        // res_model = fields.Char("Related Document Model", required=True, help=...)
        let res_model = field("res_model");
        assert_eq!(res_model.ty, FieldType::Char);
        assert_eq!(res_model.string.as_deref(), Some("Related Document Model"));
        assert_eq!(res_model.required, Some(true));
        assert_eq!(res_model.help.as_deref(), Some("Model of the followed resource"));
        // res_ids = fields.Char("Related Document IDs", help=...)
        let res_ids = field("res_ids");
        assert_eq!(res_ids.ty, FieldType::Char);
        assert_eq!(res_ids.string.as_deref(), Some("Related Document IDs"));
        assert_eq!(res_ids.help.as_deref(), Some("Ids of the followed resources"));
        // operation = fields.Selection([("add", "Add"), ("remove", "Remove")],
        //     string="Operation", required=True, default="add")
        let operation = field("operation");
        assert_eq!(operation.ty, FieldType::Selection);
        assert_eq!(operation.string.as_deref(), Some("Operation"));
        assert_eq!(operation.required, Some(true));
        let FieldArgs::Selection { selection, .. } = &operation.args else {
            panic!("operation is a Selection");
        };
        let SelectionSpec::Static(pairs) = selection.as_ref().unwrap() else {
            panic!("operation has a static selection");
        };
        assert_eq!(
            pairs,
            &vec![
                ("add".to_string(), "Add".to_string()),
                ("remove".to_string(), "Remove".to_string()),
            ]
        );
        // default="add" — the constant result Python wraps in a lambda
        let MethodSpec::Static(default) = operation.default.as_ref().unwrap() else {
            panic!("operation default is a constant");
        };
        assert_eq!(default, &v!("add"));
        // partner_ids = fields.Many2many("res.partner", required=True, string="Followers")
        let partner_ids = field("partner_ids");
        assert_eq!(partner_ids.ty, FieldType::Many2many);
        assert_eq!(partner_ids.comodel(), Some("res.partner"));
        assert_eq!(partner_ids.required, Some(true));
        assert_eq!(partner_ids.string.as_deref(), Some("Followers"));
        // message = fields.Html("Message")
        assert_eq!(field("message").ty, FieldType::Html);
        assert_eq!(field("message").string.as_deref(), Some("Message"));
        // notify = fields.Boolean("Notify Recipients", default=False)
        let notify = field("notify");
        assert_eq!(notify.ty, FieldType::Boolean);
        assert_eq!(notify.string.as_deref(), Some("Notify Recipients"));
        let MethodSpec::Static(default) = notify.default.as_ref().unwrap() else {
            panic!("notify default is a constant");
        };
        assert_eq!(default, &v!(false));
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = MailFollowersEdit.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(names, vec!["edit_followers", "_prepare_message_values"]);
    }

    // -- parse_res_ids (tools/parser.py) ------------------------------------

    #[test]
    fn test_parse_res_ids_passes_lists_of_int_through() {
        assert_eq!(parse_res_ids(&v!([1, 2, 3])).unwrap(), vec![1, 2, 3]);
        assert_eq!(parse_res_ids(&Value::Tuple(vec![v!(4), v!(5)])).unwrap(), vec![4, 5]);
        assert_eq!(parse_res_ids(&v!([])).unwrap(), Vec::<i64>::new());
        // void strings / missing values are an empty list
        assert_eq!(parse_res_ids(&v!("")).unwrap(), Vec::<i64>::new());
        assert_eq!(parse_res_ids(&Value::Null).unwrap(), Vec::<i64>::new());
        assert_eq!(parse_res_ids(&v!(false)).unwrap(), Vec::<i64>::new());
    }

    #[test]
    fn test_parse_res_ids_literal_evals_the_strings() {
        assert_eq!(parse_res_ids(&v!("[1,2,3]")).unwrap(), vec![1, 2, 3]);
        assert_eq!(parse_res_ids(&v!("[1, 2, 3]")).unwrap(), vec![1, 2, 3]);
        assert_eq!(parse_res_ids(&v!("(4, 5)")).unwrap(), vec![4, 5]);
        assert_eq!(parse_res_ids(&v!("[]")).unwrap(), Vec::<i64>::new());
        assert_eq!(parse_res_ids(&v!("[] ")).unwrap(), Vec::<i64>::new());
    }

    #[test]
    fn test_parse_res_ids_rejects_the_rest_with_a_validation_error() {
        // a name is not a literal
        let err = parse_res_ids(&v!("foo")).unwrap_err();
        assert!(err.is_user_error(), "{err}");
        assert_eq!(err.to_string(), "Invalid res_ids foo (type str)", "{err}");
        // a dict literal evals but is not a list of int
        let err = parse_res_ids(&v!("{'a': 1}")).unwrap_err();
        assert!(err.is_user_error(), "{err}");
        // a literal of non-ints
        let err = parse_res_ids(&v!("['a', 'b']")).unwrap_err();
        assert!(err.is_user_error(), "{err}");
        // malformed literals raise too
        let err = parse_res_ids(&v!("[1, 2")).unwrap_err();
        assert!(err.is_user_error(), "{err}");
        // a call is refused, like ast.literal_eval
        let err = parse_res_ids(&v!("set([1])")).unwrap_err();
        assert!(err.is_user_error(), "{err}");
    }

    #[test]
    fn test_literal_eval_value_shapes() {
        assert_eq!(literal_eval("1").unwrap(), v!(1));
        assert_eq!(literal_eval("-2").unwrap(), v!(-2));
        assert_eq!(literal_eval("+3").unwrap(), v!(3));
        assert_eq!(literal_eval("2.5").unwrap(), v!(2.5));
        assert_eq!(literal_eval("-0.5").unwrap(), v!(-0.5));
        assert_eq!(literal_eval("True").unwrap(), v!(true));
        assert_eq!(literal_eval("False").unwrap(), v!(false));
        assert_eq!(literal_eval("None").unwrap(), Value::Null);
        assert_eq!(literal_eval("'text'").unwrap(), v!("text"));
        assert_eq!(literal_eval("\"te\\'xt\"").unwrap(), v!("te'xt"));
        assert_eq!(literal_eval("[1, 'a', True]").unwrap(), v!([1, "a", true]));
        assert_eq!(literal_eval("(1,)").unwrap(), Value::Tuple(vec![v!(1)]));
        assert_eq!(literal_eval("{'a': 1, 'b': [2]}").unwrap(), v!({"a": 1, "b": v!([2])}));
        assert_eq!(literal_eval("  []  ").unwrap(), v!([]));
        // operators, calls and names are refused
        assert!(literal_eval("1 + 2").is_err());
        assert!(literal_eval("set([1])").is_err());
        assert!(literal_eval("f'x'").is_err());
        assert!(literal_eval("[] ]").is_err());
    }
}
