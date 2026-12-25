//! Port of `odoo/addons/utm/models/utm_mixin.py` (259 lines): the `utm.mixin`
//! abstract model — the tracking fields, the request-cookie defaults and the
//! find-or-create / unique-name helpers the UTM models share.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::LazyLock;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::domains::Domain;
use odoo_orm::fields::{FieldDef, FieldType, SelectionSpec};
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

use regex::Regex;

/// `utm.mixin` (utm_mixin.py:13, a `models.AbstractModel`): mixin class for
/// objects which can be tracked by marketing.
pub struct UtmMixin;

impl ModelDef for UtmMixin {
    fn module(&self) -> &'static str {
        "utm"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("utm.mixin").abstract_().description("UTM Mixin")
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2one("campaign_id", "utm.campaign")
                .string("Campaign")
                .index(odoo_orm::fields::IndexSpec::BTreeNotNull)
                .help("This is a name that helps you keep track of your different campaign efforts, e.g. Fall_Drive, Christmas_Special"),
            FieldDef::many2one("source_id", "utm.source")
                .string("Source")
                .index(odoo_orm::fields::IndexSpec::BTreeNotNull)
                .help("This is the source of the link, e.g. Search Engine, another domain, or name of email list"),
            FieldDef::many2one("medium_id", "utm.medium")
                .string("Medium")
                .index(odoo_orm::fields::IndexSpec::BTreeNotNull)
                .help("This is the method of delivery, e.g. Postcard, Email, or Banner Ad"),
            // This is the (optional) reference to the originating record
            // (e.g: the social post, the mailing) — will be used extensively
            // for statistics (e.g: how many leads did this mailing generate)
            FieldDef::reference("utm_reference", SelectionSpec::Method("_selection_target_model"))
                .string("UTM Reference")
                .index(true),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_selection_target_model", _selection_target_model).model(),
            Method::new("default_get", default_get).model(),
            Method::new("tracking_fields", tracking_fields),
            Method::new("_tracking_models", _tracking_models),
            Method::new("find_or_create_record", find_or_create_record).model(),
            Method::new("_find_or_create_record", _find_or_create_record),
            Method::new("_get_unique_names", _get_unique_names).model(),
            Method::new("_utm_ref", _utm_ref),
        ]
    }
}

odoo_orm::method! {
    /// `_selection_target_model(self)` (utm_mixin.py:19, `@api.model`): the
    /// `(model, description)` pairs the `utm_reference` field can point to.
    pub async fn _selection_target_model(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let models = recs
            .model("ir.model")
            .sudo(true)
            .search_fetch(&v!([v!(["transient", "=", false])]), Some(&["model", "name"]), 0, None, None)
            .await?;
        let mut selection = Vec::new();
        for model in models.iter() {
            // `if model.model in self.env`: only the models of the registry
            let model_name = model.get("model").await?;
            let description = model.get("name").await?;
            if let Some(model_name) = model_name.as_str() {
                if recs.env().contains_model(model_name) {
                    selection.push(Value::Tuple(vec![v!(model_name), description]));
                }
            }
        }
        Ok(Ret::Value(Value::from_vec(selection)))
    }
}

