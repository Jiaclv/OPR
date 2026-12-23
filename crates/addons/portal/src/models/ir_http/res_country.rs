//! Port of `odoo/addons/portal/models/res_country.py` (unit portal-mdl-ir_http):
//! the `res.country` extension driving the portal address forms (the
//! address-field ordering, the city choice and the VAT label).

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::domains::{CondValue, Domain};
use odoo_orm::fields::FieldDef;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

/// The `Value` a dynamic call returned, when it must carry one (`Ret::None`
/// reads as the falsy `False`).
fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// `class ResCountry(models.Model)`, `_inherit = "res.country"`
/// (res_country.py:7).
pub struct ResCountry;

impl ModelDef for ResCountry {
    fn module(&self) -> &'static str {
        "portal"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["res.country"])
    }

    fn fields(&self) -> Vec<FieldDef> {
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_is_zip_before_city", _is_zip_before_city),
            Method::new("_get_address_fields", _get_address_fields),
            // @api.model
            Method::new("_get_address_format_fields_mapping", _get_address_format_fields_mapping),
            Method::new("_get_cities_data", _get_cities_data),
            // @api.model
            Method::new("_get_cities_fields_to_fetch", _get_cities_fields_to_fetch).model(),
            Method::new("_get_partner_city_field", _get_partner_city_field),
            Method::new("_enforce_city_choice", _enforce_city_choice),
            Method::new("_get_vat_label", _get_vat_label),
        ]
    }
}

/// The fields mapping of `_get_address_format_fields_mapping` crosses as an
/// insertion-ordered dict (`Object`), the values as strings.
fn address_format_fields_mapping_base() -> Object {
    let mut fields_mapping: Object = Object::new();
    for (key, value) in
        [("state_name", "state_id"), ("state_code", "state_id"), ("country_name", "country_id")]
    {
        fields_mapping.insert(key.to_string(), Value::from(value));
    }
    fields_mapping
}

odoo_orm::method! {
    /// `_is_zip_before_city(self, default_address_fields=())`
    /// (res_country.py:10): whether the zip comes before the city field in
    /// the address layout of the country.
    #[allow(non_snake_case)]
    async fn _is_zip_before_city(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let default_address_fields: Vec<String> = p.get("default_address_fields", Vec::new())?;
        p.done()?;
        // if not self or self.zip_applicability == "not_applicable":
        //     return False
        if recs.is_empty() || recs.get("zip_applicability").await?.as_str() == Some("not_applicable") {
            return Ok(Ret::Value(v!(false)));
        }
        // address_fields = default_address_fields or self._get_address_fields()
        let address_fields: Vec<String> = if default_address_fields.is_empty() {
            let fields = ret_value(recs.call("_get_address_fields", &[], &Object::new()).await?, "_get_address_fields")?;
            fields
                .as_slice()
                .unwrap_or_default()
                .iter()
                .filter_map(|value| value.as_str().map(str::to_string))
                .collect()
        } else {
            default_address_fields
        };
        // if not address_fields or "zip" not in address_fields:
        //     return False
        if address_fields.is_empty() || !address_fields.iter().any(|field| field == "zip") {
            return Ok(Ret::Value(v!(false)));
        }
        // return address_fields.index("zip") < address_fields.index(
        //     self._get_partner_city_field())
        let city_field = ret_value(
            recs.call("_get_partner_city_field", &[], &Object::new()).await?,
            "_get_partner_city_field",
        )?;
        let city_field = city_field.as_str().unwrap_or_default().to_string();
        let zip_index = address_fields.iter().position(|field| field == "zip");
        let city_index = address_fields.iter().position(|field| *field == city_field);
        match (zip_index, city_index) {
            (Some(zip_index), Some(city_index)) => Ok(Ret::Value(Value::from(zip_index < city_index))),
            // Python `list.index` raises for a missing entry
            _ => Err(OdooError::internal(format!(
                "{:?} is not in list",
                if city_index.is_none() { city_field } else { "zip".to_string() },
            ))),
        }
    }
}

