//! Tests of the properties fields, ported from the docstrings and examples of
//! `odoo/orm/fields_properties.py`. The tests that would need the definition
//! record of a real database are not ported.

use super::*;
use crate::environments::Environment;
use crate::identifiers::Id;
use crate::model_class::{ModelClass, ModelMeta};
use crate::registry::Registry;
use std::sync::Arc;

fn setup() -> (Environment, Records, FieldDef, FieldDef) {
    let mut registry = Registry::init("test_db", Vec::new());
    let mut partner = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
    partner.fields.insert("id".into(), FieldDef::id());
    partner.fields.insert("properties".into(), FieldDef::properties("properties").definition("folder_id.definition"));
    partner.fields.insert("definition".into(), FieldDef::properties_definition("definition"));
    let mut folder = ModelClass::new("test.folder", ModelMeta::new("test.folder"));
    folder.fields.insert("id".into(), FieldDef::id());
    folder.fields.insert("definition".into(), FieldDef::properties_definition("definition"));
    registry.set_model("res.partner", Arc::new(partner));
    registry.set_model("test.folder", Arc::new(folder));
    let env = Environment::detached(Arc::new(registry));
    let class = env.registry().get_model("res.partner").unwrap();
    let recs = Records::new(env.clone(), class, Vec::<Id>::new());
    let class = env.registry().get_model("res.partner").unwrap();
    let properties = class.field("properties").unwrap().clone();
    let definition = class.field("definition").unwrap().clone();
    (env, recs, properties, definition)
}

#[test]
fn test_check_property_field_value_name() {
    // fields_properties.py:29
    check_property_field_value_name("3adf37f3258cfe40").unwrap();
    check_property_field_value_name("color_code").unwrap();
    check_property_field_value_name("Color_Code").unwrap();
    let err = check_property_field_value_name("color code").unwrap_err();
    assert!(err.to_string().contains("Wrong property field value name"), "{err}");
    let err = check_property_field_value_name("").unwrap_err();
    assert!(err.to_string().contains("Wrong property field value name"), "{err}");
    let err = check_property_field_value_name("a".repeat(513).as_str()).unwrap_err();
    assert!(err.to_string().contains("Wrong property field value name"), "{err}");
}

#[test]
fn test_definition_parts() {
    // the definition record and field derived from `definition`
    // (fields_properties.py:95)
    let (_, _, properties, _) = setup();
    assert_eq!(definition_record(&properties), Some("folder_id"));
    assert_eq!(definition_record_field(&properties), Some("definition"));
    let bare = FieldDef::properties("properties");
    assert_eq!(definition_parts(&bare), None);
}

#[test]
fn test_setup_definition_attrs_depends() {
    // a properties field with a definition depends on the definition record
    let mut field = FieldDef::properties("properties").definition("folder_id.definition");
    setup_definition_attrs(&mut field).unwrap();
    assert_eq!(field.depends, Some(vec!["folder_id".to_string()]));
    // a related field does not get the dependencies
    let mut field = FieldDef::properties("properties").definition("folder_id.definition").related("parent_id.properties");
    setup_definition_attrs(&mut field).unwrap();
    assert_eq!(field.depends, None);
}

#[test]
fn test_list_to_dict() {
    // the docstring example of `_list_to_dict` (fields_properties.py:567)
    let values_list = v!([
        v!({"name": "3adf37f3258cfe40", "string": "Color Code", "type": "char", "default": "blue", "value": "red"}),
        v!({"name": "aa34746a6851ee4e", "string": "Partner", "type": "many2one", "comodel": "test.partner", "value": 1337}),
        v!({"name": "bb34746a6851ee4e", "string": "Empty", "type": "char"}),
        v!({"name": "cc34746a6851ee4e", "string": "Zero", "type": "integer", "value": 0}),
        v!({"name": "dd34746a6851ee4e", "string": "False", "type": "char", "value": false}),
    ]);
    let dict = list_to_dict(values_list.as_slice().unwrap()).unwrap();
    assert_eq!(dict.get("3adf37f3258cfe40").unwrap(), &Value::from("red"));
    assert_eq!(dict.get("aa34746a6851ee4e").unwrap(), &Value::Int(1337));
    // no value: not stored
    assert!(!dict.contains_key("bb34746a6851ee4e"));
    // a zero integer is stored
    assert_eq!(dict.get("cc34746a6851ee4e").unwrap(), &Value::Int(0));
    // a falsy value is stored as False
    assert_eq!(dict.get("dd34746a6851ee4e").unwrap(), &Value::Bool(false));

    // wrong values are refused
    let bad = v!([v!({"name": "x", "type": "many2one", "comodel": "test.partner", "value": v!(["not", "ids"])})]);
    let err = list_to_dict(bad.as_slice().unwrap()).unwrap_err();
    assert!(err.to_string().contains("Wrong many2one value"), "{err}");
    let bad = v!([v!({"name": "x", "type": "many2many", "comodel": "test.partner", "value": 1})]);
    let err = list_to_dict(bad.as_slice().unwrap()).unwrap_err();
    assert!(err.to_string().contains("Wrong many2many value"), "{err}");
}

