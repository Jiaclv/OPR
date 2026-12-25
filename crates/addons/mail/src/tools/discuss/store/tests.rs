//! Tests of the `Store` port: the add/delete/global values flows, the
//! aggregated result, the tokens and the version hooks.

use super::*;
use super::super::fields::{Attr, AttrValue, FieldFn, FieldItem, RecordData, StoreValue};
use super::super::shared::test_fixture;

/// The aggregated output of an empty store.
#[tokio::test]
async fn test_empty_store_result() {
    let store = Store::new(None, None, None, None).await.unwrap();
    let shared = Store::shared_of(&store);
    let result = Store::build_result(&shared, true).await.unwrap();
    assert_eq!(result, v!({}));
    // as_dict of an empty store is the empty dict (no version injected)
    let result = store.as_dict().await.unwrap();
    assert_eq!(result, v!({}));
}

/// `add` with a dict spec: enqueued, executed by `_build_result`, indexed by
/// the record id.
#[tokio::test]
async fn test_add_dict_and_build_result() {
    let env = test_fixture::fixture("store_add_dict");
    let store = Store::new(None, None, None, None).await.unwrap();
    let shared = Store::shared_of(&store);
    let records = test_fixture::channel(&env, 5);
    let added = Store::add_on(
        &shared,
        Some(&records),
        Fields::Dict(vals! {"name": "General", "active": true}),
        false,
        None,
        true,
    )
    .await
    .unwrap();
    // `store_enqueue` returned the store without executing it
    assert!(shared.lock_state().operation_queue.len() == 1);
    assert!(!Store::is_executing_operation_queue(&shared));
    let handle = Store::shared_of(&added).handle().unwrap();
    assert!(std::sync::Arc::ptr_eq(&handle, &store));
    let result = Store::build_result(&shared, true).await.unwrap();
    let records_out = result.get("discuss.channel").and_then(Value::as_slice).expect("records list");
    assert_eq!(records_out.len(), 1);
    let record = records_out[0].as_object().expect("record dict");
    assert_eq!(record.get("id"), Some(&v!(5)));
    assert_eq!(record.get("name"), Some(&v!("General")));
    assert_eq!(record.get("active"), Some(&v!(true)));
    // the queue ran and is empty now
    assert!(shared.lock_state().operation_queue.is_empty());
}

/// `_build_result` sorts the model names, the record keys and skips the empty
/// entries; the singletons take the unwrapped shape.
#[tokio::test]
async fn test_build_result_order_and_singletons() {
    let env = test_fixture::fixture("store_build_result");
    let store = Store::new(None, None, None, None).await.unwrap();
    let shared = Store::shared_of(&store);
    // global values go to the "Store" singleton, in a key order of their own
    Store::add_global_values_on(&shared, None, vals! {"z": 1, "a": 2}).await.unwrap();
    // two records; the second add has an empty field spec and adds nothing
    // (Python: `if field_list and field_list.records:` skips the empty list)
    let record = test_fixture::channel(&env, 7);
    Store::add_on(
        &shared,
        Some(&record),
        Fields::Dict(vals! {"name": "x"}),
        false,
        None,
        true,
    )
    .await
    .unwrap();
    let record = test_fixture::channel(&env, 3);
    Store::add_on(&shared, Some(&record), Fields::Dict(vals! {}), false, None, true).await
        .unwrap();
    let result = Store::build_result(&shared, true).await.unwrap();
    // "Store" sorts before "discuss.channel"
    let keys: Vec<&String> = result.as_object().expect("object").keys().collect();
    assert_eq!(keys, vec!["Store", "discuss.channel"]);
    let singleton = result.get("Store").and_then(Value::as_object).expect("singleton dict");
    let singleton_keys: Vec<&String> = singleton.keys().collect();
    assert_eq!(singleton_keys, vec!["a", "z"]);
    let records = result.get("discuss.channel").and_then(Value::as_slice).expect("records");
    assert_eq!(records.len(), 1, "the empty record is skipped");
    assert_eq!(records[0].get("id"), Some(&v!(7)));
}

