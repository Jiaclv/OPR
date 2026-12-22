//! Port of `odoo/orm/models.py` lines 152-196 and 3341-3441 — the company
//! consistency checks of `BaseModel` (unit: orm-search): `to_record_ids`,
//! `check_company_domain_parent_of`, `check_companies_domain_parent_of`,
//! `_check_company_domain` and `_check_company`.
//!
//! The two `*_parent_of` functions are module-level in Python: addons assign
//! them to their model classes (`_check_company_domain =
//! check_company_domain_parent_of`), and the port keeps them as free
//! functions taking the model. `_check_company_domain` may be overridden by
//! addons to return a domain *list*; the port's overrides return the same
//! list through `call`, and `_check_company` parses it with `Domain::new`.

use odoo::prelude::*;

use crate::domains::value::CondValue;
use crate::domains::Domain;
use crate::fields::{FieldArgs, FieldDef};
use crate::identifiers::Id;
use crate::method::{Method, Params, Ret};
use crate::records::Records;

/// `to_record_ids(arg)` (models.py:152): the record ids of ``arg``, which may
/// be a recordset, an integer or a list of integers. A recordset cannot
/// travel in a `Value` (contract §13); the callers that hold a recordset pass
/// its `ids()` values (what `arg.ids` is in Python).
pub fn to_record_ids(arg: &Value) -> Vec<Value> {
    match arg {
        Value::Int(id) => {
            if *id != 0 {
                vec![Value::Int(*id)]
            } else {
                Vec::new()
            }
        }
        Value::Array(items) | Value::Tuple(items) => items.iter().filter(|id_| id_.is_truthy()).cloned().collect(),
        _ => Vec::new(),
    }
}

/// One domain-list leaf `[(field, operator, value)]` as a `Value`.
fn leaf(field: &str, operator: &str, value: Value) -> Value {
    Value::from_vec([Value::from(field), Value::from(operator), value])
}

/// `check_company_domain_parent_of(self, companies)` (models.py:162): a
/// `_check_company_domain` function that lets a record be used if either:
/// - record.company_id = False (which implies that it is shared between all
///   companies), or
/// - record.company_id is a parent of any of the given companies.
///
/// Returns the domain list, as the Python function does.
pub async fn check_company_domain_parent_of(model: &Records, companies: &Value) -> OdooResult<Value> {
    if let Some(companies) = companies.as_str() {
        return Ok(Value::from_vec([
            v!("|"),
            leaf("company_id", "=", Value::Bool(false)),
            leaf("company_id", "parent_of", Value::from(companies)),
        ]));
    }

    let companies = to_record_ids(companies);
    if companies.is_empty() {
        return Ok(Value::from_vec([leaf("company_id", "=", Value::Bool(false))]));
    }

    let parent_ids = company_parent_ids(model, &companies).await?;
    let mut ids = parent_ids;
    ids.push(Value::Bool(false));
    Ok(Value::from_vec([leaf("company_id", "in", Value::from_vec(ids))]))
}

/// `check_companies_domain_parent_of(self, companies)` (models.py:181): a
/// `_check_company_domain` function that lets a record be used if any
/// company in record.company_ids is a parent of any of the given companies.
///
/// Returns the domain list, as the Python function does.
pub async fn check_companies_domain_parent_of(model: &Records, companies: &Value) -> OdooResult<Value> {
    if let Some(companies) = companies.as_str() {
        return Ok(Value::from_vec([leaf("company_ids", "parent_of", Value::from(companies))]));
    }

    let companies = to_record_ids(companies);
    if companies.is_empty() {
        return Ok(v!([]));
    }

    let parent_ids = company_parent_ids(model, &companies).await?;
    Ok(Value::from_vec([leaf("company_ids", "in", Value::from_vec(parent_ids))]))
}