#[test]
fn test_dict_to_list() {
    // the inverse of `_list_to_dict`, merged with the definition of the
    // container (fields_properties.py:627)
    let definition = v!([
        v!({"name": "3adf37f3258cfe40", "string": "Color Code", "type": "char"}),
        v!({"name": "aa34746a6851ee4e", "string": "Partner", "type": "many2one", "comodel": "test.partner"}),
    ]);
    let values = vals! {"3adf37f3258cfe40": "red"};
    let list = dict_to_list(&values, definition.as_slice().unwrap()).unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].get("value"), Some(&Value::from("red")));
    // a property without value has no 'value' key
    assert!(!list[1].contains_key("value"));
    // a value not defined on the container is ignored
    let values = vals! {"unknown": "x"};
    let list = dict_to_list(&values, definition.as_slice().unwrap()).unwrap();
    assert!(!list[0].contains_key("value"));
    // a wrong definition is refused
    let err = dict_to_list(&vals! {"a": 1}, &[Value::from("x")]).unwrap_err();
    assert!(err.to_string().contains("Wrong properties value"), "{err}");
}

#[test]
fn test_remove_display_name() {
    // fields_properties.py:450
    let mut values = v!([
        v!({"name": "aa34746a6851ee4e", "type": "many2one", "value": v!([35, "Bob"])}),
        v!({"name": "bb34746a6851ee4e", "type": "many2many", "value": v!([v!([35, "Admin"]), v!([36, "Demo"])])}),
    ]);
    let items = values.as_array_mut().unwrap();
    remove_display_name(items, "value");
    assert_eq!(items[0].get("value"), Some(&Value::Int(35)));
    assert_eq!(items[1].get("value"), Some(&v!([35, 36])));
    // with the 'default' key for the definition fields
    let mut values = v!([v!({"name": "aa34746a6851ee4e", "type": "many2one", "default": v!([35, "Bob"])})]);
    let items = values.as_array_mut().unwrap();
    remove_display_name(items, "default");
    assert_eq!(items[0].get("default"), Some(&Value::Int(35)));
}

#[test]
fn test_add_missing_names_and_generate_property_name() {
    // fields_properties.py:483 and :489
    let name = generate_property_name();
    assert_eq!(name.len(), 16);
    assert!(name.chars().all(|c| c.is_ascii_hexdigit()));
    let mut values = v!([
        v!({"definition_changed": true}),
        v!({"definition_changed": true, "name": "known"}),
        v!({"name": "unchanged"}),
    ]);
    let items = values.as_array_mut().unwrap();
    add_missing_names(items);
    let generated = items[0].get("name").and_then(Value::as_str).unwrap();
    assert_eq!(generated.len(), 16);
    assert_eq!(items[1].get("name").and_then(Value::as_str), Some("known"));
    assert!(!items[2].get("name").unwrap().as_str().unwrap().is_empty());
}

