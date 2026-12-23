//! The rendering engine of the database-less `render()` (unit
//! base-ir-qweb-render): the runtime of the `MockIrQWeb` sandbox.
//!
//! Python compiles every template into *python source* and executes it with
//! `eval`; Rust has no eval, so the sandbox of [`super::ir_qweb::render`]
//! interprets the template tree directly instead. The interpretation follows
//! the compiled-code shape of the engine step by step -- the directive order
//! (`ir_qweb_2::directives_eval_order`), the text buffer (`_append_text` /
//! `_rstrip_text` / `_flush_text`), the branch bodies, the `attrs` dict of
//! `_render_attributes` -- so the rendered output is the one the generated
//! functions produce. The expressions and format strings evaluate through the
//! real compilation front-end (`pyexpr::_compile_expr`, whose namespaced
//! `values[...]` / `values.get(...)` code runs on the safe_eval interpreter,
//! like the engine tests do).
//!
//! Scope: the directives the registry engine also covers, minus the ones the
//! mock forbids (fields, widgets, assets -- the sandbox raises the mock
//! `NotImplementedError` messages) and the record-dependent ones (`t-groups`
//! needs `env.user`; `t-lang` re-renders in another language). Namespaced
//! elements are out of scope like in the engine (its `el.nsmap` helper is a
//! `todo!` too).
//!
//! Deviations from the Python runtime are listed in
//! `porting/status/base-ir-qweb-render.md`; the two lazy-QwebContent cases
//! (`t-set` with body content, `t-call` with body content) render eagerly
//! over the same values snapshot, which yields the same string.

use std::sync::LazyLock;

use odoo::prelude::*;
use odoo_tools::safe_eval;
use odoo_tools::xml_utils::{XmlTree, XmlNode};

use crate::models::ir_qweb::compiler::{_is_static_node, CompileContext};
use crate::models::ir_qweb::helpers::_id_or_xmlid;
use crate::models::ir_qweb::pyexpr::{_compile_expr, _compile_to_str};
use crate::models::ir_qweb_2::rendering::{post_processing_att, render_attributes};
use crate::models::ir_qweb_2::{
    directives_eval_order, element_open_tag_xml, escape, getpath, FIRST_RSTRIP_REGEXP,
    LSTRIP_REGEXP, LOGGER, RSTRIP_REGEXP, SPECIAL_DIRECTIVES, T_CALL_SLOT, VARNAME_REGEXP,
    VOID_ELEMENTS,
};

use super::ir_qweb::{mock_mode_error, LoadFn};

/// `FORMAT_REGEX` of `odoo/tools/translate.py:178` (the `#{expr}` / `{{expr}}`
/// groups of the format strings; duplicated from `pyexpr`, whose constant is
/// private).
static FORMAT_REGEX: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"(?:#\{(.+?)\})|(?:\{\{(.+?)\}\})").unwrap());

/// The stack limit of `_render_iterall` (ir_qweb.py:786): `len(stack) > 50`
/// raises `RecursionError('Qweb template infinite recursion')`.
const MAX_STACK_DEPTH: usize = 50;

// ---------------------------------------------------------------------------
// the text buffer (the runtime mirror of `_text_concat`)
// ---------------------------------------------------------------------------

/// The output under construction. Python buffers the static text in
/// `compile_context['_text_concat']` and yields it in chunks; `_render` joins
/// the chunks, so the grouping is invisible to the result -- the buffer is a
/// plain string here, and the `_flush_text(rstrip=True)` calls become tail
/// strips (the stripped `\n[ \t]*$` is dropped, exactly like
/// `_rstrip_text` discards it).
#[derive(Default)]
pub(crate) struct Out {
    text: String,
}

impl Out {
    /// `_append_text(self, text, compile_context)` (ir_qweb.py:1419).
    fn append(&mut self, text: &str) {
        self.text.push_str(text);
    }

    /// `_rstrip_text(self, compile_context)` (ir_qweb.py:1426): remove the
    /// trailing `\n[ \t]*` and return it (the caller re-inserts it into a
    /// branch or drops it).
    fn rstrip(&mut self) -> String {
        let strip = RSTRIP_REGEXP
            .find(&self.text)
            .map(|m| m.as_str().to_string())
            .unwrap_or_default();
        self.text = RSTRIP_REGEXP.replace(&self.text, "").into_owned();
        strip
    }

    /// `_flush_text(self, compile_context, level, rstrip)` (ir_qweb.py:1440):
    /// grouping only -- an rstrip at a branch end drops the trailing
    /// whitespace run.
    fn flush(&mut self, rstrip: bool) {
        if rstrip {
            self.rstrip();
        }
    }
}

/// The runtime state of one element (the `attrs` dict of the generated code).
struct NodeState {
    /// `attrs`: `Some` once the `att` directive created the dict.
    attrs: Option<Object>,
}

impl NodeState {
    fn new() -> NodeState {
        NodeState { attrs: None }
    }
}

// ---------------------------------------------------------------------------
// the interpreter
// ---------------------------------------------------------------------------

/// One `_render_iterall` run: the loader of `render()`, the frozen
/// `root_values`, the t-call stack depth and the flags of the mock context.
pub(crate) struct Interpreter<'a> {
    /// `self.env.context['load']` of the Python mock -- a callable cannot
    /// travel through the port's `Object` context, so the interpreter carries
    /// it.
    load: &'a LoadFn,
    /// `root_values = frozendict(values.copy())` of `_render`.
    root_values: Object,
    /// the number of frames on the Python stack (`len(stack)`).
    depth: usize,
    /// `compile_context['dev_mode']` (the mock context sets it to `False`).
    dev_mode: bool,
    /// `compile_context['preserve_comments']`.
    preserve_comments: bool,
    /// `ref_name`/`ref` of the template being rendered (the "Template:" field
    /// of the unknown-directive warning).
    ref_label: String,
}

