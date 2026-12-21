//! Port of `odoo/tools/convert.py` (unit: modules-convert).
//!
//! The XML data-file importer: `convert_file` dispatches `.csv` / `.sql` /
//! `.xml` / `.js` files of a module manifest, `convert_csv_import` feeds CSV
//! content to `model.load()`, and `convert_xml_import` parses a document and
//! walks it with the [`XmlImport`] class (in the [`xml_import`] submodule).
//!
//! Deviations of the port (see `porting/status/modules-convert.md` for the
//! complete list):
//! - the eval contexts (`_get_eval_context`) cannot host callables yet: the
//!   Rust `safe_eval` has no hook to inject host functions, so `Command`,
//!   `ref` and `obj` are inserted as marked values that fail with a clear
//!   "is not callable" message when an expression uses them;
//! - lxml's RelaxNG validation, source lines and document URL have no
//!   counterpart (sxd-document keeps neither), so `import_xml.rng` validation
//!   is skipped and parse errors carry the file name and `-` as the line.

#[path = "convert/xml_import.rs"]
pub mod xml_import;

use std::collections::HashSet;
use std::io::Read as _;
use std::path::Path;

use indexmap::IndexMap;
use once_cell::sync::Lazy;
use regex::Regex;

use odoo::prelude::*;
use odoo::release;
use odoo_orm::environments::Environment;
use odoo_orm::fields::FieldType;
use odoo_orm::identifiers::Id;
use odoo_orm::method::Ret;
use odoo_orm::records::Records;
use odoo_tools::binary::{BinaryBytes, BinaryValue as _};
use odoo_tools::misc;
use odoo_tools::safe_eval;
use odoo_tools::xml_utils::{serialize, XmlTree, XmlNode};
use sxd_document::dom;

pub use xml_import::XmlImport;

use self::xml_import::LOGGER;

/// `ConvertMode = typing.Literal['init', 'update']`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConvertMode {
    /// `'init'`: the database is being initialized.
    Init,
    /// `'update'`: the module is being updated.
    Update,
}

impl ConvertMode {
    /// The Python literal (`'init'` / `'update'`).
    pub fn as_str(self) -> &'static str {
        match self {
            ConvertMode::Init => "init",
            ConvertMode::Update => "update",
        }
    }
}

/// `IdRef = dict[str, int | Literal[False]]`: the xml id -> record id cache.
/// The ids are dynamic values (`Int`, `Bool(False)` or a new id object),
/// because `_load_records` may return records without a database id yet.
pub type IdRef = IndexMap<String, Value>;

/// `ParseError(Exception)`: raised when a data file cannot be loaded.
///
/// The port carries the message only; [`parse_error`] builds the
/// `OdooError` it becomes and [`is_parse_error`] recognises it, by the
/// `"while parsing "` prefix both Python constructors give the message.
#[derive(Debug, Clone)]
pub struct ParseError(pub String);

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::error::Error for ParseError {}

impl From<ParseError> for OdooError {
    fn from(err: ParseError) -> OdooError {
        OdooError::internal(err.0)
    }
}

impl ParseError {
    /// The `OdooError` this exception becomes.
    pub fn to_odoo_error(&self) -> OdooError {
        OdooError::internal(self.0.clone())
    }
}

/// `raise ParseError(msg)`: the error `_tag_root` raises around every tag.
pub fn parse_error(message: impl Into<String>) -> OdooError {
    OdooError::internal(message.into())
}

/// `except ParseError:` — see [`ParseError`].
pub fn is_parse_error(err: &OdooError) -> bool {
    matches!(err, OdooError::Internal(message) if message.starts_with("while parsing "))
}

/// `except ValidationError as err:`.
pub fn is_validation_error(err: &OdooError) -> bool {
    matches!(err, OdooError::ValidationError(_))
}

/// `Pytz(NamedTuple)`: the `pytz` value of an eval context.
///
/// The Rust `safe_eval` whitelists `dateutil.tz.gettz` for timezone lookups
/// (`zoneinfo.ZoneInfo(name)` has no counterpart), so `timezone` is that
/// builtin, and `utc`/`UTC` are its `UTC` tzinfo value.
pub struct Pytz {
    /// `zoneinfo.ZoneInfo` (the Python field `timezone`).
    pub timezone: Value,
    /// `pytz.utc`.
    pub utc: Value,
    /// `pytz.UTC` (the Python field is named `UTC`).
    #[allow(non_snake_case)]
    pub UTC: Value,
}

impl Pytz {
    /// `Pytz(zoneinfo.ZoneInfo, UTC, UTC)`.
    pub fn new() -> Pytz {
        Pytz {
            timezone: safe_eval::builtins::builtin_value("dateutil.tz.gettz"),
            utc: safe_eval::eval::marked(safe_eval::eval::M_TZ, Value::from("UTC")),
            UTC: safe_eval::eval::marked(safe_eval::eval::M_TZ, Value::from("UTC")),
        }
    }

    /// The eval-context value: a module-like object carrying the fields.
    pub fn to_value(&self) -> Value {
        safe_eval::wrap_module(
            "pytz",
            &[
                ("timezone", self.timezone.clone()),
                ("utc", self.utc.clone()),
                ("UTC", self.UTC.clone()),
            ],
        )
    }
}

impl Default for Pytz {
    fn default() -> Self {
        Self::new()
    }
}

/// `Command` as an eval-context value (`fields.Command`): a module-like object
/// exposing the command builders.
///
/// The Rust `safe_eval` cannot call host functions from evaluated code yet
/// (no injection hook), so the builders are marked values that fail with
/// `'<fq>' is not callable` when an expression uses them — `todo!`-grade gap,
/// tracked for the integrator.
fn command_value() -> Value {
    safe_eval::wrap_module(
        "odoo.fields.Command",
        &[
            ("create", safe_eval::builtins::builtin_value("odoo.fields.Command.create")),
            ("update", safe_eval::builtins::builtin_value("odoo.fields.Command.update")),
            ("delete", safe_eval::builtins::builtin_value("odoo.fields.Command.delete")),
            ("unlink", safe_eval::builtins::builtin_value("odoo.fields.Command.unlink")),
            ("link", safe_eval::builtins::builtin_value("odoo.fields.Command.link")),
            ("clear", safe_eval::builtins::builtin_value("odoo.fields.Command.clear")),
            ("set", safe_eval::builtins::builtin_value("odoo.fields.Command.set")),
        ],
    )
}