#[test]
fn test_parse_json_types() {
    // fields_properties.py:501
    let mut registry = Registry::init("test_db", Vec::new());
    let mut partner = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
    partner.fields.insert("id".into(), FieldDef::id());
    registry.set_model("res.partner", Arc::new(partner));
    let env = Environment::detached(Arc::new(registry));
    let mut res_ids: IndexMap<String, HashSet<i64>> = IndexMap::new();
    let mut partner_ids = HashSet::new();
    partner_ids.insert(35i64);
    res_ids.insert("res.partner".to_string(), partner_ids);

    let mut values = v!([
        v!({"name": "bool", "type": "boolean", "value": 0}),
        v!({"name": "char", "type": "char", "value": 42}),
        v!({"name": "sel", "type": "selection", "selection": v!([v!(["a", "A"]), v!(["b", "B"])]), "value": "c"}),
        v!({"name": "sel_ok", "type": "selection", "selection": v!([v!(["a", "A"])]), "value": "a"}),
        v!({"name": "tags", "type": "tags", "tags": v!([v!(["x", "X", 0])]), "value": v!(["x", "y"])}),
        v!({"name": "m2o", "type": "many2one", "comodel": "res.partner", "value": 35}),
        v!({"name": "m2o_gone", "type": "many2one", "comodel": "res.partner", "value": 99}),
        v!({"name": "m2m", "type": "many2many", "comodel": "res.partner", "value": v!([35, 99, 35])}),
        v!({"name": "html_bad", "type": "html", "value": "<p>x</p>"}),
        v!({"name": "html_ok_html", "type": "html", "value": "<p>x</p>"}),
    ]);
    let items = values.as_array_mut().unwrap();
    parse_json_types(items, &env, &res_ids).unwrap();
    // a zero boolean is False (fields_properties.py:522)
    assert_eq!(items[0].get("value"), Some(&Value::Bool(false)));
    // a non-string char/text is False
    assert_eq!(items[1].get("value"), Some(&Value::Bool(false)));
    // a removed selection option is False
    assert_eq!(items[2].get("value"), Some(&Value::Bool(false)));
    assert_eq!(items[3].get("value"), Some(&Value::from("a")));
    // undefined tags are removed
    assert_eq!(items[4].get("value"), Some(&v!(["x"])));
    // an existing comodel record is kept, a missing one is False
    assert_eq!(items[5].get("value"), Some(&Value::Int(35)));
    assert_eq!(items[6].get("value"), Some(&Value::Bool(false)));
    // many2many: deduplicated and filtered on existing records
    assert_eq!(items[7].get("value"), Some(&v!([35])));
    // an html property without the `_html` suffix is False
    assert_eq!(items[8].get("value"), Some(&Value::Bool(false)));
    assert_eq!(items[9].get("value"), Some(&Value::from("<p>x</p>")));

    // an unknown type is refused (fields_properties.py:516)
    let mut values = v!([v!({"name": "x", "type": "phone", "value": "1"})]);
    let items = values.as_array_mut().unwrap();
    let err = parse_json_types(items, &env, &res_ids).unwrap_err();
    assert!(err.to_string().contains("Wrong property type"), "{err}");
}

