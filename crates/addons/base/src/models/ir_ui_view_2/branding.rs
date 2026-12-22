//! Port of `odoo/addons/base/models/ir_ui_view.py` lines 2511-2725
//! (unit base-ir-ui-view-2): the QWeb template views helpers -- the branding
//! distribution -- and the misc methods of the second part of `IrUiView`.
//!
//! `distribute_branding`, `is_node_branded` and `_contains_branded` are
//! overridden by web_studio in Python; the port keeps them as plain
//! functions of this module and lists the polymorphism for the integrator.

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_orm::records::ContextReplace;
use odoo_tools::sql::SQL;
use odoo_tools::xml_utils::tree::XmlNode;

use super::MOVABLE_BRANDING;

// ---------------------------------------------------------------------------
// QWeb template views (ir_ui_view.py:2511-2628)
// ---------------------------------------------------------------------------

method! {
    /// `_read_template_keys` (ir_ui_view.py:2515): the list of context keys
    /// to use for caching ``_read_template``.
    pub async fn _read_template_keys(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(v!(["lang", "inherit_branding", "edit_translations"])))
    }
}

/// `_get_view_etrees` (ir_ui_view.py:2519): the combined architectures of the
/// view, with the branding distributed. The Python method returns lxml
/// trees and calls `self._get_combined_archs()` (unit base-ir-ui-view,
/// itself tree-typed), which the `Value` calling convention cannot carry.
///
/// Not registered: the callers (`ir.qweb`, web_studio) will need a non-Value
/// channel or a wrapper; see the status file.
pub async fn _get_view_etrees<'d>(recs: &Records) -> OdooResult<Vec<XmlNode<'d>>> {
    if recs.is_empty() {
        return Ok(Vec::new());
    }
    todo!(
        "TODO(port): ir_ui_view.py:2522 uses self._get_combined_archs() returning lxml trees \
         (unit base-ir-ui-view)"
    );
}

/// `_contains_branded(node)` (ir_ui_view.py:2527).
pub fn _contains_branded<'d>(recs: &Records, node: XmlNode<'d>) -> bool {
    node.tag().as_deref() == Some("t")
        || node.get("t-out") == Some("0")
        || node.attrib().iter().any(|(attr, _)| attr == "t-call")
        || node
            .descendants()
            .iter()
            .any(|child| is_node_branded(recs, *child))
}

/// `_pop_view_branding(element)` (ir_ui_view.py:2533): remove and return the
/// movable branding attributes of the element.
pub fn _pop_view_branding<'d>(element: XmlNode<'d>) -> Vec<(String, String)> {
    let mut distributed = Vec::new();
    for attribute in MOVABLE_BRANDING {
        if let Some(value) = element.get(attribute) {
            distributed.push((attribute.to_string(), value.to_string()));
            element.remove_attribute(attribute);
        }
    }
    distributed
}