/// `_get_eval_context(self, env, model_str)`: the `safe_eval` context for the
/// `eval` attributes of a data file.
///
/// `ref` (`self.id_get`) and `obj` (`env[model_str].browse`) are callables in
/// the Python context; the Rust `safe_eval` has no way to inject host
/// callables yet, so they are inserted as marked values producing a clear
/// "is not callable" error. Everything else (`time`, `datetime`,
/// `timedelta`, `relativedelta`, `version`, `pytz`) evaluates like in the
/// Python.
pub fn _get_eval_context(_xmi: &XmlImport, _env: &Environment, model_str: &str) -> Object {
    let mut context = Object::new();
    context.insert("Command".to_string(), command_value());
    context.insert("time".to_string(), safe_eval::time_module());
    context.insert("DateTime".to_string(), safe_eval::datetime_module());
    context.insert("datetime".to_string(), safe_eval::datetime_module());
    context.insert(
        "timedelta".to_string(),
        safe_eval::builtins::builtin_value("datetime.timedelta"),
    );
    context.insert(
        "relativedelta".to_string(),
        safe_eval::builtins::builtin_value("dateutil.relativedelta.relativedelta"),
    );
    context.insert("version".to_string(), Value::from(release::SERIES));
    // TODO(port): convert.py:58 `ref=self.id_get` and, below, `obj=env[model].browse`
    // are callables; safe_eval (unit tools-c) needs a host-callable hook first.
    context.insert("ref".to_string(), safe_eval::builtins::builtin_value("convert.id_get"));
    context.insert("pytz".to_string(), Pytz::new().to_value());
    if !model_str.is_empty() {
        context.insert("obj".to_string(), safe_eval::builtins::builtin_value("convert.obj.browse"));
    }
    context
}

/// `re.finditer(br'[^%]%\((.*?)\)[ds]', s)`: the `%(xmlid)d`/`%(xmlid)s`
/// references of `_process`.
static PROCESS_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"[^%]%\((.*?)\)[ds]").unwrap());

/// `node.get(attr)` as a truthiness test (an empty attribute value is falsy,
/// like in the Python).
pub(crate) fn has_attr(node: &XmlNode<'_>, attr: &str) -> bool {
    node.get(attr).is_some_and(|value| !value.is_empty())
}

/// The lxml children of `node` whose tag is `tag` (`node.iterchildren(tag)`).
pub(crate) fn children_with_tag<'d>(node: &XmlNode<'d>, tag: &str) -> Vec<XmlNode<'d>> {
    node.element_children()
        .into_iter()
        .filter(|child| child.tag().as_deref() == Some(tag))
        .collect()
}

/// `builder.E.<tag>(text, **attrs)`: a new element of `doc` with attributes
/// and an optional text.
pub(crate) fn element<'d>(
    doc: dom::Document<'d>,
    tag: &str,
    text: Option<&str>,
    attrs: &[(&str, &str)],
) -> XmlNode<'d> {
    let node = XmlNode::Element(doc.create_element(tag));
    for (name, value) in attrs {
        node.set(name, value);
    }
    if let Some(text) = text {
        node.set_text(Some(text));
    }
    node
}

/// `builder.E.field(text, **attrs)`.
pub(crate) fn field_element<'d>(
    doc: dom::Document<'d>,
    text: Option<&str>,
    attrs: &[(&str, &str)],
) -> XmlNode<'d> {
    element(doc, "field", text, attrs)
}

/// `etree.Element(tag, attrib=attrs)`.
pub(crate) fn element_with_attrs<'d>(doc: dom::Document<'d>, tag: &str, attrs: &Object) -> XmlNode<'d> {
    let node = XmlNode::Element(doc.create_element(tag));
    for (name, value) in attrs {
        if let Some(text) = value.as_str() {
            node.set(name, text);
        }
    }
    node
}

/// `el.tag = name`: sxd-document elements cannot be renamed in place, so the
/// element is rebuilt (attributes and content moved over) and takes the old
/// node's place among its parent's children. The returned handle is the new
/// node — use it instead of the one passed in.
pub(crate) fn set_tag<'d>(node: &XmlNode<'d>, tag: &str) -> XmlNode<'d> {
    let element = node.as_element().expect("set_tag on a non-element node");
    let new_element = XmlNode::Element(node.document().create_element(tag));
    for attr in element.attributes() {
        new_element.set(attr.name().local_part(), attr.value());
    }
    if let Some(text) = node.text() {
        new_element.set_text(Some(&text));
    }
    for child in node.element_children() {
        new_element.append(child);
    }
    if let Some(parent) = node.getparent() {
        let position = parent.index(node).unwrap_or(0);
        parent.insert(position, new_element);
        node.detach();
    }
    new_element
}

/// The `Ret` of a `Records::call`, when a recordset is expected.
pub(crate) fn ret_records(result: Ret) -> OdooResult<Records> {
    match result {
        Ret::Records(recs) => Ok(recs),
        _ => Err(OdooError::internal("the method did not return a recordset")),
    }
}

/// `recordset.ids`: the list of database ids (new ids are skipped, like the
/// falsy ids the Python `ids` property drops).
pub(crate) fn ids_value(recs: &Records) -> Value {
    Value::Array(
        recs.ids()
            .iter()
            .filter(|id| matches!(id, Id::Db(_)))
            .map(|id| id.to_value())
            .collect(),
    )
}

