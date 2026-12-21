//! Port of `odoo/addons/base/models/ir_qweb.py` lines 1719-2815 (unit
//! base-ir-qweb-2): the compilation pipeline — `_directives_eval_order`,
//! `_compile_root`, `_compile_node`, `_compile_static_node`,
//! `_compile_directives`, `_compile_directive` and the `_compile_directive_*`
//! family.
//!
//! Python compiles a template tree into Python source code (a generator
//! function); these functions are the faithful port of that code generation:
//! each takes `(recs, el, compile_context, level)` and returns the generated
//! code lines. The pipeline is driven by `_generate_code` (unit base-ir-qweb),
//! which calls `compile::compile_root`; the compilation does not touch the
//! database, so everything here is synchronous.
//!
//! The calls to the `ir.qweb` methods defined before line 1719
//! (`_compile_expr`, `_compile_format`, `_append_text`, ...) are unit-boundary
//! seams at the bottom of this file (`todo!` until integration).

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use odoo_tools::xml_utils::XmlNode;

use super::rendering::post_processing_att;
use super::{
    attrib_repr, clear_attrib, CompileContext, NsMap, FIRST_RSTRIP_REGEXP, LSTRIP_REGEXP, LOGGER,
    SPECIAL_DIRECTIVES, T_CALL_SLOT, VARNAME_REGEXP, VOID_ELEMENTS, escape, element_open_tag_xml,
    element_tags, getpath, indent_code,
};

// ---------------------------------------------------------------------------
// order
// ---------------------------------------------------------------------------

/// `_directives_eval_order(self)`: list all supported directives in the order
/// in which they should be evaluated on a given element. For instance, a node
/// bearing both ``foreach`` and ``if`` should see ``foreach`` executed before
/// ``if`` aka
///
/// ```xml
/// <el t-foreach="foo" t-as="bar" t-if="bar">
/// ```
///
/// should be equivalent to
///
/// ```xml
/// <t t-foreach="foo" t-as="bar">
///     <t t-if="bar">
///         <el>
/// ```
///
/// then this method should return ``['foreach', 'if']``.
pub fn directives_eval_order() -> Vec<&'static str> {
    vec![
        "elif", // Must be the first because compiled by the previous if.
        "else", // Must be the first because compiled by the previous if.
        "debug",
        "log",
        "groups",
        "as",
        "foreach",
        "if",
        "call-assets",
        "lang",
        "options",
        "call",
        "att",
        "field",
        "out",
        "tag-open",
        "set",
        "inner-content",
        "tag-close",
    ]
}

// ---------------------------------------------------------------------------
// compile
// ---------------------------------------------------------------------------

/// `_compile_root(self, element, compile_context)`.
pub fn compile_root<'d>(
    recs: &Records,
    element: &XmlNode<'d>,
    compile_context: &mut CompileContext,
) -> OdooResult<Vec<String>> {
    element.remove_attribute("t-name");
    if let Some(text) = element.text() {
        if !text.is_empty() {
            element.set_text(Some(FIRST_RSTRIP_REGEXP.replace(&text, "${2}").as_ref()));
        }
    }
    compile_node(recs, element, compile_context, 1)
}

/// `_compile_node(self, el, compile_context, level)`: compile the given
/// element into python code.
///
/// The t-* attributes (directives) will be converted to a python instruction.
/// If there are no t-* attributes, the element will be considered static.
///
/// Directives are compiled using the order provided by the
/// `directives_eval_order` method (and create the
/// `compile_context['iter_directives']` iterator). For compilation, the
/// directives supported are those with a compilation method
/// `_compile_directive_*`.
///
/// :return: list of string
pub fn compile_node<'d>(
    recs: &Records,
    el: &XmlNode<'d>,
    compile_context: &mut CompileContext,
    level: usize,
) -> OdooResult<Vec<String>> {
    // Internal directive used to skip a rendering.
    if el.get("t-qweb-skip").is_some() {
        return Ok(Vec::new());
    }

    // if tag don't have qweb attributes don't use directives
    if is_static_node(el, compile_context)? {
        return compile_static_node(recs, el, compile_context, level);
    }

    let path = getpath(el);
    let xml = element_open_tag_xml(el)?;
    compile_context.qweb_error_path_xml[0] = compile_context.ref_.clone();
    compile_context.qweb_error_path_xml[1] = Value::from(path.clone());
    compile_context.qweb_error_path_xml[2] = Value::from(xml.clone());
    let mut body = vec![indent_code(
        &format!(
            "# element: {}, {}",
            Value::from(path).py_repr(),
            Value::from(xml).py_repr()
        ),
        level,
    )];

    // create an iterator on directives to compile in order
    compile_context.iter_directives = 0;

    // add technical directive tag-open, tag-close, inner-content and take
    // care of the namspace
    let el_nsmap = element_nsmap(el)?;
    let (unqualified_el_tag, el_tag) = if el_nsmap.is_empty() {
        (el.tag().unwrap_or_default(), el.tag().unwrap_or_default())
    } else {
        // Etree will remove the ns prefixes indirection by inlining the corresponding
        // nsmap definition into the tag attribute. Restore the tag and prefix here.
        // Note: we do not support namespace dynamic attributes, we need a default URI
        // on the root and use attribute directive t-att="{'xmlns:example': value}".
        element_tags(el)
    };

    if unqualified_el_tag != "t" {
        el.set("t-tag-open", &el_tag);
        if !VOID_ELEMENTS.contains(&el_tag.as_str()) {
            el.set("t-tag-close", &el_tag);
        }
    }

    let has_out_or_field =
        el.attrib().iter().any(|(name, _)| name == "t-out" || name == "t-field");
    if !has_out_or_field {
        el.set("t-inner-content", "True");
    }

    body.extend(compile_directives(recs, el, compile_context, level)?);
    Ok(body)
}

/// `_compile_static_node(self, el, compile_context, level)`: compile a purely
/// static element into a list of string.
pub fn compile_static_node<'d>(
    recs: &Records,
    el: &XmlNode<'d>,
    compile_context: &mut CompileContext,
    level: usize,
) -> OdooResult<Vec<String>> {
    // self._pre_processing_att(el.attrib): the attribute values are mutated in
    // place on the element (the `.translate` suffixes are removed).
    {
        let mut attrib = attrib_object(el);
        pre_processing_att(&mut attrib)?;
        for (name, value) in attrib {
            el.set(&name, &value.to_string());
        }
    }

    let el_nsmap = element_nsmap(el)?;
    let mut original_nsmap: Option<NsMap> = None;
    let (unqualified_el_tag, el_tag);
    let mut attrib = Object::new();
    if el_nsmap.is_empty() {
        let tag = el.tag().unwrap_or_default();
        unqualified_el_tag = tag.clone();
        el_tag = tag;
        for (name, value) in el.attrib() {
            attrib.insert(name, Value::from(value));
        }
    } else {
        // Etree will remove the ns prefixes indirection by inlining the corresponding
        // nsmap definition into the tag attribute. Restore the tag and prefix here.
        let (u, t) = element_tags(el);
        unqualified_el_tag = u;
        el_tag = t;

        // If `el` introduced new namespaces, write them as attribute by using the
        // `attrib` dict.
        for (ns_prefix, ns_definition) in namespace_difference(&el_nsmap, &compile_context.nsmap) {
            match ns_prefix {
                None => {
                    attrib.insert("xmlns".to_string(), Value::from(ns_definition));
                }
                Some(ns_prefix) => {
                    attrib.insert(format!("xmlns:{ns_prefix}"), Value::from(ns_definition));
                }
            }
        }

        // Etree will also remove the ns prefixes indirection in the attributes. As we only have
        // the namespace definition, we'll use an nsmap where the keys are the definitions and
        // the values the prefixes in order to get back the right prefix and restore it.
        let nsprefixmap =
            inverted_namespaces(compile_context.nsmap.iter().chain(el_nsmap.iter()).cloned());
        for (key, value) in el.attrib() {
            let (namespace, local) = split_clark_name(&key);
            match namespace {
                Some(namespace) => {
                    let prefix =
                        nsprefixmap.get(&namespace).and_then(Value::as_str).unwrap_or_default();
                    attrib.insert(format!("{prefix}:{local}"), Value::from(value));
                }
                None => {
                    attrib.insert(key, Value::from(value));
                }
            }
        }

        // Update the dict of inherited namespaces before continuing the recursion. Note:
        // since `compile_context['nsmap']` is a dict (and therefore mutable) and we do **not**
        // want changes done in deeper recursion to be visible in earlier ones, we'll pass
        // a copy before continuing the recursion and restore the original afterwards.
        original_nsmap = Some(compile_context.nsmap.clone());
    }

    attrib.insert("__is_static_node".to_string(), v!(true));
    let attrib = post_processing_att(&el.tag().unwrap_or_default(), attrib)?;

    if unqualified_el_tag != "t" {
        let attributes = attrib
            .iter()
            .filter(|(_, value)| value.is_truthy() || value.as_str().is_some())
            .map(|(name, value)| format!(" {}=\"{}\"", name, escape(&value.to_string())))
            .collect::<Vec<_>>()
            .join("");
        append_text(&format!("<{el_tag}{attributes}"), compile_context)?;
        if VOID_ELEMENTS.contains(&el_tag.as_str()) {
            append_text("/>", compile_context)?;
        } else {
            append_text(">", compile_context)?;
        }
    }

    clear_attrib(el);

    let body = if el_nsmap.is_empty() {
        compile_directive(recs, el, compile_context, "inner-content", level)?
    } else {
        upsert_namespaces(&mut compile_context.nsmap, &el_nsmap);
        let body = compile_directive(recs, el, compile_context, "inner-content", level)?;
        compile_context.nsmap = original_nsmap.expect("saved in the namespaced branch");
        body
    };

    if unqualified_el_tag != "t" && !VOID_ELEMENTS.contains(&el_tag.as_str()) {
        append_text(&format!("</{el_tag}>"), compile_context)?;
    }

    Ok(body)
}

