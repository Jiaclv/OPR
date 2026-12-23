//! Tests of the `mail_compose_message.py:1-1477` port (unit
//! mail-wiz-mail_compose_message).

use std::sync::Arc;

use odoo::init::SUPERUSER_ID;
use odoo_orm::environments::Environment;
use odoo_orm::prelude::*;
use odoo_orm::registry::Registry;

use super::*;

#[test]
fn test_meta_describes_the_python_class() {
    let def = MailComposeMessage;
    assert_eq!(def.module(), "mail");
    let meta = def.meta();
    // `_name = 'mail.compose.message'`, `_inherit = ['mail.composer.mixin']`
    assert_eq!(meta.name.as_deref(), Some("mail.compose.message"));
    assert_eq!(meta.inherit, vec!["mail.composer.mixin".to_string()]);
    assert_eq!(meta.description.as_deref(), Some("Email composition wizard"));
    assert!(meta.transient);
    assert!(meta.log_access);
}

#[test]
fn test_fields_match_the_python_definitions() {
    let fields = MailComposeMessage.fields();
    let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(
        names,
        vec![
            "subject",
            "subject_placeholder",
            "body",
            "parent_id",
            "template_id",
            "attachment_ids",
            "attachment_links",
            "attachment_links_info",
            "email_layout_xmlid",
            "email_notification_allow_header",
            "email_add_signature",
            "email_from",
            "author_id",
            "composition_mode",
            "composition_batch",
            "composition_comment_option",
            "model",
            "model_is_thread",
            "res_ids",
            "res_domain",
            "res_domain_user_id",
            "record_alias_domain_id",
            "record_company_id",
            "message_type",
            "subtype_id",
            "subtype_is_log",
            "mail_activity_type_id",
            "reply_to",
            "reply_to_force_new",
            "reply_to_mode",
            "partner_cc_allowed",
            "partner_ids",
            "partner_cc_ids",
            "partner_ids_all_have_email",
            "notified_bcc_contains_share",
            "auto_delete",
            "auto_delete_keep_log",
            "force_send",
            "mail_server_id",
            "notify_author",
            "notify_author_mention",
            "notify_skip_followers",
            "scheduled_date",
            "use_exclusion_list",
            "template_name",
        ]
    );
    let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
    // subject = fields.Char('Subject', compute='_compute_subject', readonly=False, store=True)
    let subject = field("subject");
    assert_eq!(subject.ty, odoo_orm::fields::FieldType::Char);
    assert_eq!(subject.string.as_deref(), Some("Subject"));
    assert!(matches!(&subject.compute, Some(odoo_orm::fields::MethodSpec::Name("_compute_subject"))));
    assert_eq!(subject.readonly, Some(false));
    assert_eq!(subject.store, Some(true));
    // body = fields.Html('Contents', render_engine='qweb',
    //                    render_options={'post_process': True}, sanitize_style=True,
    //                    compute='_compute_body', readonly=False, store=True)
    let body = field("body");
    assert_eq!(body.ty, odoo_orm::fields::FieldType::Html);
    match &body.args {
        odoo_orm::fields::FieldArgs::Html { sanitize_style, .. } => assert_eq!(*sanitize_style, Some(true)),
        _ => panic!("body is a Html field"),
    }
    // attachment_ids = fields.Many2many('ir.attachment',
    //     'mail_compose_message_ir_attachments_rel', 'wizard_id', 'attachment_id', ...)
    let attachment_ids = field("attachment_ids");
    assert_eq!(attachment_ids.comodel(), Some("ir.attachment"));
    match &attachment_ids.args {
        odoo_orm::fields::FieldArgs::Many2many { relation, column1, column2, bypass_search_access, .. } => {
            assert_eq!(relation.as_deref(), Some("mail_compose_message_ir_attachments_rel"));
            assert_eq!(column1.as_deref(), Some("wizard_id"));
            assert_eq!(column2.as_deref(), Some("attachment_id"));
            assert_eq!(*bypass_search_access, Some(true));
        }
        _ => panic!("attachment_ids is a Many2many"),
    }
    // composition_mode = fields.Selection([...], string='Composition mode', default='comment')
    let composition_mode = field("composition_mode");
    match &composition_mode.args {
        odoo_orm::fields::FieldArgs::Selection { selection: Some(odoo_orm::fields::SelectionSpec::Static(pairs)), .. } => {
            assert_eq!(pairs.len(), 2);
            assert_eq!(pairs[0], ("comment".to_string(), "Post on a document".to_string()));
            assert_eq!(pairs[1], ("mass_mail".to_string(), "Email Mass Mailing".to_string()));
        }
        _ => panic!("composition_mode is a Selection"),
    }
    // reply_to_mode = fields.Selection([...], compute=..., inverse='_inverse_reply_to_mode')
    let reply_to_mode = field("reply_to_mode");
    assert!(matches!(&reply_to_mode.inverse, Some(odoo_orm::fields::MethodSpec::Name("_inverse_reply_to_mode"))));
    // use_exclusion_list = fields.Boolean('Use Exclusion List', default=True, copy=False)
    let use_exclusion_list = field("use_exclusion_list");
    assert_eq!(use_exclusion_list.copy, Some(false));
}

