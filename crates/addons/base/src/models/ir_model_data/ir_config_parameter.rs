//! Port of `odoo/addons/base/models/ir_config_parameter.py` (unit
//! base-ir-model-data): per-database storage of configuration key-value pairs.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use odoo::prelude::*;
use odoo::config::config;
use odoo_orm::cache::OrmCache;
use odoo_orm::decorators::OrmcacheSpec;
use odoo_orm::fields::FieldDef;
use odoo_orm::model_class::SqlConstraint;
use odoo_orm::prelude::*;

/// The logger of the Python file
/// (`_logger = logging.getLogger(__name__)`,
/// `odoo.addons.base.models.ir_config_parameter`).
macro_rules! log_warn {
    ($($arg:tt)*) => { log::warn!(target: "odoo.addons.base.models.ir_config_parameter", $($arg)*) };
}

/// The parameters initialized when the database is created
/// (`_default_parameters`, ir_config_parameter.py:23): each entry computes the
/// value to store (the Python lambdas).
static DEFAULT_PARAMETERS: LazyLock<BTreeMap<&'static str, fn() -> Value>> = LazyLock::new(|| {
    BTreeMap::from([
        ("database.secret", (|| Value::from(new_uuid4())) as fn() -> Value),
        // Python `str(uuid.uuid1())`: uuid1 embeds the host MAC address; the
        // port falls back on a random multicast node id, like Python's
        // `uuid.getnode()` does when it cannot find one.
        ("database.uuid", (|| Value::from(new_uuid1())) as fn() -> Value),
        ("database.create_date", (|| Value::from(odoo_orm::fields_temporal::datetime_now())) as fn() -> Value),
        (
            "web.base.url",
            (|| Value::from(format!("http://localhost:{}", config().get("http_port")))) as fn() -> Value,
        ),
        ("base.login_cooldown_after", (|| v!(10)) as fn() -> Value),
        ("base.login_cooldown_duration", (|| v!(60)) as fn() -> Value),
    ])
});

/// `str(uuid.uuid4())`.
fn new_uuid4() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// `str(uuid.uuid1())` with the random-node fallback of `uuid.getnode()`.
fn new_uuid1() -> String {
    use rand::Rng;
    let mut node = [0u8; 6];
    node.copy_from_slice(&rand::rng().random::<u64>().to_be_bytes()[2..]);
    node[0] |= 0x01; // the multicast bit marks a random node id
    uuid::Uuid::now_v1(&node).to_string()
}

/// Python's `INVALID_VALUE` sentinel (ir_config_parameter.py:18): `_get`
/// returns it when the stored value cannot be converted. The port encodes the
/// lookup result of `_get` as a tagged triple
/// `["none" | "invalid" | "value", value, id]` -- `None` (no record, or a
/// record whose value is null) and the sentinel cannot travel as `Value`s:
/// - `["none", null, null]` -- no record (`None, None`);
/// - `["none", null, id]` -- the value is null in database (`None, id`);
/// - `["invalid", null, id]` -- the sentinel (`INVALID_VALUE, id`);
/// - `["value", value, id]` -- the converted value (`value, id`).
mod lookup {
    use odoo::prelude::*;

    /// The id as a `Value` (null when there is no record).
    pub fn id_value(id: Option<i64>) -> Value {
        id.map(|id| v!(id)).unwrap_or(null)
    }

    /// The decoded result of `_get`.
    #[derive(Debug, Clone, PartialEq)]
    pub enum ConfigLookup {
        /// No record (`None, None`).
        Missing,
        /// The value is null in database (`None, id`).
        NullValue(Option<i64>),
        /// `INVALID_VALUE, id` -- the stored value failed the conversion.
        Invalid(Option<i64>),
        /// `value, id`.
        Value(Value, Option<i64>),
    }

    impl ConfigLookup {
        /// The id of the record (`id_`), `None` when there is none.
        pub fn id(&self) -> Option<i64> {
            match self {
                ConfigLookup::Missing => None,
                ConfigLookup::NullValue(id) | ConfigLookup::Invalid(id) | ConfigLookup::Value(_, id) => *id,
            }
        }

