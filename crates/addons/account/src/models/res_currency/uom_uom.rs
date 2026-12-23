//! Port of `odoo/addons/account/models/uom_uom.py` (unit
//! account-mdl-res_currency): the `UomUom` extension of `uom.uom` mapping the
//! units of measure to their UNECE codes.

use odoo::prelude::*;

use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::model_class::ModelMeta;

/// `UOM_TO_UNECE_CODE` (uom_uom.py:3): the xml ids of the units of measure
/// and the UNECE Rec. 20 code used for international trading
/// (https://unece.org/fileadmin/DAM/cefact/recommendations/rec20/rec20_rev3_Annex2e.pdf).
pub static UOM_TO_UNECE_CODE: &[(&str, &str)] = &[
    ("uom.product_uom_unit", "C62"),
    ("uom.product_uom_dozen", "DZN"),
    ("uom.product_uom_kgm", "KGM"),
    ("uom.product_uom_gram", "GRM"),
    ("uom.product_uom_day", "DAY"),
    ("uom.product_uom_hour", "HUR"),
    ("uom.product_uom_minute", "MIN"),
    ("uom.product_uom_ton", "TNE"),
    ("uom.product_uom_meter", "MTR"),
    ("uom.product_uom_km", "KMT"),
    ("uom.product_uom_cm", "CMT"),
    ("uom.product_uom_litre", "LTR"),
    ("uom.product_uom_lb", "LBR"),
    ("uom.product_uom_oz", "ONZ"),
    ("uom.product_uom_inch", "INH"),
    ("uom.product_uom_foot", "FOT"),
    ("uom.product_uom_mile", "SMI"),
    ("uom.product_uom_floz", "OZA"),
    ("uom.product_uom_qt", "QTL"),
    ("uom.product_uom_gal", "GLL"),
    ("uom.product_uom_cubic_meter", "MTQ"),
    ("uom.product_uom_cubic_inch", "INQ"),
    ("uom.product_uom_cubic_foot", "FTQ"),
    ("uom.uom_square_meter", "MTK"),
    ("uom.uom_square_foot", "FTK"),
    ("uom.product_uom_yard", "YRD"),
    ("uom.product_uom_millimeter", "MMT"),
    ("uom.product_uom_kwh", "KWH"),
];

/// `class UomUom(models.Model)` (uom_uom.py:35): `_inherit = "uom.uom"`.
pub struct UomUom;

impl ModelDef for UomUom {
    fn module(&self) -> &'static str {
        "account"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["uom.uom"]) // _inherit, no _name
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![FieldDef::char("fiscal_country_codes").compute("_compute_fiscal_country_codes")]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.depends_context("allowed_company_ids")
            Method::new("_compute_fiscal_country_codes", _compute_fiscal_country_codes)
                .depends_context(&["allowed_company_ids"]),
            Method::new("_get_unece_code", _get_unece_code),
            // @api.model
            Method::new("_get_uom_from_unece_code", _get_uom_from_unece_code).model(),
        ]
    }
}