impl<'a> Interpreter<'a> {
    pub(crate) fn new(
        load: &'a LoadFn,
        root_values: Object,
        dev_mode: bool,
        preserve_comments: bool,
    ) -> Interpreter<'a> {
        Interpreter {
            load,
            root_values,
            depth: 0,
            dev_mode,
            preserve_comments,
            ref_label: String::new(),
        }
    }

    // -- expression evaluation -------------------------------------------

    /// `_compile_expr(...)` + execution: the generated code reads the
    /// `values` dict (`values['x']` when missing names raise, `values.get('x')`
    /// otherwise) and runs on the safe_eval interpreter, like the engine
    /// tests evaluate the generated code.
    fn eval_expr(&self, expr: &str, values: &Object, raise_on_missing: bool) -> OdooResult<Value> {
        let mut ctx = CompileContext::new(String::new());
        let namespace = _compile_expr(expr, &mut ctx, raise_on_missing)?;
        let mut globals = vals!({"values": Value::Object(values.clone())});
        safe_eval::safe_eval(&namespace, Some(&mut globals), "eval", None)
    }

    /// `_compile_format(...)` runtime (ir_qweb.py:1480): the `#{expr}` /
    /// `{{expr}}` groups are evaluated, `_compile_to_str`'d, and %-spliced
    /// into the text (the `%` of the literal text becomes `%%` first, like
    /// the generated `'... %% ... %s' % (...)` expression).
    fn eval_format(&self, expr: &str, values: &Object) -> OdooResult<String> {
        let mut evaluated = Vec::new();
        for caps in FORMAT_REGEX.captures_iter(expr) {
            let inner = caps.get(1).or_else(|| caps.get(2)).map(|g| g.as_str()).unwrap_or("");
            let value = self.eval_expr(inner, values, false)?;
            evaluated.push(_compile_to_str(&value)?);
        }
        if evaluated.is_empty() {
            // no group: the literal text itself (its `%` untouched)
            return Ok(expr.to_string());
        }
        let replaced = FORMAT_REGEX.replace_all(&expr.replace('%', "%%"), "%s").into_owned();
        let mut out = String::with_capacity(replaced.len());
        let mut next_value = evaluated.into_iter();
        let mut chars = replaced.chars().peekable();
        while let Some(c) = chars.next() {
            if c != '%' {
                out.push(c);
                continue;
            }
            match chars.next() {
                Some('%') => out.push('%'),
                Some('s') => {
                    let value = next_value.next().ok_or_else(|| {
                        OdooError::internal("not enough arguments for qweb format string")
                    })?;
                    out.push_str(&value);
                }
                Some(other) => {
                    return Err(OdooError::internal(format!(
                        "unsupported format character {other:?} in qweb format string"
                    )));
                }
                None => return Err(OdooError::internal("incomplete format in qweb format string")),
            }
        }
        Ok(out)
    }

    // -- template loading (the mock loader protocol) ----------------------

    /// `MockIrQWeb._load(ref)` / `_preload_trees` (ir_qweb.py:3151-3171):
    /// `tree, vid = load(ref)` -- the loader returns the template *source*
    /// string (trees travel serialized at this boundary, like the engine's
    /// `_get_template`); the port parses it into the tree it walks.
    fn load_tree(&self, name: &str) -> OdooResult<XmlTree> {
        let (source, _xmlid) = (*self.load)(name)?;
        let source = source.as_str().ok_or_else(|| {
            OdooError::internal("load() must return (template source string, xmlid)")
        })?;
        XmlTree::parse_str(source)
    }

    /// `_compile(self, template)` (ir_qweb.py:1001) + the generated def body
    /// (ir_qweb.py:1189-1199) for the mock sandbox: the template reference
    /// resolves through the loader (the mock `_get_template_info` returns
    /// `{'id': template}` and its `type` is `None`, which `_get_template`
    /// accepts), the tree is the loaded document, and the body renders with
    /// `values` plus the `xmlid` / `viewid` defaults of the def.
    pub(crate) fn render_template(
        &mut self,
        view_ref: &Value,
        mut values: Object,
    ) -> OdooResult<String> {
        // ref = self._get_template_info(template)['id'] (mock: the template itself)
        let id_or_xmlid = _id_or_xmlid(view_ref);
        let name = id_or_xmlid.to_string();
        let tree = self.load_tree(&name)?;

        let root = tree
            .root_element()
            .ok_or_else(|| OdooError::internal(format!("template {name:?} has no root element")))?;
        // _generate_code: ref_name = element.attrib.get('t-name'); the mock
        // `_get_template_info(ref)['key']` is None so the t-name wins
        let ref_name = root.get("t-name").map(|name| name.to_string());
        self.ref_label = ref_name.clone().unwrap_or_else(|| name.clone());
        let ref_value = Value::Null; // the mock preload stores `'ref': None`

        // _compile_root (ir_qweb.py:1761): pop t-name, FIRST_RSTRIP the text
        root.remove_attribute("t-name");
        if let Some(text) = root.text() {
            if !text.is_empty() {
                root.set_text(Some(FIRST_RSTRIP_REGEXP.replace(&text, "${2}").as_ref()));
            }
        }

        // the def body: values['xmlid'] / values['viewid']
        if !values.contains_key("xmlid") {
            values.insert(
                "xmlid".to_string(),
                ref_name.map(Value::from).unwrap_or(Value::Null),
            );
            values.insert("viewid".to_string(), ref_value);
        }

        // the new stack frame of `_render_iterall` (RecursionError past 50)
        if self.depth >= MAX_STACK_DEPTH {
            return Err(OdooError::internal("Qweb template infinite recursion"));
        }
        self.depth += 1;
        let result = self.render_root(&root, &mut values);
        self.depth -= 1;
        let mut out = result?;
        out.flush(true); // _flush_text(compile_context, 1, rstrip=True)
        Ok(out.text)
    }

    /// `_compile_root` -> `_compile_node` of the template root.
    fn render_root<'d>(&mut self, root: &XmlNode<'d>, values: &mut Object) -> OdooResult<Out> {
        let mut out = Out::default();
        let mut state = NodeState::new();
        let mut idx = 0;
        self.render_node(root, values, &mut out, &mut state, &mut idx)?;
        Ok(out)
    }

    // -- the node walk ----------------------------------------------------

    /// `_compile_node(self, el, compile_context, level)` (ir_qweb.py:1767).
    fn render_node<'d>(
        &mut self,
        el: &XmlNode<'d>,
        values: &mut Object,
        out: &mut Out,
        state: &mut NodeState,
        idx: &mut usize,
    ) -> OdooResult<()> {
        // Internal directive used to skip a rendering.
        if el.get("t-qweb-skip").is_some() {
            return Ok(());
        }
        // if tag don't have qweb attributes don't use directives
        let ctx = CompileContext::new(String::new());
        if _is_static_node(el, &ctx) {
            return self.render_static_node(el, values, out);
        }

        // add technical directive tag-open, tag-close and inner-content
        // (namespaced elements are out of scope like in the engine)
        let el_tag = el.tag().unwrap_or_default();
        if el_tag != "t" {
            el.set("t-tag-open", &el_tag);
            if !VOID_ELEMENTS.contains(&el_tag.as_str()) {
                el.set("t-tag-close", &el_tag);
            }
        }
        let has_out_or_field = el.get("t-out").is_some() || el.get("t-field").is_some();
        if !has_out_or_field {
            el.set("t-inner-content", "True");
        }

        // create an iterator on directives to compile in order
        *idx = 0;
        self.render_directives_rest(el, values, out, state, idx)
    }

    /// `_compile_directives(self, el, compile_context, level)`
    /// (ir_qweb.py:1890): the loop over `directives_eval_order`, from the
    /// current position of the shared iterator. The `if` / `foreach` bodies
    /// continue from the same position (the Python iterator is shared).
    fn render_directives_rest<'d>(
        &mut self,
        el: &XmlNode<'d>,
        values: &mut Object,
        out: &mut Out,
        state: &mut NodeState,
        idx: &mut usize,
    ) -> OdooResult<()> {
        let order = directives_eval_order();
        while let Some(&directive) = order.get(*idx) {
            *idx += 1;
            match directive {
                "elif" => {
                    if el.get("t-elif").is_some() {
                        self.handle_if(el, values, out, state, idx, true)?;
                    }
                }
                "else" => {
                    // `_compile_directive_else`: validate and remove; the
                    // body renders through the inner-content directive
                    if el.get("t-else").is_some() {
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
                        el.remove_attribute("t-else");
                    }
                }
                "debug" => {
                    if let Some(debugger) = el.get("t-debug").map(|v| v.to_string()) {
                        el.remove_attribute("t-debug");
                        if self.dev_mode {
                            crate::models::ir_qweb_2::rendering::debug_trace(&debugger, values)?;
                        } else {
                            odoo::netsvc::Logger::new(LOGGER)
                                .warning("@t-debug in template is only available in qweb dev mode");
                        }
                    }
                }
                "log" => {
                    // the body renders like the Python QwebContent (the
                    // content is displayed; the dev-mode log has no thread
                    // state here)
                    el.remove_attribute("t-log");
                }
                "groups" => {
                    let groups = el.get("t-groups").or_else(|| el.get("groups"));
                    if groups.is_some() {
                        el.remove_attribute("t-groups");
                        el.remove_attribute("groups");
                        todo!(
                            "TODO(port): ir_qweb.py:2348 t-groups needs env.user.has_groups \
                             (a database user record, unreachable in the database-less sandbox)"
                        );
                    }
                }
                "as" => {
                    if el.get("t-as").is_some() && el.get("t-foreach").is_none() {
                        return Err(OdooError::internal(
                            "t-as must be on the same node of t-foreach",
                        ));
                    }
                }
                "foreach" => {
                    if el.get("t-foreach").is_some() {
                        self.handle_foreach(el, values, out, state, idx)?;
                    }
                }
                "if" => {
                    if el.get("t-if").is_some() {
                        self.handle_if(el, values, out, state, idx, false)?;
                    }
                }
                "call-assets" => {
                    if el.get("t-call-assets").is_some() {
                        el.remove_attribute("t-call-assets");
                        return Err(mock_mode_error("Assets"));
                    }
                }
                "lang" => {
                    if el.get("t-lang").is_some() {
                        el.remove_attribute("t-lang");
                        todo!(
                            "TODO(port): ir_qweb.py:2736 t-lang re-renders the sub-template \
                             in another language (with_context(lang=...))"
                        );
                    }
                }
                "options" => {
                    let has_options =
                        el.attrib().iter().any(|(name, _)| name.starts_with("t-options-"));
                    if has_options {
                        self.handle_options(el, values)?;
                    }
                }
                "call" => {
                    if el.get("t-call").is_some() {
                        self.handle_call(el, values, out)?;
                    }
                }
                "att" => {
                    self.handle_att(el, values, state)?;
                }
                "field" => {
                    if el.get("t-field").is_some() {
                        el.remove_attribute("t-field");
                        return Err(mock_mode_error("Fields"));
                    }
                }
                "out" => {
                    if el.get("t-out").is_some() {
                        self.handle_out(el, values, out, state)?;
                    }
                }
                "tag-open" => {
                    self.handle_tag_open(el, out, state)?;
                }
                "set" => {
                    if el.get("t-set").is_some() {
                        self.handle_set(el, values, out)?;
                    }
                }
                "inner-content" => {
                    if el.get("t-inner-content").is_some() {
                        self.render_inner_content(el, values, out, state, idx)?;
                    }
                }
                "tag-close" => {
                    self.handle_tag_close(el, out)?;
                }
                _ => {}
            }
        }

        // compile unordered directives still present on the element: every
        // directive with a handler was consumed above, so this loop of the
        // Python (which re-invokes the `tag-close` handler) has nothing to do
        // at runtime.

        // unknown directives or unused attributes
        let remaining: Vec<String> = el
            .attrib()
            .into_iter()
            .map(|(name, _)| name)
            .filter(|name| !SPECIAL_DIRECTIVES.contains(&name.as_str()))
            .collect();
        if !remaining.is_empty() {
            let xml = element_open_tag_xml(el)?;
            let path = getpath(el);
            odoo::netsvc::Logger::new(LOGGER).warning(format!(
                "Unknown directives or unused attributes: {{{}}} from {}\nPath: {}\nTemplate: {}",
                remaining.join(", "),
                xml,
                path,
                self.ref_label,
            ));
        }
        Ok(())
    }

    // -- static nodes -----------------------------------------------------

    /// `_compile_static_node(self, el, compile_context, level)`
    /// (ir_qweb.py:1823).
    fn render_static_node<'d>(
        &mut self,
        el: &XmlNode<'d>,
        values: &mut Object,
        out: &mut Out,
    ) -> OdooResult<()> {
        crate::models::ir_qweb::compiler::_pre_processing_att(el);
        let el_tag = el.tag().unwrap_or_default();

        let mut attrib = Object::new();
        for (name, value) in el.attrib() {
            attrib.insert(name, Value::from(value));
        }
        attrib.insert("__is_static_node".to_string(), v!(true));
        let attrib = post_processing_att(&el_tag, attrib)?;

        if el_tag != "t" {
            let attributes = attrib
                .iter()
                .filter(|(_, value)| value.is_truthy() || value.as_str().is_some())
                .map(|(name, value)| format!(" {}=\"{}\"", name, escape(&value.to_string())))
                .collect::<Vec<_>>()
                .join("");
            out.append(&format!("<{el_tag}{attributes}"));
            if VOID_ELEMENTS.contains(&el_tag.as_str()) {
                out.append("/>");
            } else {
                out.append(">");
            }
        }
        // el.attrib.clear()
        for (name, _) in el.attrib() {
            el.remove_attribute(&name);
        }

        let mut state = NodeState::new();
        let mut idx = 0;
        self.render_inner_content(el, values, out, &mut state, &mut idx)?;

        if el_tag != "t" && !VOID_ELEMENTS.contains(&el_tag.as_str()) {
            out.append(&format!("</{el_tag}>"));
        }
        Ok(())
    }

    /// `_compile_directive_inner_content` (ir_qweb.py:2218): the text content
    /// and the recursive children (comments and processing instructions only
    /// survive with `preserve_comments`).
    fn render_inner_content<'d>(
        &mut self,
        el: &XmlNode<'d>,
        values: &mut Object,
        out: &mut Out,
        _state: &mut NodeState,
        _idx: &mut usize,
    ) -> OdooResult<()> {
        el.remove_attribute("t-inner-content");
        if let Some(text) = el.text() {
            out.append(&text);
        }
        for item in el.raw_children().into_iter().filter(|child| child.as_text().is_none()) {
            if let Some(comment) = item.as_comment() {
                if self.preserve_comments {
                    out.append(&format!("<!--{}-->", comment.text()));
                }
            } else if item.is_processing_instruction() {
                if self.preserve_comments {
                    let pi = item.as_processing_instruction().expect("a processing instruction");
                    out.append(&format!("<?{} {}?>", pi.target(), pi.value().unwrap_or("")));
                }
            } else {
                let mut child_state = NodeState::new();
                let mut child_idx = 0;
                self.render_node(&item, values, out, &mut child_state, &mut child_idx)?;
            }
            // comments can also contain tail text
            if let Some(tail) = item.tail() {
                out.append(&tail);
            }
        }
        Ok(())
    }

    // -- directives -------------------------------------------------------

    /// `_compile_directive_att` runtime (ir_qweb.py:1990): build the `attrs`
    /// dict -- static attributes first, then `t-attf-*` (format strings),
    /// `t-att-*` (expressions) and `t-att` (dict / pairs).
    fn handle_att<'d>(
        &mut self,
        el: &XmlNode<'d>,
        values: &Object,
        state: &mut NodeState,
    ) -> OdooResult<()> {
        let el_tag = el.tag().unwrap_or_default();
        if el_tag == "t" {
            // if it's an invisible element <t>
            if el.get("t-out").is_none()
                && el.get("t-esc").is_none()
                && el.get("t-raw").is_none()
                && el.getparent().is_some()
            {
                // if this invisible doesn't generate content, attributes will
                // never be consumed
                return Ok(());
            }
            if el.get("t-consumed-options").map(|v| v != "True").unwrap_or(true) {
                // If the content is inserted without using a widget,
                // attributes will never be consumed
                return Ok(());
            }
        }

        crate::models::ir_qweb::compiler::_pre_processing_att(el);

        // the static attributes of the element
        let statics: Vec<(String, String)> = el
            .attrib()
            .into_iter()
            .filter(|(key, _)| !key.starts_with("t-"))
            .collect();
        if !statics.is_empty() {
            let attrs = state.attrs.get_or_insert_with(Object::new);
            for (key, value) in statics {
                el.remove_attribute(&key);
                attrs.insert(key, Value::from(value));
            }
        }

        // the dynamic attributes
        for (key, value) in el.attrib() {
            if let Some(name) = key.strip_prefix("t-attf-") {
                el.remove_attribute(&key);
                let rendered = self.eval_format(&value, values)?;
                state.attrs.get_or_insert_with(Object::new).insert(name.to_string(), Value::from(rendered));
            } else if let Some(name) = key.strip_prefix("t-att-") {
                el.remove_attribute(&key);
                let evaluated = self.eval_expr(&value, values, false)?;
                state.attrs.get_or_insert_with(Object::new).insert(name.to_string(), evaluated);
            } else if key == "t-att" {
                el.remove_attribute(&key);
                let atts_value = self.eval_expr(&value, values, false)?;
                let mut attrs = state.attrs.take().unwrap_or_default();
                merge_dict_like(&atts_value, &mut attrs)?;
                state.attrs = Some(attrs);
            }
        }
        Ok(())
    }

    /// `_compile_directive_tag_open` runtime (ir_qweb.py:2079): `<tag` + the
    /// post-processed attrs + `>` (or `/>` for the elements without close).
    fn handle_tag_open<'d>(
        &mut self,
        el: &XmlNode<'d>,
        out: &mut Out,
        state: &mut NodeState,
    ) -> OdooResult<()> {
        let el_tag = match el.get("t-tag-open") {
            Some(value) => value.to_string(),
            None => return Ok(()),
        };
        el.remove_attribute("t-tag-open");
        if el_tag.is_empty() {
            return Ok(());
        }
        out.append(&format!("<{el_tag}"));
        if let Some(attrs) = state.attrs.take() {
            for piece in render_attributes(&el_tag, attrs)? {
                out.append(&piece);
            }
        }
        if el.get("t-tag-close").is_some() {
            out.append(">");
        } else {
            out.append("/>");
        }
        Ok(())
    }

    /// `_compile_directive_tag_close` runtime (ir_qweb.py:2127).
    fn handle_tag_close<'d>(&mut self, el: &XmlNode<'d>, out: &mut Out) -> OdooResult<()> {
        let el_tag = el.get("t-tag-close").map(|v| v.to_string());
        el.remove_attribute("t-tag-close");
        if let Some(el_tag) = el_tag {
            if !el_tag.is_empty() {
                out.append(&format!("</{el_tag}>"));
            }
        }
        Ok(())
    }

    /// `_compile_directive_set` runtime (ir_qweb.py:2136). The body-content
    /// case stores the rendered content (the Python defers it in a
    /// `QwebContent` over the same values snapshot -- see the module header).
    fn handle_set<'d>(
        &mut self,
        el: &XmlNode<'d>,
        values: &mut Object,
        out: &mut Out,
    ) -> OdooResult<()> {
        out.flush(el.tag().as_deref() == Some("t"));

        let varname = match el.get("t-set") {
            Some(value) => value.to_string(),
            None => return Err(OdooError::internal("'t-set'")),
        };
        el.remove_attribute("t-set");
        if varname.is_empty() {
            return Err(OdooError::internal("'t-set'"));
        }
        if varname != T_CALL_SLOT && !varname.starts_with('{') && !VARNAME_REGEXP.is_match(&varname)
        {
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
            let expr = el.get("t-value").map(|v| v.to_string()).unwrap_or_default();
            el.remove_attribute("t-value");
            let expr = if expr.is_empty() { "None".to_string() } else { expr };
            let value = self.eval_expr(&expr, values, false)?;
            values.insert(varname, value);
        } else if has_valuef {
            let exprf = el.get("t-valuef").unwrap_or_default().to_string();
            el.remove_attribute("t-valuef");
            let value = self.eval_format(&exprf, values)?;
            values.insert(varname, Value::from(value));
        } else if has_valuef_translate {
            let exprf = el.get("t-valuef.translate").unwrap_or_default().to_string();
            el.remove_attribute("t-valuef.translate");
            let value = self.eval_format(&exprf, values)?;
            values.insert(varname, Value::from(value));
        } else if varname.starts_with('{') {
            // values.update(<dict expression>)
            let evaluated = self.eval_expr(&varname, values, false)?;
            let Value::Object(dict) = evaluated else {
                return Err(OdooError::internal(
                    "t-set with a '{...}' varname must evaluate to a dict",
                ));
            };
            for (key, value) in dict {
                values.insert(key, value);
            }
        } else {
            // set the content as value (the QwebContent snapshot, rendered
            // eagerly over root_values + the current values copy)
            let mut body = Out::default();
            let mut body_state = NodeState::new();
            let mut body_idx = 0;
            let mut body_values = self.root_values.clone();
            for (key, value) in values.clone() {
                body_values.insert(key, value);
            }
            self.render_inner_content(el, &mut body_values, &mut body, &mut body_state, &mut body_idx)?;
            body.flush(false);
            values.insert(varname, Value::from(body.text));
        }
        Ok(())
    }

    /// `_compile_directive_if` runtime (ir_qweb.py:2252) -- also the `t-elif`
    /// handler (`_compile_directive_elif` delegates here after the
    /// `t-else-valid` check). The chain detection (t-else-valid mark, tail
    /// removal, t-qweb-skip) is a compile-time behaviour and runs whatever the
    /// condition is; only the branch *bodies* depend on the condition.
    fn handle_if<'d>(
        &mut self,
        el: &XmlNode<'d>,
        values: &mut Object,
        out: &mut Out,
        state: &mut NodeState,
        idx: &mut usize,
        from_elif: bool,
    ) -> OdooResult<()> {
        if from_elif {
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
        }

        // el.attrib.pop('t-if', el.attrib.pop('t-elif', None)): t-elif is
        // always removed, even when t-if is present.
        let elif_expr = el.get("t-elif").map(|v| v.to_string());
        el.remove_attribute("t-elif");
        let expr = match el.get("t-if") {
            Some(value) => {
                el.remove_attribute("t-if");
                value.to_string()
            }
            None => elif_expr.unwrap_or_default(),
        };
        // assert not expr.isspace(): an empty string passes the assertion
        let whitespace_only = !expr.is_empty() && expr.chars().all(char::is_whitespace);
        if whitespace_only {
            return Err(OdooError::internal("t-if or t-elif expression should not be empty."));
        }

        let mut strip = out.rstrip(); // the whitespace is visible only when a body renders
        if el.tag().as_deref() == Some("t")
            && el.text().is_some_and(|text| LSTRIP_REGEXP.is_match(&text))
        {
            strip.clear(); // remove technical spaces
        }
        out.flush(false);

        // Look for the else or elif conditions (skipping the comments). The
        // whole chain is validated and marked like the Python compile does --
        // the tail removal, the `t-else-valid` flags and the `t-qweb-skip`
        // marks are compile-time behaviours that run whatever the condition
        // is; only the branch *bodies* depend on the condition.
        let mut chain_head: Option<XmlNode<'d>> = None;
        let mut deeper_members: Vec<XmlNode<'d>> = Vec::new();
        {
            let mut current = *el;
            loop {
                let mut next = current.getnext();
                while let Some(node) = next {
                    if node.is_comment() {
                        next = node.getnext();
                    } else {
                        break;
                    }
                }
                let Some(sibling) = next else { break };
                if sibling.get("t-else").is_none() && sibling.get("t-elif").is_none() {
                    break;
                }
                sibling.set("t-else-valid", "True");
                if let Some(tail) = current.tail() {
                    if !tail.chars().all(char::is_whitespace) {
                        return Err(OdooError::internal(
                            "Unexpected non-whitespace characters between t-if and t-else directives",
                        ));
                    }
                }
                current.set_tail(None);
                if chain_head.is_none() {
                    chain_head = Some(sibling);
                } else {
                    deeper_members.push(sibling);
                }
                current = sibling;
            }
        }

        let condition = self.eval_expr(&expr, values, false)?;
        if condition.is_truthy() {
            if !strip.is_empty() {
                out.append(&strip);
            }
            self.render_directives_rest(el, values, out, state, idx)?;
            out.flush(true);
        } else if let Some(head) = chain_head {
            if !strip.is_empty() {
                out.append(&strip);
            }
            self.render_node(&head, values, out, state, idx)?;
            out.flush(true);
        } else {
            // the Python compiled the remaining directives of the element
            // into the untaken arm -- the shared iterator is drained without
            // executing anything
            *idx = usize::MAX;
        }
        // the chain members never render as the parent's children
        if let Some(head) = chain_head {
            head.set("t-qweb-skip", "True");
        }
        for member in deeper_members {
            member.set("t-qweb-skip", "True");
        }
        Ok(())
    }

    /// `_compile_directive_foreach` runtime (ir_qweb.py:2368): the loop
    /// variables of `t-as` (`_size`, `_index`, `_value`, `_first`, `_last`,
    /// `_odd`, `_even`, `_parity`), the body per item, `attrs` restored.
    fn handle_foreach<'d>(
        &mut self,
        el: &XmlNode<'d>,
        values: &mut Object,
        out: &mut Out,
        state: &mut NodeState,
        idx: &mut usize,
    ) -> OdooResult<()> {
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
            return Err(OdooError::internal("'t-as'"));
        }
        if !VARNAME_REGEXP.is_match(&expr_as) {
            return Err(OdooError::internal(format!(
                "The varname {} can only contain alphanumeric characters and underscores.",
                Value::from(expr_as.clone()).py_repr()
            )));
        }

        if el.tag().as_deref() == Some("t") {
            out.rstrip();
        }
        out.flush(false);

        // t_foreach = <expr> or []; Sized -> size = len; int -> range(size);
        // Mapping -> items()
        let source = self.eval_expr(&expr_foreach, values, false)?;
        let source = if source.is_truthy() { source } else { Value::Array(Vec::new()) };
        let size_value: Value = match &source {
            Value::Int(count) => Value::Int(*count),
            Value::Array(items) | Value::Tuple(items) => Value::Int(items.len() as i64),
            Value::Object(mapping) => Value::Int(mapping.len() as i64),
            Value::Str(text) => Value::Int(text.chars().count() as i64),
            other => {
                return Err(OdooError::internal(format!(
                    "'{}' object is not iterable (t-foreach)",
                    other.type_name()
                )));
            }
        };
        let items: Vec<Value> = match &source {
            // `elif (t_foreach).__class__ == int: t_foreach = range(size)`
            Value::Int(count) => (0..*count.max(&0)).map(|i| Value::from(i)).collect(),
            Value::Array(items) | Value::Tuple(items) => items.clone(),
            Value::Object(mapping) => mapping
                .iter()
                .map(|(key, value)| Value::Tuple(vec![Value::from(key.clone()), value.clone()]))
                .collect(),
            Value::Str(text) => text.chars().map(|c| Value::from(c.to_string())).collect(),
            _ => unreachable!("rejected by the size_value match above"),
        };
        let has_value = matches!(source, Value::Object(_));
        values.insert(format!("{expr_as}_size"), size_value.clone());

        // The Python compiled the body once and re-runs it per iteration; the
        // interpreter re-walks the SAME nodes, so the directives they consume
        // must be restored between the iterations (the compile-time
        // consumption of the Python keeps the tree attributes available for
        // the next pass -- here the snapshot plays that role).
        let snapshot = snapshot_subtree(el);

        let saved_attrs = state.attrs.clone();
        // the Python body starts at the current directive order position on
        // every iteration (the compiled body is re-run from its beginning)
        let body_start = *idx;
        for (index, item) in items.into_iter().enumerate() {
            *idx = body_start;
            state.attrs = saved_attrs.clone();
            values.insert(format!("{expr_as}_index"), Value::from(index as i64));
            if has_value {
                // values[as], values[value] = item  (a (key, value) pair)
                let pair = item.as_slice().unwrap_or_default().to_vec();
                let key = pair.first().cloned().unwrap_or(Value::Null);
                let value = pair.get(1).cloned().unwrap_or(Value::Null);
                values.insert(expr_as.clone(), key);
                values.insert(format!("{expr_as}_value"), value);
            } else {
                values.insert(expr_as.clone(), item.clone());
                values.insert(format!("{expr_as}_value"), item);
            }
            values.insert(format!("{expr_as}_first"), Value::from(index == 0));
            if let Some(size) = size_value.as_i64() {
                let next = i64::try_from(index + 1).unwrap_or(i64::MAX);
                values.insert(format!("{expr_as}_last"), Value::from(next == size));
            }
            values.insert(format!("{expr_as}_odd"), Value::from(index % 2 != 0));
            values.insert(format!("{expr_as}_even"), Value::from(index % 2 == 0));
            values.insert(
                format!("{expr_as}_parity"),
                Value::from(if index % 2 != 0 { "odd" } else { "even" }),
            );
            self.render_directives_rest(el, values, out, state, idx)?;
            out.flush(true);
            state.attrs = None;
            restore_subtree(&snapshot);
        }
        restore_subtree(&snapshot);
        state.attrs = saved_attrs;
        Ok(())
    }

    /// `_compile_directive_options` runtime (ir_qweb.py:1960): build
    /// `values['__qweb_options__']` from `t-options` and the `t-options-*`.
    fn handle_options<'d>(&mut self, el: &XmlNode<'d>, values: &mut Object) -> OdooResult<()> {
        let mut dict_options: Vec<(String, Value)> = Vec::new();
        let keys: Vec<String> = el.attrib().into_iter().map(|(key, _)| key).collect();
        for key in keys {
            if let Some(name) = key.strip_prefix("t-options-") {
                let value = el.get(&key).unwrap_or_default().to_string();
                el.remove_attribute(&key);
                let evaluated = self.eval_expr(&value, values, false)?;
                dict_options.push((name.to_string(), evaluated));
            }
        }
        let t_options = el.get("t-options").map(|v| v.to_string());
        el.remove_attribute("t-options");

        let mut merged = Object::new();
        if t_options.is_some() && !dict_options.is_empty() {
            let base = self.eval_expr(&t_options.expect("checked above"), values, false)?;
            let Value::Object(base) = base else {
                return Err(OdooError::internal(
                    "t-options must evaluate to a dict to be merged with the t-options-*",
                ));
            };
            merged = base;
            for (key, value) in dict_options {
                merged.insert(key, value);
            }
        } else if !dict_options.is_empty() {
            for (key, value) in dict_options {
                merged.insert(key, value);
            }
        } else if let Some(t_options) = &t_options {
            let base = self.eval_expr(t_options, values, false)?;
            let Value::Object(base) = base else {
                return Err(OdooError::internal("t-options must evaluate to a dict"));
            };
            merged = base;
        }
        values.insert("__qweb_options__".to_string(), Value::Object(merged));
        el.set("t-consumed-options", "True");
        Ok(())
    }

    /// `_compile_directive_call` runtime (ir_qweb.py:2632) + the frame push
    /// of `_render_iterall` (ir_qweb.py:820-850): the sub-template renders
    /// over `values.copy()` updated with the `t-call` values (scope `True`),
    /// its body content travels in the `0` slot.
    fn handle_call<'d>(
        &mut self,
        el: &XmlNode<'d>,
        values: &mut Object,
        out: &mut Out,
    ) -> OdooResult<()> {
        let expr = match el.get("t-call") {
            Some(value) => value.to_string(),
            None => return Err(OdooError::internal("'t-call'")),
        };
        el.remove_attribute("t-call");

        let el_tag = el.tag().unwrap_or_default();
        if el_tag != "t" {
            return Err(OdooError::internal(format!(
                "t-call must be on a <t> element (actually on <{el_tag}>)."
            )));
        }
        out.flush(true);
        el.remove_attribute("t-consumed-options");

        // t_call_options = values.pop('__qweb_options__', {}): the options of
        // the sub-render (nsmap, lang...) have no effect on the interpreter
        values.shift_remove("__qweb_options__");

        // values from content (t-out="0")
        let has_content =
            !el.element_children().is_empty() || el.text().is_some_and(|text| !text.is_empty());
        let slot = if has_content {
            // QwebContent(self, QwebCallParameters(..., t_call_content_values,
            // root_values, 'root', 't-call-content', ...)) -- eager here
            let mut body = Out::default();
            let mut body_state = NodeState::new();
            let mut body_idx = 0;
            let mut body_values = self.root_values.clone();
            for (key, value) in values.clone() {
                body_values.insert(key, value);
            }
            self.render_inner_content(el, &mut body_values, &mut body, &mut body_state, &mut body_idx)?;
            body.flush(true);
            Value::from(body.text)
        } else {
            Value::from("")
        };
        let mut t_call_values = Object::new();
        t_call_values.insert(T_CALL_SLOT.to_string(), slot);

        // args to values
        for (key, value) in el.attrib() {
            if let Some(name) = key.strip_suffix(".f") {
                el.remove_attribute(&key);
                let rendered = self.eval_format(&value, values)?;
                t_call_values.insert(name.to_string(), Value::from(rendered));
            } else if let Some(name) = key.strip_suffix(".translate") {
                el.remove_attribute(&key);
                let rendered = self.eval_format(&value, values)?;
                t_call_values.insert(name.to_string(), Value::from(rendered));
            } else if !key.starts_with("t-") {
                el.remove_attribute(&key);
                let evaluated = self.eval_expr(&value, values, false)?;
                t_call_values.insert(key, evaluated);
            } else if key == "t-args" {
                el.remove_attribute(&key);
                let atts_value = self.eval_expr(&value, values, false)?;
                merge_dict_like(&atts_value, &mut t_call_values)?;
            }
        }

        // template = expr if expr.isnumeric() else <format>
        let template = if !expr.is_empty() && expr.chars().all(char::is_numeric) {
            expr.clone()
        } else {
            self.eval_format(&expr, values)?
        };

        // apply a new scope: values = values.copy(); values.update(t_call_values)
        let mut sub_values = values.clone();
        for (key, value) in t_call_values {
            sub_values.insert(key, value);
        }

        let rendered = self.render_template(&Value::from(template), sub_values)?;
        out.append(&rendered);
        Ok(())
    }

    /// `_compile_directive_out` runtime (ir_qweb.py:2459): the content is
    /// evaluated; when not None/False the tag opens with the attrs, the
    /// escaped content and the tag closes; otherwise the default body renders
    /// (when it exists). `t-out="0"` yields the `t-call` slot unescaped.
    fn handle_out<'d>(
        &mut self,
        el: &XmlNode<'d>,
        values: &mut Object,
        out: &mut Out,
        state: &mut NodeState,
    ) -> OdooResult<()> {
        let expr = el.get("t-out").map(|v| v.to_string()).unwrap_or_default();
        el.remove_attribute("t-out");

        // el.attrib.pop('t-consumed-options', 'None'): the default is the STRING
        let consumed =
            el.get("t-consumed-options").map(|v| v.to_string()).unwrap_or_else(|| "None".to_string());
        el.remove_attribute("t-consumed-options");

        // the tag markers are consumed at compile time, before the branches
        let tag_open = el.get("t-tag-open").map(|v| v.to_string());
        el.remove_attribute("t-tag-open");
        let has_tag_close = el.get("t-tag-close").is_some();
        el.remove_attribute("t-tag-close");
        let open_tag = |out: &mut Out, state: &mut NodeState| -> OdooResult<()> {
            if let Some(el_tag) = &tag_open {
                if !el_tag.is_empty() {
                    out.append(&format!("<{el_tag}"));
                    if let Some(attrs) = state.attrs.take() {
                        for piece in render_attributes(el_tag, attrs)? {
                            out.append(&piece);
                        }
                    }
                    if has_tag_close {
                        out.append(">");
                    } else {
                        out.append("/>");
                    }
                }
            }
            Ok(())
        };
        let close_tag = |out: &mut Out| {
            if let Some(el_tag) = &tag_open {
                if has_tag_close && !el_tag.is_empty() {
                    out.append(&format!("</{el_tag}>"));
                }
            }
        };

        let is_slot = expr == T_CALL_SLOT && consumed != "True";
        if is_slot {
            open_tag(out, state)?;
            let slot = values.get(T_CALL_SLOT).cloned().unwrap_or(Value::from(""));
            out.append(&slot.to_string());
            close_tag(out);
            return Ok(());
        }

        if consumed == "True" {
            // attrs, content, force_display = self._get_widget(...): the mock
            // raises, like the Python NotImplementedError
            values.shift_remove("__qweb_options__");
            return Err(mock_mode_error("Widgets"));
        }

        let content = if expr == T_CALL_SLOT {
            values.get(T_CALL_SLOT).cloned().unwrap_or(Value::from(""))
        } else {
            self.eval_expr(&expr, values, false)?
        };

        let has_default = !el.element_children().is_empty()
            || el.text().is_some_and(|text| !text.is_empty());
        let content_real = !content.is_null() && content != Value::Bool(false);
        if content_real {
            open_tag(out, state)?;
            // yield str(escape(content))
            out.append(&escape(&_compile_to_str(&content)?));
            close_tag(out);
        } else if has_default {
            open_tag(out, state)?;
            self.render_inner_content(el, values, out, state, &mut 0)?;
            close_tag(out);
        }
        Ok(())
    }
}

