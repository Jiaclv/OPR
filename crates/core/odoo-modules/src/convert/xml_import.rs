//! Port of the `xml_import` class of `odoo/tools/convert.py` (unit:
//! modules-convert).
//!
//! `convert.rs` holds the module-level helpers and entry points of the Python
//! file; this file is the `xml_import` class only, with its methods in the
//! order of the Python source. The XML trees are the repository-wide lxml
//! stand-ins (`odoo_tools::xml_utils`), and every model access goes through
//! the Records API of `docs/ORM_DESIGN.md` §6.

use odoo::prelude::*;
use odoo_orm::fields::{FieldArgs, FieldDef, FieldType};
use odoo_orm::identifiers::Id;
use odoo_orm::method::Ret;
use odoo_orm::records::Records;
use odoo_orm::environments::Environment;
use odoo_tools::safe_eval;
use odoo_tools::xml_utils::{serialize, xpath as xml_xpath, XmlNode};

use super::*;

/// The `odoo.tools.convert` logger name (Python: `_logger = logging.getLogger(__name__)`).
pub(crate) const LOGGER: &str = "odoo.tools.convert";

/// `xml_import`: the parser of one XML data file.
///
/// The `_tags` dict of the Python constructor becomes the [`TagKind`] match in
/// [`XmlImport::_tag_root`]; `DATA_ROOTS` is [`XmlImport::DATA_ROOTS`].
pub struct XmlImport {
    /// `self.mode` — `'init'` or `'update'`.
    pub mode: ConvertMode,
    /// `self.module` — the name of the module being loaded.
    pub module: String,
    /// `self.envs` — the stack of environments (`self.env` is `envs[-1]`).
    envs: Vec<Environment>,
    /// `self.idref` — the xml id -> record id cache, shared with the caller.
    pub idref: IdRef,
    /// `self._noupdate` — the stack of noupdate flags (`self.noupdate` is `_noupdate[-1]`).
    noupdate_stack: Vec<bool>,
    /// `self._sequences` — the stack of auto-sequence counters (`None`: no auto sequence).
    sequences: Vec<Option<i64>>,
    /// `self.xml_filename` — the name of the XML file being parsed.
    pub xml_filename: String,
}

/// The entries of the Python `self._tags` dict.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TagKind {
    Record,
    Delete,
    Function,
    Menuitem,
    Template,
    Asset,
    /// One of `DATA_ROOTS` (`odoo`, `data`, `openerp`).
    Root,
}

fn tag_kind(tag: &str) -> Option<TagKind> {
    match tag {
        "record" => Some(TagKind::Record),
        "delete" => Some(TagKind::Delete),
        "function" => Some(TagKind::Function),
        "menuitem" => Some(TagKind::Menuitem),
        "template" => Some(TagKind::Template),
        "asset" => Some(TagKind::Asset),
        t if XmlImport::DATA_ROOTS.contains(&t) => Some(TagKind::Root),
        _ => None,
    }
}

/// The action types whose `name` is used as menu name (`act_window`, `wizard`,
/// `url`, `client`, `server` — the Python `endswith((...))` tuple).
const ACTION_TYPE_SUFFIXES: [&str; 5] = ["act_window", "wizard", "url", "client", "server"];

/// `env['ir.model.data']._load_xmlid(xid)`: the record for the xml id, or
/// `None` when it does not exist (an empty recordset in the Python).
async fn load_xmlid(env: &Environment, xid: &str) -> OdooResult<Option<Records>> {
    match env
        .model("ir.model.data")
        .call("_load_xmlid", &[Value::from(xid)], &Object::new())
        .await?
    {
        Ret::Records(recs) => Ok(if recs.is_empty() { None } else { Some(recs) }),
        _ => Err(OdooError::internal("_load_xmlid did not return a recordset")),
    }
}

/// `model._load_records([data], create)`: create or update the record
/// described by `data`, and return the record.
async fn load_records(model: &Records, data: Value, update: bool) -> OdooResult<Records> {
    match model
        .call("_load_records", &[v!([data]), Value::Bool(update)], &Object::new())
        .await?
    {
        Ret::Records(recs) => Ok(recs),
        _ => Err(OdooError::internal("_load_records did not return a recordset")),
    }
}

/// The `inverse_name` of a one2many field
/// (`model._fields[f_name].inverse_name`).
fn inverse_name_of(field: &FieldDef) -> String {
    match &field.args {
        FieldArgs::One2many { inverse_name, .. } => inverse_name.clone().unwrap_or_default(),
        _ => String::new(),
    }
}

impl XmlImport {
    /// The root tags a data file may have (`DATA_ROOTS`).
    pub const DATA_ROOTS: [&str; 3] = ["odoo", "data", "openerp"];