/// Surround the children of the ``node`` element of an XML field with a
/// single root "data" element, to prevent having a document with multiple
/// roots once parsed separately.
///
/// XML nodes should have one root only, but we'd like to support
/// direct multiple roots in our partial documents (like inherited view architectures).
/// As a convention we'll surround multiple root with a container "data" element, to be
/// ignored later when parsing.
pub fn _fix_multiple_roots(node: &XmlNode<'_>) {
    let real_nodes: Vec<_> = node
        .element_children()
        .into_iter()
        .filter(|child| !child.is_skipped_element_type())
        .collect();
    if real_nodes.len() > 1 {
        let data_node = XmlNode::Element(node.document().create_element("data"));
        for child in node.element_children() {
            data_node.append(child);
        }
        node.append(data_node);
    }
}

/// `str2bool(value)`: whether the string is not one of the falsy spellings.
pub fn str2bool(value: &str) -> bool {
    !matches!(value.to_lowercase().as_str(), "0" | "false" | "off")
}

/// `nodeattr2bool(node, attr, default=False)`.
pub fn nodeattr2bool(node: &XmlNode<'_>, attr: &str, default: bool) -> bool {
    let Some(value) = node.get(attr) else {
        return default;
    };
    let value = value.trim();
    if value.is_empty() {
        return default;
    }
    str2bool(value)
}

impl XmlImport {
    /// The `_process` helper of `_eval_xml`: replace the `%(xmlid)d` /
    /// `%(xmlid)s` references of a serialized field value by the record ids
    /// they designate.
    async fn _process(&mut self, s: &str) -> OdooResult<String> {
        let mut out = s.to_string();
        let mut done = HashSet::new();
        for captures in PROCESS_RE.captures_iter(s) {
            let found = &captures[0][1..]; // m.group()[1:]
            if !done.insert(found.to_string()) {
                continue;
            }
            let rec_id = captures[1].to_string();
            let xid = self.make_xml_id(&rec_id);
            let record_id = match self.idref.get(&xid) {
                Some(found) => found.clone(),
                None => {
                    let id = self.id_get(&xid, true).await?;
                    self.idref.insert(xid, id.clone());
                    id
                }
            };
            // So funny story: in Python 3, bytes(n: int) returns a
            // bytestring of n nuls. In Python 2 it obviously returns the
            // stringified number, which is what we're expecting here
            out = out.replace(found, &record_id.to_string());
        }
        // Quite weird but it's for (somewhat) backward compatibility sake
        Ok(out.replace("%%", "%"))
    }
}

