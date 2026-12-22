//! Tests of the relational field parameters and conversions, ported from the
//! docstrings and examples of `odoo/orm/fields_relational.py`. Tests that
//! would need a database or the full recordset machinery are not ported.

use std::sync::Arc;

use super::*;
use crate::environments::Environment;
use crate::model_class::{ModelClass, ModelMeta};
use crate::records::IntoIds;
use odoo_tools::misc::collections::{Collector, OrderedSet as PyOrderedSet};

/// `res.partner(id, name, company_id)` and `res.company(id)`.
fn build_models(registry: &mut Registry) {
    let mut partner = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
    partner.fields.insert("id".into(), FieldDef::id());
    partner.fields.insert("name".into(), FieldDef::char("name"));
    let mut company = ModelClass::new("res.company", ModelMeta::new("res.company"));
    company.fields.insert("id".into(), FieldDef::id());
    company.fields.insert("name".into(), FieldDef::char("name"));
    registry.set_model("res.partner", Arc::new(partner));
    registry.set_model("res.company", Arc::new(company));
}

fn partner_recs(env: &Environment, ids: impl IntoIds) -> Records {
    let class = env.registry().get_model("res.partner").expect("res.partner in registry");
    Records::new(env.clone(), class, ids)
}

/// Compare an id-list cache value with `(is_new, origin_or_id)` pairs: for a
/// new id the origin, for a real id the id itself. The `NewId` identity is
/// its uuid, so a fresh `NewId::with_origin(5)` never equals a converted one.
fn assert_id_origins(value: &Value, expected: &[(bool, Option<i64>)]) {
    let items = value.as_slice().expect("an id list value");
    assert_eq!(items.len(), expected.len(), "{}", value.py_repr());
    for (item, (is_new, origin)) in items.iter().zip(expected) {
        let id = Id::from_value(item).unwrap();
        assert_eq!(id.is_new(), *is_new, "{}", value.py_repr());
        match &id {
            Id::Db(db) => assert_eq!(Some(*db), *origin, "{}", value.py_repr()),
            Id::New(new_id) => assert_eq!(new_id.origin(), *origin, "{}", value.py_repr()),
        }
    }
}

#[test]
fn test_many2one_ondelete_defaults() {
    // required many2one defaults to 'restrict' (fields_relational.py:279)
    let mut registry = Registry::init("test_db", Vec::new());
    build_models(&mut registry);
    let env = Environment::detached(Arc::new(registry));
    let recs = partner_recs(&env, Vec::<Id>::new());

    let mut field = FieldDef::many2one("company_id", "res.company").required(true);
    many2one_setup_nonrelated(&mut field, &recs).unwrap();
    assert_eq!(ondelete_of(&field), Some("restrict"));

    // not required: 'set null'
    let mut field = FieldDef::many2one("company_id", "res.company");
    many2one_setup_nonrelated(&mut field, &recs).unwrap();
    assert_eq!(ondelete_of(&field), Some("set null"));

    // an explicit ondelete wins
    let mut field = FieldDef::many2one("company_id", "res.company").ondelete("cascade");
    many2one_setup_nonrelated(&mut field, &recs).unwrap();
    assert_eq!(ondelete_of(&field), Some("cascade"));

    // 'set null' on a required many2one is a programming error
    let mut field = FieldDef::many2one("company_id", "res.company").ondelete("set null").required(true);
    let err = many2one_setup_nonrelated(&mut field, &recs).unwrap_err();
    assert!(err.to_string().contains("set null"), "{err}");

    // 'restrict' towards an ir.model is refused
    let mut registry = Registry::init("test_db", Vec::new());
    build_models(&mut registry);
    let mut ir_model = ModelClass::new("ir.model", ModelMeta::new("ir.model"));
    ir_model.fields.insert("id".into(), FieldDef::id());
    registry.set_model("ir.model", Arc::new(ir_model));
    let env = Environment::detached(Arc::new(registry));
    let recs = partner_recs(&env, Vec::<Id>::new());
    let mut field = FieldDef::many2one("model_id", "ir.model").ondelete("restrict");
    let err = many2one_setup_nonrelated(&mut field, &recs).unwrap_err();
    assert!(err.to_string().contains("restrict"), "{err}");

    // an unknown comodel is refused
    let mut registry = Registry::init("test_db", Vec::new());
    build_models(&mut registry);
    let env = Environment::detached(Arc::new(registry));
    let recs = partner_recs(&env, Vec::<Id>::new());
    let mut field = FieldDef::many2one("nope_id", "no.model");
    let err = super::setup_nonrelated(&mut field, &recs, &mut Registry::init("x", Vec::new())).unwrap_err();
    assert!(err.to_string().contains("unknown comodel_name"), "{err}");
}