    /// `__init__(self, env, module, idref, mode, noupdate=False,
    /// xml_filename='')`.
    pub fn new(
        env: &Environment,
        module: &str,
        idref: Option<IdRef>,
        mode: ConvertMode,
        noupdate: bool,
        xml_filename: &str,
    ) -> OdooResult<XmlImport> {
        // self.envs = [env(context=dict(env.context, lang=None))]
        let mut context = env.context().clone();
        context.insert("lang".to_string(), null);
        let base_env = env.derived(None, Some(context), None)?;
        Ok(XmlImport {
            mode,
            module: module.to_string(),
            envs: vec![base_env],
            idref: idref.unwrap_or_default(),
            noupdate_stack: vec![noupdate],
            sequences: Vec::new(),
            xml_filename: xml_filename.to_string(),
        })
    }

    /// The `env` property: `self.envs[-1]`.
    pub fn env(&self) -> &Environment {
        self.envs.last().expect("xml_import.env: empty environment stack")
    }

    /// The `noupdate` property: `self._noupdate[-1]`.
    pub fn noupdate(&self) -> bool {
        *self.noupdate_stack.last().expect("xml_import.noupdate: empty stack")
    }

    /// `next_sequence()`: the next value of the innermost auto-sequence
    /// counter (`None` when the current `<data>` has no `auto_sequence`).
    pub fn next_sequence(&mut self) -> Option<i64> {
        let slot = self.sequences.last_mut().expect("next_sequence outside of _tag_root");
        if let Some(value) = slot.as_mut() {
            *value += 10;
        }
        *slot
    }

    /// The document URL of the parsed file for the parse error messages
    /// (`rec.getroottree().docinfo.URL` in the Python). sxd-document keeps no
    /// document URL: the file name given to the importer is used instead.
    fn source_url(&self) -> &str {
        if self.xml_filename.is_empty() {
            "-"
        } else {
            &self.xml_filename
        }
    }

    /// `make_xml_id(xml_id)`: qualify a local xml id with the module name.
    pub fn make_xml_id(&self, xml_id: &str) -> String {
        if xml_id.is_empty() || xml_id.contains('.') {
            return xml_id.to_string();
        }
        format!("{}.{}", self.module, xml_id)
    }

    /// `_test_xml_id(xml_id)`: check the dots of the reference, and that a
    /// cross-module reference points at an installed module.
    pub async fn _test_xml_id(&mut self, xml_id: &str) -> OdooResult<()> {
        let Some((module, id)) = xml_id.split_once('.') else {
            return Ok(());
        };
        if id.contains('.') {
            return Err(OdooError::internal(format!(
                "The ID reference \"{xml_id}\" must contain\nmaximum one dot. They are used to refer to other modules ID, in the\nform: module.record_id"
            )));
        }
        if module != self.module {
            let domain = v!([v!(["name", "=", module]), v!(["state", "=", "installed"])]);
            let result = self
                .env()
                .model("ir.module.module")
                .call("search_count", &[domain], &Object::new())
                .await?;
            let modcnt = match result {
                Ret::Value(value) => value.as_i64().unwrap_or(0),
                _ => return Err(OdooError::internal("search_count did not return a count")),
            };
            if modcnt != 1 {
                return Err(OdooError::internal(format!(
                    "The ID \"{xml_id}\" refers to an uninstalled module"
                )));
            }
        }
        Ok(())
    }

    /// `id_get(id_str, raise_if_not_found=True)`: the record id of an xml id,
    /// from the cache or through `ir.model.data`.
    pub async fn id_get(&mut self, id_str: &str, raise_if_not_found: bool) -> OdooResult<Value> {
        let id_str = self.make_xml_id(id_str);
        if let Some(found) = self.idref.get(&id_str) {
            return Ok(found.clone());
        }
        Ok(self.model_id_get(&id_str, raise_if_not_found).await?.1)
    }

    /// `model_id_get(id_str, raise_if_not_found=True)`: the
    /// `(res_model, res_id)` of an xml id.
    pub async fn model_id_get(&self, id_str: &str, raise_if_not_found: bool) -> OdooResult<(String, Value)> {
        let id_str = self.make_xml_id(id_str);
        let mut kwargs = Object::new();
        kwargs.insert("raise_if_not_found".to_string(), Value::Bool(raise_if_not_found));
        let result = self
            .env()
            .model("ir.model.data")
            .call("_xmlid_to_res_model_res_id", &[Value::from(id_str)], &kwargs)
            .await?;
        let value = match result {
            Ret::Value(value) => value,
            _ => return Err(OdooError::internal("_xmlid_to_res_model_res_id did not return a pair")),
        };
        let pair = value
            .as_slice()
            .ok_or_else(|| OdooError::internal("_xmlid_to_res_model_res_id did not return a pair"))?;
        let res_model = pair.first().and_then(Value::as_str).unwrap_or_default().to_string();
        let res_id = pair.get(1).cloned().unwrap_or(Value::Bool(false));
        Ok((res_model, res_id))
    }

