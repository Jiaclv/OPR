//! Tests of unit base-res-company: the pure logic of `res_company.py` /
//! `res_country.py`, with no database involved. The expected values come from
//! the Python sources and from the database-free parts of
//! `odoo/addons/base/tests/test_res_company.py` and `test_res_country.py`
//! (every case of those files uses `TransactionCase`; only the pieces that do
//! not hit PostgreSQL are asserted here).

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::environments::Environment;
use odoo_orm::method;
use odoo_orm::method::MethodFn;
use odoo_orm::prelude::*;
use odoo_orm::registry::Registry;

use super::res_company::{
    company_compute_parent_ids, company_copy, company_get_company_address_field_names,
    company_get_company_address_update, company_get_root_delegated_field_names, company_search_display_name, ZeepOrmCache,
    CLEAR_ASSET_CACHE_ON_FIELDS, CACHED_DATA_FIELDS,
};
use super::res_country::{
    address_format_keys, address_format_keys_are_valid, country_check_address_format, country_get_address_fields,
    flag_image_url, group_sanitize_vals, name_search_domain, state_compute_display_name,
};
use super::res_country::{
    EUROPEAN_ECONOMIC_AREA_COUNTRY_CODES, FLAG_MAPPING, FR_AND_OVERSEAS_TERRITORIES, NO_FLAG_COUNTRIES, SEPA_COUNTRIES,
};
use super::{ResCompany, ResCountry, ResCountryGroup, ResCountryState};

// ---------------------------------------------------------------------------
// Fixtures: model classes composed from the `ModelDef`s, like the registry
// would build them, over a detached (database-free) environment.
// ---------------------------------------------------------------------------

/// A model class from a `ModelDef`: the fields with `setup_attrs` applied and
/// the methods grouped per name into chains.
fn composed_class<M: ModelDef>(def: &M) -> ModelClass {
    let model_name = def.meta().name.clone().expect("the fixture classes define their name");
    let mut class = ModelClass::new(model_name.clone(), def.meta());
    for field in def.fields() {
        let name = field.name.clone();
        let mut field = field;
        field.setup_attrs(&model_name, &name);
        class.fields.insert(name, field);
    }
    let mut by_name: std::collections::BTreeMap<&'static str, Vec<Method>> = Default::default();
    for method in def.methods() {
        by_name.entry(method.name).or_default().push(method);
    }
    for (name, methods) in by_name {
        class.methods.insert(name.to_string(), Arc::new(MethodChain::from_methods(methods)));
    }
    class
}

/// Add one field to a hand-built fixture class.
fn add_field(class: &mut ModelClass, model_name: &str, field: FieldDef) {
    let name = field.name.clone();
    let mut field = field;
    field.setup_attrs(model_name, &name);
    class.fields.insert(name, field);
}

method! {
    /// The base `check_access` of the fixture: everything is allowed (the real
    /// one is the BaseModel method of the ORM).
    pub async fn check_access_stub(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::None)
    }
}

method! {
    /// The base `check_field_access` of the fixture: every field is readable
    /// and writable.
    pub async fn check_field_access_stub(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::None)
    }
}

/// Give a fixture class the BaseModel `check_access` / `check_field_access`
/// chains the field machinery dispatches to (the real ones live in the ORM).
fn with_base_access_chain(mut class: ModelClass) -> ModelClass {
    for name in ["check_access", "check_field_access"] {
        let func: MethodFn = if name == "check_access" { check_access_stub } else { check_field_access_stub };
        class.methods.insert(name.to_string(), Arc::new(MethodChain::from_methods(vec![Method::new(name, func)])));
    }
    class
}

