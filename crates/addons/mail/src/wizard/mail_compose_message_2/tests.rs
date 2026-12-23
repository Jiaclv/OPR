//! Tests of the `mail_compose_message.py:1479-1756` port (unit
//! mail-wiz-mail_compose_message_2).

use std::sync::{Arc, Mutex, OnceLock};

use odoo_orm::environments::Environment;
use odoo_orm::prelude::*;
use odoo_orm::registry::Registry;

use super::*;

#[test]
fn test_defs_registers_the_extension() {
    let defs = defs();
    assert_eq!(defs.len(), 1);
    let meta = defs[0].meta();
    // `_inherit = 'mail.compose.message'`, no `_name`: a pure extension
    assert_eq!(meta.name, None);
    assert_eq!(meta.inherit, vec!["mail.compose.message".to_string()]);
    // the fields belong to the defining unit
    assert!(defs[0].fields().is_empty());
}

#[test]
fn test_methods_match_the_python_definitions() {
    let methods = MailComposeMessageMethods.methods();
    let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
    assert_eq!(
        names,
        vec![
            "_process_mail_values_state",
            "_generate_template_for_composer",
            "_get_blacklist_record_ids",
            "_get_done_emails",
            "_get_optout_emails",
            "_get_recipients_data",
            "_evaluate_res_domain",
            "_evaluate_res_ids",
            "_set_value_from_template",
        ]
    );
    // no decorator on any of these methods
    for method in &methods {
        assert!(!method.flags.model);
        assert!(method.flags.depends.is_empty());
        assert!(method.flags.constrains.is_empty());
    }
}

// ---------------------------------------------------------------------------
// Pure-logic test of the `composer_force_res_ids or res_ids or active_ids`
// selection of `_evaluate_res_ids` (mail_compose_message.py:1713).
// ---------------------------------------------------------------------------

#[test]
fn test_evaluate_res_ids_choice_order() {
    use shared::parse_res_ids;
    let force = Value::from_vec(vec![v!(9)]);
    let res_ids = v!("[3]");
    let active_ids = Value::from_vec(vec![v!(1), v!(2)]);
    // the first truthy operand wins
    let chosen = match Some(&force) {
        Some(force_res_ids) => force_res_ids.clone(),
        None if res_ids.is_truthy() => res_ids.clone(),
        None => active_ids.clone(),
    };
    assert_eq!(parse_res_ids(&chosen).unwrap(), vec![9]);
    // falsy res_ids fall back on active_ids
    let res_ids = Value::Bool(false);
    let chosen = match None::<&Value> {
        Some(force_res_ids) => force_res_ids.clone(),
        None if res_ids.is_truthy() => res_ids.clone(),
        None => active_ids.clone(),
    };
    assert_eq!(parse_res_ids(&chosen).unwrap(), vec![1, 2]);
    // all falsy: the last operand is used and parses as an empty list
    assert!(parse_res_ids(&Value::Null).unwrap().is_empty());
}

// ---------------------------------------------------------------------------
// The `mail.template._generate_template` calls the tests observe.
// ---------------------------------------------------------------------------

static GENERATE_CALLS: OnceLock<Mutex<Vec<Object>>> = OnceLock::new();

fn generate_calls() -> std::sync::MutexGuard<'static, Vec<Object>> {
    GENERATE_CALLS.get_or_init(|| Mutex::new(Vec::new())).lock().unwrap()
}

odoo_orm::method! {
    /// `mail.template._generate_template` stand-in: records its kwargs and
    /// returns a fixed render result keyed by the res_id strings.
    async fn stub_generate_template(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut call = Object::new();
        call.insert("res_ids".to_string(), args.first().cloned().unwrap_or(Value::Bool(false)));
        call.insert("render_fields".to_string(), args.get(1).cloned().unwrap_or(Value::Bool(false)));
        for (key, value) in kwargs {
            call.insert(key.clone(), value.clone());
        }
        generate_calls().push(call);
        Ok(Ret::Value(v!({"5": v!({"body_html": "<p>Hello</p>", "email_to": "x@y.z", "partner_to": "4", "email_cc": false})})))
    }
}

