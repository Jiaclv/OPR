//! Port of `odoo/addons/base/models/res_partner_bank.py` -- `ResPartnerBank`
//! (`res.partner.bank`) and the account-number sanitization.
//! (unit base-res-partner-2)

use std::sync::LazyLock;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, SelectionSpec};
use odoo_orm::method;
use odoo_orm::method::Method;
use odoo_orm::model_class::SqlConstraint;
use odoo_orm::prelude::*;
use regex::Regex;

// -------------------------------------------------------------------------
// Module-level function
// -------------------------------------------------------------------------

/// `sanitize_account_number(account_number)` (res_partner_bank.py:8): the
/// account number without separators, uppercased; `False` for a falsy input.
pub fn sanitize_account_number(account_number: &Value) -> Value {
    static NON_WORD_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\W+").unwrap());
    if account_number.is_truthy() {
        let cleaned = NON_WORD_RE
            .replace_all(account_number.as_str().unwrap_or_default(), "")
            .to_string();
        return Value::from(cleaned.to_uppercase());
    }
    Value::Bool(false)
}

// -------------------------------------------------------------------------
// ResPartnerBank
// -------------------------------------------------------------------------

/// `class ResPartnerBank(models.Model)` (res_partner_bank.py:14): represents
/// a bank account owned by a partner (customer, vendor, or company). It
/// stores the account number (IBAN), bank details, and owner information.
pub struct ResPartnerBank;

impl ModelDef for ResPartnerBank {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("res.partner.bank")
            .description("Bank Account")
            .rec_name("account_number")
            .order("sequence, id")
            .sql_constraint(SqlConstraint::new(
                "_unique_number",
                "unique(sanitized_account_number, partner_id)",
                "The combination Account Number/Partner must be unique.",
            ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        let mut fields = vec![
            FieldDef::boolean("active").default(v!(true)),
            FieldDef::selection(
                "account_type",
                SelectionSpec::Static(vec![("bank".to_string(), "Normal".to_string())]),
            )
            .string("Type")
            .help("Bank account type: Normal, IBAN, CLABE, or other from localization. Inferred from the bank account number.")
            .compute("_compute_account_type"),
            FieldDef::char("account_number")
                .string("Account Number")
                .required(true)
                .search("_search_account_number"),
            FieldDef::char("sanitized_account_number")
                .string("Sanitized Account Number")
                .compute("_compute_sanitized_account_number")
                .readonly(true)
                .store(true),
            FieldDef::char("holder_name")
                .string("Holder Name")
                .help("Account holder name in case it is different than the name of the partner.")
                .compute("_compute_account_holder_name")
                .readonly(false)
                .store(true),
            FieldDef::many2one("partner_id", "res.partner")
                .string("Partner")
                .ondelete("cascade")
                .index(true)
                .domain(v!(["|", v!(["is_company", "=", true]), v!(["parent_id", "=", false])]))
                .required(true),
            FieldDef::boolean("allow_out_payment")
                .string("Trust Bank Account")
                .help("This account can be used for outgoing payments")
                .default(v!(false))
                .copy(false)
                .readonly(false),
            // bank fields
            FieldDef::char("bank_name"),
            FieldDef::char("street"),
            FieldDef::char("street2"),
            FieldDef::char("zip"),
            FieldDef::char("city"),
            FieldDef::many2one("state_id", "res.country.state")
                .string("Fed. State")
                .domain("[('country_id', '=?', country_id)]"),
            FieldDef::many2one("country_id", "res.country")
                .compute("_compute_country_id")
                .precompute(true)
                .store(true)
                .readonly(false),
            FieldDef::char("country_code").related("country_id.code"),
            FieldDef::char("bank_bic")
                .string("BIC/SWIFT")
                .help("Bank Identifier Code for international wires in the format Bank Code (4 letters) + Country Code (2 letters) + Location Code (2 letters/numbers) + Optional Branch Code (3 letters/numbers).")
                .index(true),
            FieldDef::many2one("clearing_label_id", "clearing.label")
                .required(true)
                .compute("_compute_clearing_label_id")
                .precompute(true)
                .store(true)
                .readonly(false),
            FieldDef::char("clearing_number")
                .string("Clearing Number")
                .help("A clearing number (or routing number) refers to a bank, branch, or location and is used by domestic money transfer protocols (from/to bank accounts in the same country)."),
            FieldDef::boolean("show_clearing_number").compute("_compute_show_clearing_number"),
            FieldDef::integer("sequence").default(v!(10)),
            FieldDef::many2one("company_id", "res.company").string("Company").index(true),
            FieldDef::text("note").string("Notes"),
            FieldDef::integer("color").compute("_compute_color"),
        ];
        // `index='btree_not_null'` of `country_id` -- the `.index()` builder
        // only takes a boolean, so set the `IndexSpec` directly.
        for field in &mut fields {
            if field.name == "country_id" {
                field.index = Some(odoo_orm::fields::IndexSpec::BTreeNotNull);
            }
        }
        fields
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_check_clearing_number", _check_clearing_number)
                .constrains(&["clearing_label_id", "clearing_number"]),
            Method::new("_get_clearing_number", _get_clearing_number),
            Method::new("_compute_clearing_label_id", _compute_clearing_label_id)
                .depends(&["country_id"]),
            Method::new("_compute_show_clearing_number", _compute_show_clearing_number)
                .depends(&["country_id"]),
            Method::new("_compute_sanitized_account_number", _compute_sanitized_account_number)
                .depends(&["account_number"]),
            Method::new("_compute_country_id", _compute_country_id)
                .depends(&["partner_id.country_id", "company_id.country_id"]),
            Method::new("open_linked_partner_id", open_linked_partner_id),
            Method::new("_search_account_number", _search_account_number),
            Method::new("retrieve_account_type", retrieve_account_type).model(),
            Method::new("_compute_account_type", _compute_account_type).depends(&["account_number"]),
            Method::new("_compute_account_holder_name", _compute_account_holder_name)
                .depends(&["partner_id"]),
            Method::new("_compute_display_name", _compute_display_name)
                .depends(&["account_number", "bank_name"]),
            Method::new("_compute_color", _compute_color).depends(&["allow_out_payment"]),
            Method::new("_sanitize_vals", _sanitize_vals),
            Method::new("create", create).create_multi(),
            Method::new("write", write),
            Method::new("_onchange_country_id", _onchange_country_id).onchange(&["country_id"]),
            Method::new("_onchange_state_id", _onchange_state_id).onchange(&["state_id"]),
            Method::new("_user_can_trust", _user_can_trust),
            Method::new("_find_or_create_bank_account", _find_or_create_bank_account),
            // `_check_company_domain = models.check_company_domain_parent_of`
            // (res_partner_bank.py:20): the class attribute assignment makes
            // `check_company_domain_parent_of` the model's company domain.
            Method::new("_check_company_domain", _check_company_domain),
        ]
    }
}