/// The registry of the tests: `res.company` and `res.country` composed from
/// their `ModelDef`s, plus the minimal `res.users` / `res.partner` /
/// `res.country.state` / `res.country.group` classes the tested methods
/// navigate to.
fn registry() -> Registry {
    let mut registry = Registry::init("test_res_company_unit", Vec::new());
    registry.set_model("res.company", Arc::new(with_base_access_chain(composed_class(&ResCompany))));
    registry.set_model("res.country", Arc::new(composed_class(&ResCountry)));
    registry.set_model("res.country.group", Arc::new(composed_class(&ResCountryGroup)));
    // the registry also carries the BaseModel `display_name`
    let mut state = composed_class(&ResCountryState);
    add_field(&mut state, "res.country.state", FieldDef::char("display_name"));
    registry.set_model("res.country.state", Arc::new(with_base_access_chain(state)));

    // res.users: the company fields `env.user()` reads
    let mut users = ModelClass::new("res.users", ModelMeta::new("res.users"));
    add_field(&mut users, "res.users", FieldDef::many2one("company_id", "res.company"));
    add_field(&mut users, "res.users", FieldDef::many2many("company_ids", "res.company", "res_company_users_rel", "uid", "cid"));
    registry.set_model("res.users", Arc::new(users));

    // res.partner: the address fields `_get_company_address_update` reads
    let mut partner = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
    for fname in ["street", "street2", "city", "zip"] {
        add_field(&mut partner, "res.partner", FieldDef::char(fname));
    }
    add_field(&mut partner, "res.partner", FieldDef::many2one("state_id", "res.country.state"));
    add_field(&mut partner, "res.partner", FieldDef::many2one("country_id", "res.country"));
    registry.set_model("res.partner", Arc::new(partner));

    // the comodels of the relational fields the fixture classes declare: the
    // inverse-field map of the registry resolves every one of them
    for name in ["res.currency", "report.paperformat", "ir.ui.view", "ir.module.module", "res.partner.bank"] {
        let mut stub = ModelClass::new(name, ModelMeta::new(name));
        stub.fields.insert("id".to_string(), FieldDef::id());
        registry.set_model(name, Arc::new(stub));
    }
    registry
}

/// The registry, plus a `res.partner._formatting_address_fields` stub -- the
/// method `_check_address_format` calls (the real one lives in unit
/// base-res-partner).
fn registry_with_partner_stub() -> Arc<Registry> {
    let mut registry = registry();
    let mut partner = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
    partner.methods.insert(
        "_formatting_address_fields".to_string(),
        Arc::new(MethodChain::from_methods(vec![Method::new("_formatting_address_fields", formatting_address_fields_stub)])),
    );
    registry.set_model("res.partner", Arc::new(partner));
    Arc::new(registry)
}

method! {
    /// The stub of `res.partner._formatting_address_fields` (res_partner.py):
    /// the address fields, without the two relational ones.
    pub async fn formatting_address_fields_stub(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(v!(["street", "street2", "city", "zip"])))
    }
}

method! {
    /// The base `_search_display_name` of the two-chain fixture: an empty
    /// (TRUE) domain, like Python's `[]`.
    pub async fn base_search_display_name_stub(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(v!([])))
    }
}

/// A single-method chain around ``method``.
fn chain(name: &'static str, method: MethodFn) -> Arc<MethodChain> {
    Arc::new(MethodChain::from_methods(vec![Method::new(name, method)]))
}

/// Call the first implementation of ``chain`` (no dispatch, no ormcache
/// wrapping -- like the ORM's own method tests).
async fn call(chain: &Arc<MethodChain>, recs: &Records, args: &[Value], kwargs: &Object) -> OdooResult<Ret> {
    let func = chain.get(0).expect("non-empty chain").func;
    let mut cx = MethodCtx::new(Arc::clone(chain), 0);
    func(recs, args, kwargs, &mut cx).await
}

/// The value of a call result (the tests only expect values).
fn ret_value(ret: Ret) -> Value {
    match ret {
        Ret::Value(value) => value,
        _ => panic!("expected a value"),
    }
}

