//! Port of the validation methods of `IrUiView`, first part
//! (`odoo/addons/base/models/ir_ui_view.py`): `_valid_inheritance` (L419),
//! `_check_xml` (L441), `_check_groups` (L553), `_check_000_inheritance`
//! (L561) and `_validate_xml_encoding` (L600).
//!
//! The ported XML tree types are not `Send`, so the async entry points fetch
//! the scalar fields they need first (`ViewInfo`) and then run the XML work in
//! a synchronous section.

use std::sync::LazyLock;

use odoo::prelude::*;
use odoo_orm::prelude::*;
use odoo_tools::xml_utils::tree::XmlTree;

use super::inherit::{
    field_or_null, get_combined_arch_string, get_combined_archs_strings, get_filter_xmlid_query, view_info,
    ViewInfo,
};
use super::module_level::{TRANSLATED_ATTRS, TRANSLATED_ATTRS_RE, WRONGCLASS};

/// A view id as a `Value` (Python: an int of `self._ids`).
pub(crate) fn id_value(id: &Id) -> Value {
    match id {
        Id::Db(db_id) => Value::from(*db_id),
        // NewId values never reach the stored views
        Id::New(_) => null,
    }
}

/// `_valid_inheritance(arch)` (ir_ui_view.py:419): check whether view
/// inheritance is based on a translated attribute. Synchronous free-function
/// form: the Python method receives an lxml element, and the view scalars it
/// uses for messages are pre-fetched in ``info``.
///
/// Raises (returns `Err`) through `_raise_view_error` when a translated
/// attribute is used as a selector.
pub fn valid_inheritance(info: &ViewInfo, arch: &XmlTree) -> OdooResult<()> {
    let Some(root) = arch.root_element() else {
        return Ok(());
    };
    for node in odoo_tools::xml_utils::xpath::xpath_elements(root, "//*[@position]", &[])? {
        // inheritance may not use a translated attribute as selector
        if node.tag().as_deref() == Some("xpath") {
            let expr = node.get("expr").unwrap_or("");
            if let Some(matched) = TRANSLATED_ATTRS_RE.find(expr) {
                // the regex matched `@(attr)\b`; report the attribute name
                let attribute = matched.as_str().trim_start_matches('@');
                let message =
                    format!("View inheritance may not use attribute {attribute:?} as a selector.");
                return Err(OdooError::internal(format!("{}{}", message, info.error_context)));
            }
            if WRONGCLASS.is_match(expr) {
                // Python: _logger.warning("Error-prone use of @class in view
                // %s (%s): use the hasclass(*classes) function to filter
                // elements by their classes", self.name, self.xml_id)
                odoo::logging::Logger::new("odoo.addons.base.models.ir_ui_view").warning(format!(
                    "Error-prone use of @class in view {} ({}): use the hasclass(*classes) \
                     function to filter elements by their classes",
                    info.name,
                    info.xml_id,
                ));
            }
        } else {
            for attr in TRANSLATED_ATTRS {
                if node.get(attr).is_some() {
                    let message =
                        format!("View inheritance may not use attribute {attr:?} as a selector.");
                    return Err(OdooError::internal(format!("{}{}", message, info.error_context)));
                }
            }
        }
    }
    Ok(())
}

odoo_orm::method! {
    /// `_valid_inheritance(self, arch)` (ir_ui_view.py:419), registered form:
    /// the arch argument is an lxml element, which cannot travel through the
    /// calling convention; callers use [`valid_inheritance`].
    pub async fn _valid_inheritance(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        todo!("TODO(port): ir_ui_view.py:419 receives an lxml element; use the free function valid_inheritance()");
    }
}