#[test]
fn test_methods_match_the_python_definitions() {
    let methods = MailComposeMessage.methods();
    let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
    assert_eq!(
        names,
        vec![
            "default_get",
            "_check_res_ids",
            "_check_res_domain",
            "_compute_subject",
            "_compute_subject_placeholder",
            "_compute_body",
            "_compute_attachment_ids",
            "_compute_attachment_links",
            "_compute_email_add_signature",
            "_compute_email_layout_xmlid",
            "_compute_authorship",
            "_compute_composition_batch",
            "_compute_model",
            "_compute_model_is_thread",
            "_compute_res_ids",
            "_compute_record_environment",
            "_compute_subtype_id",
            "_compute_subtype_is_log",
            "_compute_reply_to",
            "_compute_reply_to_force_new",
            "_compute_reply_to_mode",
            "_inverse_reply_to_mode",
            "_compute_partner_cc_allowed",
            "_compute_recipient_partners",
            "_compute_partner_ids_all_have_email",
            "_compute_notified_bcc_contains_share",
            "_compute_auto_delete",
            "_compute_auto_delete_keep_log",
            "_compute_force_send",
            "_compute_mail_server_id",
            "_compute_notify_author",
            "_compute_notify_author_mention",
            "_compute_notify_skip_followers",
            "_compute_scheduled_date",
            "_compute_lang",
            "_compute_render_model",
            "_compute_can_edit_body",
            "_compute_field_value",
            "_gc_lost_attachments",
            "action_schedule_message",
            "_prepare_schedule_message_post_values",
            "_action_schedule_message",
            "action_update_message",
            "action_send_mail",
            "_action_send_mail",
            "_get_body_with_full_composer_marker",
            "_action_send_mail_comment",
            "_action_send_mail_mass_mail",
            "_generate_mail_notification_values",
            "open_template_creation_wizard",
            "create_mail_template",
            "cancel_save_template",
            "_invalid_email_state",
            "_prepare_mail_values",
            "_manage_mail_values",
            "_prepare_mail_values_static",
            "_prepare_mail_values_dynamic",
            "_prepare_mail_values_rendered",
        ]
    );
    let flags_of = |name: &str| {
        methods.iter().find(|m| m.name == name).map(|m| m.flags.clone()).unwrap()
    };
    // @api.model
    assert!(flags_of("default_get").model);
    // @api.constrains
    assert_eq!(flags_of("_check_res_ids").constrains, vec!["res_ids"]);
    assert_eq!(flags_of("_check_res_domain").constrains, vec!["res_domain"]);
    // @api.autovacuum
    assert!(flags_of("_gc_lost_attachments").autovacuum);
    // @api.depends
    assert_eq!(flags_of("_compute_subject").depends, vec![
        "composition_mode", "model", "parent_id", "res_domain", "res_ids", "template_id",
    ]);
    assert_eq!(flags_of("_compute_attachment_links").depends, vec!["attachment_ids", "body"]);
    assert_eq!(flags_of("_compute_lang").depends, vec!["template_id"]);
    assert_eq!(flags_of("_compute_render_model").depends, vec!["model"]);
    // no decorator on the plain methods
    assert!(!flags_of("_inverse_reply_to_mode").model);
    assert!(!flags_of("action_send_mail").model);
    assert!(!flags_of("_prepare_mail_values").model);
}