/// `_compile_directives(self, el, compile_context, level)`: compile the given
/// element, following the directives given in the iterator
/// `compile_context['iter_directives']` created by the `_compile_node` method.
///
/// :return: list of code lines
pub fn compile_directives<'d>(
    recs: &Records,
    el: &XmlNode<'d>,
    compile_context: &mut CompileContext,
    level: usize,
) -> OdooResult<Vec<String>> {
    if is_static_node(el, compile_context)? {
        el.remove_attribute("t-tag-open");
        el.remove_attribute("t-inner-content");
        el.remove_attribute("t-tag-close");
        return compile_static_node(recs, el, compile_context, level);
    }

    let (ref_value, path, xml) = error_path_xml(compile_context);

    let mut code = Vec::new();

    // compile the directives still present on the element
    while let Some(directive) = compile_context.next_directive() {
        if el.get(&format!("t-{directive}")).is_some() {
            code.extend(compile_directive(recs, el, compile_context, directive, level)?);
        } else if directive == "groups" {
            if el.get("groups").is_some() {
                code.extend(compile_directive(recs, el, compile_context, directive, level)?);
            }
        } else if directive == "att" {
            code.extend(compile_directive(recs, el, compile_context, directive, level)?);
        } else if directive == "options" {
            let has_options =
                el.attrib().iter().any(|(name, _)| name.starts_with("t-options-"));
            if has_options {
                code.extend(compile_directive(recs, el, compile_context, directive, level)?);
            }
        }
    }

    // compile unordered directives still present on the element.
    // NOTE: the Python passes the loop variable `directive` of the previous
    // loop here — it always holds the last item of the eval order
    // ('tag-close') when this code is reached; the behaviour is replicated
    // exactly (ir_qweb.py:1923).
    let directive = "tag-close";
    for (att, _) in el.attrib() {
        let handler = att.strip_prefix("t-").map(|name| name.replace('-', "_"));
        let has_handler = handler.as_deref().map(has_compile_handler).unwrap_or(false);
        if !SPECIAL_DIRECTIVES.contains(&att.as_str()) && att.starts_with("t-") && has_handler {
            code.extend(compile_directive(recs, el, compile_context, directive, level)?);
        }
    }

    let remaining: Vec<String> = el
        .attrib()
        .iter()
        .map(|(name, _)| name.clone())
        .filter(|name| !SPECIAL_DIRECTIVES.contains(&name.as_str()))
        .collect();
    if !remaining.is_empty() {
        let template = match &compile_context.ref_name {
            Some(ref_name) if !ref_name.is_empty() => ref_name.clone(),
            _ => ref_value.to_string(),
        };
        odoo::netsvc::Logger::new(LOGGER).warning(format!(
            "Unknown directives or unused attributes: {{{}}} from {}\nPath: {}\nTemplate: {}",
            remaining.join(", "),
            xml,
            path,
            template,
        ));
    }

    Ok(code)
}

/// `_compile_directive(self, el, compile_context, directive, level)`.
pub fn compile_directive<'d>(
    recs: &Records,
    el: &XmlNode<'d>,
    compile_context: &mut CompileContext,
    directive: &str,
    level: usize,
) -> OdooResult<Vec<String>> {
    let mut code_directive = match directive {
        "elif" => compile_directive_elif(recs, el, compile_context, level)?,
        "else" => compile_directive_else(recs, el, compile_context, level)?,
        "debug" => compile_directive_debug(recs, el, compile_context, level)?,
        "log" => compile_directive_log(recs, el, compile_context, level)?,
        "groups" => compile_directive_groups(recs, el, compile_context, level)?,
        "as" => compile_directive_as(recs, el, compile_context, level)?,
        "foreach" => compile_directive_foreach(recs, el, compile_context, level)?,
        "if" => compile_directive_if(recs, el, compile_context, level)?,
        "call-assets" => compile_directive_call_assets(recs, el, compile_context, level)?,
        "lang" => compile_directive_lang(recs, el, compile_context, level)?,
        "options" => compile_directive_options(recs, el, compile_context, level)?,
        "call" => compile_directive_call(recs, el, compile_context, level)?,
        "att" => compile_directive_att(recs, el, compile_context, level)?,
        "field" => compile_directive_field(recs, el, compile_context, level)?,
        "out" => compile_directive_out(recs, el, compile_context, level)?,
        "tag-open" => compile_directive_tag_open(recs, el, compile_context, level)?,
        "set" => compile_directive_set(recs, el, compile_context, level)?,
        "inner-content" => compile_directive_inner_content(recs, el, compile_context, level)?,
        "tag-close" => compile_directive_tag_close(recs, el, compile_context, level)?,
        "value" => compile_directive_value(recs, el, compile_context, level)?,
        "valuef" => compile_directive_valuef(recs, el, compile_context, level)?,
        "consumed-options" => {
            compile_directive_consumed_options(recs, el, compile_context, level)?
        }
        "placeholder" => {
            todo!("TODO(port): ir_qweb.py:1931 uses _compile_directive_placeholder (addon html_editor)")
        }
        other => {
            return Err(OdooError::internal(format!(
                "ir.qweb has no compile handler for the directive {other:?}"
            )));
        }
    };

    if compile_context.flag("profile")
        && !matches!(directive, "inner-content" | "tag-open" | "tag-close")
    {
        let indent = "    ".repeat(level);
        let enter = format!(
            "{indent}self.env.context['qweb_tracker'].enter_directive({}, {}, {})",
            Value::from(directive).py_repr(),
            attrib_repr(el),
            compile_context.qweb_error_path_xml[1].py_repr(),
        );
        let leave = format!(
            "{indent}self.env.context['qweb_tracker'].leave_directive({}, {}, {})",
            Value::from(directive).py_repr(),
            attrib_repr(el),
            compile_context.qweb_error_path_xml[1].py_repr(),
        );
        if !code_directive.is_empty() {
            let mut wrapped = vec![enter];
            wrapped.extend(code_directive);
            wrapped.push(leave);
            code_directive = wrapped;
        }
    }
    Ok(code_directive)
}

// ---------------------------------------------------------------------------
// compile directives
// ---------------------------------------------------------------------------

/// `_compile_directive_debug(self, el, compile_context, level)`: compile
/// `t-debug` expressions into a python code as a list of strings.
///
/// The code will contains the call to the debugger chosen from the valid
/// list.
pub fn compile_directive_debug<'d>(
    _recs: &Records,
    el: &XmlNode<'d>,
    compile_context: &mut CompileContext,
    level: usize,
) -> OdooResult<Vec<String>> {
    let debugger = match el.get("t-debug") {
        Some(value) => value.to_string(),
        None => return Err(OdooError::internal("'t-debug'")),
    };
    el.remove_attribute("t-debug");
    let mut code = Vec::new();
    if compile_context.flag("dev_mode") {
        code.push(indent_code(
            &format!("self._debug_trace({}, values)", Value::from(debugger).py_repr()),
            level,
        ));
    } else {
        odoo::netsvc::Logger::new(LOGGER)
            .warning("@t-debug in template is only available in qweb dev mode");
    }
    Ok(code)
}

/// `_compile_directive_options(self, el, compile_context, level)`: compile
/// t-options and add to the dict the t-options-xxx. Will create the dictionary
/// ``values['__qweb_options__']`` in compiled code.
pub fn compile_directive_options<'d>(
    _recs: &Records,
    el: &XmlNode<'d>,
    compile_context: &mut CompileContext,
    level: usize,
) -> OdooResult<Vec<String>> {
    let mut code = Vec::new();
    let mut dict_options = Vec::new();
    for (key, _) in el.attrib() {
        if key.starts_with("t-options-") {
            let value = el.get(&key).unwrap_or_default().to_string();
            el.remove_attribute(&key);
            let option_name = &key[10..];
            dict_options.push(format!(
                "{}:{}",
                Value::from(option_name).py_repr(),
                compile_expr(&Value::from(value), compile_context, false)?
            ));
        }
    }

    let t_options = el.get("t-options").map(|v| v.to_string());
    el.remove_attribute("t-options");
    if t_options.is_some() && !dict_options.is_empty() {
        code.push(indent_code(
            &format!(
                "values['__qweb_options__'] = {{**{}, {}}}",
                compile_expr(&Value::from(t_options.clone()), compile_context, false)?,
                dict_options.join(", "),
            ),
            level,
        ));
    } else if !dict_options.is_empty() {
        code.push(indent_code(
            &format!("values['__qweb_options__'] = {{{}}}", dict_options.join(", ")),
            level,
        ));
    } else if let Some(t_options) = &t_options {
        code.push(indent_code(
            &format!(
                "values['__qweb_options__'] = {}",
                compile_expr(&Value::from(t_options.clone()), compile_context, false)?
            ),
            level,
        ));
    } else {
        code.push(indent_code("values['__qweb_options__'] = {}", level));
    }

    el.set("t-consumed-options", if code.is_empty() { "False" } else { "True" });

    Ok(code)
}

/// `_compile_directive_consumed_options(self, el, compile_context, level)`.
#[allow(unused_variables)]
pub fn compile_directive_consumed_options<'d>(
    recs: &Records,
    el: &XmlNode<'d>,
    compile_context: &mut CompileContext,
    level: usize,
) -> OdooResult<Vec<String>> {
    Err(OdooError::internal(
        "the t-options must be on the same tag as a directive that consumes it \
         (for example: t-out, t-field, t-call)",
    ))
}

/// `_compile_directive_att(self, el, compile_context, level)`: compile the
/// attributes of the given elements.
///
/// The compiled function will create the ``attrs`` dictionary. Then the
/// dictionary will be output.
///
/// The new namespaces of the current element.
///
/// The static attributes (not prefixed by ``t-``) are add to the dictionary
/// in first.
///
/// The dynamic attributes values will be add after. The dynamic attributes
/// has different origins.
///
/// - value from key equal to ``t-att``: python dictionary expression;
/// - value from keys that start with ``t-att-``: python expression;
/// - value from keys that start with ``t-attf-``: format string expression.
pub fn compile_directive_att<'d>(
    _recs: &Records,
    el: &XmlNode<'d>,
    compile_context: &mut CompileContext,
    level: usize,
) -> OdooResult<Vec<String>> {
    let mut code: Vec<String> = Vec::new();
    let el_nsmap = element_nsmap(el)?;
    let is_t = if el_nsmap.is_empty() {
        el.tag().as_deref() == Some("t")
    } else {
        el.local_name() == "t"
    };
    if is_t {
        // if it's an invisible element <t>
        if el.get("t-out").is_none()
            && el.get("t-esc").is_none()
            && el.get("t-raw").is_none()
            && el.getparent().is_some()
        {
            // if this invisible doesn't generate content, attributes will never be consumed
            return Ok(code);
        }
        if el.get("t-consumed-options").map(|v| v != "True").unwrap_or(true) {
            // If the content is inserted without using a widget, attributes will never be consumed
            return Ok(code);
        }
    }

    // Compile the introduced new namespaces of the given element.
    //
    // Add the found new attributes into the `attrs` dictionary like
    // the static attributes.
    if !el_nsmap.is_empty() {
        for (ns_prefix, ns_definition) in namespace_difference(&el_nsmap, &compile_context.nsmap) {
            let key = match ns_prefix {
                None => "xmlns".to_string(),
                Some(ns_prefix) => format!("xmlns:{ns_prefix}"),
            };
            code.push(indent_code(
                &format!(
                    "attrs[{}] = {}",
                    Value::from(key).py_repr(),
                    Value::from(ns_definition).py_repr()
                ),
                level,
            ));
        }
    }

    // self._pre_processing_att(el.attrib): mutated in place on the element.
    {
        let mut attrib = attrib_object(el);
        pre_processing_att(&mut attrib)?;
        for (name, value) in attrib {
            el.set(&name, &value.to_string());
        }
    }

    // Compile the static attributes of the given element.
    //
    // Etree will also remove the ns prefixes indirection in the
    // attributes. As we only have the namespace definition, we'll use
    // an nsmap where the keys are the definitions and the values the
    // prefixes in order to get back the right prefix and restore it.
    if el.attrib().iter().any(|(key, _)| !key.starts_with("t-")) {
        let nsprefixmap =
            inverted_namespaces(compile_context.nsmap.iter().chain(el_nsmap.iter()).cloned());
        for (key, value) in el.attrib() {
            if !key.starts_with("t-") {
                el.remove_attribute(&key);
                let mut name = key.clone();
                let (namespace, local) = split_clark_name(&key);
                if let Some(namespace) = namespace {
                    let prefix =
                        nsprefixmap.get(&namespace).and_then(Value::as_str).unwrap_or_default();
                    name = format!("{prefix}:{local}");
                }
                code.push(indent_code(
                    &format!(
                        "attrs[{}] = {}",
                        Value::from(name).py_repr(),
                        Value::from(value).py_repr()
                    ),
                    level,
                ));
            }
        }
    }

    // Compile the dynamic attributes of the given element. All
    // attributes will be add to the ``attrs`` dictionary in the
    // compiled function.
    for (key, value) in el.attrib() {
        let value = value.to_string();
        if let Some(name) = key.strip_prefix("t-attf-") {
            el.remove_attribute(&key);
            code.push(indent_code(
                &format!(
                    "attrs[{}] = {}",
                    Value::from(name).py_repr(),
                    compile_format(&value, compile_context)?
                ),
                level,
            ));
        } else if let Some(name) = key.strip_prefix("t-att-") {
            el.remove_attribute(&key);
            code.push(indent_code(
                &format!(
                    "attrs[{}] = {}",
                    Value::from(name).py_repr(),
                    compile_expr(&Value::from(value), compile_context, false)?
                ),
                level,
            ));
        } else if key == "t-att" {
            el.remove_attribute(&key);
            code.push(indent_code(
                &format!(
                    "
                    atts_value = {}
                    if isinstance(atts_value, dict):
                        attrs.update(atts_value)
                    elif isinstance(atts_value, (list, tuple)) and not isinstance(atts_value[0], (list, tuple)):
                        attrs.update([atts_value])
                    elif isinstance(atts_value, (list, tuple)):
                        attrs.update(dict(atts_value))
                    ",
                    compile_expr(&Value::from(value), compile_context, false)?
                ),
                level,
            ));
        }
    }

    if !code.is_empty() {
        code.insert(0, indent_code("attrs = {}", level));
        compile_context.qweb_attrs_created = true;
    }

    Ok(code)
}