fn ondelete_of(field: &FieldDef) -> Option<&str> {
    match &field.args {
        FieldArgs::Many2one { ondelete, .. } => ondelete.as_deref(),
        _ => None,
    }
}

#[test]
fn test_many2many_relation_naming() {
    // the implicit relation table is '<table1>_<table2>_rel' in alphabetical
    // order, with columns '<table>_id' (fields_relational.py:1326)
    let mut registry = Registry::init("test_db", Vec::new());
    build_models(&mut registry);
    let mut env_registry = Registry::init("test_db", Vec::new());
    build_models(&mut env_registry);
    let env = Environment::detached(Arc::new(env_registry));
    let recs = partner_recs(&env, Vec::<Id>::new());

    // the partner class carries the implicit m2m field, so the same-schema
    // collision of a second implicit field is detected
    let mut company_ids = FieldDef::many2many("company_ids", "res.company", "", "", "");
    company_ids.setup_attrs("res.partner", "company_ids");
    let mut partner = (*registry.get_model("res.partner").unwrap()).clone();
    partner.fields.insert("company_ids".into(), company_ids.clone());
    registry.set_model("res.partner", Arc::new(partner));

    let mut field = company_ids;
    many2many_setup_relation(&mut field, &recs, &mut registry).unwrap();
    match &field.args {
        FieldArgs::Many2many { relation, column1, column2, .. } => {
            assert_eq!(relation.as_deref(), Some("res_company_res_partner_rel"));
            assert_eq!(column1.as_deref(), Some("res_partner_id"));
            assert_eq!(column2.as_deref(), Some("res_company_id"));
        }
        _ => panic!("expected many2many args"),
    }
    // the field is registered in the registry's relations
    let key = ("res_company_res_partner_rel".to_string(), "res_partner_id".to_string(), "res_company_id".to_string());
    assert_eq!(
        registry.many2many_relations.get(&key).map(|v| v.as_slice()),
        Some(&[("res.partner".to_string(), "company_ids".to_string())][..])
    );

    // an explicit relation is kept as is
    let mut field = FieldDef::many2many("company_ids", "res.company", "my_rel", "a_id", "b_id");
    many2many_setup_relation(&mut field, &recs, &mut registry).unwrap();
    match &field.args {
        FieldArgs::Many2many { relation, column1, column2, .. } => {
            assert_eq!(relation.as_deref(), Some("my_rel"));
            assert_eq!(column1.as_deref(), Some("a_id"));
            assert_eq!(column2.as_deref(), Some("b_id"));
        }
        _ => panic!("expected many2many args"),
    }

    // a second implicit field on the same relation is refused (fields_relational.py:1362)
    let mut field = FieldDef::many2many("other_ids", "res.company", "", "", "");
    let err = many2many_setup_relation(&mut field, &recs, &mut registry).unwrap_err();
    assert!(err.to_string().contains("use the same table and columns"), "{err}");

    // ondelete must be 'cascade' or 'restrict' (fields_relational.py:1316)
    let mut field = FieldDef::many2many("company_ids", "res.company", "my_rel", "a_id", "b_id").ondelete("set null");
    let err = many2many_setup_relation(&mut field, &recs, &mut registry).unwrap_err();
    assert!(err.to_string().contains("ondelete policy"), "{err}");

    // an invalid table name is refused
    let mut field = FieldDef::many2many("company_ids", "res.company", "1nvalid name", "a_id", "b_id");
    let err = many2many_setup_relation(&mut field, &recs, &mut registry).unwrap_err();
    assert!(err.to_string().contains("Invalid characters"), "{err}");
}

#[test]
fn test_many2one_setup_delegate() {
    // a field named in _inherits becomes the delegate field
    let mut registry = Registry::init("test_db", Vec::new());
    build_models(&mut registry);
    let mut partner = ModelClass::new(
        "res.partner",
        ModelMeta::new("res.partner").inherits(&[("res.company", "company_id")]),
    );
    partner.fields.insert("id".into(), FieldDef::id());
    let class = Arc::new(partner);
    registry.set_model("res.partner", Arc::clone(&class));

    let mut field = FieldDef::many2one("company_id", "res.company");
    many2one_setup_attrs(&mut field, &class).unwrap();
    assert!(is_delegate(&field));
    assert!(bypass_search_access(&field));

    // a delegate field outside _inherits is a programming error
    let mut field = FieldDef::many2one("other_id", "res.company").delegate();
    let err = many2one_setup_attrs(&mut field, &class).unwrap_err();
    assert!(err.to_string().contains("_inherits"), "{err}");
}

