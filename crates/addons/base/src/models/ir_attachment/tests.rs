//! Tests of the module-level helpers of `ir_attachment.py`
//! (unit base-ir-attachment): the sha1/uuid stand-ins, `condition_values` and
//! `allow_sudo_search` (ir_attachment.py:53-80).

use sha1::Digest;
use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::domains::Domain;
use odoo_orm::environments::Environment;
use odoo_orm::fields::FieldDef;
use odoo_orm::identifiers::Id;
use odoo_orm::prelude::*;
use odoo_orm::registry::Registry;

use super::{allow_sudo_search, condition_values, sha1_hex, uuid4, Sha1};

/// Poll a future to completion with a no-op waker (the futures under test
/// never park: they read no database; `tokio` is not a dependency of this
/// unit's scratch crate).
fn block_on<F: std::future::Future>(future: F) -> F::Output {
    use std::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};
    unsafe fn no_op(_: *const ()) {}
    unsafe fn no_op_clone(pointer: *const ()) -> RawWaker {
        RawWaker::new(pointer, &VTABLE)
    }
    static VTABLE: RawWakerVTable = RawWakerVTable::new(no_op_clone, no_op, no_op, no_op);
    let waker = unsafe { Waker::from_raw(RawWaker::new(std::ptr::null(), &VTABLE)) };
    let mut context = Context::from_waker(&waker);
    let mut future = Box::pin(future);
    loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(output) => return output,
            Poll::Pending => panic!("the future under test must not park"),
        }
    }
}

/// Set the fields up on their model (`Field._setup_attrs__`), like the
/// registry composition does.
fn defined(model: &str, field: FieldDef) -> FieldDef {
    let name = field.name.clone();
    let mut field = field;
    field.setup_attrs(model, &name);
    field
}

/// Install the BaseModel method chains on a model class, like the registry
/// composition does.
fn install_base_methods(mut class: ModelClass) -> ModelClass {
    let mut chains: Vec<(String, Vec<Method>)> = Vec::new();
    for method in odoo_orm::models::base_model_methods() {
        match chains.iter_mut().find(|(name, _)| name == method.name) {
            Some((_, methods)) => methods.push(method),
            None => chains.push((method.name.to_string(), vec![method])),
        }
    }
    for (name, methods) in chains {
        class.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
    }
    class
}

/// A registry with the security fields of `ir.attachment`, for the
/// `condition_values` domain walk.
fn attachment_env() -> (Environment, Arc<ModelClass>) {
    let mut class = ModelClass::new("ir.attachment", ModelMeta::new("ir.attachment"));
    class.fields.insert("id".into(), defined("ir.attachment", FieldDef::id()));
    for name in ["res_model", "res_field"] {
        class.fields.insert(
            name.into(),
            defined("ir.attachment", FieldDef::char(name).store(true).allow_sudo_search()),
        );
    }
    class.fields.insert(
        "res_id".into(),
        defined("ir.attachment", FieldDef::integer("res_id").store(true).allow_sudo_search()),
    );
    // a plain field: no search with sudo on it
    class.fields.insert(
        "name".into(),
        defined("ir.attachment", FieldDef::char("name").store(true)),
    );
    let mut registry = Registry::init("test_db", Vec::new());
    let class = Arc::new(install_base_methods(class));
    registry.set_model("ir.attachment", Arc::clone(&class));
    (Environment::detached(Arc::new(registry)), class)
}

/// `condition_values`: the values of the `in` conditions of a domain
/// (ir_attachment.py:53-66).
#[test]
fn test_condition_values() {
    let (env, _class) = attachment_env();
    let recs = env.model("ir.attachment");
    let domain = Domain::new(&v!([
        v!(["res_model", "in", v!(["res.partner", "res.users"])]),
        v!(["res_id", "in", v!([1, 2, 3])]),
    ]))
    .unwrap();

    // the values in the `in` condition of res_model
    let res_model = block_on(condition_values(&recs, "res_model", &domain)).unwrap();
    let res_model = res_model.expect("the domain restricts res_model");
    let names: Vec<&str> =
        res_model.as_slice().unwrap().iter().filter_map(Value::as_str).collect();
    assert_eq!(names, vec!["res.partner", "res.users"]);

    let res_id = block_on(condition_values(&recs, "res_id", &domain)).unwrap();
    let ids: Vec<i64> = res_id
        .as_ref()
        .unwrap()
        .as_slice()
        .unwrap()
        .iter()
        .filter_map(Value::as_i64)
        .collect();
    assert_eq!(ids, vec![1, 2, 3]);

    // a field the domain says nothing about
    let res_field = block_on(condition_values(&recs, "res_field", &domain)).unwrap();
    assert_eq!(res_field, None);
}

/// `allow_sudo_search`: every field of the comma-separated expressions must
/// carry `allow_sudo_search` or be a magic column (ir_attachment.py:69-80).
#[test]
fn test_allow_sudo_search() {
    let (_env, class) = attachment_env();
    // empty order: everything allowed
    assert!(allow_sudo_search(&class, "").unwrap());
    // the attachment security fields carry the flag
    assert!(allow_sudo_search(&class, "res_model,res_id").unwrap());
    // leading spaces and dotted paths are trimmed
    assert!(allow_sudo_search(&class, "res_model, res_id").unwrap());
    // magic columns are always searchable with sudo
    assert!(allow_sudo_search(&class, "id").unwrap());
    // a plain field does not carry the flag
    assert!(!allow_sudo_search(&class, "name").unwrap());
    assert!(!allow_sudo_search(&class, "res_model,name").unwrap());
    // a flagged field behind a dotted path
    assert!(allow_sudo_search(&class, "res_model.partner_id").unwrap());
    // an unknown field: the KeyError of `model._fields[field_name]`
    let err = allow_sudo_search(&class, "unknown_field").unwrap_err();
    assert!(err.to_string().contains("KeyError"), "{err}");
}