odoo_orm::method! {
    /// `_check_xml(self)` (ir_ui_view.py:441): sanity checks -- the view should
    /// not break anything upon rendering. Any exception raised below will
    /// cause a transaction rollback.
    pub async fn _check_xml(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;

        let partial_validation = recs
            .env()
            .context()
            .get("ir_ui_view_partial_validation")
            .map(Value::is_truthy)
            .unwrap_or(false);
        let validate_view_ids = if partial_validation {
            Value::from_vec(recs.ids().iter().map(id_value).collect::<Vec<Value>>())
        } else {
            v!(true)
        };
        let views = recs.with_context(vals! {"validate_view_ids": validate_view_ids});

        for view in views.iter() {
            if partial_validation && !view.get("arch").await?.is_truthy() {
                continue;
            }
            // verify the view is valid xml and that the inheritance resolves
            let combined_arch = match check_view_xml_parse(&view).await {
                Ok(None) => continue, // qweb views stop after the inheritance checks
                Ok(Some(combined)) => combined,
                Err(e) => {
                    // Python wraps ParseError/ValueError/TypeError in a
                    // ValidationError naming the view
                    let key = field_or_null(&view, "key").await;
                    let id = field_or_null(&view, "id").await;
                    let which = if key.is_truthy() { key } else { id };
                    return Err(OdooError::validation(format!(
                        "Error while parsing or validating view:\n\n{e}\nView: {which}"
                    )));
                }
            };
            // verify that all fields used are valid, etc.
            // Python: `view._validate_view(combined_arch, view.model)` (the
            // field validation of unit base-ir-ui-view-2 -- wired there, it
            // returns the NameManager), then the attrs / states / rng checks
            // of `check_view_xml_validate` below. The `_validate_view` walk
            // holds the non-Send `XmlNode` across awaits and this registered
            // method must return a `+ Send` future (the lxml-boundary gap the
            // other "receives an lxml element" wrappers document; a public
            // odoo-orm block_on bridge is the missing piece), so the field
            // validation is not reached from here yet -- see the unit status.
            let info = view_info(&view).await;
            if let Err(e) = check_view_xml_validate(&info, &combined_arch) {
                return Err(e);
            }
        }

        Ok(Ret::Value(v!(true)))
    }
}

/// The first `try` block of `_check_xml` (ir_ui_view.py:450-501): resolve the
/// inheritance and the primary extensions. Returns `Ok(None)` when the loop
/// should continue (qweb views), or the combined arch (serialized) to
/// validate.
async fn check_view_xml_parse(view: &Records) -> OdooResult<Option<String>> {
    let info = view_info(view).await;
    let inherit_id = view.get("inherit_id").await?;
    if inherit_id.is_truthy() {
        let arch = view.get("arch").await?;
        let source = if arch.is_truthy() { arch.to_string() } else { "<data/>".to_string() };
        let view_arch = XmlTree::parse_str(&source)?;
        valid_inheritance(&info, &view_arch)?;
    }

    let combined_arch = get_combined_arch_string(view).await?;

    // check primary view that extends this current view
    // keep a way to skip this check to avoid marking too many views as failed during an upgrade
    let inherit_children_ids = view.get("inherit_children_ids").await?;
    if !view
        .env()
        .context()
        .get("_skip_primary_extensions_check")
        .map(Value::is_truthy)
        .unwrap_or(false)
        && (inherit_id.is_truthy() || inherit_children_ids.is_truthy())
    {
        // root = view; while root.inherit_id and root.mode != 'primary': root = root.inherit_id
        let mut root = view.clone();
        loop {
            let root_inherit_id = root.get("inherit_id").await?;
            let root_mode = root.get("mode").await?;
            if !root_inherit_id.is_truthy() || root_mode == v!("primary") {
                break;
            }
            root = root.recs("inherit_id").await?;
        }
        // collect the primary children of the inheritance tree
        let mut sibling_primary_ids: Vec<Id> = Vec::new();
        let mut stack = vec![root];
        while let Some(current) = stack.pop() {
            let children = current.recs("inherit_children_ids").await?;
            for child in children.iter() {
                if child.get("mode").await? == v!("primary") {
                    sibling_primary_ids.extend(child.ids().iter().cloned());
                } else {
                    stack.push(child);
                }
            }
        }
        let sibling_primary_views = view.browse(sibling_primary_ids);

        // During an upgrade, we can only use the views that have been
        // fully upgraded already.
        let registry = view.env().registry();
        if !registry.ready && !sibling_primary_views.is_empty() {
            let mut loaded_view_ids: std::collections::HashSet<i64> = std::collections::HashSet::new();
            if !registry.init_modules.is_empty() {
                let modules: Vec<Value> =
                    registry.init_modules.iter().map(|m| Value::from(m.as_str())).collect();
                let sql = get_filter_xmlid_query(&sibling_primary_views, &modules).await?;
                for row in view.env().execute_query(&sql).await? {
                    if let Some(id) = row.first().and_then(Value::to_i64) {
                        loaded_view_ids.insert(id);
                    }
                }
            }
            let already_loaded =
                view.browse(loaded_view_ids.iter().copied().map(Id::Db).collect::<Vec<_>>());
            let to_check = sibling_primary_views.difference(&already_loaded)?;
            for (id, xid) in to_check.get_external_id().await? {
                if registry.loaded_xmlids.contains(&xid) {
                    if let Id::Db(db_id) = id {
                        loaded_view_ids.insert(db_id);
                    }
                }
            }
            let sibling_primary_views =
                sibling_primary_views.browse(loaded_view_ids.into_iter().map(Id::Db).collect::<Vec<_>>());
            // Check if we know how to apply inheritances
            get_combined_archs_strings(&sibling_primary_views).await?;
        }

        if view.get("type").await? == v!("qweb") {
            return Ok(None);
        }
    }
    Ok(Some(combined_arch))
}