/// `distribute_branding(e, branding=None, parent_xpath='', index_map=
/// ConstantMapping(1))` (ir_ui_view.py:2540): distribute the branding
/// attributes of the inheriting views over the combined architecture.
///
/// Python passes a `ConstantMapping(1)` or a `Counter` as ``index_map``; the
/// port passes a closure reading the current index of a tag name.
pub fn distribute_branding<'d>(
    recs: &Records,
    e: XmlNode<'d>,
    branding: Option<Vec<(String, String)>>,
    parent_xpath: &str,
    index_map: &mut dyn FnMut(&str) -> i64,
) {
    if e.get("t-ignore").is_some() || e.tag().as_deref() == Some("head") {
        // remove any view branding possibly injected by inheritance
        for descendant in e.descendants() {
            let attrs = descendant.attrib();
            if !attrs.iter().any(|(attr, _)| MOVABLE_BRANDING.contains(&attr.as_str())) {
                continue;
            }
            _pop_view_branding(descendant);
        }

        // Remove the processing instructions indicating where nodes were
        // removed (see apply_inheritance_specs)
        for descendant in e.descendants() {
            if let Some(pi) = descendant.as_processing_instruction() {
                if pi.target() == "apply-inheritance-specs-node-removal" {
                    if let Some(parent) = descendant.getparent() {
                        parent.remove(&descendant);
                    }
                }
            }
        }
        return;
    }

    let mut node_path = e.get("data-oe-xpath").map(str::to_string);
    if node_path.is_none() {
        // Handle special case for jump points defined by the magic template
        // <t>$0</t>. No branding is allowed in this case since it points to
        // a generic template.
        if e.get("data-oe-no-branding").is_some() {
            e.remove_attribute("data-oe-no-branding");
            return;
        }
        let tag = e.tag().unwrap_or_default();
        node_path = Some(format!("{parent_xpath}/{tag}[{}]", index_map(&tag)));
    }
    let node_path = node_path.expect("node_path set above");
    if let Some(branding) = &branding {
        if e.get("t-field").is_some() {
            e.set("data-oe-xpath", &node_path);
        } else if e.get("data-oe-model").is_none() {
            for (attribute, value) in branding {
                e.set(attribute, value);
            }
            e.set("data-oe-xpath", &node_path);
        }
    }
    if e.get("data-oe-model").is_none() {
        return;
    }

    if e.get("t-out").is_some() {
        // nodes which fully generate their content and have no reason to
        // be branded because they can not sensibly be edited
        _pop_view_branding(e);
    } else if _contains_branded(recs, e) {
        // if a branded element contains branded elements distribute own
        // branding to children, then just remove branding on current element
        let distributed_branding = _pop_view_branding(e);

        // running index by tag type, for XPath query generation. Python
        // iterates over `etree.Element` and `etree.ProcessingInstruction`
        // children only.
        let mut indexes: std::collections::HashMap<String, i64> = std::collections::HashMap::new();
        for child in e.element_children() {
            let is_element = child.is_element();
            let is_pi = child.is_processing_instruction();
            if !(is_element || is_pi) {
                continue;
            }
            if child.get("data-oe-xpath").is_some() {
                // injected by view inheritance, skip otherwise
                // generated xpath is incorrect
                distribute_branding(recs, child, None, "", &mut |_| 1);
            } else if is_pi {
                // If a node is known to have been replaced during
                // applying an inheritance, increment its index to
                // compute an accurate xpath for subsequent nodes
                let pi = child.as_processing_instruction().expect("is_pi checked above");
                if pi.target() == "apply-inheritance-specs-node-removal" {
                    let key = pi.value().unwrap_or_default().to_string();
                    *indexes.entry(key).or_insert(0) += 1;
                    e.remove(&child);
                }
            } else {
                let tag = child.tag().unwrap_or_default();
                *indexes.entry(tag.clone()).or_insert(0) += 1;
                let mut child_index_map = |name: &str| *indexes.get(name).unwrap_or(&0);
                distribute_branding(
                    recs,
                    child,
                    Some(distributed_branding.clone()),
                    &node_path,
                    &mut child_index_map,
                );
            }
        }
    }
}

/// `is_node_branded(node)` (ir_ui_view.py:2604): finds out whether a node is
/// branded or qweb-active (bears a @data-oe-model or a @t-* *which is not
/// t-field* as t-field does not section out views).
pub fn is_node_branded<'d>(recs: &Records, node: XmlNode<'d>) -> bool {
    let _ = recs;
    node.attrib().iter().any(|(attr, _)| {
        attr == "data-oe-model" || attr == "groups" || attr.starts_with("t-")
    }) || matches!(node.as_processing_instruction(), Some(pi)
        if pi.target() == "apply-inheritance-specs-node-removal")
}

method! {
    /// `render_public_asset(template, values=None)` (ir_ui_view.py:2623):
    /// check the public access on the template view, then render it as
    /// superuser.
    pub async fn render_public_asset(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let template: String = p.get("template", String::new())?;
        let values: Option<Object> = p.opt("values")?;
        p.done()?;
        let values = values.map(Value::Object).unwrap_or(null);
        let template = Value::from(template.as_str());
        // self._get_template_view(template).sudo()._check_view_access()
        let template_view = recs.call("_get_template_view", &[template.clone()], &Object::new()).await?;
        let Ret::Records(template_view) = template_view else {
            return Err(OdooError::internal(
                "_get_template_view did not return a recordset",
            ));
        };
        template_view.sudo(true).call("_check_view_access", &[], &Object::new()).await?;
        // return self.sudo()._render_template(template, values)
        recs.sudo(true).call("_render_template", &[template, values], &Object::new()).await
    }
}