/// The parent ids of the given companies
/// (`rec.parent_path.split('/')[:-1]` over the sudo companies); the
/// `parent_path` read goes through the field machinery of unit orm-read.
async fn company_parent_ids(model: &Records, companies: &[Value]) -> OdooResult<Vec<Value>> {
    let ids: Vec<Id> = companies.iter().filter_map(Value::as_i64).map(Id::Db).collect();
    let records = model.model("res.company").sudo(true).browse(ids);
    let mut parent_ids = Vec::new();
    for record in records.iter() {
        let parent_path = record.get("parent_path").await?;
        let Some(parent_path) = parent_path.as_str() else { continue };
        // Python: rec.parent_path.split('/')[:-1]
        let labels: Vec<&str> = parent_path.split('/').collect();
        if labels.is_empty() {
            continue;
        }
        for label in &labels[..labels.len() - 1] {
            if let Ok(id) = label.parse::<i64>() {
                parent_ids.push(Value::Int(id));
            }
        }
    }
    Ok(parent_ids)
}

impl Records {
    /// `_check_company_domain(companies)` (models.py:3341): the domain to be
    /// used for company consistency between records regarding this model.
    ///
    /// The `companies` parameter of Python accepts a recordset, a list, a
    /// tuple, an int or an `unquote` expression; the port's `Value` carries
    /// ids (a recordset cannot travel, contract §13) — for the `unquote`
    /// import-machinery form, use [`Records::check_company_domain_unquoted`],
    /// as a plain string is indistinguishable from an expression.
    pub fn check_company_domain(&self, companies: &Value) -> OdooResult<Domain> {
        if !companies.is_truthy() {
            return Ok(Domain::condition("company_id", "=", CondValue::Value(Value::Bool(false))));
        }
        let ids = to_record_ids(companies);
        let mut ids = ids;
        ids.push(Value::Bool(false));
        Ok(Domain::condition("company_id", "in", CondValue::Value(Value::from_vec(ids))))
    }

    /// The `unquote` form of [`Records::check_company_domain`]
    /// (models.py:3350): `Domain('company_id', 'in',
    /// unquote(f'{companies} + [False]'))` — the expression is resolved by
    /// the import machinery at run time; the port keeps it as a string value.
    pub fn check_company_domain_unquoted(&self, expression: &str) -> OdooResult<Domain> {
        let _ = self;
        Ok(Domain::condition(
            "company_id",
            "in",
            CondValue::Value(Value::from(format!("{expression} + [False]"))),
        ))
    }

