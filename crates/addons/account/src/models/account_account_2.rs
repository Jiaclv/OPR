//! Port of `odoo/addons/account/models/account_account.py` lines 1290-1560 —
//! the `_action_unmerge` method of `account.account`
//! (unit account-mdl-account_account_2).
//!
//! The definition of `account.account` (its fields and the methods whose
//! `def` is before line 1290) is ported by unit account-mdl-account_account
//! in `models/account_account.rs`; `AccountAccount2` below is a pure
//! `_inherit` extension registering only the methods of this range.

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::domains::Domain;
use odoo_orm::fields::FieldArgs;
use odoo_orm::method;
use odoo_orm::model_class::ModelClass;
use odoo_orm::prelude::*;
use odoo_orm::query::Query;
use odoo_tools::sql::{CursorSqlExt, SqlArg, SQL};

// ---------------------------------------------------------------------------
// Small shared helpers of this unit
// ---------------------------------------------------------------------------

/// `field.relational and field.check_company` (models.py:3374, as read by the
/// two comprehensions of `_action_unmerge`).
fn field_is_relational_with_check_company(field: &FieldDef) -> bool {
    let check_company = match &field.args {
        FieldArgs::Many2one { check_company, .. }
        | FieldArgs::One2many { check_company, .. }
        | FieldArgs::Many2many { check_company, .. } => check_company.as_ref().copied().unwrap_or(false),
        _ => false,
    };
    field.ty.is_relational() && check_company
}

/// `Command.set(ids)` as a `Value` triple (the shape
/// `fields_relational.rs:1121` writes command lists in).
fn command_set(ids: Vec<i64>) -> Value {
    Value::Tuple(vec![
        Value::Int(Command::Set.code()),
        Value::Int(0),
        Value::from_vec(ids),
    ])
}

/// `int(id)`: the database id of a saved record (the JSON shapes and the SQL
/// parameters of `_action_unmerge` need it; Python raises `TypeError` on
/// `json.dumps` of a `NewId`, the port an internal error).
fn db_id(id: &Id) -> OdooResult<i64> {
    id.as_i64().ok_or_else(|| OdooError::internal(format!("cannot use the new id {id:?} as an int")))
}

/// `json.dumps({str(company_id): account_id, ...})`: the company -> new
/// account mapping the SQL statements of step 3 carry, in insertion order
/// (serde_json is built with `preserve_order`, like the Python dict).
fn json_map(pairs: &[(i64, i64)]) -> OdooResult<String> {
    let mut map = serde_json::Map::new();
    for (company_id, account_id) in pairs {
        map.insert(company_id.to_string(), serde_json::Value::from(*account_id));
    }
    serde_json::to_string(&map)
        .map_err(|err| OdooError::internal(format!("cannot dump the company mapping as JSON: {err}")))
}

/// `_get_query_company_id(model)` (account_account.py:1297): a query giving
/// the `company_id` of a model.
///
/// Uses `_field_to_sql` (through [`Query`]), so it works even in some cases
/// where `company_id` isn't stored, e.g. if it is a related field.
///
/// Returns `None` if we cannot identify the company_id that corresponds to
/// each record (e.g. if there is no company_id field, or company_id is
/// computed non-stored and `_field_to_sql` isn't implemented for it — the
/// Python `contextlib.suppress(ValueError)`; the port raises that `ValueError`
/// as an internal error).
async fn get_query_company_id(recs: &Records, model: &str, class: &ModelClass) -> OdooResult<Option<SQL>> {
    let company_id_field = if model == "res.company" {
        "id"
    } else if class.fields.contains_key("company_id") {
        "company_id"
    } else {
        return Ok(None);
    };
    let build = async {
        let query = Query::new(Some(&recs.model(model)), None, None)?;
        let table = query.table();
        let id_sql = table.id()?;
        let company_id_sql = table.sudo(true).get_field_sql(company_id_field).await?;
        query.select(&[
            SQL::format("%s AS id", [SqlArg::Sql(id_sql)])?,
            SQL::format("%s AS company_id", [SqlArg::Sql(company_id_sql)])?,
        ])
    };
    match build.await {
        Ok(sql) => Ok(Some(sql)),
        Err(OdooError::Internal(_)) => Ok(None),
        Err(err) => Err(err),
    }
}

