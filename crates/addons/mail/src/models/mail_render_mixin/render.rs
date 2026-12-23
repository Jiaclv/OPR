//! Port of the RENDERING section of
//! `odoo/addons/mail/models/mail_render_mixin.py` (unit
//! mail-mdl-mail_render_mixin): `_render_eval_context`, the
//! `_render_template_*` engines (qweb, qweb_regex, qweb_view,
//! inline_template and its regex form), `_render_template_postprocess`,
//! `_process_scheduled_date`, `_render_template`, `_render_lang`,
//! `_classify_per_lang` and `_render_field`.

use odoo::prelude::*;
use odoo_orm::identifiers::Id;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_tools::rendering_tools::{self, InlineTemplateInstruction};

use super::mixin::LOGGER_NAME;
use super::tools;
use super::{db_id, rec_ids_value, ret_value};

// ---------------------------------------------------------------------------
// The regex-mode attribute walk (`reduce(lambda rec, field: rec[field], ...)`)
// ---------------------------------------------------------------------------

/// The outcome of the regex-mode attribute walk: the value, a Python
/// `KeyError` (the caller falls back on the default) or another error.
enum WalkOutcome {
    Value(Value),
    KeyError,
    Failed(OdooError),
}

/// `reduce(lambda rec, field: rec[field], expr.split('.')[1:], record)`
/// (mail_render_mixin.py:505, 651): the attribute walk of the regex modes.
/// An empty recordset hop reads as the falsy value (`rec[field]` of an empty
/// recordset); a missing field is the `KeyError` the caller catches.
async fn field_walk(record: &Records, expr: &str) -> WalkOutcome {
    let segments: Vec<&str> = expr.split('.').skip(1).collect();
    if segments.is_empty() {
        // `{{ object }}` — the record itself; the falsy recordset renders as
        // the default.
        return WalkOutcome::Value(Value::Bool(false));
    }
    let mut current = record.clone();
    for (index, segment) in segments.iter().enumerate() {
        if current.is_empty() {
            return WalkOutcome::Value(Value::Bool(false));
        }
        // A scalar mid-path hop raises `TypeError` in Python, which is not
        // caught; the port propagates the `recs()` error the same way.
        let Some(_) = current.class().field(segment) else {
            return WalkOutcome::KeyError;
        };
        if index + 1 < segments.len() {
            match current.recs(segment).await {
                Ok(next) => current = next,
                Err(err) => return WalkOutcome::Failed(err),
            }
        } else {
            return match current.get(segment).await {
                Ok(value) => WalkOutcome::Value(value),
                Err(err) => WalkOutcome::Failed(err),
            };
        }
    }
    WalkOutcome::Value(Value::Bool(false))
}

/// The value of a regex-mode expression: `reduce(...) or default`, with the
/// `KeyError` fallback on the default.
async fn walked_value(record: &Records, expr: &str, default: &str) -> OdooResult<Value> {
    match field_walk(record, expr).await {
        WalkOutcome::Value(value) if value.is_truthy() => Ok(value),
        WalkOutcome::Value(_) => Ok(Value::from(default)),
        WalkOutcome::KeyError => Ok(Value::from(default)),
        WalkOutcome::Failed(err) => Err(err),
    }
}

// ---------------------------------------------------------------------------
// The t-out matcher of `_render_template_qweb_regex`
// ---------------------------------------------------------------------------

/// One `<tag t-out="expr">default</tag>` / `<tag t-out="expr"/>` match of the
/// regex-mode substitution: the text the match covers and the three groups the
/// Python `replace` closure reads (`tag`, `expr`, `default` — group 9, the
/// content between the tags).
struct ToutMatch {
    start: usize,
    end: usize,
    tag: String,
    expr: String,
    default: Option<String>,
}

/// `[\s|\n]` — whitespace or the literal pipe.
fn is_space_or_pipe(c: char) -> bool {
    c.is_whitespace() || c == '|'
}

/// `\w` of the Python pattern.
fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// The t-out pattern of `_render_template_qweb_regex`
/// (mail_render_mixin.py:513):
///
/// ```text
/// <(\w+)[\s|\n]+t-out=[\s|\n]*(\'|\")((\w|\.)+)(\2)[\s|\n]*
/// ((\/>)|(>[\s|\n]*([^<>]*?))[\s|\n]*<\/\1>)
/// ```
///
/// with re.DOTALL (a no-op: the pattern has no `.`). The `regex` crate has no
/// backreference, so the quote (`\2`) and the closing tag (`\1`) are matched
/// by hand with the same semantics: the quote must repeat, the content runs
/// up to the first `<` (it cannot contain `<` or `>`), and `</tag>` must
/// follow after the trailing whitespace run.
fn find_tout_matches(source: &str) -> Vec<ToutMatch> {
    let chars: Vec<(usize, char)> = source.char_indices().collect();
    let mut matches = Vec::new();
    let mut index = 0usize;
    while index < chars.len() {
        if let Some((end_byte, m)) = (chars[index].1 == '<').then(|| match_tout(source, &chars, index)).flatten() {
            matches.push(m);
            // re.sub continues scanning after the match
            index += chars[index..].iter().take_while(|(pos, _)| *pos < end_byte).count();
        } else {
            index += 1;
        }
    }
    matches
}

/// The char at a char-index cursor.
fn char_at(chars: &[(usize, char)], cursor: usize) -> Option<char> {
    chars.get(cursor).map(|(_, c)| *c)
}

/// The byte offset of a char-index cursor (the source length past the end).
fn byte_at(chars: &[(usize, char)], cursor: usize) -> usize {
    chars.get(cursor).map(|(pos, _)| *pos).unwrap_or(usize::MAX)
}