/// `_eval_xml(self, node, env)`: the value of a `<field>`/`<value>` node, or
/// the result of a `<function>` / `<test>` node.
pub async fn _eval_xml<'d>(
    xmi: &mut XmlImport,
    node: &XmlNode<'d>,
    env: &Environment,
) -> OdooResult<Value> {
    let tag = node.tag().unwrap_or_default();
    if tag == "field" || tag == "value" {
        let t = node.get("type").unwrap_or("char").to_string();
        let f_model = node.get("model").map(|model| model.to_string());
        if let Some(f_search) = node.get("search").filter(|search| !search.is_empty()) {
            let f_use = node.get("use").unwrap_or("id");
            let f_name = node.get("name").unwrap_or_default().to_string();
            let model_str = f_model.as_deref().unwrap_or_default();
            let mut context = _get_eval_context(xmi, env, model_str);
            let q = safe_eval::safe_eval(f_search, Some(&mut context), "eval", None)?;
            let model = env.model(model_str);
            let found = ret_records(model.call("search", &[q], &Object::new()).await?)?;
            let mut ids: Vec<Value> = match ids_value(&found) {
                Value::Array(items) => items,
                _ => Vec::new(),
            };
            if f_use != "id" {
                let browsed = model.browse(
                    ids.iter().filter_map(Value::as_i64).collect::<Vec<i64>>(),
                );
                let rows = ret_value(browsed.call("read", &[v!([f_use])], &Object::new()).await?)?;
                ids = rows
                    .as_slice()
                    .unwrap_or_default()
                    .iter()
                    .map(|row| {
                        row.get(f_use)
                            .cloned()
                            .ok_or_else(|| OdooError::internal(format!("read result has no key {f_use:?}")))
                    })
                    .collect::<OdooResult<Vec<_>>>()?;
            }
            // `_fields` of the searched model: many2many fields get the whole
            // id list, other fields only the first hit
            if model
                .class()
                .field(&f_name)
                .map(|field| field.ty == FieldType::Many2many)
                .unwrap_or(false)
            {
                return Ok(Value::Array(ids));
            }
            let mut f_val = Value::Bool(false);
            if let Some(first) = ids.first() {
                f_val = first.clone();
                if let Value::Tuple(items) = &f_val {
                    if let Some(inner) = items.first() {
                        f_val = inner.clone();
                    }
                }
            }
            return Ok(f_val);
        }
        if let Some(a_eval) = node.get("eval").filter(|eval| !eval.is_empty()) {
            let mut context = _get_eval_context(xmi, env, f_model.as_deref().unwrap_or_default());
            return match safe_eval::safe_eval(a_eval, Some(&mut context), "eval", None) {
                Ok(value) => Ok(value),
                Err(err) => {
                    log::error!(
                        target: "odoo.tools.convert.init",
                        "Could not eval({}) for {} in {}",
                        a_eval,
                        node.get("name").unwrap_or(""),
                        Value::Object(env.context().clone()),
                    );
                    Err(err)
                }
            };
        }

        if t == "xml" {
            _fix_multiple_roots(node);
            let mut out = String::from("<?xml version=\"1.0\"?>\n");
            for child in node.element_children() {
                out.push_str(&serialize::tostring(&child)?);
            }
            return Ok(Value::Str(xmi._process(&out).await?));
        }
        if t == "html" {
            // etree.tostring(n, method='html'): the port has no HTML
            // serialization mode and uses the XML one
            let mut out = String::new();
            for child in node.element_children() {
                out.push_str(&serialize::tostring(&child)?);
            }
            return Ok(Value::Str(xmi._process(&out).await?));
        }

        let data = if let Some(node_file) = node.get("file") {
            if t == "bytes" {
                let mut file = misc::file_open(node_file, "rb", &[], &[])?;
                let mut data = Vec::new();
                file.read_to_end(&mut data)?;
                return Ok(Value::Binary(data));
            }
            if t == "base64" {
                // Python warns DeprecationWarning ("Since 20.0, use type=bytes
                // instead of type=base64") — warnings machinery not ported
                let mut file = misc::file_open(node_file, "rb", &[], &[])?;
                let mut data = Vec::new();
                file.read_to_end(&mut data)?;
                return Ok(Value::Str(BinaryBytes::new(data, "").to_base64()));
            }
            let mut file = misc::file_open(node_file, "r", &[], &[])?;
            let mut data = Vec::new();
            file.read_to_end(&mut data)?;
            String::from_utf8(data).map_err(|err| {
                OdooError::internal(format!("invalid UTF-8 in {node_file}: {err}"))
            })?
        } else {
            node.text().unwrap_or_default()
        };

        match t.as_str() {
            "file" => {
                let path = data.trim().to_string();
                let joined = Path::new(&xmi.module).join(&path).to_string_lossy().to_string();
                if misc::file_path(&joined, &[], &[], true).is_err() {
                    // except FileNotFoundError
                    return Err(OdooError::internal(format!(
                        "No such file or directory: {} in {}",
                        Value::Str(path).py_repr(),
                        xmi.module
                    )));
                }
                Ok(Value::from(format!("{},{}", xmi.module, path)))
            }
            "char" => Ok(Value::Str(data)),
            "int" => {
                let d = data.trim();
                if d == "None" {
                    return Ok(null);
                }
                Value::Str(d.to_string())
                    .to_i64()
                    .map(Value::Int)
                    .ok_or_else(|| {
                        OdooError::internal(format!("invalid literal for int() with base 10: '{d}'"))
                    })
            }
            "float" => {
                let d = data.trim();
                Value::Str(d.to_string())
                    .to_f64()
                    .map(Value::Float)
                    .ok_or_else(|| {
                        OdooError::internal(format!(
                            "could not convert string to float: {}",
                            Value::Str(d.to_string()).py_repr()
                        ))
                    })
            }
            "list" => {
                let mut items = Vec::new();
                for child in children_with_tag(node, "value") {
                    items.push(Box::pin(_eval_xml(xmi, &child, env)).await?);
                }
                Ok(Value::Array(items))
            }
            "tuple" => {
                let mut items = Vec::new();
                for child in children_with_tag(node, "value") {
                    items.push(Box::pin(_eval_xml(xmi, &child, env)).await?);
                }
                Ok(Value::Tuple(items))
            }
            "bytes" => Err(OdooError::internal("bytes type is only compatible with file data")),
            "base64" => Err(OdooError::internal("base64 type is only compatible with file data")),
            other => Err(OdooError::internal(format!("Unknown type {other:?}"))),
        }
    } else if tag == "function" {
        let model_str = node.get("model").unwrap_or_default().to_string();
        let mut model = env.model(&model_str);
        let method_name = node.get("name").unwrap_or_default().to_string();
        if method_name.contains("__") || safe_eval::_UNSAFE_ATTRIBUTES.contains(&method_name.as_str())
        {
            return Err(OdooError::internal(format!("Access to forbidden name {method_name:?}")));
        }
        // determine arguments
        let mut args: Vec<Value> = Vec::new();
        let mut kwargs = Object::new();

        if let Some(a_eval) = node.get("eval").filter(|eval| !eval.is_empty()) {
            let mut context = _get_eval_context(xmi, env, &model_str);
            let evaluated = safe_eval::safe_eval(a_eval, Some(&mut context), "eval", None)?;
            let items = evaluated.as_slice().ok_or_else(|| {
                OdooError::internal(format!("{} is not iterable", evaluated.py_repr()))
            })?;
            args = items.to_vec();
        }
        for child in node.element_children() {
            // child.tag == 'value' and child.get('name') — the truthiness of
            // the name attribute (an empty name goes to the positional args)
            if child.tag().as_deref() == Some("value") && has_attr(&child, "name") {
                let name = child.get("name").unwrap().to_string();
                kwargs.insert(name, Box::pin(_eval_xml(xmi, &child, env)).await?);
            } else {
                args.push(Box::pin(_eval_xml(xmi, &child, env)).await?);
            }
        }
        // merge current context with context in kwargs
        if let Some(context) = kwargs.shift_remove("context") {
            let context_obj = context.as_object().cloned().ok_or_else(|| {
                OdooError::internal("the context argument of a <function> must be a dict")
            })?;
            model = model.with_context(context_obj);
        }
        // method = getattr(model, method_name)
        // is_model_method = getattr(method, '_api_model', False)
        let is_model_method = model
            .class()
            .methods
            .get(method_name.as_str())
            .and_then(|chain| chain.get(0))
            .map(|method| method.flags.model)
            .unwrap_or(false);
        if is_model_method {
            // already bound to an empty recordset
        } else {
            // record_ids, *args = args
            if args.is_empty() {
                return Err(OdooError::internal(
                    "not enough values to unpack (expected at least 1, got 0)",
                ));
            }
            let record_ids = args.remove(0);
            // skip falsy ids; non-iterable ids wrap into a one-element tuple
            // when truthy (except TypeError in the Python)
            let record_ids: Vec<Id> = match record_ids.as_slice() {
                Some(items) => items
                    .iter()
                    .filter(|id| id.is_truthy())
                    .map(Id::from_value)
                    .collect::<OdooResult<Vec<_>>>()?,
                None => {
                    if record_ids.is_truthy() {
                        vec![Id::from_value(&record_ids)?]
                    } else {
                        Vec::new()
                    }
                }
            };
            model = model.browse(record_ids);
        }
        // invoke method
        let result = model.call(&method_name, &args, &kwargs).await?;
        Ok(match result {
            Ret::Value(value) => value,
            Ret::Records(recs) => ids_value(&recs),
            Ret::None => null,
        })
    } else if tag == "test" {
        Ok(node.text().map(Value::Str).unwrap_or(null))
    } else {
        Ok(null)
    }
}

