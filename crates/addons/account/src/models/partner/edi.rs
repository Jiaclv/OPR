//! Port of the EDI block of the `ResPartner` accounting extension
//! (`odoo/addons/account/models/partner.py` lines 982-1291): the
//! `_import_retrieve_customer*` plan methods used to match an imported
//! customer against the existing partners, `_retrieve_partner` and
//! `_clear_removed_edi_formats`.
//!
//! Python builds closures (`search_method`) and passes them inside the
//! criteria dicts; a closure cannot travel through the dynamic-call
//! convention, so the port stores a marker (`"vat_regex"`,
//! `"additional_identifiers"`) plus the captured values, and
//! `_import_retrieve_customer` dispatches on the marker (see the status
//! file). The same holds for the inline lambda of `_retrieve_partner`'s
//! search plan, kept as a precomputed plan dict.

use std::sync::LazyLock;

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_orm::query::Query;
use odoo_tools::sql::{SqlArg, SQL};
use regex::Regex;

use super::{ids_of_value, rec_ids_value, recs_of_value, ret_value};

/// `^[a-zA-Z]{2}|^` (partner.py:1002): the country prefix of a VAT number.
static VAT_PREFIX_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new("^[a-zA-Z]{2}|^").unwrap());

/// `^\D{2}` (partner.py:1021): the two non-digit characters prefixing a VAT.
static NON_DIGIT_PREFIX_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\D{2}").unwrap());

/// `{'criteria': [{'domain': domain}]}` — the plan values of the simple
/// criteria (built without nested `v!` braces, which the macro cannot parse).
fn domain_criteria(domain: Value) -> Value {
    let mut criterion = Object::new();
    criterion.insert("domain".into(), domain);
    let mut object = Object::new();
    object.insert("criteria".into(), Value::from_vec(vec![Value::Object(criterion)]));
    Value::Object(object)
}

method! {
    /// `_import_retrieve_customer_from_vat(self, customer_values)` (partner.py:987),
    /// `@api.model`.
    pub async fn _import_retrieve_customer_from_vat(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let customer_values: Object = p.get("customer_values", Object::new())?;
        p.done()?;
        let vat = customer_values.get("vat").cloned().unwrap_or(Value::Bool(false));
        // if not self.new({'vat': vat}).has_vat: return
        let new_partner = recs.new_record(vals! {"vat": vat.clone()}, None, None).await?;
        if !new_partner.get("has_vat").await?.is_truthy() {
            return Ok(Ret::None);
        }
        let mut criteria: Vec<Value> = Vec::new();
        // name = (customer_values.get('name') or '').strip()
        let name = customer_values
            .get("name")
            .filter(|value| value.is_truthy())
            .map(|value| value.as_str().unwrap_or_default().trim().to_string())
            .unwrap_or_default();
        let vat_str = vat.as_str().unwrap_or_default().to_string();

        // Sometimes, the vat is specified with some whitespaces or dots.
        let normalized_vat = vat_str.replace(' ', "").replace('.', "");
        // country_prefix = re.match('^[a-zA-Z]{2}|^', vat).group()
        let country_prefix = VAT_PREFIX_RE
            .find(&vat_str)
            .map(|matched| matched.as_str().to_string())
            .unwrap_or_default();

        if let Some(country_code) = customer_values.get("country_code").filter(|value| value.is_truthy()) {
            let code = country_code.to_string().to_uppercase();
            add_vat_criteria(
                &mut criteria,
                v!([
                    v!(["vat", "in", v!([&normalized_vat, &vat_str])]),
                    v!(["country_id.code", "=", code]),
                ]),
                &name,
            );
        }
        add_vat_criteria(&mut criteria, v!([v!(["vat", "in", v!([&normalized_vat, &vat_str])])]), &name);
        let extra_vat_values = ret_value(
            recs.call(
                "_get_country_specific_vat_variants",
                &[v!(&normalized_vat), v!(&country_prefix)],
                &Object::new(),
            )
            .await?,
            "res.partner._get_country_specific_vat_variants",
        )?;
        if extra_vat_values.is_truthy() {
            add_vat_criteria(&mut criteria, v!([v!(["vat", "in", extra_vat_values])]), &name);
        }
        if !country_prefix.is_empty() {
            // normalized_vat[2:], vat[2:]
            let normalized_tail = normalized_vat.chars().skip(2).collect::<String>();
            let vat_tail = vat_str.chars().skip(2).collect::<String>();
            add_vat_criteria(
                &mut criteria,
                v!([
                    v!(["vat", "in", v!([&normalized_tail, &vat_tail])]),
                    v!(["country_id.code", "=", country_prefix.to_uppercase()]),
                ]),
                &name,
            );
            add_vat_criteria(
                &mut criteria,
                v!([
                    v!(["vat", "in", v!([&normalized_tail, &vat_tail])]),
                    v!(["country_id.code", "=", false]),
                ]),
                &name,
            );
        }

        // vat_only_numeric = str(int(re.sub(r'^\D{2}', '', normalized_vat) or 0))
        let stripped = NON_DIGIT_PREFIX_RE.replace(&normalized_vat, "").to_string();
        let candidate = if stripped.is_empty() { "0".to_string() } else { stripped };
        let vat_only_numeric = candidate.parse::<i64>().ok().map(|number| number.to_string());
        if let Some(vat_only_numeric) = vat_only_numeric {
            let vat_prefix_regex = if !country_prefix.is_empty() {
                format!("({country_prefix})?")
            } else {
                "([A-z]{2})?".to_string()
            };
            let regex_criterion = v!({
                "vat_prefix_regex": vat_prefix_regex,
                "vat_only_numeric": vat_only_numeric,
                "search_method": "vat_regex",
            });
            if !name.is_empty() {
                // criteria.append({**regex_criterion, 'name': name})
                let mut with_name = regex_criterion.as_object().cloned().unwrap_or_default();
                with_name.insert("name".into(), v!(name));
                criteria.push(Value::Object(with_name));
            }
            criteria.push(regex_criterion);
        }

        Ok(Ret::Value(v!({"criteria": criteria})))
    }
}

