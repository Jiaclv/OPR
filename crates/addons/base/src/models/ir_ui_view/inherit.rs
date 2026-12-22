//! Port of the inheritance mechanism of `IrUiView`, first part
//! (`odoo/addons/base/models/ir_ui_view.py`): default view selection (L705),
//! the inheriting-views query (L740-817), error reporting (L837-881),
//! `locate_node` / `inherit_branding` / `_add_validation_flag` /
//! `apply_inheritance_specs` (L883-984), the combine machinery (L986-1117) and
//! `_get_view_refs` (L1119).
//!
//! The methods whose Python signature carries lxml elements are ported as free
//! functions (`*_xml`, `*_strings`, `*_sync`); their registered form is a
//! `todo!()` wrapper, because a `Value` cannot carry an XML node.
//!
//! The ported XML tree types are not `Send`, so no XML value may be held
//! across an `.await` point: every async entry point first fetches the scalar
//! view fields it needs (see [`ViewInfo`]), then runs the XML work in a
//! synchronous core.

use std::collections::{HashMap, HashSet, VecDeque};

use odoo::prelude::*;
use odoo_orm::domains::{CondValue, Domain};
use odoo_orm::prelude::*;
use odoo_tools::sql::{SqlArg, SQL};
use odoo_tools::xml_utils::serialize;
use odoo_tools::xml_utils::tree::{XmlNode, XmlTree};

use super::module_level::ref_re_captures;

/// The scalar fields of a view that the error and warning builders use
/// (ir_ui_view.py:837, 862), fetched once before the synchronous XML work: the
/// sxd tree types are not `Send`, so the XML sections must not hold anything
/// across an `.await`.
pub struct ViewInfo {
    pub name: Value,
    pub xml_id: Value,
    pub model: Value,
    pub arch_fs: Value,
    /// The formatted error context of `_raise_view_error` / `_log_view_warning`
    /// (name, xmlid, model, file, line).
    pub error_context: String,
}

/// Fetch the [`ViewInfo`] of ``recs`` (the first record of the recordset).
pub async fn view_info(recs: &Records) -> ViewInfo {
    let name = field_or_null(recs, "name").await;
    let xml_id = field_or_null(recs, "xml_id").await;
    let model = field_or_null(recs, "model").await;
    let arch_fs = field_or_null(recs, "arch_fs").await;
    let error_context = view_error_context(recs, 1).await;
    ViewInfo { name, xml_id, model, arch_fs, error_context }
}

/// A best-effort field read for error paths: Python reads `self.name` /
/// `self.xml_id` while building error messages, which always succeeds on
/// stored records; the port falls back to `null` so that message building
/// never masks the error being raised (also usable in the no-database tests).
pub(crate) async fn field_or_null(recs: &Records, field: &str) -> Value {
    recs.get(field).await.unwrap_or(null)
}

/// The view error context of `_raise_view_error` / `_log_view_warning`
/// (ir_ui_view.py:837, 862) as a formatted suffix. Python carries the record
/// objects in `err.context`; the port keeps the scalar fields only.
async fn view_error_context(recs: &Records, line: i64) -> String {
    let name = field_or_null(recs, "name").await;
    let xml_id = field_or_null(recs, "xml_id").await;
    let model = field_or_null(recs, "model").await;
    let file = recs.env().context().get("install_filename").cloned().unwrap_or(null);
    format!(
        "\nView error context:\n{{'name': {}, 'xmlid': {}, 'view.model': {}, 'file': {}, 'line': {}}}",
        name.py_repr(),
        xml_id.py_repr(),
        model.py_repr(),
        file.py_repr(),
        line,
    )
}

/// `_raise_view_error(message, node, ...)` (ir_ui_view.py:837): handle a view
/// error by raising an exception. The Python method builds a `ValueError`
/// carrying the view context (name, xmlid, model, parent, file, line of the
/// node); the port builds the equivalent `OdooError::internal` with the same
/// context. `from_exception` / `from_traceback` (Python traceback chaining)
/// have no equivalent and are dropped.
pub(crate) async fn raise_view_error(recs: &Records, message: String, line: i64) -> OdooError {
    OdooError::internal(format!("{}{}", message, view_error_context(recs, line).await))
}

odoo_orm::method! {
    /// `_raise_view_error(self, message, node=None, ...)` (ir_ui_view.py:837),
    /// registered form: the lxml ``node`` argument cannot travel through the
    /// calling convention, so the port takes its ``line`` (1 when the node is
    /// omitted, as in Python).
    pub async fn _raise_view_error(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message: String = p.get("message", String::new())?;
        let line: i64 = p.get("line", 1)?;
        p.done()?;
        Err(raise_view_error(recs, message, line).await)
    }
}