    /// `get_env(node, eval_context=None)`: the environment to use for a tag,
    /// honoring the `uid` and `context` attributes of the node.
    pub async fn get_env(
        &mut self,
        node: &XmlNode<'_>,
        eval_context: Option<&Object>,
    ) -> OdooResult<Environment> {
        let uid = node.get("uid");
        let context = node.get("context");
        if has_attr(node, "uid") || has_attr(node, "context") {
            let user = match uid.filter(|uid| !uid.is_empty()) {
                Some(uid) => {
                    let id = self.id_get(uid, true).await?;
                    match id.as_i64() {
                        Some(db_id) => Some(db_id),
                        None => {
                            return Err(OdooError::internal(format!(
                                "invalid uid attribute: {} is not a user id",
                                id.py_repr()
                            )))
                        }
                    }
                }
                None => None,
            };
            let mut new_context = self.env().context().clone();
            if let Some(context) = context.filter(|context| !context.is_empty()) {
                // safe_eval(context, {'ref': self.id_get, **(eval_context or {})})
                let mut eval_ctx = Object::new();
                // `ref` is the bound `id_get` in the Python context; the Rust
                // safe_eval cannot host callables yet (see `_get_eval_context`).
                eval_ctx.insert("ref".to_string(), safe_eval::builtins::builtin_value("convert.id_get"));
                if let Some(extra) = eval_context {
                    for (key, value) in extra {
                        eval_ctx.insert(key.clone(), value.clone());
                    }
                }
                let parsed = safe_eval::safe_eval(context, Some(&mut eval_ctx), "eval", None)?;
                let parsed = parsed.as_object().ok_or_else(|| {
                    OdooError::internal(format!(
                        "the context attribute {} must evaluate to a dict",
                        Value::from(context).py_repr()
                    ))
                })?;
                for (key, value) in parsed {
                    new_context.insert(key.clone(), value.clone());
                }
            }
            return self.env().derived(user, Some(new_context), None);
        }
        Ok(self.env().clone())
    }

    /// `parse(de)`: parse a document whose root is one of `DATA_ROOTS`.
    pub async fn parse(&mut self, de: &XmlNode<'_>) -> OdooResult<()> {
        let tag = de.tag().unwrap_or_default();
        if !Self::DATA_ROOTS.contains(&tag.as_str()) {
            // assert de.tag in self.DATA_ROOTS
            return Err(OdooError::internal(
                "Root xml tag must be <openerp>, <odoo> or <data>.",
            ));
        }
        self._tag_root(de).await
    }

    /// `_tag_root(el)`: dispatch every child of `el` to its tag handler,
    /// pushing/popping the environment, noupdate flag and sequence counter
    /// around each, and wrapping errors into `ParseError`s.
    pub async fn _tag_root(&mut self, el: &XmlNode<'_>) -> OdooResult<()> {
        for rec in el.element_children() {
            let Some(kind) = rec.tag().as_deref().and_then(tag_kind) else {
                continue;
            };

            let new_env = self.get_env(el, None).await?;
            let noupdate = nodeattr2bool(el, "noupdate", self.noupdate());
            let auto_sequence = nodeattr2bool(el, "auto_sequence", false);
            self.envs.push(new_env);
            self.noupdate_stack.push(noupdate);
            self.sequences.push(if auto_sequence { Some(0) } else { None });
            let result = match kind {
                TagKind::Record => self._tag_record(&rec, None).await.map(|_| ()),
                TagKind::Delete => self._tag_delete(&rec).await,
                TagKind::Function => self._tag_function(&rec).await,
                TagKind::Menuitem => self._tag_menuitem(&rec, None).await.map(|_| ()),
                TagKind::Template => self._tag_template(&rec).await.map(|_| ()),
                TagKind::Asset => self._tag_asset(&rec).await.map(|_| ()),
                TagKind::Root => Box::pin(self._tag_root(&rec)).await,
            };
            // finally: pop the pushed state, whatever the outcome
            self.noupdate_stack.pop();
            self.envs.pop();
            self.sequences.pop();

            match result {
                Ok(()) => {}
                // except ParseError: raise
                Err(err) if is_parse_error(&err) => return Err(err),
                // except ValidationError as err:
                Err(err) if is_validation_error(&err) => {
                    let msg = format!(
                        "while parsing {file}:{viewline}\n{err}\n\nView error context:\n{context}\n",
                        file = self.source_url(),
                        // lxml tracks source lines; sxd-document does not
                        viewline = "-",
                        // getattr(err, 'context', None): the port's errors carry
                        // no context
                        context = "-no context-",
                    );
                    log::debug!(target: LOGGER, "{msg}");
                    return Err(parse_error(msg));
                }
                // except Exception as e:
                Err(_err) => {
                    let xml = serialize::tostring(&rec)
                        .map(|xml| xml.trim_end().to_string())
                        .unwrap_or_default();
                    return Err(parse_error(format!(
                        "while parsing {file}:{viewline}, somewhere inside\n{xml}",
                        file = self.source_url(),
                        viewline = "-",
                    )));
                }
            }
        }
        Ok(())
    }