odoo_orm::method! {
    /// `_invalid_email_state` stand-in (the mail_compose_message unit's
    /// method): the 'exception' branch.
    async fn stub_invalid_email_state(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(v!("exception")))
    }
}

odoo_orm::method! {
    /// `_get_blacklist_record_ids` stand-in: the first record is blacklisted.
    async fn stub_blacklist_ids(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(v!([1])))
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

/// Install the base method chains on a class (the field writes go through the
/// base `check_access` / read machinery), like the registry composition does.
fn install_base(class: &mut odoo_orm::model_class::ModelClass) {
    for method in odoo_orm::models::base_model_methods() {
        install(class, &method);
    }
}

/// Set the field up on its model (`Field._setup_attrs__`), like the registry
/// composition does (the cache keys are keyed with the model name).
fn defined(model: &str, field: FieldDef) -> FieldDef {
    let name = field.name.clone();
    let mut field = field;
    field.setup_attrs(model, &name);
    field
}

/// A helper model of the ORM machinery (`ir.default`, `ir.attachment`,
/// `res.partner`, …) with the base chains and an `id` field.
fn helper_model(registry: &mut odoo_orm::registry::Registry, name: &str) {
    let mut class = ModelClass::new(name, ModelMeta::new(name));
    class.meta.log_access = false;
    class.fields.insert("id".to_string(), defined(name, FieldDef::id()));
    class.fields.insert("email".to_string(), defined(name, FieldDef::char("email")));
    install_base(&mut class);
    registry.set_model(name, Arc::new(class));
}

/// Build the fixture registry: the wizard class with this unit's methods and
/// the fixture fields they read, plus the models the tests name through
/// `setup`.
fn fixture_registry(db: &str, extra: &[Method], setup: impl FnOnce(&mut odoo_orm::registry::Registry)) -> Arc<Registry> {
    let mut registry = Registry::init(db, Vec::new());
    let mut class = ModelClass::new("mail.compose.message", ModelMeta::new("mail.compose.message"));
    // the fixture declares no log-access columns (the registry composition
    // adds them to a `_log_access` model; the write paths then need them)
    class.meta.log_access = false;
    class.fields.insert("id".to_string(), defined("mail.compose.message", FieldDef::id()));
    for name in [
        "res_ids",
        "res_domain",
        "model",
        "composition_mode",
        "composition_batch",
        "use_exclusion_list",
        "message_type",
        "subtype_is_log",
    ] {
        class.fields.insert(name.to_string(), defined("mail.compose.message", FieldDef::char(name)));
    }
    class.fields.insert(
        "template_id".to_string(),
        defined("mail.compose.message", FieldDef::many2one("template_id", "mail.template")),
    );
    class.fields.insert(
        "attachment_ids".to_string(),
        defined(
            "mail.compose.message",
            FieldDef::many2many("attachment_ids", "ir.attachment", "rel", "wizard_id", "attachment_id"),
        ),
    );
    install_base(&mut class);
    for method in MailComposeMessageMethods.methods() {
        install(&mut class, &method);
    }
    for method in extra {
        install(&mut class, method);
    }
    registry.set_model("mail.compose.message", Arc::new(class));

    let mut template_class = ModelClass::new("mail.template", ModelMeta::new("mail.template"));
    install_base(&mut template_class);
    install(&mut template_class, &Method::new("_generate_template", stub_generate_template));
    registry.set_model("mail.template", Arc::new(template_class));

    // the models the field machinery and the methods touch
    for name in ["ir.default", "ir.attachment", "res.partner", "res.users", "res.company", "mail.blacklist"] {
        helper_model(&mut registry, name);
    }

    setup(&mut registry);
    Arc::new(registry)
}

/// A `mail.compose.message` singleton over a null cursor.
fn composer_fixture(registry: Arc<Registry>) -> Records {
    let env = Environment::null_cursor(registry);
    let class = env.registry().get_model("mail.compose.message").unwrap();
    Records::new(env, class, vec![Id::Db(1)])
}

#[tokio::test]
async fn test_evaluate_res_ids_reads_field_then_context() {
    let recs = composer_fixture(fixture_registry("test_db_composer2_res_ids", &[], |_| {}));
    recs.set("res_ids", "[7, 8]").await.unwrap();
    let value =
        shared::ret_value(recs.call("_evaluate_res_ids", &[], &Object::new()).await.unwrap(), "_evaluate_res_ids").unwrap();
    assert_eq!(value, v!([7, 8]));

    // the context key wins
    let forced = recs.with_context(vals! {"composer_force_res_ids": v!("[42]")});
    let value =
        shared::ret_value(forced.call("_evaluate_res_ids", &[], &Object::new()).await.unwrap(), "_evaluate_res_ids").unwrap();
    assert_eq!(value, v!([42]));

    // a falsy res_ids falls back on active_ids
    recs.set("res_ids", Value::Bool(false)).await.unwrap();
    let with_active = recs.with_context(vals! {"active_ids": v!([5, 6])});
    let value = shared::ret_value(
        with_active.call("_evaluate_res_ids", &[], &Object::new()).await.unwrap(),
        "_evaluate_res_ids",
    )
    .unwrap();
    assert_eq!(value, v!([5, 6]));

    // all falsy: an empty list
    let value =
        shared::ret_value(recs.call("_evaluate_res_ids", &[], &Object::new()).await.unwrap(), "_evaluate_res_ids").unwrap();
    assert_eq!(value, v!([]));
}

#[tokio::test]
async fn test_evaluate_res_domain_parses_and_validates() {
    // the target model of the validation (`res.partner` comes with an `email`
    // field from the fixture helpers)
    let recs = composer_fixture(fixture_registry("test_db_composer2_res_domain", &[], |_| {}));

    // a void string is the falsy domain
    recs.set("res_domain", "").await.unwrap();
    let value =
        shared::ret_value(recs.call("_evaluate_res_domain", &[], &Object::new()).await.unwrap(), "_evaluate_res_domain").unwrap();
    assert!(odoo_orm::domains::Domain::new_internal(&value).unwrap().is_false());

    // a string domain is literal-evaled and validated against the model
    recs.set("res_domain", "[['email', '=', 'x@y.z']]").await.unwrap();
    recs.set("model", "res.partner").await.unwrap();
    let value =
        shared::ret_value(recs.call("_evaluate_res_domain", &[], &Object::new()).await.unwrap(), "_evaluate_res_domain").unwrap();
    let domain = odoo_orm::domains::Domain::new_internal(&value).unwrap();
    assert!(!domain.is_false());
    assert_eq!(domain.iter_conditions().len(), 1);

    // garbage raises the ValidationError with the Python message shape
    recs.set("res_domain", "not a domain").await.unwrap();
    let error = recs.call("_evaluate_res_domain", &[], &Object::new()).await.unwrap_err();
    assert!(format!("{error}").contains("Invalid domain"), "unexpected error: {error}");
}

#[tokio::test]
async fn test_generate_template_for_composer_maps_and_filters() {
    let recs = composer_fixture(fixture_registry("test_db_composer2_generate", &[], |_| {}));
    recs.set("template_id", v!(5)).await.unwrap();
    let render_results = shared::ret_object(
        recs.call(
            "_generate_template_for_composer",
            &[v!([5])],
            &vals! {
                "render_fields": Value::from_vec(vec![v!("body"), v!("attachments"), v!("email_cc")]),
                "find_or_create_partners": true,
            },
        )
        .await
        .unwrap(),
        "_generate_template_for_composer",
    )
    .unwrap();
    // the recorded call: the composer field names are mapped to the template ones
    let call = &generate_calls()[0];
    assert_eq!(call.get("res_ids"), Some(&v!([5])));
    let render_fields = call.get("render_fields").and_then(Value::as_slice).unwrap();
    assert_eq!(render_fields, &[v!("body_html"), v!("report_template_ids"), v!("email_cc")]);
    assert_eq!(call.get("recipients_allow_suggested"), Some(&Value::Bool(false)));
    assert_eq!(call.get("find_or_create_partners"), Some(&Value::Bool(true)));
    // the result: mapping back (body_html -> body), falsy values dropped, and
    // email_to excluded (find_or_create_partners=True turns it into partners)
    let entry = render_results.get("5").and_then(Value::as_object).unwrap();
    assert_eq!(entry.get("body"), Some(&v!("<p>Hello</p>")));
    assert_eq!(entry.get("email_to"), None);
    assert_eq!(entry.get("email_cc"), None);
    assert_eq!(entry.get("partner_to"), Some(&v!("4")));
}

#[tokio::test]
async fn test_process_mail_values_state_cancels_blacklisted_and_void() {
    let extra = [Method::new("_invalid_email_state", stub_invalid_email_state), Method::new("_get_blacklist_record_ids", stub_blacklist_ids)];
    let recs = composer_fixture(fixture_registry("test_db_composer2_state", &extra, |_| {}));
    // two records: the first blacklisted (through the stub), the second with a
    // void recipient set
    let mail_values_dict = vals!({
        "1": v!({"email_to": "a@x.y", "attachment_ids": v!([]), "subject": "S1", "body": "B1"}),
        "2": v!({"email_to": false, "attachment_ids": v!([]), "subject": "S2", "body": "B2"}),
    });
    let result = shared::ret_object(
        recs.call("_process_mail_values_state", &[Value::Object(mail_values_dict)], &Object::new())
            .await
            .unwrap(),
        "_process_mail_values_state",
    )
    .unwrap();
    let first = result.get("1").and_then(Value::as_object).unwrap();
    assert_eq!(first.get("state"), Some(&v!("cancel")));
    assert_eq!(first.get("failure_type"), Some(&v!("mail_bl")));
    assert_eq!(first.get("is_notification"), Some(&Value::Bool(false)));
    let second = result.get("2").and_then(Value::as_object).unwrap();
    // void email_to: the state of `_invalid_email_state` (the stub: exception)
    assert_eq!(second.get("state"), Some(&v!("exception")));
    assert_eq!(second.get("failure_type"), Some(&v!("mail_email_missing")));
}

#[tokio::test]
async fn test_get_recipients_data_collects_and_dedups() {
    // The partner-email branch of the Python source browses the recipients by
    // id; over a null cursor the read of a missing partner raises MissingError,
    // so the test pins the email_to split / raw-append / dedup / normalize
    // logic (the recipient commands part needs a database).
    let recs = composer_fixture(fixture_registry("test_db_composer2_recipients", &[], |_| {}));
    let mail_values_dict = vals!({
        // a non-empty formatted split: the raw value is not appended
        "9": v!({"email_to": "raw@x.y"}),
        // a falsy email_to: empty lists
        "8": v!({"email_to": false}),
        // an unparseable email_to: the raw value is kept for further processing
        "7": v!({"email_to": "not-an-email"}),
        // duplicates: deduplicated keeping the first occurrence
        "6": v!({"email_to": "b@x.y, b@x.y"}),
    });
    let recipients_info = shared::ret_object(
        recs.call("_get_recipients_data", &[Value::Object(mail_values_dict)], &Object::new())
            .await
            .unwrap(),
        "_get_recipients_data",
    )
    .unwrap();
    let mail_to_of = |key: &str| -> Vec<String> {
        recipients_info
            .get(key)
            .and_then(Value::as_object)
            .unwrap()
            .get("mail_to")
            .and_then(Value::as_slice)
            .unwrap()
            .iter()
            .map(Value::to_string)
            .collect()
    };
    let normalized_of = |key: &str| -> Vec<String> {
        recipients_info
            .get(key)
            .and_then(Value::as_object)
            .unwrap()
            .get("mail_to_normalized")
            .and_then(Value::as_slice)
            .unwrap()
            .iter()
            .map(Value::to_string)
            .collect()
    };
    assert_eq!(mail_to_of("9"), vec!["raw@x.y".to_string()]);
    assert_eq!(normalized_of("9"), vec!["raw@x.y".to_string()]);
    assert!(mail_to_of("8").is_empty());
    assert!(normalized_of("8").is_empty());
    assert_eq!(mail_to_of("7"), vec!["not-an-email".to_string()]);
    // not a valid address: dropped from the normalized list
    assert!(normalized_of("7").is_empty());
    assert_eq!(mail_to_of("6"), vec!["b@x.y".to_string()]);
    assert_eq!(normalized_of("6"), vec!["b@x.y".to_string()]);
}