/// `self.env[model]`: the class of a model the registry must hold (Python
/// raises `KeyError` for an unknown model, the port an internal error).
fn registry_class<'a>(recs: &'a Records, model: &str) -> OdooResult<&'a Arc<ModelClass>> {
    recs.env()
        .registry()
        .get(model)
        .ok_or_else(|| OdooError::internal(format!("KeyError: {model}")))
}

// ---------------------------------------------------------------------------
// AccountAccount (part 2): the pure extension
// ---------------------------------------------------------------------------

/// `class AccountAccount(models.Model)` — the part ported by this unit
/// (`account_account.py` lines 1290-1560). A pure `_inherit` extension: the
/// model definition (fields and the earlier methods) is registered by unit
/// account-mdl-account_account in `models/account_account.rs`.
pub struct AccountAccount2;

impl ModelDef for AccountAccount2 {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["account.account"])
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("_action_unmerge", _action_unmerge)]
    }
}

method! {
    /// `_action_unmerge(self)` (account_account.py:1290): unmerge `self` into
    /// one account per company in `self.company_ids`.
    /// This will modify:
    ///     - the many2many and company-dependent fields on `self`
    ///     - the records with relational fields pointing to `self`
    async fn _action_unmerge(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let self_id = db_id(&recs.id()?)?;

        // Step 1: Check access rights.
        recs.call("_check_action_unmerge_possible", &[], &Object::new()).await?;

        // Step 2: Create new accounts.
        let env_company = recs.env().company().await?;
        let company_ids = recs.recs("company_ids").await?;
        // base_company = self.env.company if self.env.company in self.company_ids else self.company_ids[0]
        let base_company = if env_company.len() == 1
            && company_ids.ids().iter().any(|id| Some(id) == env_company.ids().first())
        {
            env_company
        } else {
            match company_ids.ids().first() {
                Some(id) => company_ids.browse([id.clone()]),
                // Python: `self.company_ids[0]` raises IndexError on an empty recordset
                None => return Err(OdooError::internal("list index out of range")),
            }
        };
        let companies_to_update = company_ids.difference(&base_company)?;
        let check_company_fields: Vec<String> = recs
            .class()
            .fields
            .iter()
            .filter(|(_, field)| field_is_relational_with_check_company(field))
            .map(|(fname, _)| fname.clone())
            .collect();
        let mut new_account_by_company: Vec<(Records, Records)> = Vec::new();
        for company in companies_to_update.iter() {
            let mut default_vals = Object::new();
            default_vals.insert("name".to_string(), recs.get("name").await?);
            default_vals.insert(
                "company_ids".to_string(),
                Value::from_vec([command_set(company.int_ids()?)]),
            );
            for fname in &check_company_fields {
                let field = recs.class().get_field(fname)?;
                // fname: self[fname].filtered(lambda record: record.company_id == company)
                let corecords = recs.recs(fname).await?;
                let filtered_corecords = corecords
                    .filtered(|record| {
                        let company = company.clone();
                        Box::pin(async move {
                            let record_company = record.recs("company_id").await?;
                            Ok(record_company == company)
                        })
                    })
                    .await?;
                // a recordset cannot travel in a `Value` (contract §13): the
                // copy default carries the ids, `False` for an empty many2one
                default_vals.insert(
                    fname.clone(),
                    if field.ty == FieldType::Many2one {
                        filtered_corecords.ids().first().map(Id::to_value).unwrap_or(Value::Bool(false))
                    } else {
                        Value::from_vec(filtered_corecords.int_ids()?)
                    },
                );
            }
            let new_account = recs.copy(Some(default_vals)).await?;
            new_account_by_company.push((company, new_account));
        }
        let new_accounts = recs
            .model("account.account")
            .union(new_account_by_company.iter().map(|(_, new_account)| new_account.clone()))?;

        // Step 3: Update foreign keys in DB.

        // Invalidate cache
        recs.env().invalidate_all(true).await?;

        let mut company_id_pairs: Vec<(i64, i64)> = Vec::with_capacity(new_account_by_company.len());
        for (company, new_account) in &new_account_by_company {
            company_id_pairs.push((db_id(&company.id()?)?, db_id(&new_account.id()?)?));
        }
        let new_account_id_by_company_id_json = json_map(&company_id_pairs)?;
        recs.union_one(&new_accounts)?.invalidate_recordset(None, true).await?;
        // the keys of the mapping, as the strings Python iterates
        // (`tuple(new_account_id_by_company_id)` / `list(...)`)
        let company_ids_to_update = Value::Tuple(
            company_id_pairs.iter().map(|(company_id, _)| Value::from(company_id.to_string())).collect(),
        );
        let company_ids_to_drop = Value::Array(
            company_id_pairs.iter().map(|(company_id, _)| Value::from(company_id.to_string())).collect(),
        );

        // 3.1: Update fields on other models that reference account.account
        // The field lookups of steps 3.1 to 3.3 run as sudo: reading field definitions
        // requires the Access Rights group, and the user's access was checked in step 1.
        let many2x_domain = v!([
            v!(["ttype", "in", v!(["many2one", "many2many"])]),
            v!(["relation", "=", "account.account"]),
            v!(["store", "=", true]),
            v!(["company_dependent", "=", false]),
        ]);
        let many2x_fields = recs
            .model("ir.model.fields")
            .sudo(true)
            .search(&many2x_domain, 0, None, None)
            .await?;
        for field_to_update in many2x_fields.iter() {
            let model = field_to_update.get("model").await?.to_string();
            let class = registry_class(recs, &model)?;
            if !class.is_auto() {
                continue;
            }
            let Some(query_company_id) = get_query_company_id(recs, &model, class).await? else {
                continue;
            };
            let (table, account_column, model_column) = if field_to_update.get("ttype").await?.to_string()
                == "many2one"
            {
                (class.table(), field_to_update.get("name").await?.to_string(), "id".to_string())
            } else {
                (
                    field_to_update.get("relation_table").await?.to_string(),
                    field_to_update.get("column2").await?.to_string(),
                    field_to_update.get("column1").await?.to_string(),
                )
            };
            let query = SQL::format(
                r#"
                 UPDATE %s
                    SET %s = (
                            %s::jsonb->>
                            table_with_company_id.company_id::text
                        )::int
                   FROM (%s) table_with_company_id
                  WHERE table_with_company_id.id = %s
                    AND %s.%s = %s
                    AND table_with_company_id.company_id IN %s
                "#,
                [
                    SqlArg::Sql(SQL::identifier(&table)?),
                    SqlArg::Sql(SQL::identifier(&account_column)?),
                    SqlArg::Value(Value::from(new_account_id_by_company_id_json.clone())),
                    SqlArg::Sql(query_company_id),
                    SqlArg::Sql(SQL::identifier_sub(&table, &model_column)?),
                    SqlArg::Sql(SQL::identifier(&table)?),
                    SqlArg::Sql(SQL::identifier(&account_column)?),
                    SqlArg::Value(Value::Int(self_id)),
                    SqlArg::Value(company_ids_to_update.clone()),
                ],
            )?;
            recs.env().cr().execute_sql(&query).await?;
        }
        let company_dependents: &[odoo_orm::fields::FieldKey] = recs
            .env()
            .registry()
            .many2one_company_dependents
            .get(recs.model_name())
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        for (dependent_model, dependent_field) in company_dependents {
            let table = registry_class(recs, dependent_model)?.table();
            let query = SQL::format(
                r#"
                UPDATE %s
                SET %s = (
                    SELECT jsonb_object_agg(key,
                        CASE
                            WHEN value::int = %s AND %s ? key
                            THEN (%s::jsonb->>key)::int
                            ELSE value::int
                        END
                    )
                    FROM jsonb_each_text(%s)
                )
                WHERE %s IS NOT NULL
                "#,
                [
                    SqlArg::Sql(SQL::identifier(&table)?),
                    SqlArg::Sql(SQL::identifier(dependent_field)?),
                    SqlArg::Value(Value::Int(self_id)),
                    SqlArg::Value(Value::from(new_account_id_by_company_id_json.clone())),
                    SqlArg::Value(Value::from(new_account_id_by_company_id_json.clone())),
                    SqlArg::Sql(SQL::identifier(dependent_field)?),
                    SqlArg::Sql(SQL::identifier(dependent_field)?),
                ],
            )?;
            recs.env().cr().execute_sql(&query).await?;
        }

        // 3.2: Update Reference fields that reference account.account
        let reference_domain = v!([v!(["ttype", "=", "reference"]), v!(["store", "=", true])]);
        let reference_fields = recs
            .model("ir.model.fields")
            .sudo(true)
            .search(&reference_domain, 0, None, None)
            .await?;
        for field_to_update in reference_fields.iter() {
            let model = field_to_update.get("model").await?.to_string();
            let class = registry_class(recs, &model)?;
            if !class.is_auto() {
                continue;
            }
            let Some(query_company_id) = get_query_company_id(recs, &model, class).await? else {
                continue;
            };
            let value_to_update = format!("account.account,{self_id}");
            let query = SQL::format(
                r#"
                 UPDATE %s
                    SET %s = 'account.account,' || (%s::jsonb->>table_with_company_id.company_id::text)
                   FROM (%s) table_with_company_id
                  WHERE table_with_company_id.id = %s.id
                    AND %s = %s
                    AND table_with_company_id.company_id IN %s
                "#,
                [
                    SqlArg::Sql(SQL::identifier(&class.table())?),
                    SqlArg::Sql(SQL::identifier(&field_to_update.get("name").await?.to_string())?),
                    SqlArg::Value(Value::from(new_account_id_by_company_id_json.clone())),
                    SqlArg::Sql(query_company_id),
                    SqlArg::Sql(SQL::identifier(&class.table())?),
                    SqlArg::Sql(SQL::identifier(&field_to_update.get("name").await?.to_string())?),
                    SqlArg::Value(Value::from(value_to_update)),
                    SqlArg::Value(company_ids_to_update.clone()),
                ],
            )?;
            recs.env().cr().execute_sql(&query).await?;
        }

        // 3.3: Update Many2OneReference fields that reference account.account
        let many2one_reference_domain =
            v!([v!(["ttype", "=", "many2one_reference"]), v!(["store", "=", true])]);
        let many2one_reference_fields = recs
            .model("ir.model.fields")
            .sudo(true)
            .search(&many2one_reference_domain, 0, None, None)
            .await?;
        for field_to_update in many2one_reference_fields.iter() {
            let model = field_to_update.get("model").await?.to_string();
            let class = registry_class(recs, &model)?;
            let field_name = field_to_update.get("name").await?.to_string();
            let field = class.get_field(&field_name)?;
            // Python: `field._related_model_field` — the `model_field` of a
            // Many2oneReference field (fields_reference.py:74).
            let model_field = match &field.args {
                FieldArgs::Many2oneReference { model_field } => model_field.clone().ok_or_else(|| {
                    OdooError::internal(format!(
                        "Many2oneReference {}.{} has no model_field",
                        model, field_name
                    ))
                })?,
                _ => {
                    return Err(OdooError::internal(format!(
                        "field {}.{} is not a Many2oneReference",
                        model, field_name
                    )))
                }
            };
            // Python: `self.env[model]._fields[model_field].store` — the port
            // normalizes `store` in `setup_attrs`, so it reads `Some(true)`.
            if !class.is_auto() || class.get_field(&model_field)?.store != Some(true) {
                continue;
            }
            let Some(query_company_id) = get_query_company_id(recs, &model, class).await? else {
                continue;
            };
            let query = SQL::format(
                r#"
                 UPDATE %s
                    SET %s = (%s::jsonb->>table_with_company_id.company_id::text)::int
                   FROM (%s) table_with_company_id
                  WHERE table_with_company_id.id = %s.id
                    AND %s = %s
                    AND %s = 'account.account'
                    AND table_with_company_id.company_id IN %s
                "#,
                [
                    SqlArg::Sql(SQL::identifier(&class.table())?),
                    SqlArg::Sql(SQL::identifier(&field_name)?),
                    SqlArg::Value(Value::from(new_account_id_by_company_id_json.clone())),
                    SqlArg::Sql(query_company_id),
                    SqlArg::Sql(SQL::identifier(&class.table())?),
                    SqlArg::Sql(SQL::identifier(&field_name)?),
                    SqlArg::Value(Value::Int(self_id)),
                    SqlArg::Sql(SQL::identifier(&model_field)?),
                    SqlArg::Value(company_ids_to_update.clone()),
                ],
            )?;
            recs.env().cr().execute_sql(&query).await?;
        }

        // 3.4: Update company_dependent fields
        // Dispatch the values of the existing account to the new accounts.
        let migrate_args: Vec<SqlArg> = recs
            .class()
            .fields
            .iter()
            .filter(|(_, field)| field.company_dependent)
            .map(|(field_name, _)| -> OdooResult<SqlArg> {
                Ok(SqlArg::Sql(SQL::format(
                    r#"
                    %s = CASE WHEN old.%s ? a2c.company_id
                                THEN jsonb_build_object(a2c.company_id, old.%s->a2c.company_id)
                                ELSE NULL END
                    "#,
                    [
                        SqlArg::Sql(SQL::identifier(field_name)?),
                        SqlArg::Sql(SQL::identifier(field_name)?),
                        SqlArg::Sql(SQL::identifier(field_name)?),
                    ],
                )?))
            })
            .collect::<OdooResult<Vec<_>>>()?;
        let migrate_fields = SQL::new(", ")?.join(migrate_args)?;
        let query = SQL::format(
            r#"
            WITH new_account_company AS (
                SELECT key AS company_id, value::int AS account_id
                FROM json_each_text(%s)
            )
            UPDATE %s new
            SET %s
            FROM %s old, new_account_company a2c
            WHERE old.id = %s
            AND a2c.account_id = new.id
            AND new.id IN %s
            "#,
            [
                SqlArg::Value(Value::from(new_account_id_by_company_id_json.clone())),
                SqlArg::Sql(SQL::identifier(recs.class().table().as_str())?),
                SqlArg::Sql(migrate_fields),
                SqlArg::Sql(SQL::identifier(recs.class().table().as_str())?),
                SqlArg::Value(Value::Int(self_id)),
                SqlArg::Value(Value::Tuple(
                    new_accounts
                        .ids()
                        .iter()
                        .map(|id| Ok(Value::Int(db_id(id)?)))
                        .collect::<OdooResult<Vec<_>>>()?,
                )),
            ],
        )?;
        recs.env().cr().execute_sql(&query).await?;
        // On the original account, remove values for other companies
        let drop_company_ids_args: Vec<SqlArg> = recs
            .class()
            .fields
            .iter()
            .filter(|(_, field)| field.company_dependent)
            .map(|(field_name, _)| -> OdooResult<SqlArg> {
                Ok(SqlArg::Sql(SQL::format(
                    "%s = NULLIF(%s - %s, '{}'::jsonb)",
                    [
                        SqlArg::Sql(SQL::identifier(field_name)?),
                        SqlArg::Sql(SQL::identifier(field_name)?),
                        SqlArg::Value(company_ids_to_drop.clone()),
                    ],
                )?))
            })
            .collect::<OdooResult<Vec<_>>>()?;
        let fields_drop_company_ids = SQL::new(", ")?.join(drop_company_ids_args)?;
        let query = SQL::format(
            "UPDATE %s SET %s WHERE id = %s",
            [
                SqlArg::Sql(SQL::identifier(recs.class().table().as_str())?),
                SqlArg::Sql(fields_drop_company_ids),
                SqlArg::Value(Value::Int(self_id)),
            ],
        )?;
        recs.env().cr().execute_sql(&query).await?;

        // 3.5. Split account xmlids based on the company_id that is present within the xmlid
        recs.model("ir.model.data").invalidate_model(None, true).await?;
        let mut account_id_by_company_id = company_id_pairs.clone();
        account_id_by_company_id.push((db_id(&base_company.id()?)?, self_id));
        let account_id_by_company_id_json = json_map(&account_id_by_company_id)?;
        let xmlid_regex = r"([\d]+)_.*";
        let query = SQL::format(
            r#"
             UPDATE ir_model_data
                SET res_id = (
                        %s::jsonb->>
                        substring(name, %s)
                    )::int
              WHERE module = 'account'
                AND model = 'account.account'
                AND res_id = %s
                AND name ~ %s
            "#,
            [
                SqlArg::Value(Value::from(account_id_by_company_id_json)),
                SqlArg::Value(Value::from(xmlid_regex)),
                SqlArg::Value(Value::Int(self_id)),
                SqlArg::Value(Value::from(xmlid_regex)),
            ],
        )?;
        recs.env().cr().execute_sql(&query).await?;

        // Clear ir.model.data ormcache
        recs.env().transaction().invalidate_ormcache("default");

        // Step 4: Change check_company fields to only keep values compatible with the account's company, and update company_ids on account.
        let mut write_vals = Object::new();
        write_vals.insert(
            "company_ids".to_string(),
            Value::from_vec([command_set(base_company.int_ids()?)]),
        );
        for (fname, field) in recs
            .class()
            .fields
            .iter()
            .filter(|(_, field)| field_is_relational_with_check_company(field))
        {
            let corecord = recs.recs(fname).await?;
            let domain = match corecord
                .call("_check_company_domain", &[Value::from_vec(base_company.int_ids()?)], &Object::new())
                .await?
            {
                Ret::Value(domain) => Domain::new(&domain)?,
                Ret::Records(_) => {
                    return Err(OdooError::internal(
                        "_check_company_domain did not return a domain (a recordset cannot be a domain, contract §13)",
                    ))
                }
                Ret::None => Err(OdooError::internal("_check_company_domain did not return a domain"))?,
            };
            let filtered_corecord = corecord.filtered_domain(&domain).await?;
            // filtered_corecord.id (False on an empty many2one) / [Command.set(ids)]
            write_vals.insert(
                fname.clone(),
                if field.ty == FieldType::Many2one {
                    filtered_corecord.ids().first().map(Id::to_value).unwrap_or(Value::Bool(false))
                } else {
                    Value::from_vec([command_set(filtered_corecord.int_ids()?)])
                },
            );
        }

        recs.write(write_vals).await?;

        // Step 5: Put a log in the chatter of the newly-created accounts
        let mut html_link_kwargs = Object::new();
        html_link_kwargs.insert("title".to_string(), recs.get("display_name").await?);
        let account_name = match recs.call("_get_html_link", &[], &html_link_kwargs).await? {
            Ret::Value(account_name) => account_name,
            Ret::None => null,
            Ret::Records(_) => {
                return Err(OdooError::internal("_get_html_link did not return an HTML string"))
            }
        };
        let company_name = base_company.get("name").await?;
        let msg_body = format!(
            "This account was split off from {} ({}).",
            account_name.to_string(),
            company_name.to_string(),
        );
        let mut bodies = Object::new();
        for account in new_accounts.iter() {
            // the Python dict is keyed by the int id; a `Value::Object` keys
            // are strings, so the body map carries the stringified ids
            bodies.insert(account.id()?.to_value().to_string(), Value::from(msg_body.clone()));
        }
        let mut log_kwargs = Object::new();
        log_kwargs.insert("bodies".to_string(), Value::Object(bodies));
        new_accounts.call("_message_log_batch", &[], &log_kwargs).await?;

        Ok(Ret::Records(new_accounts))
    }
}