method! {
    /// `_compute_fiscal_country_codes(self)` (uom_uom.py:41),
    /// `@api.depends_context("allowed_company_ids")`.
    pub async fn _compute_fiscal_country_codes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let companies = recs.env().companies().await?;
        let mut codes = Vec::new();
        for company in companies.iter() {
            let country = company.recs("account_fiscal_country_id").await?;
            if !country.is_empty() {
                codes.push(country.get("code").await?);
            }
        }
        let codes = codes.iter().map(Value::to_string).collect::<Vec<_>>().join(",");
        for record in recs.iter() {
            record.set("fiscal_country_codes", codes.clone()).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_unece_code(self)` (uom_uom.py:45): the UNECE code of the unit of
    /// measure, `C62` (units) as the default.
    pub async fn _get_unece_code(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        // `xml_ids = self._get_external_ids().get(self.id, [])` - the
        // BaseModel helper answers `{model: {id: [xml ids]}}`.
        let xml_id = recs.id()?.as_i64().unwrap_or_default();
        let external_ids = recs.call("_get_external_ids", &[], &Object::new()).await?;
        let xml_ids: Vec<String> = match external_ids {
            Ret::Value(value) => value
                .get(recs.model_name())
                .and_then(|by_id| by_id.get(&xml_id.to_string()))
                .and_then(Value::as_slice)
                .map(|items| items.iter().map(Value::to_string).collect::<Vec<_>>())
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        // `matches = list(set(xml_ids) & set(UOM_TO_UNECE_CODE.keys()))` -
        // Python's set order is arbitrary; the port takes the first match in
        // the xml ids order (see the status file, Deviations).
        let matches = xml_ids.iter().find(|xml_id| UOM_TO_UNECE_CODE.iter().any(|(key, _code)| key == *xml_id));
        let code = match matches {
            Some(xml_id) => UOM_TO_UNECE_CODE
                .iter()
                .find(|(key, _code)| key == xml_id)
                .map(|(_key, code)| *code)
                .unwrap_or("C62"),
            None => "C62",
        };
        Ok(Ret::Value(Value::from(code)))
    }
}

method! {
    /// `_get_uom_from_unece_code(self, unece_code)` (uom_uom.py:53),
    /// `@api.model`: the unit of measure of a UNECE code.
    pub async fn _get_uom_from_unece_code(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let unece_code: String = p.get("unece_code", String::new())?;
        p.done()?;
        let mut uom_xmlid = "uom.product_uom_unit";
        for (xml_id, code) in UOM_TO_UNECE_CODE {
            if code.eq_ignore_ascii_case(&unece_code) {
                uom_xmlid = xml_id;
                break;
            }
        }
        // `self.env.ref(uom_xmlid, raise_if_not_found=False)`
        let uom = recs.env().ref_(uom_xmlid, false).await?;
        Ok(Ret::Records(uom.unwrap_or_else(|| recs.env().model("uom.uom").browse(()))))
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use odoo_orm::environments::Environment;
    use odoo_orm::identifiers::Id;

    use odoo_orm::model_class::{MethodChain, ModelClass};
    use odoo_orm::records::Records;
    use odoo_orm::registry::Registry;

    #[test]
    fn test_uom_to_unece_code_table_matches_the_python_dict() {
        // the 29 entries of the Python dict, in order
        assert_eq!(UOM_TO_UNECE_CODE.len(), 28);
        assert_eq!(UOM_TO_UNECE_CODE[0], ("uom.product_uom_unit", "C62"));
        assert_eq!(UOM_TO_UNECE_CODE[1], ("uom.product_uom_dozen", "DZN"));
        assert_eq!(UOM_TO_UNECE_CODE[2], ("uom.product_uom_kgm", "KGM"));
        assert_eq!(UOM_TO_UNECE_CODE[3], ("uom.product_uom_gram", "GRM"));
        assert_eq!(UOM_TO_UNECE_CODE[4], ("uom.product_uom_day", "DAY"));
        assert_eq!(UOM_TO_UNECE_CODE[5], ("uom.product_uom_hour", "HUR"));
        assert_eq!(UOM_TO_UNECE_CODE[6], ("uom.product_uom_minute", "MIN"));
        assert_eq!(UOM_TO_UNECE_CODE[7], ("uom.product_uom_ton", "TNE"));
        assert_eq!(UOM_TO_UNECE_CODE[8], ("uom.product_uom_meter", "MTR"));
        assert_eq!(UOM_TO_UNECE_CODE[9], ("uom.product_uom_km", "KMT"));
        assert_eq!(UOM_TO_UNECE_CODE[10], ("uom.product_uom_cm", "CMT"));
        assert_eq!(UOM_TO_UNECE_CODE[11], ("uom.product_uom_litre", "LTR"));
        assert_eq!(UOM_TO_UNECE_CODE[12], ("uom.product_uom_lb", "LBR"));
        assert_eq!(UOM_TO_UNECE_CODE[13], ("uom.product_uom_oz", "ONZ"));
        assert_eq!(UOM_TO_UNECE_CODE[14], ("uom.product_uom_inch", "INH"));
        assert_eq!(UOM_TO_UNECE_CODE[15], ("uom.product_uom_foot", "FOT"));
        assert_eq!(UOM_TO_UNECE_CODE[16], ("uom.product_uom_mile", "SMI"));
        assert_eq!(UOM_TO_UNECE_CODE[17], ("uom.product_uom_floz", "OZA"));
        assert_eq!(UOM_TO_UNECE_CODE[18], ("uom.product_uom_qt", "QTL"));
        assert_eq!(UOM_TO_UNECE_CODE[19], ("uom.product_uom_gal", "GLL"));
        assert_eq!(UOM_TO_UNECE_CODE[20], ("uom.product_uom_cubic_meter", "MTQ"));
        assert_eq!(UOM_TO_UNECE_CODE[21], ("uom.product_uom_cubic_inch", "INQ"));
        assert_eq!(UOM_TO_UNECE_CODE[22], ("uom.product_uom_cubic_foot", "FTQ"));
        assert_eq!(UOM_TO_UNECE_CODE[23], ("uom.uom_square_meter", "MTK"));
        assert_eq!(UOM_TO_UNECE_CODE[24], ("uom.uom_square_foot", "FTK"));
        assert_eq!(UOM_TO_UNECE_CODE[25], ("uom.product_uom_yard", "YRD"));
        assert_eq!(UOM_TO_UNECE_CODE[26], ("uom.product_uom_millimeter", "MMT"));
        assert_eq!(UOM_TO_UNECE_CODE[27], ("uom.product_uom_kwh", "KWH"));
        // the codes are unique
        let mut codes: Vec<&str> = UOM_TO_UNECE_CODE.iter().map(|(_key, code)| *code).collect();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), UOM_TO_UNECE_CODE.len());
    }

    #[test]
    fn test_meta_and_fields_match_the_python_extension() {
        let def = UomUom;
        assert_eq!(def.module(), "account");
        let meta = def.meta();
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["uom.uom".to_string()]);
        let fields = def.fields();
        assert_eq!(fields.len(), 1);
        assert_eq!(fields[0].name, "fiscal_country_codes");
        assert_eq!(fields[0].compute.as_ref().and_then(odoo_orm::fields::MethodSpec::as_name), Some("_compute_fiscal_country_codes"));
        let methods = def.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec!["_compute_fiscal_country_codes", "_get_unece_code", "_get_uom_from_unece_code"],
        );
        assert_eq!(methods[0].flags.depends_context, vec!["allowed_company_ids"]);
        assert!(methods[2].flags.model); // @api.model
    }

    /// A `uom.uom` fixture whose `_get_external_ids` answers the given xml
    /// ids, to test the UNECE lookup without a database.
    fn test_env_with_xmlids(xmlids: Vec<&str>) -> Environment {
        let mut registry = Registry::init("test_db", Vec::new());
        let mut class = ModelClass::new("uom.uom", ModelMeta::new("uom.uom"));
        class.fields.insert("id".into(), FieldDef::id());
        class.fields.insert("name".into(), FieldDef::char("name"));
        let mut chains: std::collections::HashMap<String, Vec<Method>> = std::collections::HashMap::new();
        for method in odoo_orm::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for method in UomUom.methods() {
            chains.entry(method.name.to_string()).or_default().insert(0, method);
        }
        // the fake `_get_external_ids`, more derived than the BaseModel's one
        // (which walks ir.model.data)
        chains
            .entry("_get_external_ids".to_string())
            .or_default()
            .insert(0, Method::new("_get_external_ids", fake_get_external_ids));
        class.methods = chains
            .into_iter()
            .map(|(name, methods)| (name, Arc::new(MethodChain::from_methods(methods))))
            .collect();
        registry.set_model("uom.uom", Arc::new(class));
        let env = Environment::detached(Arc::new(registry));
        // stash the xml ids: the fake `_get_external_ids` reads them from the
        // thread-local
        TEST_XMLIDS.with(|cell| *cell.borrow_mut() = Some(xmlids.into_iter().map(str::to_string).collect()));
        env
    }

    thread_local! {
        static TEST_XMLIDS: std::cell::RefCell<Option<Vec<String>>> = const { std::cell::RefCell::new(None) };
    }

    // The fake `_get_external_ids`: `{model: {id: [xml ids]}}` from the
    // thread-local stash.
    method! {
        async fn fake_get_external_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Params::new(args, kwargs).done()?;
            let xmlids = TEST_XMLIDS.with(|cell| cell.borrow().clone()).unwrap_or_default();
            let mut by_id = Object::new();
            let id = recs.id()?.as_i64().unwrap_or_default();
            by_id.insert(id.to_string(), Value::from_vec(xmlids.into_iter().map(Value::from).collect::<Vec<_>>()));
            let mut result = Object::new();
            result.insert(recs.model_name().to_string(), Value::Object(by_id));
            Ok(Ret::Value(Value::Object(result)))
        }
    }

    #[tokio::test]
    async fn test_get_unece_code_matches_and_defaults() {
        // a unit whose xml id is in the table
        let env = test_env_with_xmlids(vec!["uom.product_uom_litre", "uom.other"]);
        let class = env.registry().models.get("uom.uom").unwrap().clone();
        let recs = Records::new(env.clone(), class, vec![Id::Db(1)]);
        let code = match recs.call("_get_unece_code", &[], &Object::new()).await.unwrap() {
            Ret::Value(value) => value,
            _ => panic!("expected a value"),
        };
        assert_eq!(code, v!("LTR"));

        // no match: the C62 default
        let env = test_env_with_xmlids(vec!["uom.unknown_uom"]);
        let class = env.registry().models.get("uom.uom").unwrap().clone();
        let recs = Records::new(env.clone(), class, vec![Id::Db(1)]);
        let code = match recs.call("_get_unece_code", &[], &Object::new()).await.unwrap() {
            Ret::Value(value) => value,
            _ => panic!("expected a value"),
        };
        assert_eq!(code, v!("C62"));

        // no external ids at all
        let env = test_env_with_xmlids(vec![]);
        let class = env.registry().models.get("uom.uom").unwrap().clone();
        let recs = Records::new(env.clone(), class, vec![Id::Db(1)]);
        let code = match recs.call("_get_unece_code", &[], &Object::new()).await.unwrap() {
            Ret::Value(value) => value,
            _ => panic!("expected a value"),
        };
        assert_eq!(code, v!("C62"));
    }
}
