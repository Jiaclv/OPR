//! Port of `odoo/orm/models.py` lines 4965-5045 - the duplication of records:
//! `copy_data` and `copy` (unit: orm-crud).
//!
//! Python keeps the already-copied records in a `defaultdict(set)` stored in
//! the context under `__copy_data_seen`, mutated in place while the recursion
//! runs. The port's contexts are immutable values, so the seen map is threaded
//! through the recursive `copy_data` calls with `with_context` instead: each
//! recursion level reads the map from its own context (see the status file,
//! Deviations).
//!
//! `field.copy` in Python may be a callable; the port's `FieldDef` carries a
//! bool (`copy`), so the callable form has no equivalent (see the status file).

use odoo::prelude::*;

use crate::fields::FieldDef;
use crate::identifiers::Id;
use crate::method::{Method, Params, Ret};
use crate::model_class::ModelClass;
use crate::records::Records;

/// The key of the seen map in the context (models.py:4975).
const COPY_DATA_SEEN: &str = "__copy_data_seen";

impl Records {
    /// `copy_data(default=None)` (models.py:4965): copy given record's data
    /// with all its fields values.
    ///
    /// :param default: field values to override in the original values of the
    ///     copied record
    /// :return: list of dictionaries containing all the field values (`None`
    ///     for the records already seen in the recursion)
    pub async fn copy_data(&self, default: Option<Object>) -> OdooResult<Vec<Option<Object>>> {
        let default = default.unwrap_or_default();
        // avoid recursion through already copied records in case of circular
        // relationship
        let seen = seen_from_context(self.env().context());
        self.copy_data_inner(default, seen).await
    }

    /// The body of `copy_data`, with the seen map threaded explicitly (Python
    /// mutates the context map in place; see the module docs).
    async fn copy_data_inner(
        &self,
        default: Object,
        seen: Vec<(String, Vec<Id>)>,
    ) -> OdooResult<Vec<Option<Object>>> {
        let class = self.class();
        let env = self.env();
        let mut vals_list = Vec::with_capacity(self.len());

        // build a black list of fields that should not be copied
        let blacklist = copy_blacklist(env, class, &default);
        let fields_to_copy: Vec<&FieldDef> = class
            .fields
            .values()
            .filter(|field| {
                field.copy == Some(true)
                    && !default.contains_key(&field.name)
                    && !blacklist.contains(&field.name)
            })
            .collect();
        let active_langs = res_lang_active_codes(env).await?;

        let mut seen = seen;
        for record in self.iter() {
            let model_name = record.model_name().to_string();
            let record_id = record.id()?;
            let position = seen.iter().position(|(name, _)| *name == model_name);
            let position = match position {
                Some(position) => position,
                None => {
                    seen.push((model_name.clone(), Vec::new()));
                    seen.len() - 1
                }
            };
            if seen[position].1.contains(&record_id) {
                vals_list.push(None);
                continue;
            }
            seen[position].1.push(record_id);

            let mut vals = default.clone();

            for field in &fields_to_copy {
                let name = &field.name;
                if matches!(field.ty, crate::fields::FieldType::One2many) {
                    // duplicate following the order of the ids for
                    // deterministic pairing. The lines are duplicated using the
                    // wrong (old) parent, but then are reassigned to the
                    // correct one thanks to the (Command.CREATE, 0, ...)
                    let lines = record.recs(name).await?.sorted(Some("id"), false).await?;
                    // thread the updated seen map through the recursion
                    let lines = lines.with_context(vals! {"__copy_data_seen": seen_value(&seen)});
                    let ret = lines.call("copy_data", &[], &Object::new()).await?;
                    let line_vals = match ret {
                        Ret::Value(value) => value.as_slice().map(<[Value]>::to_vec).unwrap_or_default(),
                        _ => {
                            return Err(OdooError::internal(
                                "copy_data did not return a list of values",
                            ))
                        }
                    };
                    let mut commands = Vec::new();
                    for line in line_vals {
                        let line = Object::from_value(&line)?;
                        if line.is_empty() {
                            continue;
                        }
                        // the command triple travels as `[code, 0, values]`
                        commands.push(Value::from_vec(vec![
                            Value::from(crate::commands::Command::Create.code()),
                            Value::Int(0),
                            Value::Object(line),
                        ]));
                    }
                    vals.insert(name.clone(), Value::from_vec(commands));
                } else if matches!(field.ty, crate::fields::FieldType::Many2many) {
                    // copy only links that we can read, otherwise the write
                    // will fail
                    let related = record.recs(name).await?;
                    let readable = filtered_access_read(&related).await?;
                    commands_set(&mut vals, name, readable.int_ids()?);
                } else if field.is_translated() {
                    vals.insert(name.clone(), translated_copy_value(field, &record, &active_langs).await?);
                } else {
                    let value = record.get(name).await?;
                    vals.insert(name.clone(), field.convert_to_write(&value, &record).await?);
                }
            }

            vals_list.push(Some(vals));
        }

        Ok(vals_list)
    }