/// `def add_vat_criteria(vat_domain):` (partner.py:995) — the name-filtered
/// criterion first, then the raw one.
fn add_vat_criteria(criteria: &mut Vec<Value>, vat_domain: Value, name: &str) {
    if !name.is_empty() {
        let mut domain: Vec<Value> = vat_domain.as_slice().unwrap_or_default().to_vec();
        domain.push(v!(["name", "=ilike", name]));
        criteria.push(v!({"domain": Value::from_vec(domain)}));
    }
    criteria.push(v!({"domain": vat_domain}));
}

method! {
    /// `_import_retrieve_customer_from_bank_account_number(self, customer_values)`
    /// (partner.py:1061), `@api.model`.
    pub async fn _import_retrieve_customer_from_bank_account_number(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret> {
        let mut p = Params::new(args, kwargs);
        let customer_values: Object = p.get("customer_values", Object::new())?;
        p.done()?;
        let account_numbers = customer_values.get("account_numbers").filter(|value| value.is_truthy()).cloned();
        let company_value = customer_values.get("company").filter(|value| value.is_truthy()).cloned();
        let (Some(account_numbers), Some(company_value)) = (account_numbers, company_value) else {
            return Ok(Ret::None);
        };
        let company = recs_of_value(&company_value, recs, "res.company");
        // company_domain = Domain.OR([
        //     [*self._check_company_domain(company), ('company_id', '!=', False)],
        //     [('company_id', '=', False)],
        // ])
        let check_domain = ret_value(
            recs.call("_check_company_domain", &[rec_ids_value(&company)?], &Object::new()).await?,
            "res.partner._check_company_domain",
        )?;
        let mut company_terms: Vec<Value> = check_domain.as_slice().unwrap_or_default().to_vec();
        company_terms.push(v!(["company_id", "!=", false]));
        let company_domain = Value::from_vec(vec![
            v!("|"),
            Value::from_vec(company_terms),
            v!(["company_id", "=", false]),
        ]);

        // bank_account_ids = self.env['res.partner.bank']._search(Domain.AND([
        //     company_domain,
        //     [('account_number', 'in', account_numbers), ('allow_out_payment', '=', True)],
        // ]))
        let mut full_domain: Vec<Value> = company_domain.as_slice().unwrap_or_default().to_vec();
        full_domain.push(v!(["account_number", "in", account_numbers]));
        full_domain.push(v!(["allow_out_payment", "=", true]));
        let bank_account_ids = ret_value(
            recs.model("res.partner.bank").call("_search", &[Value::from_vec(full_domain)], &Object::new()).await?,
            "res.partner.bank._search",
        )?;

        Ok(Ret::Value(domain_criteria(v!([v!(["bank_ids", "in", bank_account_ids])]))))
    }
}

method! {
    /// `_import_retrieve_customer_from_phone(self, customer_values)` (partner.py:1089),
    /// `@api.model`.
    pub async fn _import_retrieve_customer_from_phone(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let customer_values: Object = p.get("customer_values", Object::new())?;
        p.done()?;
        let Some(phone) = customer_values.get("phone").filter(|value| value.is_truthy()).cloned() else {
            return Ok(Ret::None);
        };
        Ok(Ret::Value(domain_criteria(v!([v!(["phone", "=", phone])]))))
    }
}

method! {
    /// `_import_retrieve_customer_from_email(self, customer_values)` (partner.py:1101),
    /// `@api.model`.
    pub async fn _import_retrieve_customer_from_email(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let customer_values: Object = p.get("customer_values", Object::new())?;
        p.done()?;
        let Some(email) = customer_values.get("email").filter(|value| value.is_truthy()).cloned() else {
            return Ok(Ret::None);
        };
        Ok(Ret::Value(domain_criteria(v!([v!(["email", "=", email])]))))
    }
}

method! {
    /// `_import_retrieve_customer_from_name(self, customer_values)` (partner.py:1113),
    /// `@api.model`.
    pub async fn _import_retrieve_customer_from_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let customer_values: Object = p.get("customer_values", Object::new())?;
        p.done()?;
        let Some(name) = customer_values.get("name").filter(|value| value.is_truthy()).cloned() else {
            return Ok(Ret::None);
        };
        Ok(Ret::Value(domain_criteria(v!([v!(["name", "=ilike", name])]))))
    }
}