    /// `_check_company(fnames=None)` (models.py:3353): check the companies of
    /// the values of the given field names. Raises a `UserError` if the
    /// `company_id` of the value of any field is not in
    /// `[False, self.company_id]` (or `self` for `res.company`).
    pub async fn check_company(&self, fnames: Option<&[&str]>) -> OdooResult<()> {
        // Python: `if fnames is None or {'company_id', 'company_ids'} &
        // set(fnames): fnames = self._fields`
        let fnames: Vec<String> = match fnames {
            Some(fnames)
                if !fnames.iter().any(|name| *name == "company_id" || *name == "company_ids") =>
            {
                fnames.iter().map(|name| name.to_string()).collect()
            }
            _ => self.class().fields.keys().cloned().collect(),
        };

        let mut regular_fields: Vec<String> = Vec::new();
        let mut property_fields: Vec<String> = Vec::new();
        for name in &fnames {
            let Some(field) = self.class().field(name) else {
                // Python: `self._fields[name]` raises for an unknown field
                return Err(OdooError::internal(format!(
                    "Invalid field {name:?} on model {:?}",
                    self.model_name()
                )));
            };
            if field_is_relational_with_check_company(field) {
                if !field.company_dependent {
                    regular_fields.push(name.clone());
                } else {
                    property_fields.push(name.clone());
                }
            }
        }

        if regular_fields.is_empty() && property_fields.is_empty() {
            return Ok(());
        }

        let mut inconsistencies: Vec<(Records, String, Records)> = Vec::new();
        for record in self.iter() {
            // The first part of the check verifies that all records linked
            // via relation fields are compatible with the company of the
            // origin document.
            if !regular_fields.is_empty() {
                let companies: Option<Records> = if self.model_name() == "res.company" {
                    Some(record.clone())
                } else if self.contains_field("company_id") {
                    Some(record.recs("company_id").await?)
                } else if self.contains_field("company_ids") {
                    Some(record.recs("company_ids").await?)
                } else {
                    log::warn!(
                        "Skipping a company check for model {}. Its fields {:?} are set as company-dependent, \
                         but the model doesn't have a `company_id` or `company_ids` field!",
                        self.model_name(),
                        regular_fields,
                    );
                    None
                };
                if let Some(companies) = companies {
                    let companies_value = Value::from_vec(companies.ids().iter().map(Id::to_value).collect::<Vec<_>>());
                    for name in &regular_fields {
                        let corecords = record.sudo(true).recs(name).await?;
                        if !corecords.is_empty() {
                            let domain = check_company_domain_of(&corecords, &companies_value).await?;
                            if !domain.is_true() {
                                let filtered = corecords
                                    .with_context(vals! {"active_test": false})
                                    .filtered_domain(&domain)
                                    .await?;
                                if corecords != filtered {
                                    inconsistencies.push((record.clone(), name.clone(), corecords));
                                }
                            }
                        }
                    }
                }
            }
            // The second part of the check (for property / company-dependent
            // fields) verifies that the records linked via those relation
            // fields are compatible with the company that owns the property
            // value.
            let company = self.env().company().await?;
            let company_value = Value::from_vec(company.ids().iter().map(Id::to_value).collect::<Vec<_>>());
            for name in &property_fields {
                let corecords = record.sudo(true).recs(name).await?;
                if !corecords.is_empty() {
                    let domain = check_company_domain_of(&corecords, &company_value).await?;
                    if !domain.is_true() {
                        let filtered = corecords
                            .with_context(vals! {"active_test": false})
                            .filtered_domain(&domain)
                            .await?;
                        if corecords != filtered {
                            inconsistencies.push((record.clone(), name.clone(), corecords));
                        }
                    }
                }
            }
        }

        if inconsistencies.is_empty() {
            return Ok(());
        }
        let mut lines = vec!["Uh-oh! You’ve got some company inconsistencies here:".to_string()];
        for (record, name, corecords) in inconsistencies.iter().take(5) {
            // Python: field = self.env['ir.model.fields']._get(self._name, name)
            let ret = self
                .env()
                .model("ir.model.fields")
                .call("_get", &[Value::from(self.model_name()), Value::from(name.as_str())], &Object::new())
                .await?;
            let Ret::Records(field) = ret else {
                return Err(OdooError::internal("ir.model.fields._get did not return a record"));
            };
            let field_description = field.get("field_description").await?.to_string();
            let field_name = field.get("name").await?.to_string();
            let record_display_name = record.get("display_name").await?.to_string();
            // values: ", ".join(repr(rec.display_name) for rec in corecords)
            let mut values = Vec::new();
            for corecord in corecords.iter() {
                values.push(cordone_display_name(&corecord).await?);
            }
            let values = values.join(", ");
            let (message, companies) = if record.model_name() == "res.company" {
                (CompaniesMessage::RecordIsCompany, record.clone())
            } else if corecords == record && name == "company_id" {
                (CompaniesMessage::RootCompany, record.recs("company_id").await?)
            } else {
                let companies = if record.contains_field("company_id") {
                    record.recs("company_id").await?
                } else {
                    record.recs("company_ids").await?
                };
                (CompaniesMessage::RecordBelongs, companies)
            };
            let mut company_names = Vec::new();
            for company in companies.iter() {
                company_names.push(company.get("display_name").await?.to_string());
            }
            let company_names = company_names.join(", ");
            let line = match message {
                CompaniesMessage::RecordIsCompany => format!(
                    "- Record is company “{company_names}” while “{field_description}” \
                     ({field_name}: {values}) belongs to another company."
                ),
                CompaniesMessage::RootCompany => format!(
                    "- Only a root company can be set on “{record_display_name}”. Currently set to \
                     “{company_names}”"
                ),
                CompaniesMessage::RecordBelongs => format!(
                    "- “{record_display_name}” belongs to company “{company_names}” while \
                     “{field_description}” ({field_name}: {values}) belongs to another company."
                ),
            };
            lines.push(line);
        }
        lines.push("To avoid a mess, no company crossover is allowed!".to_string());
        Err(OdooError::user(lines.join("\n")))
    }
}