#[test]
fn test_one2many_setup_inverses() {
    // an one2many registers its inverse many2one in both directions
    // (fields_relational.py:947)
    let mut registry = Registry::init("test_db", Vec::new());
    build_models(&mut registry);
    let mut partner = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
    partner.fields.insert("id".into(), FieldDef::id());
    let mut company_id = FieldDef::many2one("company_id", "res.company");
    company_id.setup_attrs("res.partner", "company_id");
    partner.fields.insert("company_id".into(), company_id);
    registry.set_model("res.partner", Arc::new(partner));

    let mut field = FieldDef::one2many("partner_ids", "res.partner", "company_id");
    field.setup_attrs("res.company", "partner_ids");
    let inverses = &mut Collector::new();
    one2many_setup_inverses(&field, &registry, inverses).unwrap();
    let fkey = field_key("res.company", "partner_ids");
    let ikey = field_key("res.partner", "company_id");
    assert_eq!(inverses.get(&fkey), &[ikey.clone()]);
    assert_eq!(inverses.get(&ikey), &[fkey.clone()]);

    // an unknown inverse field is refused by setup_nonrelated
    let mut field = FieldDef::one2many("partner_ids", "res.partner", "nope");
    field.setup_attrs("res.company", "partner_ids");
    let mut env_registry = Registry::init("test_db", Vec::new());
    build_models(&mut env_registry);
    let env = Environment::detached(Arc::new(env_registry));
    let recs = partner_recs(&env, Vec::<Id>::new());
    let err = one2many_setup_nonrelated(&field, &recs).unwrap_err();
    assert!(err.to_string().contains("does not exist"), "{err}");
}

#[test]
fn test_many2many_setup_inverses() {
    // the many2many sharing the mirrored relation are inverses of each other
    // (fields_relational.py:1366); the relations are registered by
    // many2many_setup_relation first
    let mut registry = Registry::init("test_db", Vec::new());
    build_models(&mut registry);
    let mut b_ids = FieldDef::many2many("b_ids", "b", "a_b_rel", "a_id", "b_id");
    b_ids.setup_attrs("a", "b_ids");
    let mut a_ids = FieldDef::many2many("a_ids", "a", "a_b_rel", "b_id", "a_id");
    a_ids.setup_attrs("b", "a_ids");
    let mut a = ModelClass::new("a", ModelMeta::new("a"));
    a.fields.insert("id".into(), FieldDef::id());
    a.fields.insert("b_ids".into(), b_ids);
    let mut b = ModelClass::new("b", ModelMeta::new("b"));
    b.fields.insert("id".into(), FieldDef::id());
    b.fields.insert("a_ids".into(), a_ids);
    registry.set_model("a", Arc::new(a));
    registry.set_model("b", Arc::new(b));

    // a read-only registry for the setup's model lookups
    let mut env_registry = Registry::init("test_db", Vec::new());
    env_registry.set_model("a", registry.get_model("a").unwrap());
    env_registry.set_model("b", registry.get_model("b").unwrap());
    let env = Environment::detached(Arc::new(env_registry));
    let recs_a = Records::new(env.clone(), env.registry().get_model("a").unwrap(), Vec::<Id>::new());
    let recs_b = Records::new(env.clone(), env.registry().get_model("b").unwrap(), Vec::<Id>::new());

    let mut field_a = registry.get_model("a").unwrap().field("b_ids").unwrap().clone();
    many2many_setup_relation(&mut field_a, &recs_a, &mut registry).unwrap();
    let mut field_b = registry.get_model("b").unwrap().field("a_ids").unwrap().clone();
    many2many_setup_relation(&mut field_b, &recs_b, &mut registry).unwrap();

    let inverses = &mut Collector::new();
    many2many_setup_inverses(&field_a, &registry, inverses).unwrap();
    assert_eq!(inverses.get(&field_key("a", "b_ids")), &[field_key("b", "a_ids")]);
    assert_eq!(inverses.get(&field_key("b", "a_ids")), &[field_key("a", "b_ids")]);
}