/// Try to match the t-out pattern at `chars[index]` (a `<`); `None` when it
/// does not match, the match end byte position and groups otherwise.
fn match_tout(source: &str, chars: &[(usize, char)], index: usize) -> Option<(usize, ToutMatch)> {
    // `(\w+)` — the tag name
    let mut cursor = index + 1;
    let tag_start = cursor;
    while char_at(chars, cursor).is_some_and(is_word_char) {
        cursor += 1;
    }
    if cursor == tag_start {
        return None;
    }
    let tag = source[chars[tag_start].0..chars[cursor].0].to_string();
    // `[\s|\n]+`
    let after_tag = cursor;
    while char_at(chars, cursor).is_some_and(is_space_or_pipe) {
        cursor += 1;
    }
    if cursor == after_tag || !source[byte_at(chars, cursor).min(source.len())..].starts_with("t-out=") {
        return None;
    }
    cursor += "t-out=".chars().count();
    // `[\s|\n]*(\'|\")` — optional whitespace, then the quote
    while char_at(chars, cursor).is_some_and(is_space_or_pipe) {
        cursor += 1;
    }
    let quote = char_at(chars, cursor)?;
    if quote != '\'' && quote != '"' {
        return None;
    }
    cursor += 1;
    // `((\w|\.)+)` — the expression
    let expr_start = cursor;
    while char_at(chars, cursor).is_some_and(|c| is_word_char(c) || c == '.') {
        cursor += 1;
    }
    if cursor == expr_start {
        return None;
    }
    let expr = source[chars[expr_start].0..chars[cursor].0].to_string();
    // `(\2)` — the same quote
    if char_at(chars, cursor)? != quote {
        return None;
    }
    cursor += 1;
    // `[\s|\n]*`
    while char_at(chars, cursor).is_some_and(is_space_or_pipe) {
        cursor += 1;
    }
    // `((\/>)|(>...<\/tag>))`
    if source[byte_at(chars, cursor).min(source.len())..].starts_with("/>") {
        let end = byte_at(chars, cursor) + 2;
        return Some((end, ToutMatch { start: chars[index].0, end, tag, expr, default: None }));
    }
    if char_at(chars, cursor)? != '>' {
        return None;
    }
    cursor += 1;
    // `[\s|\n]*` inside the group 8 branch, before the lazy content
    while char_at(chars, cursor).is_some_and(is_space_or_pipe) {
        cursor += 1;
    }
    let content_start = cursor;
    // `[\s|\n]*([^<>]*?)[\s|\n]*<\/\1>` — the content stops at the first `<`
    // (it cannot contain `<` or `>`); `</tag>` must follow after the trailing
    // whitespace run.
    let mut boundary = content_start;
    loop {
        match char_at(chars, boundary) {
            None => return None,
            Some('<') => break,
            // the content cannot cross a `>` and the trailing whitespace run
            // cannot skip it
            Some('>') => return None,
            Some(_) => boundary += 1,
        }
    }
    if !source[chars[boundary].0..].starts_with(&format!("</{tag}>")) {
        return None;
    }
    // the lazy content ends before the maximal whitespace run preceding `</tag>`
    let mut content_end = boundary;
    while content_end > content_start && is_space_or_pipe(chars[content_end - 1].1) {
        content_end -= 1;
    }
    let default = source[chars[content_start].0..chars[content_end].0].to_string();
    let end = chars[boundary].0 + format!("</{tag}>").len();
    Some((end, ToutMatch { start: chars[index].0, end, tag, expr, default: Some(default) }))
}

// ---------------------------------------------------------------------------
// The rendering-variable helpers
// ---------------------------------------------------------------------------

/// The evaluation context of `_render_eval_context` as a plain `Object` — the
/// entries a `Value` can carry. Python also puts the formatting tools
/// (`format_addr`, `format_date`, `format_datetime`, `format_time`,
/// `format_amount`, `format_duration`), `is_html_empty`, `slug`, `user` and
/// `env` in it: callables and recordsets have no `Value` (contract §13) and
/// are dropped (see the status file).
async fn eval_context_object(recs: &Records) -> OdooResult<Object> {
    let mut render_context = Object::new();
    // Python: `'ctx': self.env.context`
    render_context.insert("ctx".to_string(), Value::Object(recs.env().context().clone()));
    // Python: `render_context.update(copy.copy(template_env_globals))` — the
    // entries safe_eval's builtin registry covers; `quote`, `urlencode` and
    // `hasattr` are not in it and are dropped.
    for name in rendering_tools::TEMPLATE_ENV_GLOBALS {
        let value = match *name {
            "str" => Some(odoo_tools::safe_eval::builtins::builtin_value("str")),
            "datetime" => Some(odoo_tools::safe_eval::datetime_module()),
            "relativedelta" => {
                Some(odoo_tools::safe_eval::builtins::builtin_value("dateutil.relativedelta.relativedelta"))
            }
            "len" | "abs" | "min" | "max" | "sum" | "filter" | "reduce" | "map" | "round" => {
                Some(odoo_tools::safe_eval::builtins::builtin_value(name))
            }
            _ => None,
        };
        if let Some(value) = value {
            render_context.insert((*name).to_string(), value);
        }
    }
    Ok(render_context)
}

/// The `'object'` entry of the rendering variables: Python passes the record;
/// a `Value` cannot carry a recordset, so the port puts the snapshot of the
/// attribute paths the template's expressions read (`record_snapshot`,
/// contract §13).
async fn object_snapshot(record: &Records, instructions: &[InlineTemplateInstruction]) -> OdooResult<Value> {
    let expressions: Vec<&str> =
        instructions.iter().map(|(_, expression, _)| expression.as_str()).filter(|e| !e.is_empty()).collect();
    if expressions.is_empty() {
        return Ok(Value::Object(Object::new()));
    }
    let source =
        if expressions.len() == 1 { expressions[0].to_string() } else { format!("({})", expressions.join(", ")) };
    let snapshot = odoo_orm::record_snapshot::record_snapshots(&source, &[("object", record.clone())]).await?;
    Ok(snapshot.get("object").cloned().unwrap_or(Value::Object(Object::new())))
}

/// The dict key a rendered record stands for: `record.id` — `"None"` for the
/// empty recordset the falsy-ids branch of `render_res_ids` yields, and the
/// new-id repr for unsaved records (Python formats whatever `record.id` is).
fn record_key(record: &Records) -> OdooResult<String> {
    Ok(match record.ids().first() {
        Some(Id::Db(id)) => id.to_string(),
        Some(id @ Id::New(_)) => format!("{id:?}"),
        None => "None".to_string(),
    })
}

/// The ids a rendered record stands for, as the `'object'` entry of the QWeb
/// variables (contract §13; the ir.qweb unit owns the record protocol of the
/// values it renders).
fn object_ids(record: &Records) -> OdooResult<Value> {
    rec_ids_value(record)
}

/// The falsy lang keys of the lang maps (the Python `False` / `None` dict
/// keys, kept as their literal strings by [`super::result_key`]).
fn is_falsy_lang_key(key: &str) -> bool {
    key == "False" || key == "None" || key.is_empty()
}

/// The template recordset a lang key stands for: `self.with_context(lang=lang)
/// if lang else self`.
fn template_for_lang<'a>(recs: &'a Records, lang: &str) -> Records {
    if is_falsy_lang_key(lang) {
        recs.clone()
    } else {
        recs.with_context(vals! {"lang": Value::from(lang)})
    }
}

/// The `rendered` dict of a `res_ids` list, seeded like Python's
/// `dict.fromkeys(res_ids, "")`.
fn seeded_results(res_ids: &[Value]) -> Object {
    res_ids.iter().map(|value| (super::result_key(value), v!(""))).collect()
}

/// The `AccessError` the restricted-rendering paths raise (Python builds it
/// from the name of the `mail.group_mail_template_editor` group).
async fn restricted_rendering_error(recs: &Records) -> OdooError {
    let group = match recs.env().ref_("mail.group_mail_template_editor", true).await {
        Ok(Some(group)) => group,
        Ok(None) => return OdooError::internal("mail.group_mail_template_editor not found"),
        Err(err) => return err,
    };
    let group_name = match group.get("name").await {
        Ok(name) => name.to_string(),
        Err(err) => return err,
    };
    OdooError::access(format!(
        "Only members of {group_name} group are allowed to edit templates containing sensible placeholders"
    ))
}