// ---------------------------------------------------------------------------
// Pure-logic tests: the module-level helpers.
// ---------------------------------------------------------------------------

#[test]
fn test_parse_res_ids_shapes() {
    use shared::parse_res_ids;
    // already-valid lists pass through; falsy values are an empty list
    assert_eq!(parse_res_ids(&Value::from_vec(vec![v!(1), v!(2), v!(3)])).unwrap(), vec![1, 2, 3]);
    assert_eq!(parse_res_ids(&v!((1, 2))).unwrap(), vec![1, 2]);
    assert_eq!(parse_res_ids(&v!([])).unwrap(), Vec::<i64>::new());
    assert_eq!(parse_res_ids(&Value::Bool(false)).unwrap(), Vec::<i64>::new());
    assert_eq!(parse_res_ids(&Value::Null).unwrap(), Vec::<i64>::new());
    // strings are literal-evaled
    assert_eq!(parse_res_ids(&v!("[5, 7]")).unwrap(), vec![5, 7]);
    // non-int lists and garbage raise the ValidationError
    assert!(parse_res_ids(&v!("{'a': 1}")).is_err());
    assert!(parse_res_ids(&v!("not a list")).is_err());
    assert!(parse_res_ids(&v!({"a": 1})).is_err());
}

#[test]
fn test_extract_attachment_ids_from_html() {
    use shared::extract_attachment_ids_from_html;
    let html = r#"<img src="/web/image/42" data="/web/content/42"><a href="/web/content/7">x</a><p>/web/image/abc</p>"#;
    // Python returns a set: {42, 7} — the port keeps insertion order, deduped
    assert_eq!(extract_attachment_ids_from_html(html), vec![42, 7]);
    assert!(extract_attachment_ids_from_html("<p>no link</p>").is_empty());
}

// ---------------------------------------------------------------------------
// `default_get` over a registry fixture (the mixin super call chain).
// ---------------------------------------------------------------------------

odoo_orm::method! {
    /// The `default_get` of the class behind the wizard (the port of the
    /// mail.composer.mixin/base default_get the super call goes through).
    async fn stub_default_get_base(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(v!({"template_id": 5, "other": "kept"})))
    }
}

odoo_orm::method! {
    /// `_evaluate_res_ids` stand-in (the mail_compose_message_2 unit's method).
    async fn stub_evaluate_res_ids(recs: &Records, _args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = kwargs;
        let active_id = recs.env().context().get("stub_res_ids").cloned().unwrap_or(Value::Bool(false));
        Ok(Ret::Value(active_id))
    }
}

/// Install `method` in front of the chain of its name.
fn install(class: &mut odoo_orm::model_class::ModelClass, method: &Method) {
    let chain = class
        .methods
        .entry(method.name.to_string())
        .or_insert_with(|| Arc::new(MethodChain::from_methods(Vec::new())));
    let mut methods: Vec<Method> = chain.0.iter().map(|m| (**m).clone()).collect();
    methods.insert(0, method.clone());
    *chain = Arc::new(MethodChain::from_methods(methods));
}

/// Set the field up on its model (`Field._setup_attrs__`), like the registry
/// composition does (the cache keys are keyed with the model name).
fn defined(model: &str, field: FieldDef) -> FieldDef {
    let name = field.name.clone();
    let mut field = field;
    field.setup_attrs(model, &name);
    field
}

/// Install the base method chains on a class (the field writes go through the
/// base `check_access` / read machinery), like the registry composition does.
fn install_base(class: &mut odoo_orm::model_class::ModelClass) {
    for method in odoo_orm::models::base_model_methods() {
        install(class, &method);
    }
}

