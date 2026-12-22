//! Port of the module-level definitions of `odoo/addons/base/models/ir_ui_view.py`
//! lines 33-143 that belong to unit base-ir-ui-view: `att_names` (L67),
//! `get_view_arch_from_file` (L94) and the regexes used by the first part of
//! `IrUiView`.
//!
//! Not ported here:
//! - `_hasclass` (L87): registered in Python as an XPath extension function;
//!   the port ships it inside `odoo_tools::xml_utils::xpath` (every
//!   `xpath_elements` evaluation has it), which is where `TestXPathExtentions::
//!   test_hasclass` exercises it.
//! - the constants `MOVABLE_BRANDING`, `VIEW_MODIFIERS`, `QUARTER_PERIODS`,
//!   `RELATIVE_PERIODS` and `COMP_REGEX`: only used by the methods of lines
//!   1460-2807 (unit base-ir-ui-view-2), which define them on their side.

use std::sync::LazyLock;

use odoo::prelude::*;
use odoo_tools::xml_utils::serialize;
use odoo_tools::xml_utils::tree::XmlTree;

/// `att_names(name)` (ir_ui_view.py:67): the plain, `t-att-` and `t-attf-`
/// spellings of an attribute name (the Python form is a generator).
pub fn att_names(name: &str) -> Vec<String> {
    vec![name.to_string(), format!("t-att-{name}"), format!("t-attf-{name}")]
}

/// `ref_re` (ir_ui_view.py:49): matches the `[view_type]_view_ref` keys and
/// values inside a `context` attribute of a field node. The Python pattern
/// back-references the opening quote (`(['"])...\1`); the `regex` crate has no
/// backreferences, so the two quoting styles are spelled out as alternatives
/// (group 1/2 for the single-quoted form, 3/4 for the double-quoted one).
pub static REF_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(
        r#"'(\w+_view_ref)'\s*:\s*'([.\w]+)'|"(\w+_view_ref)"\s*:\s*"([.\w]+)""#,
    )
    .unwrap()
});

/// The `(view_type, view_id)` pairs of a context string, per [`REF_RE`].
pub fn ref_re_captures(context: &str) -> Vec<(String, String)> {
    REF_RE
        .captures_iter(context)
        .map(|caps| {
            let (view_type, view_id) = if caps.get(1).is_some() {
                (caps.get(1), caps.get(2))
            } else {
                (caps.get(3), caps.get(4))
            };
            (
                view_type.map(|m| m.as_str().to_string()).unwrap_or_default(),
                view_id.map(|m| m.as_str().to_string()).unwrap_or_default(),
            )
        })
        .collect()
}

// TRANSLATED_ATTRS_RE (ir_ui_view.py:142) is built from `TRANSLATED_ATTRS`
// (tools/translate.py:86 plus its `t-attf-` variants), which lives in the
// modules crate (`odoo_modules::translate_io::TRANSLATED_ATTRS`, unit
// modules-translate) -- a dependency this unit does not have. The list below is
// transcribed from translate.py and must be kept in sync with it; the
// integrator may switch the source once both units are merged.
pub(crate) static TRANSLATED_ATTRS: &[&str] = &[
    "string",
    "add-label",
    "help",
    "sum",
    "avg",
    "confirm",
    "placeholder",
    "alt",
    "title",
    "aria-label",
    "aria-keyshortcuts",
    "aria-placeholder",
    "aria-roledescription",
    "aria-valuetext",
    "value_label",
    "data-tooltip",
    "label",
    "confirm-label",
    "cancel-label",
    "confirm-title",
];

/// `TRANSLATED_ATTRS_RE` (ir_ui_view.py:142): `@(attr1|attr2|...)\b`.
pub static TRANSLATED_ATTRS_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
    let mut pattern = String::from("@(");
    for (index, attr) in TRANSLATED_ATTRS.iter().enumerate() {
        if index > 0 {
            pattern.push('|');
        }
        pattern.push_str(attr);
        // the Python set also holds the `t-attf-{attr}` variants
        pattern.push_str(&format!("|t-attf-{attr}"));
    }
    pattern.push_str(")\\b");
    regex::Regex::new(&pattern).unwrap()
});

/// `WRONGCLASS` (ir_ui_view.py:143): error-prone uses of `@class` in an xpath.
pub static WRONGCLASS: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"(@class\s*=|=\s*@class|contains\(@class)").unwrap());