// ---------------------------------------------------------------------------
// The methods
// ---------------------------------------------------------------------------

method! {
    /// `_render_eval_context()` — `@api.model` (mail_render_mixin.py:343):
    /// evaluation context used in all rendering engines. Contains
    ///
    ///  * ``user``: current user browse record;
    ///  * ``ctx```: current context;
    ///  * various formatting tools;
    pub(super) async fn _render_eval_context(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::Value(Value::Object(eval_context_object(recs).await?)))
    }
}

method! {
    /// `_render_template_qweb(template_src, model, res_ids, add_context=None,
    /// options=None)` — `@api.model` (mail_render_mixin.py:367): render a raw
    /// QWeb template.
    ///
    /// In addition to the generic evaluation context available, some other
    /// variables are added:
    ///
    ///  * ``object``: record based on which the template is rendered;
    ///
    /// :param str template_src: raw QWeb template to render;
    /// :param str model: see ``MailRenderMixin._render_template()``;
    /// :param list res_ids: see ``MailRenderMixin._render_template()``;
    ///
    /// :param dict add_context: additional context to give to renderer. It
    ///   allows to add or update values to base rendering context generated
    ///   by ``MailRenderMixin._render_eval_context()``;
    /// :param dict options: options for rendering propagated to IrQweb render
    ///   (see docstring for available options);
    ///
    /// :returns: {res_id: string of rendered template based on record}
    pub(super) async fn _render_template_qweb(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let template_src: Value = p.get("template_src", Value::Bool(false))?;
        let model: String = p.get("model", String::new())?;
        let res_ids: Value = p.get("res_ids", Value::Null)?;
        let add_context: Option<Object> = p.opt("add_context")?;
        let options: Option<Object> = p.opt("options")?;
        p.done()?;
        let res_items = res_ids.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
        let mut results = seeded_results(&res_items);
        if !template_src.is_truthy() || res_items.is_empty() {
            return Ok(Ret::Value(Value::Object(results)));
        }
        // Python: `if not self._has_unsafe_expression_template_qweb(template_src, model):`
        let has_unsafe = ret_value(
            recs.call("_has_unsafe_expression_template_qweb", &[template_src.clone(), v!(model.clone())], &Object::new()).await?,
            "_has_unsafe_expression_template_qweb",
        )?
        .is_truthy();
        if !has_unsafe {
            // do not call the qweb engine
            return recs.call("_render_template_qweb_regex", &[template_src, v!(model), res_ids], &Object::new()).await;
        }

        // prepare template variables
        let mut variables = eval_context_object(recs).await?;
        for (key, value) in add_context.unwrap_or_default() {
            variables.insert(key, value);
        }
        for record in tools::render_res_ids(&recs.env().model(&model), &res_items, &mut results).await? {
            variables.insert("object".to_string(), object_ids(&record)?);
            let mut options = options.clone().unwrap_or_default();
            let restricted = ret_value(recs.call("_is_restricted", &[], &Object::new()).await?, "_is_restricted")?.is_truthy();
            if restricted {
                options.insert("raise_on_forbidden_code_for_model".to_string(), v!(model.clone()));
            }
            // Python: `render_result = self.env['ir.qweb']._render(
            //              html.fragment_fromstring(template_src, create_parent='div'),
            //              variables, **options)` — the port passes the source
            // wrapped in the fragment container <div> and ir.qweb parses it.
            let wrapped = Value::from(format!("<div>{}</div>", template_src.to_string()));
            match recs.model("ir.qweb").call("_render", &[wrapped, Value::Object(variables.clone())], &options).await {
                Ok(ret) => {
                    let mut render_result = ret_value(ret, "ir.qweb._render")?.to_string();
                    // remove the rendered tag <div> that was added in order to wrap
                    // potentially multiples nodes into one. Python strips
                    // unconditionally (`render_result[5:-6]`); the port only strips
                    // an actual `<div>`/`</div>` wrapper (byte indices must stay on
                    // char boundaries).
                    if render_result.starts_with("<div>") && render_result.ends_with("</div>") {
                        render_result = render_result[5..render_result.len() - 6].to_string();
                    }
                    results.insert(record_key(&record)?, Value::from(render_result));
                }
                Err(err) => {
                    // Python: `except Exception as e:` — a QWebError whose cause is a
                    // PermissionError raises the template-editor AccessError; the
                    // port detects the PermissionError in the error text.
                    if err.to_string().contains("PermissionError") {
                        return Err(restricted_rendering_error(recs).await);
                    }
                    // Python: `elif isinstance(e, QWebError): error_details =
                    //              str(e).split('\nTemplate:')[0].strip()` — the
                    // QWebError kind cannot be told apart across the dynamic-call
                    // boundary; the port trims the template dump marker from every
                    // message. `error_traceback = traceback.format_exc()` has no
                    // equivalent (the port's errors carry no traceback).
                    let error_details = err.to_string().split("\nTemplate:").next().unwrap_or_default().trim().to_string();

                    // Identify the template safely
                    let mut template_label = "Template name not identified".to_string();
                    let mut is_identified = false;
                    if recs.model_name() == "mail.template" && recs.ids().first().is_some_and(Id::is_truthy) {
                        // Python: `_("Mail Template: '%(name)s' (ID: %(record_id)s)",
                        //             name=self.name or _("Unnamed Mail Template"), record_id=self.id)`
                        let name = recs.get("name").await?;
                        let name =
                            if name.is_truthy() { name.to_string() } else { "Unnamed Mail Template".to_string() };
                        template_label = format!("Mail Template: '{}' (ID: {})", name, record_key(recs)?);
                        is_identified = true;
                    } else if recs.model_name() == "mail.compose.message"
                        && recs.get("mass_mailing_id").await?.is_truthy()
                    {
                        // Python: `_("Mass Mailing Template: '%(name)s' (ID: %(record_id)s)",
                        //             name=self.mass_mailing_id.display_name or _("Unnamed Mailing"),
                        //             record_id=self.mass_mailing_id.id)`
                        let mass_mailing_id = recs.recs("mass_mailing_id").await?;
                        let name = mass_mailing_id.get("display_name").await?;
                        let name = if name.is_truthy() { name.to_string() } else { "Unnamed Mailing".to_string() };
                        template_label =
                            format!("Mass Mailing Template: '{}' (ID: {})", name, record_key(&mass_mailing_id)?);
                        is_identified = true;
                    }
                    // Truncation of the source to prevent log bloat
                    let source_text = template_src.to_string();
                    let mut truncated_src = source_text.clone();
                    let chars: Vec<char> = source_text.chars().collect();
                    if chars.len() > 1000 && is_identified {
                        truncated_src = format!(
                            "{}\n[...] (content truncated) [...]\n{}",
                            chars[..500].iter().collect::<String>(),
                            chars[chars.len() - 500..].iter().collect::<String>(),
                        );
                    }
                    // Python: `lang_context = self.env.context.get('lang', _("No language detected in context"))`
                    let lang_context = recs
                        .env()
                        .context()
                        .get("lang")
                        .cloned()
                        .unwrap_or_else(|| v!("No language detected in context"));
                    // Python: `_logger.error("Failed to render QWeb template for %s - Context
                    //           language:%s\nTarget Model: %s\nError: %s\n%s", ...)`
                    log::error!(
                        target: LOGGER_NAME,
                        "Failed to render QWeb template for {} - Context language:{}\nTarget Model: {}\nError: {}\n{}",
                        template_label, lang_context.to_string(), model, error_details, truncated_src,
                    );
                    // Python logs the traceback at debug level; the port logs the
                    // error itself (no traceback machinery).
                    log::debug!(
                        target: LOGGER_NAME,
                        "Failed to render QWeb template for {} - Context language:{}\nTarget Model: {}\nError: {}\n{}",
                        template_label, lang_context.to_string(), model, error_details, err,
                    );
                    // Raise a cleaner error for the UI
                    return Err(OdooError::user(format!(
                        "Failed to render QWeb template for {}\nTarget Model: {}\nLanguage context: {}\nError: {}\n\nTemplate Source Snippet:\n{}",
                        template_label, model, lang_context.to_string(), error_details, truncated_src,
                    )));
                }
            }
        }
        Ok(Ret::Value(Value::Object(results)))
    }
}