method! {
    /// `_import_retrieve_customer_from_additional_identifiers(self, customer_values)`
    /// (partner.py:1125), `@api.model`.
    pub async fn _import_retrieve_customer_from_additional_identifiers(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret> {
        let mut p = Params::new(args, kwargs);
        let customer_values: Object = p.get("customer_values", Object::new())?;
        p.done()?;
        let Some(identifiers) = customer_values
            .get("additional_identifiers")
            .filter(|value| value.is_truthy())
            .and_then(Value::as_object)
            .cloned()
        else {
            return Ok(Ret::None);
        };

        // json_col = self._field_to_sql(self._table, 'additional_identifiers')
        let alias = recs.class().table();
        let json_col = recs._field_to_sql(&alias, "additional_identifiers", None).await?;
        let mut conditions: Vec<Value> = Vec::new();
        for (key, value) in identifiers.iter() {
            if odoo_tools::partner_identifiers::is_identifier_void(value.as_str().unwrap_or_default()) {
                continue;
            }
            // SQL("%s @> %s::jsonb", json_col, json.dumps({key: value}))
            let needle = serde_json::to_string(&serde_json::json!({key: value.to_json()}))
                .unwrap_or_default();
            let sql = SQL::format("%s @> %s::jsonb", [SqlArg::Sql(json_col.clone()), SqlArg::Value(Value::from(needle))])?;
            conditions.push(sql_pair(&sql)?);
        }
        if conditions.is_empty() {
            return Ok(Ret::None);
        }

        let mut criterion = Object::new();
        criterion.insert("search_method".into(), v!("additional_identifiers"));
        criterion.insert("conditions".into(), Value::from_vec(conditions));
        let mut object = Object::new();
        object.insert("criteria".into(), Value::from_vec(vec![Value::Object(criterion)]));
        Ok(Ret::Value(Value::Object(object)))
    }
}

/// The `[sql, params]` pair a SQL fragment travels through the dynamic-call
/// convention as.
fn sql_pair(sql: &SQL) -> OdooResult<Value> {
    let (code, params) = sql.clone().into_parts();
    Ok(Value::from_vec(vec![Value::from(code), Value::from_vec(params)]))
}

/// `def search_vat_regex(values):` (partner.py:1026) — the closure stored in
/// the criteria as the `search_method` marker `"vat_regex"`, called with
/// `{**criteria, 'static_domain': static_domain}`.
async fn search_vat_regex(recs: &Records, values: &Object) -> OdooResult<Records> {
    let static_domain = values.get("static_domain").cloned().unwrap_or(v!([]));
    let vat_prefix_regex = values
        .get("vat_prefix_regex")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let vat_only_numeric = values
        .get("vat_only_numeric")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    // domain = static_domain + [('active', '=', True)]
    let mut domain: Vec<Value> = static_domain.as_slice().unwrap_or_default().to_vec();
    domain.push(v!(["active", "=", true]));
    // if values.get('name'): domain += [('name', '=ilike', values['name'])]
    if let Some(name) = values.get("name").filter(|value| value.is_truthy()) {
        domain.push(v!(["name", "=ilike", name.clone()]));
    }
    // query = self._search(domain, limit=2)
    let query_token = ret_value(
        recs.call("_search", &[Value::from_vec(domain)], &vals! {"limit": 2}).await?,
        "res.partner._search",
    )?;
    let query = Query::from_token(&query_token)
        .ok_or_else(|| OdooError::internal("res.partner._search did not return a query token"))?;
    // query.add_where(SQL("%s ~ %s", self._field_to_sql(self._table, 'vat'),
    //     f'^{vat_prefix_regex}0*{vat_only_numeric}$'))
    let alias = recs.class().table();
    let vat_sql = recs._field_to_sql(&alias, "vat", None).await?;
    let pattern = format!("^{vat_prefix_regex}0*{vat_only_numeric}$");
    let where_clause = SQL::format("%s ~ %s", [SqlArg::Sql(vat_sql), SqlArg::Value(Value::from(pattern))])?;
    query.add_where(where_clause)?;
    // partner_row = list(query)
    let partner_row = query.get_result_ids().await?;
    // if partner_row and len(partner_row) == 1: return self.browse(partner_row[0])
    if partner_row.len() == 1 {
        Ok(recs.browse(vec![partner_row[0]]))
    } else {
        Ok(recs.browse(()))
    }
}

/// `def search_additional_identifiers(values):` (partner.py:1139) — the
/// closure stored in the criteria as the `search_method` marker
/// `"additional_identifiers"`.
async fn search_additional_identifiers(recs: &Records, values: &Object) -> OdooResult<Records> {
    // query = self._search([('active', '=', True)], limit=2)
    let query_token = ret_value(
        recs.call("_search", &[v!([v!(["active", "=", true])])], &vals! {"limit": 2}).await?,
        "res.partner._search",
    )?;
    let query = Query::from_token(&query_token)
        .ok_or_else(|| OdooError::internal("res.partner._search did not return a query token"))?;
    // query.add_where(SQL("(%s)", SQL(" OR ").join(conditions)))
    let mut parts: Vec<SQL> = Vec::new();
    for condition in values.get("conditions").cloned().unwrap_or(v!([])).as_slice().unwrap_or_default() {
        let (code, params) = match condition {
            Value::Array(parts) if parts.len() == 2 => (
                parts[0].as_str().unwrap_or_default().to_string(),
                parts[1].as_slice().unwrap_or_default().to_vec(),
            ),
            _ => return Err(OdooError::internal("the additional_identifiers condition is not an [sql, params] pair")),
        };
        parts.push(SQL::format(code, params.into_iter().map(SqlArg::Value))?);
    }
    let joined = SQL::new(" OR ")?.join(parts.into_iter().map(SqlArg::Sql))?;
    let where_clause = SQL::format("(%s)", [SqlArg::Sql(joined)])?;
    query.add_where(where_clause)?;
    let rows = query.get_result_ids().await?;
    // return self.browse(rows) if len(rows) == 1 else None
    if rows.len() == 1 {
        Ok(recs.browse(vec![rows[0]]))
    } else {
        Ok(recs.browse(()))
    }
}

method! {
    /// `_import_retrieve_customer(self, search_plan, company, customer_values_list)`
    /// (partner.py:1152), `@api.model`.
    ///
    /// Python mutates the `customer_values` dicts in place; through the
    /// dynamic-call convention (values travel by copy) the port returns the
    /// updated `customer_values_list` instead (see the status file). Plan
    /// steps are method names, or a precomputed plan dict for the inline
    /// lambda of `_retrieve_partner`.
    pub async fn _import_retrieve_customer(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let search_plan: Vec<Value> = p.get("search_plan", Vec::new())?;
        let company_value: Value = p.get("company", Value::Bool(false))?;
        let customer_values_list: Vec<Value> = p.get("customer_values_list", Vec::new())?;
        p.done()?;
        let company = recs_of_value(&company_value, recs, "res.company");
        // static_domain = Domain.OR([
        //     [*self._check_company_domain(company), ('company_id', '!=', False)],
        //     [('company_id', '=', False)],
        // ])
        let check_domain = ret_value(
            recs.call("_check_company_domain", &[rec_ids_value(&company)?], &Object::new()).await?,
            "res.partner._check_company_domain",
        )?;
        let mut company_terms: Vec<Value> = check_domain.as_slice().unwrap_or_default().to_vec();
        company_terms.push(v!(["company_id", "!=", false]));
        let static_domain = Value::from_vec(vec![
            v!("|"),
            Value::from_vec(company_terms),
            v!(["company_id", "=", false]),
        ]);
        // cache = {} — Python dict; the port uses a HashMap (a keyed lookup
        // only, the iteration order is never used)
        let mut cache: std::collections::HashMap<String, Value> = std::collections::HashMap::new();

        let mut updated_list = Vec::with_capacity(customer_values_list.len());
        for customer_values_value in customer_values_list {
            let mut customer_values = customer_values_value.as_object().cloned().unwrap_or_default();
            let mut partner: Option<Value> = None;
            for plan in &search_plan {
                // plan_values = plan(customer_values); if not plan_values: continue
                let plan_values: Option<Object> = match plan {
                    Value::Str(method_name) => {
                        let ret = recs
                            .call(method_name, &[Value::Object(customer_values.clone())], &Object::new())
                            .await?;
                        let value = ret_value(ret, method_name)?;
                        if value.is_truthy() {
                            value.as_object().cloned()
                        } else {
                            None
                        }
                    }
                    plan_values @ Value::Object(_) => plan_values.as_object().cloned(),
                    _ => None,
                };
                let Some(plan_values) = plan_values else {
                    continue;
                };
                let criteria_list = plan_values
                    .get("criteria")
                    .cloned()
                    .unwrap_or(v!([]))
                    .as_slice()
                    .unwrap_or_default()
                    .to_vec();
                for criteria_value in criteria_list {
                    let criteria = criteria_value.as_object().cloned().unwrap_or_default();
                    let domain = criteria.get("domain").filter(|value| value.is_truthy()).cloned();
                    let search_method = criteria.get("search_method").and_then(Value::as_str).map(str::to_string);
                    // if domain: cache_key = str(domain) else: cache_key = criteria.get('cache_key')
                    let cache_key: Option<String> = match &domain {
                        Some(domain) => Some(domain.to_json().to_string()),
                        None => criteria
                            .get("cache_key")
                            .and_then(Value::as_str)
                            .map(str::to_string),
                    };

                    // Look at the cache if the value has already been tested with this key.
                    if let Some(cached) = cache_key.as_ref().and_then(|key| cache.get(key)) {
                        if cached.is_truthy() {
                            customer_values.insert("customer".into(), cached.clone());
                            partner = Some(cached.clone());
                            break;
                        } else {
                            continue;
                        }
                    }

                    let found: Option<Records> = if let Some(domain) = &domain {
                        // full_domain = Domain.AND([static_domain, domain])
                        let mut full_domain: Vec<Value> = static_domain.as_slice().unwrap_or_default().to_vec();
                        full_domain.extend(domain.as_slice().unwrap_or_default().iter().cloned());
                        // partner = self.search(full_domain,
                        //     order='is_company DESC, supplier_rank DESC, company_id, parent_id DESC, id DESC',
                        //     limit=1)
                        Some(
                            recs
                                .search(
                                    &Value::from_vec(full_domain),
                                    0,
                                    Some(1),
                                    Some("is_company DESC, supplier_rank DESC, company_id, parent_id DESC, id DESC"),
                                )
                                .await?,
                        )
                    } else if let Some(marker) = &search_method {
                        // partner = search_method({**criteria, 'static_domain': static_domain})
                        let mut values = criteria.clone();
                        values.insert("static_domain".into(), static_domain.clone());
                        Some(match marker.as_str() {
                            "vat_regex" => search_vat_regex(recs, &values).await?,
                            "additional_identifiers" => search_additional_identifiers(recs, &values).await?,
                            other => {
                                return Err(OdooError::internal(format!("unknown search_method {other:?}")));
                            }
                        })
                    } else {
                        None
                    };

                    if let Some(found) = found.filter(|records| !records.is_empty()) {
                        let found_value = rec_ids_value(&found)?;
                        // if partner: if cache_key: cache[cache_key] = partner
                        if let Some(key) = &cache_key {
                            cache.insert(key.clone(), found_value.clone());
                        }
                        customer_values.insert("customer".into(), found_value.clone());
                        partner = Some(found_value);
                        break;
                    }
                }
                if partner.is_some() {
                    break;
                }
            }
            updated_list.push(Value::Object(customer_values));
        }
        Ok(Ret::Value(Value::from_vec(updated_list)))
    }
}

method! {
    /// `_retrieve_partner(self, name=None, phone=None, email=None, vat=None,
    /// additional_identifiers=None, domain=None, company=None)` (partner.py:1204):
    /// search all partners and find one that matches one of the parameters.
    ///
    /// :param name:    The name of the partner.
    /// :param phone:   The phone or mobile of the partner.
    /// :param mail:    The mail of the partner.
    /// :param vat:     The vat number of the partner.
    /// :param additional_identifiers: A dict of additional identifiers to match against.
    /// :param domain:  An extra domain to apply.
    /// :param company: The company of the partner.
    /// :returns:       A partner or an empty recordset if not found.
    pub async fn _retrieve_partner(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let name: Value = p.opt("name")?.unwrap_or(Value::Bool(false));
        let phone: Value = p.opt("phone")?.unwrap_or(Value::Bool(false));
        let email: Value = p.opt("email")?.unwrap_or(Value::Bool(false));
        let vat: Value = p.opt("vat")?.unwrap_or(Value::Bool(false));
        let additional_identifiers: Value = p.opt("additional_identifiers")?.unwrap_or(Value::Bool(false));
        let domain: Value = p.opt("domain")?.unwrap_or(Value::Bool(false));
        let company: Value = p.opt("company")?.unwrap_or(Value::Bool(false));
        p.done()?;
        let customer_values = v!({
            "vat": vat,
            "phone": phone,
            "email": email,
            "name": name,
            "additional_identifiers": additional_identifiers,
        });
        let mut search_plan: Vec<Value> = vec![
            v!("_import_retrieve_customer_from_vat"),
            v!("_import_retrieve_customer_from_additional_identifiers"),
        ];
        // lambda collected_values: {'criteria': [{'domain': domain}]} if domain else None
        // — kept as a precomputed plan dict (see the status file)
        if domain.is_truthy() {
            let mut criterion = Object::new();
            criterion.insert("domain".into(), domain);
            let mut plan_values = Object::new();
            plan_values.insert("criteria".into(), Value::from_vec(vec![Value::Object(criterion)]));
            search_plan.push(Value::Object(plan_values));
        }
        search_plan.push(v!("_import_retrieve_customer_from_email"));
        search_plan.push(v!("_import_retrieve_customer_from_phone"));
        search_plan.push(v!("_import_retrieve_customer_from_name"));
        let company = if company.is_truthy() { company } else { rec_ids_value(&recs.env().company().await?)? };
        let updated = ret_value(
            recs
                .call(
                    "_import_retrieve_customer",
                    &[Value::from_vec(search_plan), company, v!([customer_values])],
                    &Object::new(),
                )
                .await?,
            "res.partner._import_retrieve_customer",
        )?;
        // return customer_values.get('customer') or self.env['res.partner']
        let customer = updated
            .as_slice()
            .and_then(|list| list.first())
            .and_then(|values| values.as_object())
            .and_then(|values| values.get("customer"))
            .cloned()
            .unwrap_or(Value::Bool(false));
        Ok(recs.model("res.partner").browse(ids_of_value(&customer)).into())
    }
}

method! {
    /// `_clear_removed_edi_formats(self, *formats)` (partner.py:1277),
    /// `@api.model`: helper to clear outdated EDI formats. Usually called as
    /// an uninstall hook of modules that add these formats. It avoids the
    /// form view to become unusable after module uninstallation.
    pub async fn _clear_removed_edi_formats(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let (formats, extra_kwargs) = p.remaining();
        if !extra_kwargs.is_empty() {
            return Err(OdooError::internal("_clear_removed_edi_formats() takes no keyword argument"));
        }
        p.done()?;
        recs
            .env()
            .cr()
            .execute(
                r#"
            UPDATE res_partner
            SET invoice_edi_format_store = invoice_edi_format_store - res_company.id::char
            FROM res_company
            WHERE res_partner.invoice_edi_format_store ->> res_company.id::char IN %s
            "#,
                &[Value::Tuple(formats)],
            )
            .await?;
        Ok(Ret::None)
    }
}