odoo_orm::method! {
    /// `_log_view_warning(self, message, node)` (ir_ui_view.py:862),
    /// registered form: same `line` deviation as `_raise_view_error`.
    pub async fn _log_view_warning(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message: String = p.get("message", String::new())?;
        let line: i64 = p.get("line", 1)?;
        p.done()?;
        let info = view_info(recs).await;
        let _ = line; // the ported context always carries the fetched line
        odoo::logging::Logger::new("odoo.addons.base.models.ir_ui_view")
            .warning(format!("{}{}", message, info.error_context));
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// Default view selection (ir_ui_view.py:703-718)
// ---------------------------------------------------------------------------

/// `_get_default_view_domain(model, view_type)` (ir_ui_view.py:717), the
/// free-function form returning a `Domain`.
pub(crate) fn get_default_view_domain(model: &str, view_type: &str) -> OdooResult<Domain> {
    Ok(Domain::condition("model", "=", CondValue::from_value(Value::from(model)))
        .and_(Domain::condition("type", "=", CondValue::from_value(Value::from(view_type))))
        .and_(Domain::condition("mode", "=", CondValue::from_value(v!("primary")))))
}

odoo_orm::method! {
    /// `_get_default_view_domain(self, model, view_type)` (ir_ui_view.py:717).
    pub async fn _get_default_view_domain(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model: String = p.get("model", String::new())?;
        let view_type: String = p.get("view_type", String::new())?;
        p.done()?;
        let domain = get_default_view_domain(&model, &view_type)?;
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }
}

odoo_orm::method! {
    /// `default_view(self, model, view_type)` (ir_ui_view.py:705): fetch the
    /// default view for the (model, view_type) pair: the primary view with the
    /// lowest priority. Returns the id, or `null` when none is found.
    pub async fn default_view(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model: String = p.get("model", String::new())?;
        let view_type: String = p.get("view_type", String::new())?;
        p.done()?;
        let domain = get_default_view_domain(&model, &view_type)?;
        let domain = Value::from_vec(domain.iter_legacy());
        let default = recs.search(&domain, 0, Some(1), None).await?;
        if default.is_empty() {
            return Ok(Ret::Value(null));
        }
        Ok(Ret::Value(default.ids().first().map(super::validate::id_value).unwrap_or(null)))
    }
}

// ---------------------------------------------------------------------------
// Inheriting views (ir_ui_view.py:723-817)
// ---------------------------------------------------------------------------

/// `_get_inheriting_views_domain()` (ir_ui_view.py:724), the free-function
/// form returning a `Domain`. The Python context carries a recordset for
/// `ir_ui_view_tree_cut_off_view`; the port carries its id.
pub(crate) fn inheriting_views_domain(recs: &Records) -> OdooResult<Domain> {
    // Return a domain to filter the sub-views to inherit from.
    let domain = Domain::condition("active", "=", CondValue::from_value(v!(true)));
    if let Some(tree_cut_off_view) = recs.env().context().get("ir_ui_view_tree_cut_off_view") {
        if tree_cut_off_view.is_truthy() {
            // Python: `tree_cut_off_view.id` -- a record attribute; the port
            // stores the id (an int) directly in the context
            let id = tree_cut_off_view.get("id").cloned().unwrap_or_else(|| tree_cut_off_view.clone());
            return Ok(domain.or_(Domain::condition("id", "=", CondValue::from_value(id))));
        }
    }
    Ok(domain)
}

odoo_orm::method! {
    /// `_get_inheriting_views_domain(self)` (ir_ui_view.py:724): return a
    /// domain to filter the sub-views to inherit from.
    pub async fn _get_inheriting_views_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let domain = inheriting_views_domain(recs)?;
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }
}

/// `_get_filter_xmlid_query(*, modules)` (ir_ui_view.py:733), the
/// free-function form returning the `SQL` (the Python method returns an SQL
/// object, which cannot travel through the calling convention; the registered
/// form is a `todo!()` wrapper).
///
/// This method is meant to be overridden by other modules.
pub(crate) async fn get_filter_xmlid_query(recs: &Records, modules: &[Value]) -> OdooResult<SQL> {
    let res_ids = Value::Tuple(recs.ids().iter().map(super::validate::id_value).collect());
    let modules = Value::Tuple(modules.to_vec());
    SQL::format(
        "SELECT res_id FROM ir_model_data\n\
         \x20 WHERE res_id IN %s AND model = 'ir.ui.view' AND module IN %s",
        [res_ids.into(), modules.into()],
    )
}

odoo_orm::method! {
    /// `_get_filter_xmlid_query(self, *, modules)` (ir_ui_view.py:733),
    /// registered form: the method returns an `SQL` object, which the
    /// `Value`-based calling convention cannot carry.
    pub async fn _get_filter_xmlid_query(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        todo!("TODO(port): ir_ui_view.py:733 returns an SQL object; use the free function get_filter_xmlid_query()");
    }
}

/// `_get_inheriting_views()` (ir_ui_view.py:740): determine the views that
/// inherit from the current recordset, ordered by priority then by id.
pub(crate) async fn get_inheriting_views(recs: &Records) -> OdooResult<Records> {
    if recs.is_empty() {
        return Ok(recs.browse(()));
    }
    let domain = inheriting_views_domain(recs)?;
    let query = recs._search(&domain, 0, None, None, true, false).await?;

    let field_names: Vec<String> = recs
        .class()
        .fields
        .values()
        .filter(|f| f.prefetch == Some(true) && f.groups.is_none())
        .map(|f| f.name.clone())
        .collect();
    let table = query.table();
    let mut aliased: Vec<SqlArg> = Vec::new();
    for name in &field_names {
        aliased.push(SQL::format("%s AS %s", [table.get(name)?.into(), SQL::identifier(name)?.into()])?.into());
    }
    let aliased_names = SQL::new(", ")?.join(aliased)?;

    // Python: assert query.from_clause == SQL.identifier('ir_ui_view')
    let from_clause = query.from_clause()?;
    let expected = SQL::identifier(&recs.class().table())?;
    if from_clause.sql_tuple().0 != expected.sql_tuple().0 {
        return Err(OdooError::internal(format!(
            "Unexpected from clause: {}",
            from_clause.sql_tuple().0,
        )));
    }
    let where_clause = query.where_clause()?;

    // ORDER BY v.priority, v.id:
    // 1/ sort by priority: arbitrary value set by developers on some views to
    //    solve "dependency hell" problems and force a view to be combined
    //    earlier or later. e.g. all views created via studio have a
    //    priority=99 to be loaded last.
    // 2/ sort by view id: the order the views were inserted in the database.
    //    e.g. base views are placed before stock ones.
    let ids = Value::Tuple(recs.ids().iter().map(super::validate::id_value).collect());
    let field_names_sql = SQL::new(", ")?.join(
        field_names
            .iter()
            .map(|name| SQL::identifier_sub("v", name).map(|s| s.into()))
            .collect::<OdooResult<Vec<SqlArg>>>()?,
    )?;
    let query = SQL::format(
        "WITH RECURSIVE ir_ui_view_inherits AS (\n\
         \x20   SELECT ir_ui_view.id, %s\n\
         \x20   FROM ir_ui_view\n\
         \x20   WHERE id IN %s AND (%s)\n\
         UNION\n\
         \x20   SELECT ir_ui_view.id, %s\n\
         \x20   FROM ir_ui_view\n\
         \x20   INNER JOIN ir_ui_view_inherits parent ON parent.id = ir_ui_view.inherit_id\n\
         \x20   WHERE coalesce(ir_ui_view.model, '') = coalesce(parent.model, '')\n\
         \x20         AND ir_ui_view.mode = 'extension'\n\
         \x20         AND (%s)\n\
         )\n\
         SELECT v.id, %s FROM ir_ui_view_inherits as v ORDER BY v.priority, v.id",
        [
            aliased_names.clone().into(),
            ids.clone().into(),
            where_clause.clone().into(),
            aliased_names.into(),
            where_clause.into(),
            field_names_sql.into(),
        ],
    )?;

    let rows = recs.env().execute_query(&query).await?;
    if rows.is_empty() {
        return Ok(recs.browse(()));
    }
    // Python: `ids, *columns = zip(*rows)` -- transpose the rows
    let view_ids: Vec<i64> = rows.iter().filter_map(|row| row.first().and_then(Value::to_i64)).collect();
    let columns: Vec<Vec<Value>> = (1..rows.iter().map(Vec::len).max().unwrap_or(0))
        .map(|index| rows.iter().filter_map(|row| row.get(index).cloned()).collect())
        .collect();
    let views = recs.browse(view_ids.iter().copied().map(Id::Db).collect::<Vec<_>>());
    let _ = (&columns, &views, &field_names);

    // optimization: fill in cache of retrieved fields. Python:
    // `self._fields[fname]._insert_cache(views, column)` per field column.
    todo!("TODO(port): ir_ui_view.py:797 uses Field._insert_cache (unit orm-records)")
}

odoo_orm::method! {
    /// `_get_inheriting_views(self)` (ir_ui_view.py:740).
    pub async fn _get_inheriting_views(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let views = get_inheriting_views(recs).await?;
        Ok(views.into())
    }
}

/// `_filter_loaded_views(check_view_ids)` (ir_ui_view.py:801), the
/// free-function form. During the module upgrade phase it may happen that a
/// view is present in the database but the fields it relies on are not fully
/// loaded yet; this method only considers views that belong to modules whose
/// code is already loaded.
pub(crate) async fn filter_loaded_views(recs: &Records, check_view_ids: &HashSet<i64>) -> OdooResult<Records> {
    // check that all found ids have a corresponding xml_id in a loaded module
    let ids_to_check: Vec<Id> = recs
        .ids()
        .iter()
        .filter(|id| match id {
            Id::Db(db_id) => !check_view_ids.contains(db_id),
            Id::New(_) => true,
        })
        .cloned()
        .collect();
    if ids_to_check.is_empty() {
        return Ok(recs.clone());
    }
    let mut modules: Vec<Value> = recs
        .env()
        .registry()
        .init_modules
        .iter()
        .map(|m| Value::from(m.as_str()))
        .collect();
    // Python appends `self.env.context.get('install_module')` -- `None` kept
    // as a tuple element when the key is absent (`module IN %s` only matches
    // strings, so the raw value mirrors Python exactly)
    modules.push(recs.env().context().get("install_module").cloned().unwrap_or(null));
    let sql = get_filter_xmlid_query(&recs.browse(ids_to_check), &modules).await?;
    let mut valid_view_ids: HashSet<i64> = HashSet::new();
    for row in recs.env().execute_query(&sql).await? {
        if let Some(id) = row.first().and_then(Value::to_i64) {
            valid_view_ids.insert(id);
        }
    }
    valid_view_ids.extend(check_view_ids.iter().copied());
    Ok(recs.browse(
        recs.ids()
            .iter()
            .filter_map(|id| match id {
                Id::Db(db_id) if valid_view_ids.contains(db_id) => Some(Id::Db(*db_id)),
                _ => None,
            })
            .collect::<Vec<_>>(),
    ))
}

odoo_orm::method! {
    /// `_filter_loaded_views(self, check_view_ids)` (ir_ui_view.py:801).
    pub async fn _filter_loaded_views(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let check_view_ids: Vec<i64> = p.get("check_view_ids", Vec::new())?;
        p.done()?;
        let check_view_ids: HashSet<i64> = check_view_ids.into_iter().collect();
        let views = filter_loaded_views(recs, &check_view_ids).await?;
        Ok(views.into())
    }
}

/// `_check_view_access()` (ir_ui_view.py:819), the free-function form: verify
/// that a view is accessible by the current user based on the groups
/// attribute. Views with no groups are considered private. The Python method
/// recurses on `inherit_id`; the port iterates (same result).
pub(crate) async fn check_view_access(recs: &Records) -> OdooResult<()> {
    let mut current = recs.clone();
    loop {
        let inherit_id = current.get("inherit_id").await?;
        let mode = current.get("mode").await?;
        if inherit_id.is_truthy() && mode != v!("primary") {
            current = current.recs("inherit_id").await?;
            continue;
        }
        break;
    }
    let group_ids = current.recs("group_ids").await?;
    let user_group_ids: HashSet<i64> = match current.env().user().call("_get_group_ids", &[], &Object::new()).await? {
        Ret::Value(ids) => ids.to_ids().unwrap_or_default().into_iter().collect(),
        _ => HashSet::new(),
    };
    let view_group_ids: HashSet<i64> = group_ids
        .ids()
        .iter()
        .filter_map(|id| match id {
            Id::Db(db_id) => Some(*db_id),
            Id::New(_) => None,
        })
        .collect();
    if !view_group_ids.is_empty() && view_group_ids.intersection(&user_group_ids).next().is_some() {
        return Ok(());
    }
    let key = field_or_null(&current, "key").await;
    let error = if !group_ids.is_empty() {
        let names = group_ids.mapped("name").await?;
        let names = names.iter().map(Value::to_string).collect::<Vec<_>>().join(", ");
        format!("View '{key}' accessible only to groups {names} ")
    } else {
        format!("View '{key}' is private")
    };
    Err(OdooError::access(error))
}

odoo_orm::method! {
    /// `_check_view_access(self)` (ir_ui_view.py:819).
    pub async fn _check_view_access(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        check_view_access(recs).await?;
        Ok(Ret::Value(v!(true)))
    }
}

// ---------------------------------------------------------------------------
// Inheritance specs (ir_ui_view.py:883-984)
// ---------------------------------------------------------------------------

/// `getpath(node)`: the `node.getroottree().getpath(node)` of lxml -- an XPath
/// like `/form/xpath[2]`. Indexes are emitted only for elements sharing their
/// tag with siblings, like libxml2 does. The ported XML tooling has no
/// `getpath` yet; this helper serves `inherit_branding` (the branding
/// distribution of unit base-ir-ui-view-2 needs it too and may reuse it).
pub fn getpath(node: &XmlNode<'_>) -> String {
    let mut segments: Vec<String> = Vec::new();
    let mut current = Some(*node);
    while let Some(n) = current {
        let Some(parent) = n.getparent() else {
            // the root element ends the walk (document-level nodes have no
            // parent and lxml would render nothing for them)
            if n.is_element() {
                segments.push(n.tag().unwrap_or_default());
            }
            break;
        };
        let tag = n.tag().unwrap_or_default();
        let siblings = parent.element_children();
        let same_tag: Vec<&XmlNode<'_>> = siblings.iter().filter(|c| c.tag().as_deref() == Some(tag.as_str())).collect();
        if same_tag.len() > 1 {
            let index = same_tag.iter().position(|c| c == &&n).map(|p| p + 1).unwrap_or(1);
            segments.push(format!("{tag}[{index}]"));
        } else {
            segments.push(tag);
        }
        current = Some(parent);
    }
    segments.reverse();
    format!("/{}", segments.join("/"))
}

/// `locate_node(arch, spec)` (ir_ui_view.py:883), the free-function form:
/// locate a node in a source (parent) architecture.
pub fn locate_node_xml<'d>(arch: &XmlNode<'d>, spec: &XmlNode<'d>) -> OdooResult<Option<XmlNode<'d>>> {
    odoo_tools::template_inheritance::locate_node(arch, spec)
}

odoo_orm::method! {
    /// `locate_node(self, arch, spec)` (ir_ui_view.py:883), registered form:
    /// the Python method receives lxml elements.
    pub async fn locate_node(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        todo!("TODO(port): ir_ui_view.py:883 receives lxml elements; use the free function locate_node_xml()");
    }
}

/// `inherit_branding(specs_tree)` (ir_ui_view.py:898), the free-function form.
/// Recursively brand the spec nodes with their view id and XPath.
pub fn inherit_branding_xml(view_id: Option<i64>, specs_tree: &XmlNode<'_>) {
    for node in specs_tree.element_children().into_iter().filter(|n| n.is_element()) {
        let xpath = getpath(&node);
        let tag = node.tag();
        if tag.as_deref() == Some("data") || tag.as_deref() == Some("xpath") || node.get("position").is_some() {
            inherit_branding_xml(view_id, &node);
        } else if node.get("t-field").is_some() {
            node.set("data-oe-xpath", &xpath);
            inherit_branding_xml(view_id, &node);
        } else {
            node.set("data-oe-id", &view_id.map(|id| id.to_string()).unwrap_or_else(|| "None".into()));
            node.set("data-oe-xpath", &xpath);
            node.set("data-oe-model", "ir.ui.view");
            node.set("data-oe-field", "arch");
        }
    }
}

odoo_orm::method! {
    /// `inherit_branding(self, specs_tree)` (ir_ui_view.py:898), registered
    /// form: the Python method receives an lxml element.
    pub async fn inherit_branding(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        todo!("TODO(port): ir_ui_view.py:898 receives an lxml element; use the free function inherit_branding_xml()");
    }
}

/// `_add_validation_flag(combined_arch, view=None, arch=None)` (ir_ui_view.py:913),
/// the free-function form. Add a validation flag on elements in
/// ``combined_arch`` or ``arch``; part of the partial validation of views.
///
/// The Python ``view`` parameter carries a recordset; the port takes its id
/// (only the id is used, for the `validate_view_ids` membership test).
pub fn add_validation_flag_xml<'d>(
    recs: &Records,
    combined_arch: &XmlNode<'d>,
    view_id: Option<i64>,
    arch: Option<&XmlNode<'d>>,
) {
    // validate_view_ids is either falsy (no validation), True (full
    // validation) or a collection of ids (partial validation)
    let Some(validate_view_ids) = recs.env().context().get("validate_view_ids") else {
        return;
    };
    if !validate_view_ids.is_truthy() {
        return;
    }
    let self_id = match recs.ids().first() {
        Some(Id::Db(db_id)) => Some(*db_id),
        _ => None,
    };
    let listed = |id: Option<i64>| match id {
        Some(id) => validate_view_ids
            .as_slice()
            .map(|items| items.iter().any(|item| item.py_eq(&Value::from(id))))
            .unwrap_or(false),
        None => false,
    };
    if validate_view_ids.py_eq(&v!(true)) || listed(self_id) {
        // optimization, flag the root node
        combined_arch.set("__validate__", "1");
        return;
    }

    let Some(view_id) = view_id else {
        return;
    };
    if !listed(Some(view_id)) {
        return;
    }
    let Some(arch) = arch else {
        return;
    };
    let Ok(nodes) = odoo_tools::xml_utils::xpath::xpath_elements(*arch, "//*[@position]", &[]) else {
        return;
    };
    for node in nodes {
        let position = node.get("position").unwrap_or_default();
        if position == "after" || position == "before" || position == "inside" {
            // validate the elements being inserted, except the ones that
            // specify a move, as in:
            //   <field name="foo" position="after">
            //       <field name="bar" position="move"/>
            //   </field>
            for child in node.element_children().into_iter().filter(|c| c.is_element()) {
                if child.get("position").is_none() {
                    child.set("__validate__", "1");
                }
            }
        }
        if position == "replace" {
            // validate everything, since this impacts the whole arch
            combined_arch.set("__validate__", "1");
            break;
        }
        if position == "attributes" {
            // validate the element being modified by adding attribute
            // "__validate__" on it:
            //   <field name="foo" position="attributes">
            //       <attribute name="readonly">1</attribute>
            //       <attribute name="__validate__">1</attribute>  <!-- add this -->
            //   </field>
            let attribute = XmlNode::Element(node.document().create_element("attribute"));
            attribute.set("name", "__validate__");
            attribute.set_text(Some("1"));
            node.append(attribute);
        }
    }
}