odoo_orm::method! {
    /// `_get_address_fields(self)` (res_country.py:22): the `res.partner`
    /// fields the portal address page of the country has to set.
    #[allow(non_snake_case)]
    async fn _get_address_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // address_format_fields = (self and self.get_address_fields()) or [
        //     "street", "zip", "city"]
        let mut address_format_fields: Vec<String> = if !recs.is_empty() {
            let fields = ret_value(recs.call("get_address_fields", &[], &Object::new()).await?, "get_address_fields")?;
            fields
                .as_slice()
                .unwrap_or_default()
                .iter()
                .filter_map(|value| value.as_str().map(str::to_string))
                .collect()
        } else {
            vec!["street".to_string(), "zip".to_string(), "city".to_string()]
        };
        // Add state_name in address fields even though it's not in
        // `address_format` if country has states.
        // if ("state_name" not in address_format_fields
        //     and "state_code" not in address_format_fields
        //     and self.state_ids):
        let state_ids = recs.recs("state_ids").await?;
        if !address_format_fields.iter().any(|field| field == "state_name")
            && !address_format_fields.iter().any(|field| field == "state_code")
            && !state_ids.is_empty()
        {
            address_format_fields.push("state_id".to_string());
        }
        // if self.zip_applicability == "not_applicable":
        //     address_format_fields.remove("zip")
        if recs.get("zip_applicability").await?.as_str() == Some("not_applicable") {
            address_format_fields.retain(|field| field != "zip");
        }
        // Maps `res.country` 'address_format' fields to `res.partner` fields
        // that have to be set on the address page.
        // mapping = self._get_address_format_fields_mapping()
        let mapping = ret_value(
            recs.call("_get_address_format_fields_mapping", &[], &Object::new()).await?,
            "_get_address_format_fields_mapping",
        )?;
        // return [mapping.get(fname, fname) for fname in address_format_fields]
        let mapped: Vec<Value> = address_format_fields
            .iter()
            .map(|fname| mapping.get(fname.as_str()).cloned().unwrap_or_else(|| Value::from(fname.as_str())))
            .collect();
        Ok(Ret::Value(Value::from_vec(mapped)))
    }
}

odoo_orm::method! {
    /// `_get_address_format_fields_mapping(self)` (res_country.py:47),
    /// `@api.model`: Return mapping of `res.country` 'address_format' fields
    /// to `res.partner` fields that have to be set on the address page.
    #[allow(non_snake_case)]
    async fn _get_address_format_fields_mapping(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let mut fields_mapping = address_format_fields_mapping_base();
        // if self._enforce_city_choice():
        //     fields_mapping["city"] = "city_id"
        let enforce = ret_value(
            recs.call("_enforce_city_choice", &[], &Object::new()).await?,
            "_enforce_city_choice",
        )?;
        if enforce.is_truthy() {
            fields_mapping.insert("city".to_string(), v!("city_id"));
        }
        Ok(Ret::Value(Value::Object(fields_mapping)))
    }
}