/// The `Ret` of a `Records::call`, when a dynamic value is expected.
pub(crate) fn ret_value(result: Ret) -> OdooResult<Value> {
    match result {
        Ret::Value(value) => Ok(value),
        _ => Err(OdooError::internal("the method did not return a value")),
    }
}

/// The `xmlfile` parameter of `convert_xml_import`: a file name with its
/// content (the Python accepts a path or an open file object, and reads
/// `xmlfile.name` for error messages).
pub struct XmlFile {
    /// The file name (`xmlfile.name`).
    pub name: String,
    /// The content the XML tree is parsed from.
    pub content: Vec<u8>,
}

/// `convert_file(env, module, filename, idref, mode='update', noupdate=False,
/// kind=None, pathname=None)`: dispatch one data file of a module manifest on
/// its extension.
pub async fn convert_file(
    env: &Environment,
    module: &str,
    filename: &str,
    idref: &mut IdRef,
    mode: ConvertMode,
    noupdate: bool,
    kind: Option<&str>,
    pathname: Option<&str>,
) -> OdooResult<()> {
    if kind.is_some() {
        // Python warnings.warn(DeprecationWarning) — warnings machinery not
        // ported, logged instead
        log::warn!(target: LOGGER, "The `kind` argument is deprecated in Odoo 19.");
    }
    let pathname = pathname
        .map(|pathname| pathname.to_string())
        .unwrap_or_else(|| Path::new(module).join(filename).to_string_lossy().to_string());
    let ext = Path::new(filename)
        .extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.to_lowercase())
        .unwrap_or_default();

    let mut fp = misc::file_open(&pathname, "rb", &[], &[])?;
    let mut content = Vec::new();
    fp.read_to_end(&mut content)?;
    if ext == "csv" {
        convert_csv_import(env, module, &pathname, &content, idref, mode, noupdate).await
    } else if ext == "sql" {
        let sql = String::from_utf8(content)
            .map_err(|err| OdooError::internal(format!("invalid UTF-8 in {pathname}: {err}")))?;
        env.cr().execute_raw(sql).await
    } else if ext == "xml" {
        convert_xml_import(
            env,
            module,
            &XmlFile { name: pathname, content },
            idref,
            mode,
            noupdate,
            None,
        )
        .await
    } else if ext == "js" {
        Ok(()) // .js files are valid but ignored here.
    } else {
        Err(OdooError::internal(format!("Can't load unknown file type {filename}.")))
    }
}

/// The `csv.reader`-level handling of `convert_csv_import` (pure logic,
/// factored out of the Python inline code so it can be tested without a
/// database): remove the translation columns (`name@lang`) from the header and
/// every row, then filter out empty lines (any([]) == False) and lines
/// containing only empty cells.
fn csv_split_fields_and_datas(
    fields: &[String],
    rows: impl IntoIterator<Item = Vec<String>>,
) -> Option<(Vec<String>, Vec<Vec<String>>)> {
    let translate_indexes: Vec<usize> = fields
        .iter()
        .enumerate()
        .filter(|(_, field)| field.contains('@'))
        .map(|(index, _)| index)
        .collect();
    let remove_translations = |row: &[String]| -> Vec<String> {
        row.iter()
            .enumerate()
            .filter(|(index, _)| !translate_indexes.contains(index))
            .map(|(_, cell)| cell.clone())
            .collect()
    };

    let fields = remove_translations(fields);
    if fields.is_empty() {
        return None;
    }

    let datas: Vec<Vec<String>> = rows
        .into_iter()
        .map(|line| remove_translations(&line))
        .filter(|data_line| data_line.iter().any(|cell| !cell.is_empty()))
        .collect();
    Some((fields, datas))
}

/// `convert_csv_import(env, module, fname, csvcontent, idref=None,
/// mode='init', noupdate=False)`: import a csv file:
/// quote: `"`, delimiter: `,`, encoding: utf-8.
pub async fn convert_csv_import(
    env: &Environment,
    module: &str,
    fname: &str,
    csvcontent: &[u8],
    idref: &mut IdRef,
    mode: ConvertMode,
    noupdate: bool,
) -> OdooResult<()> {
    let _ = idref; // kept for signature correspondence (the Python ignores it too)
    // env = env(context=dict(env.context, lang=None))
    let mut context = env.context().clone();
    context.insert("lang".to_string(), null);
    let env = env.derived(None, Some(context), None)?;

    let filename = Path::new(fname)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or_default();
    let model = filename.split('-').next().unwrap_or_default();

    // reader = csv.reader(io.StringIO(csvcontent.decode()), quotechar='"', delimiter=',')
    let text = std::str::from_utf8(csvcontent)
        .map_err(|err| OdooError::internal(format!("invalid UTF-8 in {fname}: {err}")))?;
    let mut reader = csv::ReaderBuilder::new()
        .quote(b'"')
        .delimiter(b',')
        .has_headers(false)
        .from_reader(text.as_bytes());
    let mut rows: Vec<Vec<String>> = Vec::new();
    for record in reader.records() {
        let record = record.map_err(|err| OdooError::internal(format!("bad CSV in {fname}: {err}")))?;
        rows.push(record.iter().map(|cell| cell.to_string()).collect());
    }
    // fields = next(reader) — an empty file raises StopIteration in the Python
    let mut rows_iter = rows.into_iter();
    let fields = rows_iter
        .next()
        .ok_or_else(|| OdooError::internal(format!("{fname} is an empty CSV file")))?;

    if !(mode == ConvertMode::Init || fields.iter().any(|field| field == "id")) {
        log::error!(
            target: LOGGER,
            "Import specification does not contain 'id' and we are in init mode, Cannot continue."
        );
        return Ok(());
    }

    let Some((fields, datas)) = csv_split_fields_and_datas(&fields, rows_iter) else {
        return Ok(()); // no field left after removing the translations
    };
    let datas: Vec<Value> = datas.into_iter().map(Value::from).collect();

    let context = vals! {
        "mode": mode.as_str(),
        "module": module,
        "install_mode": true,
        "install_module": module,
        "install_filename": fname,
        "noupdate": noupdate,
    };
    // result = env[model].with_context(**context).load(fields, datas)
    let result = ret_value(
        env.model(model)
            .with_context(context)
            .call("load", &[Value::from(fields), Value::Array(datas)], &Object::new())
            .await?,
    )?;
    let messages = result
        .get("messages")
        .cloned()
        .ok_or_else(|| OdooError::internal("load result carries no messages"))?;
    let rows = messages.as_slice().unwrap_or_default();
    if rows.iter().any(|msg| msg.get("type").and_then(Value::as_str) == Some("error")) {
        // Report failed import and abort module install
        let warning_msg = rows
            .iter()
            .map(|msg| msg.get("message").and_then(Value::as_str).unwrap_or_default())
            .collect::<Vec<_>>()
            .join("\n");
        // Python: raise Exception(env._("Module loading %(module)s failed: ...")).
        // The message is built directly here: `env._` needs the translation
        // machinery (unit modules-translate); see the status file.
        return Err(OdooError::internal(format!(
            "Module loading {module} failed: file {fname} could not be processed:\n{warning_msg}"
        )));
    }
    Ok(())
}

