//! Tests of unit mail-mdl-mail_template: the registration tables of the
//! `mail.template` model and the pure helpers of `mail_template.py`.

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::fields::{DomainSpec, FieldArgs};
use odoo_orm::method::{MethodCtx, Ret};
use odoo_orm::model_class::{MethodChain, ModelClass};
use odoo_orm::registry::Registry;

use super::generate;
use super::*;

/// A bare `mail.template` class over a null-cursor environment (no database:
/// the queries succeed and return no rows).
fn test_recs() -> Records {
    let mut registry = Registry::init("mail_template_tests", Vec::new());
    let mut class = ModelClass::new("mail.template", MailTemplate.meta());
    for field in MailTemplate.fields() {
        class.fields.insert(field.name.clone(), field);
    }
    registry.set_model("mail.template", Arc::new(class));
    odoo_orm::environments::Environment::null_cursor(Arc::new(registry)).model("mail.template")
}

/// Invoke a registered method with no `super()` in its chain.
async fn call_method(recs: &Records, name: &str, args: &[Value], kwargs: &Object) -> OdooResult<Ret> {
    let func = MailTemplate
        .methods()
        .into_iter()
        .find(|m| m.name == name)
        .unwrap_or_else(|| panic!("method {name} not registered"))
        .func;
    func(
        recs,
        args,
        kwargs,
        &mut MethodCtx::new(Arc::new(MethodChain::from_methods(Vec::new())), 0),
    )
    .await
}

#[test]
fn test_meta_describes_the_python_class() {
    let meta = MailTemplate.meta();
    assert_eq!(MailTemplate.module(), "mail");
    // `_name = 'mail.template'`, `_description = 'Email Template'`
    assert_eq!(meta.name.as_deref(), Some("mail.template"));
    assert_eq!(meta.description.as_deref(), Some("Email Template"));
    // `_inherit = ['mail.render.mixin', 'template.reset.mixin']`
    assert_eq!(
        meta.inherit,
        vec!["mail.render.mixin".to_string(), "template.reset.mixin".to_string()]
    );
    // `_order = 'user_id, name, id'`
    assert_eq!(meta.order.as_deref(), Some("user_id, name, id"));
    // `_unrestricted_rendering = True` — no ModelMeta slot (status file)
    assert!(MailTemplate::UNRESTRICTED_RENDERING);
}