    /// `_tag_delete(rec)`: delete the records designated by the tag.
    pub async fn _tag_delete(&mut self, rec: &XmlNode<'_>) -> OdooResult<()> {
        let d_model = rec.get("model").unwrap_or_default().to_string();
        let mut records = self.env().model(&d_model);

        if let Some(d_search) = rec.get("search").filter(|search| !search.is_empty()) {
            let mut context = super::_get_eval_context(self, self.env(), &d_model);
            // records = records.search(safe_eval(d_search, context)) — a
            // ValueError (a failed search or evaluation) is skipped with a
            // warning; the port maps ValueError to OdooError::Internal
            let searched = match safe_eval::safe_eval(d_search, Some(&mut context), "eval", None) {
                Ok(domain) => records.call("search", &[domain], &Object::new()).await,
                Err(err) => Err(err),
            };
            match searched {
                Ok(Ret::Records(found)) => records = found,
                Ok(_) => return Err(OdooError::internal("search did not return a recordset")),
                Err(OdooError::Internal(message)) => {
                    log::warn!(target: LOGGER, "Skipping deletion for failed search `{d_search}`: {message}");
                }
                Err(err) => return Err(err),
            }
        }

        if let Some(d_id) = rec.get("id").filter(|id| !id.is_empty()) {
            let appended = match self.id_get(d_id, true).await {
                Ok(id) => match id.as_i64() {
                    Some(db_id) => {
                        let browsed = records.browse(db_id);
                        records.concat_one(&browsed).map(Some)
                    }
                    None => Err(OdooError::internal(format!(
                        "browse() argument should be a record id, got {}",
                        id.py_repr()
                    ))),
                },
                // except ValueError: d_id cannot be found, doesn't matter
                Err(OdooError::Internal(message)) => {
                    log::warn!(target: LOGGER, "Skipping deletion for missing XML ID `{d_id}`: {message}");
                    Ok(None)
                }
                Err(err) => Err(err),
            };
            if let Some(records_) = appended? {
                records = records_;
            }
        }

        if !records.is_empty() {
            records.call("unlink", &[], &Object::new()).await?;
        }
        Ok(())
    }

    /// `_tag_function(rec)`: evaluate a `<function>` tag (calling a model
    /// method) — the result is discarded.
    pub async fn _tag_function(&mut self, rec: &XmlNode<'_>) -> OdooResult<()> {
        if self.noupdate() && self.mode != ConvertMode::Init {
            return Ok(());
        }
        let env = self.get_env(rec, None).await?;
        super::_eval_xml(self, rec, &env).await?;
        Ok(())
    }