        /// The converted value, when the state carries one.
        pub fn value(&self) -> Option<&Value> {
            match self {
                ConfigLookup::Value(value, _) => Some(value),
                _ => None,
            }
        }
    }

    /// Decode the tagged triple `_get` returns (see the module docs).
    pub fn decode(triple: &Value) -> OdooResult<ConfigLookup> {
        let items = triple
            .as_slice()
            .ok_or_else(|| OdooError::internal("_get did not return a tagged triple"))?;
        let kind = items.first().and_then(Value::as_str).unwrap_or_default();
        let id = items.get(2).and_then(Value::to_i64);
        match kind {
            "none" => Ok(match id {
                None => ConfigLookup::Missing,
                Some(id) => ConfigLookup::NullValue(Some(id)),
            }),
            "invalid" => Ok(ConfigLookup::Invalid(id)),
            "value" => Ok(ConfigLookup::Value(items.get(1).cloned().unwrap_or(null), id)),
            other => Err(OdooError::internal(format!("unknown _get result tag {other:?}"))),
        }
    }

    /// Encode the tagged triple `_get` returns (see the module docs).
    pub fn encode(lookup: ConfigLookup) -> Value {
        match lookup {
            ConfigLookup::Missing => v!(["none", null, null]),
            ConfigLookup::NullValue(id) => v!(["none", null, id_value(id)]),
            ConfigLookup::Invalid(id) => v!(["invalid", null, id_value(id)]),
            ConfigLookup::Value(value, id) => v!(["value", value, id_value(id)]),
        }
    }
}

/// `class IrConfig_Parameter(models.Model)` (ir_config_parameter.py:33).
pub struct IrConfigParameter;

impl ModelDef for IrConfigParameter {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("ir.config_parameter")
            .description("System Parameter")
            .rec_name("key")
            .order("key")
            .allow_sudo_commands(false) // `_allow_sudo_commands = False`
            // `_key_uniq = models.Constraint('unique (key)', 'Key must be unique.')`
            .sql_constraint(SqlConstraint::new("key_uniq", "unique (key)", "Key must be unique."))
        // `_clear_cache_name = 'stable'` has no declaration slot on
        // `ModelMeta` yet -- see the status file.
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("key").required(true),
            FieldDef::text("value").help(
                "Stringified Python variable value. Supported types: str, bool, int, float. Blank means undefined.",
            ),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("init", init),
            Method::new("set_bool", set_bool).model(),
            Method::new("set_int", set_int).model(),
            Method::new("set_float", set_float).model(),
            Method::new("set_str", set_str).model(),
            Method::new("_set", _set),
            Method::new("get_bool", get_bool).model(),
            Method::new("get_int", get_int).model(),
            Method::new("get_float", get_float).model(),
            Method::new("get_str", get_str).model(),
            Method::new("_get", _get).ormcache("stable", &["key", "type_"]),
            Method::new("_convert", _convert),
            Method::new("write", write),
            Method::new("unlink_default_parameters", unlink_default_parameters).ondelete(false),
        ]
    }
}

/// The ormcache object of `_get`
/// (`@api.ormcache('key', 'type_', cache='stable')`, ir_config_parameter.py:131)
/// -- Python reaches it as `self._get.__cache__`.
fn _get_cache() -> OrmCache {
    OrmCache::new(
        OrmcacheSpec { cache_name: "stable".to_string(), keys: vec!["key".to_string(), "type_".to_string()] },
        "_get",
        _get,
    )
}

/// `self._get(key, type_)` through its ormcache wrapper, decoded (the Python
/// call returns the cached `(value, id)` pair).
async fn get_cached(recs: &Records, key: &str, type_: &str) -> OdooResult<lookup::ConfigLookup> {
    let ret = _get_cache().lookup(recs, &[v!(key), v!(type_)], &Object::new()).await?;
    let Ret::Value(triple) = ret else {
        return Err(OdooError::internal("_get did not return a tagged triple"));
    };
    lookup::decode(&triple)
}