odoo_orm::method! {
    /// `_get_cities_data(self, state_id=False)` (res_country.py:61): the
    /// cities of the country (of the state), for the city choice.
    #[allow(non_snake_case)]
    async fn _get_cities_data(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let state_id: Option<i64> = p.opt("state_id")?;
        p.done()?;
        recs.ensure_one()?;
        // domain = Domain("country_id", "=", self.id)
        let self_id = recs.id()?.to_value();
        let mut domain = Domain::condition("country_id", "=", CondValue::from(self_id.clone()));
        // if state_id:
        //     domain = Domain.AND([domain, Domain("state_id", "in", [state_id, False])])
        if let Some(state_id) = state_id {
            let state_condition =
                Domain::condition("state_id", "in", CondValue::from(v!([state_id, false])));
            domain = Domain::and_all([domain, state_condition]);
        }
        // return self.env["res.city"].sudo().search_read(
        //     domain=domain,
        //     fields=self._get_cities_fields_to_fetch(),
        //     load='',  # we only want the ids of relational fields
        // )
        let fields = ret_value(
            recs.call("_get_cities_fields_to_fetch", &[], &Object::new()).await?,
            "_get_cities_fields_to_fetch",
        )?;
        let domain_value = Value::from_vec(domain.iter_legacy());
        let cities = recs
            .model("res.city")
            .sudo(true)
            .call(
                "search_read",
                &[],
                &vals! {
                    "domain": domain_value,
                    "fields": fields,
                    "load": "",
                },
            )
            .await?;
        Ok(Ret::Value(ret_value(cities, "res.city.search_read")?))
    }
}

odoo_orm::method! {
    /// `_get_cities_fields_to_fetch(self)` (res_country.py:74), `@api.model`.
    #[allow(non_snake_case)]
    async fn _get_cities_fields_to_fetch(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(v!(["id", "name", "zipcode", "state_id"])))
    }
}

odoo_orm::method! {
    /// `_get_partner_city_field(self)` (res_country.py:77): Return city field
    /// based on `_enforce_city_choice`.
    #[allow(non_snake_case)]
    async fn _get_partner_city_field(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // if self._enforce_city_choice():
        //     return "city_id"
        // return "city"
        let enforce = ret_value(
            recs.call("_enforce_city_choice", &[], &Object::new()).await?,
            "_enforce_city_choice",
        )?;
        if enforce.is_truthy() {
            return Ok(Ret::Value(v!("city_id")));
        }
        Ok(Ret::Value(v!("city")))
    }
}

odoo_orm::method! {
    /// `_enforce_city_choice(self)` (res_country.py:83): whether the country
    /// forces the city selection from `res.city`.
    #[allow(non_snake_case)]
    async fn _enforce_city_choice(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // if not self:
        //     return False
        if recs.is_empty() {
            return Ok(Ret::Value(v!(false)));
        }
        recs.ensure_one()?;
        // Only enabled on frontend for those countries for now
        // Feature has to be adapted to be more generic and less blocking
        // before being enabled for other countries
        // if self.code not in {"BR", "CL", "PE", "CO", "TW"}:
        //     return False
        let code = recs.get("code").await?;
        if !matches!(code.as_str(), Some("BR") | Some("CL") | Some("PE") | Some("CO") | Some("TW")) {
            return Ok(Ret::Value(v!(false)));
        }
        // return self.enforce_cities and bool(
        //     self.env["res.city"].search_count([("country_id", "=", self.id)], limit=1))
        let enforce_cities = recs.get("enforce_cities").await?.is_truthy();
        if !enforce_cities {
            return Ok(Ret::Value(v!(false)));
        }
        let country_id = recs.id()?.to_value();
        let count = recs
            .model("res.city")
            .search_count(&v!([v!(["country_id", "=", country_id])]), Some(1))
            .await?;
        Ok(Ret::Value(Value::from(count > 0)))
    }
}

odoo_orm::method! {
    /// `_get_vat_label(self)` (res_country.py:97): the VAT label of the
    /// country, of the company's country, or the generic one.
    #[allow(non_snake_case)]
    async fn _get_vat_label(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // return self.vat_label or self.env.company.country_id.vat_label or self.env._("VAT")
        let own = recs.get("vat_label").await?;
        if own.is_truthy() {
            return Ok(Ret::Value(own));
        }
        let company = recs.env().company().await?;
        let company_country = company.recs("country_id").await?;
        if !company_country.is_empty() {
            let company_label = company_country.get("vat_label").await?;
            if company_label.is_truthy() {
                return Ok(Ret::Value(company_label));
            }
        }
        Ok(Ret::Value(v!("VAT")))
    }
}