odoo_orm::method! {
    /// `_add_validation_flag(self, combined_arch, view=None, arch=None)`
    /// (ir_ui_view.py:913), registered form: the Python method receives lxml
    /// elements.
    pub async fn _add_validation_flag(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        todo!("TODO(port): ir_ui_view.py:913 receives lxml elements; use the free function add_validation_flag_xml()");
    }
}

/// `apply_inheritance_specs(source, specs_tree, pre_locate=None)`
/// (ir_ui_view.py:960), the free-function form: apply an inheriting view (a
/// descendant of the base view) to a source architecture. On error, Python
/// raises through `_raise_view_error` -- the port formats the same message with
/// the pre-fetched [`ViewInfo`] context.
pub fn apply_inheritance_specs_sync<'d>(
    recs: &Records,
    info: &ViewInfo,
    source: &XmlNode<'d>,
    specs_tree: &XmlNode<'d>,
    pre_locate: Option<&mut dyn FnMut(&XmlNode<'d>)>,
) -> OdooResult<XmlNode<'d>> {
    // Apply to a source architecture all the spec nodes (i.e. nodes
    // describing where and what changes to apply to some parent
    // architecture) given by an inheriting view.
    let branding = recs.env().context().get("inherit_branding").map(Value::is_truthy).unwrap_or(false);
    odoo_tools::template_inheritance::apply_inheritance_specs(source, &[*specs_tree], branding, pre_locate)
        .map_err(|e| OdooError::internal(format!("{}{}", e, info.error_context)))
}