/// `delete` marks the records with `_DELETE`, on the model itself or on
/// `mail.thread` with the (model, id) index.
#[tokio::test]
async fn test_delete_flags() {
    let env = test_fixture::fixture("store_delete");
    let store = Store::new(None, None, None, None).await.unwrap();
    let shared = Store::shared_of(&store);
    let records = test_fixture::channel(&env, 5);
    Store::delete_on(&shared, Some(&records), false).await.unwrap();
    let result = Store::build_result(&shared, true).await.unwrap();
    let record = result
        .get("discuss.channel")
        .and_then(Value::as_slice)
        .and_then(|records| records.first().cloned())
        .expect("the deleted record");
    assert_eq!(record.get("id"), Some(&v!(5)));
    assert_eq!(record.get("_DELETE"), Some(&v!(true)));
    // as_thread: the mail.thread index
    let store = Store::new(None, None, None, None).await.unwrap();
    let shared = Store::shared_of(&store);
    Store::delete_on(&shared, Some(&records), true).await.unwrap();
    let result = Store::build_result(&shared, true).await.unwrap();
    let record = result
        .get("mail.thread")
        .and_then(Value::as_slice)
        .and_then(|records| records.first().cloned())
        .expect("the deleted thread record");
    assert_eq!(record.get("id"), Some(&v!(5)));
    assert_eq!(record.get("model"), Some(&v!("discuss.channel")));
    assert_eq!(record.get("_DELETE"), Some(&v!(true)));
}

/// `resolve_data_request`: the `_resolve` payload under the "DataResponse"
/// model, keyed by the data id.
#[tokio::test]
async fn test_resolve_data_request() {
    let store = Store::new(None, None, None, None).await.unwrap();
    let shared = Store::shared_of(&store);
    // a falsy data id does nothing
    Store::resolve_data_request_on(&shared, None, Some(v!(0))).await.unwrap();
    assert!(shared.lock_state().data.is_empty());
    Store::resolve_data_request_on(&shared, Some(Fields::Dict(vals! {"name": "x"})), Some(v!(42)))
        .await
        .unwrap();
    let result = Store::build_result(&shared, true).await.unwrap();
    let record = result
        .get("DataResponse")
        .and_then(Value::as_slice)
        .and_then(|records| records.first().cloned())
        .expect("the resolved data");
    assert_eq!(record.get("id"), Some(&v!(42)));
    assert_eq!(record.get("_resolve"), Some(&v!(true)));
    assert_eq!(record.get("name"), Some(&v!("x")));
}

/// The `data_id` attribute: read and written (store_handler.py:48).
#[tokio::test]
async fn test_data_id_accessors() {
    let store = Store::new(None, None, None, None).await.unwrap();
    assert_eq!(store.data_id(), Value::Null);
    store.set_data_id(v!("abc"));
    assert_eq!(store.data_id(), v!("abc"));
    // the enqueue wrapper picks the store data_id up
    let shared = Store::shared_of(&store);
    Store::resolve_data_request_on(&shared, Some(Fields::Dict(vals! {})), None).await.unwrap();
    let result = Store::build_result(&shared, true).await.unwrap();
    let record = result
        .get("DataResponse")
        .and_then(Value::as_slice)
        .and_then(|records| records.first().cloned())
        .expect("the resolved data");
    assert_eq!(record.get("id"), Some(&v!("abc")));
}

/// `add_global_values` with a callable spec and the assert of the mixed
/// arguments.
#[tokio::test]
async fn test_add_global_values_callable() {
    let store = Store::new(None, None, None, None).await.unwrap();
    let shared = Store::shared_of(&store);
    // assert not field_fn or not values
    let error = Store::add_global_values_on(
        &shared,
        Some(Fields::Fn(FieldFn::new(|_res| Box::pin(async { Ok(()) })))),
        vals! {"a": 1},
    )
    .await
    .unwrap_err();
    assert!(error.to_string().contains("assert not field_fn"), "{error}");
    Store::add_global_values_on(
        &shared,
        Some(Fields::Fn(FieldFn::new(|res| {
            // the FieldFn future is 'static: the callable body is sync here
            let Ok(shared) = res.shared_handle() else { return Box::pin(async { Ok(()) }) };
            res.push_item_now(FieldItem::Attr(Attr::new(
                &shared,
                Some("from_fn".to_string()),
                AttrValue::Static(v!(1)),
                None,
                false,
            )));
            Box::pin(async { Ok(()) })
        }))),
        vals! {},
    )
    .await
    .unwrap();
    let result = Store::build_result(&shared, true).await.unwrap();
    let singleton = result.get("Store").and_then(Value::as_object).expect("singleton");
    assert_eq!(singleton.get("from_fn"), Some(&v!(1)));
}

