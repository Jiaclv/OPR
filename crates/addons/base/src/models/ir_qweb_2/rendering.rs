//! Port of `odoo/addons/base/models/ir_qweb.py` lines 2819-2922 (unit
//! base-ir-qweb-2): the methods called by the compiled function at rendering
//! time -- `_debug_trace`, `_render_attributes`, `_post_processing_att`,
//! `_get_field` and `_get_widget`.
//!
//! `_render_attributes` and `_post_processing_att` are also called at compile
//! time (for the static nodes); they are registered on the model so the
//! addons overriding them (e.g. website) keep working through dynamic
//! dispatch. `_get_field`/`_get_widget` are invoked by the generated code of
//! the templates; `_get_widget` is registered (all its arguments marshal),
//! `_get_field` receives a recordset and stays a free function of this module.

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use odoo_tools::constants::SUPPORTED_DEBUGGER;

use super::{escape, has_malicious_scheme, unquote_plus, LOGGER, WHITESPACE_REGEX};

// ---------------------------------------------------------------------------
// methods called by the compiled function at rendering time.
// ---------------------------------------------------------------------------

/// `_debug_trace(self, debugger, values)`: method called at running time to
/// load debugger.
pub fn debug_trace(debugger: &str, values: &Object) -> OdooResult<()> {
    let _ = values;
    if debugger.is_empty() {
        todo!("TODO(port): ir_qweb.py:2822 `breakpoint()` -- the Python debugger hook has no Rust equivalent")
    } else if SUPPORTED_DEBUGGER.contains(&debugger) {
        odoo::netsvc::Logger::new(LOGGER).warning(
            "Using t-debug with an explicit debugger is deprecated since Odoo 17.0, \
             keep the value empty and configure the ``breakpoint`` builtin instead.",
        );
        todo!("TODO(port): ir_qweb.py:2831 __import__(debugger).set_trace() -- Python debugger invocation")
    } else {
        Err(OdooError::internal(format!("unsupported t-debug value: {debugger}")))
    }
}

/// `_render_attributes(self, tagName, atts)`: post-processes the ``attrs``
/// dictionary of an element into strings of HTML attributes to output.
///
/// Called at rendering time by the compiled templates.
///
/// :returns: generator of strings representing HTML attributes (collected
/// into a Vec, the way the callers consume it).
pub fn render_attributes(tag_name: &str, atts: Object) -> OdooResult<Vec<String>> {
    let mut out = Vec::new();
    // Use str(value) to change Markup into str and escape it, then use str
    // to avoid the escaping of the other html content.
    for (name, value) in post_processing_att(tag_name, atts)? {
        if value.is_truthy() || value.as_str().is_some() {
            out.push(format!(" {}=\"{}\"", escape(&name), escape(&value.to_string())));
        }
    }
    Ok(out)
}

/// `_post_processing_att(self, tagName, atts)`: method called at compile time
/// for the static node and called at runing time for the dynamic attributes.
///
/// This method may be overwrited to filter or modify the attributes (during
/// compilation for static node or after they compilation in the case of
/// dynamic elements).
///
/// @returns dict
pub fn post_processing_att(_tag_name: &str, mut atts: Object) -> OdooResult<Object> {
    // atts.pop('__is_static_node', False): the key is removed either way.
    let is_static_node = atts
        .shift_remove("__is_static_node")
        .map(|value| value.is_truthy())
        .unwrap_or(false);
    if is_static_node {
        return Ok(atts);
    }
    let href = match atts.get("href") {
        Some(value) if value.is_truthy() => value.to_string(),
        _ => String::new(),
    };
    let cleaned = WHITESPACE_REGEX
        .replace_all(&unquote_plus(&href), "")
        .into_owned();
    if has_malicious_scheme(&cleaned) {
        atts.insert("href".to_string(), Value::from(""));
    }
    Ok(atts)
}