#[tokio::test]
async fn test_many2one_convert_to_column() {
    let mut registry = Registry::init("test_db", Vec::new());
    build_models(&mut registry);
    let env = Environment::detached(Arc::new(registry));
    let recs = partner_recs(&env, Vec::<Id>::new());
    let mut field = FieldDef::many2one("company_id", "res.company");
    field.setup_attrs("res.partner", "company_id");

    // value or None (fields_relational.py:323)
    assert_eq!(convert_to_column(&field, &Value::Int(5), &recs, true).await.unwrap(), Value::Int(5));
    assert_eq!(convert_to_column(&field, &Value::Int(0), &recs, true).await.unwrap(), null);
    assert_eq!(convert_to_column(&field, &Value::Bool(false), &recs, true).await.unwrap(), null);
    // a pair (id, name) takes the id
    assert_eq!(
        convert_to_column(&field, &Value::Tuple(vec![Value::Int(3), Value::from("Bob")]), &recs, true).await.unwrap(),
        Value::Int(3)
    );
    // a delegate field on new records: the parent is new too
    let mut field = FieldDef::many2one("company_id", "res.company").delegate();
    field.setup_attrs("res.partner", "company_id");
    let new_recs = partner_recs(&env, vec![Id::New(NewId::new())]);
    let value = convert_to_column(&field, &Value::Int(5), &new_recs, true).await.unwrap();
    assert_eq!(Id::from_value(&value).unwrap().origin(), Some(5));
}

#[tokio::test]
async fn test_many2one_convert_to_cache() {
    let mut registry = Registry::init("test_db", Vec::new());
    build_models(&mut registry);
    let env = Environment::detached(Arc::new(registry));
    let recs = partner_recs(&env, Vec::<Id>::new());
    let mut field = FieldDef::many2one("company_id", "res.company");
    field.setup_attrs("res.partner", "company_id");

    // cache format: id or None (fields_relational.py:328)
    assert_eq!(convert_to_cache(&field, &Value::Int(5), &recs, true).await.unwrap(), Value::Int(5));
    assert_eq!(convert_to_cache(&field, &Value::Int(0), &recs, true).await.unwrap(), null);
    assert_eq!(convert_to_cache(&field, &null, &recs, true).await.unwrap(), null);
    assert_eq!(convert_to_cache(&field, &Value::Bool(false), &recs, true).await.unwrap(), null);
    assert_eq!(convert_to_cache(&field, &Value::from("x"), &recs, true).await.unwrap(), null);
    // a tuple (id, name) takes the id
    assert_eq!(
        convert_to_cache(&field, &Value::Tuple(vec![Value::Int(7), Value::from("Bob")]), &recs, true).await.unwrap(),
        Value::Int(7)
    );
    // a new id travels as its reserved object
    let new_id = NewId::with_origin(3);
    let carried = new_id.to_value();
    assert_eq!(convert_to_cache(&field, &carried, &recs, true).await.unwrap(), carried);

    // a delegate field on new records: the value becomes a new id
    let mut field = FieldDef::many2one("company_id", "res.company").delegate();
    field.setup_attrs("res.partner", "company_id");
    let new_recs = partner_recs(&env, vec![Id::New(NewId::new())]);
    let value = convert_to_cache(&field, &Value::Int(5), &new_recs, true).await.unwrap();
    let id = Id::from_value(&value).unwrap();
    assert!(id.is_new(), "{}", value.py_repr());
    assert_eq!(id.origin(), Some(5));
}