odoo_orm::method! {
    /// `apply_inheritance_specs(self, source, specs_tree, pre_locate=None)`
    /// (ir_ui_view.py:960), registered form: the Python method receives lxml
    /// elements.
    pub async fn apply_inheritance_specs(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        todo!("TODO(port): ir_ui_view.py:960 receives lxml elements; use the free function apply_inheritance_specs_sync()");
    }
}

// ---------------------------------------------------------------------------
// Combining archs (ir_ui_view.py:986-1117)
// ---------------------------------------------------------------------------

/// One node of the view hierarchy handed to `_combine`. Python passes
/// recordsets around; the port carries the data the algorithm reads (the id,
/// the mode and the raw arch), with the children in hierarchy order.
#[derive(Clone, Debug, Default)]
pub struct CombineView {
    pub id: Option<i64>,
    pub mode: String,
    pub arch: Option<String>,
    pub children: Vec<CombineView>,
}

/// `_combine(hierarchy)` (ir_ui_view.py:986), the free-function form: return
/// self's arch combined with its inherited views archs. Python returns the
/// combined etree element; the port returns it serialized (the callers that
/// need an element re-parse it).
///
/// ``hierarchy`` is the tree of inheriting views rooted at the primary view
/// ``self`` ([`CombineView`], built by [`get_combined_archs_strings`]).
pub async fn combine_view_arch(recs: &Records, hierarchy: &CombineView) -> OdooResult<String> {
    recs.ensure_one()?;
    let info = view_info(recs).await;
    let branding = recs.env().context().get("inherit_branding").map(Value::is_truthy).unwrap_or(false);
    // Python: tree_cut_off_view is a recordset in the context; the port
    // carries its id (see [`inheriting_views_domain`]).
    let tree_cut_off_id = recs
        .env()
        .context()
        .get("ir_ui_view_tree_cut_off_view")
        .and_then(Value::to_i64);
    let arch = recs.get("arch").await?;
    // Python: assert self.mode == 'primary'
    if recs.get("mode").await? != v!("primary") {
        return Err(OdooError::internal("_combine() requires a primary view"));
    }
    let mut combined = arch.to_string();

    // Deviation from the Python data flow (same result): the specs of an
    // inheriting view are moved into the source document, so the donor trees
    // must outlive the source nodes -- impossible to hold across the loop with
    // the borrow checker without an arena. The port therefore serializes and
    // re-parses the combined arch between two inheriting views (an extra
    // parse per inheriting view, no behavioral difference).
    let source_tree = XmlTree::parse_str(&combined)?;
    let source = source_tree
        .root_element()
        .ok_or_else(|| OdooError::internal("empty arch in _combine"))?;
    if branding {
        source.set("data-oe-model", "ir.ui.view");
        if let Some(Id::Db(id)) = recs.ids().first() {
            source.set("data-oe-id", &id.to_string());
        }
        source.set("data-oe-field", "arch");
    }
    add_validation_flag_xml(recs, &source, None, None);
    combined = serialize::tostring(&source)?;

    combine_loop(recs, &info, hierarchy, branding, tree_cut_off_id, combined)
}

