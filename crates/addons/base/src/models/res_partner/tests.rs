//! Tests of the pure logic ported by unit base-res-partner. The expected
//! values come from the Python sources and from the database-free
//! expectations of `odoo/addons/base/tests/test_res_partner.py`
//! (`test_display_address_missing_key`, `test_display_name`,
//! `test_email_formatted`); the `_clean_website` cases follow the semantics of
//! `werkzeug.urls.url_parse` (no database test exists in the Python tree).

use std::future::Future;
use std::sync::{Arc, LazyLock};
use std::task::{Context, Poll, Wake, Waker};

use odoo::prelude::*;
use odoo_orm::environments::Environment;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_orm::registry::Registry;

use super::address::{format_display_address, join_address_lines};
use super::compute::compute_email_formatted_value;
use super::{_TZS, clean_website, extract_fields_from_address, interpolate_address_format};

/// A minimal `block_on` for the async tests: the unit crate has no `tokio`
/// dependency, and the futures of these tests never await real I/O (they run
/// against in-memory fixtures), so a poll loop with a no-op waker is enough.
fn block_on<F: Future>(fut: F) -> F::Output {
    struct NoopWake;
    impl Wake for NoopWake {
        fn wake(self: Arc<Self>) {}
    }
    let waker = Waker::from(Arc::new(NoopWake));
    let mut cx = Context::from_waker(&waker);
    let mut fut = Box::pin(fut);
    loop {
        match fut.as_mut().poll(&mut cx) {
            Poll::Ready(output) => return output,
            Poll::Pending => std::thread::yield_now(),
        }
    }
}

// ---------------------------------------------------------------------------
// `_tzs` (res_partner.py:137) and `_tz_get`.
// ---------------------------------------------------------------------------

#[test]
fn test_tzs_sorted_with_etc_last() {
    let tzs = &*_TZS;
    // every entry is a (tz, tz) pair
    assert!(tzs.iter().all(|(key, value)| key == value));
    // the list is sorted, except that the `Etc/*` entries are moved at the end
    let names: Vec<&str> = tzs.iter().map(|(name, _)| name.as_str()).collect();
    let mut etc_end = names.splitn(2, |name| name.starts_with("Etc/"));
    let main = etc_end.next().unwrap_or_default();
    let etc = etc_end.next().unwrap_or_default();
    let mut sorted_main = main.to_vec();
    sorted_main.sort();
    assert_eq!(main, sorted_main.as_slice(), "the non-Etc entries are sorted");
    assert!(etc.iter().all(|name| name.starts_with("Etc/")), "only Etc entries remain after the split");
    assert!(!main.is_empty() && !etc.is_empty(), "there are both regular and Etc entries");
    // a regular timezone comes before every Etc one
    let first_etc = names.iter().position(|name| name.starts_with("Etc/")).unwrap();
    assert!(first_etc < names.len() - 1);
    assert!(!names[first_etc..].iter().any(|name| !name.starts_with("Etc/")));
    // all_timezones is fully covered
    assert_eq!(tzs.len(), odoo_tools::date_utils::all_timezones().len());
}

// ---------------------------------------------------------------------------
// The `%(...)s` interpolation and `_display_address` (res_partner.py:1333-1365).
// ---------------------------------------------------------------------------

#[test]
fn test_interpolate_address_format_substitutes_keys() {
    let args = vals! {"street": "Powder gali", "zip": "12345"};
    assert_eq!(interpolate_address_format("%(street)s", &args), "Powder gali");
    // a missing key renders as the empty string (Python `defaultdict(str)`)
    assert_eq!(interpolate_address_format("%(city)s %(zip)s", &args), " 12345");
    // `%%` is a literal percent sign
    assert_eq!(interpolate_address_format("%(zip)s%%", &args), "12345%");
}

/// `test_display_address_missing_key` (test_res_partner.py:1175), without the
/// database: a country format using an unknown placeholder still renders the
/// known fields the same way.
#[test]
fn test_display_address_missing_key() {
    // `res.country` with address_format "%(city)s %(zip)s" and the partner
    // city/zip as created by the Python test
    let mut args = Object::new();
    for (key, value) in
        [("city", "TestCity"), ("zip", "12345"), ("state_code", ""), ("country_name", ""), ("parent_name", "")]
    {
        args.insert(key.to_string(), Value::from(value));
    }
    let before = join_address_lines(&format_display_address("%(city)s %(zip)s", &args), "\n");
    // the country format is changed to `'%(city)s %(zip)s %(nothing)s'`
    let after = join_address_lines(&format_display_address("%(city)s %(zip)s %(nothing)s", &args), "\n");
    assert_eq!(before, "TestCity 12345");
    assert_eq!(before, after, "missing keys should be filled with empty strings");
}