/// A record with values in the cache of the detached environment (no
/// database: the values are written to the cache directly).
async fn record_with(env: &Environment, model: &str, id: i64, values: Object) -> Records {
    let class = env.registry().get_model(model).expect("fixture model").clone();
    let recs = Records::new(env.clone(), class.clone(), vec![Id::Db(id)]);
    for (name, value) in &values {
        let field = class.get_field(name).expect("fixture field").clone();
        env.cache().set(&recs, &field, value.clone(), false).await.expect("cache set");
    }
    recs
}

/// Whether the legacy domain value carries a `(field, operator, ...)` leaf
/// (at any depth of the `|` / `&` nesting).
fn has_leaf(value: &Value, field: &str, operator: &str) -> bool {
    match value {
        Value::Array(items) if items.len() == 3 && items.first().and_then(Value::as_str) == Some(field) => {
            items.get(1).and_then(Value::as_str) == Some(operator)
        }
        Value::Array(items) => items.iter().any(|item| has_leaf(item, field, operator)),
        _ => false,
    }
}

// ---------------------------------------------------------------------------
// The constant tables (res_country.py:12-49, res_company.py:67-70).
// ---------------------------------------------------------------------------

#[test]
fn test_country_constant_tables() {
    // FLAG_MAPPING: nine codes mapped to the flag of another country
    assert_eq!(FLAG_MAPPING.len(), 9);
    assert_eq!(FLAG_MAPPING.iter().find(|(code, _)| *code == "GF").map(|(_, flag)| *flag), Some("fr"));
    assert_eq!(FLAG_MAPPING.iter().find(|(code, _)| *code == "BV").map(|(_, flag)| *flag), Some("no"));
    assert_eq!(FLAG_MAPPING.iter().find(|(code, _)| *code == "UM").map(|(_, flag)| *flag), Some("us"));
    // NO_FLAG_COUNTRIES: AQ (Antarctica), SJ, XI
    assert_eq!(NO_FLAG_COUNTRIES, &["AQ", "SJ", "XI"]);
    // EUROPEAN_ECONOMIC_AREA_COUNTRY_CODES: 27 EU members + IS, LI, NO
    assert_eq!(EUROPEAN_ECONOMIC_AREA_COUNTRY_CODES.len(), 30);
    for code in ["AT", "BE", "HR", "DE", "GR", "SE", "IS", "LI", "NO"] {
        assert!(EUROPEAN_ECONOMIC_AREA_COUNTRY_CODES.contains(&code), "{code}");
    }
    assert!(!EUROPEAN_ECONOMIC_AREA_COUNTRY_CODES.contains(&"CH"), "Switzerland is EFTA, not EEA");
    // FR_AND_OVERSEAS_TERRITORIES: 13 codes
    assert_eq!(FR_AND_OVERSEAS_TERRITORIES.len(), 13);
    assert_eq!(FR_AND_OVERSEAS_TERRITORIES.first(), Some(&"FR"));
    assert_eq!(FR_AND_OVERSEAS_TERRITORIES.last(), Some(&"YT"));
    // SEPA_COUNTRIES: 49 codes, including the UK code 'UK'
    assert_eq!(SEPA_COUNTRIES.len(), 49);
    assert!(SEPA_COUNTRIES.contains(&"UK"));
    assert!(SEPA_COUNTRIES.contains(&"VA"));
    assert!(!SEPA_COUNTRIES.contains(&"US"));
}

#[test]
fn test_company_constants() {
    // `_clear_asset_cache_on_fields` (res_company.py:67)
    assert_eq!(
        CLEAR_ASSET_CACHE_ON_FIELDS,
        &["font", "primary_color", "secondary_color", "external_report_layout_id"]
    );
    // `_cached_data_fields` (res_company.py:68-70, res_country.py:58)
    assert_eq!(
        CACHED_DATA_FIELDS,
        &["name", "active", "sequence", "currency_id", "parent_id", "parent_path", "partner_id"]
    );
    assert_eq!(super::res_country::CACHED_DATA_FIELDS, &["code", "currency_id", "phone_code"]);
}