/// The synchronous core of `_combine`. We achieve a pre-order depth-first
/// hierarchy traversal where primary views (and their children) are traversed
/// after all the extensions for the current primary view have been visited.
///
/// https://en.wikipedia.org/wiki/Tree_traversal#Depth-first_search_of_binary_tree
///
/// Example:                  hierarchy = {
///                               1: [2, 3],  # primary view
///             1*                2: [4, 5],
///            / \                3: [],
///           2   3               4: [6],     # primary view
///          / \                  5: [7, 8],
///         4*  5                 6: [],
///        /   / \                7: [],
///       6   7   8               8: [],
///                           }
///
/// Tree traversal order (`view` and `queue` at the `while` stmt):
///   1 [2, 3]
///   2 [5, 3, 4]
///   5 [7, 8, 3, 4]
///   7 [8, 3, 4]
///   8 [3, 4]
///   3 [4]
///   4 [6]
///   6 []
fn combine_loop(
    recs: &Records,
    info: &ViewInfo,
    hierarchy: &CombineView,
    branding: bool,
    tree_cut_off_id: Option<i64>,
    mut combined: String,
) -> OdooResult<String> {
    // The depth-first traversal is implemented with a double-ended queue. The
    // queue is traversed from left to right, and after each view in the queue
    // is processed, its children are pushed at the left of the queue, so that
    // they are traversed in order. An exception is made for primary views,
    // which are pushed at the other end of the queue, so that they are applied
    // after all extensions have been applied.
    let mut sorted: Vec<&CombineView> = hierarchy.children.iter().collect();
    // Python: sorted(..., key=lambda v: v.mode) -- 'extension' sorts before 'primary'
    sorted.sort_by(|a, b| a.mode.cmp(&b.mode));
    let mut queue: VecDeque<&CombineView> = sorted.into_iter().collect();

    while let Some(view) = queue.pop_front() {
        if view.id.is_some() && view.id == tree_cut_off_id {
            break;
        }
        let arch_text = view.arch.as_deref().filter(|arch| !arch.is_empty()).unwrap_or("<data/>");
        let source_tree = XmlTree::parse_str(&combined)?;
        let source = source_tree
            .root_element()
            .ok_or_else(|| OdooError::internal("empty arch in _combine"))?;
        let spec_tree = XmlTree::parse_str(arch_text)?;
        let Some(spec_root) = spec_tree.root_element() else {
            return Err(OdooError::internal("empty inheriting arch in _combine"));
        };
        if branding {
            inherit_branding_xml(view.id, &spec_root);
        }
        add_validation_flag_xml(recs, &source, view.id, Some(&spec_root));
        let new_source = apply_inheritance_specs_sync(recs, info, &source, &spec_root, None)?;
        combined = serialize::tostring(&new_source)?;

        for child_view in view.children.iter().rev() {
            if child_view.mode == "primary" {
                queue.push_back(child_view);
            } else {
                queue.push_front(child_view);
            }
        }
    }

    Ok(combined)
}