method! {
    /// `_check_clearing_number(self)` (res_partner_bank.py:95).
    async fn _check_clearing_number(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        static CA_ROUTING_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^0\d{8}$").unwrap());
        static NON_WORD_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\W").unwrap());
        static US_ROUTING_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d{1,9}$").unwrap());
        for account in recs.filtered_field("clearing_number").await?.iter() {
            let clearing_number = account.get("clearing_number").await?;
            let clearing_number = clearing_number.as_str().unwrap_or_default();
            let clearing_label = account.recs("clearing_label_id").await?;
            let country_code = if clearing_label.is_empty() {
                Value::Null
            } else {
                clearing_label.get("country_code").await?
            };
            let country_code = country_code.as_str().unwrap_or_default();
            if country_code == "AU" {
                let test_bsb = clearing_number.replace([' ', '-'], "");
                if !test_bsb.is_empty()
                    && (test_bsb.chars().count() != 6 || !test_bsb.chars().all(|c| c.is_ascii_digit()))
                {
                    return Err(OdooError::validation(
                        "BSB is not valid (expected format is \"NNN-NNN\"). Please rectify.",
                    ));
                }
            }
            if country_code == "CA" {
                let stripped = NON_WORD_RE.replace_all(clearing_number, "").to_string();
                if !CA_ROUTING_RE.is_match(&stripped) {
                    return Err(OdooError::validation(
                        "The Routing Number (EFT) for electronic transfer must be a 9 digit number: \
                         a 0, followed by a 3-digit institution number and a 5-digit transit number.",
                    ));
                }
            }
            if country_code == "HK" && clearing_number.chars().count() != 3 {
                return Err(OdooError::validation("Bank Code length must be 3."));
            }
            if country_code == "JP"
                && (clearing_number.chars().count() != 3
                    || !clearing_number.chars().all(|c| c.is_ascii_digit()))
            {
                return Err(OdooError::validation(
                    "Zengin Branch Code must consist of 3 digits.",
                ));
            }
            if country_code == "SA"
                && (clearing_number.chars().count() != 4
                    || !clearing_number.chars().all(|c| c.is_ascii_alphabetic())
                    || !clearing_number.chars().all(|c| c.is_ascii_uppercase()))
            {
                return Err(OdooError::validation(
                    "Bank SARIE ID must consist of 4 upper case English letter.",
                ));
            }
            if country_code == "US" && !US_ROUTING_RE.is_match(clearing_number) {
                return Err(OdooError::validation(
                    "Routing Number should only contain numbers (maximum 9 digits).",
                ));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_clearing_number(self, country_code=False)` (res_partner_bank.py:111).
    async fn _get_clearing_number(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let country_code: Value = p.get("country_code", Value::Bool(false))?;
        p.done()?;
        if recs.is_empty() {
            return Ok(Ret::Value(Value::Null));
        }
        recs.ensure_one()?;
        let clearing_label = recs.recs("clearing_label_id").await?;
        // return self.clearing_label_id.country_code == country_code and self.clearing_number
        let label_country_code = if clearing_label.is_empty() {
            Value::Null
        } else {
            clearing_label.get("country_code").await?
        };
        if label_country_code.py_eq(&country_code) {
            Ok(Ret::Value(recs.get("clearing_number").await?))
        } else {
            Ok(Ret::Value(Value::Bool(false)))
        }
    }
}

method! {
    /// `_compute_clearing_label_id(self)` (res_partner_bank.py:118).
    async fn _compute_clearing_label_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // domain=[('country_id', 'in', self.mapped('country_id').ids + [False])]
        let mapped_countries = recs.mapped("country_id").await?;
        let mut country_ids: Vec<Value> = mapped_countries.iter().cloned().collect();
        country_ids.push(Value::Bool(false));
        let rows = recs
            .model("clearing.label")
            ._read_group(
                &v!([v!(["country_id", "in", Value::from_vec(country_ids)])]),
                &["country_id".to_string()],
                &["id:recordset".to_string()],
                &[],
                0,
                None,
                None,
            )
            .await?;
        let mut country_to_ids: Vec<(Value, Value)> = Vec::new();
        for row in rows {
            let Some(parts) = row.as_slice() else { continue };
            if parts.len() >= 2 {
                country_to_ids.push((parts[0].clone(), parts[1].clone()));
            }
        }
        // default_clearing_label = country_to_clearing_label.get(self.env['res.country'])
        // -- the group of the empty country (the falsy groupby key)
        let default_clearing_label = country_to_ids
            .iter()
            .find(|(country, _)| !country.is_truthy())
            .map(|(_, ids)| ids.clone());
        for account in recs.iter() {
            let account_country = account.get("country_id").await?;
            let group_ids = country_to_ids
                .iter()
                .find(|(country, _)| country.py_eq(&account_country))
                .map(|(_, ids)| ids.clone())
                .or_else(|| default_clearing_label.clone())
                .unwrap_or(Value::Bool(false));
            // Python assigns the recordset of the group; a many2one keeps its
            // first record (the port stores that first id).
            let first_id = group_ids
                .as_slice()
                .and_then(|ids| ids.first())
                .cloned()
                .unwrap_or(Value::Bool(false));
            account.set("clearing_label_id", first_id).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_show_clearing_number(self)` (res_partner_bank.py:129).
    async fn _compute_show_clearing_number(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let sepa_zone = recs
            .env()
            .ref_("base.sepa_zone", true)
            .await?
            .ok_or_else(|| OdooError::missing("No matching record found for external id 'base.sepa_zone'"))?;
        let sepa_countries = sepa_zone.recs("country_ids").await?;
        let clearing_label_countries = recs
            .model("clearing.label")
            .search(&v!([]), 0, None, None)
            .await?
            .recs("country_id")
            .await?;
        let excluded_countries = sepa_countries.difference(&clearing_label_countries)?;
        for account in recs.iter() {
            let country = account.recs("country_id").await?;
            let excluded = !country.is_empty() && excluded_countries.contains(&country)?;
            account.set("show_clearing_number", Value::from(!excluded)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_sanitized_account_number(self)` (res_partner_bank.py:137).
    async fn _compute_sanitized_account_number(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for account in recs.iter() {
            let account_number = account.get("account_number").await?;
            account
                .set("sanitized_account_number", sanitize_account_number(&account_number))
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_country_id(self)` (res_partner_bank.py:142).
    async fn _compute_country_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        async fn related_country(recs: &Records, field: &str) -> OdooResult<Value> {
            let related = recs.recs(field).await?;
            if related.is_empty() {
                return Ok(Value::Bool(false));
            }
            related.get("country_id").await
        }
        for account in recs.iter() {
            let country = account.get("country_id").await?;
            if country.is_truthy() {
                continue;
            }
            let partner_country = related_country(&account, "partner_id").await?;
            let company_country = related_country(&account, "company_id").await?;
            let value = if partner_country.is_truthy() {
                partner_country
            } else if company_country.is_truthy() {
                company_country
            } else {
                recs.env().company().await?.get("country_id").await?
            };
            account.set("country_id", value).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `open_linked_partner_id(self)` (res_partner_bank.py:147).
    async fn open_linked_partner_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let partner = recs.recs("partner_id").await?;
        // `res.partner._get_records_action` is ported by unit base-ir-ui-view-base
        let action = partner.call("_get_records_action", &[], &Object::new()).await?;
        Ok(action)
    }
}

method! {
    /// `_search_account_number(self, operator, value)` (res_partner_bank.py:150).
    async fn _search_account_number(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let value: Value = p.get("value", Value::Null)?;
        p.done()?;
        let _ = recs;
        let sanitized = if operator == "in" || operator == "not in" {
            let items = value
                .as_slice()
                .map(|items| items.iter().map(sanitize_account_number).collect::<Vec<_>>())
                .unwrap_or_default();
            Value::from_vec(items)
        } else {
            sanitize_account_number(&value)
        };
        let leaf = Value::from_vec(vec![
            Value::from("sanitized_account_number"),
            Value::from(operator.as_str()),
            sanitized,
        ]);
        Ok(Ret::Value(Value::from_vec(vec![leaf])))
    }
}

method! {
    /// `retrieve_account_type(self, account_number)` (res_partner_bank.py:157):
    /// to be overridden by subclasses in order to support other account_types.
    async fn retrieve_account_type(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _account_number: Value = p.get("account_number", Value::Null)?;
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(v!("bank")))
    }
}

method! {
    /// `_compute_account_type(self)` (res_partner_bank.py:164).
    async fn _compute_account_type(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for account in recs.iter() {
            let account_number = account.get("account_number").await?;
            let account_type = recs
                .call("retrieve_account_type", &[account_number], &Object::new())
                .await?;
            let account_type = match account_type {
                odoo_orm::method::Ret::Value(value) => value,
                _ => Value::Null,
            };
            account.set("account_type", account_type).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_account_holder_name(self)` (res_partner_bank.py:169).
    async fn _compute_account_holder_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for account in recs.iter() {
            let holder_name = account.get("holder_name").await?;
            if holder_name.is_truthy() {
                continue;
            }
            let partner = account.recs("partner_id").await?;
            let name = if partner.is_empty() {
                Value::Bool(false)
            } else {
                partner.get("name").await?
            };
            account.set("holder_name", name).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_display_name(self)` (res_partner_bank.py:175).
    async fn _compute_display_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for account in recs.iter() {
            let account_number = account.get("account_number").await?;
            let bank_name = account.get("bank_name").await?;
            let display_name = if bank_name.is_truthy() {
                Value::from(format!(
                    "{} - {}",
                    account_number.to_string(),
                    bank_name.to_string(),
                ))
            } else {
                account_number
            };
            account.set("display_name", display_name).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_color(self)` (res_partner_bank.py:180).
    async fn _compute_color(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for account in recs.iter() {
            let allow_out_payment = account.get("allow_out_payment").await?;
            account.set("color", Value::from(if allow_out_payment.is_truthy() { 10 } else { 1 })).await?;
        }
        Ok(Ret::None)
    }
}

/// The body of `_sanitize_vals(self, vals)` (res_partner_bank.py:184),
/// mutating the given vals dict like Python does.
async fn sanitize_vals(recs: &Records, vals: &mut Object) -> OdooResult<()> {
    if let Some(sanitized) = vals.shift_remove("sanitized_account_number") {
        // do not allow to write on sanitized directly
        vals.insert("account_number".into(), sanitized);
    }
    if let Some(account_number) = vals.get("account_number").cloned() {
        vals.insert(
            "sanitized_account_number".into(),
            sanitize_account_number(&account_number),
        );
    }
    if vals.get("bank_bic").map(Value::is_truthy).unwrap_or(false) {
        let bank_bic = vals
            .get("bank_bic")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_uppercase();
        vals.insert("bank_bic".into(), Value::from(bank_bic.as_str()));
    }
    let _ = recs;
    Ok(())
}

method! {
    /// `_sanitize_vals(self, vals)` (res_partner_bank.py:184). Deviation:
    /// Python mutates `vals` in place; the port cannot mutate the caller's
    /// dict through a dynamic call, so the sanitized dict is *returned*.
    async fn _sanitize_vals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mut vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        sanitize_vals(recs, &mut vals).await?;
        Ok(Ret::Value(Value::Object(vals)))
    }
}

method! {
    /// `create(self, vals_list)` (res_partner_bank.py:193): sanitize the
    /// values, then run the base create with them (Python:
    /// `super().create(vals_list)`).
    async fn create(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list: Value = p.get("vals_list", Value::Null)?;
        p.done()?;
        let mut vals_list = match &vals_list {
            // backward compatibility: `vals_list` may be a dictionary
            Value::Object(_) => vec![Object::from_value(&vals_list)?],
            _ => {
                let items = Vec::<Value>::from_value(&vals_list)?;
                let mut vals_list = Vec::with_capacity(items.len());
                for item in &items {
                    vals_list.push(Object::from_value(item)?);
                }
                vals_list
            }
        };
        for vals in &mut vals_list {
            // self._sanitize_vals(vals) -- through the method chain, so a
            // localization override is honored; the sanitized dict comes back
            // (see `_sanitize_vals`)
            let sanitized = recs
                .call("_sanitize_vals", &[Value::Object(std::mem::take(vals))], &Object::new())
                .await?;
            if let odoo_orm::method::Ret::Value(Value::Object(sanitized)) = sanitized {
                *vals = sanitized;
            }
        }
        let records = recs.create(vals_list).await?;
        Ok(Ret::Records(records))
    }
}

method! {
    /// `write(self, vals)` (res_partner_bank.py:198): sanitize the values,
    /// then run the base write with them (Python: `super().write(vals)`).
    async fn write(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mut vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        let sanitized = recs
            .call("_sanitize_vals", &[Value::Object(vals.clone())], &Object::new())
            .await?;
        if let odoo_orm::method::Ret::Value(Value::Object(sanitized)) = sanitized {
            vals = sanitized;
        }
        recs.write(vals).await?;
        Ok(Ret::Value(v!(true)))
    }
}

method! {
    /// `_onchange_country_id(self)` (res_partner_bank.py:203).
    async fn _onchange_country_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let country = recs.get("country_id").await?;
        if country.is_truthy() {
            let state = recs.recs("state_id").await?;
            let state_country = if state.is_empty() {
                Value::Bool(false)
            } else {
                state.get("country_id").await?
            };
            if !country.py_eq(&state_country) {
                recs.set("state_id", Value::Bool(false)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_onchange_state_id(self)` (res_partner_bank.py:208).
    async fn _onchange_state_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let state = recs.recs("state_id").await?;
        if !state.is_empty() {
            let state_country = state.get("country_id").await?;
            if state_country.is_truthy() {
                recs.set("country_id", state_country).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_user_can_trust(self)` (res_partner_bank.py:212).
    async fn _user_can_trust(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        Ok(Ret::Value(v!(true)))
    }
}

method! {
    /// `_find_or_create_bank_account(self, account_number, partner, company, *,
    /// allow_company_account_creation=False, extra_create_vals=None)`
    /// (res_partner_bank.py:216): find a bank account for the given partner
    /// and number. Create it if it doesn't exist.
    ///
    /// Manage different corner cases:
    ///
    /// - make sure that we don't try to create the bank number if we look for
    ///   it but it exists restricted in another company; because of the unique
    ///   constraint
    /// - make sure that we don't create a bank account number for one of the
    ///   database's companies, unless `allow_company_account_creation` is
    ///   specified
    ///
    /// :param account_number: the bank account number to search for (or to create)
    /// :param partner: the partner linked to the account number
    /// :param company: the company that the bank needs to be accessible from
    ///     (only for searching)
    /// :param allow_company_account_creation: whether we disable the
    ///     protection to create an account for our own companies
    /// :param extra_create_vals: values to be added when creating the account,
    ///     but not to write if the account was found and e.g. modified
    ///     manually beforehands
    ///
    /// The recordset parameters (``partner``, ``company``) travel through
    /// dynamic calls as ids (a recordset cannot, contract §13).
    async fn _find_or_create_bank_account(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let account_number: String = p.get("account_number", String::new())?;
        let partner_value: Value = p.get("partner", Value::Bool(false))?;
        let company_value: Value = p.get("company", Value::Bool(false))?;
        let allow_company_account_creation: bool = p.get("allow_company_account_creation", false)?;
        let extra_create_vals: Option<Object> = p.opt("extra_create_vals")?;
        p.done()?;
        let partner = recs.model("res.partner").browse(ids_of_value(&partner_value));
        let company = recs.model("res.company").browse(ids_of_value(&company_value));

        let commercial_partner = partner.recs("commercial_partner_id").await?;
        let commercial_id = commercial_partner
            .ids()
            .first()
            .and_then(|id| id.as_i64())
            .map(Value::Int)
            .unwrap_or(Value::Bool(false));
        let mut bank_account = recs
            .model("res.partner.bank")
            .sudo(true)
            .with_context(vals! {"active_test": Value::Bool(false)})
            .search(
                &v!([
                    v!(["account_number", "=", account_number.as_str()]),
                    v!(["partner_id", "child_of", commercial_id]),
                ]),
                0,
                None,
                None,
            )
            .await?;
        if bank_account.is_empty() {
            let partner_in_company = partner_in_cached_companies(recs, &partner).await?;
            if !allow_company_account_creation && partner_in_company {
                let partner_display = partner.get("display_name").await?;
                return Err(OdooError::user(format!(
                    "Please add your own bank account manually: {account_number} ({})",
                    partner_display.to_string(),
                )));
            }
            let mut create_vals = extra_create_vals.unwrap_or_default();
            create_vals.insert("account_number".into(), Value::from(account_number.as_str()));
            create_vals.insert(
                "partner_id".into(),
                partner.ids().first().and_then(|id| id.as_i64()).map(Value::Int).unwrap_or(Value::Bool(false)),
            );
            create_vals.insert("allow_out_payment".into(), Value::Bool(false));
            bank_account = recs
                .model("res.partner.bank")
                .with_context(odoo_orm::records::ContextReplace(odoo_tools::misc::clean_context(
                    recs.env().context(),
                )))
                .create(vec![create_vals])
                .await?;
        }
        let company_domain = recs
            .model("res.partner.bank")
            .call("_check_company_domain", &[rec_ids_value_of(&company)?], &Object::new())
            .await?;
        let company_domain = match company_domain {
            odoo_orm::method::Ret::Value(value) => value,
            _ => v!([]),
        };
        let mut domain_items = company_domain.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
        domain_items.push(Value::from_vec(vec![v!("active"), v!("="), Value::Bool(true)]));
        let domain = odoo_orm::domains::Domain::new(&Value::from_vec(domain_items))?;
        let found = bank_account.filtered_domain(&domain).await?;
        // sorted(lambda b: b.partner_id != partner).sudo(False)[:1]
        let partner_clone = partner.clone();
        let sorted = found
            .sorted_by(
                |b| {
                    let partner = partner_clone.clone();
                    async move {
                        let b_partner = b.recs("partner_id").await?;
                        Ok(Value::from(b_partner != partner))
                    }
                },
                false,
            )
            .await?
            .sudo(false)
            .slice(0, Some(1));
        Ok(Ret::Records(sorted))
    }
}

/// The record ids a dynamic-call argument stands for (an id, a list of ids or
/// a falsy value).
fn ids_of_value(value: &Value) -> Vec<odoo_orm::identifiers::Id> {
    let mut ids = Vec::new();
    match value {
        Value::Int(id) => ids.push(odoo_orm::identifiers::Id::Db(*id)),
        items @ (Value::Array(_) | Value::Tuple(_)) => {
            if let Some(items) = items.as_slice() {
                ids.extend(items.iter().filter_map(|v| v.as_i64().map(odoo_orm::identifiers::Id::Db)));
            }
        }
        _ => {}
    }
    ids
}

/// The ids of a recordset as the `Value` a dynamic call carries (an empty
/// recordset gives `False`).
fn rec_ids_value_of(recs: &Records) -> OdooResult<Value> {
    let mut ids = Vec::with_capacity(recs.len());
    for id in recs.ids() {
        match id.as_i64() {
            Some(id) => ids.push(Value::Int(id)),
            None => {
                return Err(OdooError::internal(
                    "cannot pass a not-yet-saved recordset through a dynamic call",
                ));
            }
        }
    }
    if ids.is_empty() {
        return Ok(Value::Bool(false));
    }
    Ok(Value::from_vec(ids))
}

/// `partner.id in self.env['res.company']._cached_data()['partner_id']`
/// (res_partner_bank.py:239).
async fn partner_in_cached_companies(recs: &Records, partner: &Records) -> OdooResult<bool> {
    let Some(partner_id) = partner.ids().first().and_then(|id| id.as_i64()) else {
        return Ok(false);
    };
    let cached = recs
        .model("res.company")
        .call("_cached_data", &[], &Object::new())
        .await?;
    let cached = match cached {
        odoo_orm::method::Ret::Value(value) => value,
        _ => Value::Null,
    };
    let Some(company_partner_ids) = cached.get("partner_id") else {
        return Ok(false);
    };
    Ok(company_partner_ids
        .as_slice()
        .map(|ids| ids.iter().any(|id| id.as_i64() == Some(partner_id)))
        .unwrap_or(false))
}

method! {
    /// `_check_company_domain(self, companies)` (res_partner_bank.py:20): the
    /// class attribute assignment `_check_company_domain =
    /// models.check_company_domain_parent_of`.
    async fn _check_company_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let companies: Value = p.get("companies", Value::Null)?;
        p.done()?;
        let domain = odoo_orm::models_company::check_company_domain_parent_of(recs, &companies).await?;
        Ok(Ret::Value(domain))
    }
}

// -------------------------------------------------------------------------
// Tests (the sanitization logic, no database involved; the expectations come
// from `base/tests/test_res_partner_bank.py`)
// -------------------------------------------------------------------------

#[cfg(test)]
mod tests {

/// A minimal `block_on` for the async tests: the unit crate has no `tokio`
/// dependency, and the futures of these tests never await real I/O (they run
/// against in-memory fixtures), so a poll loop with a no-op waker is enough.
fn block_on<F: std::future::Future>(fut: F) -> F::Output {
    use std::task::{Context, Poll, Wake, Waker};

    struct NoopWake;
    impl Wake for NoopWake {
        fn wake(self: Arc<Self>) {}
    }
    let waker = Waker::from(Arc::new(NoopWake));
    let mut cx = Context::from_waker(&waker);
    let mut fut = Box::pin(fut);
    loop {
        match fut.as_mut().poll(&mut cx) {
            Poll::Ready(output) => return output,
            Poll::Pending => std::thread::yield_now(),
        }
    }
}
    use super::*;
    use std::sync::Arc;

    use odoo_orm::environments::Environment;
    use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
    use odoo_orm::registry::Registry;

    /// A `res.partner.bank` model class carrying this unit's methods, in a
    /// detached environment (no database involved).
    fn bank_recs() -> Records {
        let mut registry = Registry::init("base_res_partner_bank", Vec::new());
        let mut class = ModelClass::new("res.partner.bank", ModelMeta::new("res.partner.bank"));
        for method in ResPartnerBank.methods() {
            class.methods.insert(
                method.name.to_string(),
                Arc::new(MethodChain::from_methods(vec![method])),
            );
        }
        registry.set_model("res.partner.bank", Arc::new(class));
        let env = Environment::detached(Arc::new(registry));
        env.model("res.partner.bank")
    }

    async fn call_value(recs: &Records, method: &str, args: &[Value]) -> Value {
        match recs.call(method, args, &Object::new()).await.unwrap() {
            odoo_orm::method::Ret::Value(value) => value,
            other => panic!("expected a value from {method}, got {other:?}"),
        }
    }

    #[test]
    fn test_sanitize_account_number() {
        // test_res_partner_bank.py:35: sanitized_account_number
        assert_eq!(
            sanitize_account_number(&v!(" BE-001 2518823 03 ")),
            v!("BE001251882303"),
        );
        assert_eq!(sanitize_account_number(&v!("be-001")), v!("BE001"));
        assert_eq!(sanitize_account_number(&Value::Bool(false)), Value::Bool(false));
        assert_eq!(sanitize_account_number(&Value::Null), Value::Bool(false));
        assert_eq!(sanitize_account_number(&v!("")), Value::Bool(false));
    }

    #[test]
    fn test_meta_describes_the_python_class() {
        let bank = ResPartnerBank;
        assert_eq!(bank.module(), "base");
        let meta = bank.meta();
        assert_eq!(meta.name.as_deref(), Some("res.partner.bank"));
        assert_eq!(meta.description.as_deref(), Some("Bank Account"));
        assert_eq!(meta.rec_name.as_deref(), Some("account_number"));
        assert_eq!(meta.order.as_deref(), Some("sequence, id"));
        assert_eq!(meta.sql_constraints.len(), 1);
        assert_eq!(meta.sql_constraints[0].name, "_unique_number");
        assert_eq!(
            meta.sql_constraints[0].definition,
            "unique(sanitized_account_number, partner_id)"
        );
        let fields = bank.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        // every field of the Python class, in order
        assert_eq!(
            names,
            vec![
                "active", "account_type", "account_number", "sanitized_account_number",
                "holder_name", "partner_id", "allow_out_payment", "bank_name", "street",
                "street2", "zip", "city", "state_id", "country_id", "country_code", "bank_bic",
                "clearing_label_id", "clearing_number", "show_clearing_number", "sequence",
                "company_id", "note", "color",
            ],
        );
    }

    #[test]
    fn test_sanitize_vals_moves_sanitized_to_account_number() {
        block_on(async {
        let recs = bank_recs();
        // writing on the sanitized value writes the account number
        let result = call_value(&recs, "_sanitize_vals", &[v!({"sanitized_account_number": "BE001251882303"})]).await;
        assert_eq!(result.get("account_number").and_then(Value::as_str), Some("BE001251882303"));
        assert_eq!(result.get("sanitized_account_number").and_then(Value::as_str), Some("BE001251882303"));
        });
    }

    #[test]
    fn test_sanitize_vals_sanitizes_the_account_number() {
        block_on(async {
        let recs = bank_recs();
        let result = call_value(&recs, "_sanitize_vals", &[v!({"account_number": " be-001 2518823 03 "})]).await;
        assert_eq!(
            result.get("sanitized_account_number").and_then(Value::as_str),
            Some("BE001251882303"),
        );
        // the account number itself is kept as typed
        assert_eq!(
            result.get("account_number").and_then(Value::as_str),
            Some(" be-001 2518823 03 "),
        );
        });
    }

    #[test]
    fn test_sanitize_vals_uppercases_the_bic() {
        block_on(async {
        let recs = bank_recs();
        let result = call_value(&recs, "_sanitize_vals", &[v!({"bank_bic": "gkccbebb"})]).await;
        assert_eq!(result.get("bank_bic").and_then(Value::as_str), Some("GKCCBEBB"));
        // an empty BIC is left alone
        let result = call_value(&recs, "_sanitize_vals", &[v!({"bank_bic": ""})]).await;
        assert_eq!(result.get("bank_bic").and_then(Value::as_str), Some(""));
        });
    }

    #[test]
    fn test_search_account_number_sanitizes() {
        block_on(async {
        let recs = bank_recs();
        let result = call_value(
            &recs,
            "_search_account_number",
            &[v!("="), v!(" BE-001 2518823 03 ")],
        )
        .await;
        let leaf = result.as_slice().unwrap()[0].clone();
        let leaf = leaf.as_slice().unwrap();
        assert_eq!(leaf[0].as_str(), Some("sanitized_account_number"));
        assert_eq!(leaf[1].as_str(), Some("="));
        assert_eq!(leaf[2].as_str(), Some("BE001251882303"));

        let result = call_value(
            &recs,
            "_search_account_number",
            &[v!("in"), v!(["be-001", "FR001"])],
        )
        .await;
        let leaf = result.as_slice().unwrap()[0].clone();
        let leaf = leaf.as_slice().unwrap();
        assert_eq!(leaf[1].as_str(), Some("in"));
        let values = leaf[2].as_slice().unwrap();
        assert_eq!(values[0].as_str(), Some("BE001"));
        assert_eq!(values[1].as_str(), Some("FR001"));
        });
    }

    #[test]
    fn test_retrieve_account_type_defaults_to_bank() {
        block_on(async {
        let recs = bank_recs();
        let result = call_value(&recs, "retrieve_account_type", &[v!("BE001251882303")]).await;
        assert_eq!(result.as_str(), Some("bank"));
        });
    }

    #[test]
    fn test_get_clearing_number_on_empty_recordset() {
        block_on(async {
        let recs = bank_recs();
        let result = call_value(&recs, "_get_clearing_number", &[]).await;
        assert_eq!(result, Value::Null);
        });
    }

    #[test]
    fn test_user_can_trust() {
        block_on(async {
        let recs = bank_recs();
        let one = recs.browse(vec![Id::Db(1)]);
        let result = call_value(&one, "_user_can_trust", &[]).await;
        assert_eq!(result.is_truthy(), true);
        });
    }

    #[test]
    fn test_check_company_domain_is_parent_of() {
        block_on(async {
        let recs = bank_recs();
        // an empty company list gives the shared-companies leaf, without
        // touching the database
        let result = call_value(&recs, "_check_company_domain", &[v!([])]).await;
        let leaf = result.as_slice().unwrap()[0].clone();
        let leaf = leaf.as_slice().unwrap();
        assert_eq!(leaf[0].as_str(), Some("company_id"));
        assert_eq!(leaf[1].as_str(), Some("="));
        assert_eq!(leaf[2], Value::Bool(false));
        // the string form keeps the parent_of shape: `['|', leaf, leaf]`
        let result = call_value(&recs, "_check_company_domain", &[v!("1,2")]).await;
        let items = result.as_slice().unwrap();
        assert_eq!(items[0].as_str(), Some("|"));
        let leaf = items[1].as_slice().unwrap();
        assert_eq!(leaf[0].as_str(), Some("company_id"));
        assert_eq!(leaf[1].as_str(), Some("="));
        let leaf = items[2].as_slice().unwrap();
        assert_eq!(leaf[0].as_str(), Some("company_id"));
        assert_eq!(leaf[1].as_str(), Some("parent_of"));
        });
    }
}