    /// `copy(default=None)` (models.py:5036): duplicate record ``self``
    /// updating it with default values.
    ///
    /// :param default: dictionary of field values to override in the original
    ///     values of the copied record, e.g:
    ///     ``{'field_name': overridden_value, ...}``
    /// :returns: new records
    pub async fn copy(&self, default: Option<Object>) -> OdooResult<Records> {
        let vals_list = self
            .with_context(vals! {"active_test": false})
            .copy_data(default)
            .await?;
        // `copy_data` yields `None` only for a record seen twice, which cannot
        // happen inside one recordset (ids are unique)
        let vals_list: Vec<Object> = vals_list.into_iter().flatten().collect();
        Box::pin(self.create(vals_list)).await
    }
}

/// The blacklist of `copy_data` (models.py:4978-4991): the magic columns, the
/// parent path, the `_inherits` parent fields, and - when the parent field is
/// given in ``default`` - the parent fields not redefined on ``self``.
fn copy_blacklist(env: &crate::environments::Environment, class: &ModelClass, default: &Object) -> Vec<String> {
    let mut blacklist: Vec<String> = crate::models_write::MAGIC_COLUMNS
        .iter()
        .map(|name| name.to_string())
        .chain(std::iter::once("parent_path".to_string()))
        .collect();
    // the fields of ``self`` that are not inherited (the whitelist)
    let whitelist: Vec<&str> = class
        .fields
        .values()
        .filter(|field| !field.inherited)
        .map(|field| field.name.as_str())
        .collect();
    let mut blacklist_stack = vec![class.clone()];
    while let Some(current) = blacklist_stack.pop() {
        for (parent_model, parent_field) in &current.inherits {
            if !blacklist.contains(parent_field) {
                blacklist.push(parent_field.clone());
            }
            if default.contains_key(parent_field) {
                // all the fields of 'parent_model' are given by the record:
                // default[parent_field], except the ones redefined in self
                let Ok(parent_class) = env.registry().get_model(parent_model) else { continue };
                for name in parent_class.fields.keys() {
                    if !whitelist.contains(&name.as_str()) && !blacklist.contains(name) {
                        blacklist.push(name.clone());
                    }
                }
            } else if let Ok(parent_class) = env.registry().get_model(parent_model) {
                blacklist_stack.push(parent_class.as_ref().clone());
            }
        }
    }
    blacklist
}

/// `active_langs = self.env['res.lang']._get_active_by('code')`
/// (models.py:4996): the codes of the active languages - a method of the
/// `res.lang` model (the `base` addon).
async fn res_lang_active_codes(env: &crate::environments::Environment) -> OdooResult<Vec<String>> {    let ret = env
        .model("res.lang")
        .call("_get_active_by", &[Value::from("code")], &Object::new())
        .await?;
    let value = match ret {
        Ret::Value(value) => value,
        _ => return Err(OdooError::internal("_get_active_by did not return a value")),
    };
    Ok(value
        .as_object()
        .map(|object| object.keys().cloned().collect())
        .unwrap_or_default())
}

/// `record[name]._filtered_access('read').ids` (models.py:5018) - the access
/// filtering of unit orm-access (`models_access.rs`).
async fn filtered_access_read(recs: &Records) -> OdooResult<Records> {
    recs.filtered_access("read").await
}

/// `Command.set(ids)` as a value: the command triple travels as
/// `[Command::Set.code(), 0, ids]`.
fn commands_set(vals: &mut Object, name: &str, ids: Vec<i64>) {
    vals.insert(
        name.to_string(),
        Value::from_vec(vec![
            Value::from(crate::commands::Command::Set.code()),
            Value::Int(0),
            Value::from_vec(ids),
        ]),
    );
}