#[test]
fn test_validate_properties_definition() {
    // fields_properties.py:1174
    let (_, _, _, definition_field) = setup();
    let env_of = |name: &str, class: ModelClass| {
        let mut registry = Registry::init("test_db", Vec::new());
        registry.set_model(name, Arc::new(class));
        Environment::detached(Arc::new(registry))
    };

    // a valid definition
    let mut valid = v!([
        v!({"name": "3adf37f3258cfe40", "string": "Color Code", "type": "char", "default": "blue"}),
        v!({"name": "aa34746a6851ee4e", "string": "Partner", "type": "many2one", "comodel": "res.partner"}),
        v!({"name": "notes_html_html", "string": "Notes", "type": "html"}),
        v!({"name": "bb34746a6851ee4e", "string": "Sel", "type": "selection", "selection": v!([v!(["a", "A"]), v!(["b", "B"])])}),
        v!({"name": "cc34746a6851ee4e", "string": "Tags", "type": "tags", "tags": v!([v!(["x", "X", 0])])}),
    ]);
    let mut partner = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
    partner.fields.insert("id".into(), FieldDef::id());
    let env = env_of("res.partner", partner);
    let mut items = valid.as_array_mut().unwrap().to_vec();
    validate_properties_definition(&definition_field, &mut items, &env).unwrap();

    // an unknown key is refused
    let mut bad = v!([v!({"name": "a", "type": "char", "nope": 1})]);
    let mut items = bad.as_array_mut().unwrap().to_vec();
    let err = validate_properties_definition(&definition_field, &mut items, &env).unwrap_err();
    assert!(err.to_string().contains("not allowed"), "{err}");
    // a missing required key is refused
    let mut bad = v!([v!({"name": "a"})]);
    let mut items = bad.as_array_mut().unwrap().to_vec();
    let err = validate_properties_definition(&definition_field, &mut items, &env).unwrap_err();
    assert!(err.to_string().contains("missing"), "{err}");
    // a duplicated name is refused
    let mut bad = v!([v!({"name": "a", "type": "char"}), v!({"name": "a", "type": "char"})]);
    let mut items = bad.as_array_mut().unwrap().to_vec();
    let err = validate_properties_definition(&definition_field, &mut items, &env).unwrap_err();
    assert!(err.to_string().contains("duplicated"), "{err}");
    // an invalid property name is refused
    let mut bad = v!([v!({"name": "a b", "type": "char"})]);
    let mut items = bad.as_array_mut().unwrap().to_vec();
    let err = validate_properties_definition(&definition_field, &mut items, &env).unwrap_err();
    assert!(err.to_string().contains("Wrong property field value name"), "{err}");
    // html suffix rules
    let mut bad = v!([v!({"name": "html", "type": "html"})]);
    let mut items = bad.as_array_mut().unwrap().to_vec();
    let err = validate_properties_definition(&definition_field, &mut items, &env).unwrap_err();
    assert!(err.to_string().contains("end with `_html`"), "{err}");
    let mut bad = v!([v!({"name": "x_html", "type": "char"})]);
    let mut items = bad.as_array_mut().unwrap().to_vec();
    let err = validate_properties_definition(&definition_field, &mut items, &env).unwrap_err();
    assert!(err.to_string().contains("Only HTML properties"), "{err}");
    // an unknown type is refused
    let mut bad = v!([v!({"name": "a", "type": "phone"})]);
    let mut items = bad.as_array_mut().unwrap().to_vec();
    let err = validate_properties_definition(&definition_field, &mut items, &env).unwrap_err();
    assert!(err.to_string().contains("Wrong property type"), "{err}");
    // a parameter of another type is refused
    let mut bad = v!([v!({"name": "a", "type": "char", "comodel": "res.partner"})]);
    let mut items = bad.as_array_mut().unwrap().to_vec();
    let err = validate_properties_definition(&definition_field, &mut items, &env).unwrap_err();
    assert!(err.to_string().contains("Invalid property parameter"), "{err}");
    // an unknown comodel is refused
    let mut bad = v!([v!({"name": "a", "type": "many2one", "comodel": "no.model"})]);
    let mut items = bad.as_array_mut().unwrap().to_vec();
    let err = validate_properties_definition(&definition_field, &mut items, &env).unwrap_err();
    assert!(err.to_string().contains("Invalid model name"), "{err}");
    // duplicated selection options are refused
    let mut bad = v!([v!({"name": "a", "type": "selection", "selection": v!([v!(["a", "A"]), v!(["a", "A2"])])})]);
    let mut items = bad.as_array_mut().unwrap().to_vec();
    let err = validate_properties_definition(&definition_field, &mut items, &env).unwrap_err();
    assert!(err.to_string().contains("duplicated"), "{err}");
    // duplicated tags are refused
    let mut bad = v!([v!({"name": "a", "type": "tags", "tags": v!([v!(["x", "X", 0]), v!(["x", "X2", 1])])})]);
    let mut items = bad.as_array_mut().unwrap().to_vec();
    let err = validate_properties_definition(&definition_field, &mut items, &env).unwrap_err();
    assert!(err.to_string().contains("duplicated"), "{err}");
    // a wrong tags definition is refused
    let mut bad = v!([v!({"name": "a", "type": "tags", "tags": v!([v!(["x", "X"])])})]);
    let mut items = bad.as_array_mut().unwrap().to_vec();
    let err = validate_properties_definition(&definition_field, &mut items, &env).unwrap_err();
    assert!(err.to_string().contains("Wrong tags definition"), "{err}");
    // an html default is sanitized
    let mut bad = v!([v!({"name": "notes_html_html", "type": "html", "default": "<p onclick=\"x()\">hi</p>"})]);
    let mut items = bad.as_array_mut().unwrap().to_vec();
    validate_properties_definition(&definition_field, &mut items, &env).unwrap();
    let default = items[0].get("default").and_then(Value::as_str).unwrap();
    assert!(!default.contains("onclick"), "{default}");
}

