//! Port of `odoo/addons/html_editor/models/ir_ui_view.py` (unit
//! html_editor-mdl-diff_utils): the view hierarchy walk used by the
//! translation mechanism, SEO and optional templates.
//!
//! The Python `_views_get` recursion passes the `__views_get_original_hierarchy`
//! list **by reference** through the environment context: the walk up to the
//! root view appends ids that the nested `_view_get_inherited_children` reads.
//! The port threads that list as a shared `Mutex` through the recursion —
//! the dynamic-call entry points (`@api.model` methods) build it from the
//! context, like the Python reads it there.

use std::sync::{Arc, Mutex};

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::identifiers::Id;
use odoo_orm::method::Method;
use odoo_orm::prelude::*;

// _logger = logging.getLogger(__name__) — the module logs one warning.
fn _logger() -> odoo::logging::Logger {
    odoo::logging::Logger::new("odoo.addons.html_editor.ir_ui_view")
}

/// `ir.ui.view` extension (`models.Model`, `_inherit = 'ir.ui.view'`).
pub struct IrUiView;

impl ModelDef for IrUiView {
    fn module(&self) -> &'static str {
        "html_editor"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.ui.view"])
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model
            Method::new("_view_get_inherited_children", _view_get_inherited_children).model(),
            // @api.model
            Method::new("_views_get", _views_get).model(),
            // @api.model
            Method::new("get_related_views", get_related_views).model(),
        ]
    }
}

/// The `view_id` argument of `_views_get`: a record (the recursion passes the
/// view recordset) or a template key (an id or an xmlid, crossed as a
/// `Value`).
enum ViewArg<'a> {
    Record(Records),
    Key(&'a Value),
}

odoo_orm::method! {
    /// `@api.model _view_get_inherited_children(self, view)`
    /// (ir_ui_view.py:16): the inheriting extensions of ``view``, or every
    /// child when `no_primary_children` is not set.
    ///
    /// The `view` record crosses the dynamic call as its `[model_name, id]`
    /// reference (a `Records` cannot travel through `call`, contract §14); a
    /// bare id browses the model of `self`.
    async fn _view_get_inherited_children(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let view_value: Value = p.get("view", null)?;
        p.done()?;
        let view = record_arg(recs, &view_value)?;
        let original_hierarchy = Mutex::new(original_hierarchy_of(recs));
        Ok(Ret::Records(
            view_get_inherited_children_impl(recs, &view, &original_hierarchy).await?,
        ))
    }
}

/// The body of `_view_get_inherited_children` (shared with the `_views_get`
/// recursion, which passes the shared hierarchy list through).
async fn view_get_inherited_children_impl(
    recs: &Records,
    view: &Records,
    original_hierarchy: &Mutex<Vec<Id>>,
) -> OdooResult<Records> {
    // if self.env.context.get('no_primary_children', False): ...
    if recs
        .env()
        .context()
        .get("no_primary_children")
        .is_some_and(Value::is_truthy)
    {
        let hierarchy: Vec<Id> = original_hierarchy.lock().expect("original_hierarchy lock").clone();
        // view.inherit_children_ids.filtered(
        //     lambda extension: extension.mode != 'primary'
        //                       or extension.id in original_hierarchy)
        let children = view.recs("inherit_children_ids").await?;
        let mut kept: Vec<Id> = Vec::new();
        for extension in children.iter() {
            let mode = extension.get("mode").await?;
            let id = extension.id()?;
            if mode.as_str() != Some("primary") || hierarchy.contains(&id) {
                kept.push(id);
            }
        }
        return Ok(children.browse(kept));
    }
    // return view.inherit_children_ids
    view.recs("inherit_children_ids").await
}