method! {
    /// `_render_template(template, values=None)` (ir_ui_view.py:2627).
    pub async fn _render_template(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let template: String = p.get("template", String::new())?;
        let values: Option<Object> = p.opt("values")?;
        p.done()?;
        let values = values.map(Value::Object).unwrap_or(null);
        // return self.env['ir.qweb']._render(template, values)
        recs.model("ir.qweb").call("_render", &[v!(template), values], &Object::new()).await
    }
}

// ---------------------------------------------------------------------------
// Misc (ir_ui_view.py:2630-2725)
// ---------------------------------------------------------------------------

method! {
    /// `_validate_custom_views(model)` (ir_ui_view.py:2635): validate the
    /// architecture of the custom views (= without xml id) of a model;
    /// called at the end of a registry update.
    pub async fn _validate_custom_views(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model: String = p.get("model", String::new())?;
        p.done()?;
        let sql = SQL::format(
            r#"   SELECT max(v.id)
     FROM ir_ui_view v
LEFT JOIN ir_model_data md ON (md.model = 'ir.ui.view' AND md.res_id = v.id)
    WHERE md.module IN (SELECT name FROM ir_module_module) IS NOT TRUE
      AND v.model = %s
      AND v.active = true
 GROUP BY coalesce(v.inherit_id, v.id)
 "#,
            [v!(model).into()],
        )?;
        let rows = recs.env().execute_query(&sql).await?;
        let ids: Vec<i64> = rows
            .iter()
            .filter_map(|row| row.first().and_then(Value::to_i64))
            .collect();
        // return rec.with_context({'load_all_views': True})._check_xml() --
        // `with_context({...})` replaces the whole context.
        let rec = recs.browse(ids).with_context(ContextReplace(vals! {"load_all_views": true}));
        rec.call("_check_xml", &[], &Object::new()).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_validate_module_views(module)` (ir_ui_view.py:2651): validate the
    /// architecture of the views of a module that are impacted by view
    /// updates but have not been checked yet.
    pub async fn _validate_module_views(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let module: String = p.get("module", String::new())?;
        p.done()?;
        let registry = recs.env().registry();
        // assert not self.pool.ready
        if registry.ready {
            return Err(OdooError::internal("assertion failed: not self.pool.ready"));
        }

        // only validate the views that still exist...
        let prefix = format!("{module}.");
        let names: Vec<Value> = registry
            .loaded_xmlids
            .iter()
            .filter(|xmlid| xmlid.starts_with(&prefix))
            .map(|xmlid| Value::from(xmlid[prefix.len()..].to_string()))
            .collect();
        if names.is_empty() {
            return Ok(Ret::None);
        }

        // retrieve the views with an XML id that has not been checked yet,
        // i.e., the views with noupdate=True on their xml id
        let sql = SQL::format(
            r#"   SELECT v.id
     FROM ir_ui_view v
     JOIN ir_model_data md ON (md.model = 'ir.ui.view' AND md.res_id = v.id)
    WHERE md.module = %s AND md.name IN %s AND md.noupdate
"#,
            [v!(module).into(), Value::Tuple(names).into()],
        )?;
        let rows = recs.env().execute_query(&sql).await?;
        let ids: Vec<i64> = rows
            .iter()
            .filter_map(|row| row.first().and_then(Value::to_i64))
            .collect();
        let views = recs.browse(ids);
        views.call("_check_xml", &[], &Object::new()).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_create_all_specific_views(processed_modules)` (ir_ui_view.py:2679):
    /// to be overridden to have specific view behaviour on create.
    pub async fn _create_all_specific_views(
        _recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::None)
    }
}