odoo_orm::method! {
    /// `init(force=False)` (ir_config_parameter.py:51): initializes the
    /// parameters listed in _default_parameters. It overrides existing
    /// parameters if force is ``True``. (`@mute_logger(...)` is logging
    /// machinery -- dropped in the port.)
    async fn init(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let force: bool = p.get("force", false)?;
        p.done()?;
        // avoid prefetching during module installation, as the res_users table
        // may not have all prescribed columns
        let recs = recs.with_context(vals! {"prefetch_fields": false});
        for (key, func) in DEFAULT_PARAMETERS.iter() {
            // force=True skips search and always performs the 'if' body (because ids=False)
            let params = recs.sudo(true).search(&v!([v!(["key", "=", *key])]), 0, None, None).await?;
            if force || params.is_empty() {
                // use set_str as a hack for all types
                let value = func();
                params.call("set_str", &[v!(*key), v!(value.to_string())], &Object::new()).await?;
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `set_bool(key, value)` (ir_config_parameter.py:66, `@api.model`).
    async fn set_bool(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let key: String = p.get("key", String::new())?;
        let value: Option<Value> = p.opt("value")?;
        p.done()?;
        let converted = value.map(|value| Value::from(value.is_truthy()));
        let value = converted.unwrap_or(null);
        recs.call("_set", &[v!(key.as_str()), value, v!("bool")], &Object::new()).await
    }
}

odoo_orm::method! {
    /// `set_int(key, value)` (ir_config_parameter.py:70, `@api.model`).
    async fn set_int(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let key: String = p.get("key", String::new())?;
        let value: Option<Value> = p.opt("value")?;
        p.done()?;
        // Python: `None if value is None or value is False else int(value)`
        let converted = match value {
            None | Some(Value::Bool(false)) => null,
            Some(value) => v!(value.to_i64().ok_or_else(|| {
                OdooError::internal(format!("invalid literal for int() with base 10: {value}"))
            })?),
        };
        recs.call("_set", &[v!(key.as_str()), converted, v!("int")], &Object::new()).await
    }
}

odoo_orm::method! {
    /// `set_float(key, value)` (ir_config_parameter.py:74, `@api.model`).
    async fn set_float(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let key: String = p.get("key", String::new())?;
        let value: Option<Value> = p.opt("value")?;
        p.done()?;
        let converted = match value {
            None | Some(Value::Bool(false)) => null,
            Some(value) => v!(value.to_f64().ok_or_else(|| {
                OdooError::internal(format!("could not convert {value} to float"))
            })?),
        };
        recs.call("_set", &[v!(key.as_str()), converted, v!("float")], &Object::new()).await
    }
}

odoo_orm::method! {
    /// `set_str(key, value)` (ir_config_parameter.py:78, `@api.model`).
    async fn set_str(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let key: String = p.get("key", String::new())?;
        let value: Option<Value> = p.opt("value")?;
        p.done()?;
        let converted = match value {
            None | Some(Value::Bool(false)) => null,
            Some(value) => v!(value.to_string()),
        };
        recs.call("_set", &[v!(key.as_str()), converted, v!("str")], &Object::new()).await
    }
}

odoo_orm::method! {
    /// `_set(key, value, type_)` (ir_config_parameter.py:81).
    async fn _set(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let key: String = p.get("key", String::new())?;
        let value: Option<Value> = p.opt("value")?;
        let type_: String = p.get("type_", "str".to_string())?;
        p.done()?;
        set_(recs, &key, value, &type_).await
    }
}

/// The body of `_set(key, value, type_)` (ir_config_parameter.py:81): set the
/// given parameter to the given value, and return the parameter's old value.
async fn set_(recs: &Records, key: &str, value: Option<Value>, type_: &str) -> OdooResult<Ret> {
    let old = get_cached(recs, key, type_).await?;
    let value_ = match &value {
        None => v!(false),
        Some(value) => v!(value.to_string()),
    };
    match &old {
        lookup::ConfigLookup::Missing => {
            recs.create(vec![vals! {"key": key, "value": value_}]).await?;
        }
        _ if old_value_changed(&old, &value) => {
            let id = old.id().unwrap_or(0);
            recs.browse(id).write(vals! {"value": value_}).await?;
        }
        _ => {}
    }
    match old {
        lookup::ConfigLookup::Value(value, _) => Ok(Ret::Value(value)),
        // Python returns the INVALID_VALUE sentinel, which cannot travel as a
        // Value (see the status file, Deviations).
        lookup::ConfigLookup::Invalid(_) => Ok(Ret::Value(null)),
        // `old_value is None`: the type's zero
        lookup::ConfigLookup::NullValue(_) | lookup::ConfigLookup::Missing => Ok(Ret::Value(match type_ {
            "bool" => v!(false),
            "int" | "float" => v!(0),
            _ => v!(""),
        })),
    }
}

/// `old_value != value` (ir_config_parameter.py:89): the sentinel and `None`
/// are never equal to a set value; two values compare with Python's `!=`.
fn old_value_changed(old: &lookup::ConfigLookup, value: &Option<Value>) -> bool {
    match (old, value) {
        (lookup::ConfigLookup::Value(old_value, _), Some(new_value)) => !old_value.py_eq(new_value),
        (lookup::ConfigLookup::Invalid(_), _) => true,
        (_, Some(_)) => true,
        (_, None) => false,
    }
}

odoo_orm::method! {
    /// `get_bool[T](key, default=False)` (ir_config_parameter.py:100,
    /// `@api.model`).
    async fn get_bool(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let key: String = p.get("key", String::new())?;
        let default: Value = p.get("default", v!(false))?;
        p.done()?;
        recs.browse(()).check_access("read").await?;
        let old = get_cached(recs, &key, "bool").await?;
        Ok(Ret::Value(old.value().cloned().unwrap_or(default)))
    }
}

odoo_orm::method! {
    /// `get_int[T](key, default=0)` (ir_config_parameter.py:108, `@api.model`).
    async fn get_int(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let key: String = p.get("key", String::new())?;
        let default: Value = p.get("default", v!(0))?;
        p.done()?;
        recs.browse(()).check_access("read").await?;
        let old = get_cached(recs, &key, "int").await?;
        Ok(Ret::Value(old.value().cloned().unwrap_or(default)))
    }
}

odoo_orm::method! {
    /// `get_float[T](key, default=0.0)` (ir_config_parameter.py:116,
    /// `@api.model`).
    async fn get_float(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let key: String = p.get("key", String::new())?;
        let default: Value = p.get("default", v!(0.0))?;
        p.done()?;
        recs.browse(()).check_access("read").await?;
        let old = get_cached(recs, &key, "float").await?;
        Ok(Ret::Value(old.value().cloned().unwrap_or(default)))
    }
}

odoo_orm::method! {
    /// `get_str[T](key, default='')` (ir_config_parameter.py:124, `@api.model`).
    async fn get_str(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let key: String = p.get("key", String::new())?;
        let default: Value = p.get("default", v!(""))?;
        p.done()?;
        recs.browse(()).check_access("read").await?;
        let old = get_cached(recs, &key, "str").await?;
        Ok(Ret::Value(old.value().cloned().unwrap_or(default)))
    }
}

odoo_orm::method! {
    /// `_get(key, type_='str')` (ir_config_parameter.py:132,
    /// `@api.ormcache('key', 'type_', cache='stable')`): return a pair
    /// ``(value, id)`` with the value of the config parameter (or
    /// ``INVALID_VALUE`` if invalid) and the id of the corresponding record
    /// (or ``None`` if nonexistent). The pair travels as the tagged triple of
    /// [`lookup`].
    async fn _get(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let key: String = p.get("key", String::new())?;
        let type_: String = p.get("type_", "str".to_string())?;
        p.done()?;
        recs.flush_model(Some(&["key", "value"])).await?;
        let cr = recs.env().cr();
        cr.execute("SELECT value, id FROM ir_config_parameter WHERE key = %s", &[v!(&key)]).await?;
        let result: Option<Vec<Value>> = cr.fetchone().await?;
        let lookup = match result {
            None => lookup::ConfigLookup::Missing,
            Some(row) => {
                let value = row.first().cloned().unwrap_or(null);
                let id = row.get(1).and_then(Value::to_i64);
                if value.is_null() {
                    // ir_config_parameter.write({'value': False}) from UI can logically set the config to undefined
                    lookup::ConfigLookup::NullValue(id)
                } else {
                    match convert_value(&value, &type_) {
                        Ok(converted) => lookup::ConfigLookup::Value(converted, id),
                        // Python: `except ValueError:` -- `convert_value` raises the
                        // port's internal error for a failed conversion.
                        Err(OdooError::Internal(_)) => {
                            log_warn!("ir.config_parameter with key {key} has invalid value {value} for type {type_}");
                            lookup::ConfigLookup::Invalid(id)
                        }
                        Err(err) => return Err(err),
                    }
                }
            }
        };
        Ok(Ret::Value(lookup::encode(lookup)))
    }
}

odoo_orm::method! {
    /// `_convert(value, type_)` (ir_config_parameter.py:152).
    async fn _convert(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let value: Value = p.get("value", Value::Null)?;
        let type_: String = p.get("type_", "str".to_string())?;
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(convert_value(&value, &type_)?))
    }
}

/// The body of `_convert(value, type_)` (ir_config_parameter.py:152).
fn convert_value(value: &Value, type_: &str) -> OdooResult<Value> {
    match type_ {
        "bool" => {
            // Python: `str2bool(value)` (odoo/tools/misc.py:439)
            let s = value.to_string();
            Ok(Value::from(match s.to_lowercase().as_str() {
                "y" | "yes" | "1" | "true" | "t" | "on" => true,
                "n" | "no" | "0" | "false" | "f" | "off" => false,
                _ => return Err(OdooError::internal("Use 0/1/yes/no/true/false/on/off")),
            }))
        }
        "int" => value.to_i64()
            .map(Value::from)
            .ok_or_else(|| OdooError::internal(format!("invalid literal for int() with base 10: {value}"))),
        "float" => value
            .to_f64()
            .map(Value::from)
            .ok_or_else(|| OdooError::internal(format!("could not convert {value} to float"))),
        "str" => Ok(value.clone()),
        _ => Err(OdooError::internal(format!("Invalid type: {type_}"))),
    }
}

odoo_orm::method! {
    /// `write(vals)` (ir_config_parameter.py:163).
    async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        if vals.contains_key("key") {
            let keys = recs.mapped("key").await?;
            let illegal: Vec<&str> = DEFAULT_PARAMETERS
                .keys()
                .copied()
                .filter(|name| keys.iter().any(|key| key.as_str() == Some(*name)))
                .collect();
            if !illegal.is_empty() {
                return Err(OdooError::validation(format!(
                    "You cannot rename config parameters with keys {}",
                    illegal.join(", ")
                )));
            }
        }
        cx.call_super(recs, args, kwargs).await
    }
}

odoo_orm::method! {
    /// `unlink_default_parameters()` (ir_config_parameter.py:171,
    /// `@api.ondelete(at_uninstall=False)`).
    async fn unlink_default_parameters(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let protected = recs
            .filtered(|parameter| {
                Box::pin(async move {
                    let key = parameter.get("key").await?.as_str().unwrap_or_default().to_string();
                    Ok(DEFAULT_PARAMETERS.contains_key(key.as_str()))
                })
            })
            .await?;
        if let Some(record) = protected.iter().next() {
            let key = record.get("key").await?.to_string();
            return Err(OdooError::validation(format!("You cannot delete the {key} record.")));
        }
        Ok(Ret::None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_convert_value() {
        // bool: the y/n word lists of `str2bool` (odoo/tools/misc.py:455)
        assert_eq!(convert_value(&v!("1"), "bool").unwrap(), v!(true));
        assert_eq!(convert_value(&v!("True"), "bool").unwrap(), v!(true));
        assert_eq!(convert_value(&v!("ON"), "bool").unwrap(), v!(true));
        assert_eq!(convert_value(&v!("0"), "bool").unwrap(), v!(false));
        assert_eq!(convert_value(&v!("false"), "bool").unwrap(), v!(false));
        assert_eq!(convert_value(&v!("Off"), "bool").unwrap(), v!(false));
        assert!(convert_value(&v!("maybe"), "bool").is_err());
        // int and float
        assert_eq!(convert_value(&v!("42"), "int").unwrap(), v!(42));
        assert_eq!(convert_value(&v!(42), "int").unwrap(), v!(42));
        assert!(convert_value(&v!("abc"), "int").is_err());
        assert_eq!(convert_value(&v!("1.5"), "float").unwrap(), v!(1.5));
        assert!(convert_value(&v!("abc"), "float").is_err());
        // str is a pass-through
        assert_eq!(convert_value(&v!("hello"), "str").unwrap(), v!("hello"));
        // an unknown type raises ValueError in Python
        assert!(convert_value(&v!("1"), "bools").is_err());
    }

    #[test]
    fn test_lookup_encode_decode_roundtrip() {
        use lookup::{ConfigLookup, decode, encode};
        // the realizable states (`NullValue` always carries a record id: a
        // null value without a record is the `Missing` state)
        for lookup in [
            ConfigLookup::Missing,
            ConfigLookup::NullValue(Some(3)),
            ConfigLookup::Invalid(Some(4)),
            ConfigLookup::Value(v!(true), Some(1)),
            ConfigLookup::Value(v!("x"), None),
        ] {
            assert_eq!(decode(&encode(lookup.clone())).unwrap(), lookup);
        }
        assert_eq!(decode(&encode(ConfigLookup::Missing)).unwrap().id(), None);
        assert_eq!(
            decode(&encode(ConfigLookup::NullValue(Some(3)))).unwrap().id(),
            Some(3)
        );
    }

    #[test]
    fn test_old_value_changed() {
        use lookup::ConfigLookup;
        // a set value compares with Python's !=
        assert!(!old_value_changed(&ConfigLookup::Value(v!("x"), Some(1)), &Some(v!("x"))));
        assert!(old_value_changed(&ConfigLookup::Value(v!("x"), Some(1)), &Some(v!("y"))));
        // the sentinel and None are never equal to a set value
        assert!(old_value_changed(&ConfigLookup::Invalid(Some(1)), &Some(v!("x"))));
        assert!(old_value_changed(&ConfigLookup::Missing, &Some(v!("x"))));
        // None vs None: no change
        assert!(!old_value_changed(&ConfigLookup::Missing, &None));
        assert!(!old_value_changed(&ConfigLookup::NullValue(Some(1)), &None));
    }

    #[test]
    fn test_default_parameters_shape() {
        // the keys and defaults of `_default_parameters` (ir_config_parameter.py:23)
        let keys: Vec<&str> = DEFAULT_PARAMETERS.keys().copied().collect();
        assert_eq!(
            keys,
            [
                "base.login_cooldown_after",
                "base.login_cooldown_duration",
                "database.create_date",
                "database.secret",
                "database.uuid",
                "web.base.url",
            ]
        );
        assert_eq!(DEFAULT_PARAMETERS["base.login_cooldown_after"](), v!(10));
        assert_eq!(DEFAULT_PARAMETERS["base.login_cooldown_duration"](), v!(60));
        let secret = DEFAULT_PARAMETERS["database.secret"]();
        let secret = secret.as_str().expect("a uuid string");
        assert_eq!(secret.len(), 36);
        assert_eq!(secret.split('-').count(), 5);
        let db_uuid = DEFAULT_PARAMETERS["database.uuid"]();
        let db_uuid = db_uuid.as_str().expect("a uuid string");
        assert_eq!(db_uuid.len(), 36);
        let web_base_url = DEFAULT_PARAMETERS["web.base.url"]();
        let web_base_url = web_base_url.as_str().expect("a url");
        assert!(web_base_url.starts_with("http://localhost:"), "{web_base_url}");
    }

    #[test]
    fn test_uuid_shapes() {
        for _ in 0..4 {
            let uuid4 = new_uuid4();
            let uuid1 = new_uuid1();
            assert_eq!(uuid4.len(), 36);
            assert_eq!(uuid1.len(), 36);
            assert_ne!(uuid4, new_uuid4());
            assert_ne!(uuid1, new_uuid1());
        }
    }
}
