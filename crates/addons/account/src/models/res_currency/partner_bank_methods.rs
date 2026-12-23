//! The non-QR method bodies of `ResPartnerBank`
//! (`odoo/addons/account/models/res_partner_bank.py`, unit
//! account-mdl-res_currency): the account-type compute, the checks, the
//! phishing warnings and the CRUD extending `base`'s `res.partner.bank`.

use odoo::prelude::*;

use odoo_orm::identifiers::Id;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_orm::records::Records;
use odoo_tools::bank_account_number;
use odoo_tools::sql::{SqlArg, SQL};

use super::super::shared::{db_id, ids_value_list, origin_id_of, ret_value};

/// A `SelectionSpec::Static` over `(value, label)` pairs.
#[cfg(test)]
pub(crate) fn selection(spec: &[(&str, &str)]) -> odoo_orm::fields::SelectionSpec {
    odoo_orm::fields::SelectionSpec::Static(
        spec.iter().map(|(value, label)| (value.to_string(), label.to_string())).collect(),
    )
}

/// The `account_type` selection of the base field (`base`'s
/// `res_partner_bank.py`), written out for the tests.
#[cfg(test)]
pub(crate) static ACCOUNT_TYPE_SELECTION: &[(&str, &str)] =
    &[("bank", "Normal"), ("iban", "IBAN"), ("clabe", "CLABE")];

method! {
    /// `_compute_account_type(self)` (res_partner_bank.py:46),
    /// `@api.depends('country_id')`: the country-based detection of the base
    /// compute stands (the IBAN/CLABE types come from
    /// `retrieve_account_type`).
    pub async fn _compute_account_type(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        cx.call_super(recs, args, kwargs).await
    }
}

/// `validate_iban(env, account_number)` — a checksum failure raises
/// `ValidationError`; the port's validator answers `Err`.
fn validator_iban(_recs: &Records, account_number: &str) -> OdooResult<()> {
    bank_account_number::validate_iban(account_number).map(|_sanitized| ())
}

/// `validate_clabe(env, account_number)`.
fn validator_clabe(_recs: &Records, account_number: &str) -> OdooResult<()> {
    bank_account_number::validate_clabe(account_number).map(|_sanitized| ())
}