/// A helper model of the ORM machinery (`ir.default`, `ir.attachment`,
/// `res.partner`, …) with the base chains and the fields the computes read.
fn helper_model(registry: &mut Registry, name: &str, with_email: bool) {
    let mut class = ModelClass::new(name, ModelMeta::new(name));
    class.meta.log_access = false;
    class.fields.insert("id".to_string(), defined(name, FieldDef::id()));
    if with_email {
        class.fields.insert("email".to_string(), defined(name, FieldDef::char("email")));
    }
    install_base(&mut class);
    registry.set_model(name, Arc::new(class));
}

/// A `mail.compose.message` singleton over a null cursor, with this unit's
/// fields and methods, the stubs above and the helper models.
fn composer_fixture(db: &str) -> Records {
    let mut registry = Registry::init(db, Vec::new());
    let mut class = ModelClass::new("mail.compose.message", MailComposeMessage.meta());
    // the fixture declares no log-access columns (the registry composition
    // adds them to a `_log_access` model; the write paths then need them)
    class.meta.log_access = false;
    class.fields.insert("id".to_string(), defined("mail.compose.message", FieldDef::id()));
    for field in MailComposeMessage.fields() {
        class.fields.insert(field.name.clone(), defined("mail.compose.message", field));
    }
    install_base(&mut class);
    // the base `default_get` first, so the super call reaches it
    install(&mut class, &Method::new("default_get", stub_default_get_base));
    for method in MailComposeMessage.methods() {
        install(&mut class, &method);
    }
    install(&mut class, &Method::new("_evaluate_res_ids", stub_evaluate_res_ids));
    registry.set_model("mail.compose.message", Arc::new(class));
    // the models the field machinery and the computes touch
    helper_model(&mut registry, "ir.default", false);
    helper_model(&mut registry, "ir.attachment", true);
    helper_model(&mut registry, "res.partner", true);
    helper_model(&mut registry, "res.users", true);
    helper_model(&mut registry, "res.company", true);
    helper_model(&mut registry, "mail.message", false);
    helper_model(&mut registry, "mail.template", false);
    let env = Environment::null_cursor(Arc::new(registry));
    let class = env.registry().get_model("mail.compose.message").unwrap();
    Records::new(env, class, vec![Id::Db(1)])
}

#[tokio::test]
async fn test_default_get_filters_the_result_and_fills_create_uid() {
    let recs = composer_fixture("test_db_composer_default_get");
    let result = shared::ret_object(
        recs.call(
            "default_get",
            &[Value::from_vec(vec![v!("subject"), v!("create_uid")])],
            &Object::new(),
        )
        .await
        .unwrap(),
        "default_get",
    )
    .unwrap();
    // only the asked fields survive; create_uid is filled from the env
    assert_eq!(result.get("template_id"), None);
    assert_eq!(result.get("other"), None);
    assert_eq!(result.get("subject"), None);
    assert_eq!(result.get("create_uid"), Some(&v!(SUPERUSER_ID)));
}

// ---------------------------------------------------------------------------
// Behavioral tests of the computes over the fixture (the `_evaluate_res_ids`
// seam reads the `stub_res_ids` context key).
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_compute_composition_batch_follows_res_domain_and_res_ids() {
    let recs = composer_fixture("test_db_composer_batch");
    // a res_domain always batches
    recs.set("res_domain", "[['id', '=', 1]]").await.unwrap();
    recs.call("_compute_composition_batch", &[], &Object::new()).await.unwrap();
    assert_eq!(recs.get("composition_batch").await.unwrap(), Value::Bool(true));
    // res_ids with more than one id batch too
    recs.set("res_domain", Value::Bool(false)).await.unwrap();
    let recs2 = recs.with_context(vals! {"stub_res_ids": v!([1, 2])});
    recs2.call("_compute_composition_batch", &[], &Object::new()).await.unwrap();
    assert_eq!(recs2.get("composition_batch").await.unwrap(), Value::Bool(true));
    // void res_ids do not batch
    let recs3 = recs.with_context(vals! {"stub_res_ids": Value::Bool(false)});
    recs3.call("_compute_composition_batch", &[], &Object::new()).await.unwrap();
    assert_eq!(recs3.get("composition_batch").await.unwrap(), Value::Bool(false));
}