/// `get_view_arch_from_file(filepath, xmlid)` (ir_ui_view.py:94): read the
/// arch of the view with the given xml id out of the data file at ``filepath``.
///
/// Returns `None` (and logs a warning) when the file has no arch for it. The
/// Python `_fix_multiple_roots` call on the `arch` field (ir_ui_view.py:110)
/// belongs to the modules crate (`odoo_modules::convert`, unit
/// modules-loading); see the `todo!` at the call site.
pub fn get_view_arch_from_file(filepath: &str, xmlid: &str) -> OdooResult<Option<String>> {
    let (module, view_id) = xmlid
        .split_once('.')
        .ok_or_else(|| OdooError::internal(format!("invalid xmlid {xmlid:?} in get_view_arch_from_file")))?;

    let mut xpath = format!("//*[@id='{xmlid}' or @id='{view_id}']");
    // when view is created from model with inheritS of ir_ui_view, the
    // xmlid has been suffixed by '_ir_ui_view'. We need to also search
    // for views without this prefix.
    if let Some(prefix) = view_id.strip_suffix("_ir_ui_view") {
        // len('_ir_ui_view') == 11
        xpath = format!(
            "{} or @id='{}' or @id='{}']",
            &xpath[..xpath.len() - 1],
            &xmlid[..xmlid.len() - "_ir_ui_view".len()],
            prefix,
        );
    }

    let content = std::fs::read_to_string(filepath)?;
    let document = XmlTree::parse_str(&content)?;
    let Some(root) = document.root_element() else {
        return Ok(None);
    };
    for node in odoo_tools::xml_utils::xpath::xpath_elements(root, &xpath, &[])? {
        match node.tag().as_deref() {
            Some("record") => {
                let field_arch = odoo_tools::xml_utils::xpath::xpath_elements(
                    node,
                    "field[@name='arch']",
                    &[],
                )?
                .into_iter()
                .next();
                if field_arch.is_some() {
                    // Python: _fix_multiple_roots(field_arch) (tools/convert.py,
                    // loaded through odoo-modules), then the field children are
                    // serialized into the arch string
                    let _ = field_arch;
                    todo!("TODO(port): ir_ui_view.py:110 uses convert._fix_multiple_roots (unit modules-loading)");
                }
                let field_view = odoo_tools::xml_utils::xpath::xpath_elements(
                    node,
                    "field[@name='view_id']",
                    &[],
                )?
                .into_iter()
                .next();
                if let Some(field_view) = field_view {
                    let ref_ = field_view.get("ref").unwrap_or_default();
                    // Python: ref.rpartition('.') -- ('', '', whole) when there
                    // is no separator
                    let (ref_module, ref_view_id) = match ref_.rfind('.') {
                        Some(pos) => (&ref_[..pos], &ref_[pos + 1..]),
                        None => ("", ref_),
                    };
                    let ref_xmlid = format!(
                        "{}.{}",
                        if ref_module.is_empty() { module } else { ref_module },
                        ref_view_id
                    );
                    return get_view_arch_from_file(filepath, &ref_xmlid);
                }
                return Ok(None);
            }
            Some("template") => {
                // The following dom operations has been copied from convert.py's _tag_template()
                // Python renames the element tag (`node.tag = 't'`, or 'data'
                // when the template inherits); the serializer cannot rename
                // retroactively, so the tag is rewritten in the serialized
                // form below (the node is a root element here, so only the
                // head and the tail match it).
                let new_tag;
                if node.get("inherit_id").is_none() {
                    node.set("t-name", xmlid);
                    new_tag = "t";
                } else {
                    new_tag = "data";
                }
                node.remove_attribute("id");
                let serialized = serialize::tostring(&node)?;
                return Ok(Some(rename_root_tag(&serialized, new_tag)));
            }
            _ => {}
        }
    }

    // Python: _logger.warning("Could not find view arch definition in file
    // '%s' for xmlid '%s'", filepath, xmlid) -- the unit crate has no `log`
    // dependency, so the port logs through the server logger
    odoo::logging::Logger::new("odoo.addons.base.models.ir_ui_view").warning(format!(
        "Could not find view arch definition in file '{}' for xmlid '{}'",
        filepath,
        xmlid,
    ));
    Ok(None)
}

