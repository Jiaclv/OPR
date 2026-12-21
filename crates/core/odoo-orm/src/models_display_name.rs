//! Port of `odoo/orm/models.py` lines 1504-1589 — the display name and
//! `name_create` of `BaseModel`: `_compute_display_name` and `name_create`
//! (unit: orm-read).
//!
//! `_search_display_name` and `name_search` (models.py:1520-1622) belong to
//! the search unit (`models_search.rs`, unit orm-search).

use odoo::prelude::*;

use crate::identifiers::Id;
use crate::method::{Method, Params, Ret};
use crate::records::Records;

impl Records {
    /// `_compute_display_name()` (models.py:1504): compute the value of the
    /// `display_name` field — a textual representation of the record. It can
    /// be overridden to change the representation, and made field-dependent
    /// with `@api.depends` and context-dependent with `@api.depends_context`.
    pub async fn _compute_display_name(&self) -> OdooResult<()> {
        if let Some(rec_name) = self.class().rec_name() {
            let field = self.class().get_field(rec_name)?;
            for record in self.iter() {
                // Python: `record.display_name = convert(record[self._rec_name], record)`
                let value = record.get(rec_name).await?;
                let display_name = field.convert_to_display_name(&value, &record).await?;
                record.set("display_name", display_name).await?;
            }
        } else {
            for record in self.iter() {
                // Python: `record.display_name = f"{record._name},{record.id}"`
                let id = record.ids()[0].clone();
                let id_str = match &id {
                    Id::Db(id) => id.to_string(),
                    Id::New(new_id) => new_id.py_str(),
                };
                record
                    .set("display_name", Value::from(format!("{},{id_str}", record.model_name())))
                    .await?;
            }
        }
        Ok(())
    }

    /// `name_create(name)` (models.py:1575): create a new record by calling
    /// `create` with only one value provided: the display name of the new
    /// record. The new record is initialized with any default values
    /// applicable to this model, or provided through the context. Returns the
    /// `(id, display_name)` pair value of the created record.
    pub async fn name_create(&self, name: &str) -> OdooResult<(Id, Value)> {
        let Some(rec_name) = self.class().rec_name() else {
            // Python: `raise NotImplementedError(f"Cannot name_create on {self._name}")`
            return Err(OdooError::internal(format!("Cannot name_create on {}", self.model_name())));
        };
        // Python: `record = self.create({self._rec_name: name})` — `create`
        // belongs to unit orm-crud; the call goes through the method chain,
        // like the Python `self.create(...)`
        let mut vals = Object::new();
        vals.insert(rec_name.to_string(), Value::from(name));
        let record = match self.call("create", &[Value::Object(vals)], &Object::new()).await? {
            Ret::Records(record) => record,
            _ => return Err(OdooError::internal("create() did not return a recordset")),
        };
        // Python: `return record.id, record.display_name`
        let id = record.id()?;
        let display_name = record.get("display_name").await?;
        Ok((id, display_name))
    }
}

// ---------------------------------------------------------------------------
// The registered methods (docs/ORM_DESIGN.md §5).
// ---------------------------------------------------------------------------

crate::method! {
    /// `_compute_display_name()` (models.py:1504). Deviation: the Python
    /// decorator is `@api.depends(lambda self: (self._rec_name,) if
    /// self._rec_name else ())` — a dynamic depends, which the port's static
    /// `MethodFlags.depends` cannot express; the registry composition is in
    /// charge of it (see the status file).
    #[allow(non_snake_case)]
    pub async fn _compute_display_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs._compute_display_name().await?;
        Ok(Ret::None)
    }

    /// `name_create(name)` (models.py:1575): the `(id, display_name)` pair.
    pub async fn name_create(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let name: String = p.get("name", String::new())?;
        p.done()?;
        let (id, display_name) = recs.name_create(&name).await?;
        Ok(Ret::Value(Value::Tuple(vec![id.to_value(), display_name])))
    }
}