/// `translations = record._get_stored_translations(name)` and the
/// `translations.normalize(...)` / `translations.translated(...)` calls
/// (models.py:5020-5028) - the stored translations come from unit orm-read
/// (`models_translations.rs`), the StoredTranslations methods from
/// odoo-modules (translate.rs, unit modules-translate). Returns `False` (as a
/// value) when the record has no stored translations.
async fn translated_copy_value(
    field: &FieldDef,
    record: &Records,
    active_langs: &[String],
) -> OdooResult<Value> {
    let Some(translations) = record._get_stored_translations(&field.name).await? else {
        return Ok(Value::Bool(false));
    };
    // Python: `translations.normalize(record.env, field)` when `field.translate
    // is True`, else `translations.translated(record.env, field, 'en_US',
    // {lang: {} for lang in active_langs})`
    let _ = (field, active_langs, translations);
    todo!("TODO(port): models.py:5024 uses StoredTranslations.normalize/translated (odoo-modules translate.rs, unit modules-translate)")
}

/// The seen map carried in the context (Python: `defaultdict(set)`): the model
/// names and the ids already copied.
fn seen_from_context(context: &Object) -> Vec<(String, Vec<Id>)> {
    match context.get(COPY_DATA_SEEN) {
        Some(value) => value
            .as_object()
            .map(|object| {
                object
                    .iter()
                    .map(|(name, ids)| {
                        (
                            name.clone(),
                            ids.as_slice()
                                .unwrap_or_default()
                                .iter()
                                .filter_map(|id| Id::from_value(id).ok())
                                .collect(),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default(),
        None => Vec::new(),
    }
}

/// The seen map as a context value (a dict of model name to id list).
fn seen_value(seen: &[(String, Vec<Id>)]) -> Value {
    let mut object = Object::new();
    for (name, ids) in seen {
        object.insert(name.clone(), Value::from_vec(ids.iter().map(Id::to_value)));
    }
    Value::Object(object)
}

// ---------------------------------------------------------------------------
// The registered methods (docs/ORM_DESIGN.md 5).
// ---------------------------------------------------------------------------

crate::method! {
    /// `copy_data(default=None)` (models.py:4965): the list of value dicts
    /// (or `null` for the records already seen in the recursion).
    pub async fn copy_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let default: Option<Object> = p.opt("default")?;
        p.done()?;
        let vals_list = recs.copy_data(default).await?;
        let rows = vals_list
            .into_iter()
            .map(|vals| match vals {
                Some(vals) => Value::Object(vals),
                None => Value::Null,
            })
            .collect::<Vec<_>>();
        Ok(Ret::Value(Value::from_vec(rows)))
    }

    /// `copy(default=None)` (models.py:5036): the new records.
    pub async fn copy(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let default: Option<Object> = p.opt("default")?;
        p.done()?;
        let records = recs.copy(default).await?;
        Ok(Ret::Records(records))
    }
}

/// The base methods of this module, for [`crate::models::base_model_methods`].
pub fn base_methods() -> Vec<Method> {
    vec![Method::new("copy_data", copy_data), Method::new("copy", copy)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::environments::Environment;
    use crate::fields::FieldDef;
    use crate::model_class::{MethodChain, ModelMeta};
    use crate::registry::Registry;
    use std::sync::Arc;

    /// Set the field up on its model (`Field._setup_attrs__`), like the
    /// registry composition does.
    fn defined(model: &str, field: FieldDef) -> FieldDef {
        let name = field.name.clone();
        let mut field = field;
        field.setup_attrs(model, &name);
        field
    }

    /// A registry with `res.partner(name, active)` and `res.user` delegating to
    /// `res.partner` through `partner_id`, and the base method chains.
    fn test_env() -> (Environment, Arc<ModelClass>) {
        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        class.fields.insert("id".into(), defined("res.partner", FieldDef::id()));
        class.fields
            .insert("active".into(), defined("res.partner", FieldDef::boolean("active").store(true)));
        class.fields.insert("name".into(), defined("res.partner", FieldDef::char("name").store(true)));
        class.fields.insert(
            "partner_id".into(),
            defined("res.partner", FieldDef::many2one("partner_id", "res.partner").store(true)),
        );
        let mut user = ModelClass::new("res.users", ModelMeta::new("res.users"));
        user.fields.insert("id".into(), defined("res.users", FieldDef::id()));
        user.fields.insert("name".into(), defined("res.users", FieldDef::char("name")));
        user.inherits.insert("res.partner".to_string(), "partner_id".to_string());
        let mut registry = Registry::init("test_db", Vec::new());
        let class = Arc::new(install_base_methods(class));
        registry.set_model("res.partner", Arc::clone(&class));
        registry.set_model("res.users", Arc::new(install_base_methods(user)));
        // copy_data reads the active languages through res.lang (the base
        // addon provides the model); the empty class makes `env['res.lang']`
        // resolve, the `_get_active_by` call is what fails
        registry.set_model("res.lang", Arc::new(install_base_methods(ModelClass::new("res.lang", ModelMeta::new("res.lang")))));
        (Environment::detached(Arc::new(registry)), class)
    }

    /// Install the BaseModel method chains on a model class, like the registry
    /// composition does.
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

    #[test]
    fn test_copy_blacklist() {
        let (env, class) = test_env();
        // the magic columns and parent_path are never copied
        let blacklist = copy_blacklist(&env, &class, &Object::new());
        for name in crate::models_write::MAGIC_COLUMNS {
            assert!(blacklist.contains(&name.to_string()), "{name} not blacklisted");
        }
        assert!(blacklist.contains(&"parent_path".to_string()));
        // res.partner has no _inherits: nothing more
        assert_eq!(blacklist.len(), crate::models_write::MAGIC_COLUMNS.len() + 1);
        // a delegating model blacklists the parent field
        let users = env.registry().get_model("res.users").unwrap();
        let blacklist = copy_blacklist(&env, &users, &Object::new());
        assert!(blacklist.contains(&"partner_id".to_string()));
        // ... and when the parent field is given in default, all the parent
        // fields not redefined on self are blacklisted too (models.py:4987)
        let default = vals! {"partner_id": 1};
        let blacklist = copy_blacklist(&env, &users, &default);
        assert!(blacklist.contains(&"active".to_string()), "parent field 'active' not blacklisted");
        // `name` is redefined on res.users: it stays copyable
        assert!(!blacklist.contains(&"name".to_string()));
    }

    #[test]
    fn test_seen_map_roundtrip() {
        // the seen map travels as a context value
        let seen = vec![
            ("res.partner".to_string(), vec![Id::Db(1), Id::Db(2)]),
            ("res.users".to_string(), vec![Id::Db(7)]),
        ];
        let context = vals! {"__copy_data_seen": seen_value(&seen)};
        assert_eq!(seen_from_context(&context), seen);
        // no key: an empty map (Python: a fresh defaultdict(set))
        assert!(seen_from_context(&Object::new()).is_empty());
    }

    /// `copy_data` reads the active languages through `res.lang` (models.py:4996,
    /// the `base` addon) - the call fails on an empty registry, after the
    /// blacklist and the copyable fields were computed.
    #[tokio::test]
    async fn test_copy_data_needs_res_lang() {
        let (env, class) = test_env();
        let recs = Records::new(env, class, vec![Id::Db(1)]);
        let err = recs.copy_data(None).await.unwrap_err();
        assert!(err.to_string().contains("_get_active_by"), "{err}");
        // the registered form
        let err = recs.call("copy_data", &[], &Object::new()).await.unwrap_err();
        assert!(err.to_string().contains("_get_active_by"), "{err}");
    }

    /// `copy` goes through `copy_data` (models.py:5044), so it fails on the
    /// same `res.lang` lookup.
    #[tokio::test]
    async fn test_copy_needs_res_lang() {
        let (env, class) = test_env();
        let recs = Records::new(env, class, vec![Id::Db(1)]);
        let err = recs.copy(None).await.unwrap_err();
        assert!(err.to_string().contains("_get_active_by"), "{err}");
    }

    /// `copy` on an empty recordset still runs `copy_data`, which reads the
    /// active languages through `res.lang` (models.py:4996, called before the
    /// record loop) - so it fails the same way here.
    #[tokio::test]
    async fn test_copy_empty_recordset_needs_res_lang() {
        let (env, class) = test_env();
        let recs = Records::new(env, class, Vec::<Id>::new());
        let err = recs.copy(None).await.unwrap_err();
        assert!(err.to_string().contains("_get_active_by"), "{err}");
    }
}