/// `Store::new` with a bus channel sends the store through the bus and
/// creates the internal store for the discuss.channel channels.
#[tokio::test]
async fn test_store_new_sends_and_creates_internal() {
    test_fixture::bus_sent_clear();
    let env = test_fixture::fixture("store_new_bus");
    let channel = test_fixture::channel(&env, 5);
    let store = Store::new(Some(&channel), Some("root"), Some("mail.record/insert"), None)
        .await
        .unwrap();
    let sent = test_fixture::bus_sent();
    // two sends: this store's own, and the internal store's constructor send
    // (the Python `Store.__init__` always sends, the internal one included)
    assert_eq!(sent.len(), 2, "{sent:?}");
    let call = &sent[0];
    assert_eq!(call.idx(0), Some(&v!("mail.record/insert")));
    // the payload carries the store token, which reads back as this store
    let payload = call.idx(1).expect("payload");
    let token_store = Store::from_value(payload.get("store_data").expect("store_data")).unwrap();
    assert!(std::sync::Arc::ptr_eq(&token_store, &store));
    assert_eq!(call.idx(2), Some(&v!("root")));
    assert_eq!(sent[1].idx(2), Some(&v!("internal_users")));
    // a discuss.channel channel with a non-internal subchannel creates the
    // internal store
    let shared = Store::shared_of(&store);
    let internal = shared.internal_store().expect("internal store");
    let internal_shared = Store::shared_of(&internal);
    assert_eq!(internal_shared.target.subchannel.as_deref(), Some("internal_users"));
    // an "internal_users" subchannel does not
    let store = Store::new(Some(&channel), Some("internal_users"), None, None).await.unwrap();
    let shared = Store::shared_of(&store);
    assert!(shared.internal_store().is_none());
}

/// `Store::new` without a channel refuses the notification parameters.
#[tokio::test]
async fn test_store_new_refuses_notifications_without_channel() {
    let error = Store::new(None, None, Some("mail.record/insert"), None).await.unwrap_err();
    assert!(
        error.to_string().contains("Notification parameters only make sense"),
        "{error}"
    );
    let error = Store::new(None, None, None, Some(vals! {"a": 1})).await.unwrap_err();
    assert!(error.to_string().contains("Notification parameters only make sense"), "{error}");
    // an empty payload is falsy, like Python
    let store = Store::new(None, None, None, Some(Object::new())).await;
    assert!(store.is_ok());
}

/// `Store::to_value` / `Store::from_value`: the token round trip, and a
/// non-token value reads as `None`.
#[tokio::test]
async fn test_to_value_from_value() {
    let store = Store::new(None, None, None, None).await.unwrap();
    let token = Store::to_value(&store);
    let recovered = Store::from_value(&token).expect("the token carries the store");
    assert!(std::sync::Arc::ptr_eq(&recovered, &store));
    assert!(Store::from_value(&v!({"a": 1})).is_none());
    assert!(Store::from_value(&v!(1)).is_none());
    // the token value is the {"__odoo_token__": n} object shape
    assert!(odoo::tokens::is_token(&token));
}

/// `_deep_freeze`: the dict shapes are order-insensitive, the lists are not,
/// and the record/env identities compare.
#[tokio::test]
async fn test_deep_freeze_shapes() {
    let env = test_fixture::fixture("store_deep_freeze");
    let dict = v!({"a": 1, "b": 2});
    let reordered = v!({"b": 2, "a": 1});
    assert_eq!(deep_freeze_value(&dict), deep_freeze_value(&reordered));
    assert_ne!(deep_freeze_value(&v!([1, 2])), deep_freeze_value(&v!([2, 1])));
    assert_ne!(deep_freeze_value(&v!([1, 2])), deep_freeze_value(&v!((1, 2))));
    assert_eq!(deep_freeze_value(&v!((1, "x"))), deep_freeze_value(&v!((1, "x"))));
    // record identity: same ids, same env
    let records = test_fixture::channel(&env, 7);
    assert_eq!(frozen_records(&records), frozen_records(&records));
    assert_ne!(frozen_records(&records), frozen_records(&test_fixture::channel(&env, 8)));
    let other_env = test_fixture::fixture("store_deep_freeze_other");
    assert_ne!(
        frozen_records(&records),
        frozen_records(&records.with_env(other_env.clone()))
    );
    assert_eq!(frozen_env(records.env()), frozen_env(records.env()));
    assert_ne!(frozen_env(records.env()), frozen_env(&other_env));
}