/// `attrs.update(atts_value)` / `t_call_values.update(atts_value)`
/// (ir_qweb.py:663-675): a dict updates directly; a (list, tuple) whose first
/// element is not a pair updates with `[atts_value]`; a list of pairs becomes
/// a dict.
fn merge_dict_like(atts_value: &Value, target: &mut Object) -> OdooResult<()> {
    match atts_value {
        Value::Object(dict) => {
            for (key, value) in dict {
                target.insert(key.clone(), value.clone());
            }
            Ok(())
        }
        Value::Array(items) | Value::Tuple(items) => {
            if items
                .first()
                .map(|v| !matches!(v, Value::Array(_) | Value::Tuple(_)))
                .unwrap_or(false)
            {
                // update([atts_value]): the value itself is one pair
                insert_pair(items, target)
            } else {
                // update(dict(atts_value))
                for pair in items {
                    insert_pair(pair.as_slice().unwrap_or_default(), target)?;
                }
                Ok(())
            }
        }
        other => Err(OdooError::internal(format!(
            "'{}' object is not iterable (dict update)",
            other.type_name()
        ))),
    }
}

/// One node of a [`snapshot_subtree`]: the node, its attributes and its tail.
type SubtreeNode<'d> = (XmlNode<'d>, Vec<(String, String)>, Option<String>);