#[tokio::test]
async fn test_multi_convert_to_cache() {
    // x2many cache format: the ids (fields_relational.py:626)
    let mut registry = Registry::init("test_db", Vec::new());
    build_models(&mut registry);
    let env = Environment::detached(Arc::new(registry));
    let mut field = FieldDef::many2many("company_ids", "res.company", "rel", "a", "b");
    field.setup_attrs("res.partner", "company_ids");

    // False and None give an empty tuple
    let recs = partner_recs(&env, vec![Id::Db(1)]);
    assert_eq!(convert_to_cache(&field, &Value::Bool(false), &recs, true).await.unwrap(), Value::Array(vec![]));
    assert_eq!(convert_to_cache(&field, &null, &recs, true).await.unwrap(), Value::Array(vec![]));
    // a list/tuple of ids is kept
    assert_eq!(convert_to_cache(&field, &v!([1, 2, 3]), &recs, true).await.unwrap(), v!([1, 2, 3]));
    // a tuple of ids as well
    assert_eq!(
        convert_to_cache(&field, &Value::Tuple(vec![Value::Int(1), Value::Int(2)]), &recs, true).await.unwrap(),
        v!([1, 2])
    );

    // the x2many value of a new record is new records (fields_relational.py:629)
    let new_recs = partner_recs(&env, vec![Id::New(NewId::new())]);
    assert_id_origins(
        &convert_to_cache(&field, &v!([1, 0, 2]), &new_recs, true).await.unwrap(),
        &[(true, Some(1)), (false, Some(0)), (true, Some(2))],
    );

    // command lists are resolved against the current value; on a new record
    // without origin the current value is empty
    // (fields_relational.py:665)
    let value = convert_to_cache(&field, &v!([v!([4, 5, 0])]), &new_recs, true).await.unwrap(); // LINK 5
    assert_id_origins(&value, &[(true, Some(5))]);
    let value = convert_to_cache(&field, &v!([v!([6, 0, v!([7, 8])])]), &new_recs, true).await.unwrap(); // SET [7, 8]
    assert_id_origins(&value, &[(true, Some(7)), (true, Some(8))]);
    // clear then link
    let value = convert_to_cache(&field, &v!([v!([5, 0, 0]), v!([4, 9, 0])]), &new_recs, true).await.unwrap();
    assert_id_origins(&value, &[(true, Some(9))]);

    // more than one record is refused (fields_relational.py:651)
    let recs = partner_recs(&env, vec![Id::Db(1), Id::Db(2)]);
    let err = convert_to_cache(&field, &v!([v!([5, 0, 0])]), &recs, true).await.unwrap_err();
    assert!(err.to_string().contains("with 2 records"), "{err}");

    // a wrong value type is refused (fields_relational.py:691)
    let recs = partner_recs(&env, vec![Id::Db(1)]);
    let err = convert_to_cache(&field, &Value::from("nope"), &recs, true).await.unwrap_err();
    assert!(err.to_string().contains("Wrong value"), "{err}");
}

#[tokio::test]
async fn test_convert_to_record_and_read() {
    let mut registry = Registry::init("test_db", Vec::new());
    build_models(&mut registry);
    let env = Environment::detached(Arc::new(registry));
    let recs = partner_recs(&env, Vec::<Id>::new());
    let mut m2o = FieldDef::many2one("company_id", "res.company");
    m2o.setup_attrs("res.partner", "company_id");

    // convert_to_record: the ids (see the module docs — the comodel recordset
    // is built by the recordset layer)
    assert_eq!(convert_to_record(&m2o, &null, &recs).await.unwrap(), null);
    assert_eq!(convert_to_record(&m2o, &Value::Int(5), &recs).await.unwrap(), Value::Int(5));

    // convert_to_read without display name: the id, or False
    assert_eq!(convert_to_read(&m2o, &Value::Int(5), &recs, false).await.unwrap(), Value::Int(5));
    assert_eq!(convert_to_read(&m2o, &null, &recs, false).await.unwrap(), Value::Bool(false));

    // x2many: the ids
    let mut x2m = FieldDef::many2many("company_ids", "res.company", "rel", "a", "b");
    x2m.setup_attrs("res.partner", "company_ids");
    assert_eq!(convert_to_read(&x2m, &v!([1, 2]), &recs, false).await.unwrap(), v!([1, 2]));
    assert_eq!(convert_to_read(&x2m, &Value::Array(vec![]), &recs, false).await.unwrap(), Value::Array(vec![]));
    // convert_to_record_multi deduplicates (fields_relational.py:728)
    assert_eq!(
        convert_to_record_multi(&x2m, &[v!([1, 2]), v!([2, 3])], &recs).unwrap(),
        v!([1, 2, 3])
    );
}

