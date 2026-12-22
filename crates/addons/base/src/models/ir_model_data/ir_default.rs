//! Port of `odoo/addons/base/models/ir_default.py` (unit base-ir-model-data):
//! user-defined default values for fields.

use odoo::prelude::*;
use odoo_tools::sql::{SQL, SqlArg};
use odoo_orm::domains::Domain;
use odoo_orm::fields::{FieldDef, FieldType};
use odoo_orm::prelude::*;
use odoo_orm::utils::{parse_field_expr, SUPERUSER_ID};

/// `class IrDefault(models.Model)` (ir_default.py:13).
pub struct IrDefault;

impl ModelDef for IrDefault {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("ir.default")
            .description("Default Value")
            .rec_name("field_id")
            .allow_sudo_commands(false) // `_allow_sudo_commands = False`
        // `_clear_cache_name = 'default'` has no declaration slot on
        // `ModelMeta` yet -- see the status file.
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2one("field_id", "ir.model.fields")
                .string("Field")
                .required(true)
                .ondelete("cascade")
                .index(true),
            FieldDef::many2one("user_id", "res.users")
                .string("User")
                .ondelete("cascade")
                .index(true)
                .help("If set, action binding only applies for this user."),
            FieldDef::many2one("company_id", "res.company")
                .string("Company")
                .ondelete("cascade")
                .index(true)
                .help("If set, action binding only applies for this company"),
            FieldDef::char("condition").string("Condition").help("If set, applies the default upon condition."),
            FieldDef::char("json_value").string("Default Value (JSON format)").required(true),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_check_json_format", _check_json_format).constrains(&["json_value", "field_id"]),
            Method::new("_check_accessible_field_id", _check_accessible_field_id),
            Method::new("create", create).create_multi(),
            Method::new("write", write),
            Method::new("unlink", unlink),
            Method::new("set", set).model(),
            Method::new("_get", _get).model(),
            // Python: `@api.ormcache('self.env.uid', 'self.env.company.id',
            // 'model_name', 'condition')` (ir_default.py:177). NOT registered
            // as an ormcache for now: the port's ormcache key evaluator does
            // not resolve `self.env.company.id` (unit orm-core), so the key
            // would shift onto the arguments -- `default_get` would fail, and
            // a wrong key would share entries between companies. The body is
            // faithful; internal callers go through
            // [`get_model_defaults_impl`]. Re-add the decorator when the
            // evaluator supports the expression.
            Method::new("_get_model_defaults", _get_model_defaults).model(),
            Method::new("discard_records", discard_records).model(),
            Method::new("discard_values", discard_values).model(),
            Method::new("_get_field_column_fallbacks", _get_field_column_fallbacks)
                .ormcache("default", &["model_name", "field_name"]),
            Method::new("_evaluate_condition_with_fallback", _evaluate_condition_with_fallback),
        ]
    }
}

//
// Helpers.
//

/// `json.dumps(value, ensure_ascii=False)` (ir_default.py:116).
fn json_dumps(value: &Value) -> OdooResult<String> {
    serde_json::to_string(&value.to_json()).map_err(|err| OdooError::internal(err.to_string()))
}

/// `json.loads(text)` (ir_default.py:37): a JSONDecodeError is the port's
/// internal error.
fn json_loads(text: &str) -> OdooResult<Value> {
    serde_json::from_str::<serde_json::Value>(text)
        .map(Value::from_json)
        .map_err(|err| OdooError::internal(err.to_string()))
}

/// `field.id` of the ir.model.fields record found by `_get`: `None` (null)
/// when the recordset is empty, as on an empty recordset in Python.
fn field_id_value(field: &Records) -> Value {
    if field.is_empty() {
        null
    } else {
        field.ids()[0].to_value()
    }
}

/// `self.env.company.id` (ir_default.py:107): null for an empty company
/// recordset (Python `id` is `None` there).
async fn company_id_value(recs: &Records) -> OdooResult<Value> {
    let company = recs.env().company().await?;
    Ok(company_id_value_of(&company))
}

