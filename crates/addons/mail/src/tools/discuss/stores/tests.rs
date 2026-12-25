//! Tests of `Store.LazyValue`, `Store.Stores` and `Store.FieldListManager`.

use std::sync::Arc;

use odoo_orm::method::{Method, Ret};
use odoo_orm::records::Records;

use super::*;
use super::super::fields::{AttrValue, FieldItem, Predicate};
use super::super::shared::test_fixture;

/// `LazyValue.get`: a failing computation propagates its error (the recordset
/// cache test is the next one).
#[tokio::test]
async fn test_lazy_value_error_propagates() {
    let env = test_fixture::fixture("stores_lazy");
    static RUNS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let lazy = LazyValue::new(Arc::new(|| {
        Box::pin(async {
            RUNS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Err::<Records, OdooError>(OdooError::internal("lazy fails"))
        })
    }));
    assert!(lazy.get(&env).await.is_err());
    assert_eq!(RUNS.load(std::sync::atomic::Ordering::SeqCst), 1);
}

/// `LazyValue.get` caches the recordset and re-binds the environment.
#[tokio::test]
async fn test_lazy_value_cache_and_env() {
    let env = test_fixture::fixture("stores_lazy_cache");
    let env2 = test_fixture::fixture("stores_lazy_cache_other");
    let channel = test_fixture::channel(&env, 5);
    let lazy = LazyValue::new(Arc::new(move || {
        let channel = channel.clone();
        Box::pin(async move { Ok(channel) })
    }));
    let first = lazy.get(&env).await.unwrap();
    assert_eq!(first.ids(), &[odoo_orm::identifiers::Id::Db(5)]);
    // a second get returns the cached recordset on the new environment
    let second = lazy.get(&env2).await.unwrap();
    assert_eq!(second.ids(), first.ids());
    assert!(odoo_orm::environments::Environment::ptr_eq(second.env(), &env2));
}

/// `Stores.get_or_create`: one store per bus target, and the add/delete
/// forwards run on every contained store.
#[tokio::test]
async fn test_stores_get_or_create_and_forward() {
    // `bus_sent` is shared by the parallel tests of the binary: assert on the
    // delta of this test, not on the global length
    let sends_before = test_fixture::bus_sent().len();
    let env = test_fixture::fixture("stores_stores");
    let channel = test_fixture::channel(&env, 5);
    let stores = Stores::new();
    assert!(stores.values().is_empty());
    let first = stores.get_or_create(&StoresTarget::Channel(channel.clone())).await.unwrap();
    let again = stores.get_or_create(&StoresTarget::Channel(channel.clone())).await.unwrap();
    assert!(std::sync::Arc::ptr_eq(&first, &again));
    // the same record with a subchannel: another target
    let with_sub = stores
        .get_or_create(&StoresTarget::ChannelSubchannel {
            channel: channel.clone(),
            subchannel: Some("members".to_string()),
        })
        .await
        .unwrap();
    assert!(!std::sync::Arc::ptr_eq(&first, &with_sub));
    assert_eq!(stores.values().len(), 2);
    // the forwarded add enqueues on every store
    let records = test_fixture::channel(&env, 9);
    stores.add(Some(&records), Fields::Dict(vals! {"name": "x"}), false, None, true).await.unwrap();
    for handle in stores.values() {
        let shared = Store::shared_of(&handle);
        assert_eq!(shared.lock_state().operation_queue.len(), 1);
    }
    // and the forwarded delete too
    stores.delete(Some(&records), false).await.unwrap();
    for handle in stores.values() {
        let shared = Store::shared_of(&handle);
        assert_eq!(shared.lock_state().operation_queue.len(), 2);
    }
    // the bus payloads: four sends — the two stores created through
    // Store::new, and each carries its own internal store (the channel is a
    // discuss.channel record and neither subchannel is "internal_users")
    let sends_after = test_fixture::bus_sent().len();
    assert_eq!(
        sends_after - sends_before,
        4,
        "one _bus_send per created store, internal stores included"
    );
}

/// `FieldListManager`: one field list per bus channel of the record, and the
/// forwards fill all of them.
#[tokio::test]
async fn test_field_list_manager() {
    let env = test_fixture::fixture("stores_manager");
    let stores = Stores::new();
    let records = test_fixture::channel(&env, 5);
    let manager = FieldListManager::new(&stores, &records, &BusTarget::Subchannel(None))
        .await
        .unwrap();
    // the mock _bus_channels returns the recordset itself: one field list
    let field_lists = manager.field_lists_of(&records);
    assert_eq!(field_lists.len(), 1);
    // the forwards fill every field list
    manager.attr("name", AttrValue::NoValue, None, false, false).await.unwrap();
    manager.extend(vec![FieldItem::Name("active".to_string())], false).await.unwrap();
    manager.one(
        RelationTarget::FieldName("group_public_id".to_string()),
        Fields::List(Vec::new()),
        RelationParams::default(),
    )
    .await
    .unwrap();
    let field_list = &field_lists[0];
    let items = field_list.items_snapshot();
    assert_eq!(items.len(), 3);
    // the store of the field list was created through the Stores mapping
    let mut values = stores.values();
    let store = values.remove(0);
    let shared = Store::shared_of(&store);
    assert_eq!(shared.target.subchannel, None);
}