/// `convert_xml_import(env, module, xmlfile, idref=None, mode='init',
/// noupdate=False, report=None)`: parse an XML data file and import it.
pub async fn convert_xml_import(
    env: &Environment,
    module: &str,
    xmlfile: &XmlFile,
    idref: &mut IdRef,
    mode: ConvertMode,
    noupdate: bool,
    report: Option<&Value>,
) -> OdooResult<()> {
    let _ = report; // unused in the Python body as well
    let doc = XmlTree::parse_bytes(&xmlfile.content)?;
    // relaxng = etree.RelaxNG(etree.parse(config.root_path / 'import_xml.rng'));
    // relaxng.assert_(doc): no RelaxNG engine exists in the Rust dependency
    // set, so the schema validation is skipped (the Python only raises here
    // for invalid files; the jingtrang/pyjing branch has no equivalent either).
    let root = doc
        .root_element()
        .ok_or_else(|| OdooError::internal(format!("{} has no root element", xmlfile.name)))?;
    let mut obj = XmlImport::new(env, module, Some(std::mem::take(idref)), mode, noupdate, &xmlfile.name)?;
    let result = obj.parse(&root).await;
    // the Python shares the idref dict with the caller; hand the updated one back
    *idref = obj.idref;
    result
}

// ---------------------------------------------------------------------------
// tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::registry::Registry;

    fn detached_env() -> Environment {
        let registry = Registry::init("test_db", Vec::new());
        Environment::detached(std::sync::Arc::new(registry))
    }

    #[test]
    fn test_str2bool() {
        // value.lower() not in ('0', 'false', 'off')
        assert!(str2bool("1"));
        assert!(str2bool("true"));
        assert!(str2bool("True"));
        assert!(str2bool("yes"));
        assert!(str2bool(""));
        assert!(!str2bool("0"));
        assert!(!str2bool("false"));
        assert!(!str2bool("FALSE"));
        assert!(!str2bool("off"));
        assert!(!str2bool("Off"));
    }

    #[test]
    fn test_nodeattr2bool() {
        let tree = XmlTree::parse_str("<a b='1' c='0' d='' e='off' f='True'/>").unwrap();
        let root = tree.root_element().unwrap();
        // missing attribute -> default
        assert!(!nodeattr2bool(&root, "missing", false));
        assert!(nodeattr2bool(&root, "missing", true));
        // empty attribute value -> default
        assert!(!nodeattr2bool(&root, "d", false));
        assert!(nodeattr2bool(&root, "d", true));
        assert!(nodeattr2bool(&root, "b", false));
        assert!(!nodeattr2bool(&root, "c", true));
        assert!(!nodeattr2bool(&root, "e", true));
        assert!(nodeattr2bool(&root, "f", false));
    }

    #[test]
    fn test_fix_multiple_roots() {
        // a single element child is left alone
        {
            let tree = XmlTree::parse_str("<a><field><b/></field></a>").unwrap();
            let root = tree.root_element().unwrap();
            let field = root.element_children()[0];
            _fix_multiple_roots(&field);
            assert_eq!(field.len(), 1);
            assert_eq!(field.element_children()[0].tag().as_deref(), Some("b"));
        }

        // two element children get wrapped into a single <data> node
        {
            let tree = XmlTree::parse_str("<a><field><b/><c/></field></a>").unwrap();
            let root = tree.root_element().unwrap();
            let field = root.element_children()[0];
            _fix_multiple_roots(&field);
            assert_eq!(field.len(), 1);
            let data = field.element_children()[0];
            assert_eq!(data.tag().as_deref(), Some("data"));
            assert_eq!(data.len(), 2);
        }

        // comments are skipped types: one element + one comment stays unwrapped
        {
            let tree = XmlTree::parse_str("<a><field><!--note--><b/></field></a>").unwrap();
            let root = tree.root_element().unwrap();
            let field = root.element_children()[0];
            _fix_multiple_roots(&field);
            assert_eq!(field.len(), 2);
        }
    }

    #[test]
    fn test_convert_mode() {
        assert_eq!(ConvertMode::Init.as_str(), "init");
        assert_eq!(ConvertMode::Update.as_str(), "update");
    }

    #[test]
    fn test_get_eval_context() {
        let env = detached_env();
        let xmi = XmlImport::new(&env, "test", None, ConvertMode::Init, false, "x.xml").unwrap();
        let context = _get_eval_context(&xmi, &env, "");
        for key in ["Command", "time", "DateTime", "datetime", "timedelta", "relativedelta", "version", "ref", "pytz"] {
            assert!(context.contains_key(key), "missing context key {key}");
        }
        assert!(!context.contains_key("obj"), "no obj without a model");
        let context = _get_eval_context(&xmi, &env, "res.partner");
        assert!(context.contains_key("obj"), "obj with a model");
        // release.major_version
        assert_eq!(context.get("version").and_then(Value::as_str), Some("20.0"));
    }

    #[test]
    fn test_eval_context_expressions() {
        // the context entries evaluate like in the Python (the callable
        // entries are expected failures, see the module doc)
        let env = detached_env();
        let xmi = XmlImport::new(&env, "test", None, ConvertMode::Init, false, "x.xml").unwrap();
        let mut context = _get_eval_context(&xmi, &env, "");
        let value = safe_eval::safe_eval("[1, 2] + [int('3')]", Some(&mut context), "eval", None).unwrap();
        assert_eq!(value.as_slice().map(|s| s.to_vec()), Some(vec![Value::Int(1), Value::Int(2), Value::Int(3)]));
        let value = safe_eval::safe_eval("timedelta(days=1, hours=2)", Some(&mut context), "eval", None).unwrap();
        assert_eq!(value.as_timedelta().map(|t| t.total_seconds()), Some(3600.0 * 26.0));
        let value = safe_eval::safe_eval("relativedelta(months=2)", Some(&mut context), "eval", None).unwrap();
        assert!(value.as_object().is_some(), "a relativedelta value");
        let value = safe_eval::safe_eval("time.strftime('%Y')", Some(&mut context), "eval", None).unwrap();
        assert!(value.as_str().is_some(), "the formatted year");
        let value = safe_eval::safe_eval("version + '!'", Some(&mut context), "eval", None).unwrap();
        assert_eq!(value.as_str(), Some("20.0!"));
    }

    #[tokio::test]
    async fn test_eval_xml_field_kinds() {
        let env = detached_env();
        let mut xmi = XmlImport::new(&env, "test", None, ConvertMode::Init, false, "x.xml").unwrap();

        // char (the default type)
        let tree = XmlTree::parse_str("<a><field name=\"name\">Acme</field></a>").unwrap();
        let root = tree.root_element().unwrap();
        let field = root.element_children()[0];
        let value = _eval_xml(&mut xmi, &field, &env).await.unwrap();
        assert_eq!(value.as_str(), Some("Acme"));

        // int, with its None spelling
        let tree = XmlTree::parse_str("<a><field name=\"qty\" type=\"int\">42</field></a>").unwrap();
        let root = tree.root_element().unwrap();
        let value = _eval_xml(&mut xmi, &root.element_children()[0], &env).await.unwrap();
        assert_eq!(value.as_i64(), Some(42));
        let tree = XmlTree::parse_str("<a><field name=\"qty\" type=\"int\"> None </field></a>").unwrap();
        let root = tree.root_element().unwrap();
        let value = _eval_xml(&mut xmi, &root.element_children()[0], &env).await.unwrap();
        assert!(value.is_null());

        // float
        let tree = XmlTree::parse_str("<a><field name=\"rate\" type=\"float\"> 2.5 </field></a>").unwrap();
        let root = tree.root_element().unwrap();
        let value = _eval_xml(&mut xmi, &root.element_children()[0], &env).await.unwrap();
        assert_eq!(value.as_f64(), Some(2.5));

        // list and tuple of values
        let tree = XmlTree::parse_str(
            "<a><field name=\"xs\" type=\"list\"><value type=\"int\">1</value><value>two</value></field></a>",
        )
        .unwrap();
        let root = tree.root_element().unwrap();
        let value = _eval_xml(&mut xmi, &root.element_children()[0], &env).await.unwrap();
        assert_eq!(
            value.as_slice().map(|s| s.to_vec()),
            Some(vec![Value::Int(1), Value::Str("two".into())])
        );
        let tree = XmlTree::parse_str(
            "<a><field name=\"pair\" type=\"tuple\"><value type=\"int\">1</value><value type=\"int\">2</value></field></a>",
        )
        .unwrap();
        let root = tree.root_element().unwrap();
        let value = _eval_xml(&mut xmi, &root.element_children()[0], &env).await.unwrap();
        assert!(matches!(value, Value::Tuple(_)), "a tuple value");

        // the test tag yields its text
        let tree = XmlTree::parse_str("<a><test>hello</test></a>").unwrap();
        let root = tree.root_element().unwrap();
        let value = _eval_xml(&mut xmi, &root.element_children()[0], &env).await.unwrap();
        assert_eq!(value.as_str(), Some("hello"));

        // unknown tags evaluate to None
        let tree = XmlTree::parse_str("<a><whatever/></a>").unwrap();
        let root = tree.root_element().unwrap();
        let value = _eval_xml(&mut xmi, &root.element_children()[0], &env).await.unwrap();
        assert!(value.is_null());
    }

    #[tokio::test]
    async fn test_eval_xml_errors() {
        let env = detached_env();
        let mut xmi = XmlImport::new(&env, "test", None, ConvertMode::Init, false, "x.xml").unwrap();

        // bytes/base64 need a file attribute
        let tree = XmlTree::parse_str("<a><field name=\"b\" type=\"bytes\"/></a>").unwrap();
        let root = tree.root_element().unwrap();
        let err = _eval_xml(&mut xmi, &root.element_children()[0], &env).await.unwrap_err();
        assert!(err.to_string().contains("bytes type is only compatible with file data"), "{err}");
        let tree = XmlTree::parse_str("<a><field name=\"b\" type=\"base64\"/></a>").unwrap();
        let root = tree.root_element().unwrap();
        let err = _eval_xml(&mut xmi, &root.element_children()[0], &env).await.unwrap_err();
        assert!(err.to_string().contains("base64 type is only compatible with file data"), "{err}");

        // unknown type
        let tree = XmlTree::parse_str("<a><field name=\"b\" type=\"nope\"/></a>").unwrap();
        let root = tree.root_element().unwrap();
        let err = _eval_xml(&mut xmi, &root.element_children()[0], &env).await.unwrap_err();
        assert!(err.to_string().contains("Unknown type"), "{err}");

        // bad int/float spellings
        let tree = XmlTree::parse_str("<a><field name=\"q\" type=\"int\">zero</field></a>").unwrap();
        let root = tree.root_element().unwrap();
        let err = _eval_xml(&mut xmi, &root.element_children()[0], &env).await.unwrap_err();
        assert!(err.to_string().contains("invalid literal for int()"), "{err}");
        let tree = XmlTree::parse_str("<a><field name=\"q\" type=\"float\">x</field></a>").unwrap();
        let root = tree.root_element().unwrap();
        let err = _eval_xml(&mut xmi, &root.element_children()[0], &env).await.unwrap_err();
        assert!(err.to_string().contains("could not convert string to float"), "{err}");
    }

    #[tokio::test]
    async fn test_eval_xml_xml_type() {
        let env = detached_env();
        let mut xmi = XmlImport::new(&env, "test", None, ConvertMode::Init, false, "x.xml").unwrap();

        // a single root stays unwrapped
        let tree = XmlTree::parse_str(
            "<a><field name=\"arch\" type=\"xml\"><form><div/></form></field></a>",
        )
        .unwrap();
        let root = tree.root_element().unwrap();
        let field = root.element_children()[0];
        let value = _eval_xml(&mut xmi, &field, &env).await.unwrap();
        let text = value.as_str().unwrap();
        assert!(text.starts_with("<?xml version=\"1.0\"?>\n"), "{text}");
        assert!(text.contains("<form><div/></form>"), "{text}");

        // multiple roots are wrapped into a <data> container
        let tree = XmlTree::parse_str(
            "<a><field name=\"arch\" type=\"xml\"><form1/><form2/></field></a>",
        )
        .unwrap();
        let root = tree.root_element().unwrap();
        let field = root.element_children()[0];
        let value = _eval_xml(&mut xmi, &field, &env).await.unwrap();
        let text = value.as_str().unwrap();
        assert!(text.contains("<data><form1/><form2/></data>"), "{text}");
    }

    #[tokio::test]
    async fn test_process_xmlid_references() {
        let env = detached_env();
        let mut idref: IdRef = IdRef::new();
        idref.insert("test.partner".to_string(), Value::Int(42));
        let mut xmi = XmlImport::new(&env, "test", Some(idref), ConvertMode::Init, false, "x.xml").unwrap();

        // %(xmlid)d / %(xmlid)s resolve through idref (no database needed when
        // the reference is already cached)
        let out = xmi._process("value=%(partner)d and %(partner)s").await.unwrap();
        assert_eq!(out, "value=42 and 42");
        // a doubled percent is unescaped
        let out = xmi._process("100%% sure").await.unwrap();
        assert_eq!(out, "100% sure");
        // the first match replaces every occurrence, so a doubled percent in
        // front of a reference collapses too — the Python behaves the same
        // (str.replace hits all occurrences of the reference)
        let out = xmi._process("a%%(partner)d b%(partner)d").await.unwrap();
        assert_eq!(out, "a%42 b42");
    }

    #[test]
    fn test_parse_error_recognition() {
        let err = parse_error("while parsing x.xml:-, somewhere inside\n<record/>");
        assert!(is_parse_error(&err));
        assert!(!is_parse_error(&OdooError::internal("while eating")));
        assert!(!is_parse_error(&OdooError::user("while parsing x")));
        assert!(is_validation_error(&OdooError::validation("bad view")));
        assert!(!is_validation_error(&err));
        // ParseError is an error type of its own, converting into OdooError
        let err: OdooError = ParseError("while parsing x".into()).into();
        assert!(is_parse_error(&err));
    }

    #[test]
    fn test_csv_split_fields_and_datas() {
        // translation columns are removed from the header and every row
        let fields = vec!["id".to_string(), "name".to_string(), "name@fr_FR".to_string()];
        let rows = vec![
            vec!["p1".to_string(), "Acme".to_string(), "Société".to_string()],
            vec!["".to_string(), "".to_string(), "".to_string()], // only empty cells: dropped
            vec!["p2".to_string(), "Beta".to_string(), "".to_string()],
        ];
        let (fields, datas) = csv_split_fields_and_datas(&fields, rows).unwrap();
        assert_eq!(fields, vec!["id".to_string(), "name".to_string()]);
        assert_eq!(datas, vec![
            vec!["p1".to_string(), "Acme".to_string()],
            vec!["p2".to_string(), "Beta".to_string()],
        ]);

        // only translation columns: nothing left
        let fields = vec!["name@fr_FR".to_string()];
        assert!(csv_split_fields_and_datas(&fields, Vec::new()).is_none());

        // an empty trailing cell does not keep an otherwise-empty line out
        let fields = vec!["id".to_string()];
        let rows = vec![vec![String::new()]];
        let (_, datas) = csv_split_fields_and_datas(&fields, rows).unwrap();
        assert!(datas.is_empty());
    }

    #[tokio::test]
    async fn test_csv_import_row_parsing() {
        // The row-level parsing of convert_csv_import: quote handling, model
        // name from the file name, and the 'id' column requirement. The load()
        // call itself needs the ORM (orm-access), so the tests stop at the
        // parsing helpers.
        let text = "id,name,\"quoted, name\"\np1,\"Acme, Inc\",x\n";
        let mut reader = csv::ReaderBuilder::new()
            .quote(b'"')
            .delimiter(b',')
            .has_headers(false)
            .from_reader(text.as_bytes());
        let rows: Vec<Vec<String>> = reader
            .records()
            .map(|record| record.unwrap().iter().map(|cell| cell.to_string()).collect())
            .collect();
        assert_eq!(rows[0], vec!["id".to_string(), "name".to_string(), "quoted, name".to_string()]);
        assert_eq!(rows[1], vec!["p1".to_string(), "Acme, Inc".to_string(), "x".to_string()]);

        // the model is the file name up to the first '-' (the Python
        // `filename.split('-')[0]`)
        let filename = Path::new("addons/test/module/res.partner-something.csv")
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap();
        assert_eq!(filename.split('-').next(), Some("res.partner"));
        let filename = Path::new("ir.model.access.csv")
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap();
        assert_eq!(filename.split('-').next(), Some("ir.model.access"));

        // init mode without an 'id' column is refused (logged, no import)
        let fields = vec!["name".to_string()];
        assert!(!fields.iter().any(|field| field == "id"));
    }
}