#[test]
fn test_set_properties_visibility() {
    // fields_properties.py:1010
    let definition = v!([
        v!({"name": "sep", "type": "separator", "string": "Group"}),
        v!({"name": "a", "type": "char"}),
        v!({"name": "b", "type": "char", "hidden": true}),
    ]);
    // hide a property
    let result = set_properties_visibility(definition.as_slice().unwrap(), &Value::from("a"), true);
    let a = result.iter().find(|prop| prop.get("name") == Some(&Value::from("a"))).unwrap();
    assert_eq!(a.get("hidden"), Some(&Value::Bool(true)));
    // the separator is hidden when all the properties of the group are hidden
    let result = set_properties_visibility(definition.as_slice().unwrap(), &v!(["a", "b"]), true);
    let sep = result.iter().find(|prop| prop.get("type") == Some(&Value::from("separator"))).unwrap();
    assert_eq!(sep.get("hidden"), Some(&Value::Bool(true)));
    // show a property
    let result = set_properties_visibility(definition.as_slice().unwrap(), &Value::from("b"), false);
    let b = result.iter().find(|prop| prop.get("name") == Some(&Value::from("b"))).unwrap();
    assert_eq!(b.get("hidden"), None);
    // an empty definition is returned as is
    assert!(set_properties_visibility(&[], &Value::from("a"), true).is_empty());
}

#[tokio::test]
async fn test_definition_convert_to_record() {
    // fields_properties.py:1112
    let (_env, recs, _, definition_field) = setup();
    // a definition with a missing required key is skipped, an empty selection
    // becomes an empty array
    let value = v!([
        v!({"name": "a", "type": "char"}),
        v!({"string": "no name", "type": "char"}),
        v!({"name": "sel", "type": "selection"}),
        v!({"name": "tags", "type": "tags"}),
        v!({"name": "m2o", "type": "many2one", "comodel": "no.model", "domain": "[['x', '=', 1]]"}),
    ]);
    let result = definition_convert_to_record(&definition_field, &value, &recs).await.unwrap();
    let items = result.as_slice().unwrap();
    // the definition without name is dropped
    assert_eq!(items.len(), 4);
    // empty selection/tags get at least an empty array
    assert_eq!(items[1].get("selection"), Some(&v!([])));
    assert_eq!(items[2].get("tags"), Some(&v!([])));
    // an unknown comodel becomes False, the domain is dropped
    assert_eq!(items[3].get("comodel"), Some(&Value::Bool(false)));
    assert!(!items[3].contains_key("domain"));
    // an empty value gives an empty list
    let result = definition_convert_to_record(&definition_field, &null, &recs).await.unwrap();
    assert_eq!(result, v!([]));
}

#[tokio::test]
async fn test_definition_convert_to_read_write_export() {
    let (_, recs, _, definition_field) = setup();
    // convert_to_read: falsy values are returned as is; display names are
    // added for the relational defaults
    let value = v!([v!({"name": "m2o", "type": "many2one", "comodel": "res.partner", "default": 1})]);
    let result = definition_convert_to_read(&definition_field, &value, &recs, false).await.unwrap();
    assert_eq!(result, value);
    // display names need res.partner reads (the recordset layer)
    assert_eq!(definition_convert_to_read(&definition_field, &null, &recs, true).await.unwrap(), null);
    // convert_to_write is the identity
    assert_eq!(definition_convert_to_write(&definition_field, &value).unwrap(), value);
    // convert_to_export: the JSON (fields_properties.py:1170)
    let exported = definition_convert_to_export(&definition_field, &value, &recs).unwrap();
    assert!(exported.as_str().unwrap().contains("\"name\":\"m2o\"") || exported.as_str().unwrap().contains("\"name\": \"m2o\""));
    assert_eq!(definition_convert_to_export(&definition_field, &null, &recs).unwrap(), Value::from(""));
}