odoo_orm::method! {
    /// `@api.model _views_get(self, view_id, get_children=True, bundles=False, root=True, visited=None)`
    /// (ir_ui_view.py:26): for a given view ``view_id``, should return:
    ///
    /// * the view itself (starting from its top most parent)
    /// * all views inheriting from it, enabled or not
    ///   - but not the optional children of a non-enabled child
    /// * all views called from it (via t-call)
    ///
    /// :returns: recordset of ir.ui.view
    ///
    /// The `view_id` crosses the dynamic call as its key value (an id or an
    /// xmlid — the Python recordset form only exists for the in-process
    /// recursion, which calls the implementation below directly).
    async fn _views_get(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let view_id: Value = p.get("view_id", null)?;
        let get_children: bool = p.get("get_children", true)?;
        let bundles: bool = p.get("bundles", false)?;
        let root: bool = p.get("root", true)?;
        let visited: Option<Value> = p.opt("visited")?;
        p.done()?;

        let visited: Vec<Id> = visited
            .as_ref()
            .and_then(Value::as_slice)
            .map(|items| items.iter().filter_map(|item| Id::from_value(item).ok()).collect())
            .unwrap_or_default();
        let original_hierarchy = Mutex::new(original_hierarchy_of(recs));
        Ok(Ret::Records(
            views_get_impl(
                recs,
                ViewArg::Key(&view_id),
                get_children,
                bundles,
                root,
                &visited,
                &original_hierarchy,
            )
            .await?,
        ))
    }
}

/// The body of `_views_get` (the recursion calls it directly with record
/// arguments).
async fn views_get_impl(
    recs: &Records,
    view_id: ViewArg<'_>,
    get_children: bool,
    bundles: bool,
    root: bool,
    visited: &[Id],
    original_hierarchy: &Mutex<Vec<Id>>,
) -> OdooResult<Records> {
    // try:
    //     if isinstance(view_id, models.BaseModel): view = view_id
    //     else: view = self._get_template_view(view_id)
    // except MissingError:
    //     _logger.warning("Could not find view object with view_id '%s'", view_id)
    //     return self.env['ir.ui.view']
    let view = match view_id {
        ViewArg::Record(view) => view.clone(),
        ViewArg::Key(key) => {
            match recs.call("_get_template_view", &[key.clone()], &Object::new()).await {
                Ok(ret) => ret_records(recs, ret)?,
                Err(error) => {
                    if matches!(error, OdooError::MissingError(_)) {
                        _logger().warning(format!(
                            "Could not find view object with view_id '{}'",
                            key.to_string()
                        ));
                        return Ok(recs.model("ir.ui.view"));
                    }
                    return Err(error);
                }
            }
        }
    };

    // original_hierarchy = self.env.context.get('__views_get_original_hierarchy', [])
    // while root and view.inherit_id:
    //     original_hierarchy.append(view.id)
    //     view = view.inherit_id
    let mut view = view;
    if root {
        loop {
            let inherit_id = view.get("inherit_id").await?;
            if !inherit_id.is_truthy() {
                break;
            }
            original_hierarchy.lock().expect("original_hierarchy lock").push(view.id()?);
            view = view.recs("inherit_id").await?;
        }
    }

    let mut views_to_return = view.clone();

    // if view.arch and view.arch.strip(): ...
    let arch = view.get("arch").await?;
    if arch.is_truthy() && !arch.as_str().unwrap_or_default().trim().is_empty() {
        let arch_text = arch.as_str().unwrap_or_default();
        // (the parse and the xpath walk live in a sync helper: the sxd nodes
        // are not Send, so they must not exist across the dynamic calls below)
        let keys = arch_call_keys(arch_text, bundles)?;
        for key in keys {
            // called_view = self._get_template_view(
            //     child.get('t-call', child.get('t-call-assets')))
            let called_view =
                match recs.call("_get_template_view", &[key.clone()], &Object::new()).await {
                    Ok(ret) => ret_records(recs, ret)?,
                    Err(error) => {
                        if matches!(error, OdooError::MissingError(_)) {
                            continue;
                        }
                        return Err(error);
                    }
                };
            // if called_view and called_view not in views_to_return
            //    and called_view.id not in visited: ...
            let called_id = called_view.id()?;
            if !called_view.is_empty()
                && !views_to_return.contains(&called_view)?
                && !visited.contains(&called_id)
            {
                let nested = Box::pin(views_get_impl(
                    recs,
                    ViewArg::Record(called_view),
                    get_children,
                    bundles,
                    true,
                    // visited + views_to_return.ids
                    &extended_visited(visited, &views_to_return),
                    original_hierarchy,
                ))
                .await?;
                views_to_return = views_to_return.concat_one(&nested)?;
            }
        }
    }

    if !get_children {
        // return views_to_return.with_prefetch()  # simplify prefetching to
        // avoid memory error
        return Ok(views_to_return.with_prefetch(None));
    }

    // extensions = self._view_get_inherited_children(view)
    let extensions = view_get_inherited_children_impl(recs, &view, original_hierarchy).await?;

    // Keep children in a deterministic order regardless of their applicability
    // for extension in extensions.sorted(key=lambda v: v.id): ...
    let extensions = extensions
        .sorted_by(|extension| async move { Ok(extension.id()?.to_value()) }, false)
        .await?;
    for extension in extensions.iter() {
        // only return optional grandchildren if this child is enabled
        let extension_id = extension.id()?;
        if !visited.contains(&extension_id) {
            let active = extension.get("active").await?.is_truthy();
            let ext_views = Box::pin(views_get_impl(
                recs,
                ViewArg::Record(extension.clone()),
                active,
                bundles,
                false,
                // visited + views_to_return.ids
                &extended_visited(visited, &views_to_return),
                original_hierarchy,
            ))
            .await?;
            for ext_view in ext_views.iter() {
                if !views_to_return.contains(&ext_view)? {
                    views_to_return = views_to_return.concat_one(&ext_view)?;
                }
            }
        }
    }
    Ok(views_to_return.with_prefetch(None))
}