/// `test_display_name` (test_res_partner.py:1194) with `show_address=1`, on
/// the default address format: empty line pieces collapse away.
#[test]
fn test_display_address_default_format_collapses_empty_lines() {
    let address_format = "%(street)s\n%(street2)s\n%(city)s %(state_code)s %(zip)s\n%(country_name)s";
    // `_prepare_display_address` fills every formatting field with
    // `self[field] or ''` -- the args never hold a falsy-but-nonempty value
    let args = vals! {
        "street": "Powder gali",
        "street2": "Gokuldham Society",
        "city": "",
        "state_code": "",
        "zip": "",
        "country_name": "",
        "parent_name": "",
    };
    let address = join_address_lines(&format_display_address(address_format, &args), "\n");
    // Python (test_display_name): `"Jethala\n" + partner.address` equals
    // "Jethala\nPowder gali\nGokuldham Society"
    assert_eq!("Jethala\n".to_string() + &address, "Jethala\nPowder gali\nGokuldham Society");
}

/// `_display_address` of a partner of a country with a format: the pieces are
/// joined as the country asks, extra spaces are collapsed.
#[test]
fn test_display_address_country_format() {
    let address_format = "%(street)s\n%(city)s %(state_code)s %(zip)s\n%(country_name)s";
    let args = vals! {
        "street": "  A  street  ",
        "city": "TestCity",
        "state_code": "",
        "zip": "12345",
        "country_name": "TestCountry",
        "parent_name": "",
    };
    let address = join_address_lines(&format_display_address(address_format, &args), "\n");
    assert_eq!(address, "A street\nTestCity 12345\nTestCountry");
    // `separator=', '`: the inline form
    let inline = join_address_lines(&format_display_address(address_format, &args), ", ");
    assert_eq!(inline, "A street, TestCity 12345, TestCountry");
}

// ---------------------------------------------------------------------------
// `_extract_fields_from_address` (res_partner.py:158).
// ---------------------------------------------------------------------------

#[test]
fn test_extract_fields_from_address() {
    // the default address format, line by line
    let cases = [
        ("%street%", v!([])),
        ("%s", v!([])),
        ("%(street)s", v!(["street"])),
        ("%(city)s %(state_code)s %(zip)s", v!(["city", "state_code", "zip"])),
        ("%(state_name)s", v!(["state_name"])),
        ("%(country_id)s", v!(["country_id"])),
        // the docstring example, in the order of the line
        ("zip: %(zip)s, city: %(city)s.", v!(["zip", "city"])),
        // a repeated field is reported once, at its first occurrence
        ("%(city)s %(zip)s %(city)s", v!(["city", "zip"])),
        // fields outside ADDRESS_FIELDS + (state_code, state_name) are ignored
        ("%(country_name)s %(phone)s", v!([])),
    ];
    for (line, expected) in cases {
        assert_eq!(extract_fields_from_address(line), expected, "line: {line:?}");
    }
}

// ---------------------------------------------------------------------------
// `_clean_website` (res_partner.py:951) -- werkzeug `url_parse` semantics.
// ---------------------------------------------------------------------------

#[test]
fn test_clean_website() {
    let cases = [
        ("http://test.example.com", "http://test.example.com"),
        ("https://test.example.com", "https://test.example.com"),
        ("www.test.example.com", "http://www.test.example.com"),
        ("test.example.com", "http://test.example.com"),
        ("test.example.com/path", "http://test.example.com/path"),
        ("http://test.example.com/a/path", "http://test.example.com/a/path"),
    ];
    for (website, expected) in cases {
        assert_eq!(clean_website(website), expected, "website: {website:?}");
    }
}

// ---------------------------------------------------------------------------
// `_compute_email_formatted` (res_partner.py:660) -- the expectations of
// `test_email_formatted` (test_res_partner.py:84).
// ---------------------------------------------------------------------------

#[test]
fn test_email_formatted() {
    // '"Vlad the Impaler" <vlad.the.impaler.00@example.com>'
    assert_eq!(
        compute_email_formatted_value("Vlad the Impaler", "vlad.the.impaler.00@example.com").unwrap(),
        v!("\"Vlad the Impaler\" <vlad.the.impaler.00@example.com>"),
    );
    // multi email: the addresses are joined inside the brackets
    assert_eq!(
        compute_email_formatted_value("Balázs", "vlad.the.impaler@example.com, vlad.the.dragon@example.com").unwrap(),
        v!("\"Balázs\" <vlad.the.impaler@example.com,vlad.the.dragon@example.com>"),
    );
    // encapsulated email: the formatted value is used as is
    assert_eq!(
        compute_email_formatted_value("Balázs", "Vlad the Impaler <vlad.the.impaler@example.com>").unwrap(),
        v!("\"Balázs\" <vlad.the.impaler@example.com>"),
    );
    // falsy emails: Python `False`
    assert_eq!(compute_email_formatted_value("Balázs", "").unwrap(), null);
    // `partner.name or "False"`
    assert_eq!(compute_email_formatted_value("", "x@y.com").unwrap(), v!("\"False\" <x@y.com>"));
}