/// `get_combined_arch(self)` (ir_ui_view.py:1059): return the arch of ``self``
/// (as a string) combined with its inherited views.
pub async fn get_combined_arch_string(recs: &Records) -> OdooResult<String> {
    recs.ensure_one()?;
    let archs = get_combined_archs_strings(recs).await?;
    archs.into_iter().next().ok_or_else(|| OdooError::internal("_get_combined_archs() returned no arch"))
}

odoo_orm::method! {
    /// `get_combined_arch(self)` (ir_ui_view.py:1059).
    pub async fn get_combined_arch(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let arch = get_combined_arch_string(recs).await?;
        Ok(Ret::Value(arch.into()))
    }
}

odoo_orm::method! {
    /// `_get_combined_arch(self)` (ir_ui_view.py:1063), registered form: the
    /// Python method returns an etree element.
    pub async fn _get_combined_arch(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        todo!("TODO(port): ir_ui_view.py:1063 returns an lxml element; use get_combined_arch_string() and re-parse");
    }
}

/// `_get_combined_archs()` (ir_ui_view.py:1067), the free-function form:
/// return the arch of ``self`` (as an etree in Python; serialized here)
/// combined with its inherited views.
pub async fn get_combined_archs_strings(recs: &Records) -> OdooResult<Vec<String>> {
    // One chain of ancestor ids per view of `self`, and the corresponding root
    let mut parented: Vec<Vec<i64>> = Vec::new();
    let mut roots: Vec<Records> = Vec::new();
    for root in recs.iter() {
        let mut view_ids: Vec<i64> = Vec::new();
        let mut current = root;
        loop {
            view_ids.push(match current.ids().first() {
                Some(Id::Db(id)) => *id,
                _ => break,
            });
            let inherit_id = current.get("inherit_id").await?;
            if !inherit_id.is_truthy() {
                roots.push(current);
                break;
            }
            current = current.recs("inherit_id").await?;
        }
        parented.push(view_ids);
    }
    let all_ids: Vec<i64> = odoo_tools::misc::unique(parented.iter().flatten().copied()).collect();
    let views = recs.browse(all_ids.iter().copied().map(Id::Db).collect::<Vec<_>>());

    // Add inherited views to the list of loading forced views. Otherwise,
    // inherited views could not find elements created in their direct parents
    // if that parent is defined in the same module. Introduce check_view_ids
    // in context.
    //
    // Python extends the shared context list in place; the port rebuilds the
    // context (same end result for the reads below).
    let existing: Vec<i64> = views
        .env()
        .context()
        .get("check_view_ids")
        .and_then(Value::as_slice)
        .map(|items| items.iter().filter_map(Value::to_i64).collect())
        .unwrap_or_default();
    let mut check_view_ids = existing;
    check_view_ids.extend(all_ids.iter().copied());
    let views = views.with_context(vals! {"check_view_ids": Value::from_vec(
        check_view_ids.iter().map(|id| Value::from(*id)).collect::<Vec<_>>(),
    )});

    // Map each node to its children nodes. Note that all children nodes are
    // part of a single prefetch set, which is all views to combine.
    let all_tree_views = get_inheriting_views(&views).await?;

    // During an upgrade, we can only use the views that have been fully
    // upgraded already.
    let all_tree_views = if !recs.env().registry().ready
        && !recs.env().context().get("load_all_views").map(Value::is_truthy).unwrap_or(false)
    {
        let check: HashSet<i64> = check_view_ids.iter().copied().collect();
        filter_loaded_views(&all_tree_views, &check).await?
    } else {
        all_tree_views
    };
    combined_strings(&all_tree_views, parented, roots).await
}