/// The `field.type` of a `FieldDef`, as the Python field types are named.
fn field_type_name(ty: &odoo_orm::fields::FieldType) -> &'static str {
    use odoo_orm::fields::FieldType;
    match ty {
        FieldType::Id => "id",
        FieldType::Json => "json",
        FieldType::Boolean => "boolean",
        FieldType::Integer => "integer",
        FieldType::Float => "float",
        FieldType::Monetary => "monetary",
        FieldType::Char => "char",
        FieldType::Text => "text",
        FieldType::Html => "html",
        FieldType::Selection => "selection",
        FieldType::Date => "date",
        FieldType::Datetime => "datetime",
        FieldType::Many2one => "many2one",
        FieldType::Many2many => "many2many",
        FieldType::One2many => "one2many",
        FieldType::Many2oneReference => "many2one_reference",
        FieldType::Reference => "reference",
        FieldType::Properties => "properties",
        FieldType::PropertiesDefinition => "properties_definition",
        FieldType::Binary => "binary",
        FieldType::Image => "image",
    }
}

/// `_get_field(self, record, field_name, expression, tagName, field_options,
/// values)`: method called at compile time to return the field value.
///
/// :returns: tuple: dict (attributes), string or None (content), boolean
/// (force_display display the tag if the content and default_content are None).
pub async fn get_field(
    recs: &Records,
    record: &Records,
    field_name: &str,
    expression: &str,
    tag_name: &str,
    field_options: &mut Object,
    values: &Object,
) -> OdooResult<(Object, Value, bool)> {
    // field = record._fields[field_name]
    let class = record.env().registry().get_model(record.model_name())?;
    let field = class.get_field(field_name)?;
    let field_type = field_type_name(&field.ty);

    // adds generic field options
    field_options.insert("tagName".to_string(), Value::from(tag_name));
    field_options.insert("expression".to_string(), Value::from(expression));
    let type_value = match field_options.get("widget") {
        Some(widget) => widget.clone(),
        None => Value::from(field_type),
    };
    field_options.insert("type".to_string(), type_value.clone());
    let inherit_branding = if recs.env().context().get("inherit_branding").is_some() {
        recs.env().context().get("inherit_branding").cloned().unwrap_or(null)
    } else {
        // self.env.context.get('inherit_branding_auto') and record.has_access('write')
        let auto = recs
            .env()
            .context()
            .get("inherit_branding_auto")
            .map(Value::is_truthy)
            .unwrap_or(false);
        Value::from(auto && record.has_access("write").await?)
    };
    field_options.insert("inherit_branding".to_string(), inherit_branding.clone());
    // translate = self.env.context.get('edit_translations') and
    //             values.get('translatable') and field.translate
    let translate = recs
        .env()
        .context()
        .get("edit_translations")
        .map(Value::is_truthy)
        .unwrap_or(false)
        && values.get("translatable").map(Value::is_truthy).unwrap_or(false)
        && field.is_translated();
    field_options.insert("translate".to_string(), Value::from(translate));

    // field converter
    let type_str = type_value
        .as_str()
        .ok_or_else(|| OdooError::internal("the field type must be a string"))?
        .to_string();
    let model = format!("ir.qweb.field.{type_str}");
    let converter = if recs.env().contains_model(&model) { model } else { "ir.qweb.field".to_string() };

    // get content (the return values from fields are considered to be markup safe)
    let content = converter_record_to_html(&converter, record, field_name, field_options).await?;
    let attributes = converter_attributes(&converter, record, field_name, field_options, values).await?;

    Ok((attributes, content, inherit_branding.is_truthy() || translate))
}