/// The `CachedSpec`s and the classes that `defs()` registers.
#[test]
fn test_defs_registers_cached_specs_and_classes() {
    let defs = super::defs();
    let names: Vec<Option<String>> = defs.iter().map(|def| def.meta().name.clone()).collect();
    assert_eq!(
        names,
        vec![
            Some("res.company".to_string()),
            Some("res.country".to_string()),
            Some("res.country.group".to_string()),
            Some("res.country.state".to_string()),
        ]
    );
    // Python: `_cached_data_domain = []` for both CachedModels
    let spec = odoo_orm::models_cached::cached_spec("res.company").expect("res.company CachedSpec");
    assert!(spec.cached_data_domain.is_empty());
    let spec = odoo_orm::models_cached::cached_spec("res.country").expect("res.country CachedSpec");
    assert!(spec.cached_data_domain.is_empty());
    assert!(spec.clear_cache_on_fields().iter().all(|name| super::res_country::CACHED_DATA_FIELDS.contains(&name.as_str())));
}

// ---------------------------------------------------------------------------
// The flag URL helper of `_compute_image_url` (res_country.py:169).
// ---------------------------------------------------------------------------

#[test]
fn test_flag_image_url() {
    // a regular code: lowercased (`country.code.lower()`)
    assert_eq!(flag_image_url(Some("US")), Some("/base/static/img/country_flags/us.png".to_string()));
    // a code remapped by FLAG_MAPPING
    assert_eq!(flag_image_url(Some("GF")), Some("/base/static/img/country_flags/fr.png".to_string()));
    assert_eq!(flag_image_url(Some("BV")), Some("/base/static/img/country_flags/no.png".to_string()));
    // no flag, or no code
    assert_eq!(flag_image_url(Some("AQ")), None);
    assert_eq!(flag_image_url(Some("SJ")), None);
    assert_eq!(flag_image_url(Some("XI")), None);
    assert_eq!(flag_image_url(None), None);
}

// ---------------------------------------------------------------------------
// `get_address_fields` / `_check_address_format` (res_country.py:164-185).
// ---------------------------------------------------------------------------

#[test]
fn test_address_format_keys() {
    // the default format of the field (res_country.py:75)
    let default_format = "%(street)s\n%(street2)s\n%(city)s %(state_code)s %(zip)s\n%(country_name)s";
    assert_eq!(
        address_format_keys(default_format),
        v!(["street", "street2", "city", "state_code", "zip", "country_name"])
    );
    // a repeated key is reported twice (`re.findall` semantics)
    assert_eq!(address_format_keys("%(zip)s %(zip)s"), v!(["zip", "zip"]));
    // no placeholder at all
    assert_eq!(address_format_keys("street and city"), v!([]));
}

#[test]
fn test_address_format_keys_are_valid() {
    let fields: Vec<String> = ["street", "street2", "city", "zip", "state_code", "state_name", "country_code", "country_name", "parent_name"]
        .iter()
        .map(|name| name.to_string())
        .collect();
    // the default format validates against the formatting fields
    let default_format = "%(street)s\n%(street2)s\n%(city)s %(state_code)s %(zip)s\n%(country_name)s";
    assert!(address_format_keys_are_valid(default_format, &fields));
    // an unknown key: Python `KeyError` -> UserError
    assert!(!address_format_keys_are_valid("%(nothing)s", &fields));
    // an incomplete format: Python `ValueError`
    assert!(!address_format_keys_are_valid("%(street", &fields));
    assert!(!address_format_keys_are_valid("a trailing %", &fields));
    // an unsupported conversion character: Python `ValueError`
    assert!(!address_format_keys_are_valid("%(zip)z", &fields));
    // valid forms: any conversion character, `%%`, a bare `%s` and a mix
    assert!(address_format_keys_are_valid("%(zip)d %(city)s", &fields));
    assert!(address_format_keys_are_valid("100%% %(zip)s", &fields));
    assert!(address_format_keys_are_valid("%s", &fields));
    assert!(address_format_keys_are_valid("%(parent_name)s", &fields));
    assert!(address_format_keys_are_valid("", &fields));
}