/// The base methods of this module, for [`crate::models::base_model_methods`].
pub fn base_methods() -> Vec<Method> {
    vec![Method::new("_compute_display_name", _compute_display_name), Method::new("name_create", name_create).model()]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::environments::Environment;
    use crate::fields::FieldDef;
    use crate::model_class::{MethodChain, ModelClass, ModelMeta};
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

    /// Install the base method chains on a class, plus the given extras —
    /// most-derived first, like the registry composition (the extras stand
    /// for the overrides this fixture provides).
    fn install_base_methods_with(mut class: ModelClass, extras: &[(&'static str, crate::method::MethodFn)]) -> ModelClass {
        let mut chains: indexmap::IndexMap<String, Vec<Method>> = indexmap::IndexMap::new();
        for (name, func) in extras {
            chains.entry(name.to_string()).or_default().push(Method::new(name, *func));
        }
        for method in crate::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for (name, methods) in chains {
            class.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
        }
        class
    }

    /// A registry with `res.partner(name, display_name)`, `_rec_name` unset
    /// (`name` applies), and `res.city(code, display_name)` with
    /// `_rec_name='code'`, plus a `create` stand-in (unit orm-crud).
    fn test_env() -> (Environment, Arc<ModelClass>) {
        let mut registry = Registry::init("test_db_display_name", Vec::new());

        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        class.fields.insert("id".into(), defined("res.partner", FieldDef::id()));
        class.fields.insert("name".into(), defined("res.partner", FieldDef::char("name")));
        class.fields.insert(
            "display_name".into(),
            defined("res.partner", FieldDef::char("display_name").compute("_compute_display_name")),
        );
        let class = Arc::new(install_base_methods_with(class, &[("create", create_with_name)]));
        registry.set_model("res.partner", Arc::clone(&class));

        let mut city = ModelClass::new("res.city", ModelMeta::new("res.city").rec_name("code"));
        city.fields.insert("id".into(), defined("res.city", FieldDef::id()));
        city.fields.insert("code".into(), defined("res.city", FieldDef::char("code")));
        city.fields.insert(
            "display_name".into(),
            defined("res.city", FieldDef::char("display_name").compute("_compute_display_name")),
        );
        registry.set_model("res.city", Arc::new(install_base_methods_with(city, &[("create", create_with_name)])));

        let env = Environment::detached(Arc::new(registry));
        (env, class)
    }

    // `create` of unit orm-crud, standing in for the tests: a new record
    // initialized with the values, whose `display_name` is the value of the
    // `_rec_name` field (what `_compute_display_name` computes).
    crate::method! {
        async fn create_with_name(recs: &Records, args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let vals = args.first().and_then(Value::as_object).cloned().unwrap_or_default();
            let record = recs.new_record(vals.clone(), None, None).await?;
            let rec_name = recs.class().rec_name().unwrap_or("name");
            if let Some(name) = vals.get(rec_name) {
                let display_name = record.class().get_field("display_name").unwrap().clone();
                record.env().cache().set(&record, &display_name, name.clone(), false).await?;
            }
            Ok(Ret::Records(record))
        }
    }

    #[tokio::test]
    async fn test_compute_display_name_with_rec_name() {
        let (env, class) = test_env();
        // two new records with a name: the display name is the name
        let records = Records::new(env.clone(), Arc::clone(&class), vec![Id::New(crate::identifiers::NewId::new()), Id::New(crate::identifiers::NewId::new())]);
        let name_field = class.get_field("name").unwrap().clone();
        for (index, record) in records.iter().enumerate() {
            record.env().cache().set(&record, &name_field, v!(format!("Partner {index}")), false).await.unwrap();
        }
        // the compute machinery runs the compute with the computed field
        // protected (`env.protecting`), which is what lets `record.set` write
        // the cache without the write machinery (unit orm-write)
        let display_name_field = class.get_field("display_name").unwrap().clone();
        env.protecting(vec![(vec![display_name_field], records.clone())], || async {
            records._compute_display_name().await
        })
        .await
        .unwrap();
        for (index, record) in records.iter().enumerate() {
            let display_name = record.get("display_name").await.unwrap();
            assert_eq!(display_name.as_str(), Some(&format!("Partner {index}")[..]));
        }
        // the registered form
        let display_name_field = class.get_field("display_name").unwrap().clone();
        env.protecting(vec![(vec![display_name_field], records.clone())], || async {
            records.call("_compute_display_name", &[], &Object::new()).await.map(|_| ())
        })
        .await
        .unwrap();
        let display_name = records.browse(vec![records.ids()[0].clone()]).get("display_name").await.unwrap();
        assert_eq!(display_name.as_str(), Some("Partner 0"));
    }

    #[tokio::test]
    async fn test_compute_display_name_without_rec_name() {
        // a model without any `name` field nor `_rec_name`: the display name
        // is `"{model},{id}"`
        let mut registry = Registry::init("test_db_display_name_noname", Vec::new());
        let mut class = ModelClass::new("res.sequence", ModelMeta::new("res.sequence"));
        class.fields.insert("id".into(), defined("res.sequence", FieldDef::id()));
        class.fields.insert(
            "display_name".into(),
            defined("res.sequence", FieldDef::char("display_name").compute("_compute_display_name")),
        );
        let class = Arc::new(install_base_methods_with(class, &[]));
        registry.set_model("res.sequence", class.clone());
        let env = Environment::detached(Arc::new(registry));
        // a database record: `set` on a real record goes through `write`
        // (unit orm-write) — use a new id with an origin instead, and run the
        // compute with the field protected, like the compute machinery does
        let record = Records::new(env.clone(), class.clone(), vec![Id::New(crate::identifiers::NewId::with_origin(42))]);
        let display_name_field = class.get_field("display_name").unwrap().clone();
        env.protecting(vec![(vec![display_name_field], record.clone())], || async {
            record._compute_display_name().await
        })
        .await
        .unwrap();
        let display_name = record.get("display_name").await.unwrap();
        assert_eq!(display_name.as_str(), Some("res.sequence,NewId_42"));
        // the registered form
        let display_name_field = class.get_field("display_name").unwrap().clone();
        env.protecting(vec![(vec![display_name_field], record.clone())], || async {
            record.call("_compute_display_name", &[], &Object::new()).await.map(|_| ())
        })
        .await
        .unwrap();
        let display_name = record.get("display_name").await.unwrap();
        assert_eq!(display_name.as_str(), Some("res.sequence,NewId_42"));
    }

    #[tokio::test]
    async fn test_name_create() {
        let (env, class) = test_env();
        let recs = Records::new(env, Arc::clone(&class), Vec::<Id>::new());
        // `create` is the stand-in of unit orm-crud: the new record gets the
        // name, and its display_name is computed from it
        let (id, display_name) = recs.name_create("Alice").await.unwrap();
        assert!(id.is_new());
        assert_eq!(display_name.as_str(), Some("Alice"));
        // the registered form returns the (id, display_name) pair
        let ret = recs.call("name_create", &[v!("Bob")], &Object::new()).await.unwrap();
        let Ret::Value(Value::Tuple(pair)) = ret else { panic!("expected a pair") };
        assert_eq!(pair.len(), 2);
        assert!(pair[0].as_object().is_some(), "a new id travels as a value: {:?}", pair[0]);
        assert_eq!(pair[1].as_str(), Some("Bob"));
    }

    #[tokio::test]
    async fn test_name_create_requires_rec_name() {
        // Python: `raise NotImplementedError(f"Cannot name_create on {self._name}")`
        let mut registry = Registry::init("test_db_display_name_noname2", Vec::new());
        let mut class = ModelClass::new("res.sequence", ModelMeta::new("res.sequence"));
        class.fields.insert("id".into(), defined("res.sequence", FieldDef::id()));
        let class = Arc::new(install_base_methods_with(class, &[]));
        registry.set_model("res.sequence", Arc::clone(&class));
        let env = Environment::detached(Arc::new(registry));
        let recs = Records::new(env, class, Vec::<Id>::new());
        let err = recs.name_create("x").await.unwrap_err();
        assert!(err.to_string().contains("Cannot name_create on res.sequence"), "{err}");
        // the registered form too
        let err = recs.call("name_create", &[v!("x")], &Object::new()).await.unwrap_err();
        assert!(err.to_string().contains("Cannot name_create"), "{err}");
    }

    #[tokio::test]
    async fn test_rec_name_fallback_rules() {
        let (env, class) = test_env();
        // the city declared `_rec_name='code'`
        let city = env.registry().get_model("res.city").unwrap();
        assert_eq!(city.rec_name(), Some("code"));
        // the partner has no explicit `_rec_name`: the `name` field applies
        assert_eq!(class.rec_name(), Some("name"));
    }
}