    /// `_tag_menuitem(rec, parent=None)`: create or update an `ir.ui.menu`.
    pub async fn _tag_menuitem(&mut self, rec: &XmlNode<'_>, parent: Option<Value>) -> OdooResult<()> {
        let rec_id = rec
            .get("id")
            .ok_or_else(|| OdooError::internal(format!("menuitem without an id: {rec:?}")))?
            .to_string();
        self._test_xml_id(&rec_id).await?;

        // The parent attribute was specified, if non-empty determine its ID,
        // otherwise explicitly make a top-level menu
        let mut values = vals! {
            "parent_id": false,
            "active": nodeattr2bool(rec, "active", true),
        };

        if has_attr(rec, "sequence") {
            let sequence = rec.get("sequence").unwrap();
            let sequence = Value::Str(sequence.to_string())
                .to_i64()
                .ok_or_else(|| OdooError::internal(format!("invalid literal for int() with base 10: '{sequence}'")))?;
            values.insert("sequence".to_string(), Value::Int(sequence));
        }

        if let Some(parent) = parent {
            values.insert("parent_id".to_string(), parent);
        } else if has_attr(rec, "parent") {
            let id = self.id_get(rec.get("parent").unwrap(), true).await?;
            values.insert("parent_id".to_string(), id);
        } else if has_attr(rec, "web_icon") {
            values.insert("web_icon".to_string(), Value::from(rec.get("web_icon").unwrap()));
        }

        if has_attr(rec, "name") {
            values.insert("name".to_string(), Value::from(rec.get("name").unwrap()));
        }

        if has_attr(rec, "action") {
            let mut a_action = rec.get("action").unwrap().to_string();
            if !a_action.contains('.') {
                a_action = format!("{}.{}", self.module, a_action);
            }
            let act = self
                .env()
                .ref_(&a_action, true)
                .await?
                .ok_or_else(|| {
                    OdooError::internal(format!("No record found for unique ID {a_action}"))
                })?
                .sudo(true);
            let act_type = act.get("type").await?.to_string();
            let act_id = match act.id()? {
                Id::Db(id) => id,
                Id::New(_) => {
                    return Err(OdooError::internal(format!(
                        "the action {a_action} has no database id"
                    )))
                }
            };
            values.insert(
                "action".to_string(),
                Value::from(format!("{act_type},{act_id}")),
            );

            if !values.contains_key("name")
                && ACTION_TYPE_SUFFIXES.iter().any(|suffix| act_type.ends_with(suffix))
            {
                let name = act.get("name").await?;
                if name.is_truthy() {
                    values.insert("name".to_string(), name);
                }
            }
        }

        if !values.contains_key("name") {
            values.insert(
                "name".to_string(),
                Value::from(if rec_id.is_empty() { "?" } else { rec_id.as_str() }),
            );
        }

        let mut groups: Vec<Value> = Vec::new();
        for group in rec.get("groups").unwrap_or("").split(',') {
            if let Some(stripped) = group.strip_prefix('-') {
                let group_id = self.id_get(stripped, true).await?;
                let group_id = group_id.as_i64().ok_or_else(|| {
                    OdooError::internal(format!(
                        "invalid group id {} for menuitem {rec_id}",
                        group_id.py_repr()
                    ))
                })?;
                let (cmd, id, third) = odoo_orm::commands::unlink(group_id);
                groups.push(Value::from(vec![
                    Value::Int(cmd.code()),
                    Value::Int(id),
                    third,
                ]));
            } else if !group.is_empty() {
                let group_id = self.id_get(group, true).await?;
                let group_id = group_id.as_i64().ok_or_else(|| {
                    OdooError::internal(format!(
                        "invalid group id {} for menuitem {rec_id}",
                        group_id.py_repr()
                    ))
                })?;
                let (cmd, id, third) = odoo_orm::commands::link(group_id);
                groups.push(Value::from(vec![
                    Value::Int(cmd.code()),
                    Value::Int(id),
                    third,
                ]));
            }
        }
        if !groups.is_empty() {
            values.insert("group_ids".to_string(), Value::Array(groups));
        }

        let data = v!({
            "xml_id": self.make_xml_id(&rec_id),
            "values": Value::Object(values),
            "noupdate": self.noupdate(),
        });
        let menu = load_records(&self.env().model("ir.ui.menu"), data, self.mode == ConvertMode::Update)
            .await?;
        let menu_id = menu.id()?.to_value();
        for child in children_with_tag(rec, "menuitem") {
            Box::pin(self._tag_menuitem(&child, Some(menu_id.clone()))).await?;
        }
        Ok(())
    }