/// `get_address_fields` of a country holding the default format in its cache.
#[tokio::test]
async fn test_get_address_fields() {
    let env = Environment::detached(registry_with_partner_stub());
    let country = record_with(
        &env,
        "res.country",
        1,
        vals! {"address_format": "%(street)s\n%(street2)s\n%(city)s %(state_code)s %(zip)s\n%(country_name)s"},
    )
    .await;
    let ret = call(&chain("get_address_fields", country_get_address_fields), &country, &[], &Object::new())
        .await
        .expect("get_address_fields");
    assert_eq!(ret_value(ret), v!(["street", "street2", "city", "state_code", "zip", "country_name"]));
}

/// `_check_address_format` accepts the default format and rejects an unknown
/// key (Python raises `UserError` on the `KeyError` of
/// `record.address_format % {...}`).
#[tokio::test]
async fn test_check_address_format() {
    let env = Environment::detached(registry_with_partner_stub());
    let chain = chain("_check_address_format", country_check_address_format);

    // the default format passes
    let country = record_with(
        &env,
        "res.country",
        1,
        vals! {"address_format": "%(street)s\n%(city)s %(state_code)s %(zip)s\n%(country_name)s"},
    )
    .await;
    call(&chain, &country, &[], &Object::new()).await.expect("the default format is valid");

    // an unknown key fails with the user error of the Python constraint
    let country = record_with(&env, "res.country", 2, vals! {"address_format": "%(city)s %(nothing)s"}).await;
    let err = call(&chain, &country, &[], &Object::new()).await.expect_err("unknown key");
    assert!(err.is_user_error(), "{err}");
    assert!(err.to_string().contains("invalid format key"), "{err}");

    // an incomplete format fails the same way (Python `ValueError`)
    let country = record_with(&env, "res.country", 3, vals! {"address_format": "%(city"}).await;
    let err = call(&chain, &country, &[], &Object::new()).await.expect_err("incomplete format");
    assert!(err.is_user_error(), "{err}");

    // a falsy address format is skipped
    let country = record_with(&env, "res.country", 4, vals! {"address_format": ""}).await;
    call(&chain, &country, &[], &Object::new()).await.expect("falsy format skipped");
}

// ---------------------------------------------------------------------------
// `_get_name_search_domain` of res.country.state (res_country_state.py:281).
// ---------------------------------------------------------------------------

/// The `Name (Code)` pattern, with the expectations of
/// `test_res_country.py::test_find_by_name` ('Altan(AA)', 'Altan ( AA )') and
/// the basque case 'Vescillo (Vesilo)'. The legacy form of the port spells the
/// top-level `&` out (`['&', a, '|', b, c]`).
#[test]
fn test_state_name_search_domain() {
    // `Altan(AA)`, operator `=`: the name and the country code
    let legacy = Value::from_vec(name_search_domain("Altan(AA)", "=").unwrap().iter_legacy());
    assert_eq!(
        legacy,
        v!([
            "&",
            v!(["name", "=", "Altan"]),
            "|",
            v!(["country_id.name", "ilike", "AA"]),
            v!(["country_id.code", "=", "AA"]),
        ])
    );
    // spaces around are stripped ('Altan ( AA )')
    let legacy = Value::from_vec(name_search_domain("Altan ( AA )", "=").unwrap().iter_legacy());
    assert_eq!(legacy.idx(1).and_then(|leaf| leaf.idx(2)).and_then(Value::as_str), Some("Altan"));
    assert_eq!(legacy.idx(3).and_then(|leaf| leaf.idx(2)).and_then(Value::as_str), Some("AA"));
    // the pattern needs the parentheses: a bare name gives Domain.FALSE
    assert!(name_search_domain("Altan", "=").unwrap().is_false());
    // greedy `.+` backtracking: the last parenthesis pair wins
    let legacy = Value::from_vec(name_search_domain("Vescillo (Vesilo)", "ilike").unwrap().iter_legacy());
    assert_eq!(legacy.idx(1).and_then(|leaf| leaf.idx(2)).and_then(Value::as_str), Some("Vescillo"));
    assert_eq!(legacy.idx(4).and_then(|leaf| leaf.idx(2)).and_then(Value::as_str), Some("Vesilo"));
}