/// Which of the three `_lt` message templates of `_check_company`
/// (models.py:3421-3423) applies to an inconsistency.
enum CompaniesMessage {
    /// `company_msg` — the record is a `res.company`.
    RecordIsCompany,
    /// `root_company_msg` — `record == corecords and name == 'company_id'`.
    RootCompany,
    /// `record_msg` — the general case.
    RecordBelongs,
}

/// `repr(rec.display_name)` for the error message (models.py:3438).
async fn cordone_display_name(record: &Records) -> OdooResult<String> {
    Ok(record.get("display_name").await?.py_repr())
}

/// `field.relational and field.check_company` (models.py:3374).
fn field_is_relational_with_check_company(field: &FieldDef) -> bool {
    let check_company = match &field.args {
        FieldArgs::Many2one { check_company, .. }
        | FieldArgs::One2many { check_company, .. }
        | FieldArgs::Many2many { check_company, .. } => check_company.as_ref().copied().unwrap_or(false),
        _ => false,
    };
    field.ty.is_relational() && check_company
}

/// `corecords._check_company_domain(companies)` — through the method chain,
/// so that addons' overrides run; the override returns a domain list, which
/// the port parses with `Domain::new`.
async fn check_company_domain_of(corecords: &Records, companies: &Value) -> OdooResult<Domain> {
    let ret = corecords
        .call("_check_company_domain", &[companies.clone()], &Object::new())
        .await?;
    match ret {
        Ret::Value(domain) => Domain::new(&domain),
        Ret::Records(_) => Err(OdooError::internal(
            "_check_company_domain did not return a domain (a recordset cannot be a domain, contract §13)",
        )),
        Ret::None => Err(OdooError::internal("_check_company_domain did not return a domain")),
    }
}

// ---------------------------------------------------------------------------
// The registered methods (docs/ORM_DESIGN.md §5).
// ---------------------------------------------------------------------------

crate::method! {
    /// `_check_company_domain(companies)` (models.py:3341): the domain, in
    /// its legacy list form.
    pub async fn _check_company_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let companies: Value = p.get("companies", Value::Null)?;
        p.done()?;
        let domain = recs.check_company_domain(&companies)?;
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }

    /// `_check_company(fnames=None)` (models.py:3353).
    pub async fn _check_company(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fnames: Option<Vec<String>> = p.opt("fnames")?;
        p.done()?;
        let names = fnames.as_deref().map(|names| names.iter().map(String::as_str).collect::<Vec<_>>());
        recs.check_company(names.as_deref()).await?;
        Ok(Ret::None)
    }
}