odoo_orm::method! {
    /// `@api.model get_related_views(self, key, bundles=False)`
    /// (ir_ui_view.py:81): get inherit view's informations of the template
    /// ``key``. returns templates info (which can be active or not)
    /// ``bundles=True`` returns also the asset bundles.
    async fn get_related_views(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let key: Value = p.get("key", null)?;
        let bundles: bool = p.get("bundles", false)?;
        p.done()?;

        // user_groups = set(self.env.user.group_ids)
        let group_ids = recs.env().user().get("group_ids").await?;
        let user_groups: std::collections::HashSet<i64> = group_ids
            .as_slice()
            .unwrap_or_default()
            .iter()
            .filter_map(Value::as_i64)
            .collect();

        // new_context = {**self.env.context, 'active_test': False}
        // new_context.pop('lang', None)
        let mut new_context = recs.env().context().clone();
        new_context.insert("active_test".to_string(), Value::Bool(false));
        new_context.shift_remove("lang");
        // View = self.with_context(new_context)
        let view_model = recs.with_context(odoo_orm::records::ContextReplace(new_context));

        // views = View._views_get(key, bundles=bundles)
        let original_hierarchy = Mutex::new(original_hierarchy_of(&view_model));
        let views = views_get_impl(
            &view_model,
            ViewArg::Key(&key),
            true,
            bundles,
            true,
            &[],
            &original_hierarchy,
        )
        .await?;

        // return views.filtered(
        //     lambda v: not v.group_ids or len(user_groups.intersection(v.group_ids)))
        let views = views
            .filtered(|view| {
                let user_groups = user_groups.clone();
                Box::pin(async move {
                    let group_ids = view.get("group_ids").await?;
                    let groups: std::collections::HashSet<i64> = group_ids
                        .as_slice()
                        .unwrap_or_default()
                        .iter()
                        .filter_map(Value::as_i64)
                        .collect();
                    // not v.group_ids or len(user_groups.intersection(v.group_ids))
                    Ok(!group_ids.is_truthy() || groups.iter().any(|group| user_groups.contains(group)))
                })
            })
            .await?;
        Ok(Ret::Records(views))
    }
}