/// `get_val_by_field_by_store_by_record`: the values indexed by record, store
/// and field, with the predicate-false `null` and the plain field reads.
#[tokio::test]
async fn test_get_val_by_field_by_store_by_record() {
    let env = test_fixture::fixture("stores_get_vals");
    let stores = Stores::new();
    let records = test_fixture::new_channel(&env, vals! {"name": "General"}).await.unwrap();
    let manager = FieldListManager::new(&stores, &records, &BusTarget::Subchannel(None))
        .await
        .unwrap();
    // the fields: a static attr, a filtered attr, a plain field name
    manager.attr("static", AttrValue::Static(v!(1)), None, false, false).await.unwrap();
    manager
        .attr(
            "filtered",
            AttrValue::Static(v!(2)),
            Some(Predicate::new(|_record| Box::pin(async { Ok(false) }))),
            false,
            false,
        )
        .await
        .unwrap();
    manager.attr("name", AttrValue::NoValue, None, false, false).await.unwrap();
    let result = get_val_by_field_by_store_by_record(&[manager], &records).await.unwrap();
    // the result is keyed by the singleton records
    for record in records.iter() {
        let by_store = result.get(&record).expect("the record is indexed");
        assert_eq!(by_store.len(), 1, "one store");
        let by_field = by_store.values().next().unwrap();
        // the field key of an attr is its object id
        let mut found_static = None;
        let mut found_filtered = None;
        let mut found_name = None;
        for (key, value) in by_field {
            match key {
                FieldValKey::Name(name) => {
                    assert_eq!(name, "name");
                    found_name = Some(value.clone());
                }
                FieldValKey::Attr(_) => {
                    if value == &v!(1) {
                        found_static = Some(value.clone());
                    } else {
                        found_filtered = Some(value.clone());
                    }
                }
            }
        }
        assert_eq!(found_static, Some(v!(1)));
        assert_eq!(found_filtered, Some(Value::Null), "the filtered attr reads None");
        assert_eq!(found_name, Some(v!("General")), "record[field]");
    }
}

/// A `_store_*_fields` method on the model is reachable through the manager
/// (`from_method` forward).
#[tokio::test]
async fn test_field_list_manager_from_method() {
    let mut registry_owned =
        odoo_orm::registry::Registry::init("stores_manager_from_method", Vec::new());
    let mut class = odoo_orm::model_class::ModelClass::new(
        "discuss.channel",
        odoo_orm::model_class::ModelMeta::new("discuss.channel"),
    );
    class.fields.insert("id".into(), odoo_orm::fields::FieldDef::id());
    class.methods.insert(
        "_bus_channels".into(),
        Arc::new(odoo_orm::model_class::MethodChain::from_methods(vec![Method::new(
            "_bus_channels",
            test_fixture::bus_channels_mock,
        )])),
    );
    class.methods.insert(
        "_bus_send".into(),
        Arc::new(odoo_orm::model_class::MethodChain::from_methods(vec![Method::new(
            "_bus_send",
            test_fixture::bus_send_mock,
        )])),
    );
    class.methods.insert(
        "_store_y_fields".into(),
        Arc::new(odoo_orm::model_class::MethodChain::from_methods(vec![Method::new(
            "_store_y_fields",
            |_recs, args, _kwargs, _cx| {
                let res = args.first().cloned().unwrap_or(Value::Null);
                Box::pin(async move {
                    let field_list = super::super::fields::FieldList::from_value(&res)
                        .ok_or_else(|| OdooError::internal("no field list"))?;
                    field_list
                        .attr("from_manager", AttrValue::Static(v!(7)), None, false, false)
                        .await?;
                    Ok(Ret::None)
                })
            },
        )])),
    );
    registry_owned.set_model("discuss.channel", Arc::new(class));
    let env = odoo_orm::environments::Environment::null_cursor(Arc::new(registry_owned));
    let stores = Stores::new();
    let records = test_fixture::channel(&env, 5);
    let manager =
        FieldListManager::new(&stores, &records, &BusTarget::Subchannel(None)).await.unwrap();
    manager.from_method("_store_y_fields", false, Object::new()).await.unwrap();
    let field_list = &manager.field_lists_of(&records)[0];
    let items = field_list.items_snapshot();
    assert_eq!(items.len(), 1);
    assert!(matches!(&items[0], FieldItem::Attr(attr) if attr.field_name.as_deref() == Some("from_manager")));
    // a foreign method name: the Python TypeError
    let error =
        manager.from_method("_unknown_fields", false, Object::new()).await.unwrap_err();
    assert!(error.to_string().contains("unexpected method name format"), "{error}");
}