// ---------------------------------------------------------------------------
// `_compute_same_vat_partner_id` helpers (res_partner.py:557-562).
// ---------------------------------------------------------------------------

#[test]
fn test_vat_prefix_helpers() {
    use super::compute::{starts_with_two_letters, vat_slice_after_two};
    // Python: `'EL123456783'[:2].isalpha()`
    assert!(starts_with_two_letters(&v!("EL123456783")));
    assert!(starts_with_two_letters(&v!("XI123")));
    // a single letter is `isalpha()` too (`vat[:2]` is the whole string)
    assert!(starts_with_two_letters(&v!("E")));
    assert!(!starts_with_two_letters(&v!("123456783")));
    assert!(!starts_with_two_letters(&v!("1E234")));
    assert!(!starts_with_two_letters(&v!("")));
    assert_eq!(vat_slice_after_two(&v!("EL123456783")), "123456783");
    // the EU_EXTRA_VAT_CODES table (GR -> EL, GB -> XI)
    assert_eq!(super::eu_extra_vat_code("GR"), Some("EL"));
    assert_eq!(super::eu_extra_vat_code("GB"), Some("XI"));
    assert_eq!(super::eu_extra_vat_code("FR"), None);
}

// ---------------------------------------------------------------------------
// `_get_complete_name` (res_partner.py:474) on a no-database fixture.
// ---------------------------------------------------------------------------

method! {
    /// The stub of `ir.model.fields.get_field_selection` used by the fixture:
    /// no translations, the static labels of the field are kept.
    pub async fn get_field_selection_stub(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Ok(Ret::Value(v!({})))
    }
}

/// A `res.partner` class with the fields `_get_complete_name` reads, like the
/// registry would compose it.
fn partner_fixture() -> (Environment, Arc<ModelClass>) {
    static SELECTION: LazyLock<Vec<(String, String)>> = LazyLock::new(|| {
        [
            ("contact", "Contact"),
            ("invoice", "Invoice"),
            ("delivery", "Delivery"),
            ("other", "Other"),
        ]
        .iter()
        .map(|(key, label)| (key.to_string(), label.to_string()))
        .collect()
    });
    let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
    let add = |class: &mut ModelClass, field: FieldDef| {
        let name = field.name.clone();
        let mut field = field;
        field.setup_attrs("res.partner", &name);
        class.fields.insert(name, field);
    };
    add(&mut class, FieldDef::id());
    add(&mut class, FieldDef::char("name"));
    add(&mut class, FieldDef::selection("type", super::SelectionSpec::Static(SELECTION.clone())));
    add(&mut class, FieldDef::many2one("parent_id", "res.partner"));
    add(&mut class, FieldDef::boolean("is_company"));
    add(&mut class, FieldDef::char("commercial_company_name"));
    let mut registry = Registry::init("test_res_partner_fixture", Vec::new());
    registry.set_model("res.partner", Arc::new(class.clone()));
    // `selection_description_selection` asks `ir.model.fields` for the
    // translated selection labels; a stub class keeps the fixture
    // database-free
    let mut ir_model_fields = ModelClass::new("ir.model.fields", ModelMeta::new("ir.model.fields"));
    ir_model_fields.methods.insert(
        "get_field_selection".to_string(),
        Arc::new(MethodChain::from_methods(vec![Method::new("get_field_selection", get_field_selection_stub)])),
    );
    registry.set_model("ir.model.fields", Arc::new(ir_model_fields));
    (Environment::detached(Arc::new(registry)), Arc::new(class))
}

/// A new record with cached values (no database is involved: the values live
/// in the cache of the detached environment). ``parent_id`` is written to the
/// cache directly: `new_record` goes through `update_cache`, whose relational
/// branch still needs `Registry::field_inverses` (unit orm-registry), and a
/// cache miss on a new record falls through to `default_get` (unit orm-defaults),
/// so every field `_get_complete_name` reads must be in the cache.
async fn new_partner(env: &Environment, class: &Arc<ModelClass>, values: Object, parent_id: Option<i64>) -> Records {
    let recs = Records::new(env.clone(), Arc::clone(class), ());
    let partner = recs.new_record(values, None, None).await.unwrap();
    let field = class.get_field("parent_id").unwrap().clone();
    let cache_value = parent_id.map(Value::Int).unwrap_or(Value::Null);
    partner.env().cache().set(&partner, &field, cache_value, false).await.unwrap();
    partner
}