/// `_get_widget(self, value, expression, tagName, field_options, values)`:
/// method called at compile time to return the widget value.
///
/// :returns: tuple: dict (attributes), string or None (content), boolean
/// (force_display display the tag if the content and default_content are None).
pub async fn get_widget(
    recs: &Records,
    value: &Value,
    expression: &str,
    tag_name: &str,
    field_options: &mut Object,
    _values: &Object,
) -> OdooResult<(Object, Value, Value)> {
    let widget = match field_options.get("widget") {
        Some(widget) => widget.clone(),
        // Python: field_options['widget'] -- a KeyError when absent.
        None => return Err(OdooError::internal("'widget'")),
    };
    field_options.insert("type".to_string(), widget.clone());
    field_options.insert("tagName".to_string(), Value::from(tag_name));
    field_options.insert("expression".to_string(), Value::from(expression));
    let inherit_branding = recs.env().context().get("inherit_branding").cloned().unwrap_or(null);
    field_options.insert("inherit_branding".to_string(), inherit_branding.clone());

    // field converter
    let widget_str = widget
        .as_str()
        .ok_or_else(|| OdooError::internal("the widget must be a string"))?
        .to_string();
    let model = format!("ir.qweb.field.{widget_str}");
    let converter = if recs.env().contains_model(&model) { model } else { "ir.qweb.field".to_string() };

    // get content (the return values from widget are considered to be markup safe)
    let ret = recs
        .model(&converter)
        .call("value_to_html", &[value.clone()], &vals!{"options": field_options.clone()})
        .await?;
    let content = ret_into_value(ret)?;
    let mut attributes = Object::new();
    attributes.insert("data-oe-type".to_string(), widget.clone());
    attributes.insert("data-oe-expression".to_string(), Value::from(expression));

    Ok((attributes, content, inherit_branding))
}

/// A `Ret` as a plain value (`None` for `Ret::None`).
pub fn ret_into_value(ret: Ret) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(null),
        Ret::Records(_) => Err(OdooError::internal("expected a value, got a recordset")),
    }
}

// ---------------------------------------------------------------------------
// unit-boundary seam: the converter models of ir_qweb_fields.py (unit
// base-ir-qweb-render). `Records` cannot travel through a dynamic call, so
// the calling convention of the converters for the `record` argument is set
// by that unit.
// ---------------------------------------------------------------------------

/// `converter.record_to_html(record, field_name, field_options)` (ir_qweb.py:2893).
#[allow(unused_variables)]
async fn converter_record_to_html(
    converter: &str,
    record: &Records,
    field_name: &str,
    field_options: &Object,
) -> OdooResult<Value> {
    todo!("TODO(port): ir_qweb.py:2893 uses ir.qweb.field.*.record_to_html (unit base-ir-qweb-render)")
}

/// `converter.attributes(record, field_name, field_options, values)` (ir_qweb.py:2894).
#[allow(unused_variables)]
async fn converter_attributes(
    converter: &str,
    record: &Records,
    field_name: &str,
    field_options: &Object,
    values: &Object,
) -> OdooResult<Object> {
    todo!("TODO(port): ir_qweb.py:2894 uses ir.qweb.field.*.attributes (unit base-ir-qweb-render)")
}

// ---------------------------------------------------------------------------
// the registered methods (dynamic dispatch)
// ---------------------------------------------------------------------------

method! {
    /// `_post_processing_att(self, tagName, atts)` (ir_qweb.py:2849).
    pub async fn post_processing_att_m(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = recs;
        let mut p = Params::new(args, kwargs);
        let tag_name: String = p.get("tagName", String::new())?;
        let atts: Object = p.get("atts", Object::new())?;
        p.done()?;
        Ok(Ret::Value(post_processing_att(&tag_name, atts)?.into()))
    }
}

method! {
    /// `_render_attributes(self, tagName, atts)` (ir_qweb.py:2835): the
    /// generator of the Python is collected into a list of strings.
    pub async fn render_attributes_m(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = recs;
        let mut p = Params::new(args, kwargs);
        let tag_name: String = p.get("tagName", String::new())?;
        let atts: Object = p.get("atts", Object::new())?;
        p.done()?;
        Ok(Ret::Value(render_attributes(&tag_name, atts)?.into()))
    }
}