/// `_compile_directive_tag_open(self, el, compile_context, level)`: compile
/// the opening tag with attributes of the given element into a list of python
/// code line.
///
/// The compiled function will fill the ``attrs`` dictionary. Then the
/// ``attrs`` dictionary will be output and reset the value of ``attrs``.
///
/// The static attributes (not prefixed by ``t-``) are add to the ``attrs``
/// dictionary in first.
///
/// The dynamic attributes values will be add after. The dynamic attributes
/// has different origins.
///
/// - value from key equal to ``t-att``: python dictionary expression;
/// - value from keys that start with ``t-att-``: python expression;
/// - value from keys that start with ``t-attf-``: format string expression.
pub fn compile_directive_tag_open<'d>(
    _recs: &Records,
    el: &XmlNode<'d>,
    compile_context: &mut CompileContext,
    level: usize,
) -> OdooResult<Vec<String>> {
    let el_tag = match el.get("t-tag-open") {
        Some(value) => value.to_string(),
        None => return Ok(Vec::new()),
    };
    el.remove_attribute("t-tag-open");
    if el_tag.is_empty() {
        return Ok(Vec::new());
    }

    // open the open tag
    append_text(&format!("<{el_tag}"), compile_context)?;

    // Generates the part of the code that prost process and output the
    // attributes from ``attrs`` dictionary. Consumes `attrs` dictionary
    // and reset it.
    let code = if compile_context.qweb_attrs_created {
        let mut code = flush_text(compile_context, level, false)?;
        code.push(indent_code(
            &format!(
                "
                if attrs:
                    yield from self._render_attributes({}, attrs)
                    attrs = None
            ",
                Value::from(el.tag().unwrap_or_default()).py_repr()
            ),
            level,
        ));
        code
    } else {
        Vec::new()
    };

    // close the open tag
    if el.get("t-tag-close").is_some() {
        append_text(">", compile_context)?;
    } else {
        append_text("/>", compile_context)?;
    }

    Ok(code)
}

/// `_compile_directive_tag_close(self, el, compile_context, level)`: compile
/// the closing tag of the given element into string. Returns an empty list
/// because it's use only `_append_text`.
pub fn compile_directive_tag_close<'d>(
    _recs: &Records,
    el: &XmlNode<'d>,
    compile_context: &mut CompileContext,
    _level: usize,
) -> OdooResult<Vec<String>> {
    let el_tag = el.get("t-tag-close").map(|v| v.to_string());
    el.remove_attribute("t-tag-close");
    if let Some(el_tag) = el_tag {
        if !el_tag.is_empty() {
            append_text(&format!("</{el_tag}>"), compile_context)?;
        }
    }
    Ok(Vec::new())
}

/// `_compile_directive_set(self, el, compile_context, level)`: compile
/// `t-set` expressions into a python code as a list of strings.
///
/// There are 3 kinds of `t-set`:
/// * `t-value` containing python code;
/// * `t-valuef` containing strings to format;
/// * `t-valuef.translate` containing translated strings to format;
/// * whose value is the content of the tag (being Markup safe).
///
/// The code will contain the assignment of the dynamically generated value.
pub fn compile_directive_set<'d>(
    recs: &Records,
    el: &XmlNode<'d>,
    compile_context: &mut CompileContext,
    level: usize,
) -> OdooResult<Vec<String>> {
    let mut code = flush_text(compile_context, level, el.tag().as_deref() == Some("t"))?;

    let varname = match el.get("t-set") {
        Some(value) => value.to_string(),
        None => return Err(OdooError::internal("'t-set'")),
    };
    el.remove_attribute("t-set");
    if varname.is_empty() {
        // Python: raise KeyError('t-set')
        return Err(OdooError::internal("'t-set'"));
    }
    if varname != T_CALL_SLOT && !varname.starts_with('{') && !VARNAME_REGEXP.is_match(&varname) {
        return Err(OdooError::internal(
            "The varname can only contain alphanumeric characters and underscores.",
        ));
    }
    if varname.contains("__") {
        return Err(OdooError::internal(format!(
            "Using variable names with '__' is not allowed: {}",
            Value::from(varname.clone()).py_repr()
        )));
    }

    let has_value = el.get("t-value").is_some();
    let has_valuef = el.get("t-valuef").is_some();
    let has_valuef_translate = el.get("t-valuef.translate").is_some();
    if has_value || has_valuef || has_valuef_translate || varname.starts_with('{') {
        // The content is considered empty. (Python: el.attrib.pop('t-inner-content')
        // raises a KeyError when the technical directive is absent.)
        if el.get("t-inner-content").is_none() {
            return Err(OdooError::internal("'t-inner-content'"));
        }
        el.remove_attribute("t-inner-content");
        if varname == T_CALL_SLOT {
            return Err(OdooError::internal(
                "t-set=\"0\" should not be set from t-value or t-valuef",
            ));
        }
    }

    if has_value {
        let expr = el.get("t-value").map(|v| v.to_string());
        el.remove_attribute("t-value");
        // el.attrib.pop('t-value') or 'None'
        let expr = match expr {
            Some(expr) if !expr.is_empty() => expr,
            _ => "None".to_string(),
        };
        code.push(indent_code(
            &format!(
                "values[{}] = {}",
                Value::from(varname).py_repr(),
                compile_expr(&Value::from(expr), compile_context, false)?
            ),
            level,
        ));
    } else if has_valuef {
        let exprf = el.get("t-valuef").unwrap_or_default().to_string();
        el.remove_attribute("t-valuef");
        code.push(indent_code(
            &format!(
                "values[{}] = {}",
                Value::from(varname).py_repr(),
                compile_format(&exprf, compile_context)?
            ),
            level,
        ));
    } else if has_valuef_translate {
        let exprf = el.get("t-valuef.translate").unwrap_or_default().to_string();
        el.remove_attribute("t-valuef.translate");
        let compiled = compile_format(&exprf, compile_context)?;
        if recs.env().context().get("edit_translations").map(Value::is_truthy).unwrap_or(false) {
            code.push(indent_code(
                &format!("values[{}] = Markup({})", Value::from(varname).py_repr(), compiled),
                level,
            ));
        } else {
            code.push(indent_code(
                &format!("values[{}] = {}", Value::from(varname).py_repr(), compiled),
                level,
            ));
        }
    } else if varname.starts_with('{') {
        code.push(indent_code(
            &format!(
                "values.update({})",
                compile_expr(&Value::from(varname.clone()), compile_context, false)?
            ),
            level,
        ));
    } else {
        // set the content as value
        let (_ref_value, path, xml) = error_path_xml(compile_context);
        // dict(compile_context, qweb_attrs_created=False): the copy shares the
        // `_text_concat` list and the other entries, so saving and restoring
        // the flag around the call is equivalent.
        let saved = compile_context.qweb_attrs_created;
        compile_context.qweb_attrs_created = false;
        let mut content = compile_directive(recs, el, compile_context, "inner-content", 1)?;
        content.extend(flush_text(compile_context, 1, false)?);
        compile_context.qweb_attrs_created = saved;
        if !content.is_empty() {
            let def_name = compile_context.make_name.make_name("t_set");
            let mut def_code = vec![format!("def {def_name}(self, values, root_values, process):")];
            def_code.push(indent_code("attrs = None", 1));
            def_code.push(indent_code("if False: yield \"\"", 1));
            def_code.push(indent_code(
                &format!(
                    "# element: {}, {}",
                    Value::from(path.clone()).py_repr(),
                    Value::from(xml.clone()).py_repr()
                ),
                1,
            ));
            def_code.extend(content);
            compile_context.template_functions.insert(def_name.clone(), def_code);

            code.push(indent_code(
                &format!(
                    "
                        values[{}] = QwebContent(self, QwebCallParameters(self.env.context, {}, {}, values.copy(), root_values, 'root', 't-set', (template_options['ref'], {}, {})), process)
                    ",
                    Value::from(varname).py_repr(),
                    compile_context.ref_.py_repr(),
                    Value::from(def_name).py_repr(),
                    Value::from(path).py_repr(),
                    Value::from(xml).py_repr()
                ),
                level,
            ));
        } else {
            code.push(indent_code(
                &format!("values[{}] = ''", Value::from(varname).py_repr()),
                level,
            ));
        }
    }

    Ok(code)
}

/// `_compile_directive_value(self, el, compile_context, level)`: compile
/// `t-value` expressions into a python code as a list of strings.
///
/// This method only check if this attributes is on the same node of a
/// `t-set` attribute.
#[allow(unused_variables)]
pub fn compile_directive_value<'d>(
    recs: &Records,
    el: &XmlNode<'d>,
    compile_context: &mut CompileContext,
    level: usize,
) -> OdooResult<Vec<String>> {
    Err(OdooError::internal("t-value must be on the same node of t-set"))
}