// ---------------------------------------------------------------------------
// `res.country.group._sanitize_vals` (res_country_group.py:211).
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_group_sanitize_vals() {
    let env = Environment::detached(Arc::new(registry()));
    let recs = env.model("res.country.group").browse(());
    let chain = chain("_sanitize_vals", group_sanitize_vals);

    // an existing truthy code is uppercased
    let ret = call(&chain, &recs, &[v!({"code": "aa"})], &Object::new()).await.unwrap();
    assert_eq!(ret_value(ret), v!({"code": "AA"}));
    // no code: the vals pass through
    let ret = call(&chain, &recs, &[v!({"name": "Benelux"})], &Object::new()).await.unwrap();
    assert_eq!(ret_value(ret), v!({"name": "Benelux"}));
    // a falsy code is left alone (Python: `if code := vals.get('code'):`)
    let ret = call(&chain, &recs, &[v!({"code": false})], &Object::new()).await.unwrap();
    assert_eq!(ret_value(ret), v!({"code": false}));
}

// ---------------------------------------------------------------------------
// `res.company`: copy, the delegated / address field names, and
// `_get_company_address_update` (res_company.py:72, 165-182).
// ---------------------------------------------------------------------------

/// `copy()` refuses to duplicate a company.
#[tokio::test]
async fn test_company_copy_rejected() {
    let env = Environment::detached(Arc::new(registry()));
    let recs = env.model("res.company").browse(1);
    let err = call(&chain("copy", company_copy), &recs, &[], &Object::new()).await.expect_err("copy is refused");
    assert!(err.is_user_error(), "{err}");
    assert!(err.to_string().contains("Duplicating a company is not allowed"), "{err}");
}

/// `_get_company_root_delegated_field_names` and
/// `_get_company_address_field_names` return the Python lists.
#[tokio::test]
async fn test_delegated_and_address_field_names() {
    let env = Environment::detached(Arc::new(registry()));
    let recs = env.model("res.company").browse(());
    let ret = call(
        &chain("_get_company_root_delegated_field_names", company_get_root_delegated_field_names),
        &recs,
        &[],
        &Object::new(),
    )
    .await
    .unwrap();
    assert_eq!(ret_value(ret), v!(["currency_id"]));
    let ret = call(
        &chain("_get_company_address_field_names", company_get_company_address_field_names),
        &recs,
        &[],
        &Object::new(),
    )
    .await
    .unwrap();
    assert_eq!(ret_value(ret), v!(["street", "street2", "city", "zip", "state_id", "country_id"]));
}

/// `_get_company_address_update(partner)` reads the address fields of the
/// partner (the partner travels as ids, the RPC convention).
#[tokio::test]
async fn test_get_company_address_update() {
    let env = Environment::detached(Arc::new(registry()));
    let partner = record_with(
        &env,
        "res.partner",
        7,
        vals! {
            "street": "A street",
            "street2": "B street",
            "city": "A city",
            "zip": "12345",
            "state_id": null,
            "country_id": null,
        },
    )
    .await;
    let company = env.model("res.company").browse(1);
    let ids = Value::from_vec(partner.ids().iter().map(Id::to_value).collect::<Vec<_>>());
    let ret = call(
        &chain("_get_company_address_update", company_get_company_address_update),
        &company,
        &[ids],
        &Object::new(),
    )
    .await
    .unwrap();
    let update = ret_value(ret);
    assert_eq!(update.get("street").and_then(Value::as_str), Some("A street"));
    assert_eq!(update.get("street2").and_then(Value::as_str), Some("B street"));
    assert_eq!(update.get("city").and_then(Value::as_str), Some("A city"));
    assert_eq!(update.get("zip").and_then(Value::as_str), Some("12345"));
    // the empty state / country come back falsy, like Python's `False`
    assert!(!update.get("state_id").map(Value::is_truthy).unwrap_or(true));
    assert!(!update.get("country_id").map(Value::is_truthy).unwrap_or(true));
}