#[test]
fn test_fields_match_the_python_definitions() {
    let fields = MailTemplate.fields();
    let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(
        names,
        vec![
            "name",
            "description",
            "active",
            "template_category",
            "model_id",
            "model",
            "subject",
            "email_from",
            "user_id",
            "use_default_to",
            "email_to",
            "partner_to",
            "email_cc",
            "partner_cc",
            "reply_to",
            "body_html",
            "attachment_ids",
            "report_template_ids",
            "email_layout_xmlid",
            "email_layout_force_header",
            "email_layout_force_footer",
            "mail_server_id",
            "scheduled_date",
            "auto_delete",
            "ref_ir_act_window",
            "can_write",
            "is_template_editor",
            "has_dynamic_reports",
            "has_mail_server",
        ]
    );
    let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
    // template_category: Selection(compute, search)
    let category = field("template_category");
    assert_eq!(
        category.compute.as_ref().and_then(|c| c.as_name()),
        Some("_compute_template_category")
    );
    assert_eq!(
        category.search.as_ref().and_then(|s| s.as_name()),
        Some("_search_template_category")
    );
    // model_id: Many2one('ir.model', ondelete='cascade', domain=_get_non_abstract_models_domain)
    let model_id = field("model_id");
    assert_eq!(model_id.comodel(), Some("ir.model"));
    let FieldArgs::Many2one { ondelete, domain, .. } = &model_id.args else {
        panic!("model_id is a many2one");
    };
    assert_eq!(ondelete.as_deref(), Some("cascade"));
    assert!(matches!(domain, DomainSpec::Callable(_)));
    // model: related, indexed, stored, readonly
    let model = field("model");
    assert_eq!(model.related.as_deref(), Some("model_id.model"));
    assert_eq!(model.index, Some(odoo_orm::fields::IndexSpec::BTree));
    assert_eq!(model.store, Some(true));
    assert_eq!(model.readonly, Some(true));
    // subject: translated, prefetched
    let subject = field("subject");
    assert_eq!(subject.prefetch, Some(true));
    let FieldArgs::Char { translate, .. } = &subject.args else {
        panic!("subject is a char field");
    };
    assert!(translate.is_some());
    // user_id: domain expression
    let user_id = field("user_id");
    let FieldArgs::Many2one { domain, .. } = &user_id.args else {
        panic!("user_id is a many2one");
    };
    assert!(matches!(domain, DomainSpec::Expr(expr) if expr == "[('share', '=', False)]"));
    // body_html: Html(translate, sanitize='email_outgoing', prefetch)
    let body_html = field("body_html");
    let FieldArgs::Html { translate, sanitize, .. } = &body_html.args else {
        panic!("body_html is an html field");
    };
    assert!(translate.is_some());
    assert_eq!(*sanitize, Some(odoo_orm::fields::SanitizeSpec::EmailOutgoing));
    assert_eq!(body_html.prefetch, Some(true));
    // attachment_ids: explicit relation, bypass_search_access
    let attachment_ids = field("attachment_ids");
    let FieldArgs::Many2many { relation, column1, column2, bypass_search_access, .. } = &attachment_ids.args
    else {
        panic!("attachment_ids is a many2many");
    };
    assert_eq!(relation.as_deref(), Some("email_template_attachment_rel"));
    assert_eq!(column1.as_deref(), Some("email_template_id"));
    assert_eq!(column2.as_deref(), Some("attachment_id"));
    assert_eq!(*bypass_search_access, Some(true));
    // report_template_ids: explicit relation + domain expression
    let report_template_ids = field("report_template_ids");
    let FieldArgs::Many2many { relation, column1, column2, domain, .. } = &report_template_ids.args
    else {
        panic!("report_template_ids is a many2many");
    };
    assert_eq!(relation.as_deref(), Some("mail_template_ir_actions_report_rel"));
    assert_eq!(column1.as_deref(), Some("mail_template_id"));
    assert_eq!(column2.as_deref(), Some("ir_actions_report_id"));
    assert!(matches!(domain, DomainSpec::Expr(expr) if expr == "[('model', '=', model)]"));
    // mail_server_id: index='btree_not_null', readonly=False
    let mail_server_id = field("mail_server_id");
    assert_eq!(mail_server_id.index, Some(odoo_orm::fields::IndexSpec::BTreeNotNull));
    assert_eq!(mail_server_id.readonly, Some(false));
    // ref_ir_act_window: readonly, copy=False
    let ref_ir_act_window = field("ref_ir_act_window");
    assert_eq!(ref_ir_act_window.readonly, Some(true));
    assert_eq!(ref_ir_act_window.copy, Some(false));
    // the boolean defaults (`active`/`use_default_to`/`auto_delete` default
    // True; the layout booleans default False)
    let default_is = |name: &str, expected: Value| {
        matches!(
            field(name).default,
            Some(odoo_orm::fields::MethodSpec::Static(ref v)) if *v == expected
        )
    };
    assert!(default_is("active", v!(true)));
    assert!(default_is("use_default_to", v!(true)));
    assert!(default_is("auto_delete", v!(true)));
    assert!(default_is("email_layout_force_header", v!(false)));
    assert!(default_is("email_layout_force_footer", v!(false)));
}