/// `_compile_directive_valuef(self, el, compile_context, level)`: compile
/// `t-valuef` expressions into a python code as a list of strings.
///
/// This method only check if this attributes is on the same node of a
/// `t-set` attribute.
#[allow(unused_variables)]
pub fn compile_directive_valuef<'d>(
    recs: &Records,
    el: &XmlNode<'d>,
    compile_context: &mut CompileContext,
    level: usize,
) -> OdooResult<Vec<String>> {
    Err(OdooError::internal("t-valuef must be on the same node of t-set"))
}

/// `_compile_directive_inner_content(self, el, compile_context, level)`:
/// compiles the content of the element (is the technical `t-inner-content`
/// directive created by QWeb) into a python code as a list of strings.
///
/// The code will contains the text content of the node or the compliled code
/// from the recursive call of `compile_node`.
pub fn compile_directive_inner_content<'d>(
    recs: &Records,
    el: &XmlNode<'d>,
    compile_context: &mut CompileContext,
    level: usize,
) -> OdooResult<Vec<String>> {
    el.remove_attribute("t-inner-content");

    // dict(compile_context, nsmap=el.nsmap): the copy shares the other
    // entries, so replacing `nsmap` and restoring it afterwards is equivalent.
    let el_nsmap = element_nsmap(el)?;
    let saved_nsmap = if el_nsmap.is_empty() {
        None
    } else {
        Some(std::mem::replace(&mut compile_context.nsmap, el_nsmap))
    };

    if let Some(text) = el.text() {
        append_text(&text, compile_context)?;
    }
    let mut body = Vec::new();
    // `for item in list(el)`: the element children plus the comments and
    // processing instructions (not the text nodes).
    for item in el
        .raw_children()
        .into_iter()
        .filter(|child| child.as_text().is_none())
    {
        if let Some(comment) = item.as_comment() {
            if compile_context.flag("preserve_comments") {
                append_text(&format!("<!--{}-->", comment.text()), compile_context)?;
            }
        } else if item.is_processing_instruction() {
            if compile_context.flag("preserve_comments") {
                let pi = item.as_processing_instruction().expect("a processing instruction");
                append_text(
                    &format!("<?{} {}?>", pi.target(), pi.value().unwrap_or("")),
                    compile_context,
                )?;
            }
        } else {
            body.extend(compile_node(recs, &item, compile_context, level)?);
        }
        // comments can also contains tail text
        if let Some(tail) = item.tail() {
            append_text(&tail, compile_context)?;
        }
    }
    if let Some(nsmap) = saved_nsmap {
        compile_context.nsmap = nsmap;
    }
    Ok(body)
}

/// `_compile_directive_if(self, el, compile_context, level)`: compile `t-if`
/// expressions into a python code as a list of strings.
///
/// The code will contain the condition `if`, `else` and `elif` part that wrap
/// the rest of the compiled code of this element.
pub fn compile_directive_if<'d>(
    recs: &Records,
    el: &XmlNode<'d>,
    compile_context: &mut CompileContext,
    level: usize,
) -> OdooResult<Vec<String>> {
    // el.attrib.pop('t-if', el.attrib.pop('t-elif', None)): the inner pop runs
    // first — t-elif is always removed, even when t-if is present.
    let elif_expr = el.get("t-elif").map(|v| v.to_string());
    el.remove_attribute("t-elif");
    let expr = match el.get("t-if") {
        Some(value) => {
            el.remove_attribute("t-if");
            Value::from(value)
        }
        None => elif_expr.map(Value::from).unwrap_or(null),
    };

    // assert not expr.isspace(): a non-str expression has no isspace (the
    // Python raises an AttributeError there); an empty string passes the
    // assertion (its isspace() is False).
    let empty_or_whitespace = match expr.as_str() {
        Some(text) => !text.is_empty() && text.chars().all(char::is_whitespace),
        None => true,
    };
    if empty_or_whitespace {
        return Err(OdooError::internal("t-if or t-elif expression should not be empty."));
    }

    let mut strip = rstrip_text(compile_context)?; // the withspaces is visible only when display a content
    if el.tag().as_deref() == Some("t")
        && el.text().is_some_and(|text| LSTRIP_REGEXP.is_match(&text))
    {
        strip = String::new(); // remove technical spaces
    }
    let mut code = flush_text(compile_context, level, false)?;

    let (_ref_value, path, xml) = error_path_xml(compile_context);
    code.push(indent_code(
        &format!("if {}:", compile_expr(&expr, compile_context, false)?),
        level,
    ));
    code.push(indent_code(
        &format!(
            "# element: {}, {}",
            Value::from(path).py_repr(),
            Value::from(xml).py_repr()
        ),
        level + 1,
    ));
    let mut body = Vec::new();
    if !strip.is_empty() {
        append_text(&strip, compile_context)?;
    }
    body.extend(compile_directives(recs, el, compile_context, level + 1)?);
    body.extend(flush_text(compile_context, level + 1, true)?);
    if body.is_empty() {
        code.push(indent_code("pass", level + 1));
    } else {
        code.extend(body);
    }

    // Look for the else or elif conditions
    let mut comments_to_remove = Vec::new();
    let mut next_el = el.getnext();
    while next_el.is_some_and(|node| node.is_comment()) {
        let node = next_el.expect("a comment node");
        comments_to_remove.push(node);
        next_el = node.getnext();
    }

    // If there is a t-else directive, the comment nodes are deleted
    // and the t-else or t-elif is validated.
    if let Some(next_el) = next_el {
        if next_el.get("t-else").is_some() || next_el.get("t-elif").is_some() {
            // Insert a flag to allow t-else or t-elif rendering.
            next_el.set("t-else-valid", "True");

            // remove comment node
            if let Some(parent) = el.getparent() {
                for comment in &comments_to_remove {
                    parent.remove(comment);
                }
            }
            if el.tail().is_some_and(|tail| !tail.chars().all(char::is_whitespace)) {
                return Err(OdooError::internal(
                    "Unexpected non-whitespace characters between t-if and t-else directives",
                ));
            }
            el.set_tail(None);

            // You have to render the `t-else` and `t-elif` here in order
            // to be able to put the log. Otherwise, the parent's
            // `t-inner-content`` directive will render the different
            // nodes without taking indentation into account such as:
            //    if (if_expression):
            //         content_if
            //    log ['last_path_node'] = path
            //    else:
            //       content_else

            code.push(indent_code("else:", level));
            let mut body = Vec::new();
            if !strip.is_empty() {
                append_text(&strip, compile_context)?;
            }
            body.extend(compile_node(recs, &next_el, compile_context, level + 1)?);
            body.extend(flush_text(compile_context, level + 1, true)?);
            if body.is_empty() {
                code.push(indent_code("pass", level + 1));
            } else {
                code.extend(body);
            }

            // Insert a flag to avoid the t-else or t-elif rendering when
            // the parent t-inner-content dirrective compile his
            // children.
            next_el.set("t-qweb-skip", "True");
        }
    }

    Ok(code)
}

/// `_compile_directive_elif(self, el, compile_context, level)`: compile
/// `t-elif` expressions into a python code as a list of strings. This method
/// is linked with the `t-if` directive.
///
/// Check if this directive is valide, the t-qweb-skip flag and call `t-if`
/// directive
pub fn compile_directive_elif<'d>(
    recs: &Records,
    el: &XmlNode<'d>,
    compile_context: &mut CompileContext,
    level: usize,
) -> OdooResult<Vec<String>> {
    let valid = el
        .get("t-else-valid")
        .map(|v| Value::from(v).is_truthy())
        .unwrap_or(false);
    el.remove_attribute("t-else-valid");
    if !valid {
        return Err(OdooError::internal(
            "t-elif directive must be preceded by t-if or t-elif directive",
        ));
    }

    compile_directive_if(recs, el, compile_context, level)
}

/// `_compile_directive_else(self, el, compile_context, level)`: compile
/// `t-else` expressions into a python code as a list of strings. This method
/// is linked with the `t-if` directive.
///
/// Check if this directive is valide and add the t-qweb-skip flag.
pub fn compile_directive_else<'d>(
    _recs: &Records,
    el: &XmlNode<'d>,
    _compile_context: &mut CompileContext,
    _level: usize,
) -> OdooResult<Vec<String>> {
    let valid = el
        .get("t-else-valid")
        .map(|v| Value::from(v).is_truthy())
        .unwrap_or(false);
    el.remove_attribute("t-else-valid");
    if !valid {
        return Err(OdooError::internal(
            "t-elif directive must be preceded by t-if or t-elif directive",
        ));
    }
    // Python: el.attrib.pop('t-else') — a KeyError when the attribute is
    // absent.
    if el.get("t-else").is_none() {
        return Err(OdooError::internal("'t-else'"));
    }
    el.remove_attribute("t-else");
    Ok(Vec::new())
}

/// `_compile_directive_groups(self, el, compile_context, level)`: compile
/// `t-groups` expressions into a python code as a list of strings.
///
/// The code will contain the condition `if self.env.user.has_groups(groups)`
/// part that wrap the rest of the compiled code of this element.
pub fn compile_directive_groups<'d>(
    recs: &Records,
    el: &XmlNode<'d>,
    compile_context: &mut CompileContext,
    level: usize,
) -> OdooResult<Vec<String>> {
    let groups = match el.get("t-groups") {
        Some(value) => {
            el.remove_attribute("t-groups");
            Value::from(value)
        }
        None => match el.get("groups") {
            Some(value) => {
                el.remove_attribute("groups");
                Value::from(value)
            }
            None => null,
        },
    };

    let strip = rstrip_text(compile_context)?;
    let mut code = flush_text(compile_context, level, false)?;
    code.push(indent_code(
        &format!("if self.env.user.has_groups({}):", groups.py_repr()),
        level,
    ));
    if !strip.is_empty() && el.tag().as_deref() != Some("t") {
        append_text(&strip, compile_context)?;
    }
    let mut body = compile_directives(recs, el, compile_context, level + 1)?;
    body.extend(flush_text(compile_context, level + 1, true)?);
    if body.is_empty() {
        code.push(indent_code("pass", level + 1));
    } else {
        code.extend(body);
    }
    Ok(code)
}

