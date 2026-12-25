//! Tests of the `Store.FieldList` / `Store.Attr` / relations port.

use std::sync::Arc;

use odoo_orm::method::{Method, Ret};

use super::*;
use super::super::shared::test_fixture;

/// `Attr._get_value`: the static value, the field read, the callable and the
/// missing-value forms.
#[tokio::test]
async fn test_attr_get_value() {
    let env = test_fixture::fixture("fields_attr");
    let record = test_fixture::new_channel(&env, vals! {"name": "General"}).await.unwrap();
    let (_store, shared) = fixture_store().await;
    // a static value
    let attr =
        Attr::new(&shared, Some("name".to_string()), AttrValue::Static(v!("static")), None, false);
    assert_value(attr.get_value(Some(&record)).await.unwrap(), v!("static"));
    // NO_VALUE with a known field: the field read
    let attr = Attr::new(&shared, Some("name".to_string()), AttrValue::NoValue, None, false);
    assert_value(attr.get_value(Some(&record)).await.unwrap(), v!("General"));
    // NO_VALUE for an unknown field: None
    let attr = Attr::new(
        &shared,
        Some("unknown_field".to_string()),
        AttrValue::NoValue,
        None,
        false,
    );
    assert_value(attr.get_value(Some(&record)).await.unwrap(), Value::Null);
    // a callable without record: the 0-argument form
    let attr = Attr::new(
        &shared,
        Some("global".to_string()),
        AttrValue::Fn(ValueFn::new(|_record| Box::pin(async { Ok(v!(42)) }))),
        None,
        false,
    );
    assert_value(attr.get_value(None).await.unwrap(), v!(42));
    // a callable with the record
    let attr = Attr::new(
        &shared,
        None,
        AttrValue::Fn(ValueFn::new(|record| {
            // the value future is 'static: take the record by clone
            let record = record.cloned();
            Box::pin(async move {
                let Some(record) = record else { return Ok(Value::Null) };
                Ok(record.get("name").await.unwrap_or(Value::Null))
            })
        })),
        None,
        false,
    );
    assert_value(attr.get_value(Some(&record)).await.unwrap(), v!("General"));
}


/// `StoreValue::Value(value)` matcher (the Relation variant cannot compare).
#[track_caller]
fn assert_value(value: StoreValue, expected: Value) {
    match value {
        StoreValue::Value(actual) => assert_eq!(actual, expected),
        StoreValue::Relation(_) => panic!("expected a plain value, got a relation"),
    }
}

/// A fresh channel-less store and its shared parts (the tests are async;
/// the handle must stay alive, the relations reach `Store.handle()`).
async fn fixture_store() -> (
    super::super::store::StoreHandle,
    Arc<super::super::store::StoreShared>,
) {
    let store = Store::new(None, None, None, None).await.unwrap();
    let shared = Store::shared_of(&store);
    (store, shared)
}

/// `Attr._identity`: the same parts freeze equal, different values do not.
#[tokio::test]
async fn test_attr_identity() {
    let (_store, shared) = fixture_store().await;
    let attr = Attr::new(&shared, Some("name".to_string()), AttrValue::Static(v!(1)), None, false);
    let attr_copy = Attr::new(&shared, Some("name".to_string()), AttrValue::Static(v!(1)), None, false);
    assert_eq!(attr.identity(), attr_copy.identity());
    let other = Attr::new(&shared, Some("name".to_string()), AttrValue::Static(v!(2)), None, false);
    assert_ne!(attr.identity(), other.identity());
    // the sudo and the predicate are part of the identity
    let sudoed = Attr::new(&shared, Some("name".to_string()), AttrValue::Static(v!(1)), None, true);
    assert_ne!(attr.identity(), sudoed.identity());
    let predicated = Attr::new(
        &shared,
        Some("name".to_string()),
        AttrValue::Static(v!(1)),
        Some(Predicate::new(|_record| Box::pin(async { Ok(true) }))),
        false,
    );
    assert_ne!(attr.identity(), predicated.identity());
}