    /// `_tag_record(rec, extra_vals=None)`: create or update a record of
    /// `rec['model']`. Returns `(model, id)`, like the Python.
    pub async fn _tag_record<'d>(
        &mut self,
        rec: &XmlNode<'d>,
        extra_vals: Option<Object>,
    ) -> OdooResult<Option<(String, Value)>> {
        let rec_model = rec.get("model").unwrap_or_default().to_string();
        let env = self.get_env(rec, None).await?;
        let rec_id = rec.get("id").unwrap_or_default().to_string();

        let mut model = env.model(&rec_model);

        if !self.xml_filename.is_empty() && !rec_id.is_empty() {
            model = model.with_context(vals! {
                "install_mode": true,
                "install_module": &self.module,
                "install_filename": &self.xml_filename,
            });
        }

        self._test_xml_id(&rec_id).await?;
        let xid = self.make_xml_id(&rec_id);

        // in update mode, the record won't be updated if the data node
        // explicitly opt-out using @noupdate="1". A second check will be
        // performed in model._load_records() using the record's ir.model.data
        // `noupdate` field.
        if self.noupdate() && self.mode != ConvertMode::Init {
            // check if the xml record has no id, skip
            if rec_id.is_empty() {
                return Ok(None);
            }

            if let Some(record) = load_xmlid(&env, &xid).await? {
                for child in xml_xpath::xpath_elements(*rec, ".//record[@id]", &[])? {
                    let sub_xid = child.get("id").unwrap_or_default().to_string();
                    self._test_xml_id(&sub_xid).await?;
                    let sub_xid = self.make_xml_id(&sub_xid);
                    if let Some(sub_record) = load_xmlid(&env, &sub_xid).await? {
                        self.idref.insert(sub_xid, sub_record.id()?.to_value());
                    }
                }

                // if the resource already exists, don't update it but store
                // its database id (can be useful)
                self.idref.insert(xid.clone(), record.id()?.to_value());
                return Ok(None);
            } else if !nodeattr2bool(rec, "forcecreate", true) {
                // if it doesn't exist and we shouldn't create it, skip it
                return Ok(None);
            }
            // else create it normally
        }

        let mut foreign_record_to_create = false;
        if !xid.is_empty() && xid.split('.').next().unwrap_or_default() != self.module {
            // updating a record created by another module
            let record = load_xmlid(&self.env(), &xid).await?;
            if record.is_none() {
                foreign_record_to_create = nodeattr2bool(rec, "forcecreate", false);
                if !foreign_record_to_create {
                    // Allow foreign records if explicitely stated
                    if self.noupdate() && !nodeattr2bool(rec, "forcecreate", true) {
                        // if it doesn't exist and we shouldn't create it, skip it
                        return Ok(None);
                    }
                    return Err(OdooError::internal(format!(
                        "Cannot update missing record {}",
                        Value::from(&xid).py_repr()
                    )));
                }
            }
        }

        let class = model.class().clone();
        let mut res = Object::new();
        let mut sub_records: Vec<(XmlNode<'d>, String)> = Vec::new();
        for field in children_with_tag(rec, "field") {
            // TODO: most of this code is duplicated above (in _eval_xml)...
            let f_name = field.get("name").unwrap_or_default().to_string();
            if f_name.contains('@') {
                continue; // used for translations
            }
            let local_field = class.field(&f_name);
            let mut f_model = field.get("model").map(|model| model.to_string());
            if f_model.is_none()
                && local_field.map(|field| field.ty.is_relational()).unwrap_or(false)
            {
                f_model = local_field.and_then(FieldDef::comodel).map(|model| model.to_string());
            }
            let f_use = field.get("use").filter(|use_| !use_.is_empty()).unwrap_or("id");
            let mut f_val = Value::Bool(false);

            if let Some(f_search) = field.get("search").filter(|search| !search.is_empty()) {
                let Some(f_model) = f_model.as_deref() else {
                    return Err(OdooError::internal(
                        "Define an attribute model=\"...\" in your .XML file!",
                    ));
                };
                let mut context = super::_get_eval_context(self, &env, f_model);
                let q = safe_eval::safe_eval(f_search, Some(&mut context), "eval", None)?;
                // browse the objects searched
                let s = super::ret_records(
                    env.model(f_model).call("search", &[q], &Object::new()).await?,
                )?;
                // if the current field is many2many (the column definitions of
                // the "local" object are `class`)
                if local_field.map(|field| field.ty == FieldType::Many2many).unwrap_or(false) {
                    let mut ids: Vec<Value> = Vec::new();
                    for found in s.iter() {
                        ids.push(found.get(f_use).await?);
                    }
                    // f_val = [Command.set(ids)]
                    f_val = Value::from(vec![
                        Value::Int(Command::Set.code()),
                        Value::Int(0),
                        Value::Array(ids),
                    ]);
                } else if !s.is_empty() {
                    // otherwise (we are probably in a many2one field),
                    // take the first element of the search
                    f_val = s.iter().next().unwrap().get(f_use).await?;
                }
            } else if let Some(f_ref) = field.get("ref").filter(|r#ref| !r#ref.is_empty()) {
                if local_field.map(|field| field.ty == FieldType::Reference).unwrap_or(false) {
                    let val = self.model_id_get(f_ref, true).await?;
                    f_val = Value::from(format!("{},{}", val.0, val.1.to_string()));
                } else {
                    f_val = self
                        .id_get(f_ref, nodeattr2bool(rec, "forcecreate", true))
                        .await?;
                    if !f_val.is_truthy() {
                        log::warn!(
                            target: LOGGER,
                            "Skipping creation of {:?} because {}={:?} could not be resolved",
                            xid, f_name, f_ref,
                        );
                        return Ok(None);
                    }
                }
            } else {
                f_val = super::_eval_xml(self, &field, &env).await?;
                if let Some(field_def) = local_field {
                    match field_def.ty.python_name() {
                        "many2one" => {
                            f_val = if f_val.is_truthy() {
                                Value::Int(f_val.to_i64().ok_or_else(|| {
                                    OdooError::internal(format!(
                                        "invalid literal for int() with base 10: {}",
                                        f_val.py_repr()
                                    ))
                                })?)
                            } else {
                                Value::Bool(false)
                            };
                        }
                        "integer" => {
                            f_val = Value::Int(f_val.to_i64().ok_or_else(|| {
                                OdooError::internal(format!(
                                    "invalid literal for int() with base 10: {}",
                                    f_val.py_repr()
                                ))
                            })?);
                        }
                        "float" | "monetary" => {
                            f_val = Value::Float(f_val.to_f64().ok_or_else(|| {
                                OdooError::internal(format!(
                                    "could not convert {} to float",
                                    f_val.py_repr()
                                ))
                            })?);
                        }
                        "boolean" if matches!(f_val, Value::Str(_)) => {
                            f_val = Value::Bool(str2bool(f_val.as_str().unwrap_or_default()));
                        }
                        "one2many" => {
                            for child in children_with_tag(&field, "record") {
                                sub_records.push((child, inverse_name_of(field_def)));
                            }
                            if matches!(f_val, Value::Str(_)) {
                                // We do not want to write on the field since we
                                // will write on the childrens' parents later
                                continue;
                            }
                        }
                        "html" => {
                            if field.get("type") == Some("xml") {
                                log::warn!(
                                    target: LOGGER,
                                    "HTML field {f_name:?} is declared as `type=\"xml\"`"
                                );
                            }
                        }
                        _ => {}
                    }
                }
            }
            res.insert(f_name, f_val);
        }
        if let Some(extra_vals) = extra_vals {
            for (key, value) in extra_vals {
                res.insert(key, value);
            }
        }
        if !res.contains_key("sequence") && class.field("sequence").is_some() {
            if let Some(sequence) = self.next_sequence() {
                res.insert("sequence".to_string(), Value::Int(sequence));
            }
        }
        if !res.contains_key("xmlid") && class.field("xmlid").is_some() {
            res.insert("xmlid".to_string(), Value::from(&xid));
        }

        let data = v!({
            "xml_id": Value::from(&xid),
            "values": Value::Object(res),
            "noupdate": self.noupdate(),
        });
        if foreign_record_to_create {
            model = model.with_context(vals! { "foreign_record_to_create": true });
        }
        let record = load_records(&model, data, self.mode == ConvertMode::Update).await?;
        let record_id = record.id()?.to_value();
        if !xid.is_empty() {
            self.idref.insert(xid, record_id.clone());
        }
        if odoo::config::config().get("import_partial").is_truthy() {
            env.cr().commit().await?;
        }
        for (child_rec, inverse_name) in sub_records {
            let mut extra_vals = Object::new();
            extra_vals.insert(inverse_name, record_id.clone());
            Box::pin(self._tag_record(&child_rec, Some(extra_vals))).await?;
        }
        Ok(Some((rec_model, record_id)))
    }

    /// `_tag_template(el)`: transform a `<template>` element into a
    /// `<record>` and forward it to `_tag_record`.
    pub async fn _tag_template<'d>(
        &mut self,
        el: &XmlNode<'d>,
    ) -> OdooResult<Option<(String, Value)>> {
        // This helper transforms a <template> element into a <record> and forwards it
        let tpl_id = el
            .get("id")
            .or_else(|| el.get("t-name"))
            .unwrap_or_default()
            .to_string();
        let mut full_tpl_id = tpl_id.clone();
        if !full_tpl_id.contains('.') {
            full_tpl_id = format!("{}.{}", self.module, tpl_id);
        }
        // set the full template name for qweb <module>.<id>
        let el = if el.get("inherit_id").is_none() {
            el.set("t-name", &full_tpl_id);
            set_tag(el, "t")
        } else {
            set_tag(el, "data")
        };
        el.remove_attribute("id");

        let model = if self.module.starts_with("theme_") {
            "theme.ir.ui.view"
        } else {
            "ir.ui.view"
        };

        let mut record_attrs = vals! {
            "id": Value::from(&tpl_id),
            "model": model,
        };
        for att in ["forcecreate", "context"] {
            if let Some(value) = el.get(att) {
                let value = value.to_string();
                record_attrs.insert(att.to_string(), Value::Str(value));
                el.remove_attribute(att);
            }
        }

        let doc = el.document();
        let record = element_with_attrs(doc, "record", &record_attrs);
        let name = el.get("name").map(|name| name.to_string()).unwrap_or_else(|| tpl_id.clone());
        record.append(field_element(doc, Some(&name), &[("name", "name")]));
        record.append(field_element(doc, Some(&full_tpl_id), &[("name", "key")]));
        record.append(field_element(doc, Some("qweb"), &[("name", "type")]));
        for att in ["track", "priority"] {
            if let Some(value) = el.get(att) {
                let value = value.to_string();
                el.remove_attribute(att);
                record.append(field_element(doc, Some(&value), &[("name", att)]));
            }
        }
        if let Some(inherit_id) = el.get("inherit_id") {
            let inherit_id = inherit_id.to_string();
            el.remove_attribute("inherit_id");
            record.append(field_element(doc, None, &[("name", "inherit_id"), ("ref", &inherit_id)]));
        }
        if let Some(technical_usage) = el.get("technical_usage") {
            let technical_usage = technical_usage.to_string();
            el.remove_attribute("technical_usage");
            record.append(field_element(doc, Some(&technical_usage), &[("name", "technical_usage")]));
        }
        if let Some(website_id) = el.get("website_id") {
            let website_id = website_id.to_string();
            el.remove_attribute("website_id");
            record.append(field_element(doc, None, &[("name", "website_id"), ("ref", &website_id)]));
        }
        if let Some(key) = el.get("key") {
            let key = key.to_string();
            el.remove_attribute("key");
            record.append(field_element(doc, Some(&key), &[("name", "key")]));
        }

        // If the "active" value is set on the root node (instead of an inner
        // <field>), it is treated as the value for the "active" field but only
        // when *not updating*. This allows to update the record in a more
        // recent version without changing its active state (compatibility).
        if let Some(active) = el.get("active").map(|active| active.to_string()) {
            el.remove_attribute("active");
            if active == "True" || active == "False" {
                let view_id = self.id_get(&tpl_id, false).await?;
                if self.mode != ConvertMode::Update || !view_id.is_truthy() {
                    record.append(field_element(doc, None, &[("name", "active"), ("eval", &active)]));
                }
            }
        }

        if let Some(customize_show) = el.get("customize_show").map(|value| value.to_string()) {
            el.remove_attribute("customize_show");
            if customize_show == "True" || customize_show == "False" {
                record.append(field_element(
                    doc,
                    None,
                    &[("name", "customize_show"), ("eval", &customize_show)],
                ));
            }
        }
        if let Some(groups) = el.get("groups").map(|groups| groups.to_string()) {
            el.remove_attribute("groups");
            if !groups.is_empty() {
                let grp_lst: Vec<String> =
                    groups.split(',').map(|x| format!("ref('{x}')")).collect();
                let eval_str = format!("[Command.set([{}])]", grp_lst.join(", "));
                record.append(field_element(doc, None, &[("name", "group_ids"), ("eval", &eval_str)]));
            }
        }
        if el.get("primary").map(|primary| primary.to_string()).as_deref() == Some("True") {
            el.remove_attribute("primary");
            // Pseudo clone mode, we'll set the t-name to the full canonical xmlid
            let xpath_el = element(doc, "xpath", None, &[("expr", "."), ("position", "attributes")]);
            xpath_el.append(element(doc, "attribute", Some(&full_tpl_id), &[("name", "t-name")]));
            el.append(xpath_el);
            record.append(field_element(doc, Some("primary"), &[("name", "mode")]));
        }
        // inject complete <template> element (after changing node name) into
        // the ``arch`` field
        let arch = element(doc, "field", None, &[("name", "arch"), ("type", "xml")]);
        arch.append(el);
        record.append(arch);

        self._tag_record(&record, None).await
    }

    /// `_tag_asset(el)`: transform an `<asset>` element into a `<record>` and
    /// forward it to `_tag_record`.
    pub async fn _tag_asset<'d>(
        &mut self,
        el: &XmlNode<'d>,
    ) -> OdooResult<Option<(String, Value)>> {
        let asset_id = el.get("id").map(|id| id.to_string());
        let doc = el.document();
        let model = if self.module.starts_with("theme_") {
            "theme.ir.asset"
        } else {
            "ir.asset"
        };
        let mut record_attrs = vals! { "model": model };
        if let Some(asset_id) = &asset_id {
            record_attrs.insert("id".to_string(), Value::from(asset_id));
        }
        let record = element_with_attrs(doc, "record", &record_attrs);

        let name = el.get("name").map(|name| name.to_string()).or_else(|| asset_id.clone());
        record.append(field_element(doc, name.as_deref(), &[("name", "name")]));

        // E.g. <bundle directive="prepend">web.assets_frontend</bundle>
        // (directive is optional)
        let bundle_el = children_with_tag(el, "bundle").into_iter().next().ok_or_else(|| {
            OdooError::internal(format!("asset {asset_id:?} has no <bundle> child"))
        })?;
        let bundle = bundle_el.text();
        record.append(field_element(doc, bundle.as_deref(), &[("name", "bundle")]));
        if let Some(directive) = bundle_el.get("directive") {
            record.append(field_element(doc, Some(directive), &[("name", "directive")]));
        }

        // E.g. <path>website/static/src/snippets/s_share/000.scss</path>
        let path_el = children_with_tag(el, "path").into_iter().next().ok_or_else(|| {
            OdooError::internal(format!("asset {asset_id:?} has no <path> child"))
        })?;
        let path = path_el.text();
        record.append(field_element(doc, path.as_deref(), &[("name", "path")]));

        // Same as <template> for ir.ui.view: the root-node "active" value only
        // applies when *not updating*.
        if let Some(active) = el.get("active").map(|active| active.to_string()) {
            if active == "True" || active == "False" {
                let record_id = match &asset_id {
                    Some(asset_id) => self.id_get(asset_id, false).await?,
                    None => Value::Bool(false),
                };
                if self.mode != ConvertMode::Update || !record_id.is_truthy() {
                    record.append(field_element(doc, None, &[("name", "active"), ("eval", &active)]));
                }
            }
        }

        for child in children_with_tag(el, "field") {
            record.append(child);
        }

        self._tag_record(&record, None).await
    }
}