/// `_compile_directive_foreach(self, el, compile_context, level)`: compile
/// ``t-foreach`` expressions into a python code as a list of strings.
///
/// * ``t-as`` is used to define the key name.
/// * ``t-foreach`` compiled value can be an iterable, an dictionary or a
///   number.
///
/// The code will contain loop ``for`` that wrap the rest of the compiled code
/// of this element.
///
/// Some key into values dictionary are create automatically:
/// ``*_size``, ``*_index``, ``*_value``, ``*_first``, ``*_last``, ``*_odd``,
/// ``*_even``, ``*_parity``.
pub fn compile_directive_foreach<'d>(
    recs: &Records,
    el: &XmlNode<'d>,
    compile_context: &mut CompileContext,
    level: usize,
) -> OdooResult<Vec<String>> {
    let expr_foreach = match el.get("t-foreach") {
        Some(value) => value.to_string(),
        None => return Err(OdooError::internal("'t-foreach'")),
    };
    el.remove_attribute("t-foreach");
    let expr_as = match el.get("t-as") {
        Some(value) => value.to_string(),
        None => return Err(OdooError::internal("'t-as'")),
    };
    el.remove_attribute("t-as");

    if expr_as.is_empty() {
        // Python: raise KeyError('t-as')
        return Err(OdooError::internal("'t-as'"));
    }

    if !VARNAME_REGEXP.is_match(&expr_as) {
        return Err(OdooError::internal(format!(
            "The varname {} can only contain alphanumeric characters and underscores.",
            Value::from(expr_as).py_repr()
        )));
    }

    if el.tag().as_deref() == Some("t") {
        rstrip_text(compile_context)?;
    }

    let mut code = flush_text(compile_context, level, false)?;

    let content_foreach = {
        let mut content = compile_directives(recs, el, compile_context, level + 1)?;
        content.extend(flush_text(compile_context, level + 1, true)?);
        content
    };

    let t_foreach = compile_context.make_name.make_name("t_foreach");
    let size = compile_context.make_name.make_name("size");
    let has_value = compile_context.make_name.make_name("has_value");

    let size_key = Value::from(format!("{expr_as}_size")).py_repr();
    let as_key = Value::from(expr_as.clone()).py_repr();
    let index_key = Value::from(format!("{expr_as}_index")).py_repr();
    let value_key = Value::from(format!("{expr_as}_value")).py_repr();
    let first_key = Value::from(format!("{expr_as}_first")).py_repr();
    let last_key = Value::from(format!("{expr_as}_last")).py_repr();
    let odd_key = Value::from(format!("{expr_as}_odd")).py_repr();
    let even_key = Value::from(format!("{expr_as}_even")).py_repr();
    let parity_key = Value::from(format!("{expr_as}_parity")).py_repr();

    // Python str.isdigit()
    if !expr_foreach.is_empty() && expr_foreach.chars().all(char::is_numeric) {
        // int(expr_foreach) — the Python int() also accepts non-ASCII digits
        let count: i64 = expr_foreach.parse().unwrap_or(0);
        code.push(indent_code(
            &format!(
                "
                values[{size_key}] = {size} = {count}
                {t_foreach} = range({size})
                {has_value} = False
            "
            ),
            level,
        ));
    } else {
        code.push(indent_code(
            &format!(
                "
                {t_foreach} = {} or []
                if isinstance({t_foreach}, Sized):
                    values[{size_key}] = {size} = len({t_foreach})
                elif ({t_foreach}).__class__ == int:
                    values[{size_key}] = {size} = {t_foreach}
                    {t_foreach} = range({size})
                else:
                    {size} = None
                {has_value} = False
                if isinstance({t_foreach}, Mapping):
                    {t_foreach} = {t_foreach}.items()
                    {has_value} = True
            ",
                compile_expr(&Value::from(expr_foreach), compile_context, false)?
            ),
            level,
        ));
    }

    code.push(indent_code(
        &format!(
            "
                foreach_attrs = attrs
                for index, item in enumerate({t_foreach}):
                    attrs = foreach_attrs
                    values[{index_key}] = index
                    if {has_value}:
                        values[{as_key}], values[{value_key}] = item
                    else:
                        values[{as_key}] = values[{value_key}] = item
                    values[{first_key}] = values[{index_key}] == 0
                    if {size} is not None:
                        values[{last_key}] = index + 1 == {size}
                    values[{odd_key}] = index % 2
                    values[{even_key}] = not values[{odd_key}]
                    values[{parity_key}] = 'odd' if values[{odd_key}] else 'even'
            "
        ),
        level,
    ));

    if content_foreach.is_empty() {
        code.push(indent_code("continue", level + 1));
    } else {
        code.extend(content_foreach);
    }
    code.push(indent_code("attrs = None", level + 1));

    Ok(code)
}

/// `_compile_directive_as(self, el, compile_context, level)`: compile `t-as`
/// expressions into a python code as a list of strings.
///
/// This method only check if this attributes is on the same node of a
/// `t-foreach` attribute.
#[allow(unused_variables)]
pub fn compile_directive_as<'d>(
    recs: &Records,
    el: &XmlNode<'d>,
    compile_context: &mut CompileContext,
    level: usize,
) -> OdooResult<Vec<String>> {
    if el.get("t-foreach").is_none() {
        return Err(OdooError::internal("t-as must be on the same node of t-foreach"));
    }
    Ok(Vec::new())
}

/// `_compile_directive_out(self, el, compile_context, level)`: compile `t-out`
/// expressions into a python code as a list of strings.
///
/// The code will contain evalution and rendering of the compiled value. If
/// the compiled value is None or False, the tag is not added to the render
/// (Except if the widget forces rendering or there is default content).
/// (eg: `<t t-out="my_value">Default content if falsy</t>`)
///
/// The output can have some rendering option with `t-options-widget` or
/// `t-options={'widget': ...}. At rendering time, The compiled code will call
/// ``_get_widget`` method or ``_get_field`` method for `t-field`.
///
/// A `t-field` will necessarily be linked to the value of a record field
/// (eg: `<span t-field="record.field_name"/>`), a t-out` can be applied to any
/// value (eg: `<span t-out="10" t-options-widget="'float'"/>`).
pub fn compile_directive_out<'d>(
    recs: &Records,
    el: &XmlNode<'d>,
    compile_context: &mut CompileContext,
    level: usize,
) -> OdooResult<Vec<String>> {
    let mut ttype = "t-out";
    let mut expr = el.get("t-out").map(|v| v.to_string());
    el.remove_attribute("t-out");
    if expr.is_none() {
        ttype = "t-field";
        expr = el.get("t-field").map(|v| v.to_string());
        el.remove_attribute("t-field");
    }

    let flush = flush_text(compile_context, level, false)?;

    let (_ref_value, path, xml) = error_path_xml(compile_context);
    let path_repr = Value::from(path.clone()).py_repr();
    let xml_repr = Value::from(xml.clone()).py_repr();

    // el.attrib.pop('t-consumed-options', 'None'): the default is the STRING
    // "None", not the None value.
    let code_options = match el.get("t-consumed-options") {
        Some(value) => value.to_string(),
        None => "None".to_string(),
    };
    el.remove_attribute("t-consumed-options");

    // The generated code will set the values of the content, attrs (used to
    // output attributes) and the force_display (if the widget or field
    // mark force_display as True, the tag will be inserted in the output
    // even the value of content is None and without default value)

    let is_slot = expr.as_deref() == Some(T_CALL_SLOT) && code_options != "True";

    let mut code: Vec<String>;
    let force_display_dependent;
    if is_slot {
        code = vec![indent_code(
            &format!(
                "
                self.env.context['_qweb_error_path_xml'][0] = template_options['ref']
                self.env.context['_qweb_error_path_xml'][1] = {path_repr}
                self.env.context['_qweb_error_path_xml'][2] = {xml_repr}
                yield values.get('{T_CALL_SLOT}', '')
            "
            ),
            level,
        )];
        force_display_dependent = false;
    } else if ttype == "t-field" {
        code = Vec::new();
        let expr_str = expr.clone().unwrap_or_default();
        // record, field_name = expr.rsplit('.', 1)
        let (record, field_name) = match expr_str.rsplit_once('.') {
            Some(parts) => parts,
            None => {
                return Err(OdooError::internal(
                    "not enough values to unpack (expected 2, got 1)",
                ));
            }
        };
        let attr_name = if compile_context.qweb_attrs_created { "field_attrs" } else { "attrs" };
        code.push(indent_code(
            &format!(
                "{attr_name}, content, force_display = self._get_field({}, {}, {}, {}, values.pop('__qweb_options__', {{}}), values)",
                compile_expr(&Value::from(record), compile_context, true)?,
                Value::from(field_name).py_repr(),
                Value::from(expr.clone()).py_repr(),
                Value::from(el.tag().unwrap_or_default()).py_repr(),
            ),
            level,
        ));
        if compile_context.qweb_attrs_created {
            code.push(indent_code(
                "
                    if attrs is None:
                        attrs = field_attrs
                    else:
                        attrs.update(field_attrs)
                    ",
                level,
            ));
        } else {
            compile_context.qweb_attrs_created = true;
        }
        code.push(indent_code(
            "
                if content is not None and content is not False:
                    content = self._compile_to_str(content)
                ",
            level,
        ));
        force_display_dependent = true;
    } else {
        code = Vec::new();
        if expr.as_deref() == Some(T_CALL_SLOT) {
            code.push(indent_code(
                &format!("content = values.get('{T_CALL_SLOT}', '')"),
                level,
            ));
        } else {
            code.push(indent_code(
                &format!(
                    "content = {}",
                    compile_expr(&Value::from(expr.clone()), compile_context, false)?
                ),
                level,
            ));
        }

        if code_options == "True" {
            let attr_name =
                if compile_context.qweb_attrs_created { "widget_attrs" } else { "attrs" };
            code.push(indent_code(
                &format!(
                    "{attr_name}, content, force_display = self._get_widget(content, {}, {}, values.pop('__qweb_options__', {{}}), values)",
                    Value::from(expr.clone()).py_repr(),
                    Value::from(el.tag().unwrap_or_default()).py_repr(),
                ),
                level,
            ));
            if compile_context.qweb_attrs_created {
                code.push(indent_code(
                    "
                        if attrs is None:
                            attrs = widget_attrs
                        else:
                            attrs.update(widget_attrs)
                        ",
                    level,
                ));
            } else {
                compile_context.qweb_attrs_created = true;
            }
            code.push(indent_code("content = self._compile_to_str(content)", level));
            force_display_dependent = true;
        } else {
            force_display_dependent = false;
        }
    }

    let level_tag = level + if is_slot { 0 } else { 1 };
    let mut tag_open = compile_directive(recs, el, compile_context, "tag-open", level_tag)?;
    tag_open.extend(flush_text(compile_context, level_tag, false)?);
    let mut tag_close = compile_directive(recs, el, compile_context, "tag-close", level_tag)?;
    tag_close.extend(flush_text(compile_context, level_tag, false)?);
    let mut default_body =
        compile_directive(recs, el, compile_context, "inner-content", level_tag)?;
    default_body.extend(flush_text(compile_context, level_tag, false)?);

    if is_slot {
        let mut out = flush;
        out.extend(tag_open);
        out.extend(code);
        out.extend(tag_close);
        return Ok(out);
    }

    let mut code = {
        let mut merged = flush;
        merged.extend(code);
        merged
    };

    // The generated code will create the output tag with all attribute.
    // If the value is not falsy or if there is default content or if it's
    // in force_display mode, the tag is add into the output.

    el.remove_attribute("t-tag"); // code generating the output is done here

    // generate code to display the tag if the value is not Falsy

    code.push(indent_code("if content is not None and content is not False:", level));
    code.extend(tag_open.iter().cloned());
    // Use str to avoid the escaping of the other html content because the
    // yield generator MarkupSafe values will be join into an string in
    // `_render`.
    code.push(indent_code(
        &format!(
            "
            if isinstance(content, QwebContent):
                self.env.context['_qweb_error_path_xml'][0] = template_options['ref']
                self.env.context['_qweb_error_path_xml'][1] = {path_repr}
                self.env.context['_qweb_error_path_xml'][2] = {xml_repr}
                yield content
            else:
                yield str(escape(content))
        "
        ),
        level + 1,
    ));
    code.extend(tag_close.iter().cloned());

    // generate code to display the tag with default content if the value is
    // Falsy

    if !default_body.is_empty() || !compile_context.text_concat.is_empty() {
        let text_concat = compile_context.text_concat.clone();
        compile_context.text_concat.clear();
        code.push(indent_code("else:", level));
        code.extend(tag_open.iter().cloned());
        code.extend(default_body);
        compile_context.text_concat.extend(text_concat);
        code.extend(tag_close.iter().cloned());
    } else if force_display_dependent {
        // generate code to display the tag if it's the force_diplay mode.

        if !tag_open.is_empty() || !tag_close.is_empty() {
            code.push(indent_code("elif force_display:", level));
            code.extend(tag_open.iter().cloned());
            code.extend(tag_close.iter().cloned());
        }

        code.push(indent_code("else: attrs = None", level));
    }

    Ok(code)
}