method! {
    /// `_get_widget(self, value, expression, tagName, field_options, values)`
    /// (ir_qweb.py:2898): returns the `(attributes, content, inherit_branding)`
    /// tuple.
    pub async fn get_widget_m(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let value: Value = p.get("value", null)?;
        let expression: String = p.get("expression", String::new())?;
        let tag_name: String = p.get("tagName", String::new())?;
        let mut field_options: Object = p.get("field_options", Object::new())?;
        let values: Object = p.get("values", Object::new())?;
        p.done()?;
        let (attributes, content, inherit_branding) =
            get_widget(recs, &value, &expression, &tag_name, &mut field_options, &values).await?;
        Ok(Ret::Value(Value::Tuple(vec![attributes.into(), content, inherit_branding])))
    }
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use odoo_orm::environments::Environment;
    use odoo_orm::model_class::{MethodChain, ModelClass};
    use odoo_orm::records::Records;
    use odoo_orm::registry::Registry;

    use super::*;

    method! {
        /// A stand-in `ir.qweb.field.value_to_html(self, value, options)` for
        /// the tests of the calling convention.
        async fn value_to_html_stub(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let _ = recs;
            let mut p = Params::new(args, kwargs);
            let value: Value = p.get("value", null)?;
            let _options: Object = p.get("options", Object::new())?;
            p.done()?;
            Ok(Ret::Value(Value::from(format!("<span>{}</span>", value.to_string()))))
        }
    }

    /// A minimal `block_on` for the tests: the ported methods only await
    /// in-memory futures, so a poll loop with a no-op waker is enough (the
    /// unit crate has no async runtime dependency).
    fn block_on<F: std::future::Future>(fut: F) -> F::Output {
        let mut fut = Box::pin(fut);
        let waker = std::task::Waker::noop();
        let mut cx = std::task::Context::from_waker(waker);
        loop {
            match fut.as_mut().poll(&mut cx) {
                std::task::Poll::Ready(out) => return out,
                std::task::Poll::Pending => std::thread::yield_now(),
            }
        }
    }

    fn qweb_recs() -> Records {
        let mut registry = Registry::init("test_base_ir_qweb_2_rendering", Vec::new());
        if registry.get("ir.qweb").is_none() {
            registry.set_model(
                "ir.qweb",
                Arc::new(ModelClass::new("ir.qweb", ModelMeta::extending(&["ir.qweb"]))),
            );
        }
        if registry.get("ir.qweb.field").is_none() {
            let mut class = ModelClass::new("ir.qweb.field", ModelMeta::new("ir.qweb.field"));
            class.methods.insert(
                "value_to_html".to_string(),
                Arc::new(MethodChain::from_methods(vec![Method::new("value_to_html", value_to_html_stub)])),
            );
            registry.set_model("ir.qweb.field", Arc::new(class));
        }
        let env = Environment::detached(Arc::new(registry));
        env.model("ir.qweb")
    }

    #[test]
    fn test_post_processing_att_static_node() {
        // a static node's attributes are returned as they are, the marker
        // popped (it is popped whether or not it is truthy)
        let atts = vals!{"__is_static_node": true, "class": "a b"};
        let out = post_processing_att("div", atts).unwrap();
        assert_eq!(out.get("class").and_then(Value::as_str), Some("a b"));
        assert!(out.get("__is_static_node").is_none());

        // a falsy marker does not short-circuit the sanitization
        let atts = vals!{"__is_static_node": false, "href": "javascript:alert(1)"};
        let out = post_processing_att("a", atts).unwrap();
        assert_eq!(out.get("href").and_then(Value::as_str), Some(""));
    }

    #[test]
    fn test_post_processing_att_malicious_href() {
        // javascript: schemes are cleared...
        let atts = vals!{"href": "javascript:alert(1)"};
        let out = post_processing_att("a", atts).unwrap();
        assert_eq!(out.get("href").and_then(Value::as_str), Some(""));

        // ... unless they are a (window.)history.back() call
        let atts = vals!{"href": "javascript:history.back()"};
        let out = post_processing_att("a", atts).unwrap();
        assert_eq!(out.get("href").and_then(Value::as_str), Some("javascript:history.back()"));

        let atts = vals!{"href": "javascript:window.history.back()"};
        let out = post_processing_att("a", atts).unwrap();
        assert_eq!(
            out.get("href").and_then(Value::as_str),
            Some("javascript:window.history.back()")
        );

        // the check runs on the percent-decoded href with the whitespace
        // removed
        let atts = vals!{"href": "jav%61script%3Aalert(1)"};
        let out = post_processing_att("a", atts).unwrap();
        assert_eq!(out.get("href").and_then(Value::as_str), Some(""));

        let atts = vals!{"href": "jav\nascript:alert(1)"};
        let out = post_processing_att("a", atts).unwrap();
        assert_eq!(out.get("href").and_then(Value::as_str), Some(""));

        // no href, nothing to do
        let atts = vals!{"class": "a"};
        let out = post_processing_att("a", atts).unwrap();
        assert_eq!(out.get("class").and_then(Value::as_str), Some("a"));
        assert!(out.get("href").is_none());
    }

    #[test]
    fn test_render_attributes() {
        // the attributes are escaped, falsy non-str values are skipped, an
        // empty string is rendered
        let atts = vals!{
            "class": "a<b",
            "data-x": "1&2",
            "media": null,
            "crossorigin": "",
        };
        assert_eq!(
            render_attributes("div", atts).unwrap(),
            vec![" class=\"a&lt;b\"", " data-x=\"1&amp;2\"", " crossorigin=\"\""]
        );

        // the href sanitization applies too
        let atts = vals!{"href": "javascript:doEvil()"};
        assert_eq!(render_attributes("a", atts).unwrap(), vec![" href=\"\""]);
    }

    #[test]
    fn test_debug_trace_unsupported_debugger() {
        let err = debug_trace("nosuchdbg", &Object::new()).unwrap_err();
        assert_eq!(err.to_string(), "unsupported t-debug value: nosuchdbg");

        // the supported values stop at the debugger-invocation todo
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            debug_trace("pdb", &Object::new())
        }));
        assert!(result.is_err(), "the Python debugger invocation is a todo");
    }

    #[test]
    fn test_get_widget_calls_the_converter() {
        let recs = qweb_recs();
        let mut field_options = vals!{"widget": "integer"};
        let (attributes, content, inherit_branding) = block_on(get_widget(
            &recs,
            &v!(42),
            "int(expr)",
            "span",
            &mut field_options,
            &Object::new(),
        ))
        .unwrap();
        // the generic options were added, the type comes from the widget
        assert_eq!(field_options.get("type").and_then(Value::as_str), Some("integer"));
        assert_eq!(field_options.get("tagName").and_then(Value::as_str), Some("span"));
        assert_eq!(field_options.get("expression").and_then(Value::as_str), Some("int(expr)"));
        assert_eq!(field_options.get("inherit_branding").map(Value::is_truthy), Some(false));
        // the attributes and the content of the converter
        assert_eq!(attributes.get("data-oe-type").and_then(Value::as_str), Some("integer"));
        assert_eq!(attributes.get("data-oe-expression").and_then(Value::as_str), Some("int(expr)"));
        assert_eq!(content.as_str(), Some("<span>42</span>"));
        assert!(inherit_branding.is_null());
    }

    #[test]
    fn test_get_field_unknown_field_errors_cleanly() {
        // `record._fields[field_name]` -- a KeyError in Python, an internal
        // error here, raised before the converter seam.
        let mut registry = Registry::init("test_base_ir_qweb_2_get_field", Vec::new());
        if registry.get("ir.qweb").is_none() {
            registry.set_model(
                "ir.qweb",
                Arc::new(ModelClass::new("ir.qweb", ModelMeta::extending(&["ir.qweb"]))),
            );
        }
        let mut class = ModelClass::new("res.test", ModelMeta::new("res.test"));
        class.fields.insert("name".into(), odoo_orm::fields::FieldDef::char("name").string("Name"));
        registry.set_model("res.test", Arc::new(class));
        let env = Environment::detached(Arc::new(registry));
        let recs = env.model("ir.qweb");
        let record = env.model("res.test").browse(());

        let mut field_options = Object::new();
        let err = block_on(get_field(
            &recs,
            &record,
            "nope",
            "record.nope",
            "span",
            &mut field_options,
            &Object::new(),
        ));
        assert!(err.is_err(), "an unknown field is an error");
    }
}