/// Call the `_get_complete_name` implementation on a single-method chain.
async fn get_complete_name(recs: &Records) -> OdooResult<Value> {
    static CHAIN: LazyLock<Arc<MethodChain>> = LazyLock::new(|| {
        Arc::new(MethodChain::from_methods(vec![Method::new("_get_complete_name", super::compute::_get_complete_name)]))
    });
    let func = CHAIN.get(0).expect("non-empty chain").func;
    let mut cx = MethodCtx::new(Arc::clone(&CHAIN), 0);
    let ret = func(recs, &[], &Object::new(), &mut cx).await?;
    match ret {
        Ret::Value(value) => Ok(value),
        _ => Err(OdooError::internal("_get_complete_name did not return a value")),
    }
}

#[test]
fn test_get_complete_name_plain_partner() {
    block_on(async {
        let (env, class) = partner_fixture();
        let partner = new_partner(
            &env,
            &class,
            vals! {
                "name": "Jethala",
                "type": "contact",
                "is_company": false,
                "commercial_company_name": "",
            },
            None,
        )
        .await;
        assert_eq!(get_complete_name(&partner).await.unwrap(), v!("Jethala"));
    })
}

#[test]
fn test_get_complete_name_child_contact_of_company() {
    block_on(async {
        let (env, class) = partner_fixture();
        // a child contact without a name of type 'invoice': the complete name
        // is "Company, Invoice" (the commercial company name first)
        let partner = new_partner(
            &env,
            &class,
            vals! {
                "name": "",
                "type": "invoice",
                "is_company": false,
                "commercial_company_name": "GhostStep",
            },
            Some(1),
        )
        .await;
        assert_eq!(get_complete_name(&partner).await.unwrap(), v!("GhostStep, Invoice"));
    })
}

#[test]
fn test_get_complete_name_named_contact_keeps_name() {
    block_on(async {
        let (env, class) = partner_fixture();
        // a named contact of an invoicing type: the type description is not added
        let partner = new_partner(
            &env,
            &class,
            vals! {
                "name": "Raoul",
                "type": "invoice",
                "is_company": false,
                "commercial_company_name": "GhostStep",
            },
            Some(1),
        )
        .await;
        assert_eq!(get_complete_name(&partner).await.unwrap(), v!("GhostStep, Raoul"));
    })
}

#[test]
fn test_get_complete_name_company_is_not_prefixed() {
    block_on(async {
        let (env, class) = partner_fixture();
        // a company partner: no commercial-company prefix
        let partner = new_partner(
            &env,
            &class,
            vals! {
                "name": "GhostStep",
                "type": "contact",
                "is_company": true,
                "commercial_company_name": "GhostStep",
            },
            None,
        )
        .await;
        assert_eq!(get_complete_name(&partner).await.unwrap(), v!("GhostStep"));
    })
}

/// The names are trimmed (`return name.strip()`), like
/// `test_name_create` expects for inputs with spaces.
#[test]
fn test_get_complete_name_trims() {
    block_on(async {
        let (env, class) = partner_fixture();
        let partner = new_partner(
            &env,
            &class,
            vals! {
                "name": "  spaced name  ",
                "type": "contact",
                "is_company": false,
                "commercial_company_name": "",
            },
            None,
        )
        .await;
        assert_eq!(get_complete_name(&partner).await.unwrap(), v!("spaced name"));
    })
}

/// `_address_fields` returns `ADDRESS_FIELDS`, as a dispatched call.
#[test]
fn test_address_fields() {
    block_on(async {
        static CHAIN: LazyLock<Arc<MethodChain>> = LazyLock::new(|| {
            Arc::new(MethodChain::from_methods(vec![Method::new("_address_fields", super::address::_address_fields)]))
        });
        let registry = Registry::init("test_res_partner_addr", Vec::new());
        let env = Environment::detached(Arc::new(registry));
        let class = Arc::new(ModelClass::new("res.partner", ModelMeta::new("res.partner")));
        let recs = Records::new(env, class, ());
        let func = CHAIN.get(0).unwrap().func;
        let mut cx = MethodCtx::new(Arc::clone(&CHAIN), 0);
        let ret = func(&recs, &[], &Object::new(), &mut cx).await.unwrap();
        let Ret::Value(value) = ret else {
            panic!("_address_fields did not return a value")
        };
        assert_eq!(value, v!(["street", "street2", "zip", "city", "state_id", "country_id"]));
    })
}