odoo_orm::method! {
    /// `default_get(self, fields)` (utm_mixin.py:41, `@api.model`): the
    /// tracking defaults, taken from the UTM cookies of the request. We ignore
    /// UTM for salesmen, except some requests that could be done as
    /// superuser_id to bypass access rights.
    pub async fn default_get(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fields: Vec<String> = p.get("fields", Vec::new())?;
        p.done()?;
        let Ret::Value(base) = cx.call_super(recs, args, kwargs).await? else {
            return Err(OdooError::internal("the base default_get did not return a dict"));
        };
        let mut values = base.as_object().cloned().unwrap_or_default();

        // We ignore UTM for salesmen, except some requests that could be done
        // as superuser_id to bypass access rights.
        if !recs.env().is_superuser() {
            let Ret::Value(has_group) = recs
                .env()
                .user()
                .call("has_group", &[v!("sales_team.group_sale_salesman")], &Object::new())
                .await?
            else {
                return Err(OdooError::internal("has_group did not return a value"));
            };
            if has_group.is_truthy() {
                return Ok(Ret::Value(Value::Object(values)));
            }
        }

        for (_url_param, field_name, cookie_name) in tracking_field_triples(recs).await? {
            let Some(field_name) = field_name.as_str() else { continue };
            if !fields.iter().any(|name| name == field_name) {
                continue;
            }
            let field = recs.class().get_field(field_name)?;
            let mut value = v!(false);
            if let Some(cookie_name) = cookie_name.as_str() {
                if is_request_bound() {
                    // ir_http dispatch saves the url params in a cookie
                    if let Some(cookie) = request_cookie(cookie_name)? {
                        value = v!(cookie);
                    }
                }
            }
            if field.ty == FieldType::Many2one {
                // if we receive a string for a many2one, we search/create the id
                let Some(comodel) = field.comodel() else { continue };
                if let Some(text) = value.as_str().filter(|text| !text.is_empty()) {
                    let Ret::Records(record) = recs
                        .call("_find_or_create_record", &[v!(comodel), v!(text)], &Object::new())
                        .await?
                    else {
                        return Err(OdooError::internal("_find_or_create_record did not return a recordset"));
                    };
                    value = record.id()?.to_value();
                }
            } else if field.ty == FieldType::Reference {
                // sanitize the value first, the ORM will crash if ill-formatted
                // we prefer to just void the field if so, as UTMs are optional
                // see 'fields_reference#convert_to_cache'
                if let Some(text) = value.as_str().filter(|text| !text.is_empty()) {
                    let parts: Vec<&str> = text.split(',').collect();
                    if parts.len() != 2 {
                        value = v!(false);
                    } else {
                        let (res_model, res_id) = (parts[0], parts[1]);
                        // `int(res_id)` — a ValueError outside the try
                        let res_id = res_id.parse::<i64>().map_err(|_| {
                            OdooError::internal(format!(
                                "invalid literal for int() with base 10: '{res_id}'"
                            ))
                        })?;
                        let exists = recs.env().contains_model(res_model)
                            && recs
                                .env()
                                .model(res_model)
                                .browse(vec![Id::Db(res_id)])
                                .exists()
                                .await?
                                .len()
                                > 0;
                        if !exists {
                            value = v!(false);
                        }
                    }
                }
            }
            if value.is_truthy() {
                values.insert(field_name.to_string(), value);
            }
        }
        Ok(Ret::Value(Value::Object(values)))
    }
}

/// `if request:` — the request global (`odoo.http.request`). Outside a
/// request Python keeps `value = False`; the read itself waits for the
/// http-core seam.
fn is_request_bound() -> bool {
    todo!("TODO(port): utm_mixin.py:52 `if request` -- the request global is not available below odoo-http (unit http-core)")
}

/// `request.cookies.get(cookie_name)` — the UTM cookie of the current HTTP
/// request, `None` when the request has no such cookie.
fn request_cookie(_cookie_name: &str) -> OdooResult<Option<String>> {
    todo!("TODO(port): utm_mixin.py:54 request.cookies -- the request global is not available below odoo-http (unit http-core)")
}

odoo_orm::method! {
    /// `tracking_fields(self)` (utm_mixin.py:74): the
    /// `(URL_PARAMETER, FIELD_NAME_MIXIN, NAME_IN_COOKIES)` triples.
    ///
    /// This function cannot be overridden in a model which inherit utm.mixin:
    /// the callers go through `self.env['utm.mixin'].tracking_fields()`, which
    /// respects the overridden methods of utm.mixin only.
    pub async fn tracking_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(TRACKING_FIELDS.clone()))
    }
}

/// The value of `tracking_fields()` (utm_mixin.py:81-87), built once.
fn tracking_fields_value() -> Value {
    Value::from_vec([
        v!(["utm_campaign", "campaign_id", "odoo_utm_campaign"]),
        v!(["utm_source", "source_id", "odoo_utm_source"]),
        v!(["utm_medium", "medium_id", "odoo_utm_medium"]),
        v!(["utm_reference", "utm_reference", "odoo_utm_reference"]),
    ])
}

/// The `(URL_PARAMETER, FIELD_NAME_MIXIN, NAME_IN_COOKIES)` triples of
/// `self.env['utm.mixin'].tracking_fields()`, unpacked for the callers of this
/// unit.
pub async fn tracking_field_triples(recs: &Records) -> OdooResult<Vec<(Value, Value, Value)>> {
    let ret = recs.model("utm.mixin").call("tracking_fields", &[], &Object::new()).await?;
    let Ret::Value(value) = ret else {
        return Err(OdooError::internal("tracking_fields did not return a value"));
    };
    let Some(triples) = value.as_array() else {
        return Err(OdooError::internal("tracking_fields did not return a list"));
    };
    Ok(triples
        .iter()
        .map(|triple| {
            let items = triple.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
            (
                items.first().cloned().unwrap_or(null),
                items.get(1).cloned().unwrap_or(null),
                items.get(2).cloned().unwrap_or(null),
            )
        })
        .collect())
}