method! {
    /// `_get_specific_views()` (ir_ui_view.py:2683): return a record set
    /// containing all the specific views for that view's key.
    pub async fn _get_specific_views(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        // Only qweb views have a specific counterpart
        if recs.get("type").await?.as_str() != Some("qweb") {
            return Ok(recs.model("ir.ui.view").into());
        }
        // A specific view can have a xml_id if exported/imported but it will
        // not be equals to it's key (only generic view will).
        let key = recs.get("key").await?;
        let domain = Value::Array(vec![Value::Array(vec![v!("key"), v!("="), key])]);
        let views = recs
            .with_context(vals! {"active_test": false})
            .search(&domain, 0, None, None)
            .await?;
        // .filtered(lambda r: not r.xml_id == r.key)
        let filtered = views
            .filtered(|r| {
                Box::pin(async move {
                    let xml_id = r.get("xml_id").await?;
                    let key = r.get("key").await?;
                    Ok(!xml_id.py_eq(&key))
                })
            })
            .await?;
        Ok(filtered.into())
    }
}

method! {
    /// `_load_records_write(values)` (ir_ui_view.py:2694): during module
    /// update, when updating a generic view, also update its specific views
    /// (COW'd). Only unmodified fields are updated, mimicking the noupdate
    /// behavior on views having an ir.model.data.
    pub async fn _load_records_write(
        recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let values: Object = p.get("values", Object::new())?;
        p.done()?;
        recs.ensure_one()?;
        if recs.get("type").await?.as_str() == Some("qweb") {
            // for cow_view in self._get_specific_views():
            let specific = recs.call("_get_specific_views", &[], &Object::new()).await?;
            let Ret::Records(specific) = specific else {
                return Err(OdooError::internal(
                    "_get_specific_views did not return a recordset",
                ));
            };
            for cow_view in specific.iter() {
                let mut authorized_vals = Object::new();
                for (key, value) in &values {
                    if key != "inherit_id"
                        && cow_view.get(key).await?.py_eq(&recs.get(key).await?)
                    {
                        authorized_vals.insert(key.clone(), value.clone());
                    }
                }
                // if inherit_id update, replicate change on cow view but
                // only if that cow view inherit_id wasn't manually changed
                let inherit_id = values.get("inherit_id").filter(|v| v.is_truthy()).cloned();
                let to_cow = match &inherit_id {
                    Some(inherit_id) => {
                        let self_inherit = recs.recs("inherit_id").await?;
                        let self_inherit_id = self_inherit.get("id").await?;
                        let cow_inherit = cow_view.recs("inherit_id").await?;
                        !self_inherit_id.py_eq(inherit_id)
                            && cow_inherit.get("key").await?.py_eq(&self_inherit.get("key").await?)
                    }
                    None => false,
                };
                if to_cow {
                    let inherit_id = inherit_id.expect("checked above");
                    let cow_ids: Vec<i64> = cow_view.int_ids()?;
                    recs.call(
                        "_load_records_write_on_cow",
                        &[Value::from_vec(cow_ids), inherit_id, Value::Object(authorized_vals)],
                        &Object::new(),
                    )
                    .await?;
                } else {
                    cow_view.with_context(vals! {"no_cow": true}).write(authorized_vals).await?;
                }
            }
        }
        cx.call_super(recs, args, kwargs).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_load_records_write_on_cow(cow_view, inherit_id, values)`
    /// (ir_ui_view.py:2716): for modules updated before `website`, store the
    /// change to replay later on cow views. The Python stores it on the pool
    /// attribute ``website_views_to_adapt``, which the port's `Registry` does
    /// not have yet.
    pub async fn _load_records_write_on_cow(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _cow_view: Value = p.get("cow_view", null)?;
        let _inherit_id: Value = p.get("inherit_id", null)?;
        let _values: Object = p.get("values", Object::new())?;
        p.done()?;
        let _ = recs;
        todo!(
            "TODO(port): ir_ui_view.py:2719 needs the pool attribute \
             website_views_to_adapt (integrator: add it to the Registry)"
        );
    }
}

// ---------------------------------------------------------------------------
// Tests: the expectations come from `base/tests/test_ir_ui_view.py`
// (TestTemplating), whose logic around `distribute_branding` does not need a
// database. The input architectures are the combined archs the Python tests
// build with `get_combined_arch()`; the inheriting nodes carry the branding
// `inherit_branding()` (ir_ui_view.py:898) would have set on them, and the
// combining step itself runs through `apply_inheritance_specs`.
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    // `super::super` (and not `crate::`) so the path works both in the unit
    // scratch crate and in the composed addon crate.
    use super::super::testutil;
    use odoo_tools::template_inheritance::apply_inheritance_specs;
    use odoo_tools::xml_utils::tree::XmlTree;

    /// `inherit_branding()` (unit base-ir-ui-view) applied by hand: set the
    /// branding attributes on the children of the spec tree, with the xpath
    /// `getroottree().getpath(node)` would return for them (lxml omits the
    /// positional suffix when the parent has a single child of that tag).
    fn brand_spec_children(spec: &XmlNode<'_>, view_id: i64) {
        let children = spec.element_children();
        for (index, child) in children.iter().enumerate() {
            let tag = child.tag().unwrap_or_default();
            let same_tag_count =
                children.iter().filter(|other| other.tag() == child.tag()).count();
            let positional = if same_tag_count > 1 {
                format!("[{}]", index + 1)
            } else {
                String::new()
            };
            let xpath = format!(
                "/{}/{}{}",
                spec.tag().unwrap_or_default(),
                tag,
                positional
            );
            child.set("data-oe-id", &view_id.to_string());
            child.set("data-oe-xpath", &xpath);
            child.set("data-oe-model", "ir.ui.view");
            child.set("data-oe-field", "arch");
        }
    }

    /// Combine `source` with `specs` like `_combine` does with
    /// `inherit_branding` (ir_ui_view.py:1024-1049): the combined root carries
    /// the primary view's branding, the spec children carry the inheriting
    /// view's, then run `distribute_branding`.
    fn distribute<'a>(
        source: &'a XmlTree,
        specs: &'a XmlTree,
        primary_id: i64,
        inheriting_id: i64,
    ) -> (Records, XmlNode<'a>) {
        let recs = testutil::view_recs();
        let source_root = source.root_element().unwrap();
        let spec_root = specs.root_element().unwrap();
        // _combine (ir_ui_view.py:1024-1029)
        source_root.set("data-oe-model", "ir.ui.view");
        source_root.set("data-oe-id", &primary_id.to_string());
        source_root.set("data-oe-field", "arch");
        brand_spec_children(&spec_root, inheriting_id);
        apply_inheritance_specs(&source_root, &[spec_root], true, None).unwrap();
        let root = source.root_element().unwrap();
        distribute_branding(&recs, root, None, "", &mut |_| 1);
        (recs, root)
    }

    /// test_branding_inherit: the initial node keeps the root view branding,
    /// the added node gets the extension view's.
    #[test]
    fn test_branding_inherit() {
        let source = XmlTree::parse_str("<root><item order=\"1\"/></root>").unwrap();
        let specs =
            XmlTree::parse_str("<xpath expr=\"//item\" position=\"before\"><item order=\"2\"/></xpath>")
                .unwrap();
        let (_recs, root) = distribute(&source, &specs, 1, 2);

        let items = root.iter_tag("item");
        assert_eq!(items.len(), 2);
        let initial = items.iter().find(|n| n.get("order") == Some("1")).unwrap();
        assert_eq!(initial.get("data-oe-id"), Some("1"), "initial should come from the root view");
        assert_eq!(
            initial.get("data-oe-xpath"),
            Some("/root[1]/item[1]"),
            "initial's xpath should be within the root view only"
        );
        let second = items.iter().find(|n| n.get("order") == Some("2")).unwrap();
        assert_eq!(second.get("data-oe-id"), Some("2"), "second should come from the extension view");
    }

    /// test_branding_inherit_replace_node: replaced nodes carry the xpath of
    /// the spec, the surviving node of the parent view is counted correctly.
    #[test]
    fn test_branding_inherit_replace_node() {
        let source = XmlTree::parse_str(
            "<hello><world></world><world><t t-out=\"hello\"/></world><world></world></hello>",
        )
        .unwrap();
        let specs = XmlTree::parse_str(
            "<xpath expr=\"/hello/world[1]\" position=\"replace\"><world>Is a ghetto</world>\
             <world>Wonder when I'll find paradise</world></xpath>",
        )
        .unwrap();
        let (_recs, root) = distribute(&source, &specs, 1, 2);

        let worlds = root.iter_tag("world");
        assert_eq!(worlds.len(), 4);
        // First world - has been replaced by inheritance
        assert_eq!(worlds[0].get("data-oe-xpath"), Some("/xpath/world[1]"));
        // Second world added by inheritance
        assert_eq!(worlds[1].get("data-oe-xpath"), Some("/xpath/world[2]"));
        // Third world - is not editable (contains t-out)
        assert_eq!(worlds[2].get("data-oe-xpath"), None, "node containing t-out is not branded");
        // Fourth world - should have a correct oe-xpath, which is 3rd in main view
        assert_eq!(
            worlds[3].get("data-oe-xpath"),
            Some("/hello[1]/world[3]"),
            "The node's xpath position should be correct"
        );
    }

    /// test_branding_distribute_inner: the branding of an inheriting node
    /// containing a qweb-active child is distributed to that child.
    #[test]
    fn test_branding_distribute_inner() {
        let source = XmlTree::parse_str("<root><item order=\"1\"/></root>").unwrap();
        let specs = XmlTree::parse_str(
            "<xpath expr=\"//item\" position=\"before\"><item order=\"2\">\
             <content t-att-href=\"foo\">bar</content></item></xpath>",
        )
        .unwrap();
        let (_recs, root) = distribute(&source, &specs, 1, 2);

        let items = root.iter_tag("item");
        assert_eq!(items.len(), 2);
        let added = items.iter().find(|n| n.get("order") == Some("2")).unwrap();
        assert_eq!(added.get("data-oe-model"), None, "branding moved to the child");
        let content = added.iter_tag("content").remove(0);
        assert_eq!(content.get("t-att-href"), Some("foo"));
        assert_eq!(content.get("data-oe-model"), Some("ir.ui.view"));
        assert_eq!(content.get("data-oe-id"), Some("2"));
        assert_eq!(content.get("data-oe-field"), Some("arch"));
        assert_eq!(content.get("data-oe-xpath"), Some("/xpath/item/content[1]"));
        let initial = items.iter().find(|n| n.get("order") == Some("1")).unwrap();
        assert_eq!(initial.get("data-oe-id"), Some("1"));
        assert_eq!(initial.get("data-oe-xpath"), Some("/root[1]/item[1]"));
    }

    /// test_branding_attribute_groups: a node with a groups attribute is
    /// branded like any other.
    #[test]
    fn test_branding_attribute_groups() {
        let source = XmlTree::parse_str("<root><item groups=\"base.group_no_one\"/></root>").unwrap();
        let specs = XmlTree::parse_str("<data/>").unwrap();
        let (recs, root) = distribute(&source, &specs, 7, 7);

        let item = root.iter_tag("item").remove(0);
        assert_eq!(item.get("groups"), Some("base.group_no_one"));
        assert_eq!(item.get("data-oe-model"), Some("ir.ui.view"));
        assert_eq!(item.get("data-oe-id"), Some("7"));
        assert_eq!(item.get("data-oe-field"), Some("arch"));
        assert_eq!(item.get("data-oe-xpath"), Some("/root[1]/item[1]"));
        let _ = recs;
    }

    /// test_call_no_branding: a `t-call` node is not branded.
    #[test]
    fn test_call_no_branding() {
        let source =
            XmlTree::parse_str("<root><item><span><t t-call=\"foo\"/></span></item></root>").unwrap();
        let specs = XmlTree::parse_str("<data/>").unwrap();
        let (recs, root) = distribute(&source, &specs, 7, 7);

        let t_node = root.iter_tag("t").remove(0);
        assert_eq!(t_node.get("t-call"), Some("foo"));
        assert_eq!(t_node.get("data-oe-model"), None);
        let _ = recs;
    }

    /// test_esc_no_branding: a `t-out` node is not branded.
    #[test]
    fn test_esc_no_branding() {
        let source = XmlTree::parse_str("<root><item><span t-out=\"foo\"/></item></root>").unwrap();
        let specs = XmlTree::parse_str("<data/>").unwrap();
        let (recs, root) = distribute(&source, &specs, 7, 7);

        let span = root.iter_tag("span").remove(0);
        assert_eq!(span.get("t-out"), Some("foo"));
        assert_eq!(span.get("data-oe-model"), None);
        let _ = recs;
    }

    /// test_ignore_unbrand: `t-ignore` removes the injected sub-view branding
    /// on the whole subtree, and the removal processing instructions.
    #[test]
    fn test_ignore_unbrand() {
        let source =
            XmlTree::parse_str("<root><item order=\"1\" t-ignore=\"true\"><t t-out=\"foo\"/></item></root>")
                .unwrap();
        let specs = XmlTree::parse_str(
            "<xpath expr=\"//item[@order='1']\" position=\"inside\"><item order=\"2\">\
             <content t-att-href=\"foo\">bar</content></item></xpath>",
        )
        .unwrap();
        let (recs, root) = distribute(&source, &specs, 1, 2);

        let outer = root.iter_tag("item").remove(0);
        assert_eq!(outer.get("data-oe-model"), None, "t-ignore applies to injected branding");
        for descendant in outer.descendants() {
            assert_eq!(descendant.get("data-oe-model"), None, "{descendant:?}");
            assert_eq!(descendant.get("data-oe-id"), None);
        }
        // the t-ignore branch also removes the node-removal markers
        assert_eq!(
            root.descendants().iter().filter(|n| n.is_processing_instruction()).count(),
            0,
        );
        let _ = recs;
    }

    /// `is_node_branded` / `_contains_branded` / `_pop_view_branding`
    /// (ir_ui_view.py:2527-2619).
    #[test]
    fn test_branding_helpers() {
        let recs = testutil::view_recs();
        let tree = XmlTree::parse_str(
            "<div groups=\"x\"><span t-out=\"0\"/><a t-att-href=\"y\"/></div>",
        )
        .unwrap();
        let root = tree.root_element().unwrap();
        let span = root.iter_tag("span").remove(0);
        let a = root.iter_tag("a").remove(0);

        assert!(is_node_branded(&recs, root), "groups makes the node branded");
        assert!(is_node_branded(&recs, a), "t-att-* makes the node branded");
        assert!(is_node_branded(&recs, span), "t-out starts with t-, like the Python check");
        assert!(_contains_branded(&recs, root));
        assert!(_contains_branded(&recs, span), "t-out == '0' is branded");
        // a `t` node is always branded
        let t_tree = XmlTree::parse_str("<t/>").unwrap();
        assert!(_contains_branded(&recs, t_tree.root_element().unwrap()));

        // _pop_view_branding pops exactly the movable attributes
        let branded_tree = XmlTree::parse_str(
            "<x data-oe-model=\"ir.ui.view\" data-oe-id=\"1\" keep=\"yes\" \
             data-oe-field=\"arch\" data-oe-xpath=\"/x[1]\" data-oe-source-id=\"3\"/>",
        )
        .unwrap();
        let branded = branded_tree.root_element().unwrap();
        let popped = _pop_view_branding(branded);
        assert_eq!(
            popped,
            vec![
                ("data-oe-model".to_string(), "ir.ui.view".to_string()),
                ("data-oe-id".to_string(), "1".to_string()),
                ("data-oe-field".to_string(), "arch".to_string()),
                ("data-oe-xpath".to_string(), "/x[1]".to_string()),
                ("data-oe-source-id".to_string(), "3".to_string()),
            ]
        );
        assert_eq!(branded.get("keep"), Some("yes"));
        assert_eq!(branded.get("data-oe-id"), None);
    }

    /// `_read_template_keys` (ir_ui_view.py:2515).
    #[test]
    fn test_read_template_keys() {
        testutil::block_on(async {
        let recs = testutil::view_recs();
        let ret = recs.call("_read_template_keys", &[], &Object::new()).await.unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(
            value,
            v!(["lang", "inherit_branding", "edit_translations"]),
        );
        });
    }
}