/// The local SHA-1 (FIPS 180-1) against the `hashlib.sha1` vectors, including
/// the multi-block and padding-edge sizes, and the streaming shape.
#[test]
fn test_sha1_vectors() {
    // hashlib.sha1(b'').hexdigest()
    assert_eq!(sha1_hex(b""), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
    // hashlib.sha1(b'abc').hexdigest()
    assert_eq!(sha1_hex(b"abc"), "a9993e364706816aba3e25717850c26c9cd0d89d");
    // the blobs of base/tests/test_ir_attachment.py setUp
    assert_eq!(sha1_hex(b"blob1"), "749914fd3452fc10d36ed33cbbd8be1ab72b71a6");
    assert_eq!(sha1_hex(b"blob2"), "06a8a51a6489fc2bc982c534c9518f289089f375");
    // padding edges and multi-block inputs (hashlib.sha1(b'a' * n).hexdigest())
    assert_eq!(sha1_hex(&[b'a'; 56]), "c2db330f6083854c99d4b5bfb6e8f29f201be699");
    assert_eq!(sha1_hex(&[b'a'; 120]), "f34c1488385346a55709ba056ddd08280dd4c6d6");
    assert_eq!(sha1_hex(&[b'a'; 1000]), "291e9a6c66994949b57ba5e650361e98fc36b1ba");
}

/// `Sha1.update` fed in chunks gives the same digest as the one-shot hash
/// (the streaming shape `_upload_file` relies on).
#[test]
fn test_sha1_streaming() {
    let data: Vec<u8> = (0..=255u8).cycle().take(5000).collect();
    let expected = sha1_hex(&data);
    for chunk_size in [1usize, 17, 63, 64, 65, 1000] {
        let mut hasher = Sha1::new();
        for chunk in data.chunks(chunk_size) {
            hasher.update(chunk);
        }
        let digest = hasher.finalize();
        let mut hex = String::with_capacity(40);
        for byte in digest {
            hex.push_str(&format!("{byte:02x}"));
        }
        assert_eq!(hex, expected, "chunk size {chunk_size}");
    }
}

/// `uuid4()`: the `str(uuid4())` shape -- 8-4-4-4-12 lowercase hex, version 4,
/// variant 10xx -- and different on each call (like `uuid.uuid4()`).
#[test]
fn test_uuid4_shape() {
    let mut values = Vec::new();
    for _ in 0..8 {
        let value = uuid4();
        assert_eq!(value.len(), 36, "{value}");
        let bytes = value.as_bytes();
        for (index, expected) in [8, 13, 18, 23].iter().enumerate() {
            assert_eq!(bytes[*expected], b'-', "hyphen {index} of {value}");
        }
        assert!(value.chars().all(|c| c.is_ascii_hexdigit() || c == '-'), "{value}");
        assert_eq!(value.as_bytes()[14], b'4', "version nibble of {value}");
        assert!(
            matches!(value.as_bytes()[19], b'8' | b'9' | b'a' | b'b'),
            "variant nibble of {value}"
        );
        values.push(value);
    }
    // 36-char random strings colliding eight times in a row is impossible
    let unique: std::collections::HashSet<&String> = values.iter().collect();
    assert_eq!(unique.len(), values.len());
}

/// `file_fname` and the module constants (the `HASH_SPLIT = 2` of the tests).
#[test]
fn test_constants() {
    assert_eq!(super::MAX_COMODELS_FOR_DOMAIN, 5);
    assert_eq!(super::MAX_SEARCH_LIMIT, odoo_tools::constants::IN_MAX * 10);
    assert_eq!(super::GC_GRACE_PERIOD, 1800);
    assert_eq!(super::GC_GRACE_PERIOD_MAX, 604_800);
    assert_eq!(super::DIRECTORY_MODE, 0o775);
    assert_eq!(super::GC_FILE_SUFFIX, ".__gc");
    assert_eq!(super::DEFAULT_BUFFER_SIZE, 8192);
    assert_eq!(
        super::SECURITY_FIELDS,
        ["res_model", "res_id", "create_uid", "public", "res_field"]
    );
    // the flagged fields carry `allow_sudo_search` on their FieldDef
    let fields = super::IrAttachment.fields();
    let flagged: Vec<&str> = fields
        .iter()
        .filter(|field| field.allow_sudo_search)
        .map(|field| field.name.as_str())
        .collect();
    assert_eq!(flagged, super::ALLOW_SUDO_SEARCH_FIELDS);
}

/// The record ids used by the fixture above stay reachable (the fixture shape).
#[test]
fn test_fixture_registry() {
    let (env, class) = attachment_env();
    assert_eq!(class.name, "ir.attachment");
    assert!(class.field("res_model").is_some());
    let recs = env.model("ir.attachment");
    assert_eq!(recs.model_name(), "ir.attachment");
    assert!(recs.is_empty());
    let browsed = recs.browse(vec![Id::Db(1), Id::Db(2)]);
    assert_eq!(browsed.len(), 2);
}