/// `_compile_directive_field(self, el, compile_context, level)`: compile
/// ``t-field`` expressions into a python code as a list of strings.
///
/// The compiled code will call ``_get_field`` method at rendering time using
/// the type of value supplied by the field. This behavior can be changed with
/// ``t-options-widget`` or ``t-options={'widget': ...}``.
///
/// The code will contain evalution and rendering of the compiled value value
/// from the record field. If the compiled value is None or False, the tag is
/// not added to the render
/// (Except if the widget forces rendering or there is default content.).
pub fn compile_directive_field<'d>(
    recs: &Records,
    el: &XmlNode<'d>,
    compile_context: &mut CompileContext,
    level: usize,
) -> OdooResult<Vec<String>> {
    let tag_name = el.tag().unwrap_or_default();
    if matches!(
        tag_name.as_str(),
        "table" | "tbody" | "thead" | "tfoot" | "tr" | "td" | "li" | "ul" | "ol" | "dl" | "dt" | "dd"
    ) {
        return Err(OdooError::internal(format!(
            "QWeb widgets do not work correctly on {} elements",
            Value::from(tag_name).py_repr()
        )));
    }
    if tag_name == "t" {
        return Err(OdooError::internal(
            "t-field can not be used on a t element, provide an actual HTML node",
        ));
    }
    let has_dot = el.get("t-field").map(|v| v.contains('.')).unwrap_or(false);
    if !has_dot {
        return Err(OdooError::internal(
            "t-field must have at least a dot like 'record.field_name'",
        ));
    }

    compile_directive_out(recs, el, compile_context, level)
}

/// `_compile_directive_call(self, el, compile_context, level)`: compile
/// `t-call` expressions into a python code as a list of strings.
///
/// `t-call` allow formating string dynamic at rendering time. Can use
/// `t-options` used to call and render the sub-template at rendering time.
/// The sub-template is called with a copy of the rendering values dictionary.
/// The dictionary contains the key 0 coming from the compilation of the
/// contents of this element
///
/// The code will contain the call of the template and a function from the
/// compilation of the content of this element.
pub fn compile_directive_call<'d>(
    recs: &Records,
    el: &XmlNode<'d>,
    compile_context: &mut CompileContext,
    level: usize,
) -> OdooResult<Vec<String>> {
    let expr = match el.get("t-call") {
        Some(value) => value.to_string(),
        None => return Err(OdooError::internal("'t-call'")),
    };
    el.remove_attribute("t-call");

    let el_nsmap = element_nsmap(el)?;
    let el_tag = if el_nsmap.is_empty() {
        el.tag().unwrap_or_default()
    } else {
        el.local_name().to_string()
    };
    if el_tag != "t" {
        return Err(OdooError::internal(format!(
            "t-call must be on a <t> element (actually on <{el_tag}>)."
        )));
    }

    let mut code = flush_text(compile_context, level, el.tag().as_deref() == Some("t"))?;
    let (_ref_value, path, xml) = error_path_xml(compile_context);
    let path_repr = Value::from(path.clone()).py_repr();
    let xml_repr = Value::from(xml.clone()).py_repr();

    // options
    el.remove_attribute("t-consumed-options");
    code.push(indent_code("t_call_options = values.pop('__qweb_options__', {})", level));
    if !compile_context.nsmap.is_empty() {
        // update this dict with the current nsmap so that the callee know
        // if he outputting the xmlns attributes is relevenat or not
        let mut nsmap = Vec::new();
        for (key, value) in &compile_context.nsmap {
            match key {
                Some(key) => nsmap.push(format!(
                    "{}:{}",
                    Value::from(key).py_repr(),
                    Value::from(value).py_repr()
                )),
                None => nsmap.push(format!("None:{}", Value::from(value).py_repr())),
            }
        }
        code.push(indent_code(
            &format!("t_call_options.update(nsmap={{{}}})", nsmap.join(", ")),
            level,
        ));
    }

    // values from content (t-out="0")
    let has_content = !el.element_children().is_empty()
        || el.text().is_some_and(|text| !text.is_empty());
    if has_content {
        let def_name = compile_context.make_name.make_name("t_call");
        let mut code_content = vec![format!("def {def_name}(self, values, root_values, process):")];
        code_content.push(indent_code("attrs = None", 1));
        code_content.push(indent_code("if False: yield \"\"", 1));
        code_content.push(indent_code(
            &format!(
                "# element: {}, {}",
                Value::from(path.clone()).py_repr(),
                Value::from(xml.clone()).py_repr()
            ),
            1,
        ));
        // dict(compile_context, qweb_attrs_created=False)
        let saved = compile_context.qweb_attrs_created;
        compile_context.qweb_attrs_created = false;
        code_content.extend(compile_directive(recs, el, compile_context, "inner-content", 1)?);
        compile_context.qweb_attrs_created = saved;
        append_text("", compile_context)?; // To ensure the template function is a generator and doesn't become a regular function
        code_content.extend(flush_text(compile_context, 1, true)?);

        compile_context.template_functions.insert(def_name.clone(), code_content);

        code.push(indent_code(
            &format!(
                "
                t_call_content_values = values.copy()
                qwebContent = QwebContent(self, QwebCallParameters(self.env.context, {}, {}, t_call_content_values, root_values, 'root', 't-call-content', (template_options['ref'], {path_repr}, {xml_repr})), process)
                t_call_values = {{ {T_CALL_SLOT}: qwebContent}}
            ",
                compile_context.ref_.py_repr(),
                Value::from(def_name).py_repr(),
            ),
            level,
        ));
    } else {
        code.push(indent_code(
            &format!("t_call_values = {{ {T_CALL_SLOT}: '' }}"),
            level,
        ));
    }

    // args to values
    for (key, value) in el.attrib() {
        let value = value.to_string();
        if let Some(name) = key.strip_suffix(".f") {
            el.remove_attribute(&key);
            code.push(indent_code(
                &format!(
                    "t_call_values[{}] = {}",
                    Value::from(name).py_repr(),
                    compile_format(&value, compile_context)?
                ),
                level,
            ));
        } else if let Some(name) = key.strip_suffix(".translate") {
            el.remove_attribute(&key);
            let compiled = compile_format(&value, compile_context)?;
            // Python: key.removesuffix(".f").removesuffix(".translate") — the
            // first removal never applies here (a `.translate` key cannot end
            // with `.f`), the name is the key without `.translate`.
            if recs.env().context().get("edit_translations").map(Value::is_truthy).unwrap_or(false) {
                code.push(indent_code(
                    &format!(
                        "t_call_values[{}] = Markup({})",
                        Value::from(name).py_repr(),
                        compiled
                    ),
                    level,
                ));
            } else {
                code.push(indent_code(
                    &format!("t_call_values[{}] = {}", Value::from(name).py_repr(), compiled),
                    level,
                ));
            }
        } else if !key.starts_with("t-") {
            el.remove_attribute(&key);
            code.push(indent_code(
                &format!(
                    "t_call_values[{}] = {}",
                    Value::from(key).py_repr(),
                    compile_expr(&Value::from(value), compile_context, false)?
                ),
                level,
            ));
        } else if key == "t-args" {
            el.remove_attribute(&key);
            code.push(indent_code(
                &format!(
                    "
                    atts_value = {}
                    if isinstance(atts_value, dict):
                        t_call_values.update(atts_value)
                    elif isinstance(atts_value, (list, tuple)) and not isinstance(atts_value[0], (list, tuple)):
                        t_call_values.update([atts_value])
                    elif isinstance(atts_value, (list, tuple)):
                        t_call_values.update(dict(atts_value))
                    ",
                    compile_expr(&Value::from(value), compile_context, false)?
                ),
                level,
            ));
        }
    }

    // template = expr if expr.isnumeric() else self._compile_format(expr, ...)
    let template = if !expr.is_empty() && expr.chars().all(char::is_numeric) {
        expr.clone()
    } else {
        compile_format(&expr, compile_context)?
    };

    // call
    code.push(indent_code(&format!("\n            template = {template}\n            "), level));
    if template.contains('%') {
        code.push(indent_code(
            "
                if template.isnumeric():
                    template = int(template)
                ",
            level,
        ));
    }

    code.push(indent_code(
        &format!(
            "yield QwebCallParameters(t_call_options, template, None, t_call_values, root_values, True, 't-call', (template_options['ref'], {path_repr}, {xml_repr}))"
        ),
        level,
    ));

    Ok(code)
}

/// `_compile_directive_lang(self, el, compile_context, level)`.
pub fn compile_directive_lang<'d>(
    recs: &Records,
    el: &XmlNode<'d>,
    compile_context: &mut CompileContext,
    level: usize,
) -> OdooResult<Vec<String>> {
    if el.get("t-call").is_none() {
        return Err(OdooError::internal(
            "t-lang is an alias of t-options-lang but only available on the same node of t-call",
        ));
    }
    let t_lang = el.get("t-lang").unwrap_or_default().to_string();
    el.remove_attribute("t-lang");
    el.set("t-options-lang", &t_lang);
    compile_node(recs, el, compile_context, level)
}