#[tokio::test]
async fn test_convert_to_write() {
    let mut registry = Registry::init("test_db", Vec::new());
    build_models(&mut registry);
    let env = Environment::detached(Arc::new(registry));
    let recs = partner_recs(&env, Vec::<Id>::new());
    let mut m2o = FieldDef::many2one("company_id", "res.company");
    m2o.setup_attrs("res.partner", "company_id");

    // int and NewId are kept as is (fields_relational.py:379)
    assert_eq!(convert_to_write(&m2o, &Value::Int(5), &recs).await.unwrap(), Value::Int(5));
    // falsy values give False
    assert_eq!(convert_to_write(&m2o, &Value::Bool(false), &recs).await.unwrap(), Value::Bool(false));
    assert_eq!(convert_to_write(&m2o, &null, &recs).await.unwrap(), Value::Bool(false));
    // a pair (id, name) takes the id
    assert_eq!(
        convert_to_write(&m2o, &Value::Tuple(vec![Value::Int(3), Value::from("Bob")]), &recs).await.unwrap(),
        Value::Int(3)
    );
    // an empty tuple gives False
    assert_eq!(convert_to_write(&m2o, &Value::Tuple(vec![]), &recs).await.unwrap(), Value::Bool(false));
    // anything else is refused
    assert!(convert_to_write(&m2o, &v!([1]), &recs).await.is_err());

    // x2many: a tuple of ids becomes Command.set, False becomes Command.clear
    // (fields_relational.py:737)
    let mut x2m = FieldDef::many2many("company_ids", "res.company", "rel", "a", "b");
    x2m.setup_attrs("res.partner", "company_ids");
    assert_eq!(
        convert_to_write(&x2m, &Value::Tuple(vec![Value::Int(1), Value::Int(2)]), &recs).await.unwrap(),
        Value::from_vec(vec![set_command_value(vec![1, 2])])
    );
    assert_eq!(
        convert_to_write(&x2m, &Value::Bool(false), &recs).await.unwrap(),
        Value::from_vec(vec![clear_command_value()])
    );
    // a list of commands is kept as is
    let commands = v!([v!([4, 5, 0])]);
    assert_eq!(convert_to_write(&x2m, &commands, &recs).await.unwrap(), commands);
}

#[tokio::test]
async fn test_parse_write_commands() {
    let mut registry = Registry::init("test_db", Vec::new());
    build_models(&mut registry);
    let env = Environment::detached(Arc::new(registry));
    let mut field = FieldDef::many2many("company_ids", "res.company", "rel", "a", "b");
    field.setup_attrs("res.partner", "company_ids");

    // nothing to do on an empty list (fields_relational.py:813)
    let (records, commands) = parse_write_commands(&field, Vec::new()).unwrap();
    assert!(records.is_none() && commands.is_empty());

    // a tuple of ids becomes Command.set (fields_relational.py:816)
    let recs = partner_recs(&env, vec![Id::Db(1)]);
    let (records, commands) = parse_write_commands(&field, vec![(recs.clone(), v!([1, 2]))]).unwrap();
    assert_eq!(records.unwrap(), recs);
    assert_eq!(commands.len(), 1);
    assert_eq!(commands[0].1, Value::from_vec(vec![set_command_value(vec![1, 2])]));

    // False becomes Command.clear (fields_relational.py:819)
    let (_records, commands) = parse_write_commands(&field, vec![(recs.clone(), Value::Bool(false))]).unwrap();
    assert_eq!(commands[0].1, Value::from_vec(vec![clear_command_value()]));

    // a list of plain ids becomes Command.set (fields_relational.py:821)
    let (_records, commands) = parse_write_commands(&field, vec![(recs.clone(), v!([3]))]).unwrap();
    assert_eq!(commands[0].1, Value::from_vec(vec![set_command_value(vec![3])]));

    // a list of commands is kept
    let (_records, commands) = parse_write_commands(&field, vec![(recs.clone(), v!([v!([4, 5, 0])]))]).unwrap();
    assert_eq!(commands[0].1, v!([v!([4, 5, 0])]));

    // a mix of real and new records is refused (fields_relational.py:832)
    let recs = partner_recs(&env, vec![Id::Db(1), Id::New(NewId::new())]);
    let err = parse_write_commands(&field, vec![(recs, Value::Bool(false))]).unwrap_err();
    assert!(err.to_string().contains("mix of real and new records"), "{err}");
}