method! {
    /// `_render_template_qweb_regex(template_src, model, res_ids)` —
    /// `@api.model` (mail_render_mixin.py:483): render the template with regex
    /// instead of qweb to avoid `eval` call.
    ///
    /// Supporting only QWeb allowed expressions, no custom variable in that mode.
    pub(super) async fn _render_template_qweb_regex(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let template_src: Value = p.get("template_src", Value::Bool(false))?;
        let model: String = p.get("model", String::new())?;
        let res_ids: Value = p.get("res_ids", Value::Null)?;
        p.done()?;

        // normalize the HTML (add a parent div to avoid modification of the template)
        let normalized = odoo_tools::mail::html_normalize(
            Some(&format!("<div>{}</div>", template_src.to_string())),
            None,
            "html",
        )?;
        let mut template_src_normalized = normalized.unwrap_or_default();
        if template_src_normalized.starts_with("<div>") && template_src_normalized.ends_with("</div>") {
            template_src_normalized = template_src_normalized[5..template_src_normalized.len() - 6].to_string();
        }

        let res_items = res_ids.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
        let mut result = Object::new();
        let matches = find_tout_matches(&template_src_normalized);
        for record in tools::render_res_ids(&recs.env().model(&model), &res_items, &mut result).await? {
            let mut rendered = String::with_capacity(template_src_normalized.len());
            let mut last = 0usize;
            for m in &matches {
                rendered.push_str(&template_src_normalized[last..m.start]);
                // Python: `if not self.env['ir.qweb']._is_expression_allowed(expr, model):
                //              raise SyntaxError(f"Invalid expression for the regex mode {expr!r}")`
                let allowed = ret_value(
                    recs.model("ir.qweb")
                        .call("_is_expression_allowed", &[v!(m.expr.clone()), v!(model.clone())], &Object::new())
                        .await?,
                    "ir.qweb._is_expression_allowed",
                )?
                .is_truthy();
                if !allowed {
                    return Err(OdooError::internal(format!(
                        "SyntaxError: Invalid expression for the regex mode {:?}",
                        m.expr
                    )));
                }
                // Python: `try: value = reduce(lambda rec, field: rec[field],
                //               expr.split('.')[1:], record) or default
                //           except KeyError: value = default`
                let value = walked_value(&record, &m.expr, m.default.as_deref().unwrap_or_default()).await?;
                // Python: `value = escape(value or '')`
                let value = odoo_tools::misc::html_escape(&(if value.is_truthy() { value.clone() } else { v!("") }));
                // Python: `return value if tag.lower() == 't' else f"<{tag}>{value}</{tag}>"`
                if m.tag.to_lowercase() == "t" {
                    rendered.push_str(&value);
                } else {
                    rendered.push_str(&format!("<{0}>{1}</{0}>", m.tag, value));
                }
                last = m.end;
            }
            rendered.push_str(&template_src_normalized[last..]);
            result.insert(record_key(&record)?, Value::from(rendered));
        }
        Ok(Ret::Value(Value::Object(result)))
    }
}

method! {
    /// `_render_template_qweb_view(view_ref, model, res_ids, add_context=None,
    /// options=None)` — `@api.model` (mail_render_mixin.py:521): render a QWeb
    /// template based on an ir.ui.view content.
    ///
    /// In addition to the generic evaluation context available, some other
    /// variables are added:
    ///
    ///  * ``object``: record based on which the template is rendered;
    ///
    /// :param str/int/record view_ref: source QWeb template. It should be an
    ///   XmlID allowing to fetch an ``ir.ui.view``, or an ID of a view or
    ///   an ``ir.ui.view`` record;
    /// :param str model: see ``MailRenderMixin._render_template()``;
    /// :param list res_ids: see ``MailRenderMixin._render_template()``;
    ///
    /// :param dict add_context: additional context to give to renderer. It
    ///   allows to add or update values to base rendering context generated
    ///   by ``MailRenderMixin._render_eval_context()``;
    /// :param dict options: options for rendering propagated to IrQweb render
    ///   (see docstring for available options);
    ///
    /// :returns: {res_id: string of rendered template based on record}
    pub(super) async fn _render_template_qweb_view(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let view_ref: Value = p.get("view_ref", Value::Null)?;
        let model: String = p.get("model", String::new())?;
        let res_ids: Value = p.get("res_ids", Value::Null)?;
        let add_context: Option<Object> = p.opt("add_context")?;
        let options: Option<Object> = p.opt("options")?;
        p.done()?;
        let res_items = res_ids.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
        let mut results = Object::new();
        if res_items.is_empty() {
            return Ok(Ret::Value(Value::Object(results)));
        }

        // prepare template variables
        let mut variables = eval_context_object(recs).await?;
        for (key, value) in add_context.unwrap_or_default() {
            variables.insert(key, value);
        }
        // Python: `view_ref = view_ref.id if isinstance(view_ref, models.BaseModel) else view_ref`
        // — a recordset cannot travel through the dynamic call; the caller passes
        // its id (contract §13).
        for record in tools::render_res_ids(&recs.env().model(&model), &res_items, &mut results).await? {
            variables.insert("object".to_string(), object_ids(&record)?);
            let mut render_kwargs = vals! {"minimal_qcontext": true, "raise_if_not_found": false};
            for (key, value) in options.clone().unwrap_or_default() {
                render_kwargs.insert(key, value);
            }
            match recs
                .model("ir.qweb")
                .call("_render", &[view_ref.clone(), Value::Object(variables.clone())], &render_kwargs)
                .await
            {
                Ok(ret) => {
                    let render_result = ret_value(ret, "ir.qweb._render")?;
                    results.insert(record_key(&record)?, render_result);
                }
                Err(err) => {
                    // Python: `_logger.info("Failed to render template: %s", view_ref, exc_info=True)`
                    log::info!(target: LOGGER_NAME, "Failed to render template: {}: {err}", view_ref.to_string());
                    return Err(OdooError::user(format!("Failed to render template: {}", view_ref.to_string())));
                }
            }
        }
        Ok(Ret::Value(Value::Object(results)))
    }
}