/// `Relation._get_value` with a static value: the fake-field copy carries the
/// value, and `Many._add_to_store` writes it (REPLACE mode).
#[tokio::test]
async fn test_many_fake_field_add_to_store() {
    let env = test_fixture::fixture("fields_many_fake");
    let (_store, shared) = fixture_store().await;
    let relation = Relation::new(
        &shared,
        RelationKind::Many,
        RelationTarget::FieldName("name".to_string()),
        Fields::List(Vec::new()),
        &RelationParams { value: AttrValue::Static(v!([1, 2])), ..Default::default() },
    )
    .await
    .unwrap();
    let record = test_fixture::channel(&env, 5);
    let copied = match relation.get_value(Some(&record)).await.unwrap() {
        StoreValue::Relation(relation) => relation,
        StoreValue::Value(_) => panic!("expected a relation copy"),
    };
    assert_eq!(copied.kind, RelationKind::Many);
    assert!(copied.records.is_none());
    // `Many._add_to_store` writes the static value
    let mut target = Object::new();
    copied.add_to_store(&shared, &mut target, "name").await.unwrap();
    assert_eq!(target.get("name"), Some(&v!([1, 2])));
}

/// `Many._add_to_store` with explicit records: the ids, and the ADD / DELETE
/// mode wrappers; REPLACE merges with an existing plain list.
#[tokio::test]
async fn test_many_modes_and_merge() {
    let env = test_fixture::fixture("fields_many_modes");
    let (_store, shared) = fixture_store().await;
    let records = env.model("discuss.channel").browse(vec![1, 2]);
    // ADD mode with explicit records
    let relation = Relation::new(
        &shared,
        RelationKind::Many,
        RelationTarget::Records(records.clone()),
        Fields::List(Vec::new()),
        &RelationParams { mode: Some("ADD".to_string()), ..Default::default() },
    )
    .await
    .unwrap();
    let mut target = Object::new();
    relation.add_to_store(&shared, &mut target, "member_ids").await.unwrap();
    assert_eq!(target.get("member_ids"), Some(&v!([v!(("ADD", v!([1, 2])))])));
    // a second ADD on the same key appends to the wrapped list
    relation.add_to_store(&shared, &mut target, "member_ids").await.unwrap();
    assert_eq!(
        target.get("member_ids"),
        Some(&v!([v!(("ADD", v!([1, 2]))), v!(("ADD", v!([1, 2])))]))
    );
    // an existing plain list is wrapped in ("REPLACE", ...) before appending
    let relation = Relation::new(
        &shared,
        RelationKind::Many,
        RelationTarget::Records(records.clone()),
        Fields::List(Vec::new()),
        &RelationParams { mode: Some("ADD".to_string()), ..Default::default() },
    )
    .await
    .unwrap();
    let mut target = Object::new();
    target.insert("member_ids".into(), v!([9]));
    relation.add_to_store(&shared, &mut target, "member_ids").await.unwrap();
    assert_eq!(target.get("member_ids"), Some(&v!([v!(("REPLACE", v!([9]))), v!(("ADD", v!([1, 2])))])));
    // DELETE mode wraps as well
    let relation = Relation::new(
        &shared,
        RelationKind::Many,
        RelationTarget::Records(records.clone()),
        Fields::List(Vec::new()),
        &RelationParams { mode: Some("DELETE".to_string()), ..Default::default() },
    )
    .await
    .unwrap();
    let mut target = Object::new();
    relation.add_to_store(&shared, &mut target, "member_ids").await.unwrap();
    assert_eq!(target.get("member_ids"), Some(&v!([v!(("DELETE", v!([1, 2])))])));
    // only_data writes nothing when the records are absent and mode is ADD
    let relation = Relation::new(
        &shared,
        RelationKind::Many,
        RelationTarget::Empty,
        Fields::List(Vec::new()),
        &RelationParams {
            mode: Some("ADD".to_string()),
            only_data: true,
            value: AttrValue::NoValue,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let mut target = Object::new();
    relation.add_to_store(&shared, &mut target, "member_ids").await.unwrap();
    assert!(target.get("member_ids").is_none());
}

/// `One._add_to_store` with a thread record: the id, or the `(id, model)`
/// thread shape.
#[tokio::test]
async fn test_one_add_to_store_and_thread_shape() {
    let env = test_fixture::fixture("fields_one");
    let (_store, shared) = fixture_store().await;
    let record = test_fixture::channel(&env, 7);
    let relation = Relation::new(
        &shared,
        RelationKind::One,
        RelationTarget::Records(record.clone()),
        Fields::List(Vec::new()),
        &RelationParams { as_thread: true, ..Default::default() },
    )
    .await
    .unwrap();
    let mut target = Object::new();
    relation.add_to_store(&shared, &mut target, "thread").await.unwrap();
    let thread = target.get("thread").and_then(Value::as_object).expect("thread dict");
    assert_eq!(thread.get("id"), Some(&v!(7)));
    assert_eq!(thread.get("model"), Some(&v!("discuss.channel")));
    // not as_thread: the bare id
    let relation = Relation::new(
        &shared,
        RelationKind::One,
        RelationTarget::Records(record),
        Fields::List(Vec::new()),
        &RelationParams::default(),
    )
    .await
    .unwrap();
    let mut target = Object::new();
    relation.add_to_store(&shared, &mut target, "thread").await.unwrap();
    assert_eq!(target.get("thread"), Some(&v!(7)));
    // empty records: False
    let relation = Relation::new(
        &shared,
        RelationKind::One,
        RelationTarget::Records(env.model("discuss.channel")),
        Fields::List(Vec::new()),
        &RelationParams::default(),
    )
    .await
    .unwrap();
    let mut target = Object::new();
    relation.add_to_store(&shared, &mut target, "thread").await.unwrap();
    assert_eq!(target.get("thread"), Some(&v!(false)));
}

/// `Store.One` refuses more than one record.
#[tokio::test]
async fn test_one_refuses_multi_records() {
    let (_store, shared) = fixture_store().await;
    let records = {
        let env = test_fixture::fixture("fields_one_multi");
        env.model("discuss.channel").browse(vec![1, 2])
    };
    let error = Relation::new(
        &shared,
        RelationKind::One,
        RelationTarget::Records(records),
        Fields::List(Vec::new()),
        &RelationParams::default(),
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("One received"), "{error}");
}

/// The relation constructors refuse `records` with `dynamic_fields`.
#[tokio::test]
async fn test_relation_refuses_records_with_dynamic_fields() {
    let (_store, shared) = fixture_store().await;
    let env = test_fixture::fixture("fields_relation_dynamic");
    let record = test_fixture::channel(&env, 3);
    let error = Relation::new(
        &shared,
        RelationKind::Many,
        RelationTarget::Records(record),
        Fields::List(Vec::new()),
        &RelationParams {
            dynamic_fields: Some(DynamicFields::Method("_store_x_fields".to_string())),
            ..Default::default()
        },
    )
    .await
    .unwrap_err();
    assert!(
        error.to_string().contains("dynamic_fields can only be set"),
        "{error}"
    );
}

/// `Relation._get_value` for the `thread` field of a record without a thread
/// field: the (model, res_id) fallback browses the pointed record.
#[tokio::test]
async fn test_relation_thread_fallback() {
    let env = test_fixture::fixture("fields_relation_thread");
    let (_store, shared) = fixture_store().await;
    // a message-shaped record: model="discuss.channel", res_id=7
    let record = test_fixture::new_channel(&env, vals! {"name": "msg", "model": "discuss.channel", "res_id": 7}).await.unwrap();
    let relation = Relation::new(
        &shared,
        RelationKind::One,
        RelationTarget::FieldName("thread".to_string()),
        Fields::List(Vec::new()),
        &RelationParams { only_data: true, ..Default::default() },
    )
    .await
    .unwrap();
    let copied = match relation.get_value(Some(&record)).await.unwrap() {
        StoreValue::Relation(relation) => relation,
        StoreValue::Value(_) => panic!("expected a relation copy"),
    };
    let records = copied.records.expect("the fallback browsed the thread");
    assert_eq!(records.model_name(), "discuss.channel");
    assert_eq!(records.ids(), &[odoo_orm::identifiers::Id::Db(7)]);
}

/// `FieldList`: the name shortcut of `attr`, `extend`, the `internal` flag
/// and the identity.
#[tokio::test]
async fn test_field_list_basics() {
    let env = test_fixture::fixture("fields_list_basics");
    let store = Store::new(None, None, None, None).await.unwrap();
    let shared = Store::shared_of(&store);
    let record = test_fixture::channel(&env, 5);
    let field_list = FieldList::new(&shared, Some(&record));
    // the name shortcut: no value, no predicate, no sudo
    field_list.attr("name", AttrValue::NoValue, None, false, false).await.unwrap();
    field_list.attr("avatar", AttrValue::Static(v!("img")), None, false, false).await.unwrap();
    field_list.extend(vec![FieldItem::Name("active".to_string())], false).await.unwrap();
    field_list.one(
        RelationTarget::FieldName("group_public_id".to_string()),
        Fields::List(vec![FieldItem::Name("name".to_string())]),
        RelationParams::default(),
    )
    .await
    .unwrap();
    field_list.many(
        RelationTarget::FieldName("member_ids".to_string()),
        Fields::List(Vec::new()),
        RelationParams::default(),
    )
    .await
    .unwrap();
    let items = field_list.items_snapshot();
    assert_eq!(items.len(), 5);
    assert!(matches!(&items[0], FieldItem::Name(name) if name == "name"));
    assert!(matches!(&items[1], FieldItem::Attr(_)));
    assert!(matches!(&items[3], FieldItem::Relation(relation) if relation.kind == RelationKind::One));
    assert!(matches!(&items[4], FieldItem::Relation(relation) if relation.kind == RelationKind::Many));
    // the identity freezes the items
    let identity = field_list.identity().unwrap();
    assert_eq!(identity, field_list.identity().unwrap());
    // `target` reads the store target
    assert!(field_list.target().unwrap().channel.is_none());
}

/// `FieldList` with an internal store: the `internal` items land on the
/// internal field list.
#[tokio::test]
async fn test_field_list_internal() {
    test_fixture::bus_sent_clear();
    let env = test_fixture::fixture("fields_list_internal");
    // the bus target is a cached record: `is_for_internal_users` reads its
    // channel_type, and a browsed record would fall into default_get; a
    // non-"channel" type skips the group-membership lookup (which would need
    // the ir.model.data fixture)
    let channel = test_fixture::new_channel(&env, vals! {"name": "x", "channel_type": "group"})
        .await
        .unwrap();
    // a discuss.channel bus channel creates the internal store
    let store = Store::new(Some(&channel), Some("root"), None, None).await.unwrap();
    let shared = Store::shared_of(&store);
    let record = test_fixture::channel(&env, 5);
    let field_list = FieldList::new(&shared, Some(&record));
    assert!(field_list.internal_field_list.is_some());
    field_list.attr("name", AttrValue::NoValue, None, false, false).await.unwrap();
    field_list.attr("secret", AttrValue::NoValue, None, false, true).await.unwrap();
    let items = field_list.items_snapshot();
    assert_eq!(items.len(), 1, "the internal field went to the internal list");
    assert!(matches!(&items[0], FieldItem::Name(name) if name == "name"));
    let internal = field_list.internal_field_list
        .clone()
        .unwrap();
    let internal_items = internal.items_snapshot();
    assert_eq!(internal_items.len(), 1);
    assert!(matches!(&internal_items[0], FieldItem::Name(name) if name == "secret"));
}

/// `FieldList::from_method`: the `_store_*_fields` method of the records
/// receives the field list as a token and fills it.
#[tokio::test]
async fn test_field_list_from_method() {
    let env = test_fixture::fixture("fields_list_from_method");
    // a class with a _store_x_fields method
    let mut registry_owned = odoo_orm::registry::Registry::init("fields_list_from_method_2", Vec::new());
    let mut class = odoo_orm::model_class::ModelClass::new(
        "discuss.channel",
        odoo_orm::model_class::ModelMeta::new("discuss.channel"),
    );
    class.fields.insert("id".into(), odoo_orm::fields::FieldDef::id());
    class.methods.insert(
        "_store_x_fields".into(),
        Arc::new(odoo_orm::model_class::MethodChain::from_methods(vec![Method::new(
            "_store_x_fields",
            |_recs, args, _kwargs, _cx| {
                let res = args.first().cloned().unwrap_or(Value::Null);
                Box::pin(async move {
                    let field_list = FieldList::from_value(&res)
                        .ok_or_else(|| OdooError::internal("no field list in _store_x_fields"))?;
                    field_list.attr("from_method", AttrValue::Static(v!(1)), None, false, false).await?;
                    Ok(Ret::None)
                })
            },
        )])),
    );
    registry_owned.set_model("discuss.channel", Arc::new(class));
    let env2 = odoo_orm::environments::Environment::null_cursor(Arc::new(registry_owned));
    let store = Store::new(None, None, None, None).await.unwrap();
    let shared = Store::shared_of(&store);
    let record = test_fixture::channel(&env2, 5);
    let _ = env;
    let field_list = FieldList::new(&shared, Some(&record));
    FieldList::from_method(&field_list, "_store_x_fields", false, Object::new())
        .await
        .unwrap();
    let items = field_list.items_snapshot();
    assert_eq!(items.len(), 1);
    assert!(matches!(&items[0], FieldItem::Attr(attr) if attr.field_name.as_deref() == Some("from_method")));
    // an unknown method name: the Python TypeError
    let error = FieldList::from_method(&field_list, "_store_unknown_fields", false, Object::new())
        .await
        .unwrap_err();
    assert!(error.to_string().contains("unexpected method name format"), "{error}");
}