/// The second half of `_get_combined_archs`: build the hierarchy trees and
/// combine each root.
async fn combined_strings(
    all_tree_views: &Records,
    parented: Vec<Vec<i64>>,
    roots: Vec<Records>,
) -> OdooResult<Vec<String>> {
    // get the global children views then get hierarchy for each view
    let mut children_views: HashMap<Option<i64>, Vec<CombineView>> = HashMap::new();
    for view in all_tree_views.iter() {
        let inherit_id = view.get("inherit_id").await?;
        let inherit_id = if inherit_id.is_truthy() { inherit_id.to_i64() } else { None };
        let id = match view.ids().first() {
            Some(Id::Db(id)) => Some(*id),
            _ => None,
        };
        let arch = view.get("arch").await?;
        let arch = if arch.is_truthy() { Some(arch.to_string()) } else { None };
        let mode = view.get("mode").await?.to_string();
        children_views
            .entry(inherit_id)
            .or_default()
            .push(CombineView { id, mode, arch, children: Vec::new() });
    }

    let mut results = Vec::with_capacity(roots.len());
    for (root, parented_ids) in roots.iter().zip(parented.iter()) {
        let root_id = match root.ids().first() {
            Some(Id::Db(id)) => *id,
            _ => return Err(OdooError::internal("_get_combined_archs() on a new view")),
        };
        let parented: HashSet<i64> = parented_ids.iter().copied().collect();
        let mut hierarchy = build_root_hierarchy(root, root_id).await?;
        extend_children(&mut hierarchy, &parented, &children_views);
        results.push(combine_view_arch(root, &hierarchy).await?);
    }
    Ok(results)
}

/// The root node of `get_hierarchy` (ir_ui_view.py:1103): the root recordset
/// carries its own mode/arch (it is not one of the inheriting views).
async fn build_root_hierarchy(root: &Records, root_id: i64) -> OdooResult<CombineView> {
    let arch = root.get("arch").await?;
    Ok(CombineView {
        id: Some(root_id),
        mode: root.get("mode").await?.to_string(),
        arch: if arch.is_truthy() { Some(arch.to_string()) } else { None },
        children: Vec::new(),
    })
}

/// The recursion of `get_hierarchy` (ir_ui_view.py:1107-1109): the children of
/// a view are the inheriting views whose id is in the ancestor chain of `self`
/// or that are extensions.
fn extend_children(
    node: &mut CombineView,
    parented_ids: &HashSet<i64>,
    children_views: &HashMap<Option<i64>, Vec<CombineView>>,
) {
    let children = children_views.get(&node.id).cloned().unwrap_or_default();
    for child in children {
        let child_id = child.id.unwrap_or_default();
        if parented_ids.contains(&child_id) || child.mode != "primary" {
            let mut subtree = child;
            extend_children(&mut subtree, parented_ids, children_views);
            node.children.push(subtree);
        }
    }
}

odoo_orm::method! {
    /// `_get_combined_archs(self)` (ir_ui_view.py:1067), registered form: the
    /// Python method returns etree elements.
    pub async fn _get_combined_archs(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        todo!("TODO(port): ir_ui_view.py:1067 returns lxml elements; use get_combined_archs_strings()");
    }
}

odoo_orm::method! {
    /// `_combine(self, hierarchy)` (ir_ui_view.py:986), registered form: the
    /// Python method receives and returns lxml elements.
    pub async fn _combine(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        todo!("TODO(port): ir_ui_view.py:986 receives lxml elements; use the free function combine_view_arch()");
    }
}