#[tokio::test]
async fn test_get_comodel_domain() {
    // a static domain is kept, a string domain is client-side only
    // (fields_relational.py:97)
    let mut registry = Registry::init("test_db", Vec::new());
    build_models(&mut registry);
    let env = Environment::detached(Arc::new(registry));
    let recs = partner_recs(&env, Vec::<Id>::new());

    let field = FieldDef::many2one("company_id", "res.company");
    let domain = get_comodel_domain(&field, &recs).await.unwrap();
    assert!(domain.is_true());

    let field = FieldDef::many2one("company_id", "res.company").domain(v!([v!(["name", "=", "x"])]));
    let domain = get_comodel_domain(&field, &recs).await.unwrap();
    assert!(!domain.is_true());
    assert_eq!(domain.iter_conditions().len(), 1);
    assert_eq!(domain.iter_conditions()[0].to_legacy_value(), v!(["name", "=", "x"]));

    let field = FieldDef::many2one("company_id", "res.company").domain("[['name', '=', 'x']]");
    let domain = get_comodel_domain(&field, &recs).await.unwrap();
    assert!(domain.is_true());

    // an empty domain gives TRUE
    let field = FieldDef::many2one("company_id", "res.company").domain(v!([]));
    let domain = get_comodel_domain(&field, &recs).await.unwrap();
    assert!(domain.is_true());
}

#[tokio::test]
async fn test_one2many_additional_domain() {
    // an inverse Many2oneReference restricts the domain to the model
    // (fields_relational.py:975)
    let res_id_ref = || FieldDef::many2one_reference("res_id").model_field("res_model");
    let mut registry = Registry::init("test_db", Vec::new());
    build_models(&mut registry);
    let mut message = ModelClass::new("mail.message", ModelMeta::new("mail.message"));
    message.fields.insert("id".into(), FieldDef::id());
    message.fields.insert("res_id".into(), res_id_ref());
    registry.set_model("mail.message", Arc::new(message));

    let mut field = FieldDef::one2many("message_ids", "mail.message", "res_id");
    field.setup_attrs("res.partner", "message_ids");
    let mut env_registry = Registry::init("test_db", Vec::new());
    build_models(&mut env_registry);
    let mut mail_message = ModelClass::new("mail.message", ModelMeta::new("mail.message"));
    mail_message.fields.insert("id".into(), FieldDef::id());
    mail_message.fields.insert("res_id".into(), res_id_ref());
    env_registry.set_model("mail.message", Arc::new(mail_message));
    let env = Environment::detached(Arc::new(env_registry));
    let domain = additional_domain(&field, &env).unwrap();
    assert!(!domain.is_true());
    assert_eq!(domain.iter_conditions()[0].to_legacy_value(), v!(["res_model", "=", "res.partner"]));

    // a regular inverse gives TRUE
    let mut env_registry = Registry::init("test_db", Vec::new());
    build_models(&mut env_registry);
    let mut partner = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
    partner.fields.insert("id".into(), FieldDef::id());
    partner.fields.insert("company_id".into(), FieldDef::many2one("company_id", "res.company"));
    env_registry.set_model("res.partner", Arc::new(partner));
    let mut field = FieldDef::one2many("partner_ids", "res.partner", "company_id");
    field.setup_attrs("res.company", "partner_ids");
    let domain = additional_domain(&field, &env_of(&env_registry)).unwrap();
    assert!(domain.is_true());
}

fn env_of(registry: &Registry) -> Environment {
    Environment::detached(Arc::new(snapshot_registry(registry)))
}

/// A shallow copy of a registry, for the read-only environment lookups of the
/// setup helpers (the port's `Registry` is not `Clone`).
fn snapshot_registry(registry: &Registry) -> Registry {
    let mut copy = Registry::init(&registry.db_name, Vec::new());
    for (name, class) in &registry.models {
        copy.set_model(name, Arc::clone(class));
    }
    copy
}

#[test]
fn test_description_helpers() {
    let mut field = FieldDef::many2one("company_id", "res.company");
    field.setup_attrs("res.partner", "company_id");
    assert_eq!(description_relation(&field), Some("res.company"));
    assert_eq!(description_context(&field), None);
    let field = FieldDef::many2one("company_id", "res.company").context(vals! {"lang": "fr_FR"});
    assert_eq!(description_context(&field).map(|context| context.len()), Some(1));

    let mut field = FieldDef::one2many("partner_ids", "res.partner", "company_id");
    field.setup_attrs("res.company", "partner_ids");
    assert_eq!(description_relation_field(&field), Some("company_id".to_string()));
}