// ---------------------------------------------------------------------------
// `_search_display_name` (res_company.py:326) on a two-implementation chain.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_search_display_name_user_preference() {
    let env = Environment::detached(Arc::new(registry()));
    // `env.user.company_ids = [1, 2]`, in the cache
    let user = env.user();
    let users_class = env.registry().get_model("res.users").expect("res.users fixture").clone();
    let field = users_class.get_field("company_ids").expect("company_ids field").clone();
    env.cache().set(&user, &field, Value::from_vec(vec![Value::Int(1), Value::Int(2)]), false).await.unwrap();

    let chain = Arc::new(MethodChain::from_methods(vec![
        Method::new("_search_display_name", company_search_display_name),
        Method::new("_search_display_name", base_search_display_name_stub),
    ]));
    let args = [v!("ilike"), v!("foo")];

    // without `user_preference`: the super domain passes unchanged
    // (Python `Domain.TRUE` is the leaf `(1, '=', 1)`)
    let recs = env.model("res.company").browse(1);
    let ret = call(&chain, &recs, &args, &Object::new()).await.unwrap();
    assert_eq!(ret_value(ret), v!([v!([1, "=", 1])]));

    // with `user_preference`: the domain is restricted to the companies of the
    // user (`('id', 'in', companies.ids)`) and self is browsed as superuser
    let recs = env.model("res.company").browse(1).with_context(vals! {"user_preference": true});
    let ret = call(&chain, &recs, &args, &Object::new()).await.unwrap();
    let legacy = ret_value(ret);
    assert!(has_leaf(&legacy, "id", "in"), "{legacy}");
    let leaf = legacy.as_slice().unwrap().iter().find(|item| has_leaf(item, "id", "in")).cloned().unwrap();
    let ids = leaf.idx(2).expect("leaf value").as_slice().expect("ids list").to_vec();
    assert_eq!(ids, vec![Value::Int(1), Value::Int(2)]);
    // Python pops the key from a *copy* of the context: the original keeps it
    assert!(recs.env().context().get("user_preference").is_some());
}

// ---------------------------------------------------------------------------
// `_compute_parent_ids` (res_company.py:191) on a cached parent path.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_compute_parent_ids_from_parent_path() {
    let env = Environment::detached(Arc::new(registry()));
    let class = env.registry().get_model("res.company").expect("res.company fixture").clone();
    let parent_ids_field = class.get_field("parent_ids").expect("field").clone();
    let root_id_field = class.get_field("root_id").expect("field").clone();

    // `parent_path = '1/5/'`: parent_ids are [1, 5] and root_id is 1
    let company = record_with(&env, "res.company", 3, vals! {"parent_path": "1/5/"}).await;
    // seed the relation caches: the m2m write reads the old value, and a cache
    // miss on a real record would go to the database
    env.cache().set(&company, &parent_ids_field, v!([]), false).await.unwrap();
    env.cache().set(&company, &root_id_field, null, false).await.unwrap();
    // the compute runs protected, like every compute of the ORM (the writes of
    // the method then only fill the cache)
    let fields = vec![(vec![parent_ids_field.clone(), root_id_field.clone()], company.clone())];
    env.protecting(fields, || {
        let company = company.clone();
        async move {
            call(&chain("_compute_parent_ids", company_compute_parent_ids), &company, &[], &Object::new()).await.map(|_| ())
        }
    })
    .await
    .expect("compute parent ids");
    assert_eq!(company.get("parent_ids").await.unwrap(), v!([1, 5]));
    assert_eq!(company.get("root_id").await.unwrap(), v!(1));

    // no parent path: parent_ids is the company itself, root_id its id
    let company = record_with(&env, "res.company", 4, vals! {"parent_path": false}).await;
    env.cache().set(&company, &parent_ids_field, v!([]), false).await.unwrap();
    env.cache().set(&company, &root_id_field, null, false).await.unwrap();
    let fields = vec![(vec![parent_ids_field.clone(), root_id_field.clone()], company.clone())];
    env.protecting(fields, || {
        let company = company.clone();
        async move {
            call(&chain("_compute_parent_ids", company_compute_parent_ids), &company, &[], &Object::new()).await.map(|_| ())
        }
    })
    .await
    .expect("compute parent ids");
    assert_eq!(company.get("parent_ids").await.unwrap(), v!([4]));
    assert_eq!(company.get("root_id").await.unwrap(), v!(4));
}