/// The `t-call` / `t-call-assets` keys of a view arch — the `node.xpath(xpath)`
/// walk of the Python source, reduced to the keys the recursion needs (`//
/// t[@t-call]`, plus `| //t[@t-call-assets]` when `bundles`). A missing
/// attribute is the Python `None`.
fn arch_call_keys(arch_text: &str, bundles: bool) -> OdooResult<Vec<Value>> {
    let tree = odoo_tools::xml_utils::tree::XmlTree::parse_str(arch_text)?;
    let node = tree
        .root_element()
        .ok_or_else(|| OdooError::internal("the view arch has no root element"))?;
    let mut xpath = "//t[@t-call]".to_string();
    if bundles {
        xpath += "| //t[@t-call-assets]";
    }
    let children = odoo_tools::xml_utils::xpath::xpath_elements(node, &xpath, &[])?;
    Ok(children
        .iter()
        .map(|child| {
            // child.get('t-call', child.get('t-call-assets'))
            child
                .get("t-call")
                .or_else(|| child.get("t-call-assets"))
                .map(Value::from)
                .unwrap_or(null)
        })
        .collect())
}

/// The `__views_get_original_hierarchy` ids of the context (the initial value
/// of the shared hierarchy list).
fn original_hierarchy_of(recs: &Records) -> Vec<Id> {
    recs.env()
        .context()
        .get("__views_get_original_hierarchy")
        .and_then(Value::as_slice)
        .map(|items| items.iter().filter_map(|item| Id::from_value(item).ok()).collect())
        .unwrap_or_default()
}

/// `visited + views_to_return.ids` — a fresh list, like the Python `+`.
fn extended_visited(visited: &[Id], views_to_return: &Records) -> Vec<Id> {
    let mut extended = visited.to_vec();
    extended.extend(views_to_return.ids().iter().cloned());
    extended
}

/// The recordset of a `Ret` (the id-list form is browsed on the model of
/// `self`).
fn ret_records(recs: &Records, ret: Ret) -> OdooResult<Records> {
    match ret {
        Ret::Records(records) => Ok(records),
        Ret::None => Err(OdooError::internal(
            "_get_template_view() did not return a recordset",
        )),
        Ret::Value(value) => {
            let ids: Vec<i64> = value.to_ids().ok_or_else(|| {
                OdooError::internal(
                    "_get_template_view() did not return a recordset or ids",
                )
            })?;
            Ok(recs.browse(ids.into_iter().map(Id::Db).collect::<Vec<_>>()))
        }
    }
}

/// The `view` argument crossing: a `[model_name, id]` record reference (the
/// convention of the ported widget methods), or a bare id browsed on the model
/// of `self`.
fn record_arg(recs: &Records, value: &Value) -> OdooResult<Records> {
    if let Some(id) = value.as_i64() {
        return Ok(recs.browse(vec![Id::Db(id)]));
    }
    let pair = value.as_slice().ok_or_else(|| {
        OdooError::internal(format!(
            "the view argument must be a [model_name, id] pair, got {}",
            value.py_repr()
        ))
    })?;
    let model_name = pair
        .first()
        .and_then(Value::as_str)
        .ok_or_else(|| OdooError::internal("the view reference has no model name"))?;
    let id = pair
        .get(1)
        .ok_or_else(|| OdooError::internal("the view reference has no id"))?;
    let id = Id::from_value(id)?;
    Ok(recs.env().model(model_name).browse(vec![id]))
}

/// The classes of this Python file, for `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(IrUiView)]
}

#[cfg(test)]
mod tests {
    use super::*;

    use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
    use odoo_orm::registry::Registry;