/// The classes of this file, for the unit's `defs()`.
pub fn defs() -> Vec<std::sync::Arc<dyn ModelDef>> {
    vec![std::sync::Arc::new(ResCountry)]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The method registrations of the extension, with the decorators.
    #[test]
    fn extension_shape() {
        assert_eq!(
            ResCountry.methods().iter().map(|method| method.name).collect::<Vec<_>>(),
            [
                "_is_zip_before_city",
                "_get_address_fields",
                "_get_address_format_fields_mapping",
                "_get_cities_data",
                "_get_cities_fields_to_fetch",
                "_get_partner_city_field",
                "_enforce_city_choice",
                "_get_vat_label",
            ],
        );
        // @api.model on _get_cities_fields_to_fetch only (the mapping keeps
        // its Python default, no decorator)
        let model_methods: Vec<&str> =
            ResCountry.methods().iter().filter(|m| m.flags.model).map(|m| m.name).collect();
        assert_eq!(model_methods, vec!["_get_cities_fields_to_fetch"]);
    }

    /// The fields mapping of `_get_address_format_fields_mapping`, as a pure
    /// table over the enforce flag.
    #[test]
    fn address_format_fields_mapping() {
        let mapping = |enforce: bool| {
            let mut fields_mapping = address_format_fields_mapping_base();
            if enforce {
                fields_mapping.insert("city".to_string(), v!("city_id"));
            }
            fields_mapping
        };
        assert_eq!(
            mapping(false).get("city"),
            None,
            "the city key only exists for the enforce-city countries",
        );
        assert_eq!(mapping(false).get("state_name"), Some(&v!("state_id")));
        assert_eq!(mapping(false).get("state_code"), Some(&v!("state_id")));
        assert_eq!(mapping(false).get("country_name"), Some(&v!("country_id")));
        assert_eq!(mapping(true).get("city"), Some(&v!("city_id")));
    }

    /// The zip-before-city comparison of `_is_zip_before_city` on plain
    /// address-field lists.
    #[test]
    fn zip_before_city_comparison() {
        let is_zip_before = |fields: &[&str], city_field: &str| -> Option<bool> {
            let zip_index = fields.iter().position(|field| *field == "zip");
            let city_index = fields.iter().position(|field| *field == city_field);
            match (zip_index, city_index) {
                (Some(zip_index), Some(city_index)) => Some(zip_index < city_index),
                _ => None,
            }
        };
        // the default layout: street, zip, city
        assert_eq!(is_zip_before(&["street", "zip", "city"], "city"), Some(true));
        // a country with the city after the street (enforced cities map to city_id)
        assert_eq!(is_zip_before(&["street", "city_id", "zip"], "city_id"), Some(false));
        // no zip in the layout (not_applicable countries): the caller returns False first
        assert_eq!(is_zip_before(&["street", "city"], "city"), None);
        // a missing city field raises like list.index
        assert_eq!(is_zip_before(&["street", "zip"], "city"), None);
    }

    /// The cities domain of `_get_cities_data` (with and without a state).
    #[test]
    fn cities_domain_shapes() {
        // Domain("country_id", "=", self.id)
        let domain = Domain::condition("country_id", "=", CondValue::from(v!(42)));
        let legacy = Value::from_vec(domain.iter_legacy());
        assert_eq!(legacy, v!([v!(["country_id", "=", 42])]));
        // Domain.AND([domain, Domain("state_id", "in", [state_id, False])])
        let state_condition =
            Domain::condition("state_id", "in", CondValue::from(v!([7, false])));
        let combined = Domain::and_all([domain, state_condition]);
        let legacy = Value::from_vec(combined.iter_legacy());
        // the AND of two conditions normalizes to the flat '&' n-ary
        assert_eq!(
            legacy,
            v!(["&", v!(["country_id", "=", 42]), v!(["state_id", "in", v!([7, false])])])
        );
    }
}