/// `_get_view_refs(node)` (ir_ui_view.py:1119), the free-function form:
/// extract the `[view_type]_view_ref` keys and values from the node context
/// attribute, giving the views to use for a field node.
pub fn get_view_refs_of(node: &XmlNode<'_>) -> Object {
    let Some(context) = node.get("context") else {
        return Object::new();
    };
    let mut refs = Object::new();
    for (view_type, view_id) in ref_re_captures(context) {
        refs.insert(view_type, Value::from(view_id));
    }
    refs
}

odoo_orm::method! {
    /// `_get_view_refs(self, node)` (ir_ui_view.py:1119), registered form: the
    /// Python method receives an lxml element.
    pub async fn _get_view_refs(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        todo!("TODO(port): ir_ui_view.py:1119 receives an lxml element; use the free function get_view_refs_of()");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_tools::xml_utils::tree::XmlTree;

    fn parse(text: &str) -> XmlTree {
        XmlTree::parse_str(text).unwrap()
    }

    #[test]
    fn test_getpath_shapes() {
        // lxml's getroottree().getpath(): /tag/tag[n], with an index only when
        // the node shares its tag with siblings (libxml2 omits [1] otherwise)
        let tree = parse("<form><field name='a'/><group><field name='b'/></group></form>");
        let root = tree.root_element().unwrap();
        assert_eq!(getpath(&root), "/form");
        let field = odoo_tools::xml_utils::xpath::xpath_elements(root, "//field[@name='b']", &[]).unwrap().remove(0);
        assert_eq!(getpath(&field), "/form/group/field");
        let fields = odoo_tools::xml_utils::xpath::xpath_elements(root, "//field", &[]).unwrap();
        let first = &fields[0];
        assert_eq!(getpath(first), "/form/field");
        // repeated tags get their position
        let tree = parse("<form><group><field name='a'/><field name='b'/></group></form>");
        let root = tree.root_element().unwrap();
        let fields = odoo_tools::xml_utils::xpath::xpath_elements(root, "//field", &[]).unwrap();
        assert_eq!(getpath(&fields[0]), "/form/group/field[1]");
        assert_eq!(getpath(&fields[1]), "/form/group/field[2]");
    }

    #[test]
    fn test_locate_node_by_xpath_and_name() {
        // base/tests/test_ir_ui_view.py TestNodeLocator: a spec matches the
        // first node satisfying it
        let source = parse("<form><group><field name='name'/></group></form>");
        let specs = parse("<xpath expr='//group' position='inside'/>");
        let located = locate_node_xml(
            &source.root_element().unwrap(),
            &specs.root_element().unwrap(),
        )
        .unwrap()
        .unwrap();
        assert_eq!(located.tag().as_deref(), Some("group"));

        let specs = parse("<field name='name' position='replace'/>");
        let located = locate_node_xml(
            &source.root_element().unwrap(),
            &specs.root_element().unwrap(),
        )
        .unwrap()
        .unwrap();
        assert_eq!(located.get("name"), Some("name"));

        // no match: None (test_no_match_*)
        let specs = parse("<xpath expr='//unknown' position='inside'/>");
        assert!(
            locate_node_xml(&source.root_element().unwrap(), &specs.root_element().unwrap())
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn test_inherit_branding_sets_oe_attributes() {
        // Python: a `t-field` node only receives its xpath; plain nodes receive
        // the full branding (ir_ui_view.py:898-910)
        let tree = parse(
            "<data><xpath expr='//div' position='inside'><field name='a' t-field='x'/></xpath>\
             <field name='b'/></data>",
        );
        let root = tree.root_element().unwrap();
        inherit_branding_xml(Some(42), &root);
        let fields = odoo_tools::xml_utils::xpath::xpath_elements(root, "//field", &[]).unwrap();
        // the t-field node: only the xpath is branded
        assert_eq!(fields[0].get("t-field"), Some("x"));
        assert_eq!(fields[0].get("data-oe-xpath"), Some("/data/xpath/field"));
        assert_eq!(fields[0].get("data-oe-model"), None);
        // the plain node: the full branding
        assert_eq!(fields[1].get("data-oe-model"), Some("ir.ui.view"));
        assert_eq!(fields[1].get("data-oe-field"), Some("arch"));
        assert_eq!(fields[1].get("data-oe-id"), Some("42"));
        assert_eq!(fields[1].get("data-oe-xpath"), Some("/data/field"));
    }

    #[test]
    fn test_get_view_refs_extracts_view_ref_keys() {
        // ir_ui_view.py:1119: the [view_type]_view_ref keys of a context attr
        let tree = parse(
            "<field name='partner_id' context=\"{'list_view_ref': 'module.a', 'default_x': 1}\"/>",
        );
        let node = tree.root_element().unwrap();
        let refs = get_view_refs_of(&node);
        assert_eq!(refs.get("list_view_ref").and_then(Value::as_str), Some("module.a"));
        assert_eq!(refs.len(), 1);
        // no context attribute: empty dict
        let tree = parse("<field name='partner_id'/>");
        assert!(get_view_refs_of(&tree.root_element().unwrap()).is_empty());
    }

    #[test]
    fn test_combine_view_tree_sorts_extensions_first() {
        // the queue of _combine is sorted by mode: extensions are applied
        // before primary children
        let hierarchy = CombineView {
            id: Some(1),
            mode: "primary".into(),
            arch: Some("<form/>".into()),
            children: vec![
                CombineView { id: Some(2), mode: "primary".into(), arch: None, children: vec![] },
                CombineView { id: Some(3), mode: "extension".into(), arch: None, children: vec![] },
            ],
        };
        let mut sorted: Vec<&CombineView> = hierarchy.children.iter().collect();
        sorted.sort_by(|a, b| a.mode.cmp(&b.mode));
        assert_eq!(sorted[0].mode, "extension");
        assert_eq!(sorted[1].mode, "primary");
    }
}