/// The base methods of this module, for [`crate::models::base_model_methods`].
pub fn base_methods() -> Vec<Method> {
    vec![
        Method::new("_check_company_domain", _check_company_domain),
        Method::new("_check_company", _check_company),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::environments::Environment;
    use crate::model_class::{MethodChain, ModelClass, ModelMeta};
    use crate::registry::Registry;
    use std::sync::Arc;

    /// Set the field up on its model (`Field._setup_attrs__`).
    fn defined(model: &str, field: FieldDef) -> FieldDef {
        let name = field.name.clone();
        let mut field = field;
        field.setup_attrs(model, &name);
        field
    }

    /// A registry with `res.partner(company_id, company_ids, other_id)` and
    /// `res.company(name, partner_id)`.
    fn test_env() -> (Environment, Arc<ModelClass>) {
        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        class.fields.insert("id".into(), defined("res.partner", FieldDef::id()));
        class.fields.insert("name".into(), defined("res.partner", FieldDef::char("name")));
        class.fields.insert(
            "company_id".into(),
            defined("res.partner", FieldDef::many2one("company_id", "res.company").store(true)),
        );
        class.fields.insert(
            "company_ids".into(),
            defined(
                "res.partner",
                FieldDef::many2many("company_ids", "res.company", "res_company_partner_rel", "partner_id", "company_id"),
            ),
        );
        class.fields.insert(
            "other_id".into(),
            defined(
                "res.partner",
                FieldDef::many2one("other_id", "res.company").store(true).check_company(true),
            ),
        );
        let mut companies = ModelClass::new("res.company", ModelMeta::new("res.company"));
        companies.fields.insert("id".into(), defined("res.company", FieldDef::id()));
        companies.fields.insert("name".into(), defined("res.company", FieldDef::char("name")));
        companies.fields.insert("active".into(), defined("res.company", FieldDef::boolean("active")));
        let mut registry = Registry::init("company_test_db", Vec::new());
        let class = Arc::new(install_base_methods(class));
        registry.set_model("res.partner", Arc::clone(&class));
        registry.set_model("res.company", Arc::new(install_base_methods(companies)));
        (Environment::detached(Arc::new(registry)), class)
    }

    /// Install the base method chains on a class.
    fn install_base_methods(mut class: ModelClass) -> ModelClass {
        let mut chains: indexmap::IndexMap<String, Vec<Method>> = indexmap::IndexMap::new();
        for method in crate::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for (name, methods) in chains {
            class.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
        }
        class
    }

    /// One domain-list leaf, like the module-level helper.
    fn leaf(field: &str, operator: &str, value: Value) -> Value {
        Value::from_vec([Value::from(field), Value::from(operator), value])
    }

    #[test]
    fn test_to_record_ids() {
        // an int: `[arg]` when truthy, `[]` otherwise
        assert_eq!(to_record_ids(&v!(7)), vec![v!(7)]);
        assert_eq!(to_record_ids(&v!(0)), Vec::<Value>::new());
        // an iterable: the truthy ids
        assert_eq!(to_record_ids(&v!([1, 0, 2])), vec![v!(1), v!(2)]);
        assert_eq!(to_record_ids(&v!((3,))), vec![v!(3)]);
        // anything else (the recordset branch takes `.ids` upstream)
        assert_eq!(to_record_ids(&Value::Null), Vec::<Value>::new());
        assert_eq!(to_record_ids(&v!(false)), Vec::<Value>::new());
    }

    #[tokio::test]
    async fn test_check_company_domain() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), ());
        // falsy companies: company_id = False
        let domain = recs.check_company_domain(&v!([])).unwrap();
        assert_eq!(domain.iter_legacy(), vec![leaf("company_id", "=", v!(false))]);
        assert_eq!(
            recs.check_company_domain(&v!(false)).unwrap().iter_legacy(),
            vec![leaf("company_id", "=", v!(false))]
        );
        // ids: company_id in ids + [False]
        let domain = recs.check_company_domain(&v!([1, 2])).unwrap();
        assert_eq!(domain.iter_legacy(), vec![leaf("company_id", "in", v!([1, 2, false]))]);
        let domain = recs.check_company_domain(&v!(5)).unwrap();
        assert_eq!(domain.iter_legacy(), vec![leaf("company_id", "in", v!([5, false]))]);
        // the unquoted form keeps the expression
        let domain = recs.check_company_domain_unquoted("company_ids").unwrap();
        assert_eq!(domain.iter_legacy(), vec![leaf("company_id", "in", v!("company_ids + [False]"))]);
        // the registered form
        let ret = recs.call("_check_company_domain", &[v!([1, 2])], &Object::new()).await.unwrap();
        let Ret::Value(domain) = ret else { panic!("expected a value") };
        assert_eq!(domain, Value::from_vec([leaf("company_id", "in", v!([1, 2, false]))]));
    }

    /// The `parent_of` domain builders read `parent_path` from the database
    /// — the read fails on the connection-less cursor of the tests.
    #[tokio::test]
    async fn test_check_company_domain_parent_of_needs_parent_path() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), ());
        let result = check_company_domain_parent_of(&recs, &v!([1])).await;
        assert!(result.is_err(), "the parent_path read needs a database");
    }

    #[tokio::test]
    async fn test_check_company_domain_parent_of_shapes() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), ());
        // a string of ids: the `parent_of` domain (Python: isinstance(str))
        let domain = check_company_domain_parent_of(&recs, &v!("1,2")).await.unwrap();
        assert_eq!(
            domain,
            Value::from_vec([
                v!("|"),
                leaf("company_id", "=", v!(false)),
                leaf("company_id", "parent_of", v!("1,2")),
            ])
        );
        // falsy companies: company_id = False
        let domain = check_company_domain_parent_of(&recs, &v!([])).await.unwrap();
        assert_eq!(domain, Value::from_vec([leaf("company_id", "=", v!(false))]));
        // the companies variant
        let domain = check_companies_domain_parent_of(&recs, &v!("1,2")).await.unwrap();
        assert_eq!(domain, Value::from_vec([leaf("company_ids", "parent_of", v!("1,2"))]));
        let domain = check_companies_domain_parent_of(&recs, &v!([])).await.unwrap();
        assert_eq!(domain, v!([]));
        // the int ids need the parent_path read — covered by the panic test
        let _ = class;
    }

    #[tokio::test]
    async fn test_check_company_without_check_company_fields() {
        // an explicit fnames list without a check_company field nor the
        // company fields: no field to check, an immediate return
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1)]);
        recs.check_company(Some(&["name"])).await.unwrap();
        // the registered form
        recs.call("_check_company", &[], &vals! {"fnames": v!(["name"])}).await.unwrap();
        // an unknown field is refused
        let err = recs.check_company(Some(&["nope"])).await.unwrap_err();
        assert!(err.to_string().contains("Invalid field \"nope\" on model"), "{err}");
    }

    /// Without explicit fnames (or with the company fields in the list), all
    /// the fields are checked — including `other_id`, which is read per
    /// record (`record.sudo()[name]`): the field read fetches from the
    /// database (unit orm-read), which fails on the connection-less cursor.
    #[tokio::test]
    #[should_panic(expected = "Cursor already closed")]
    async fn test_check_company_needs_the_field_values() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1)]);
        recs.check_company(None).await.unwrap();
    }

    /// `_check_company` with only `company_id` in fnames still checks all
    /// the fields (models.py:3367: the company fields extend the list), so
    /// the database is reached.
    #[tokio::test]
    #[should_panic(expected = "Cursor already closed")]
    async fn test_check_company_fnames_extend_company_fields() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1)]);
        recs.check_company(Some(&["company_id"])).await.unwrap();
    }

    /// A `check_company` field is read per record (`record.sudo()[name]`)
    /// — the field read fetches from the database.
    #[tokio::test]
    #[should_panic(expected = "Cursor already closed")]
    async fn test_check_company_explicit_check_company_field() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1)]);
        recs.check_company(Some(&["other_id", "company_ids"])).await.unwrap();
    }

    /// The error path builds the message through `ir.model.fields._get` and
    /// the display names of the records — reachable only once orm-read and
    /// the base addon are landed. Listed as `#[ignore]` (needs PostgreSQL
    /// and the base addon's models).
    #[tokio::test]
    #[ignore = "needs PostgreSQL and the base addon (ir.model.fields, display_name)"]
    async fn test_check_company_inconsistency_error() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1)]);
        recs.check_company(Some(&["other_id", "company_ids"])).await.unwrap_err();
    }
}