/// The body of [`company_id_value`] for an already fetched company recordset.
fn company_id_value_of(company: &Records) -> Value {
    if company.is_empty() {
        null
    } else {
        company.ids()[0].to_value()
    }
}

/// The scope domain shared by `set` and `_get` (ir_default.py:126, 168).
fn scope_domain(field_id: &Value, user_id: &Value, company_id: &Value, condition: &Value) -> Value {
    v!([
        v!(["field_id", "=", field_id.clone()]),
        v!(["user_id", "=", user_id.clone()]),
        v!(["company_id", "=", company_id.clone()]),
        v!(["condition", "=", condition.clone()]),
    ])
}

/// The body of `_get_model_defaults(model_name, condition)` (ir_default.py:181):
/// return the available default values for the given model (for the current
/// user), as a dict mapping field names to values.
///
/// The port keeps the body separate from the `method!` wrapper so that the
/// internal callers (Python goes through the ormcache wrapper) can bypass the
/// cache: its key expressions include `self.env.company.id`, which the port's
/// key evaluator does not resolve yet (unit orm-core) -- caching here would
/// share entries between companies.
async fn get_model_defaults_impl(recs: &Records, model_name: &str, condition: &Value) -> OdooResult<Object> {
    recs.flush_model(None).await?;
    let uid = recs.env().uid();
    // self.env.company is empty when there is no user (controllers with auth=None)
    let company_id = company_id_value(recs).await?;
    let query = get_model_defaults_query(model_name, uid, &company_id, condition)?;
    let rows = recs.env().execute_query(&query).await?;
    let mut result = Object::new();
    for row in rows {
        // keep the highest priority default for each field
        let name = row.first().and_then(Value::as_str).unwrap_or_default().to_string();
        if !result.contains_key(&name) {
            let json_value = row.get(1).and_then(Value::as_str).unwrap_or_default();
            result.insert(name, json_loads(json_value)?);
        }
    }
    Ok(result)
}

/// The query of `_get_model_defaults` (ir_default.py:186).
fn get_model_defaults_query(model_name: &str, uid: i64, company_id: &Value, condition: &Value) -> OdooResult<SQL> {
    let condition_sql = if condition.is_truthy() {
        SQL::format("d.condition=%s", [SqlArg::Value(condition.clone())])?
    } else {
        SQL::new("d.condition IS NULL")?
    };
    SQL::format(
        " SELECT f.name, d.json_value \
         FROM ir_default d \
         JOIN ir_model_fields f ON d.field_id=f.id \
         WHERE f.model=%s \
             AND (d.user_id IS NULL OR d.user_id=%s) \
             AND (d.company_id IS NULL OR d.company_id=%s) \
             AND %s \
         ORDER BY d.user_id, d.company_id, d.id",
        [
            SqlArg::Value(v!(model_name)),
            SqlArg::Value(v!(uid)),
            SqlArg::Value(company_id.clone()),
            SqlArg::Sql(condition_sql),
        ],
    )
}

/// The body of `_check_accessible_field_id()` (ir_default.py:45).
async fn check_accessible_field_id(recs: &Records) -> OdooResult<()> {
    let forbidden_fields = ["res_model", "res_id", "res_field"];
    let field_ids = recs.recs("field_id").await?.sudo(true);
    for ir_field in field_ids.iter() {
        let model_name = ir_field.get("model").await?.to_string();
        let name = ir_field.get("name").await?.to_string();
        // Python resolves `field.inherited_field or field`; the port's fields
        // are composed per model, so the field on the model is used directly.
        let field = recs
            .env()
            .registry()
            .get_model(&model_name)?
            .get_field(&name)?
            .clone();
        if field.model_name == "ir.attachment" && forbidden_fields.contains(&field.name.as_str()) {
            return Err(OdooError::access("You are not allowed to set default values on this field."));
        }
    }
    // using current environment as function is called after checking
    // permissions on the record
    if recs.env().su() {
        return Ok(());
    }
    for record in recs.iter() {
        let field_id = record.recs("field_id").await?;
        if field_id.is_empty() {
            continue;
        }
        let model_name = field_id.get("model").await?.to_string();
        let field_name = field_id.get("name").await?.to_string();
        let model = recs.env().model(&model_name);
        model.check_access("create").await?;
        let field = model.class().get_field(&field_name)?.clone();
        model.check_field_access(&field, "write").await?;
    }
    Ok(())
}