/// `_compile_directive_call_assets(self, el, compile_context, level)`: this
/// special 't-call-assets' tag can be used in order to aggregate/minify
/// javascript and css assets.
pub fn compile_directive_call_assets<'d>(
    _recs: &Records,
    el: &XmlNode<'d>,
    compile_context: &mut CompileContext,
    level: usize,
) -> OdooResult<Vec<String>> {
    if !el.element_children().is_empty() {
        return Err(OdooError::internal("t-call-assets cannot contain children nodes"));
    }

    let mut code = flush_text(compile_context, level, false)?;
    let xmlid = match el.get("t-call-assets") {
        Some(value) => value.to_string(),
        None => return Err(OdooError::internal("'t-call-assets'")),
    };
    el.remove_attribute("t-call-assets");
    let css = compile_bool(el.get("t-css"), true)?;
    el.remove_attribute("t-css");
    let js = compile_bool(el.get("t-js"), true)?;
    el.remove_attribute("t-js");
    let binary = compile_bool(el.get("t-binary"), false)?;
    el.remove_attribute("t-binary");
    // async_load support was removed
    let defer_load = compile_bool(el.get("defer_load"), false)?;
    el.remove_attribute("defer_load");
    let lazy_load = compile_bool(el.get("lazy_load"), false)?;
    el.remove_attribute("lazy_load");
    let media = el.get("media").map(|v| v.to_string());
    el.remove_attribute("media");
    let autoprefix = compile_bool(el.get("t-autoprefix"), false)?;
    el.remove_attribute("t-autoprefix");
    code.push(indent_code(
        &format!(
            "
            t_call_assets_nodes = self._get_asset_nodes(
                {},
                css={css},
                js={js},
                binary={binary},
                debug=values.get(\"debug\"),
                defer_load={defer_load},
                lazy_load={lazy_load},
                media={},
                autoprefix={autoprefix}
            )
        ",
            Value::from(xmlid).py_repr(),
            Value::from(media).py_repr(),
        ),
        level,
    ));

    code.push(indent_code(
        "
            for index, (tagName, asset_attrs) in enumerate(t_call_assets_nodes):
                if index:
                    yield '\\n        '
                yield '<'
                yield tagName

                yield from self._render_attributes(tagName, asset_attrs)

                if tagName in VOID_ELEMENTS:
                    yield '/>'
                else:
                    yield '>'
                    yield '</'
                    yield tagName
                    yield '>'
                ",
        level,
    ));

    Ok(code)
}

/// `_compile_directive_log(self, el, compile_context, level)`.
pub fn compile_directive_log<'d>(
    recs: &Records,
    el: &XmlNode<'d>,
    compile_context: &mut CompileContext,
    level: usize,
) -> OdooResult<Vec<String>> {
    if !odoo::config::config().dev_mode.iter().any(|mode| mode == "qweb") {
        return Ok(Vec::new());
    }

    if el.get("t-log").is_none() {
        return Err(OdooError::internal("'t-log'"));
    }
    el.remove_attribute("t-log");

    let mut code = flush_text(compile_context, level, el.tag().as_deref() == Some("t"))?;

    // set the content as value
    let (ref_value, path, xml) = error_path_xml(compile_context);
    let ref_repr = ref_value.py_repr();

    let def_name = compile_context.make_name.make_name("t_log");
    let mut def_code = vec![format!("def {def_name}(self, values, root_values, process):")];
    def_code.push(indent_code("attrs = None", 1));
    def_code.push(indent_code("if False: yield \"\"", 1));
    def_code.push(indent_code(
        &format!(
            "# element: {}, {}",
            Value::from(path.clone()).py_repr(),
            Value::from(xml.clone()).py_repr()
        ),
        1,
    ));
    // dict(compile_context, qweb_attrs_created=False)
    let saved = compile_context.qweb_attrs_created;
    compile_context.qweb_attrs_created = false;
    def_code.extend(compile_directives(recs, el, compile_context, 1)?);
    compile_context.qweb_attrs_created = saved;
    let mut flushed = flush_text(compile_context, 1, false)?;
    if flushed.is_empty() {
        flushed.push(indent_code("yield \"\"", 1));
    }
    def_code.extend(flushed);
    compile_context.template_functions.insert(def_name.clone(), def_code);

    code.push(indent_code(
        &format!(
            "
            yield QwebContent(self, QwebCallParameters(self.env.context, {ref_repr}, {}, values, root_values, False, 't-log', ({ref_repr}, {}, {})), process)
        ",
            Value::from(def_name).py_repr(),
            Value::from(path).py_repr(),
            Value::from(xml).py_repr()
        ),
        level,
    ));

    Ok(code)
}

// ---------------------------------------------------------------------------
// helpers of the port
// ---------------------------------------------------------------------------

/// `ref, path, xml = compile_context['_qweb_error_path_xml']`.
pub fn error_path_xml(compile_context: &CompileContext) -> (Value, String, String) {
    (
        compile_context.qweb_error_path_xml[0].clone(),
        compile_context.qweb_error_path_xml[1]
            .as_str()
            .unwrap_or_default()
            .to_string(),
        compile_context.qweb_error_path_xml[2]
            .as_str()
            .unwrap_or_default()
            .to_string(),
    )
}

/// `f"_compile_directive_{directive.replace('-', '_')}"` — whether the model
/// has the compile handler (the `getattr(..., None)` test of the Python).
/// The directive set matches `compile_directive`; addons adding directives
/// (html_editor's `placeholder`) must extend it.
pub fn has_compile_handler(handler: &str) -> bool {
    matches!(
        handler,
        "elif"
            | "else"
            | "debug"
            | "log"
            | "groups"
            | "as"
            | "foreach"
            | "if"
            | "call_assets"
            | "lang"
            | "options"
            | "call"
            | "att"
            | "field"
            | "out"
            | "tag_open"
            | "set"
            | "inner_content"
            | "tag_close"
            | "value"
            | "valuef"
            | "consumed_options"
    )
}

/// `set(el.nsmap.items()) - set(compile_context['nsmap'].items())`. The
/// Python works on sets, so the order of the result is unspecified there.
fn namespace_difference(el_nsmap: &NsMap, ctx_nsmap: &NsMap) -> NsMap {
    el_nsmap
        .iter()
        .filter(|pair| !ctx_nsmap.contains(pair))
        .cloned()
        .collect()
}

/// `{definition: prefix}` — `{v: k for k, v in items}`, later pairs winning.
fn inverted_namespaces(items: impl Iterator<Item = (Option<String>, String)>) -> Object {
    let mut map = Object::new();
    for (prefix, definition) in items {
        map.insert(definition, Value::from(prefix.unwrap_or_default()));
    }
    map
}

/// `compile_context['nsmap'].update(el.nsmap)` on the pair list.
fn upsert_namespaces(nsmap: &mut NsMap, additions: &NsMap) {
    for (prefix, definition) in additions {
        match nsmap.iter_mut().find(|(existing, _)| existing == prefix) {
            Some((_, existing_definition)) => *existing_definition = definition.clone(),
            None => nsmap.push((prefix.clone(), definition.clone())),
        }
    }
}

/// lxml's Clark notation split: `{uri}local` -> `(Some(uri), local)`.
pub fn split_clark_name(name: &str) -> (Option<String>, String) {
    if let Some(rest) = name.strip_prefix('{') {
        if let Some(end) = rest.find('}') {
            return (Some(name[1..1 + end].to_string()), rest[end + 1..].to_string());
        }
    }
    (None, name.to_string())
}

/// `el.attrib` as an `Object` copy.
fn attrib_object<'d>(el: &XmlNode<'d>) -> Object {
    let mut attrib = Object::new();
    for (name, value) in el.attrib() {
        attrib.insert(name, Value::from(value));
    }
    attrib
}

// ---------------------------------------------------------------------------
// unit-boundary seams: the ir.qweb methods defined before line 1719 of the
// Python file belong to unit base-ir-qweb. They are plain `self` calls in
// Python; the shared CompileContext representation of the two units is
// settled at integration, so each seam is a `todo!` until then (AGENTS.md
// rule 4 — see "For the integrator" in the status file).
// ---------------------------------------------------------------------------

/// `_is_static_node(el, compile_context)` (ir_qweb.py:1460).
#[allow(unused_variables)]
fn is_static_node<'d>(el: &XmlNode<'d>, compile_context: &CompileContext) -> OdooResult<bool> {
    todo!("TODO(port): ir_qweb.py:1460 uses _is_static_node (unit base-ir-qweb)")
}

/// `_pre_processing_att(attrib)` (ir_qweb.py:1475).
#[allow(unused_variables)]
fn pre_processing_att(attrib: &mut Object) -> OdooResult<()> {
    todo!("TODO(port): ir_qweb.py:1475 uses _pre_processing_att (unit base-ir-qweb)")
}

/// `_append_text(text, compile_context)` (ir_qweb.py:1419).
#[allow(unused_variables)]
fn append_text(text: &str, compile_context: &mut CompileContext) -> OdooResult<()> {
    todo!("TODO(port): ir_qweb.py:1419 uses _append_text (unit base-ir-qweb)")
}

/// `_rstrip_text(compile_context)` (ir_qweb.py:1426).
#[allow(unused_variables)]
fn rstrip_text(compile_context: &mut CompileContext) -> OdooResult<String> {
    todo!("TODO(port): ir_qweb.py:1426 uses _rstrip_text (unit base-ir-qweb)")
}

/// `_flush_text(compile_context, level, rstrip=False)` (ir_qweb.py:1440).
#[allow(unused_variables)]
fn flush_text(
    compile_context: &mut CompileContext,
    level: usize,
    rstrip: bool,
) -> OdooResult<Vec<String>> {
    todo!("TODO(port): ir_qweb.py:1440 uses _flush_text (unit base-ir-qweb)")
}

/// `_compile_expr(expr, compile_context, raise_on_missing=False)` (ir_qweb.py:1656).
#[allow(unused_variables)]
fn compile_expr(
    expr: &Value,
    compile_context: &CompileContext,
    raise_on_missing: bool,
) -> OdooResult<String> {
    todo!("TODO(port): ir_qweb.py:1656 uses _compile_expr (unit base-ir-qweb)")
}

/// `_compile_format(expr, compile_context)` (ir_qweb.py:1480).
#[allow(unused_variables)]
fn compile_format(expr: &str, compile_context: &CompileContext) -> OdooResult<String> {
    todo!("TODO(port): ir_qweb.py:1480 uses _compile_format (unit base-ir-qweb)")
}

/// `_compile_bool(attr, default=False)` (ir_qweb.py:1691).
#[allow(unused_variables)]
fn compile_bool(attr: Option<&str>, default: bool) -> OdooResult<bool> {
    todo!("TODO(port): ir_qweb.py:1691 uses _compile_bool (unit base-ir-qweb)")
}

/// `el.nsmap` — the in-scope namespace map of the element. odoo_tools's
/// `xml_utils` tree (built over sxd-document) does not expose the namespace
/// declarations, so this is a `todo!` as well; the namespace-free branches of
/// the pipeline are unaffected once the other seams are wired.
#[allow(unused_variables)]
fn element_nsmap<'d>(el: &XmlNode<'d>) -> OdooResult<NsMap> {
    todo!("TODO(port): ir_qweb.py el.nsmap — odoo_tools::xml_utils does not expose sxd namespace declarations")
}