    /// The registration: three `@api.model` methods on a pure `_inherit`.
    #[test]
    fn test_registration() {
        let defs = defs();
        assert_eq!(defs.len(), 1);
        let meta = defs[0].meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["ir.ui.view".to_string()]);
        assert!(!meta.abstract_);
        let methods = IrUiView.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec!["_view_get_inherited_children", "_views_get", "get_related_views"]
        );
        for method in &methods {
            assert!(method.flags.model, "{} is @api.model", method.name);
        }
    }

    /// `_views_get` on a missing key warns and returns an empty ir.ui.view
    /// recordset (ir_ui_view.py:35-42) — the stubbed `_get_template_view`
    /// raises MissingError for unknown keys.
    #[tokio::test]
    async fn test_views_get_missing_key_returns_empty() {
        let (recs, _view) = view_env().await;
        let ret = recs
            .call("_views_get", &[v!(99)], &Object::new())
            .await
            .unwrap();
        let Ret::Records(views) = ret else { panic!("expected a recordset") };
        assert!(views.is_empty());
        assert_eq!(views.model_name(), "ir.ui.view");
    }

    /// The hierarchy walk: for the child view 2 the port walks up to the root
    /// first, then adds the called template and the inheriting children in id
    /// order — the inactive child 3 is kept but its own children are skipped
    /// (ir_ui_view.py:47-78).
    #[tokio::test]
    async fn test_views_get_hierarchy() {
        let (recs, _root) = view_env().await;
        let ret = recs.call("_views_get", &[v!(2)], &Object::new()).await.unwrap();
        let Ret::Records(views) = ret else { panic!("expected a recordset") };
        let ids: Vec<i64> = views.ids().iter().filter_map(Id::as_i64).collect();
        assert_eq!(ids, vec![1, 4, 2, 3], "{ids:?}");
    }

    /// `_views_get` with `get_children=False` returns only the (parent of the)
    /// view and the called templates.
    #[tokio::test]
    async fn test_views_get_without_children() {
        let (recs, _root) = view_env().await;
        let ret = recs
            .call("_views_get", &[v!(2)], &vals! {"get_children": false})
            .await
            .unwrap();
        let Ret::Records(views) = ret else { panic!("expected a recordset") };
        let ids: Vec<i64> = views.ids().iter().filter_map(Id::as_i64).collect();
        assert_eq!(ids, vec![1, 4], "{ids:?}");
    }

    /// `_view_get_inherited_children` without the context flag returns every
    /// child; with `no_primary_children` only the non-primary ones (or the
    /// ones recorded in the shared hierarchy).
    #[tokio::test]
    async fn test_view_get_inherited_children() {
        let (recs, root) = view_env().await;
        let ret = recs
            .call("_view_get_inherited_children", &[v!([v!("ir.ui.view"), v!(1)])], &Object::new())
            .await
            .unwrap();
        let Ret::Records(children) = ret else { panic!("expected a recordset") };
        let ids: Vec<i64> = children.ids().iter().filter_map(Id::as_i64).collect();
        assert_eq!(ids, vec![2, 3], "{ids:?}");

        // no_primary_children: the primary view 2 is dropped
        let recs = recs.with_context(vals! {"no_primary_children": true});
        let ret = recs
            .call("_view_get_inherited_children", &[v!([v!("ir.ui.view"), v!(1)])], &Object::new())
            .await
            .unwrap();
        let Ret::Records(children) = ret else { panic!("expected a recordset") };
        let ids: Vec<i64> = children.ids().iter().filter_map(Id::as_i64).collect();
        assert_eq!(ids, vec![3], "{ids:?}");
        let _ = root;
    }

    /// A fixture registry: an `ir.ui.view` class with the extension methods,
    /// a stub `_get_template_view` (the base method belongs to another unit)
    /// and the fields the walk reads, on a null cursor.
    ///
    /// The fixture views: 1 = parent (calls the template `website.template_4`),
    /// 2 = child of 1, 3 = inactive child of 1, 4 = template, 5 = inactive
    /// grandchild of 3.
    async fn view_env() -> (Records, Records) {
        odoo_orm::method! {
            /// The stub of the base `_get_template_view` (unit base-ir-ui-view):
            /// an integer key browses the view, an xmlid resolves through the
            /// number after its last underscore
            /// (`website.template_4` -> 4); anything else raises MissingError.
            async fn stub_get_template_view(
                recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
            ) -> OdooResult<Ret> {
                let mut p = Params::new(args, kwargs);
                let key: Value = p.get("key", null)?;
                p.done()?;
                let id = if let Some(id) = key.as_i64() {
                    id
                } else if let Some(xmlid) = key.as_str() {
                    xmlid
                        .rsplit('_')
                        .next()
                        .and_then(|local| local.parse::<i64>().ok())
                        .ok_or_else(|| OdooError::missing(format!("KeyError: {xmlid}")))?
                } else {
                    return Err(OdooError::missing(format!("KeyError: {}", key.py_repr())));
                };
                // the fixture views, like the base method: a key outside of
                // them is the MissingError the caller catches
                if !(1..=5).contains(&id) {
                    return Err(OdooError::missing(format!(
                        "Record does not exist or has been deleted.\n(Record: ir.ui.view({id},), User: {})",
                        recs.env().uid(),
                    )));
                }
                Ok(Ret::Records(recs.browse(vec![Id::Db(id)])))
            }
        }

        let mut class = ModelClass::new("ir.ui.view", ModelMeta::new("ir.ui.view"));
        class.meta.log_access = false;
        let fields: Vec<odoo_orm::fields::FieldDef> = vec![
            odoo_orm::fields::FieldDef::id(),
            odoo_orm::fields::FieldDef::char("name"),
            odoo_orm::fields::FieldDef::text("arch"),
            odoo_orm::fields::FieldDef::char("mode"),
            odoo_orm::fields::FieldDef::boolean("active"),
            odoo_orm::fields::FieldDef::many2one("inherit_id", "ir.ui.view"),
            odoo_orm::fields::FieldDef::one2many("inherit_children_ids", "ir.ui.view", "inherit_id"),
            odoo_orm::fields::FieldDef::many2many(
                "group_ids", "res.groups", "ir_ui_view_group_rel", "view_id", "group_id",
            ),
        ];
        for mut field in fields {
            let field_name = field.name.clone();
            field.setup_attrs("ir.ui.view", &field_name);
            class.fields.insert(field.name.clone(), field);
        }
        let mut chains: Vec<(String, Vec<Method>)> = Vec::new();
        for method in odoo_orm::models::base_model_methods() {
            match chains.iter_mut().find(|(name, _)| name == &method.name) {
                Some((_, methods)) => methods.push(method),
                None => chains.push((method.name.to_string(), vec![method])),
            }
        }
        for method in IrUiView.methods() {
            match chains.iter_mut().find(|(name, _)| name == &method.name) {
                Some((_, methods)) => methods.insert(0, method),
                None => chains.push((method.name.to_string(), vec![method])),
            }
        }
        chains.push((
            "_get_template_view".to_string(),
            vec![Method::new("_get_template_view", stub_get_template_view).model()],
        ));
        for (name, methods) in chains {
            class.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
        }

        let mut registry = Registry::init("test_db_he_view", Vec::new());
        registry.set_model("ir.ui.view", Arc::new(class));
        let env = odoo_orm::environments::Environment::null_cursor(Arc::new(registry));
        let recs = env.model("ir.ui.view");

        let views = [
            (1, "parent", "<t><t t-call=\"website.template_4\"/></t>", "primary", true, None, vec![2, 3]),
            (2, "child", "<t><div>child</div></t>", "primary", true, Some(1), vec![]),
            (3, "inactive child", "<t/>", "extension", false, Some(1), vec![5]),
            (4, "template", "<t>template</t>", "primary", true, None, vec![]),
            (5, "optional grandchild", "<t/>", "extension", false, Some(3), vec![]),
        ];
        for (id, name, arch, mode, active, inherit_id, children) in views {
            let view = recs.browse(Id::Db(id));
            let mut vals = vals! {
                "id": id,
                "name": name,
                "arch": arch,
                "mode": mode,
                "active": active,
                "inherit_children_ids": Value::from(children),
            };
            match inherit_id {
                Some(parent) => vals.insert("inherit_id".to_string(), Value::from(parent)),
                None => vals.insert("inherit_id".to_string(), Value::Bool(false)),
            };
            view.update_cache(vals, false).await.unwrap();
        }
        let root = recs.browse(Id::Db(1));
        (recs, root)
    }
}