//
// Methods, in the order of the Python file.
//

odoo_orm::method! {
    /// `_check_json_format()` (ir_default.py:31, `@api.constrains('json_value',
    /// 'field_id')`).
    async fn _check_json_format(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        for record in recs.iter() {
            let field_id = record.sudo(true).recs("field_id").await?;
            let model_name = field_id.recs("model_id").await?.get("model").await?.to_string();
            let field_name = field_id.get("name").await?.to_string();
            let model_records = recs.env().try_model(&model_name)?;
            let field = model_records.class().get_field(&field_name)?.clone();
            let json_value = record.get("json_value").await?;
            let parsed = match json_value.as_str().map(json_loads) {
                // Python: `except json.JSONDecodeError`
                None | Some(Err(_)) => {
                    return Err(OdooError::validation("Invalid JSON format in Default Value field."));
                }
                Some(Ok(parsed)) => parsed,
            };
            // Python: `except Exception`
            if field.convert_to_cache(&parsed, &model_records, true).await.is_err() {
                let ttype = field_id.get("ttype").await?.to_string();
                return Err(OdooError::validation(format!(
                    "Invalid value in Default Value field. Expected type '{ttype}' for '{model_name}.{field_name}'."
                )));
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_check_accessible_field_id()` (ir_default.py:45).
    async fn _check_accessible_field_id(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        check_accessible_field_id(recs).await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `create(vals_list)` (ir_default.py:63, `@api.model_create_multi`).
    async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _vals_list: Value = p.get("vals_list", Value::Null)?;
        p.done()?;
        // invalidate all company dependent fields since their fallback value in cache may be changed
        recs.env().invalidate_all(true).await?;
        let ret = cx.call_super(recs, args, kwargs).await?;
        let Ret::Records(new_defaults) = ret else {
            return Err(OdooError::internal("create did not return a recordset"));
        };
        check_accessible_field_id(&new_defaults).await?;
        Ok(Ret::Records(new_defaults))
    }
}

odoo_orm::method! {
    /// `write(vals)` (ir_default.py:70).
    async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        if !recs.is_empty() {
            // invalidate all company dependent fields since their fallback value in cache may be changed
            recs.env().invalidate_all(true).await?;
        }
        let new_default = cx.call_super(recs, args, kwargs).await?;
        recs.check_access("write").await?;
        check_accessible_field_id(recs).await?;
        Ok(new_default)
    }
}

odoo_orm::method! {
    /// `unlink()` (ir_default.py:79).
    async fn unlink(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let res = cx.call_super(recs, args, kwargs).await?;
        if !recs.is_empty() {
            // invalidate all company dependent fields since their fallback value in cache may be changed
            recs.env().invalidate_all(true).await?;
        }
        Ok(res)
    }
}

odoo_orm::method! {
    /// `set(model_name, field_name, value, user_id=False, company_id=False,
    /// condition=False)` (ir_default.py:87, `@api.model`): defines a default
    /// value for the given field. Any entry for the same scope (field, user,
    /// company) will be replaced. The value is encoded in JSON to be stored to
    /// the database.
    async fn set(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_name: String = p.get("model_name", String::new())?;
        let field_name: String = p.get("field_name", String::new())?;
        let value: Value = p.get("value", Value::Null)?;
        let mut user_id: Value = p.get("user_id", v!(false))?;
        let mut company_id: Value = p.get("company_id", v!(false))?;
        let condition: Value = p.get("condition", v!(false))?;
        p.done()?;
        if user_id.py_eq(&v!(true)) {
            user_id = v!(recs.env().uid());
        }
        if company_id.py_eq(&v!(true)) {
            company_id = company_id_value(recs).await?;
        }

        // check consistency of model_name, field_name, and value
        // (Python: `except KeyError` → "Invalid field", `except Exception` →
        // "Invalid value"; the lookups are done first, as their KeyError is
        // what the first branch reports)
        let model_records = match recs.env().try_model(&model_name) {
            Ok(model_records) => model_records,
            Err(_) => return Err(invalid_field_error(&model_name, &field_name)),
        };
        let field = match recs.env().registry().get_model(&model_name) {
            Ok(class) => match class.get_field(&field_name) {
                Ok(field) => field.clone(),
                Err(_) => return Err(invalid_field_error(&model_name, &field_name)),
            },
            Err(_) => return Err(invalid_field_error(&model_name, &field_name)),
        };
        let (json_value, parsed) = match (|| async {
            let parsed = field.convert_to_cache(&value, &model_records, true).await?;
            let mut json_source = value.clone();
            if matches!(field.ty, FieldType::Date | FieldType::Datetime)
                && matches!(json_source, Value::Date(_) | Value::Datetime(_))
            {
                // Python: `value = field.to_string(value)` (ir_default.py:114)
                json_source = match field.ty {
                    FieldType::Date => odoo_orm::fields_temporal::date_to_string(&json_source)?,
                    _ => odoo_orm::fields_temporal::datetime_to_string(&json_source)?,
                };
            }
            let json_value = json_dumps(&json_source)?;
            Ok::<_, OdooError>((json_value, parsed))
        })()
        .await
        {
            Ok(result) => result,
            // Python: `except Exception`
            Err(_) => {
                return Err(OdooError::validation(format!(
                    "Invalid value for {model_name}.{field_name}: {value}"
                )));
            }
        };
        if matches!(field.ty, FieldType::Integer) {
            let in_bounds = parsed
                .to_i64()
                .map(|parsed| -(1i64 << 31) < parsed && parsed < (1i64 << 31) - 1)
                .unwrap_or(false);
            if !in_bounds {
                return Err(OdooError::validation(format!(
                    "Invalid value for {model_name}.{field_name}: {value} is out of bounds \
                     (integers should be between -2,147,483,648 and 2,147,483,647)"
                )));
            }
        }

        // update existing default for the same scope, or create one
        let field_rec = match recs
            .model("ir.model.fields")
            .call("_get", &[v!(&model_name), v!(&field_name)], &Object::new())
            .await?
        {
            Ret::Records(field_rec) => field_rec,
            _ => return Err(OdooError::internal("ir.model.fields._get() did not return a recordset")),
        };
        let field_id = field_id_value(&field_rec);
        let default = recs
            .search(&scope_domain(&field_id, &user_id, &company_id, &condition), 0, Some(1), None)
            .await?;
        if !default.is_empty() {
            // Avoid clearing the cache if nothing changes
            let existing = default.get("json_value").await?;
            if !existing.py_eq(&v!(json_value.as_str())) {
                default.write(vals! {"json_value": json_value}).await?;
            }
        } else {
            recs.create(vec![vals! {
                "field_id": field_id,
                "user_id": user_id,
                "company_id": company_id,
                "condition": condition,
                "json_value": json_value,
            }])
            .await?;
        }
        Ok(Ret::Value(v!(true)))
    }
}

odoo_orm::method! {
    /// `_get(model_name, field_name, user_id=False, company_id=False,
    /// condition=False)` (ir_default.py:147, `@api.model`): return the default
    /// value for the given field, user and company, or ``None`` if no default
    /// is available.
    async fn _get(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_name: String = p.get("model_name", String::new())?;
        let field_name: String = p.get("field_name", String::new())?;
        let mut user_id: Value = p.get("user_id", v!(false))?;
        let mut company_id: Value = p.get("company_id", v!(false))?;
        let condition: Value = p.get("condition", v!(false))?;
        p.done()?;
        if user_id.py_eq(&v!(true)) {
            user_id = v!(recs.env().uid());
        }
        if company_id.py_eq(&v!(true)) {
            company_id = company_id_value(recs).await?;
        }

        let field_rec = match recs
            .model("ir.model.fields")
            .call("_get", &[v!(&model_name), v!(&field_name)], &Object::new())
            .await?
        {
            Ret::Records(field_rec) => field_rec,
            _ => return Err(OdooError::internal("ir.model.fields._get() did not return a recordset")),
        };
        let field_id = field_id_value(&field_rec);
        let default = recs
            .search(&scope_domain(&field_id, &user_id, &company_id, &condition), 0, Some(1), None)
            .await?;
        if default.is_empty() {
            return Ok(Ret::Value(null));
        }
        let json_value = default.get("json_value").await?;
        let text = json_value.as_str().unwrap_or_default().to_string();
        Ok(Ret::Value(json_loads(&text)?))
    }
}

odoo_orm::method! {
    /// `_get_model_defaults(model_name, condition=False)` (ir_default.py:181,
    /// `@api.model`): return the available default values for the given model
    /// (for the current user), as a dict mapping field names to values. The
    /// Python ormcache decorator is not registered yet (see the comment in
    /// [`IrDefault::methods`]); internal callers go through
    /// [`get_model_defaults_impl`].
    async fn _get_model_defaults(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_name: String = p.get("model_name", String::new())?;
        let condition: Value = p.get("condition", v!(false))?;
        p.done()?;
        let result = get_model_defaults_impl(recs, &model_name, &condition).await?;
        Ok(Ret::Value(Value::Object(result)))
    }
}

odoo_orm::method! {
    /// `discard_records(records)` (ir_default.py:210, `@api.model`): discard
    /// all the defaults of many2one fields using any of the given records.
    ///
    /// The Python takes a recordset; `Value` cannot carry recordsets, so the
    /// port takes the model name and the record ids (see the status file).
    async fn discard_records(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model: String = p.get("model", String::new())?;
        let ids: Vec<i64> = p.get("ids", Vec::new())?;
        p.done()?;
        let json_vals: Vec<Value> = ids
            .iter()
            .map(|id| json_dumps(&v!(*id)).map(Value::from))
            .collect::<OdooResult<_>>()?;
        let domain = v!([
            v!(["field_id.ttype", "=", "many2one"]),
            v!(["field_id.relation", "=", model.as_str()]),
            v!(["json_value", "in", Value::from_vec(json_vals)]),
        ]);
        recs.search(&domain, 0, None, None).await?.unlink().await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `discard_values(model_name, field_name, values)` (ir_default.py:221,
    /// `@api.model`): discard all the defaults for any of the given values.
    async fn discard_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_name: String = p.get("model_name", String::new())?;
        let field_name: String = p.get("field_name", String::new())?;
        let values: Vec<Value> = Vec::<Value>::from_value(&p.get("values", Value::Null)?)?;
        p.done()?;
        let field_rec = match recs
            .model("ir.model.fields")
            .call("_get", &[v!(model_name.as_str()), v!(field_name.as_str())], &Object::new())
            .await?
        {
            Ret::Records(field_rec) => field_rec,
            _ => return Err(OdooError::internal("ir.model.fields._get() did not return a recordset")),
        };
        let field_id = field_id_value(&field_rec);
        let json_vals: Vec<Value> = values
            .iter()
            .map(|value| json_dumps(value).map(Value::from))
            .collect::<OdooResult<_>>()?;
        let domain = v!([
            v!(["field_id", "=", field_id]),
            v!(["json_value", "in", Value::from_vec(json_vals)]),
        ]);
        recs.search(&domain, 0, None, None).await?.unlink().await?;
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_get_field_column_fallbacks(model_name, field_name)` (ir_default.py:229,
    /// `@api.ormcache('model_name', 'field_name')`).
    async fn _get_field_column_fallbacks(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_name: String = p.get("model_name", String::new())?;
        let field_name: String = p.get("field_name", String::new())?;
        p.done()?;
        let rows = recs
            .env()
            .execute_query(&SQL::new("SELECT ARRAY_AGG(id) FROM res_company")?)
            .await?;
        let company_ids = rows
            .first()
            .and_then(|row| row.first().cloned())
            .unwrap_or(null)
            .to_ids()
            .unwrap_or_default();
        let field = recs.env().registry().get_model(&model_name)?.get_field(&field_name)?.clone();
        let self_super = recs.with_user(SUPERUSER_ID);
        let mut fallbacks = Object::new();
        for company_id in company_ids {
            let company = self_super.env().model("res.company").browse(company_id);
            let self_with_company = self_super.with_company(&company).await?;
            // Python: `self_super.with_company(id_)._get_model_defaults(model_name)`
            // -- through the ormcache wrapper; the port calls the body (see
            // [`get_model_defaults_impl`]).
            let defaults = get_model_defaults_impl(&self_with_company, &model_name, &v!(false)).await?;
            let value = defaults.get(&field_name).cloned().unwrap_or(null);
            let column_value = field.convert_to_column(&value, &self_with_company, true).await?;
            // the dict keys are the company ids, stringified by json.dumps
            fallbacks.insert(company_id.to_string(), column_value);
        }
        Ok(Ret::Value(v!(json_dumps(&Value::Object(fallbacks))?)))
    }
}

/// `field.get_company_dependent_fallback(model)` (ir_default.py:251): the
/// `Field` method does not exist in the ORM snapshot yet.
async fn company_dependent_fallback(_field: &FieldDef, _model: &Records) -> OdooResult<Value> {
    todo!("TODO(port): ir_default.py:251 uses Field.get_company_dependent_fallback (unit orm-fields-1)")
}

/// The `except KeyError` message of `set` (ir_default.py:118).
fn invalid_field_error(model_name: &str, field_name: &str) -> OdooError {
    OdooError::validation(format!("Invalid field {model_name}.{field_name}"))
}

odoo_orm::method! {
    /// `_evaluate_condition_with_fallback(model_name, field_expr, operator,
    /// value)` (ir_default.py:241): when the field value of the condition is
    /// company_dependent without customization, evaluate if its fallback value
    /// will be kept by the condition. Return True/False/None (for unknown).
    async fn _evaluate_condition_with_fallback(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_name: String = p.get("model_name", String::new())?;
        let field_expr: String = p.get("field_expr", String::new())?;
        let operator: String = p.get("operator", String::new())?;
        let value: Value = p.get("value", Value::Null)?;
        p.done()?;
        let (field_name, _property_name) = parse_field_expr(&field_expr)
            .ok_or_else(|| OdooError::internal(format!("Invalid field expression {field_expr:?}")))?;
        let model_records = recs.env().try_model(&model_name)?;
        let field = recs.env().registry().get_model(&model_name)?.get_field(&field_name)?.clone();
        let fallback = company_dependent_fallback(&field, &model_records).await?;
        // Python: `try: ... except ValueError: return None`
        let outcome: OdooResult<bool> = (|| async {
            let converted = field.convert_to_write(&fallback, &model_records).await?;
            let mut values = Object::new();
            values.insert(field_name.clone(), converted);
            let record = model_records.new_record(values, None, None).await?;
            let domain = Domain::new(&v!([v!(field_expr.as_str()), v!(operator.as_str()), value.clone()]))?;
            let filtered = record.filtered_domain(&domain).await?;
            Ok(!filtered.is_empty())
        })()
        .await;
        match outcome {
            Ok(kept) => Ok(Ret::Value(v!(kept))),
            // Python: `except ValueError: return None`
            Err(OdooError::Internal(_)) => Ok(Ret::Value(null)),
            Err(err) => Err(err),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use odoo_orm::model_class::{MethodChain, ModelClass};

    /// A minimal single-threaded `block_on` is no longer needed: the unit crate
    /// has a tokio dev-dependency, so the async tests use `#[tokio::test]`.

    /// A minimal registry with the `ir.default` class (no database), plus an
    /// empty `res.company` for the company-id helper.
    fn test_env() -> odoo_orm::environments::Environment {
        use odoo_orm::environments::Environment;
        use odoo_orm::fields::FieldDef;
        use odoo_orm::registry::Registry;
        let mut registry = Registry::init("base-ir-default-test", Vec::new());
        let mut class = ModelClass::new("ir.default", IrDefault.meta());
        for field in IrDefault.fields() {
            let mut field = field;
            let name = field.name.clone();
            field.setup_attrs("ir.default", &name);
            class.fields.insert(name, field);
        }
        for method in IrDefault.methods() {
            class.methods
                .insert(method.name.to_string(), Arc::new(MethodChain::from_methods(vec![method])));
        }
        registry.models.insert("ir.default".into(), Arc::new(class));
        let mut company = ModelClass::new("res.company", odoo_orm::model_class::ModelMeta::new("res.company"));
        let mut id_field = FieldDef::id();
        id_field.setup_attrs("res.company", "id");
        company.fields.insert("id".into(), id_field);
        registry.models.insert("res.company".into(), Arc::new(company));
        Environment::detached(Arc::new(registry))
    }

    #[test]
    fn test_json_roundtrip() {
        // `json.dumps(value, ensure_ascii=False)` keeps non-ASCII characters
        let value = v!({"name": "Atelier", "qty": 3, "active": true, "tags": v!(["a", "b"])});
        let text = json_dumps(&value).unwrap();
        assert_eq!(text, r#"{"name":"Atelier","qty":3,"active":true,"tags":["a","b"]}"#);
        assert_eq!(json_loads(&text).unwrap(), value);
        // scalars, like `json.dumps(id)` in `discard_records`
        assert_eq!(json_dumps(&v!(42)).unwrap(), "42");
        assert_eq!(json_dumps(&v!("x")).unwrap(), r#""x""#);
        // a JSONDecodeError is the port's internal error
        assert!(json_loads("{not json").is_err());
    }

    #[test]
    fn test_get_model_defaults_query() {
        let (code, params) = get_model_defaults_query("res.partner", 2, &v!(1), &v!(false)).unwrap().into_parts();
        assert!(code.contains("SELECT f.name, d.json_value"), "{code}");
        assert!(code.contains("FROM ir_default d"), "{code}");
        assert!(code.contains("JOIN ir_model_fields f ON d.field_id=f.id"), "{code}");
        assert!(code.contains("WHERE f.model=%s"), "{code}");
        assert!(code.contains("(d.user_id IS NULL OR d.user_id=%s)"), "{code}");
        assert!(code.contains("(d.company_id IS NULL OR d.company_id=%s)"), "{code}");
        assert!(code.contains("AND d.condition IS NULL"), "{code}");
        assert!(code.contains("ORDER BY d.user_id, d.company_id, d.id"), "{code}");
        assert_eq!(params, vec![v!("res.partner"), v!(2), v!(1)]);

        // a condition becomes a bound parameter (ir_default.py:199)
        let (code, params) =
            get_model_defaults_query("res.partner", 2, &null, &v!("key=val")).unwrap().into_parts();
        assert!(code.contains("AND d.condition=%s"), "{code}");
        assert_eq!(params, vec![v!("res.partner"), v!(2), null, v!("key=val")]);

        // an empty condition is falsy, like Python's `if condition`
        let (code_empty, _) = get_model_defaults_query("x", 1, &null, &v!("")).unwrap().into_parts();
        assert!(code_empty.contains("AND d.condition IS NULL"), "{code_empty}");
    }

    #[test]
    fn test_scope_domain_shape() {
        let domain = scope_domain(&v!(7), &v!(false), &v!(1), &v!(false));
        let items = domain.as_slice().unwrap();
        assert_eq!(items.len(), 4);
        assert_eq!(items[0], v!(["field_id", "=", 7]));
        assert_eq!(items[1], v!(["user_id", "=", false]));
        assert_eq!(items[2], v!(["company_id", "=", 1]));
        assert_eq!(items[3], v!(["condition", "=", false]));
    }

    #[tokio::test]
    async fn test_company_id_value_of() {
        let env = test_env();
        // an empty company recordset gives null, like `company.id` is None
        let empty = env.model("res.company").browse(());
        assert!(company_id_value_of(&empty).is_null());
    }
}