method! {
    /// `_directives_eval_order(self)` (ir_qweb.py:1719): the supported
    /// directives in evaluation order.
    pub async fn directives_eval_order_m(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (recs, args, kwargs);
        Ok(Ret::Value(directives_eval_order().into()))
    }
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use odoo_orm::environments::Environment;
    use odoo_orm::model_class::ModelClass;
    use odoo_orm::records::Records;
    use odoo_orm::registry::Registry;
    use odoo_tools::xml_utils::XmlTree;

    use super::*;

    /// An `ir.qweb` recordset on a detached environment (no database), the
    /// fixture of the compile methods that read `self.env`.
    fn qweb_recs() -> Records {
        let mut registry = Registry::init("test_base_ir_qweb_2", Vec::new());
        if registry.get("ir.qweb").is_none() {
            registry.set_model(
                "ir.qweb",
                Arc::new(ModelClass::new("ir.qweb", ModelMeta::extending(&["ir.qweb"]))),
            );
        }
        let env = Environment::detached(Arc::new(registry));
        env.model("ir.qweb")
    }

    fn compile_context() -> CompileContext {
        CompileContext::new("template_test_0")
    }

    fn parse(text: &str) -> XmlTree {
        XmlTree::parse_str(text).expect("valid xml")
    }

    #[test]
    fn test_directives_eval_order() {
        // the evaluation order of the directives, as listed in the Python
        assert_eq!(
            directives_eval_order(),
            vec![
                "elif",
                "else",
                "debug",
                "log",
                "groups",
                "as",
                "foreach",
                "if",
                "call-assets",
                "lang",
                "options",
                "call",
                "att",
                "field",
                "out",
                "tag-open",
                "set",
                "inner-content",
                "tag-close",
            ]
        );
    }

    #[test]
    fn test_compile_directive_as_error() {
        // base/tests/test_ir_qweb.py: t-as must be on the same node of t-foreach
        let recs = qweb_recs();
        let tree = parse("<t t-as=\"item\"/>");
        let el = tree.root_element().unwrap();
        let mut ctx = compile_context();
        let err = compile_directive_as(&recs, &el, &mut ctx, 1).unwrap_err();
        assert_eq!(err.to_string(), "t-as must be on the same node of t-foreach");

        // with t-foreach the directive compiles to nothing
        let tree = parse("<t t-foreach=\"[1, 2]\" t-as=\"item\"/>");
        let el = tree.root_element().unwrap();
        let mut ctx = compile_context();
        assert_eq!(
            compile_directive_as(&recs, &el, &mut ctx, 1).unwrap(),
            Vec::<String>::new()
        );
    }

    #[test]
    fn test_compile_directive_value_errors() {
        let recs = qweb_recs();
        let tree = parse("<t t-value=\"1\"/>");
        let el = tree.root_element().unwrap();
        let mut ctx = compile_context();
        let err = compile_directive_value(&recs, &el, &mut ctx, 1).unwrap_err();
        assert_eq!(err.to_string(), "t-value must be on the same node of t-set");

        let tree = parse("<t t-valuef=\"1\"/>");
        let el = tree.root_element().unwrap();
        let mut ctx = compile_context();
        let err = compile_directive_valuef(&recs, &el, &mut ctx, 1).unwrap_err();
        assert_eq!(err.to_string(), "t-valuef must be on the same node of t-set");
    }

    #[test]
    fn test_compile_directive_consumed_options_error() {
        let recs = qweb_recs();
        let tree = parse("<t t-consumed-options=\"True\"/>");
        let el = tree.root_element().unwrap();
        let mut ctx = compile_context();
        let err = compile_directive_consumed_options(&recs, &el, &mut ctx, 1).unwrap_err();
        assert_eq!(
            err.to_string(),
            "the t-options must be on the same tag as a directive that consumes it \
             (for example: t-out, t-field, t-call)"
        );
    }

    #[test]
    fn test_compile_directive_else_validation() {
        let recs = qweb_recs();
        // without t-else-valid the directive is invalid
        let tree = parse("<t t-else=\"\"/>");
        let el = tree.root_element().unwrap();
        let mut ctx = compile_context();
        let err = compile_directive_else(&recs, &el, &mut ctx, 1).unwrap_err();
        assert_eq!(
            err.to_string(),
            "t-elif directive must be preceded by t-if or t-elif directive"
        );

        // validated by the previous t-if: the flag is popped, t-else removed
        let tree = parse("<t t-else=\"\" t-else-valid=\"True\"/>");
        let el = tree.root_element().unwrap();
        let mut ctx = compile_context();
        assert_eq!(
            compile_directive_else(&recs, &el, &mut ctx, 1).unwrap(),
            Vec::<String>::new()
        );
        assert!(el.get("t-else").is_none());
        assert!(el.get("t-else-valid").is_none());
    }

    #[test]
    fn test_compile_directive_elif_validation() {
        let recs = qweb_recs();
        let tree = parse("<t t-elif=\"a == 1\"/>");
        let el = tree.root_element().unwrap();
        let mut ctx = compile_context();
        let err = compile_directive_elif(&recs, &el, &mut ctx, 1).unwrap_err();
        assert_eq!(
            err.to_string(),
            "t-elif directive must be preceded by t-if or t-elif directive"
        );
    }

    #[test]
    fn test_compile_directive_foreach_errors() {
        // base/tests/test_ir_qweb.py::test_foreach_as_error_1: t-foreach
        // without t-as raises KeyError('t-as')
        let recs = qweb_recs();
        let tree = parse("<t t-foreach=\"[3, 2, 1]\"/>");
        let el = tree.root_element().unwrap();
        let mut ctx = compile_context();
        let err = compile_directive_foreach(&recs, &el, &mut ctx, 1).unwrap_err();
        assert_eq!(err.to_string(), "'t-as'");

        // test_foreach_as_error_3: the varname is validated
        let tree = parse("<t t-foreach=\"[3, 2, 1]\" t-as=\"b-2\"/>");
        let el = tree.root_element().unwrap();
        let mut ctx = compile_context();
        let err = compile_directive_foreach(&recs, &el, &mut ctx, 1).unwrap_err();
        assert_eq!(
            err.to_string(),
            "The varname 'b-2' can only contain alphanumeric characters and underscores."
        );
    }

    #[test]
    fn test_compile_directive_debug() {
        let recs = qweb_recs();
        let tree = parse("<t t-debug=\"pdb\"/>");
        let el = tree.root_element().unwrap();
        let mut ctx = compile_context();
        // outside of the qweb dev mode, nothing is generated (a warning is logged)
        assert_eq!(
            compile_directive_debug(&recs, &el, &mut ctx, 1).unwrap(),
            Vec::<String>::new()
        );

        // in dev mode, the debugger call is generated
        let tree = parse("<t t-debug=\"pdb\"/>");
        let el = tree.root_element().unwrap();
        let mut ctx = compile_context();
        ctx.options.insert("dev_mode".to_string(), v!(true));
        assert_eq!(
            compile_directive_debug(&recs, &el, &mut ctx, 1).unwrap(),
            vec!["    self._debug_trace('pdb', values)"]
        );
    }

    #[test]
    fn test_compile_directive_field_tag_assertions() {
        let recs = qweb_recs();
        // QWeb widgets do not work correctly on those elements
        for tag in [
            "table", "tbody", "thead", "tfoot", "tr", "td", "li", "ul", "ol", "dl", "dt", "dd",
        ] {
            let tree = parse(&format!("<{tag} t-field=\"record.name\"/>"));
            let el = tree.root_element().unwrap();
            let mut ctx = compile_context();
            let err = compile_directive_field(&recs, &el, &mut ctx, 1).unwrap_err();
            assert_eq!(
                err.to_string(),
                format!(
                    "QWeb widgets do not work correctly on {} elements",
                    Value::from(tag).py_repr()
                )
            );
        }

        // t-field can not be used on a t element
        let tree = parse("<t t-field=\"record.name\"/>");
        let el = tree.root_element().unwrap();
        let mut ctx = compile_context();
        let err = compile_directive_field(&recs, &el, &mut ctx, 1).unwrap_err();
        assert_eq!(
            err.to_string(),
            "t-field can not be used on a t element, provide an actual HTML node"
        );

        // t-field must have at least a dot
        let tree = parse("<span t-field=\"nodot\"/>");
        let el = tree.root_element().unwrap();
        let mut ctx = compile_context();
        let err = compile_directive_field(&recs, &el, &mut ctx, 1).unwrap_err();
        assert_eq!(
            err.to_string(),
            "t-field must have at least a dot like 'record.field_name'"
        );
    }

    #[test]
    fn test_compile_directive_call_requires_t_element() {
        // the tag check runs after the `el.nsmap` read (as in the Python), so
        // before the integration of the namespace helper the compilation of a
        // t-call on a non-t element stops at that seam.
        let recs = qweb_recs();
        let tree = parse("<div t-call=\"web.layout\"/>");
        let el = tree.root_element().unwrap();
        let mut ctx = compile_context();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            compile_directive_call(&recs, &el, &mut ctx, 1)
        }));
        let message = match result {
            Err(payload) => payload
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| payload.downcast_ref::<&str>().map(|s| s.to_string()))
                .expect("a string panic payload"),
            Ok(_) => panic!("expected the nsmap seam to stop the compilation"),
        };
        assert!(
            message.contains("el.nsmap"),
            "expected the nsmap seam, got: {message}"
        );
    }

    #[test]
    fn test_compile_directive_call_assets_children_error() {
        let recs = qweb_recs();
        let tree = parse("<t t-call-assets=\"web.assets_frontend\"><span/></t>");
        let el = tree.root_element().unwrap();
        let mut ctx = compile_context();
        let err = compile_directive_call_assets(&recs, &el, &mut ctx, 1).unwrap_err();
        assert_eq!(err.to_string(), "t-call-assets cannot contain children nodes");
    }

    #[test]
    fn test_compile_directive_lang_requires_t_call() {
        let recs = qweb_recs();
        let tree = parse("<t t-lang=\"fr_FR\"/>");
        let el = tree.root_element().unwrap();
        let mut ctx = compile_context();
        let err = compile_directive_lang(&recs, &el, &mut ctx, 1).unwrap_err();
        assert_eq!(
            err.to_string(),
            "t-lang is an alias of t-options-lang but only available on the same node of t-call"
        );
    }

    #[test]
    fn test_compile_directive_lang_moves_the_attribute() {
        // with t-call the attribute is moved to t-options-lang and the node
        // recompiled; the recompilation stops at the unit-boundary seams of
        // base-ir-qweb / the namespace helper — a panic is expected there.
        let recs = qweb_recs();
        let tree = parse("<t t-call=\"web.layout\" t-lang=\"fr_FR\"/>");
        let el = tree.root_element().unwrap();
        let mut ctx = compile_context();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            compile_directive_lang(&recs, &el, &mut ctx, 1)
        }));
        assert!(result.is_err(), "the recompilation must stop at a seam");
        assert_eq!(el.get("t-options-lang"), Some("fr_FR"));
        assert!(el.get("t-lang").is_none());
    }

    #[test]
    fn test_compile_directive_log_requires_dev_mode() {
        let recs = qweb_recs();
        // t-log is a no-op outside of the qweb dev mode (the default here)
        let tree = parse("<t t-log=\"record\"/>");
        let el = tree.root_element().unwrap();
        let mut ctx = compile_context();
        assert_eq!(
            compile_directive_log(&recs, &el, &mut ctx, 1).unwrap(),
            Vec::<String>::new()
        );
    }

    #[test]
    fn test_error_path_xml_defaults() {
        let ctx = compile_context();
        let (ref_value, path, xml) = error_path_xml(&ctx);
        assert!(ref_value.is_null());
        assert_eq!(path, "");
        assert_eq!(xml, "");
    }
}