/// Rewrite the tag of a serialized root element (`node.tag = ...` on a root
/// node in the Python source). Only the first opening tag and the last closing
/// tag are affected.
fn rename_root_tag(serialized: &str, tag: &str) -> String {
    let (head, rest) = match serialized.find('>') {
        Some(end) => serialized.split_at(end + 1),
        None => return serialized.to_string(),
    };
    let Some(after_open) = head.strip_prefix('<') else {
        return serialized.to_string();
    };
    let old_tag_len = after_open
        .find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '-' || c == ':' || c == '.'))
        .unwrap_or(after_open.len());
    let old_tag = &after_open[..old_tag_len];
    // self-closing root (`<template/>`)
    if head.ends_with("/>") {
        return format!("<{tag}/>");
    }
    let closing = format!("</{old_tag}>");
    match rest.rfind(&closing) {
        Some(_) => format!("<{tag}{}{}</{tag}>", &after_open[old_tag_len..], &rest[..rest.len() - closing.len()]),
        None => format!("<{tag}{}{rest}", &after_open[old_tag_len..]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_temp(path: &str, content: &str) -> String {
        let dir = std::env::temp_dir().join("odoo_port_ir_ui_view_tests");
        std::fs::create_dir_all(&dir).unwrap();
        let full = dir.join(path);
        std::fs::write(&full, content).unwrap();
        full.to_string_lossy().into_owned()
    }

    #[test]
    fn test_att_names() {
        // att_names('foo') yields 'foo', 't-att-foo', 't-attf-foo'
        assert_eq!(att_names("foo"), vec!["foo", "t-att-foo", "t-attf-foo"]);
    }

    #[test]
    fn test_translated_attrs_re() {
        // TRANSLATED_ATTRS_RE matches @attr for every translated attribute
        assert!(TRANSLATED_ATTRS_RE.is_match("@string == 'x'"));
        assert!(TRANSLATED_ATTRS_RE.is_match("@aria-label"));
        assert!(TRANSLATED_ATTRS_RE.is_match("@t-attf-title"));
        assert!(!TRANSLATED_ATTRS_RE.is_match("@unknown"));
        // word boundary: @labels is not @label
        assert!(!TRANSLATED_ATTRS_RE.is_match("@labels"));
    }

    #[test]
    fn test_wrongclass_re() {
        assert!(WRONGCLASS.is_match("//field[@class='x']"));
        assert!(WRONGCLASS.is_match("//div[contains(@class, 'x')]"));
        assert!(!WRONGCLASS.is_match("//field[@name='class']"));
    }

    #[test]
    fn test_ref_re() {
        // ref_re extracts the `[view_type]_view_ref` keys of a context string
        let context = "{'list_view_ref': 'module.a', \"form_view_ref\": \"module.b\", 'other': 'x'}";
        let refs = ref_re_captures(context);
        assert_eq!(refs.len(), 2);
        assert_eq!(refs[0], ("list_view_ref".to_string(), "module.a".to_string()));
        assert_eq!(refs[1], ("form_view_ref".to_string(), "module.b".to_string()));
        // a non view_ref key is not matched
        assert!(ref_re_captures("{'other': 'x'}").is_empty());
    }

    #[test]
    fn test_get_view_arch_from_file_template() {
        // a <template> record: the dom operations of convert.py's _tag_template
        let content = r#"<odoo>
            <template id="dummy"><div><span>something</span></div></template>
        </odoo>"#;
        let path = write_temp("template_view.xml", content);
        let arch = get_view_arch_from_file(&path, "base.dummy").unwrap().unwrap();
        assert!(arch.contains("<div>"), "{arch}");
        assert!(arch.contains("<t t-name=\"base.dummy\">"), "{arch}");
        assert!(!arch.contains("<template"), "{arch}");
        assert!(!arch.contains(" id="), "{arch}");
        assert!(!arch.contains("tag="), "{arch}");
    }

    #[test]
    fn test_get_view_arch_from_file_missing() {
        let content = r#"<odoo><template id="dummy"><div/></template></odoo>"#;
        let path = write_temp("template_view2.xml", content);
        // another xmlid: nothing found, None + a warning (the Python logs it)
        assert!(get_view_arch_from_file(&path, "base.absent").unwrap().is_none());
    }

    #[test]
    fn test_get_view_arch_from_file_suffix() {
        // a view created through an inherits model has an xmlid suffixed with
        // '_ir_ui_view'; the lookup also tries the id without the suffix
        let content = r#"<odoo>
            <record id="partner_form" model="ir.ui.view">
                <field name="name">Partner Form</field>
                <field name="arch" type="xml">
                    <form><field name="name"/></form>
                </field>
            </record>
        </odoo>"#;
        let path = write_temp("record_view.xml", content);
        // the record branch needs convert._fix_multiple_roots (unit
        // modules-loading); assert that the xmlid without the suffix at least
        // reaches the record node -- the panic of the todo carries the marker
        let result = std::panic::catch_unwind(|| {
            get_view_arch_from_file(&path, "base.partner_form_ir_ui_view").unwrap()
        });
        let payload = match result {
            Err(payload) => {
                let text = payload
                    .downcast_ref::<String>()
                    .cloned()
                    .or_else(|| payload.downcast_ref::<&str>().map(|s| s.to_string()))
                    .unwrap_or_default();
                text
            }
            Ok(arch) => panic!("expected the _fix_multiple_roots todo, got {arch:?}"),
        };
        assert!(
            payload.contains("_fix_multiple_roots"),
            "expected the _fix_multiple_roots todo, got {payload:?}",
        );
    }
}