#[tokio::test]
async fn test_properties_convert_to_cache() {
    // fields_properties.py:135
    let (_env, recs, properties, _) = setup();
    // falsy → None
    assert_eq!(properties_convert_to_cache(&properties, &null, &recs, true).unwrap(), null);
    // a dict is kept (a copy)
    let value = vals! {"3adf37f3258cfe40": "red", "aa34746a6851ee4e": 1337};
    let cache = properties_convert_to_cache(&properties, &Value::Object(value.clone()), &recs, true).unwrap();
    assert_eq!(cache.get("3adf37f3258cfe40"), Some(&Value::from("red")));
    // a JSON string is parsed
    let cache = properties_convert_to_cache(&properties, &Value::from("{\"a\": 1}"), &recs, true).unwrap();
    assert_eq!(cache.get("a"), Some(&Value::Int(1)));
    // a JSON string that is not a dict is refused
    let err = properties_convert_to_cache(&properties, &Value::from("[1]"), &recs, true).unwrap_err();
    assert!(err.to_string().contains("Wrong property value"), "{err}");
    // a list of definitions is converted to a dict
    let value = v!([v!({"name": "3adf37f3258cfe40", "type": "char", "value": "red"})]);
    let cache = properties_convert_to_cache(&properties, &value, &recs, true).unwrap();
    assert_eq!(cache.get("3adf37f3258cfe40"), Some(&Value::from("red")));
    // an `_html` property is sanitized (fields_properties.py:162)
    let value = vals! {"notes_html": "<p onclick=\"evil()\">hi</p>"};
    let cache = properties_convert_to_cache(&properties, &Value::Object(value), &recs, true).unwrap();
    let sanitized = cache.get("notes_html").and_then(Value::as_str).unwrap();
    assert!(!sanitized.contains("onclick"), "{sanitized}");
    // a wrong type is refused
    let err = properties_convert_to_cache(&properties, &Value::Int(1), &recs, true).unwrap_err();
    assert!(err.to_string().contains("Wrong property type"), "{err}");
}

#[tokio::test]
async fn test_properties_convert_to_export() {
    // fields_properties.py:236
    let (_, recs, properties, _) = setup();
    let value = vals! {"a": 1};
    let exported = convert_to_export(&properties, &Value::Object(value.clone()), &recs).await.unwrap();
    assert!(exported.as_object().is_some());
    // a falsy value gives ''
    assert_eq!(convert_to_export(&properties, &null, &recs).await.unwrap(), Value::from(""));
}

#[tokio::test]
async fn test_convert_to_column_json() {
    // the column format is the JSON of the cache format
    // (fields_properties.py:128)
    let (_, recs, properties, _) = setup();
    assert_eq!(convert_to_column(&properties, &null, &recs, true).await.unwrap(), null);
    let value = vals! {"a": 1};
    let column = convert_to_column(&properties, &Value::Object(value.clone()), &recs, true).await.unwrap();
    let parsed = json_loads(column.as_str().unwrap()).unwrap();
    assert_eq!(parsed.get("a"), Some(&Value::Int(1)));
}

#[tokio::test]
async fn test_property_wrapper() {
    // the Property mapping (fields_properties.py:907)
    let (_env, recs, properties, _) = setup();
    // an empty record gives False
    let property = properties_new(properties.clone(), Object::new(), recs.clone());
    assert_eq!(property.get("anything").await.unwrap(), Value::Bool(false));
    assert!(property.is_empty());
}

#[test]
fn test_sql_with_property() {
    // SQLWithProperty (fields_properties.py:896)
    let sql = SQL::new("(x)").unwrap();
    let with_property = SQLWithProperty::new(
        sql.clone(),
        Arc::new(|sql: &SQL, name: &str| SQL::format("%s -> %s", [SqlArg::Sql(sql.clone()), SqlArg::Value(Value::from(name))])),
    );
    let resolved = with_property.get("color").unwrap();
    // a `Value` argument becomes a `%s` placeholder with the parameter bound
    // at execution (odoo_tools::sql)
    let (code, params) = resolved.into_parts();
    assert_eq!(code, "(x) -> %s");
    assert_eq!(params, vec![Value::from("color")]);
    assert_eq!(with_property.sql().sql_tuple().0, "(x)");
}

#[test]
fn test_property_to_sql_raw() {
    // fields_properties.py:682
    let field_sql = SQL::identifier("t").unwrap();
    let result = property_to_sql_raw(&field_sql, "color").unwrap();
    let (code, params) = result.into_parts();
    assert_eq!(code, "(\"t\" -> %s)");
    assert_eq!(params, vec![Value::from("color")]);
    let err = property_to_sql_raw(&field_sql, "not a name!").unwrap_err();
    assert!(err.to_string().contains("Wrong property field value name"), "{err}");
}