/// The second `try` block of `_check_xml` (ir_ui_view.py:503-528): field
/// validation and the generic arch checks.
///
/// The field validation (`view._validate_view(combined_arch, view.model)`)
/// lives in lines 1846-2509 -- unit base-ir-ui-view-2 -- so the ported `_check_xml`
/// stops there; the checks below are the rest of the Python block, kept as a
/// free function for the integrator (they run right after `_validate_view`).
/// It is synchronous and takes the pre-fetched [`ViewInfo`], like every XML
/// section of the port.
pub fn check_view_xml_validate(info: &ViewInfo, combined_arch: &str) -> OdooResult<()> {
    let view_name = if info.xml_id.is_truthy() {
        format!("{} ({})", info.name, info.xml_id)
    } else {
        info.name.to_string()
    };

    let tree = XmlTree::parse_str(combined_arch)?;
    let Some(root) = tree.root_element() else {
        return Ok(());
    };
    // Since 17.0, the "attrs" and "states" attributes are no longer used.
    if !odoo_tools::xml_utils::xpath::xpath_elements(root, "//*[@attrs]", &[])?.is_empty()
        || !odoo_tools::xml_utils::xpath::xpath_elements(root, "//*[@states]", &[])?.is_empty()
    {
        return Err(OdooError::validation(format!(
            "Since 17.0, the \"attrs\" and \"states\" attributes are no longer used.\nView: {view_name} in {}",
            info.arch_fs,
        )));
    }

    // A <data> element is a wrapper for multiple root nodes: Python
    // iterates the children instead of the root itself
    let roots = if root.tag().as_deref() == Some("data") {
        root.element_children()
    } else {
        vec![root]
    };
    for view_arch in roots {
        for node in odoo_tools::xml_utils::xpath::xpath_elements(view_arch, "//*[@__validate__]", &[])? {
            node.remove_attribute("__validate__");
        }
        // Python: valid_view(view_arch, env=self.env, model=view.model) -- the
        // environment cannot travel through the kwargs mapping; the builtin
        // validators of the port do not use it.
        let kwargs = vals! {"model": info.model.clone()};
        let check = odoo_tools::view_validation::valid_view(&view_arch, &kwargs);
        if !check {
            return Err(OdooError::validation(format!(
                "Invalid view {view_name} definition in {}",
                info.arch_fs,
            )));
        }
    }
    Ok(())
}