// ---------------------------------------------------------------------------
// `res.country.state._compute_display_name` (res_country_state.py:293) -- the
// expectation of `test_res_country.py::test_find_by_name`
// (`altan.display_name == 'Altan (AA)'`).
// ---------------------------------------------------------------------------

/// Run the `_compute_display_name` of ``state`` under `env.protecting`, like
/// every compute of the ORM (the writes of the method then only fill the
/// cache; ``formatted`` sets the context key).
async fn run_display_name(
    env: &Environment,
    state: &Records,
    display_name_field: &FieldDef,
    formatted: bool,
) -> OdooResult<()> {
    let fields = vec![(vec![display_name_field.clone()], state.clone())];
    let chain = chain("_compute_display_name", state_compute_display_name);
    let state = state.clone();
    env.protecting(fields, move || {
        let state = state.clone();
        async move {
            if formatted {
                let state = state.with_context(vals! {"formatted_display_name": true});
                call(&chain, &state, &[], &Object::new()).await.map(|_| ())
            } else {
                call(&chain, &state, &[], &Object::new()).await.map(|_| ())
            }
        }
    })
    .await
}

#[tokio::test]
async fn test_state_compute_display_name() {
    let env = Environment::detached(Arc::new(registry()));
    let state_class = env.registry().get_model("res.country.state").expect("state fixture").clone();
    let display_name_field = state_class.get_field("display_name").expect("field").clone();
    let _country = record_with(&env, "res.country", 11, vals! {"code": "AA", "name": "Arstotzka"}).await;
    let state = record_with(&env, "res.country.state", 1, vals! {"name": "Altan", "country_id": Value::Int(11)}).await;

    // the plain form: `f"{record.name} ({record.country_id.code})"`
    run_display_name(&env, &state, &display_name_field, false).await.expect("compute display name");
    assert_eq!(state.get("display_name").await.unwrap(), v!("Altan (AA)"));

    // the formatted form of the context:
    // `f"{record.name} \t --{record.country_id.code}--"`
    run_display_name(&env, &state, &display_name_field, true).await.expect("compute display name");
    assert_eq!(state.get("display_name").await.unwrap(), v!("Altan \t --AA--"));
}

// ---------------------------------------------------------------------------
// `ZeepOrmCache` (res_company.py:581): `add` stores through the ormcache
// write-back (`OrmCache::add_value`) and `get` reads through the dispatcher.
// Both need the transaction's ormcache layer (`stable`), which a real
// transaction carries; the detached fixture cannot prime one (the seeding API
// is `pub(crate)` in odoo-orm), so the fixture asserts the boundary and the
// write-back mechanics are covered by odoo-orm's own cache tests.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_zeep_cache_needs_the_transaction_layer() {
    let env = Environment::detached(Arc::new(registry()));
    let cache = ZeepOrmCache::new(env.model("res.company").browse(1));
    let err = cache
        .add("https://example.com/schema.xsd", v!("content"))
        .await
        .expect_err("the detached transaction carries no ormcache layer");
    assert!(err.to_string().contains("no ormcache layer named"), "{err}");
}