method! {
    /// `retrieve_account_type(self, account_number)` (res_partner_bank.py:50),
    /// `@api.model`: detect the account type of a number from its checksum —
    /// an IBAN anywhere, a CLABE in Mexico.
    pub async fn retrieve_account_type(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let account_number: String = p.get("account_number", String::new())?;
        p.done()?;
        // A CLABE only exists in Mexico: an account of another country that
        // passes its checksum is not one. Without a record (the account
        // number widget of the bank setup wizard), the account is the
        // company's own.
        let country_code = if recs.len() == 1 {
            recs.get("country_code").await?
        } else {
            recs.env().company().await?.get("country_code").await?
        };
        for (validator, account_type) in [
            (validator_iban as fn(&Records, &str) -> OdooResult<()>, "iban"),
            (validator_clabe as fn(&Records, &str) -> OdooResult<()>, "clabe"),
        ] {
            let clabe_allowed = country_code == Value::Bool(false) || country_code == v!("MX");
            if account_type == "clabe" && !clabe_allowed {
                continue;
            }
            if validator(recs, &account_number).is_ok() {
                return Ok(Ret::Value(account_type.into()));
            }
        }
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `_check_journal_id(self)` (res_partner_bank.py:68),
    /// `@api.constrains('journal_id')`.
    pub async fn _check_journal_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for bank in recs.iter() {
            if bank.recs("journal_id").await?.len() > 1 {
                return Err(OdooError::validation("A bank account can belong to only one journal."));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_allow_out_payment(self)` (res_partner_bank.py:73): block
    /// enabling the setting, but it can be set to false without the group
    /// (for example, at creation).
    pub async fn _check_allow_out_payment(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for bank in recs.iter() {
            let allow = bank.get("allow_out_payment").await?.is_truthy();
            let trusted = ret_value(bank.call("_user_can_trust", &[], &Object::new()).await?, "_user_can_trust")?
                .is_truthy();
            if allow && !trusted {
                return Err(OdooError::validation(
                    "You do not have the right to trust or un-trust a bank account.",
                ));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_duplicate_bank_partner_ids(self)` (res_partner_bank.py:80),
    /// `@api.depends('account_number')`: the partners owning another bank
    /// account with the same number.
    pub async fn _compute_duplicate_bank_partner_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let ids = ids_value_list(recs)?;
        let query = SQL::format(
            r#"
                SELECT this.id,
                       ARRAY_AGG(other.partner_id)
                  FROM res_partner_bank this
             LEFT JOIN res_partner_bank other ON this.account_number = other.account_number
                                             AND this.id != other.id
                                             AND other.active = TRUE
                 WHERE this.id = ANY(%(ids)s)
                 AND other.partner_id IS NOT NULL
                   AND this.active = TRUE
                   AND (
                        ((this.company_id = other.company_id) OR (this.company_id IS NULL AND other.company_id IS NULL))
                        OR
                        other.company_id IS NULL
                        )
              GROUP BY this.id
            "#,
            [SqlArg::Value(Value::from_vec(ids))],
        )?;
        let rows = recs.env().execute_query(&query).await?;
        // `id2duplicates = dict(self.env.execute_query(SQL(...)))`
        for bank in recs.iter() {
            let duplicates = match origin_id_of(&bank) {
                Some(id) => rows
                    .iter()
                    .find(|row| row.first().and_then(Value::as_i64) == Some(id))
                    .and_then(|row| row.get(1).cloned())
                    .unwrap_or_else(|| Value::Array(Vec::new())),
                None => Value::Array(Vec::new()),
            };
            // `duplicate_record = [x for x in duplicate_record if x]`
            let filtered: Vec<Value> = duplicates
                .as_slice()
                .map(|items| items.iter().filter(|item| item.is_truthy()).cloned().collect())
                .unwrap_or_default();
            // `bank.duplicate_bank_partner_ids = ...browse(...) if ... else False`
            let value = if filtered.is_empty() {
                Value::Bool(false)
            } else {
                Value::from_vec(filtered.iter().filter_map(Value::as_i64).map(Value::Int).collect::<Vec<_>>())
            };
            bank.set("duplicate_bank_partner_ids", value).await?;
        }
        Ok(Ret::None)
    }
}

/// `warning = {**warnings_common_data, 'message': ...}` — the common keys
/// merged into one warning dict.
fn merge_common_data(warning: &mut Object, common: &Object) {
    for (key, value) in common {
        warning.insert(key.clone(), value.clone());
    }
}

method! {
    /// `_compute_phishing_warnings(self)` (res_partner_bank.py:107): the
    /// potential-phishing-risk warnings of each account — a money transfer
    /// service IBAN, or two countries that don't match.
    pub async fn _compute_phishing_warnings(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // `warnings_common_data` (res_partner_bank.py:108)
        let warnings_common_data = v!({
            "level": "danger",
            "action_text": "Learn more",
            "action": v!({
                "type": "ir.actions.act_url",
                "url": "https://www.odoo.com/documentation/latest/applications/finance/accounting/payables/pay/trusted_accounts.html",
                "target": "new",
            }),
        });
        let common = warnings_common_data.as_object().cloned().unwrap_or_default();
        // `code_to_country_id = dict(self.env['res.country']._read_group(...))`
        // keyed by the IBAN prefixes of the iban accounts
        let iban_accounts = recs
            .filtered(|account| Box::pin(async move { Ok(account.get("account_type").await? == v!("iban")) }))
            .await?;
        let mut code_to_country_id: Vec<(String, Value)> = Vec::new();
        if !iban_accounts.is_empty() {
            let mut prefixes: Vec<Value> = Vec::new();
            for account in iban_accounts.iter() {
                let sanitized = account.get("sanitized_account_number").await?.to_string();
                prefixes.push(Value::from(sanitized.chars().take(2).collect::<String>()));
            }
            let domain = v!([v!(["code", "in", Value::from_vec(prefixes)])]);
            let rows = recs
                .model("res.country")
                ._read_group(&domain, &["code".to_string()], &["id:recordset".to_string()], &[], 0, None, None)
                .await?;
            // the rows are flat tuples (code, ids) — Python builds a dict
            for row in rows {
                let Some(cells) = row.as_slice() else { continue };
                if let (Some(code), Some(country_ids)) = (cells.first(), cells.get(1)) {
                    code_to_country_id.push((code.to_string(), country_ids.clone()));
                }
            }
        }
        for account in recs.iter() {
            let mut warnings = Object::new();
            let allow_out_payment = account.get("allow_out_payment").await?;
            let sanitized = account.get("sanitized_account_number").await?;
            if !allow_out_payment.is_truthy() && sanitized.is_truthy() {
                let sanitized_text = sanitized.to_string();
                // the money transfer service warning
                let account_type = account.get("account_type").await?;
                if account_type == v!("iban") {
                    let bank_institution_code: String = sanitized_text.chars().skip(4).take(3).collect();
                    if !bank_institution_code.is_empty() {
                        let services = ret_value(
                            account.call("_get_money_transfer_services", &[], &Object::new()).await?,
                            "_get_money_transfer_services",
                        )?;
                        if let Some(service) = services.get(bank_institution_code.as_str()).map(Value::to_string) {
                            let mut warning = Object::new();
                            warning.insert(
                                "message".to_string(),
                                Value::from(format!(
                                    "Phishing risk: {service} is a money transfer service and not a bank. Double check if the account can be trusted by calling the vendor."
                                )),
                            );
                            merge_common_data(&mut warning, &common);
                            warnings.insert("service_not_bank".to_string(), Value::Object(warning));
                        }
                    }
                }

                // the country mismatch warning
                let partner_country = account.recs("partner_id").await?.get("country_id").await?;
                let labels_and_countries: Vec<(String, Value)> = vec![
                    (
                        "IBAN".to_string(),
                        if account_type == v!("iban") {
                            code_to_country_id
                                .iter()
                                .find(|(code, _ids)| {
                                    *code == sanitized_text.chars().take(2).collect::<String>()
                                })
                                .map(|(_code, ids)| ids.clone())
                                .unwrap_or(Value::Bool(false))
                        } else {
                            Value::Bool(false)
                        },
                    ),
                    (
                        "CLABE".to_string(),
                        if account_type == v!("clabe") {
                            match recs.env().ref_("base.mx", false).await? {
                                Some(mx) if !mx.is_empty() => Value::from_vec(ids_value_list(&mx)?),
                                _ => Value::Bool(false),
                            }
                        } else {
                            Value::Bool(false)
                        },
                    ),
                    ("Account Holder".to_string(), partner_country),
                    ("Bank Account".to_string(), account.get("country_id").await?),
                ];
                for (idx, (label1, country1)) in labels_and_countries.iter().enumerate() {
                    if warnings.contains_key("countries_mismatch") {
                        break;
                    }
                    for (label2, country2) in &labels_and_countries[idx + 1..] {
                        if country1.is_truthy() && country2.is_truthy() && !country1.py_eq(country2) {
                            let name1 = country_name_of(recs, country1).await?;
                            let name2 = country_name_of(recs, country2).await?;
                            let mut warning = Object::new();
                            warning.insert(
                                "message".to_string(),
                                Value::from(format!(
                                    "Phishing risk: {label1} is in {name1} but {label2} is in {name2}"
                                )),
                            );
                            merge_common_data(&mut warning, &common);
                            warnings.insert("countries_mismatch".to_string(), Value::Object(warning));
                            break;
                        }
                    }
                }
            }
            account.set("phishing_warnings", Value::Object(warnings)).await?;
        }
        Ok(Ret::None)
    }
}

/// `country.name` for the country value a comparison pair carries (a country
/// id or a list of ids — Python raises on a multi recordset, like the port).
async fn country_name_of(recs: &Records, country: &Value) -> OdooResult<String> {
    let ids: Vec<Id> = match country {
        Value::Int(id) => vec![Id::Db(*id)],
        list @ (Value::Array(_) | Value::Tuple(_)) => list
            .as_slice()
            .map(|items| items.iter().filter_map(|v| v.as_i64().map(Id::Db)).collect())
            .unwrap_or_default(),
        _ => Vec::new(),
    };
    if ids.len() != 1 {
        return Err(OdooError::internal("Expected singleton for a country of the phishing warning"));
    }
    let country_recs = recs.env().model("res.country").browse(ids);
    Ok(country_recs.get("name").await?.to_string())
}

method! {
    /// `_compute_has_phishing_warnings(self)` (res_partner_bank.py:160),
    /// `@api.depends('phishing_warnings')`.
    pub async fn _compute_has_phishing_warnings(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for account in recs.iter() {
            let warnings = account.get("phishing_warnings").await?;
            account.set("has_phishing_warnings", warnings.is_truthy()).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_money_transfer_services(self)` (res_partner_bank.py:164): the
    /// IBAN bank-institution codes of the money transfer services.
    pub async fn _get_money_transfer_services(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        Ok(Ret::Value(v!({
            "967": "Wise",
            "977": "Paynovate",
            "974": "PPS EU SA",
        })))
    }
}

method! {
    /// `_compute_user_has_group_validate_bank_account(self)`
    /// (res_partner_bank.py:173), `@api.depends('account_number')`
    /// `@api.depends_context('uid')`.
    pub async fn _compute_user_has_group_validate_bank_account(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for bank in recs.iter() {
            let trusted = ret_value(bank.call("_user_can_trust", &[], &Object::new()).await?, "_user_can_trust")?
                .is_truthy();
            bank.set("user_has_group_validate_bank_account", trusted).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_lock_trust_fields(self)` (res_partner_bank.py:178),
    /// `@api.depends('allow_out_payment')`: `if not bank._origin or not
    /// bank.allow_out_payment: False, elif _origin and allow_out_payment:
    /// True` — a saved record with the flag set locks its trust fields.
    pub async fn _compute_lock_trust_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for bank in recs.iter() {
            let allow = bank.get("allow_out_payment").await?;
            let lock = !bank.ids().is_empty() && allow.is_truthy();
            bank.set("lock_trust_fields", lock).await?;
        }
        Ok(Ret::None)
    }
}

/// `self.env.user.has_group(group)` for one of the trust groups.
async fn has_group(env: &odoo_orm::environments::Environment, group: &str) -> OdooResult<bool> {
    ret_value(
        env.user().call("has_group", &[Value::from(group)], &Object::new()).await?,
        "res.users.has_group",
    )
    .map(|value| value.is_truthy())
}

method! {
    /// `_user_can_trust(self)` (res_partner_bank.py:326): whether the user
    /// may trust this account — the base answer, plus the group of the user,
    /// and never a cron (OdooBot) outside of the tests.
    pub async fn _user_can_trust(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // `super()._user_can_trust()`
        let base_trusted = ret_value(cx.call_super(recs, args, kwargs).await?, "_user_can_trust")?.is_truthy();
        let env = recs.env();
        let in_group = env.su()
            || has_group(env, "account.group_validate_bank_account").await?
            || has_group(env, "base.group_system").await?;
        // Prevent crons from trusting bank accounts (OdooBot), except when
        // loading demo data
        let not_a_cron = env.uid() != odoo_orm::utils::SUPERUSER_ID
            || env.context().get("install_mode").map_or(false, Value::is_truthy)
            || odoo::config::config().test_enable;
        Ok(Ret::Value(Value::Bool(base_trusted && in_group && not_a_cron)))
    }
}

method! {
    /// `action_open_business_doc(self)` (res_partner_bank.py:338).
    pub async fn action_open_business_doc(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // `return self._get_records_action()`
        recs.call("_get_records_action", &[], &Object::new()).await
    }
}

method! {
    /// `create(self, vals_list)` (res_partner_bank.py:342),
    /// `@api.model_create_multi`: force the new accounts untrusted, format
    /// the account numbers, refuse an archived duplicate, then log the
    /// partner and the account.
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list_value: Value = p.get("vals_list", Value::Bool(false))?;
        p.done()?;
        let vals_list: Vec<Object> = vals_list_value
            .as_slice()
            .map(|items| items.iter().map(|item| item.as_object().cloned().unwrap_or_default()).collect())
            .unwrap_or_else(|| vec![vals_list_value.as_object().cloned().unwrap_or_default()]);
        // `to_trust = [vals.get('allow_out_payment') for vals in vals_list]`
        let to_trust: Vec<Value> =
            vals_list.iter().map(|vals| vals.get("allow_out_payment").cloned().unwrap_or(Value::Bool(false))).collect();
        let mut vals_list = vals_list;
        for vals in &mut vals_list {
            vals.insert("allow_out_payment".to_string(), Value::Bool(false));
        }
        for vals in &mut vals_list {
            if let Some(number) = vals.get("account_number").cloned().filter(Value::is_truthy) {
                // `vals['account_number'] = format_account_number(self.env, vals['account_number'])`
                let formatted = bank_account_number::format_account_number(&number.to_string());
                vals.insert("account_number".to_string(), Value::from(formatted));
            }
            let partner_id = vals.get("partner_id").cloned().unwrap_or(Value::Bool(false));
            let account_number = vals.get("account_number").cloned().unwrap_or(Value::Bool(false));
            if partner_id.is_truthy() && account_number.is_truthy() {
                let domain = v!([
                    v!(["active", "=", false]),
                    v!(["partner_id", "=", partner_id.clone()]),
                    v!(["account_number", "=", account_number.clone()]),
                ]);
                let archived = recs.model("res.partner.bank").search(&domain, 0, None, None).await?;
                if !archived.is_empty() {
                    let partner_name = archived.recs("partner_id").await?.get("name").await?.to_string();
                    return Err(OdooError::user(format!(
                        "A bank account with Account Number {account_number} already exists for Partner {partner_name}, but is archived. Please unarchive it instead."
                    )));
                }
            }
        }

        // `accounts = super().create(vals_list)` — the parent accepts a
        // single dict or a list of dicts
        let vals_arg = if vals_list.len() == 1 {
            Value::Object(vals_list[0].clone())
        } else {
            Value::from_vec(vals_list.iter().map(|vals| Value::Object(vals.clone())).collect::<Vec<_>>())
        };
        let Ret::Records(accounts) = cx.call_super(recs, &[vals_arg], &Object::new()).await? else {
            return Err(OdooError::internal("res.partner.bank.create did not return the created records"));
        };
        for (account, trust) in accounts.iter().zip(to_trust) {
            if trust.is_truthy() {
                let trusted = ret_value(account.call("_user_can_trust", &[], &Object::new()).await?, "_user_can_trust")?
                    .is_truthy();
                if trusted {
                    account.set("allow_out_payment", true).await?;
                }
            }
            // `msg = _("Partner set to %s", partner._get_html_link(title=...))`
            let partner = account.recs("partner_id").await?;
            if !partner.is_empty() {
                let display_name = partner.get("display_name").await?;
                let html_link = ret_value(
                    partner.call("_get_html_link", &[], &vals! {"title": format!("#{}", display_name)}).await?,
                    "res.partner._get_html_link",
                )?;
                account
                    .call("_message_log", &[], &vals! {"body": format!("Partner set to {html_link}")})
                    .await?;
                let account_id = account.ids().first().and_then(Id::as_i64).unwrap_or_default();
                let account_html_link = ret_value(
                    account.call("_get_html_link", &[], &vals! {"title": format!("#{account_id}")}).await?,
                    "res.partner.bank._get_html_link",
                )?;
                partner
                    .call("_message_log", &[], &vals! {"body": format!("Bank Account {account_html_link} created")})
                    .await?;
            }
        }
        Ok(Ret::Records(accounts))
    }
}

method! {
    /// `write(self, vals)` (res_partner_bank.py:368): format the account
    /// number, track the partner change, and lock the trusted fields unless
    /// the account moves to untrusted.
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mut vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        if let Some(number) = vals.get("account_number").cloned().filter(Value::is_truthy) {
            let formatted = bank_account_number::format_account_number(&number.to_string());
            vals.insert("account_number".to_string(), Value::from(formatted));
        }

        // track and log changes on partner_id
        // `track_fnames = [fname for fname in self._track_get_fields() if fname in vals]`
        let tracked = ret_value(recs.call("_track_get_fields", &[], &Object::new()).await?, "_track_get_fields")?;
        let track_fnames: Vec<String> = tracked
            .as_slice()
            .map(|items| {
                items.iter().map(Value::to_string).filter(|fname| vals.contains_key(fname.as_str())).collect()
            })
            .unwrap_or_default();
        if !track_fnames.is_empty() {
            let track_fnames_value =
                Value::from_vec(track_fnames.iter().map(|fname| Value::from(fname.as_str())).collect::<Vec<_>>());
            for account in recs.iter() {
                let account_id = account.ids().first().and_then(Id::as_i64).unwrap_or_default();
                let account_html_link = ret_value(
                    account.call("_get_html_link", &[], &vals! {"title": format!("#{account_id}")}).await?,
                    "res.partner.bank._get_html_link",
                )?;
                let body = format!("Bank Account {account_html_link} updated");
                let partner = account.recs("partner_id").await?;
                partner.call("_track_record", &[rec_ids_of(&account)?, track_fnames_value.clone()], &vals! {"body": body.clone()}).await?;
                if vals.get("partner_id").map_or(false, Value::is_truthy) {
                    let new_partner =
                        recs.model("res.partner").browse(ids_of_value_of(&vals["partner_id"]));
                    new_partner.call("_track_record", &[rec_ids_of(&account)?, track_fnames_value.clone()], &vals! {"body": body}).await?;
                }
            }
        }

        // Some fields should not be editable based on conditions. It is
        // enforced in the view, but not in python which leaves them
        // vulnerable to edits via the shell/... So we need to ensure the user
        // has the rights to edit these fields when writing too. While we do
        // lock changes if the account is trusted, we still want to allow to
        // change them if we go from not trusted -> trusted or from trusted ->
        // not trusted.
        let trusted_accounts = recs
            .filtered(|account| Box::pin(async move { Ok(account.get("lock_trust_fields").await?.is_truthy()) }))
            .await?;
        let should_allow_changes = if trusted_accounts.is_empty() {
            // If we were on a non-trusted account, we will allow to change
            // (setting/... one last time before trusting)
            true
        } else {
            // If we were on a trusted account, we only allow changes if the
            // account is moving to untrusted.
            recs.env().su()
                || matches!(vals.get("allow_out_payment"), Some(value) if !value.is_truthy())
        };

        let lock_fields = ["account_number", "sanitized_account_number", "partner_id", "account_type"];
        if !should_allow_changes {
            for fname in lock_fields {
                let Some(value) = vals.get(fname) else { continue };
                for account in trusted_accounts.iter() {
                    // `account[fname] != account._fields[fname].convert_to_record(
                    //  account._fields[fname].convert_to_cache(vals[fname], account), account)`
                    let field = account.class().get_field(fname)?;
                    let cached = field.convert_to_cache(value, &account, true).await?;
                    let converted = field.convert_to_record(&cached, &account).await?;
                    let current = account.get(fname).await?;
                    if !current.py_eq(&converted) {
                        return Err(OdooError::user(
                            "You cannot modify the account number or partner of an account that has been trusted.",
                        ));
                    }
                }
            }
        }

        if vals.contains_key("allow_out_payment") {
            for bank in recs.iter() {
                let trusted = ret_value(bank.call("_user_can_trust", &[], &Object::new()).await?, "_user_can_trust")?
                    .is_truthy();
                if !trusted {
                    return Err(OdooError::user("You do not have the rights to trust or un-trust accounts."));
                }
            }
        }

        cx.call_super(recs, args, kwargs).await
    }
}

/// The ids of a recordset as the first argument of a dynamic call.
fn rec_ids_of(recs: &Records) -> OdooResult<Value> {
    let mut ids = Vec::new();
    for id in recs.ids() {
        ids.push(Value::Int(db_id(id)?));
    }
    if ids.is_empty() {
        return Ok(Value::Bool(false));
    }
    Ok(Value::from_vec(ids))
}

/// The ids a vals value stands for (an id, a list of ids or a falsy value).
fn ids_of_value_of(value: &Value) -> Vec<Id> {
    let mut ids = Vec::new();
    match value {
        Value::Int(id) => ids.push(Id::Db(*id)),
        items @ (Value::Array(_) | Value::Tuple(_)) => {
            if let Some(items) = items.as_slice() {
                ids.extend(items.iter().filter_map(|v| v.as_i64().map(Id::Db)));
            }
        }
        _ => {}
    }
    ids
}

method! {
    /// `default_get(self, fields)` (res_partner_bank.py:416), `@api.model`:
    /// when `account_number` is requested, take the default from the context
    /// value the form put in `default_name`.
    pub async fn default_get(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fields: Value = p.get("fields", Value::Bool(false))?;
        p.done()?;
        let field_names: Vec<String> = fields
            .as_slice()
            .map(|items| items.iter().map(Value::to_string).collect())
            .unwrap_or_default();
        if !field_names.iter().any(|field| field == "account_number") {
            return cx.call_super(recs, args, kwargs).await;
        }
        // When create & edit, `name` could be used to pass (in the context)
        // the value input by the user. However, we want to set the default
        // value of `account_number` instead.
        let context = recs.env().context();
        let default_account_number =
            match context.get("default_account_number").cloned().unwrap_or(Value::Bool(false)) {
                value if value.is_truthy() => value,
                _ => context.get("default_name").cloned().unwrap_or(Value::Bool(false)),
            };
        // `super(ResPartnerBank, self.with_context(default_account_number=...))
        //  .default_get(fields)`
        cx.call_super(
            &recs.with_context(vals! {"default_account_number": default_account_number}),
            args,
            kwargs,
        )
        .await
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
    use odoo_orm::model_class::{MethodChain, ModelClass};
    use odoo_orm::registry::Registry;

    /// The fixture `res.partner.bank` class: this unit's fields and methods
    /// on top of the base chain, plus the fields the computes read.
    fn test_env() -> Environment {
        let mut registry = Registry::init("test_db", Vec::new());
        let mut class = ModelClass::new("res.partner.bank", ModelMeta::new("res.partner.bank"));
        add_field(&mut class, FieldDef::id());
        add_field(&mut class, FieldDef::char("name"));
        add_field(&mut class, FieldDef::boolean("active").default(v!(true)));
        add_field(&mut class, FieldDef::char("account_number"));
        add_field(&mut class, FieldDef::char("sanitized_account_number"));
        add_field(&mut class, FieldDef::selection("account_type", selection(ACCOUNT_TYPE_SELECTION)));
        add_field(&mut class, FieldDef::many2one("country_id", "res.country"));
        add_field(&mut class, FieldDef::char("country_code"));
        add_field(&mut class, FieldDef::many2one("partner_id", "res.partner"));
        add_field(&mut class, FieldDef::boolean("allow_out_payment"));
        add_field(&mut class, FieldDef::boolean("lock_trust_fields"));
        add_field(&mut class, FieldDef::boolean("user_has_group_validate_bank_account"));
        add_field(&mut class, FieldDef::boolean("has_phishing_warnings"));
        add_field(&mut class, FieldDef::json("phishing_warnings"));
        add_field(&mut class, FieldDef::one2many("journal_id", "account.journal", "bank_account_id"));
        add_field(&mut class, FieldDef::many2many("duplicate_bank_partner_ids", "res.partner", "", "", ""));
        // the log-access columns `set` on real records stamps
        add_field(&mut class, FieldDef::many2one("write_uid", "res.users"));
        add_field(&mut class, FieldDef::datetime("write_date"));
        add_field(&mut class, FieldDef::many2one("create_uid", "res.users"));
        add_field(&mut class, FieldDef::datetime("create_date"));
        let mut chains: std::collections::HashMap<String, Vec<Method>> = std::collections::HashMap::new();
        for method in odoo_orm::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for method in super::super::ResPartnerBank.methods() {
            chains.entry(method.name.to_string()).or_default().insert(0, method);
        }
        // the base addon's methods the unit's overrides call through super()
        chains.entry("_user_can_trust".to_string()).or_default().push(Method::new("_user_can_trust", base_user_can_trust));
        chains
            .entry("retrieve_account_type".to_string())
            .or_default()
            .push(Method::new("retrieve_account_type", base_retrieve_account_type));
        class.methods = chains
            .into_iter()
            .map(|(name, methods)| (name, Arc::new(MethodChain::from_methods(methods))))
            .collect();
        registry.set_model("res.partner.bank", Arc::new(class));

        let mut partner = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        add_field(&mut partner, FieldDef::id());
        add_field(&mut partner, FieldDef::char("name"));
        add_field(&mut partner, FieldDef::char("display_name"));
        add_field(&mut partner, FieldDef::many2one("country_id", "res.country"));
        install(&mut partner, Vec::new());
        registry.set_model("res.partner", Arc::new(partner));
        let mut country = ModelClass::new("res.country", ModelMeta::new("res.country"));
        add_field(&mut country, FieldDef::id());
        add_field(&mut country, FieldDef::char("name"));
        add_field(&mut country, FieldDef::char("code"));
        install(&mut country, Vec::new());
        registry.set_model("res.country", Arc::new(country));
        let mut user = ModelClass::new("res.users", ModelMeta::new("res.users"));
        add_field(&mut user, FieldDef::id());
        install(&mut user, vec![Method::new("has_group", fake_has_group)]);
        registry.set_model("res.users", Arc::new(user));
        let mut company = ModelClass::new("res.company", ModelMeta::new("res.company"));
        add_field(&mut company, FieldDef::id());
        add_field(&mut company, FieldDef::char("country_code"));
        install(&mut company, Vec::new());
        registry.set_model("res.company", Arc::new(company));
        // the one2many `journal_id` navigates here
        let mut journal = ModelClass::new("account.journal", ModelMeta::new("account.journal"));
        add_field(&mut journal, FieldDef::id());
        add_field(&mut journal, FieldDef::many2one("bank_account_id", "res.partner.bank"));
        install(&mut journal, Vec::new());
        registry.set_model("account.journal", Arc::new(journal));

        odoo_orm::environments::Environment::null_cursor(Arc::new(registry))
    }

    /// `class.fields.insert(field.name, field)` after `setup_attrs` (the
    /// model name the conversions carry must be set).
    fn add_field(class: &mut ModelClass, mut field: FieldDef) {
        let name = field.name.clone();
        field.setup_attrs(class.name.as_str(), &name);
        class.fields.insert(name, field);
    }

    /// The base methods, then the unit's methods in front of them.
    fn install(class: &mut ModelClass, methods: Vec<Method>) {
        let mut chains: std::collections::HashMap<String, Vec<Method>> = std::collections::HashMap::new();
        for method in odoo_orm::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for method in methods {
            chains.entry(method.name.to_string()).or_default().insert(0, method);
        }
        class.methods = chains
            .into_iter()
            .map(|(name, methods)| (name, Arc::new(MethodChain::from_methods(methods))))
            .collect();
    }

    // The base `_user_can_trust` of `base`'s `res.partner.bank` (True).
    method! {
        async fn base_user_can_trust(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Ok(Ret::Value(Value::Bool(true)))
        }
    }

    // The base `retrieve_account_type` of `base`'s `res.partner.bank`: 'bank'.
    method! {
        async fn base_retrieve_account_type(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Ok(Ret::Value(v!("bank")))
        }
    }

    // The fake `res.users.has_group`: True for the validate group.
    method! {
        async fn fake_has_group(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let mut p = Params::new(args, kwargs);
            let group: String = p.get("group", String::new())?;
            p.done()?;
            Ok(Ret::Value(Value::Bool(group == "account.group_validate_bank_account")))
        }
    }

    async fn bank_of(env: &Environment, id: i64, vals: Object) -> Records {
        let class = env.registry().models.get("res.partner.bank").unwrap().clone();
        let recs = Records::new(env.clone(), class, vec![Id::Db(id)]);
        // a real Db id with the values cached (`new_record` would give the
        // record a fresh NewId)
        recs.update_cache(vals, false).await.unwrap();
        recs
    }

    async fn call_value(recs: &Records, method: &str, args: &[Value]) -> Value {
        match recs.call(method, args, &Object::new()).await.unwrap_or_else(|err| {
            panic!("{method} failed: {err}");
        }) {
            Ret::Value(value) => value,
            Ret::None => Value::Bool(false),
            Ret::Records(_) => panic!("{method} did not return a value"),
        }
    }

    #[tokio::test]
    async fn test_retrieve_account_type_detects_iban_and_clabe() {
        let env = test_env();
        // a Belgian IBAN validates as iban (no record country: the company's)
        let recs = bank_of(
            &env,
            1,
            vals! {"sanitized_account_number": "BE71096123456769", "country_code": Value::Bool(false)},
        )
        .await;
        assert_eq!(call_value(&recs, "retrieve_account_type", &[v!("BE71096123456769")]).await, v!("iban"));
        // a Mexican CLABE validates as clabe when the country allows it
        let recs = bank_of(&env, 2, vals! {"country_code": "MX"}).await;
        assert_eq!(
            call_value(&recs, "retrieve_account_type", &[v!("002010000000000001")]).await,
            v!("clabe"),
        );
        // outside Mexico the CLABE validator is skipped: the super answer
        // stands (the base chain returns 'bank')
        let recs = bank_of(&env, 3, vals! {"country_code": "US"}).await;
        assert_eq!(
            call_value(&recs, "retrieve_account_type", &[v!("002010000000000001")]).await,
            v!("bank"),
        );
    }

    #[tokio::test]
    async fn test_get_money_transfer_services_table() {
        let env = test_env();
        let recs = bank_of(&env, 1, vals! {}).await;
        let services = call_value(&recs, "_get_money_transfer_services", &[]).await;
        let object = services.as_object().unwrap();
        assert_eq!(object.get("967").and_then(Value::as_str), Some("Wise"));
        assert_eq!(object.get("977").and_then(Value::as_str), Some("Paynovate"));
        assert_eq!(object.get("974").and_then(Value::as_str), Some("PPS EU SA"));
    }

    #[tokio::test]
    async fn test_compute_phishing_warnings_and_has_warnings() {
        let env = test_env();
        // a trusted account with a non-mismatching number: no warning
        let recs = bank_of(&env,
            1,
            vals! {"sanitized_account_number": "BE71096123456769", "account_type": "iban", "allow_out_payment": true},
        )
        .await;
        recs.call("_compute_phishing_warnings", &[], &Object::new()).await.unwrap();
        let warnings = recs.get("phishing_warnings").await.unwrap();
        assert!(
            warnings.as_object().map_or(true, Object::is_empty),
            "{warnings}",
        );
        recs.call("_compute_has_phishing_warnings", &[], &Object::new()).await.unwrap();
        assert_eq!(recs.get("has_phishing_warnings").await.unwrap(), Value::Bool(false));

        // an IBAN of a money transfer service warns
        let recs = bank_of(&env,
            2,
            vals! {"sanitized_account_number": "BE96967123456789", "account_type": "iban", "allow_out_payment": Value::Bool(false), "partner_id": Value::Bool(false), "country_id": Value::Bool(false)},
        )
        .await;
        recs.call("_compute_phishing_warnings", &[], &Object::new()).await.unwrap();
        let warnings = recs.get("phishing_warnings").await.unwrap();
        assert!(
            warnings.as_object().map_or(false, |object| object.contains_key("service_not_bank")),
            "{warnings}",
        );
        recs.call("_compute_has_phishing_warnings", &[], &Object::new()).await.unwrap();
        assert_eq!(recs.get("has_phishing_warnings").await.unwrap(), Value::Bool(true));
    }

    #[tokio::test]
    async fn test_compute_lock_trust_fields_follows_allow_out_payment() {
        let env = test_env();
        let recs = bank_of(&env, 1, vals! {"allow_out_payment": true}).await;
        recs.call("_compute_lock_trust_fields", &[], &Object::new()).await.unwrap();
        assert_eq!(recs.get("lock_trust_fields").await.unwrap(), Value::Bool(true));
        let recs = bank_of(&env, 2, vals! {"allow_out_payment": false}).await;
        recs.call("_compute_lock_trust_fields", &[], &Object::new()).await.unwrap();
        assert_eq!(recs.get("lock_trust_fields").await.unwrap(), Value::Bool(false));
    }

    #[tokio::test]
    async fn test_user_can_trust_on_a_superuser_env() {
        let env = test_env();
        // the null-cursor env is su: trusted (OdooBot guard bypassed by su?
        // no — the env.uid IS the superuser: the not_a_cron check fails
        // unless install_mode or test_enable; on the fixture uid==1)
        let recs = bank_of(&env, 1, vals! {}).await;
        // uid is SUPERUSER_ID and neither install_mode nor test_enable: the
        // cron guard makes it False, like Python on a real cron call
        assert_eq!(call_value(&recs, "_user_can_trust", &[]).await, Value::Bool(false));
    }

    #[tokio::test]
    async fn test_check_journal_id_passes_with_one_journal() {
        let env = test_env();
        let recs = bank_of(&env, 1, vals! {}).await;
        // the fixture journal_ids relation is empty: the constraint passes
        recs.call("_check_journal_id", &[], &Object::new()).await.unwrap();
    }

    #[test]
    fn test_meta_and_fields_match_the_python_class() {
        let def = super::super::ResPartnerBank;
        assert_eq!(def.module(), "account");
        let meta = def.meta();
        // the redefinition keeps `_name` and extends itself with mail.thread
        assert_eq!(meta.name.as_deref(), Some("res.partner.bank"));
        assert_eq!(
            meta.inherit,
            vec![
                "res.partner.bank".to_string(),
                "mail.thread".to_string(),
                "mail.activity.mixin".to_string(),
            ]
        );
        let fields = def.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "journal_id",
                "has_phishing_warnings",
                "phishing_warnings",
                "partner_supplier_rank",
                "partner_customer_rank",
                "related_moves",
                "account_type",
                "bank_bic",
                "active",
                "account_number",
                "holder_name",
                "clearing_number",
                "partner_id",
                "user_has_group_validate_bank_account",
                "allow_out_payment",
                "lock_trust_fields",
                "duplicate_bank_partner_ids",
            ]
        );
        // the redefinitions carry `tracking=True`
        for fname in
            ["bank_bic", "active", "account_number", "holder_name", "clearing_number", "partner_id", "allow_out_payment"]
        {
            let field = fields.iter().find(|f| f.name == fname).unwrap();
            assert!(field.has_tracking(), "{fname} must be tracked");
        }
        let account_type = fields.iter().find(|f| f.name == "account_type").unwrap();
        assert!(matches!(
            &account_type.args,
            odoo_orm::fields::FieldArgs::Selection { selection: None, selection_add: Some(pairs), .. }
                if pairs.len() == 2 && pairs[0].0 == "iban" && pairs[1].0 == "clabe"
        ));
    }

    #[test]
    fn test_methods_are_registered_in_python_order() {
        let methods = super::super::ResPartnerBank.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_compute_account_type",
                "retrieve_account_type",
                "_check_journal_id",
                "_check_allow_out_payment",
                "_compute_duplicate_bank_partner_ids",
                "_compute_phishing_warnings",
                "_compute_has_phishing_warnings",
                "_get_money_transfer_services",
                "_compute_user_has_group_validate_bank_account",
                "_compute_lock_trust_fields",
                "_build_qr_code_vals",
                "build_qr_code_url",
                "build_qr_code_base64",
                "build_qr_code_value",
                "_get_qr_vals",
                "_get_qr_code_generation_params",
                "_get_qr_code_url",
                "_get_qr_code_base64",
                "_get_available_qr_methods",
                "get_available_qr_methods_in_sequence",
                "_get_error_messages_for_qr",
                "_check_for_qr_code_errors",
                "_user_can_trust",
                "action_open_business_doc",
                "create",
                "write",
                "default_get",
            ]
        );
        let flags_of = |name: &str| methods.iter().find(|m| m.name == name).unwrap().flags.clone();
        assert!(flags_of("retrieve_account_type").model);
        assert!(flags_of("default_get").model);
        assert!(flags_of("_get_available_qr_methods").model);
        assert!(flags_of("get_available_qr_methods_in_sequence").model);
        assert!(flags_of("create").create_multi);
        assert_eq!(flags_of("_check_journal_id").constrains, vec!["journal_id"]);
        assert_eq!(flags_of("_compute_account_type").depends, vec!["country_id"]);
        assert_eq!(
            flags_of("_compute_phishing_warnings").depends,
            vec!["allow_out_payment", "account_type", "sanitized_account_number", "partner_id.country_id", "country_id"],
        );
        assert_eq!(flags_of("_compute_user_has_group_validate_bank_account").depends_context, vec!["uid"]);
    }

    #[test]
    fn test_defs_lists_the_extension() {
        let defs = super::super::defs();
        assert_eq!(defs.len(), 1);
        assert_eq!(defs[0].meta().name.as_deref(), Some("res.partner.bank"));
    }
}