/// `_get_record_index`: the identifying values, and the Python assert for a
/// missing id.
#[tokio::test]
async fn test_record_index() {
    let store = Store::new(None, None, None, None).await.unwrap();
    let shared = Store::shared_of(&store);
    // a plain model: ("id",)
    let mut data = RecordData::new();
    data.push("id", StoreValue::Value(v!(5)));
    let index = Store::record_index(&shared, "discuss.channel", &[data]).unwrap();
    assert_eq!(format!("{index:?}"), "StoreIndex([Int(5)])");
    // a thread model: ("model", "id")
    let mut data = RecordData::new();
    data.push("id", StoreValue::Value(v!(5)));
    data.push("model", StoreValue::Value(v!("discuss.channel")));
    let index = Store::record_index(&shared, "mail.thread", &[data]).unwrap();
    assert!(format!("{index:?}").contains("discuss.channel"), "{index:?}");
    // a missing id: the Python assert
    let data = RecordData::new();
    let error = Store::record_index(&shared, "discuss.channel", &[data]).unwrap_err();
    assert!(error.to_string().contains("missing id id in discuss.channel"), "{error}");
    // a singleton model: the empty index
    let index = Store::record_index(&shared, "Store", &[]).unwrap();
    assert_eq!(index, super::StoreIndex::empty());
}

/// `_add_values` converts the dates and datetimes to their server strings.
#[tokio::test]
async fn test_add_values_datetime_shapes() {
    use chrono::NaiveDate;
    let store = Store::new(None, None, None, None).await.unwrap();
    let shared = Store::shared_of(&store);
    let mut data = RecordData::new();
    data.push("id", StoreValue::Value(v!(3)));
    data.push("deadline", StoreValue::Value(Value::Datetime(
        NaiveDate::from_ymd_opt(2024, 1, 5).unwrap().and_hms_opt(10, 30, 0).unwrap(),
    )));
    data.push("date_start", StoreValue::Value(Value::Date(
        NaiveDate::from_ymd_opt(2024, 1, 5).unwrap(),
    )));
    data.push("plain", StoreValue::Value(v!("x")));
    let index = Store::record_index(&shared, "discuss.channel", &[data.clone()]).unwrap();
    add_values(&shared, data, "discuss.channel", &index).await.unwrap();
    let target = or_insert_data_entry(&shared, "discuss.channel", &index);
    assert_eq!(target.get("deadline"), Some(&v!("2024-01-05 10:30:00")));
    assert_eq!(target.get("date_start"), Some(&v!("2024-01-05")));
    assert_eq!(target.get("plain"), Some(&v!("x")));
}

/// `Store._get_fields_method`: only the `_store_*_fields` methods of known
/// recordsets pass.
#[tokio::test]
async fn test_get_fields_method() {
    let env = test_fixture::fixture("store_get_fields_method");
    let records = test_fixture::channel(&env, 1);
    assert!(Store::_get_fields_method(Some(&records), "_store_x_fields"));
    assert!(!Store::_get_fields_method(Some(&records), "store_x_fields"));
    assert!(!Store::_get_fields_method(Some(&records), "_store_x_field"));
    assert!(!Store::_get_fields_method(Some(&records), "_unknown_method"));
    assert!(!Store::_get_fields_method(None, "_store_x_fields"));
}

/// A field-list callable spec of `add`: the callable fills the field list.
#[tokio::test]
async fn test_add_with_callable_spec() {
    let env = test_fixture::fixture("store_add_callable");
    let store = Store::new(None, None, None, None).await.unwrap();
    let shared = Store::shared_of(&store);
    let records = test_fixture::channel(&env, 5);
    Store::add_on(
        &shared,
        Some(&records),
        Fields::Fn(FieldFn::new(|res| {
            // the FieldFn future is 'static: the callable body is sync here
            let Ok(shared) = res.shared_handle() else { return Box::pin(async { Ok(()) }) };
            res.push_item_now(FieldItem::Attr(Attr::new(
                &shared,
                Some("callable_key".to_string()),
                AttrValue::Static(v!("value")),
                None,
                false,
            )));
            Box::pin(async { Ok(()) })
        })),
        false,
        None,
        true,
    )
    .await
    .unwrap();
    let result = Store::build_result(&shared, true).await.unwrap();
    let record = result
        .get("discuss.channel")
        .and_then(Value::as_slice)
        .and_then(|records| records.first().cloned())
        .expect("the record");
    assert_eq!(record.get("callable_key"), Some(&v!("value")));
}

/// An unknown `_store_*`-looking method spec raises the Python TypeError.
#[tokio::test]
async fn test_add_unknown_method_spec() {
    let env = test_fixture::fixture("store_add_unknown_method");
    let store = Store::new(None, None, None, None).await.unwrap();
    let shared = Store::shared_of(&store);
    let records = test_fixture::channel(&env, 5);
    // the add is enqueued: the spec error surfaces when the queue runs
    Store::add_on(
        &shared,
        Some(&records),
        Fields::Method("_store_unknown_fields".to_string()),
        false,
        None,
        true,
    )
    .await
    .unwrap();
    let error = Store::build_result(&shared, true).await.unwrap_err();
    assert!(error.to_string().contains("unexpected fields format"), "{error}");
}