method! {
    /// `_render_template_inline_template(template_txt, model, res_ids,
    /// add_context=None, options=None)` — `@api.model`
    /// (mail_render_mixin.py:575): render a string-based template on records
    /// given by a model and a list of IDs, using inline_template.
    ///
    /// In addition to the generic evaluation context available, some other
    /// variables are added:
    ///
    ///  * ``object``: record based on which the template is rendered;
    ///
    /// :param str template_txt: template text to render
    /// :param str model: see ``MailRenderMixin._render_template()``;
    /// :param list res_ids: see ``MailRenderMixin._render_template()``;
    ///
    /// :param dict add_context: additional context to give to renderer. It
    ///   allows to add or update values to base rendering context generated
    ///   by ``MailRenderMixin._render_inline_template_eval_context()``;
    /// :param dict options: options for rendering (no options available
    ///   currently);
    ///
    /// :returns: {res_id: string of rendered template based on record}
    pub(super) async fn _render_template_inline_template(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let template_txt: Value = p.get("template_txt", Value::Bool(false))?;
        let model: String = p.get("model", String::new())?;
        let res_ids: Value = p.get("res_ids", Value::Null)?;
        let add_context: Option<Object> = p.opt("add_context")?;
        let _options: Option<Object> = p.opt("options")?;
        p.done()?;
        let res_items = res_ids.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
        let mut results = seeded_results(&res_items);
        if !template_txt.is_truthy() || res_items.is_empty() {
            return Ok(Ret::Value(Value::Object(results)));
        }
        let template_txt = template_txt.to_string();
        // Python: `if not self._has_unsafe_expression_template_inline_template(str(template_txt), model):`
        let has_unsafe = ret_value(
            recs.call(
                "_has_unsafe_expression_template_inline_template",
                &[v!(template_txt.clone()), v!(model.clone())],
                &Object::new(),
            )
            .await?,
            "_has_unsafe_expression_template_inline_template",
        )?
        .is_truthy();
        if !has_unsafe {
            // do not call the qweb engine
            return recs
                .call("_render_template_inline_template_regex", &[v!(template_txt), v!(model), res_ids], &Object::new())
                .await;
        }

        if ret_value(recs.call("_is_restricted", &[], &Object::new()).await?, "_is_restricted")?.is_truthy() {
            return Err(restricted_rendering_error(recs).await);
        }

        // prepare template variables
        let mut variables = eval_context_object(recs).await?;
        for (key, value) in add_context.unwrap_or_default() {
            variables.insert(key, value);
        }
        let template_instructions = rendering_tools::parse_inline_template(&template_txt);
        for record in tools::render_res_ids(&recs.env().model(&model), &res_items, &mut results).await? {
            variables.insert("object".to_string(), object_snapshot(&record, &template_instructions).await?);
            // Python: `results[record.id] = render_inline_template(parse_inline_template(str(template_txt)), variables)`
            let rendered = match rendering_tools::render_inline_template(&template_instructions, &mut variables) {
                Ok(rendered) => rendered,
                Err(err) => {
                    // Python: `_logger.info("Failed to render inline_template: \n%s", str(template_txt), exc_info=True)`
                    log::info!(target: LOGGER_NAME, "Failed to render inline_template: \n{template_txt}: {err}");
                    return Err(OdooError::user(format!(
                        "Failed to render inline_template template: {}\nError details: {}",
                        template_txt, err
                    )));
                }
            };
            results.insert(record_key(&record)?, Value::from(rendered));
        }
        Ok(Ret::Value(Value::Object(results)))
    }
}