#[tokio::test]
async fn test_reply_to_mode_round_trip_through_its_inverse() {
    let recs = composer_fixture("test_db_composer_reply_to_mode");
    // reply_to_force_new True -> 'new'
    recs.set("reply_to_force_new", Value::Bool(true)).await.unwrap();
    recs.call("_compute_reply_to_mode", &[], &Object::new()).await.unwrap();
    assert_eq!(recs.get("reply_to_mode").await.unwrap(), v!("new"));
    // the inverse: any mode but 'new' resets reply_to and the flag
    recs.set("reply_to_mode", v!("update")).await.unwrap();
    recs.set("reply_to", v!("reply@x.y")).await.unwrap();
    recs.call("_inverse_reply_to_mode", &[], &Object::new()).await.unwrap();
    assert_eq!(recs.get("reply_to_force_new").await.unwrap(), Value::Bool(false));
    assert_eq!(recs.get("reply_to").await.unwrap(), Value::Bool(false));
}

#[tokio::test]
async fn test_get_body_with_full_composer_marker() {
    let recs = composer_fixture("test_db_composer_marker");
    // an empty body passes through
    recs.set("body", Value::Bool(false)).await.unwrap();
    let marker = shared::ret_value(
        recs.call("_get_body_with_full_composer_marker", &[], &Object::new()).await.unwrap(),
        "_get_body_with_full_composer_marker",
    )
    .unwrap();
    assert!(!marker.is_truthy());
    // a plain body gets the marker prepended
    recs.set("body", v!("<p>Hello</p>")).await.unwrap();
    let marker = shared::ret_value(
        recs.call("_get_body_with_full_composer_marker", &[], &Object::new()).await.unwrap(),
        "_get_body_with_full_composer_marker",
    )
    .unwrap();
    assert_eq!(
        marker.as_str(),
        Some("<span data-o-mail-full-composer=\"1\"></span><p>Hello</p>")
    );
    // a body already carrying the marker passes through unchanged
    recs.set("body", v!("<p data-o-mail-full-composer=\"1\">Hi</p>")).await.unwrap();
    let marker = shared::ret_value(
        recs.call("_get_body_with_full_composer_marker", &[], &Object::new()).await.unwrap(),
        "_get_body_with_full_composer_marker",
    )
    .unwrap();
    assert_eq!(marker.as_str(), Some("<p data-o-mail-full-composer=\"1\">Hi</p>"));
}

#[tokio::test]
async fn test_invalid_email_state_depends_on_the_log_keeping() {
    let recs = composer_fixture("test_db_composer_state");
    // auto_delete without keep_log: 'cancel'; keeping logs: 'exception'
    recs.set("auto_delete", Value::Bool(true)).await.unwrap();
    recs.set("auto_delete_keep_log", Value::Bool(false)).await.unwrap();
    let state = shared::ret_value(
        recs.call("_invalid_email_state", &[], &Object::new()).await.unwrap(),
        "_invalid_email_state",
    )
    .unwrap();
    assert_eq!(state, v!("cancel"));
    recs.set("auto_delete_keep_log", Value::Bool(true)).await.unwrap();
    let state = shared::ret_value(
        recs.call("_invalid_email_state", &[], &Object::new()).await.unwrap(),
        "_invalid_email_state",
    )
    .unwrap();
    assert_eq!(state, v!("exception"));
}

#[tokio::test]
async fn test_manage_mail_values_passes_the_dict_through() {
    let recs = composer_fixture("test_db_composer_manage");
    let mail_values_all = vals!({"5": v!({"subject": "Hello"})});
    let result = shared::ret_object(
        recs.call("_manage_mail_values", &[Value::Object(mail_values_all)], &Object::new())
            .await
            .unwrap(),
        "_manage_mail_values",
    )
    .unwrap();
    assert_eq!(result.get("5").and_then(|v| v.as_object()).unwrap().get("subject"), Some(&v!("Hello")));
}