#[tokio::test]
async fn test_description_allow_hierachy_operators() {
    // child_of/parent_of make sense when the comodel has a parent field
    // (fields_relational.py:156)
    let mut registry = Registry::init("test_db", Vec::new());
    build_models(&mut registry);
    let mut partner = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
    partner.fields.insert("id".into(), FieldDef::id());
    partner.fields.insert("parent_id".into(), FieldDef::many2one("parent_id", "res.partner"));
    registry.set_model("res.partner", Arc::new(partner));
    let env = Environment::detached(Arc::new(registry));
    let mut field = FieldDef::many2one("parent_id", "res.partner");
    field.setup_attrs("res.partner", "parent_id");
    assert!(description_allow_hierachy_operators(&field, &env).await.unwrap());
}

#[tokio::test]
async fn test_internal_description_domain_raw() {
    // the raw domain as fields_get exposes it (fields_relational.py:161)
    let mut registry = Registry::init("test_db", Vec::new());
    build_models(&mut registry);
    let env = Environment::detached(Arc::new(registry));
    let mut field = FieldDef::many2one("company_id", "res.company").domain(v!([v!(["name", "=", "x"])]));
    field.setup_attrs("res.partner", "company_id");
    assert_eq!(
        internal_description_domain_raw(&field, &env).await.unwrap(),
        v!([v!(["name", "=", "x"])])
    );
    // no domain: an empty list
    let mut field = FieldDef::many2one("company_id", "res.company");
    field.setup_attrs("res.partner", "company_id");
    assert_eq!(internal_description_domain_raw(&field, &env).await.unwrap(), v!([]));
    // a string domain is returned as is
    let mut field = FieldDef::many2one("company_id", "res.company").domain("[['name', '=', 'x']]");
    field.setup_attrs("res.partner", "company_id");
    assert_eq!(
        internal_description_domain_raw(&field, &env).await.unwrap(),
        Value::from("[['name', '=', 'x']]")
    );
}

#[test]
fn test_command_ordering_and_sets() {
    // the OrderedSet of ids used by convert_to_cache keeps the first
    // occurrence order, like Python's
    let mut ids = PyOrderedSet::new(Vec::<Id>::new());
    ids.add(Id::Db(1));
    ids.add(Id::Db(2));
    ids.add(Id::Db(1));
    assert_eq!(ids.iter().cloned().collect::<Vec<_>>(), vec![Id::Db(1), Id::Db(2)]);
    ids.discard(&Id::Db(1));
    assert_eq!(ids.iter().cloned().collect::<Vec<_>>(), vec![Id::Db(2)]);
}

/// A not-stored one2many needs no inverse field on its comodel: Python reads
/// `self.inverse_name` only on the stored branches (fields_relational.py:1053,
/// 1128), and the not-stored branch (fields_relational.py:1153) only updates
/// the cache of the field.
#[tokio::test]
async fn test_one2many_not_stored_without_inverse() {
    let mut registry = Registry::init("test_db", Vec::new());
    let mut report = ModelClass::new("ir.actions.report", ModelMeta::new("ir.actions.report"));
    report.fields.insert("id".into(), FieldDef::id());
    registry.set_model("ir.actions.report", Arc::new(report));
    let mut wizard = ModelClass::new("test.wizard", ModelMeta::new("test.wizard"));
    wizard.fields.insert("id".into(), FieldDef::id());
    let mut available = FieldDef::one2many("available_pdf_report_ids", "ir.actions.report", "wizard_id")
        .compute("_compute_available_pdf_report_ids")
        .compute_sudo(false);
    available.setup_attrs("test.wizard", "available_pdf_report_ids");
    assert_eq!(available.store, Some(false));
    wizard.fields.insert("available_pdf_report_ids".into(), available.clone());
    registry.set_model("test.wizard", Arc::new(wizard));
    let env = Environment::detached(Arc::new(registry));
    let class = env.registry().get_model("test.wizard").unwrap();
    let recs = Records::new(env, class, vec![1_i64]);

    // (6, 0, [3, 4]): the cache of the field holds the lines
    write_batch(&available, &[(recs.clone(), v!([v!([6, 0, v!([3, 4])])]))], false).await.unwrap();
    assert_eq!(recs.get("available_pdf_report_ids").await.unwrap(), v!([3, 4]));

    // (3, 3, 0): unlink removes the line from the cache
    write_batch(&available, &[(recs.clone(), v!([v!([3, 3, 0])]))], false).await.unwrap();
    assert_eq!(recs.get("available_pdf_report_ids").await.unwrap(), v!([4]));

    // (5): clear
    write_batch(&available, &[(recs.clone(), v!([v!([5])]))], false).await.unwrap();
    assert_eq!(recs.get("available_pdf_report_ids").await.unwrap(), v!([]));
}