odoo_orm::method! {
    /// `_tracking_models(self)` (utm_mixin.py:89): the comodels of the
    /// many2one tracking fields.
    pub async fn _tracking_models(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let Ret::Value(tracking) = recs.call("tracking_fields", &[], &Object::new()).await? else {
            return Err(OdooError::internal("tracking_fields did not return a value"));
        };
        let mut models = Vec::new();
        for triple in tracking.as_array().map(Vec::as_slice).unwrap_or(&[]) {
            let Some(field_name) = triple.idx(1).and_then(Value::as_str) else { continue };
            let Ok(field) = recs.class().get_field(field_name) else { continue };
            if field.ty == FieldType::Many2one {
                if let Some(comodel) = field.comodel() {
                    let name = v!(comodel);
                    if !models.contains(&name) {
                        models.push(name);
                    }
                }
            }
        }
        Ok(Ret::Value(Value::from_vec(models)))
    }
}

odoo_orm::method! {
    /// `find_or_create_record(self, model_name, name)` (utm_mixin.py:98,
    /// `@api.model`): version of ``_find_or_create_record`` used in frontend
    /// notably in website_links. For UTM models it calls
    /// _find_or_create_record. For other models (as through inheritance
    /// custom models could be used notably in website links) it simply calls a
    /// create. In the end it relies on standard ACLs, and is mainly a wrapper
    /// for UTM models.
    ///
    /// :return: id of newly created or found record. As the magic of call_kw
    ///     for create is not called anymore we have to manually return an id
    ///     instead of a recordset.
    pub async fn find_or_create_record(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_name: String = p.get("model_name", String::new())?;
        let name: Value = p.get("name", Value::Null)?;
        p.done()?;
        let Ret::Value(tracking_models) = recs.call("_tracking_models", &[], &Object::new()).await? else {
            return Err(OdooError::internal("_tracking_models did not return a value"));
        };
        let is_tracking_model = tracking_models
            .as_array()
            .map(|models| models.iter().any(|model| model.as_str() == Some(model_name.as_str())))
            .unwrap_or(false);
        let record = if is_tracking_model {
            let Ret::Records(record) = recs
                .call("_find_or_create_record", &[v!(model_name.as_str()), name.clone()], &Object::new())
                .await?
            else {
                return Err(OdooError::internal("_find_or_create_record did not return a recordset"));
            };
            record
        } else {
            let model = recs.env().model(&model_name);
            let rec_name = model
                .class()
                .rec_name()
                .map(str::to_string)
                .ok_or_else(|| OdooError::internal(format!("{model_name} has no _rec_name")))?;
            let mut vals = Object::new();
            vals.insert(rec_name, name.clone());
            let Ret::Records(record) = model.call("create", &[Value::Object(vals)], &Object::new()).await?
            else {
                return Err(OdooError::internal("create did not return a recordset"));
            };
            record
        };
        Ok(Ret::Value(v!({
            "id": record.id()?.to_value(),
            "name": record.get("display_name").await?,
        })))
    }
}

odoo_orm::method! {
    /// `_find_or_create_record(self, model_name, name)` (utm_mixin.py:115):
    /// based on the model name and on the name of the record, retrieve the
    /// corresponding record or create it.
    pub async fn _find_or_create_record(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_name: String = p.get("model_name", String::new())?;
        let name: String = p.get("name", String::new())?;
        p.done()?;
        let model = recs.env().model(&model_name);

        let cleaned_name = name.trim().to_string();
        let mut record: Option<Records> = None;
        if !cleaned_name.is_empty() {
            record = Some(
                model
                    .with_context(vals! {"active_test": false})
                    .search(&v!([v!(["name", "=ilike", cleaned_name.as_str()])]), 0, Some(1), None)
                    .await?,
            );
        }
        let record = match record {
            // No record found, create a new one
            Some(record) if record.is_empty() => create_named(&model, &cleaned_name).await?,
            Some(record) => record,
            // Python: with an empty `cleaned_name` the `record` local was never
            // bound and `if not record` raises UnboundLocalError
            None => {
                return Err(OdooError::internal(
                    "local variable 'record' referenced before assignment",
                ));
            }
        };
        Ok(Ret::Records(record))
    }
}

/// The creation tail of `_find_or_create_record`: `Model.create({'name':
/// cleaned_name})`, with `is_auto_campaign` set when the model has it. The
/// call goes through the method chain, like the Python `Model.create(...)`.
async fn create_named(model: &Records, cleaned_name: &str) -> OdooResult<Records> {
    let mut record_values = vals! {"name": cleaned_name};
    if model.class().field("is_auto_campaign").is_some() {
        record_values.insert("is_auto_campaign".to_string(), v!(true));
    }
    match model.call("create", &[Value::Object(record_values)], &Object::new()).await? {
        Ret::Records(record) => Ok(record),
        _ => Err(OdooError::internal("create did not return a recordset")),
    }
}