/// The model classes of this unit, for `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(AccountAccount2)]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_command_set_triple() {
        // `Command.set([1, 2])` is the triple `(6, 0, [1, 2])`
        let command = command_set(vec![1, 2]);
        assert_eq!(command, Value::Tuple(vec![Value::Int(6), Value::Int(0), Value::from_vec([1, 2])]));
        let empty = command_set(Vec::new());
        assert_eq!(empty, Value::Tuple(vec![Value::Int(6), Value::Int(0), Value::from_vec(Vec::<i64>::new())]));
    }

    #[test]
    fn test_db_id() {
        assert_eq!(db_id(&Id::Db(7)).unwrap(), 7);
        let err = db_id(&Id::New(NewId::default())).unwrap_err();
        assert_eq!(err.exception_type(), "RuntimeError");
    }

    #[test]
    fn test_json_map() {
        // Python: json.dumps({"1": 42, "2": 43}) — insertion order kept
        let json = json_map(&[(1, 42), (2, 43)]).unwrap();
        assert_eq!(json, r#"{"1":42,"2":43}"#);
        assert_eq!(json_map(&[]).unwrap(), "{}");
    }

    #[test]
    fn test_field_is_relational_with_check_company() {
        // a many2one with check_company=True
        assert!(field_is_relational_with_check_company(
            &FieldDef::many2one("company_id", "res.company").check_company(true)
        ));
        // a many2one without check_company
        assert!(!field_is_relational_with_check_company(&FieldDef::many2one("company_id", "res.company")));
        // explicit check_company=False
        assert!(!field_is_relational_with_check_company(
            &FieldDef::many2many("tag_ids", "x", "a", "b", "c").check_company(false)
        ));
        // check_company is not a parameter of a char field
        assert!(!field_is_relational_with_check_company(&FieldDef::char("code").check_company(true)));
    }
}