/// The attributes and tails of `el`'s whole subtree (the state the directive
/// handlers mutate); `handle_foreach` restores it between the iterations,
/// where the Python keeps re-running compiled code over a pristine tree.
fn snapshot_subtree<'d>(el: &XmlNode<'d>) -> Vec<SubtreeNode<'d>> {
    let mut nodes: Vec<SubtreeNode<'d>> = Vec::new();
    let mut stack = vec![*el];
    while let Some(node) = stack.pop() {
        nodes.push((node, node.attrib(), node.tail()));
        for child in node.raw_children() {
            if child.as_text().is_none() {
                stack.push(child);
            }
        }
    }
    nodes
}

/// Restore what [`snapshot_subtree`] captured.
fn restore_subtree(snapshot: &[SubtreeNode<'_>]) {
    for (node, attribs, tail) in snapshot {
        for (name, _) in node.attrib() {
            node.remove_attribute(&name);
        }
        for (name, value) in attribs {
            node.set(name, value);
        }
        node.set_tail(tail.as_deref());
    }
}

/// Insert one `(key, value)` pair into `target`.
fn insert_pair(pair: &[Value], target: &mut Object) -> OdooResult<()> {
    let key = pair
        .first()
        .and_then(Value::as_str)
        .ok_or_else(|| OdooError::internal("dictionary update sequence element #0 is not a string"))?;
    let value = pair.get(1).cloned().unwrap_or(Value::Null);
    target.insert(key.to_string(), value);
    Ok(())
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::models::ir_qweb_render::ir_qweb::render;

    /// The loader of the tests: named template sources.
    fn loader(templates: &[(&str, &str)]) -> LoadFn {
        let map: std::collections::HashMap<String, String> = templates
            .iter()
            .map(|(name, source)| (name.to_string(), source.to_string()))
            .collect();
        Arc::new(move |template_name: &str| {
            map.get(template_name)
                .map(|source| (Value::from(source.clone()), template_name.to_string()))
                .ok_or_else(|| OdooError::internal(format!("KeyError: '{template_name}'")))
        })
    }

    async fn render_str(template: &str, values: Object) -> String {
        let html =
            render(v!("main"), values, loader(&[("main", template)]), Object::new()).await.unwrap();
        html.as_str().unwrap_or_default().to_string()
    }

    #[tokio::test]
    async fn test_static_and_text() {
        let html = render_str("<div class=\"a\">\n  <span>hello</span>\n</div>", Object::new()).await;
        assert_eq!(html, "<div class=\"a\">\n  <span>hello</span>\n</div>");
    }

    #[tokio::test]
    async fn test_t_out_escapes_and_falsy_default() {
        // t-out escapes the content
        let html = render_str("<t><span t-out=\"x\"/></t>", vals!({"x": "<b>&amp;"})).await;
        assert_eq!(html, "<span>&lt;b&gt;&amp;amp;</span>");
        // falsy content: the tag disappears, the default body renders
        let html =
            render_str("<t><p t-out=\"x\">default</p></t>", vals!({"x": Value::Null})).await;
        assert_eq!(html, "<p>default</p>");
        // `False` content behaves like None; `True` renders 'True'
        let html = render_str("<t><p t-out=\"x\">d</p></t>", vals!({"x": false})).await;
        assert_eq!(html, "<p>d</p>");
        let html = render_str("<t><p t-out=\"x\"/></t>", vals!({"x": true})).await;
        assert_eq!(html, "<p>True</p>");
    }

    #[tokio::test]
    async fn test_if_elif_else_chain() {
        // the def body ends with `_flush_text(1, rstrip=True)`: the trailing
        // "\n" tail of the else element is dropped like in the Python
        let template = "<t><t t-if=\"a\">A</t>\n<t t-elif=\"b\">B</t>\n<t t-else=\"\">C</t>\n</t>";
        assert_eq!(render_str(template, vals!({"a": true, "b": true})).await, "A");
        assert_eq!(render_str(template, vals!({"a": false, "b": true})).await, "B");
        assert_eq!(render_str(template, vals!({"a": false, "b": false})).await, "C");
    }

    #[tokio::test]
    async fn test_if_with_tag_body_and_else() {
        let template = concat!(
            "<t>",
            "<div t-if=\"manage\" class=\"btn\">Manage</div>",
            "<div t-else=\"\" class=\"btn\">Read</div>",
            "</t>"
        );
        assert_eq!(
            render_str(template, vals!({"manage": true})).await,
            "<div class=\"btn\">Manage</div>"
        );
        assert_eq!(
            render_str(template, vals!({"manage": false})).await,
            "<div class=\"btn\">Read</div>"
        );
    }

    #[tokio::test]
    async fn test_foreach_loop_variables() {
        let template = concat!(
            "<t><t t-foreach=\"items\" t-as=\"item\">",
            "<i t-att-data-i=\"item_index + 1\" t-out=\"item\" t-attf-class=\"p-{{ item_parity }}\"/>",
            "</t></t>"
        );
        let html = render_str(template, vals!({"items": v!(["a", "b"])})).await;
        assert_eq!(
            html,
            concat!(
                "<i data-i=\"1\" class=\"p-even\">a</i>",
                "<i data-i=\"2\" class=\"p-odd\">b</i>"
            )
        );
    }

    #[tokio::test]
    async fn test_foreach_first_last() {
        let template = concat!(
            "<t><t t-foreach=\"items\" t-as=\"i\">",
            "<t t-if=\"i_first\">[</t>",
            "<t t-if=\"not i_first\">, </t>",
            "<t t-out=\"i\"/>",
            "</t><t t-if=\"i_last\">]</t></t>"
        );
        let html = render_str(template, vals!({"items": v!([1, 2, 3])})).await;
        assert_eq!(html, "[1, 2, 3]");
    }

    #[tokio::test]
    async fn test_foreach_mapping_and_int() {
        // the mapping form sets `kv` to the key and `kv_value` to the value
        // (`values[as], values[value] = item` of the generated code)
        let template = "<t><t t-foreach=\"m\" t-as=\"kv\" t-out=\"kv + '=' + kv_value + ';'\"/></t>";
        let html = render_str(template, vals!({"m": vals!({"a": "1"})})).await;
        assert_eq!(html, "a=1;");
        // an int iterates range(n)
        let template = "<t><t t-foreach=\"3\" t-as=\"i\" t-out=\"i\"/></t>";
        let html = render_str(template, Object::new()).await;
        assert_eq!(html, "012");
    }

    #[tokio::test]
    async fn test_t_set_and_t_call() {
        let templates = [
            ("main", "<t><t t-set=\"who\" t-value=\"'world'\"/><t t-call=\"sub\"/></t>"),
            ("sub", "<t><span t-out=\"who\"/></t>"),
        ];
        let html =
            render(v!("main"), Object::new(), loader(&templates), Object::new()).await.unwrap();
        assert_eq!(html.as_str(), Some("<span>world</span>"));
    }

    #[tokio::test]
    async fn test_t_call_values_and_slot() {
        let templates = [
            ("main", "<t><t t-call=\"sub\" who=\"'odoo'\">  <t t-out=\"0\"/></t></t>"),
            ("sub", "<t><b t-out=\"who\">default</b><i t-out=\"0\"/></t>"),
        ];
        let html =
            render(v!("main"), Object::new(), loader(&templates), Object::new()).await.unwrap();
        // the body content ("  " + the empty slot yield of <t t-out="0"/>)
        // travels in the 0 slot, rendered unescaped by the sub-template
        assert_eq!(html.as_str(), Some("<b>odoo</b><i>  </i>"));
    }

    #[tokio::test]
    async fn test_t_call_scope_isolation() {
        // the t-set inside the called template does not leak back
        let templates = [
            ("main", "<t><t t-call=\"sub\"/><t t-out=\"leaked or 'absent'\"/></t>"),
            ("sub", "<t><t t-set=\"leaked\" t-value=\"True\"/></t>"),
        ];
        let html =
            render(v!("main"), Object::new(), loader(&templates), Object::new()).await.unwrap();
        assert_eq!(html.as_str(), Some("absent"));
    }

    #[tokio::test]
    async fn test_t_attf_and_t_att() {
        let html = render_str(
            "<t><a t-attf-href=\"/odoo?db={{ db }}\" t-att-data-db=\"db\" class=\"lnk\"/></t>",
            vals!({"db": "my db"}),
        )
        .await;
        // the static attributes come first (the `attrs` dict order); the
        // dynamic ones follow in the attribute storage order of the tree
        // (sxd keeps its own order where Python keeps document order)
        assert_eq!(html, "<a class=\"lnk\" data-db=\"my db\" href=\"/odoo?db=my db\"></a>");
    }

    #[tokio::test]
    async fn test_expression_evaluation_through_compile() {
        // `in`, `not`, `or` -- the compiled namespaced expressions
        let values =
            vals!({"databases": v!(["a", "b"]), "incompatible": v!(["b"]), "list_db": true});
        let html = render_str(
            "<t><t t-if=\"'b' in incompatible\">bad</t><t t-if=\"not list_db or databases\">ok</t></t>",
            values,
        )
        .await;
        assert_eq!(html, "badok");
    }

    #[tokio::test]
    async fn test_missing_names_are_none() {
        // values.get(name) semantics: a missing name is None, not a NameError
        let html = render_str("<t><t t-if=\"not unknown\">absent</t></t>", Object::new()).await;
        assert_eq!(html, "absent");
    }

    #[tokio::test]
    async fn test_xmlid_viewid_defaults() {
        // the def sets values['xmlid'] / values['viewid'] (None here: the mock
        // loader has no t-name and ref=None)
        let html = render_str(
            "<t><t t-out=\"xmlid or 'None'\"/><t t-out=\"viewid or 'None'\"/></t>",
            Object::new(),
        )
        .await;
        assert_eq!(html, "NoneNone");
    }

    #[tokio::test]
    async fn test_mock_forbidden_directives() {
        let err = render(
            v!("main"),
            Object::new(),
            loader(&[("main", "<t><span t-field=\"x.name\"/></t>")]),
            Object::new(),
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("Fields are not allowed"), "{err}");

        let err = render(
            v!("main"),
            Object::new(),
            loader(&[("main", "<t t-call-assets=\"web.assets_frontend\" t-css=\"false\"/>")]),
            Object::new(),
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("Assets are not allowed"), "{err}");

        let err = render(
            v!("main"),
            Object::new(),
            loader(&[("main", "<t><span t-out=\"1\" t-options-widget=\"'float'\"/></t>")]),
            Object::new(),
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("Widgets are not allowed"), "{err}");
    }

    #[test]
    fn test_infinite_recursion_guard() {
        let templates = [("main", "<t><t t-call=\"main\"/></t>")];
        // the guard stops at the Python `len(stack) > 50`; the ~50 nested
        // interpreter frames need a bigger stack than the harness thread
        let task = render(v!("main"), Object::new(), loader(&templates), Object::new());
        let result = std::thread::Builder::new()
            .stack_size(32 * 1024 * 1024)
            .spawn(move || {
                use std::future::Future;
                // the render future never yields (all steps are synchronous)
                let mut future = std::pin::pin!(task);
                let waker = std::task::Waker::noop();
                let mut cx = std::task::Context::from_waker(waker);
                match future.as_mut().poll(&mut cx) {
                    std::task::Poll::Ready(output) => Some(output),
                    std::task::Poll::Pending => None,
                }
            })
            .unwrap()
            .join()
            .unwrap();
        let err = match result {
            Some(Err(err)) => err,
            Some(Ok(_)) => panic!("the recursive render must fail"),
            None => panic!("the render future suspended (it must complete in one poll)"),
        };
        assert!(err.to_string().contains("Qweb template infinite recursion"), "{err}");
    }

    #[tokio::test]
    async fn test_unknown_directive_warns_and_renders() {
        // an unknown t-* attribute is skipped with a warning, like the compile
        let html = render_str("<t><t t-whatever=\"x\">ok</t></t>", vals!({"x": 1})).await;
        assert_eq!(html, "ok");
    }

    #[tokio::test]
    async fn test_render_missing_template_errors() {
        let err = render(v!("nope"), Object::new(), loader(&[("main", "<t/>")]), Object::new())
            .await
            .unwrap_err();
        assert!(err.to_string().contains("KeyError: 'nope'"), "{err}");
    }
}