method! {
    /// `_render_template_inline_template_regex(template_txt, model, res_ids)`
    /// — `@api.model` (mail_render_mixin.py:638): render the inline template in
    /// static mode, without calling safe eval.
    pub(super) async fn _render_template_inline_template_regex(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret> {
        let mut p = Params::new(args, kwargs);
        let template_txt: Value = p.get("template_txt", Value::Bool(false))?;
        let model: String = p.get("model", String::new())?;
        let res_ids: Value = p.get("res_ids", Value::Null)?;
        p.done()?;
        let template = rendering_tools::parse_inline_template(&template_txt.to_string());
        let res_items = res_ids.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
        let mut result = Object::new();
        for record in tools::render_res_ids(&recs.env().model(&model), &res_items, &mut result).await? {
            let mut renderer: Vec<String> = Vec::new();
            for (string, expression, default) in &template {
                renderer.push(string.clone());
                if expression.is_empty() {
                    continue;
                }
                // Python: `if not self.env['ir.qweb']._is_expression_allowed(expression, model):
                //              raise SyntaxError(f"Invalid expression for the regex mode {expression!r}")`
                let allowed = ret_value(
                    recs.model("ir.qweb")
                        .call("_is_expression_allowed", &[v!(expression.clone()), v!(model.clone())], &Object::new())
                        .await?,
                    "ir.qweb._is_expression_allowed",
                )?
                .is_truthy();
                if !allowed {
                    return Err(OdooError::internal(format!(
                        "SyntaxError: Invalid expression for the regex mode {expression:?}"
                    )));
                }
                // Python: `try: value = reduce(...) or default
                //           except KeyError: value = default`
                let value = walked_value(&record, expression, default).await?;
                renderer.push(value.to_string());
            }
            result.insert(record_key(&record)?, Value::from(renderer.join("")));
        }
        Ok(Ret::Value(Value::Object(result)))
    }
}

method! {
    /// `_render_template_postprocess(model, rendered)` — `@api.model`
    /// (mail_render_mixin.py:658): tool method for post processing. In this
    /// method we ensure local links ('/shop/Basil-1') are replaced by global
    /// links ('https://www.mygarden.com/shop/Basil-1').
    ///
    /// :param rendered: result of ``_render_template``;
    ///
    /// :returns: updated version of rendered per record ID
    pub(super) async fn _render_template_postprocess(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model: Value = p.get("model", Value::Bool(false))?;
        let rendered: Object = match p.opt("rendered")? {
            Some(rendered) => rendered,
            None => {
                return Err(OdooError::internal(
                    "_render_template_postprocess() missing 1 required positional argument: 'rendered'",
                ))
            }
        };
        p.done()?;
        // Python: `res_ids = list(filter(None, rendered.keys()))` feeds only the
        // `with_prefetch(res_ids)` of the browse — a no-op in the port.
        let mut rendered = rendered;
        let model_name = model.to_string();
        for (res_id, rendered_html) in rendered.iter_mut() {
            // Python: `base_url = self.env[model].browse(res_id).with_prefetch(res_ids).get_base_url()`
            // — a falsy key browses an empty recordset (Python `browse(None)`).
            let base_url = if model.is_truthy() {
                let ids: Vec<Id> = res_id.parse::<i64>().map(|id| vec![Id::Db(id)]).unwrap_or_default();
                Value::from(recs.env().model(&model_name).browse(ids).get_base_url().await?)
            } else {
                Value::Null
            };
            let html = ret_value(
                recs.call("_replace_local_links", &[rendered_html.clone()], &vals! {"base_url": base_url}).await?,
                "mail.render.mixin._replace_local_links",
            )?;
            *rendered_html = html;
        }
        Ok(Ret::Value(Value::Object(rendered)))
    }
}

method! {
    /// `_process_scheduled_date(scheduled_date)` — `@api.model`
    /// (mail_render_mixin.py:677).
    pub(super) async fn _process_scheduled_date(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mut scheduled_date: Value = p.get("scheduled_date", Value::Bool(false))?;
        p.done()?;
        if scheduled_date.is_truthy() {
            // parse scheduled_date to make it timezone agnostic UTC as expected
            // by the ORM
            // Python: `parsed_datetime = self.env['mail.mail']._parse_scheduled_datetime(scheduled_date)`
            let parsed = ret_value(
                recs.model("mail.mail")
                    .call("_parse_scheduled_datetime", &[scheduled_date.clone()], &Object::new())
                    .await?,
                "mail.mail._parse_scheduled_datetime",
            )?;
            // Python: `scheduled_date = parsed_datetime.replace(tzinfo=None) if parsed_datetime else False`
            // — the port's `Value::Datetime` is a naive UTC datetime already.
            scheduled_date = if parsed.is_truthy() { parsed } else { Value::Bool(false) };
        }
        Ok(Ret::Value(scheduled_date))
    }
}

method! {
    /// `_render_template_get_valid_options()` — `@api.model`
    /// (mail_render_mixin.py:686).
    pub(super) async fn _render_template_get_valid_options(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = recs;
        Params::new(args, kwargs).done()?;
        // Python: `return {'post_process', 'preserve_comments'}` — a set; the
        // port keeps the two elements as an array.
        Ok(Ret::Value(Value::from_vec([v!("post_process"), v!("preserve_comments")])))
    }
}

method! {
    /// `_render_template(template_src, model, res_ids, engine='inline_template',
    /// add_context=None, options=None)` — `@api.model`
    /// (mail_render_mixin.py:690): render the given string on records designed
    /// by model / res_ids using the given rendering engine. Possible engine are
    /// small_web, qweb, or qweb_view.
    ///
    /// :param str template_src: template text to render or xml id of a qweb view;
    /// :param str model: model name of records on which we want to perform
    ///   rendering (aka 'crm.lead');
    /// :param list res_ids: list of ids of records. All should belong to the
    ///   Odoo model given by model;
    /// :param string engine: inline_template, qweb or qweb_view;
    ///
    /// :param dict add_context: additional context to give to renderer. It
    ///   allows to add or update values to base rendering context generated
    ///   by ``MailRenderMixin._render_<engine>_eval_context()``;
    /// :param dict options: options for rendering. Use in this method and also
    ///   propagated to rendering sub-methods. May contain notably
    ///
    ///   ```text
    ///   boolean post_process: perform a post processing on rendered result
    ///   (notably html links management). See _render_template_postprocess;
    ///   boolean preserve_comments: if set, comments are preserved. Default
    ///   behavior is to remove them. It is used notably for browser-specific
    ///   code implemented like comments;
    ///   ```
    ///
    /// :returns: ``{res_id: string of rendered template based on record}``
    pub(super) async fn _render_template(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let template_src: Value = p.get("template_src", Value::Null)?;
        let model: String = p.get("model", String::new())?;
        let res_ids: Value = p.get("res_ids", Value::Null)?;
        let engine: String = p.get("engine", "inline_template".to_string())?;
        let add_context: Option<Object> = p.opt("add_context")?;
        let options: Option<Object> = p.opt("options")?;
        p.done()?;
        let options = options.unwrap_or_default();

        // Python: `if not isinstance(res_ids, (list, tuple)): raise ValueError(...)`
        if res_ids.as_slice().is_none() {
            return Err(OdooError::internal(format!(
                "ValueError: Template rendering should only be called with a list of IDs. Received \u{201c}{}\u{201d} instead.",
                res_ids.py_repr(),
            )));
        }
        // Python: `if engine not in ('inline_template', 'qweb', 'qweb_view'): raise ValueError(...)`
        if !matches!(engine.as_str(), "inline_template" | "qweb" | "qweb_view") {
            return Err(OdooError::internal(format!(
                "ValueError: Template rendering supports only inline_template, qweb, or qweb_view (view or raw); received {} instead.",
                engine
            )));
        }
        // Python: `if not set((options or {}).keys()) <= valid_render_options: raise ValueError(...)`
        let valid = ret_value(
            recs.call("_render_template_get_valid_options", &[], &Object::new()).await?,
            "_render_template_get_valid_options",
        )?;
        let valid: Vec<String> =
            valid.as_slice().map(|items| items.iter().map(Value::to_string).collect()).unwrap_or_default();
        let mut invalid: Vec<String> =
            options.keys().filter(|key| !valid.iter().any(|name| name == *key)).cloned().collect();
        if !invalid.is_empty() {
            // Python joins a set (arbitrary order); the port sorts for a stable
            // message.
            invalid.sort();
            return Err(OdooError::internal(format!(
                "ValueError: Those values are not supported as options when rendering: {}",
                invalid.join(", ")
            )));
        }

        let add_context_value = add_context.map_or(Value::Null, Value::Object);
        let options_value = Value::Object(options.clone());
        let rendered = if engine == "qweb_view" {
            ret_value(
                recs.call(
                    "_render_template_qweb_view",
                    &[template_src, v!(model.clone()), res_ids],
                    &vals! {"add_context": add_context_value, "options": options_value},
                )
                .await?,
                "_render_template_qweb_view",
            )?
        } else if engine == "qweb" {
            ret_value(
                recs.call(
                    "_render_template_qweb",
                    &[template_src, v!(model.clone()), res_ids],
                    &vals! {"add_context": add_context_value, "options": options_value},
                )
                .await?,
                "_render_template_qweb",
            )?
        } else {
            ret_value(
                recs.call(
                    "_render_template_inline_template",
                    &[template_src, v!(model.clone()), res_ids],
                    &vals! {"add_context": add_context_value, "options": options_value},
                )
                .await?,
                "_render_template_inline_template",
            )?
        };

        // Python: `if options.get('post_process'): rendered = self._render_template_postprocess(model, rendered)`
        if options.get("post_process").is_some_and(Value::is_truthy) {
            let rendered = ret_value(
                recs.call("_render_template_postprocess", &[v!(model), rendered], &Object::new()).await?,
                "_render_template_postprocess",
            )?;
            return Ok(Ret::Value(rendered));
        }
        Ok(Ret::Value(rendered))
    }
}

method! {
    /// `_render_lang(res_ids, engine='inline_template')`
    /// (mail_render_mixin.py:755): given some record ids, return the lang for
    /// each record based on lang field of template or through specific
    /// context-based key. Lang is computed by performing a rendering on
    /// res_ids, based on self.render_model.
    ///
    /// :param list res_ids: list of ids of records. All should belong to the
    ///   Odoo model given by model;
    /// :param string engine: inline_template or qweb_view;
    ///
    /// :return: {res_id: lang code (i.e. en_US)}
    pub(super) async fn _render_lang(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let res_ids: Value = p.get("res_ids", Value::Null)?;
        let engine: String = p.get("engine", "inline_template".to_string())?;
        p.done()?;
        recs.ensure_one()?;
        let lang = recs.get("lang").await?;
        if lang.is_truthy() {
            // Python: `rendered_langs = self._render_template(self.lang, self.render_model, res_ids, engine=engine)`
            let rendered = ret_value(
                recs.call(
                    "_render_template",
                    &[lang, recs.get("render_model").await?, res_ids],
                    &vals! {"engine": engine},
                )
                .await?,
                "_render_template",
            )?;
            return Ok(Ret::Value(rendered));
        }
        let res_items = res_ids.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
        // Python: `rendered_langs = dict.fromkeys(res_ids, "")`
        let mut rendered_langs = seeded_results(&res_items);
        // Python: `records = self.env[self.render_model].browse(filter(None, res_ids))`
        let render_model = recs.get("render_model").await?.to_string();
        let truthy_ids: Vec<i64> =
            res_items.iter().filter(|v| v.is_truthy()).filter_map(Value::as_i64).collect();
        let records = recs.env().model(&render_model).browse(truthy_ids);
        // Python: `customers = records._mail_get_partners()` — travels as
        // `{res_id: [partner ids]}` (contract §13).
        let customers = ret_value(records.call("_mail_get_partners", &[], &Object::new()).await?, "mail.thread._mail_get_partners")?;
        for record in records.iter() {
            let record_id = db_id(&record.id()?)?;
            // Python: `partner = customers[record.id][0] if customers[record.id] else self.env['res.partner']`
            let partners = customers.get(&record_id.to_string()).map(super::ids_of_value).unwrap_or_default();
            let lang = match partners.first() {
                Some(partner_id) => {
                    recs.env().model("res.partner").browse(vec![partner_id.clone()]).get("lang").await?
                }
                // an empty recordset's lang is falsy; `get` errors on
                // non-singleton recordsets
                None => Value::Bool(false),
            };
            rendered_langs.insert(record_id.to_string(), lang);
        }
        Ok(Ret::Value(Value::Object(rendered_langs)))
    }
}

method! {
    /// `_classify_per_lang(res_ids, engine='inline_template')`
    /// (mail_render_mixin.py:781): given some record ids, return for computed
    /// each lang a contextualized template and its subset of res_ids.
    ///
    /// :param list res_ids: list of ids of records (all belonging to same model
    ///   defined by self.render_model)
    /// :param string engine: inline_template, qweb, or qweb_view;
    /// :return: {lang: (template with lang=lang_code if specific lang computed
    ///   or template, res_ids targeted by that language}
    ///
    /// The template recordsets travel as their ids (contract §13): each entry
    /// is a `[template_ids, res_ids]` pair, and the caller rebuilds the
    /// context from the lang key.
    pub(super) async fn _classify_per_lang(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let res_ids: Value = p.get("res_ids", Value::Null)?;
        let engine: String = p.get("engine", "inline_template".to_string())?;
        p.done()?;
        recs.ensure_one()?;
        let res_items = res_ids.as_slice().map(<[Value]>::to_vec).unwrap_or_default();

        let mut lang_to_res_ids: Vec<(String, Vec<Value>)> = Vec::new();
        if let Some(preview_lang) =
            recs.env().context().get("template_preview_lang").filter(|value| value.is_truthy()).cloned()
        {
            // Python: `lang_to_res_ids = {self.env.context['template_preview_lang']: res_ids}`
            lang_to_res_ids.push((preview_lang.to_string(), res_items));
        } else {
            let rendered =
                ret_value(recs.call("_render_lang", &[res_ids], &vals! {"engine": engine}).await?, "_render_lang")?;
            // Python: `for res_id, lang in self._render_lang(res_ids, engine=engine).items():
            //              lang_to_res_ids.setdefault(lang, []).append(res_id)`
            for (res_id, lang) in rendered.as_object().unwrap_or(&Object::new()) {
                let res_id = match res_id.parse::<i64>() {
                    Ok(id) => Value::Int(id),
                    Err(_) => Value::Str(res_id.clone()),
                };
                match lang_to_res_ids.iter_mut().find(|(existing, _)| *existing == lang.to_string()) {
                    Some((_, ids)) => ids.push(res_id),
                    None => lang_to_res_ids.push((lang.to_string(), vec![res_id])),
                }
            }
        }

        let mut out = Object::new();
        for (lang, lang_res_ids) in lang_to_res_ids {
            out.insert(lang, Value::Tuple(vec![rec_ids_value(recs)?, Value::from_vec(lang_res_ids)]));
        }
        Ok(Ret::Value(Value::Object(out)))
    }
}

method! {
    /// `_render_field(field, res_ids, engine='inline_template', compute_lang=False,
    /// res_ids_lang=False, set_lang=False, add_context=None, options=None)`
    /// (mail_render_mixin.py:806): given some record ids, render a template
    /// located on field on all records. ``field`` should be a field of self
    /// (i.e. ``body_html`` on ``mail.template``). res_ids are record IDs linked
    /// to ``model`` field on self.
    ///
    /// :param field: a field name existing on self;
    /// :param list res_ids: list of ids of records (all belonging to same model
    ///   defined by ``self.render_model``)
    /// :param string engine: inline_template, qweb, or qweb_view;
    ///
    /// :param boolean compute_lang: compute language to render on translated
    ///   version of the template instead of default (probably english) one.
    ///   Language will be computed based on ``self.lang``;
    /// :param dict res_ids_lang: record id to lang, e.g. already rendered
    ///   using another way;
    /// :param string set_lang: force language for rendering. It should be a
    ///   valid lang code matching an activate res.lang. Checked only if
    ///   ``compute_lang`` is False;
    ///
    /// :param dict add_context: additional context to give to renderer;
    /// :param dict options: options for rendering. Use in this method and also
    ///   propagated to rendering sub-methods. Base values come from the field
    ///   (coming from ``render_options`` parameter) and are updated by this
    ///   optional dictionary. May contain notably
    ///
    ///   ```text
    ///   boolean post_process: perform a post processing on rendered result
    ///   (notably html links management). See _render_template_postprocess;
    ///   boolean preserve_comments: if set, comments are preserved. Default
    ///   behavior is to remove them. It is used notably for browser-specific
    ///   code implemented like comments;
    ///   ```
    ///
    /// :return: {res_id: string of rendered template based on record}
    pub(super) async fn _render_field(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field: String = p.get("field", String::new())?;
        let res_ids: Value = p.get("res_ids", Value::Null)?;
        let engine: String = p.get("engine", "inline_template".to_string())?;
        let compute_lang: bool = p.get("compute_lang", false)?;
        let res_ids_lang: Value = p.get("res_ids_lang", Value::Bool(false))?;
        let set_lang: Value = p.get("set_lang", Value::Bool(false))?;
        let add_context: Option<Object> = p.opt("add_context")?;
        let options: Option<Object> = p.opt("options")?;
        p.done()?;
        // Python: `if field not in self: raise ValueError(...)`
        if recs.class().field(&field).is_none() {
            return Err(OdooError::internal(format!(
                "ValueError: Rendering of {field} is not possible as not defined on template."
            )));
        }
        recs.ensure_one()?;
        let res_items = res_ids.as_slice().map(<[Value]>::to_vec).unwrap_or_default();

        // Python: `templates_res_ids`: {lang: (template with lang=lang, res_ids)}
        let mut templates_res_ids: Vec<(String, Vec<Value>)> = Vec::new();
        if compute_lang {
            let classified = ret_value(
                recs.call("_classify_per_lang", &[res_ids.clone()], &vals! {"engine": engine.clone()}).await?,
                "_classify_per_lang",
            )?;
            for (lang, pair) in classified.as_object().unwrap_or(&Object::new()) {
                let ids = pair
                    .as_slice()
                    .and_then(|parts| parts.get(1))
                    .and_then(Value::as_slice)
                    .map(<[Value]>::to_vec)
                    .unwrap_or_default();
                templates_res_ids.push((lang.clone(), ids));
            }
        } else if res_ids_lang.is_truthy() {
            // Python: `for res_id, lang in res_ids_lang.items():
            //              lang_values = templates_res_ids.setdefault(lang, (self.with_context(lang=lang), []))
            //              lang_values[1].append(res_id)`
            for (res_id, lang) in res_ids_lang.as_object().unwrap_or(&Object::new()) {
                let res_id = match res_id.parse::<i64>() {
                    Ok(id) => Value::Int(id),
                    Err(_) => Value::Str(res_id.clone()),
                };
                match templates_res_ids.iter_mut().find(|(existing, _)| *existing == lang.to_string()) {
                    Some((_, ids)) => ids.push(res_id),
                    None => templates_res_ids.push((lang.to_string(), vec![res_id])),
                }
            }
        } else if set_lang.is_truthy() {
            // Python: `templates_res_ids = {set_lang: (self.with_context(lang=set_lang), res_ids)}`
            templates_res_ids.push((set_lang.to_string(), res_items));
        } else {
            // Python: `templates_res_ids = {self.env.context.get('lang'): (self, res_ids)}`
            let lang = recs.env().context().get("lang").cloned().unwrap_or(Value::Null);
            templates_res_ids.push((super::result_key(&lang), res_items));
        }

        // Python: `f = self._fields[field]; if hasattr(f, 'render_engine') and f.render_engine:
        //              engine = f.render_engine` — `FieldDef` cannot carry
        // `render_engine` / `render_options` (see the status file); the engine
        // and the options stay the caller's.
        let add_context_value = add_context.map_or(Value::Null, Value::Object);
        let mut out = Object::new();
        for (lang, tpl_res_ids) in &templates_res_ids {
            let template = template_for_lang(recs, lang);
            let rendered = ret_value(
                template
                    .call(
                        "_render_template",
                        &[
                            template.get(&field).await?,
                            template.get("render_model").await?,
                            Value::from_vec(tpl_res_ids.clone()),
                        ],
                        &vals! {
                            "engine": engine.clone(),
                            "add_context": add_context_value.clone(),
                            "options": Value::Object(options.clone().unwrap_or_default()),
                        },
                    )
                    .await?,
                "_render_template",
            )?;
            for (res_id, rendered_html) in rendered.as_object().unwrap_or(&Object::new()) {
                out.insert(res_id.clone(), rendered_html.clone());
            }
        }
        Ok(Ret::Value(Value::Object(out)))
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// The spans the t-out matcher finds, as (tag, expr, default) with the
    /// replaced text (mail_render_mixin.py:512-517).
    fn matches(source: &str) -> Vec<(String, String, Option<String>)> {
        find_tout_matches(source).into_iter().map(|m| (m.tag, m.expr, m.default)).collect()
    }

    #[test]
    fn test_find_tout_matches_self_closing() {
        // `<span t-out='object.name'/>` — no default
        assert_eq!(
            matches("<span t-out='object.name'/>x"),
            vec![("span".to_string(), "object.name".to_string(), None)]
        );
        // double quotes
        assert_eq!(
            matches("<span t-out=\"object.name\"/>"),
            vec![("span".to_string(), "object.name".to_string(), None)]
        );
    }

    #[test]
    fn test_find_tout_matches_with_content_default() {
        // the content between the tags is the default (group 9)
        assert_eq!(
            matches("<span t-out='object.name'>fallback</span>"),
            vec![("span".to_string(), "object.name".to_string(), Some("fallback".to_string()))]
        );
        // whitespace around the default stays out of the group (the lazy
        // content ends before the maximal whitespace run)
        assert_eq!(
            matches("<t t-out='object.x'>  a  b  </t>"),
            vec![("t".to_string(), "object.x".to_string(), Some("a  b".to_string()))]
        );
    }

    #[test]
    fn test_find_tout_matches_requires_the_same_quote_and_tag() {
        // the closing quote must repeat the opening one (`\2`)
        assert!(matches("<span t-out='object.name\"/>").is_empty());
        // the closing tag must repeat the tag name (`\1`)
        assert!(matches("<span t-out='object.name'>x</i>").is_empty());
        // a `>` in the content cannot be crossed
        assert!(matches("<span t-out='object.name'>a>b</span>").is_empty());
        // the first attribute must be t-out
        assert!(matches("<span class=\"x\" t-out='object.name'/>").is_empty());
        // no whitespace is allowed between the tag name and `t-out=`... the
        // `[\s|\n]+` run is required, but `t-out` must follow it directly
        assert!(matches("<span t-out = 'object.name'/>").is_empty());
    }

    #[test]
    fn test_find_tout_matches_multiple_and_pipes() {
        // two matches; re.sub replaces them in order
        let found = matches("a<span t-out='b'/>c<t t-out='d'>e</t>f");
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].1, "b");
        assert_eq!(found[1].1, "d");
        assert_eq!(found[1].2, Some("e".to_string()));
        // `|` belongs to the `[\s|\n]` class of the Python pattern
        assert_eq!(matches("<span |t-out='b' | />"), vec![("span".to_string(), "b".to_string(), None)]);
    }
}