#[test]
fn test_methods_match_the_python_definitions() {
    let methods = MailTemplate.methods();
    let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
    assert_eq!(
        names,
        vec![
            "default_get",
            "_get_non_abstract_models_domain",
            "_compute_has_dynamic_reports",
            "_compute_has_mail_server",
            "_compute_render_model",
            "_compute_can_write",
            "_compute_is_template_editor",
            "_compute_template_category",
            "_search_template_category",
            "_onchange_model",
            "_fix_attachment_ownership",
            "_check_abstract_models",
            "_check_can_be_rendered",
            "_get_dynamic_field_names",
            "create",
            "write",
            "unlink",
            "copy",
            "unlink_action",
            "create_action",
            "action_open_mail_preview",
            "_generate_template_attachments",
            "_generate_template_recipients",
            "_generate_template_scheduled_date",
            "_generate_template_static_values",
            "_generate_template",
            "_parse_partner_list_ids",
            "_send_check_access",
            "send_mail",
            "send_mail_batch",
            "_prepare_custom_email_values",
            "_has_post_access",
            "_has_unsafe_expression_template_qweb",
            "_has_unsafe_expression_template_inline_template",
            "_expression_is_default",
        ]
    );
    let flags_of = |name: &str| {
        methods.iter().find(|m| m.name == name).map(|m| m.flags.clone()).unwrap()
    };
    // @api.model
    assert!(flags_of("default_get").model);
    assert!(flags_of("_search_template_category").model);
    // @api.model_create_multi
    assert!(flags_of("create").create_multi);
    // @api.onchange("model")
    assert_eq!(flags_of("_onchange_model").onchange, vec!["model"]);
    // @api.depends('model')
    assert_eq!(flags_of("_compute_has_dynamic_reports").depends, vec!["model"]);
    assert_eq!(flags_of("_compute_render_model").depends, vec!["model"]);
    // @api.depends_context('uid')
    assert_eq!(flags_of("_compute_can_write").depends_context, vec!["uid"]);
    assert_eq!(flags_of("_compute_is_template_editor").depends_context, vec!["uid"]);
    // @api.depends('active', 'description')
    assert_eq!(flags_of("_compute_template_category").depends, vec!["active", "description"]);
}

#[test]
fn test_defs_lists_mail_template() {
    let defs = defs();
    assert_eq!(defs.len(), 1);
    assert_eq!(defs[0].meta().name.as_deref(), Some("mail.template"));
}

#[test]
fn test_parse_partner_list_ids_shapes() {
    // a Python-literal list of ints
    assert_eq!(generate::parse_partner_list_ids_impl("[1, 2, 3]").unwrap(), vec![1, 2, 3]);
    // the empty forms
    assert_eq!(generate::parse_partner_list_ids_impl("").unwrap(), Vec::<i64>::new());
    assert_eq!(generate::parse_partner_list_ids_impl("[]").unwrap(), Vec::<i64>::new());
    // a comma-separated list (the literal_eval fallback)
    assert_eq!(generate::parse_partner_list_ids_impl("4, 5,").unwrap(), vec![4, 5]);
    // a single value (wrapped in a list by Python)
    assert_eq!(generate::parse_partner_list_ids_impl("7").unwrap(), vec![7]);
    // non-int items are dropped (the `to_id` filter)
    assert_eq!(generate::parse_partner_list_ids_impl("['x', 8, '  ']").unwrap(), vec![8]);
    // a quoted int string inside the literal parses
    assert_eq!(generate::parse_partner_list_ids_impl("['9']").unwrap(), vec![9]);
    // floats truncate (Python `int(10.0)`)
    assert_eq!(generate::parse_partner_list_ids_impl("[10.0]").unwrap(), vec![10]);
}

#[test]
fn test_get_dynamic_field_names_matches_the_python_set() {
    // mail_template.py:246-257
    assert_eq!(
        crud::DYNAMIC_FIELD_NAMES.to_vec(),
        vec![
            "body_html",
            "email_cc",
            "email_from",
            "email_to",
            "lang",
            "partner_cc",
            "partner_to",
            "reply_to",
            "scheduled_date",
            "subject",
        ]
    );
}

#[tokio::test]
async fn test_search_template_category_rejects_other_operators() {
    let recs = test_recs();
    // Python: `if operator != 'in': return NotImplemented`
    let err = call_method(&recs, "_search_template_category", &[v!("="), v!(["base_template"])], &Object::new())
        .await
        .err()
        .expect("NotImplemented");
    assert!(err.to_string().contains("NotImplemented"), "{err}");
}

// The domain branches of `_search_template_category` need an `ir.model.data`
// in the registry (the subselect of the xml ids); the record-driven paths are
// exercised against PostgreSQL in the mail test suite (not ported here — see
// the status file).

#[tokio::test]
async fn test_get_non_abstract_models_domain_reads_the_registry() {
    let recs = test_recs();
    // `_get_non_abstract_models_domain()` on a registry that only holds the
    // (concrete) mail.template: the 'model' 'not in' leaf carries no abstract
    // model.
    let ret = call_method(&recs, "_get_non_abstract_models_domain", &[], &Object::new())
        .await
        .unwrap();
    let Ret::Value(value) = ret else {
        panic!("a domain value");
    };
    assert_eq!(value.py_repr(), "[('model', 'not in', [])]");
}