odoo_orm::method! {
    /// `_check_groups(self)` (ir_ui_view.py:553, `@api.constrains`): an
    /// inherited (non-primary) view cannot define `groups`.
    pub async fn _check_groups(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for view in recs.iter() {
            let group_ids = view.get("group_ids").await?;
            let inherit_id = view.get("inherit_id").await?;
            let mode = view.get("mode").await?;
            if group_ids.is_truthy() && inherit_id.is_truthy() && mode != v!("primary") {
                return Err(OdooError::validation(
                    "Inherited view cannot have 'groups' defined on the record. Use 'groups' attributes inside the view definition",
                ));
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_check_000_inheritance(self)` (ir_ui_view.py:561, `@api.constrains`):
    /// constraints methods are checked alphabetically; this one must run
    /// before the others to avoid an infinite loop in `_get_combined_arch`.
    pub async fn _check_000_inheritance(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        if has_cycle(recs, "inherit_id").await? {
            return Err(OdooError::validation("You cannot create recursive inherited views."));
        }
        Ok(Ret::None)
    }
}

/// `_has_cycle(field_name)` (orm/models.py:5127): whether following the given
/// many2one field from ``self`` loops back onto one of its records. The
/// BaseModel method is ported in the ORM (`models_misc::has_cycle`).
pub async fn has_cycle(recs: &Records, field_name: &str) -> OdooResult<bool> {
    odoo_orm::models_misc::has_cycle(recs, Some(field_name)).await
}

odoo_orm::method! {
    /// `_validate_xml_encoding(self, text)` (ir_ui_view.py:600): refuse XML
    /// text that carries an encoding declaration (Python raises `UserError`).
    pub async fn _validate_xml_encoding(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let text: Option<String> = p.opt("text")?;
        p.done()?;
        if let Some(text) = text {
            validate_xml_encoding(&text)?;
        }
        Ok(Ret::None)
    }
}

/// `_validate_xml_encoding` (ir_ui_view.py:600), the free-function form: a
/// Unicode string with an encoding declaration is not supported in XML --
/// remove the encoding declaration.
pub fn validate_xml_encoding(text: &str) -> OdooResult<()> {
    static RE: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"(?i)<\?xml[^>]*encoding=.*?\?>").unwrap());
    if RE.is_match(text) {
        return Err(OdooError::user(
            "Unicode strings with encoding declaration are not supported in XML.\nRemove the encoding declaration.",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The pre-fetched view info the check functions take (the port builds it
    /// without a database here).
    fn test_info() -> ViewInfo {
        ViewInfo {
            name: v!("test view"),
            xml_id: v!("base.test_view"),
            model: v!("res.partner"),
            arch_fs: null,
            error_context: String::new(),
        }
    }

    #[test]
    fn test_validate_xml_encoding_accepts_plain_xml() {
        assert!(validate_xml_encoding("<form string='Test'></form>").is_ok());
        assert!(validate_xml_encoding("").is_ok());
        // a declaration without encoding= is fine
        assert!(validate_xml_encoding("<?xml version='1.0'?><form/>").is_ok());
    }

    #[test]
    fn test_validate_xml_encoding_refuses_declaration() {
        // base/tests/test_ir_ui_view.py:2245
        // (test_xml_editor_rejects_encoding_declaration): the UserError message
        let err = validate_xml_encoding("<?xml version='1.0' encoding='utf-8'?><form/>").unwrap_err();
        assert!(err.is_user_error());
        assert!(
            err.to_string()
                .contains("Unicode strings with encoding declaration are not supported in XML."),
            "{err}"
        );
        // case-insensitive, like re.IGNORECASE
        assert!(validate_xml_encoding("<?xml version=\"1.0\" ENCODING=\"utf-16\"?><form/>").is_err());
    }

    #[test]
    fn test_check_attrs_and_valid_view_on_a_clean_arch() {
        // The generic checks of `_check_xml` pass a well-formed form view
        // (the `valid_view` builtin validators of odoo-tools accept the tag).
        check_view_xml_validate(&test_info(), "<form><field name=\"name\"/></form>").unwrap();
    }

    #[test]
    fn test_check_attrs_and_valid_view_refuses_attrs() {
        // ir_ui_view.py:508: "attrs" has been removed in 17.0
        let err = check_view_xml_validate(
            &test_info(),
            "<form><field name=\"name\" attrs=\"{'invisible': [('id','=','x')]}\"/></form>",
        )
        .unwrap_err();
        assert!(err.is_user_error());
        assert!(
            err.to_string().contains("\"attrs\" and \"states\" attributes are no longer used"),
            "{err}"
        );
        assert!(err.to_string().contains("base.test_view"), "{err}");
    }

    #[test]
    fn test_check_attrs_and_valid_view_refuses_states() {
        let err =
            check_view_xml_validate(&test_info(), "<form><field name=\"name\" states=\"draft,done\"/></form>")
                .unwrap_err();
        assert!(err.to_string().contains("no longer used"), "{err}");
    }

    #[test]
    fn test_check_attrs_and_valid_view_wraps_invalid_view() {
        // an unknown root tag carries no validator, so it passes (the type
        // check happens at create time in Python); a registered validator that
        // fails triggers the "Invalid view ... definition" error
        check_view_xml_validate(&test_info(), "<unknowntag/>").unwrap();
        fn always_false(_arch: &odoo_tools::xml_utils::tree::XmlNode, _kwargs: &Vals) -> bool {
            false
        }
        odoo_tools::view_validation::validate(&["faketype_fail"], always_false);
        let err = check_view_xml_validate(&test_info(), "<faketype_fail/>").unwrap_err();
        assert!(err.to_string().contains("Invalid view"), "{err}");
        assert!(err.to_string().contains("test view (base.test_view)"), "{err}");
    }
}