odoo_orm::method! {
    /// `_get_unique_names(self, model_name, names)` (utm_mixin.py:133,
    /// `@api.model`): generate unique names for the given model.
    ///
    /// Take a list of names and return for each names, the new names to set
    /// in the same order (with a counter added if needed).
    ///
    /// E.G.
    ///     The name "test" already exists in database
    ///     Input: ['test', 'test [3]', 'bob', 'test', 'test']
    ///     Output: ['test [2]', 'test [3]', 'bob', 'test [4]', 'test [5]']
    ///
    /// :param model_name: name of the model for which we will generate unique
    ///     names
    /// :param names: list of names, we will ensure that each name will be
    ///     unique
    /// :return: a list of new values for each name, in the same order
    pub async fn _get_unique_names(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_name: String = p.get("model_name", String::new())?;
        let names: Vec<Value> = p.get("names", Vec::new())?;
        p.done()?;
        let model = recs.env().model(&model_name);

        // Avoid conflicting with itself, otherwise each check at update
        // automatically increments counters
        let skip_record_ids = recs
            .env()
            .context()
            .get("utm_check_skip_record_ids")
            .cloned()
            .unwrap_or(Value::from_vec(Vec::<Value>::new()));
        // Remove potential counter part in each names — a Python set in the
        // source; the port keeps the sorted order (BTreeSet)
        let names_without_counter: BTreeSet<String> = names
            .iter()
            .map(|name| split_name_and_count(name.as_str().filter(|text| !text.is_empty())))
            .map(|(name, _count)| name)
            .collect();

        // Retrieve existing similar names
        let existing = Domain::or_all(names_without_counter.iter().map(|name| {
            Domain::leaf(&v!("name"), &v!("ilike"), &v!(name.as_str())).expect("static leaf")
        }));
        let search_domain = if skip_record_ids.is_truthy() {
            existing.and_(Domain::leaf(&v!("id"), &v!("not in"), &skip_record_ids).expect("static leaf"))
        } else {
            existing
        };
        // Archived records keep their name and the unique constraint still
        // applies to them
        let existing_rows = model
            .with_context(vals! {"active_test": false})
            .call("search_read", &[Value::from_vec(search_domain.iter_legacy()), v!(["name"])], &Object::new())
            .await?;
        let Ret::Value(existing_rows) = existing_rows else {
            return Err(OdooError::internal("search_read did not return a value"));
        };
        let existing_names: BTreeSet<String> = existing_rows
            .as_array()
            .map(|rows| {
                rows.iter()
                    .filter_map(|row| row.get("name").and_then(Value::as_str))
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();

        // Counter for each names, based on the names list given in argument
        // and the record names in database
        let mut used_counters_per_name: HashMap<String, HashSet<i64>> = names_without_counter
            .iter()
            .map(|name| {
                let counters = existing_names
                    .iter()
                    .filter(|existing_name| {
                        existing_name.as_str() == name.as_str()
                            || existing_name.starts_with(&format!("{name} ["))
                    })
                    .map(|existing_name| split_name_and_count(Some(existing_name)).1)
                    .collect();
                (name.clone(), counters)
            })
            .collect();
        // Automatically incrementing counters for each name, will be used
        // to fill holes in used_counters_per_name
        let mut current_counter_per_name: HashMap<String, std::ops::RangeFrom<i64>> = HashMap::new();

        let mut result = Vec::with_capacity(names.len());
        for name in &names {
            let Some(name) = name.as_str().filter(|text| !text.is_empty()) else {
                result.push(v!(false));
                continue;
            };

            let (name_without_counter, asked_counter) = split_name_and_count(Some(name));
            let existing = used_counters_per_name.entry(name_without_counter.clone()).or_default();
            let count = if asked_counter != 0 && !existing.contains(&asked_counter) {
                asked_counter
            } else {
                // keep going until the count is not already used
                let counter = current_counter_per_name
                    .entry(name_without_counter.clone())
                    .or_insert(1..);
                let mut count = 0;
                for candidate in counter.by_ref() {
                    count = candidate;
                    if !existing.contains(&candidate) {
                        break;
                    }
                }
                count
            };
            existing.insert(count);
            result.push(if count > 1 {
                v!(format!("{name_without_counter} [{count}]"))
            } else {
                v!(name_without_counter.as_str())
            });
        }
        Ok(Ret::Value(Value::from_vec(result)))
    }
}

/// `_split_name_and_count(name)` (utm_mixin.py:198, a `staticmethod`): return
/// the name part and the counter based on the given name.
///
/// e.g.
///     "Medium" -> "Medium", 1
///     "Medium [1234]" -> "Medium", 1234
///
/// `None` (Python `name = name or ''`) yields `("", 1)`.
pub fn split_name_and_count(name: Option<&str>) -> (String, i64) {
    let name = name.unwrap_or("");
    static NAME_COUNTER_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(.*)\s+\[([0-9]+)\]").expect("static regex"));
    if let Some(captures) = NAME_COUNTER_RE.captures(name) {
        let name_part = captures.get(1).map(|part| part.as_str()).unwrap_or("");
        let counter = captures.get(2).and_then(|part| part.as_str().parse::<i64>().ok()).unwrap_or(1);
        return (name_part.to_string(), counter);
    }
    (name.to_string(), 1)
}

odoo_orm::method! {
    /// `_utm_ref(self, xml_id)` (utm_mixin.py:213): special "ref"
    /// implementation for utm records (utm.source/utm.medium). For xml_ids in
    /// 'SELF_REQUIRED_UTM_REF', we create them if they don't exist.
    ///
    /// This allows functional flows to use static UTM data records and keep
    /// clean statistics/reporting.
    pub async fn _utm_ref(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let xml_id: String = p.get("xml_id", String::new())?;
        p.done()?;
        let utm_record = recs.env().ref_(&xml_id, false).await?;

        let Some(utm_record) = utm_record else {
            let Some((label, model)) = self_required_utm_ref(&xml_id) else {
                // Python returns None for an unknown xml_id
                return Ok(Ret::None);
            };
            let (module, xml_name) = match xml_id.split_once('.') {
                Some((module, xml_name)) => (module, xml_name),
                None => {
                    return Err(OdooError::internal(format!(
                        "Malformed xml_id: {xml_id}. Should be \"module.name\"."
                    )));
                }
            };

            let model_recs = recs.sudo(true).model(model);
            let rec_name = model_recs
                .class()
                .rec_name()
                .map(str::to_string)
                .ok_or_else(|| OdooError::internal(format!("{model} has no _rec_name")))?;
            let mut vals = Object::new();
            vals.insert(rec_name, v!(label));
            let Ret::Records(utm_record) = model_recs.call("create", &[Value::Object(vals)], &Object::new()).await?
            else {
                return Err(OdooError::internal("create did not return a recordset"));
            };

            // create matching data record
            recs.sudo(true)
                .model("ir.model.data")
                .call(
                    "create",
                    &[v!(v!({
                        "name": xml_name,
                        "module": module,
                        "res_id": utm_record.id()?.to_value(),
                        "model": model,
                    }))],
                    &Object::new(),
                )
                .await?;

            return Ok(Ret::Records(utm_record));
        };
        Ok(Ret::Records(utm_record))
    }
}

/// `SELF_REQUIRED_UTM_REF` (utm_mixin.py:243, a `@property`): the UTM xml_ids
/// created on the fly by `_utm_ref`, with their `(label, model)`.
///
/// The Python code reads it as `self.env['utm.mixin'].SELF_REQUIRED_UTM_REF` —
/// a property cannot cross a dynamic call, so the same-unit callers
/// (`utm_medium` / `utm_source`) read this function; cross-unit readers wait
/// for the integrator (see the unit status file).
pub fn self_required_utm_ref(xml_id: &str) -> Option<(&'static str, &'static str)> {
    SELF_REQUIRED_UTM_REF
        .iter()
        .find(|(key, _value)| *key == xml_id)
        .map(|(_key, (label, model))| (*label, *model))
}

/// The keys of `SELF_REQUIRED_UTM_REF`, in the Python dict order.
pub static SELF_REQUIRED_UTM_REF: &[(&str, (&str, &str))] = &[
    ("utm.utm_medium_direct", ("Direct", "utm.medium")),
    ("utm.utm_medium_email", ("Email", "utm.medium")),
    ("utm.utm_medium_messaging", ("Messaging", "utm.medium")),
    ("utm.utm_medium_social_media", ("Social Media", "utm.medium")),
    ("utm.utm_medium_website", ("Website", "utm.medium")),
    ("utm.utm_source_facebook", ("Facebook", "utm.source")),
    ("utm.utm_source_instagram", ("Instagram", "utm.source")),
    ("utm.utm_source_linkedin", ("LinkedIn", "utm.source")),
    ("utm.utm_source_livechat", ("Livechat", "utm.source")),
    ("utm.utm_source_mailing", ("Mass Mailing", "utm.source")),
    ("utm.utm_source_referral", ("Referral", "utm.source")),
    ("utm.utm_source_survey", ("Survey", "utm.source")),
    ("utm.utm_source_twitter", ("X", "utm.source")),
    ("utm.utm_source_youtube", ("YouTube", "utm.source")),
];

/// The value of `tracking_fields()` (kept for the tests and the helpers).
static TRACKING_FIELDS: LazyLock<Value> = LazyLock::new(tracking_fields_value);

#[cfg(test)]
mod tests {
    use super::*;
    use odoo::init::SUPERUSER_ID;
    use odoo::sql_db::Cursor;
    use odoo_orm::environments::Environment;
    use odoo_orm::model_class::ModelClass;
    use odoo_orm::registry::Registry;
    use std::sync::Arc;


    // -- pure helpers --------------------------------------------------------

    #[test]
    fn test_split_name_and_count() {
        // the doctest of the Python staticmethod
        assert_eq!(split_name_and_count(Some("Medium")), ("Medium".to_string(), 1));
        assert_eq!(split_name_and_count(Some("Medium [1234]")), ("Medium".to_string(), 1234));
        // falsy names (`name = name or ''`)
        assert_eq!(split_name_and_count(None), (String::new(), 1));
        // no counter, or a counter of zero (falsy in Python)
        assert_eq!(split_name_and_count(Some("test")), ("test".to_string(), 1));
        assert_eq!(split_name_and_count(Some("test [0]")), ("test".to_string(), 0));
        // the greedy name part keeps inner brackets
        assert_eq!(split_name_and_count(Some("a [1] b [2]")), ("a [1] b".to_string(), 2));
    }

    #[test]
    fn test_self_required_utm_ref() {
        assert_eq!(self_required_utm_ref("utm.utm_medium_email"), Some(("Email", "utm.medium")));
        assert_eq!(self_required_utm_ref("utm.utm_source_twitter"), Some(("X", "utm.source")));
        assert_eq!(self_required_utm_ref("utm.unknown"), None);
    }

    #[test]
    fn test_tracking_fields_value() {
        let triples = TRACKING_FIELDS.as_array().expect("a list");
        assert_eq!(triples.len(), 4);
        assert_eq!(
            triples[0].as_slice().unwrap(),
            &[v!("utm_campaign"), v!("campaign_id"), v!("odoo_utm_campaign")]
        );
        assert_eq!(
            triples[3].as_slice().unwrap(),
            &[v!("utm_reference"), v!("utm_reference"), v!("odoo_utm_reference")]
        );
    }

    // -- the model on the null cursor ----------------------------------------

    /// The class of a unit model, with the base chains and the extra stubs
    /// (most derived first).
    fn class_of(def: &dyn ModelDef, model: &'static str, extra: Vec<Method>) -> ModelClass {
        let mut class = ModelClass::new(model, def.meta());
        class.meta.log_access = false; // the fixture adds no log-access columns
        class.fields.insert("id".into(), FieldDef::id());
        let mut display_name = FieldDef::char("display_name").compute("_compute_display_name");
        display_name.setup_attrs(model, "display_name");
        class.fields.insert("display_name".into(), display_name);
        for field in def.fields() {
            let name = field.name.clone();
            let mut field = field;
            field.setup_attrs(model, &name);
            class.fields.insert(name, field);
        }
        let mut chains: std::collections::HashMap<String, Vec<Method>> = std::collections::HashMap::new();
        for method in def.methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for method in extra {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for method in odoo_orm::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for (name, methods) in chains {
            class.methods.insert(name, Arc::new(odoo_orm::model_class::MethodChain::from_methods(methods)));
        }
        class
    }

    odoo_orm::method! {
        /// The base `default_get` of the fixture: no default at all.
        async fn base_default_get(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Ok(Ret::Value(Value::object()))
        }

        /// The `has_group` stub of res.users: `true` when the test asks for it.
        async fn has_group_true(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Ok(Ret::Value(v!(true)))
        }

        /// The `_xmlid_to_res_model_res_id` of the fixture: no xml id exists.
        async fn xmlid_none(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Ok(Ret::Value(v!([false, false])))
        }

        /// A `create` stub: a record of a fresh db id, capturing the vals.
        /// The `name` of the record is seeded in the cache, so the reads after
        /// the create do not hit the (empty) null cursor.
        async fn create_capture(_recs: &Records, args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            CAPTURED_VALS.with(|slot| *slot.borrow_mut() = args.first().cloned().unwrap_or(null));
            let ids: Vec<Id> = NEXT_ID.with(|next| {
                let id = next.get();
                next.set(id + 1);
                vec![Id::Db(id)]
            });
            let record = _recs.browse(ids);
            for fname in ["name", "title"] {
                if let Ok(field) = record.class().get_field(fname) {
                    record.env().cache().set(&record, field, v!("Record"), false).await?;
                }
            }
            Ok(Ret::Records(record))
        }
    }

    thread_local! {
        static CAPTURED_VALS: std::cell::RefCell<Value> = const { std::cell::RefCell::new(Value::Null) };
        static NEXT_ID: std::cell::Cell<i64> = const { std::cell::Cell::new(101) };
    }

    fn captured_vals() -> Value {
        CAPTURED_VALS.with(|slot| slot.borrow().clone())
    }

    /// A registry with the utm models, ir.model / ir.model.data and the res.users
    /// helper, on the null cursor.
    fn test_registry() -> Arc<Registry> {
        let mut registry = Registry::init("test_db", Vec::new());
        registry.set_model(
            "utm.mixin",
            Arc::new(class_of(&UtmMixin, "utm.mixin", vec![Method::new("default_get", base_default_get).model()])),
        );
        registry.set_model("utm.campaign", Arc::new(class_of(&super::super::utm_campaign::UtmCampaign, "utm.campaign", vec![Method::new("create", create_capture).model().create_multi()])));
        registry.set_model("utm.medium", Arc::new(class_of(&super::super::utm_medium::UtmMedium, "utm.medium", vec![Method::new("create", create_capture).model().create_multi()])));
        registry.set_model("utm.source", Arc::new(class_of(&super::super::utm_source::UtmSource, "utm.source", Vec::new())));
        registry.set_model("utm.stage", Arc::new(class_of(&super::super::utm_stage::UtmStage, "utm.stage", vec![Method::new("create", create_capture).model()])));
        registry.set_model("utm.tag", Arc::new(class_of(&super::super::utm_tag::UtmTag, "utm.tag", Vec::new())));

        // res.users with the has_group stub
        let mut users = ModelClass::new("res.users", ModelMeta::new("res.users"));
        users.meta.log_access = false;
        users.fields.insert("id".into(), FieldDef::id());
        let mut chains: std::collections::HashMap<String, Vec<Method>> = std::collections::HashMap::new();
        chains.entry("has_group".to_string()).or_default().push(Method::new("has_group", has_group_true).model());
        for method in odoo_orm::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for (name, methods) in chains {
            users.methods.insert(name, Arc::new(odoo_orm::model_class::MethodChain::from_methods(methods)));
        }
        registry.set_model("res.users", Arc::new(users));

        // ir.model (the search_fetch of _selection_target_model runs there)
        let mut ir_model = ModelClass::new("ir.model", ModelMeta::new("ir.model"));
        ir_model.meta.log_access = false;
        ir_model.fields.insert("id".into(), FieldDef::id());
        ir_model.fields.insert("model".into(), FieldDef::char("model").store(true));
        ir_model.fields.insert("name".into(), FieldDef::char("name").store(true));
        ir_model.fields.insert("transient".into(), FieldDef::boolean("transient").store(true));
        let mut chains: std::collections::HashMap<String, Vec<Method>> = std::collections::HashMap::new();
        for method in odoo_orm::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for (name, methods) in chains {
            ir_model.methods.insert(name, Arc::new(odoo_orm::model_class::MethodChain::from_methods(methods)));
        }
        registry.set_model("ir.model", Arc::new(ir_model));

        // ir.model.data: no xml id exists on the null cursor; the creates of
        // `_utm_ref` go through the capture stub
        let mut ir_model_data = ModelClass::new("ir.model.data", ModelMeta::new("ir.model.data"));
        ir_model_data.meta.log_access = false;
        ir_model_data.fields.insert("id".into(), FieldDef::id());
        ir_model_data.fields.insert("name".into(), FieldDef::char("name"));
        ir_model_data.fields.insert("module".into(), FieldDef::char("module"));
        ir_model_data.fields.insert("model".into(), FieldDef::char("model"));
        ir_model_data.fields.insert("res_id".into(), FieldDef::integer("res_id"));
        let mut chains: std::collections::HashMap<String, Vec<Method>> = std::collections::HashMap::new();
        chains
            .entry("_xmlid_to_res_model_res_id".to_string())
            .or_default()
            .push(Method::new("_xmlid_to_res_model_res_id", xmlid_none).model());
        chains.entry("create".to_string()).or_default().push(Method::new("create", create_capture).model().create_multi());
        for method in odoo_orm::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for (name, methods) in chains {
            ir_model_data.methods.insert(name, Arc::new(odoo_orm::model_class::MethodChain::from_methods(methods)));
        }
        registry.set_model("ir.model.data", Arc::new(ir_model_data));

        Arc::new(registry)
    }

    fn test_env() -> Environment {
        Environment::new(Cursor::null("test_db"), SUPERUSER_ID, Object::new(), true, test_registry()).unwrap()
    }

    async fn call(recs: &Records, method: &str, args: &[Value]) -> OdooResult<Ret> {
        recs.call(method, args, &Object::new()).await
    }

    #[tokio::test]
    async fn test_selection_target_model_of_the_null_cursor() {
        let env = test_env();
        let recs = env.model("utm.mixin");
        let ret = call(&recs, "_selection_target_model", &[]).await.unwrap();
        let Ret::Value(selection) = ret else { panic!("expected a value") };
        // no ir.model row on the null cursor: an empty selection
        assert!(selection.as_array().unwrap().is_empty());
    }

    #[tokio::test]
    async fn test_tracking_models_lists_the_m2o_comodels() {
        let env = test_env();
        let recs = env.model("utm.mixin");
        let ret = call(&recs, "_tracking_models", &[]).await.unwrap();
        let Ret::Value(models) = ret else { panic!("expected a value") };
        let models: Vec<Value> = models.as_array().unwrap().to_vec();
        // utm_reference is a reference field: not a tracking model
        assert_eq!(
            models,
            vec![v!("utm.campaign"), v!("utm.source"), v!("utm.medium")]
        );
    }

    #[tokio::test]
    async fn test_default_get_returns_the_base_values_for_a_salesman() {
        // a non-superuser in the salesman group: UTM ignored
        let env = Environment::new(
            Cursor::null("test_db"),
            5,
            Object::new(),
            false,
            test_registry(),
        )
        .unwrap();
        let recs = env.model("utm.mixin");
        let ret = call(&recs, "default_get", &[v!(["campaign_id"])])
            .await
            .unwrap();
        let Ret::Value(values) = ret else { panic!("expected a value") };
        // the early return keeps the base defaults untouched
        assert!(values.as_object().unwrap().is_empty());
    }

    #[tokio::test]
    async fn test_default_get_skips_the_tracking_fields_not_asked() {
        let env = test_env();
        let recs = env.model("utm.mixin");
        // no tracking field requested: the loop never reads the request
        let ret = call(&recs, "default_get", &[v!(["name"])])
            .await
            .unwrap();
        let Ret::Value(values) = ret else { panic!("expected a value") };
        assert!(values.as_object().unwrap().is_empty());
    }

    #[tokio::test]
    async fn test_find_or_create_record_wraps_the_utm_models() {
        let env = test_env();
        let recs = env.model("utm.mixin");
        // a tracking model goes through _find_or_create_record: the search
        // finds nothing on the null cursor, so the record is created with
        // `is_auto_campaign` set (the field exists on utm.campaign)
        let ret = call(&recs, "find_or_create_record", &[v!("utm.campaign"), v!("  Fall Drive  ")])
            .await
            .unwrap();
        let Ret::Value(result) = ret else { panic!("expected a value") };
        assert_eq!(result.get("id"), Some(&v!(101)));
        assert!(result.get("name").is_some());
        let vals = captured_vals();
        let vals = vals.as_array().and_then(|items| items.first()).and_then(Value::as_object).unwrap();
        assert_eq!(vals.get("name"), Some(&v!("Fall Drive")));
        assert_eq!(vals.get("is_auto_campaign"), Some(&v!(true)));
    }

    #[tokio::test]
    async fn test_find_or_create_record_creates_the_other_models() {
        let env = test_env();
        let recs = env.model("utm.mixin");
        // a non-tracking model: a plain create on the _rec_name field
        let ret = call(&recs, "find_or_create_record", &[v!("utm.stage"), v!("Draft")])
            .await
            .unwrap();
        let Ret::Value(result) = ret else { panic!("expected a value") };
        assert_eq!(result.get("id"), Some(&v!(101)));
        let vals = captured_vals();
        assert_eq!(vals.get("name"), Some(&v!("Draft")));
        assert!(vals.get("is_auto_campaign").is_none());
    }

    #[tokio::test]
    async fn test_utm_ref_creates_the_required_records() {
        let env = test_env();
        let recs = env.model("utm.mixin");
        // a required UTM record missing from the database: created with its
        // ir.model.data record
        let ret = call(&recs, "_utm_ref", &[v!("utm.utm_medium_email")]).await.unwrap();
        let Ret::Records(utm_medium) = ret else { panic!("expected a recordset") };
        assert!(!utm_medium.is_empty());
        assert_eq!(utm_medium.model_name(), "utm.medium");
        // the last captured create is the matching ir.model.data record — its
        // `name` is the xml name part, `utm_medium_email` here
        let vals = captured_vals();
        let vals = vals.as_object().unwrap();
        assert_eq!(vals.get("name"), Some(&v!("utm_medium_email")));
        assert_eq!(vals.get("module"), Some(&v!("utm")));
        assert_eq!(vals.get("model"), Some(&v!("utm.medium")));
        assert_eq!(vals.get("res_id"), Some(&v!(101)));
    }

    #[tokio::test]
    async fn test_utm_ref_returns_none_for_unknown_xml_ids() {
        let env = test_env();
        let recs = env.model("utm.mixin");
        let ret = call(&recs, "_utm_ref", &[v!("utm.unknown")]).await.unwrap();
        assert!(matches!(ret, Ret::None));
    }
}
