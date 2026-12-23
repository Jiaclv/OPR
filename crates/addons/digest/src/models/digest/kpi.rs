//! Port of the KPI machinery of `odoo/addons/digest/models/digest.py`
//! (digest.py:61-98, 282-364, 449-538) — submodule of the `DigestDigest`
//! model (digest_digest.rs): `_get_kpi_compute_parameters`,
//! `_raise_if_not_member_of`, the two `_compute_kpi_*_value` methods,
//! `_compute_kpis`, `_calculate_kpi`, `_get_company_field`,
//! `_get_all_kpi_fields`, `_get_kpi_custom_settings` and `_get_margin_value`.

use std::collections::HashMap;

use odoo::prelude::*;
use odoo_orm::domains::Domain;
use odoo_orm::fields::FieldType;
use odoo_orm::model_class::ModelClass;
// the `method!` macro (exported at the crate root, imported through the
// `method` module's namespace)
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::{
    db_id, has_group, ids_of_value, ids_value_list, kpi_wrong_fields, LOGGER_NAME,
    ODOO_ICONS_CDN_URL, OVERRIDDEN_ICON_BY_MODULE, rec_ids_value, ret_records, ret_value,
};

method! {
    /// `_get_kpi_compute_parameters` (digest.py:61): Get the parameters used
    /// to computed the KPI value.
    ///
    /// The companies recordset of the Python `(start, end, companies)` tuple
    /// travels as its ids (contract §14).
    pub(crate) async fn _get_kpi_compute_parameters(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        let env = recs.env();
        let mut companies = recs.recs("company_id").await?;
        let mut any_unset = false;
        for digest in recs.iter() {
            if !digest.get("company_id").await?.is_truthy() {
                any_unset = true;
            }
        }
        if any_unset {
            // No company: we will use the current company to compute the KPIs
            companies = companies.union_one(&env.company().await?)?;
        }
        // fields.Datetime.to_string(self.env.context.get(...)) — `False` for a
        // missing key (the `datetime_to_string` of a null value).
        let start = odoo_orm::fields_temporal::datetime_to_string(
            &env.context().get("start_datetime").cloned().unwrap_or(null),
        )?;
        let end = odoo_orm::fields_temporal::datetime_to_string(
            &env.context().get("end_datetime").cloned().unwrap_or(null),
        )?;
        Ok(Ret::Value(Value::Tuple(vec![
            start,
            end,
            ids_value_list(&companies)?,
        ])))
    }
}

method! {
    /// `_raise_if_not_member_of` (digest.py:74): Raise an exception if the
    /// current user has not one of the group specified.
    ///
    /// ``_compute_kpis`` of digest catches access errors and skip the kpi the
    /// user has no access to, hence providing an easy-skip for users without
    /// sufficient rights
    pub(crate) async fn _raise_if_not_member_of(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let (rest, _rest_kwargs) = p.remaining();
        p.done()?;
        let user = recs.env().user();
        for group_name in &rest {
            if has_group(&user, &group_name.to_string()).await? {
                return Ok(Ret::None);
            }
        }
        Err(OdooError::access("Do not have access, skip this data for user's digest email"))
    }
}

method! {
    /// `_compute_kpi_res_users_connected_value` (digest.py:83).
    pub(crate) async fn _compute_kpi_res_users_connected_value(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        recs.call("_raise_if_not_member_of", &[v!("base.group_system")], &Object::new()).await?;
        recs.call(
            "_calculate_kpi",
            &[v!("res.users"), v!("kpi_res_users_connected_value")],
            &vals! {"date_field": "login_date"},
        )
        .await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_kpi_mail_message_total_value` (digest.py:91).
    pub(crate) async fn _compute_kpi_mail_message_total_value(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        let mt_comment = recs
            .env()
            .ref_("mail.mt_comment", true)
            .await?
            .ok_or_else(|| OdooError::missing("mail.mt_comment"))?;
        recs.call("_raise_if_not_member_of", &[v!("base.group_system")], &Object::new()).await?;
        recs.call(
            "_calculate_kpi",
            &[v!("mail.message"), v!("kpi_mail_message_total_value")],
            &vals! {
                "additional_domain": v!([
                    v!(["subtype_id", "=", mt_comment.id()?.to_value()]),
                    v!(["message_type", "in", v!(["comment", "email", "email_outgoing"])]),
                ]),
                "is_cross_company": v!(true),
            },
        )
        .await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_kpis` (digest.py:282): Compute KPIs to display in the digest
    /// template. It is expected to be a list of KPIs, each containing values
    /// for 3 columns display.
    ///
    /// :return: result [{
    ///     'kpi_name': 'kpi_mail_message',
    ///     'kpi_fullname': 'Messages',  # translated
    ///     'kpi_action': 'crm.crm_lead_action_pipeline',  # xml id of an action to execute
    ///     'kpi_col1': {
    ///         'value': '12.0',
    ///         'margin': 32.36,
    ///         'col_subtitle': 'Yesterday',  # translated
    ///     },
    ///     'kpi_col2': { ... },
    ///     'kpi_col3':  { ... },
    /// }, { ... }]
    pub(crate) async fn _compute_kpis(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let company_value: Value = p.get("company", Value::Bool(false))?;
        let user_value: Value = p.get("user", Value::Bool(false))?;
        p.done()?;
        recs.ensure_one()?;
        let env = recs.env();
        let company = env.model("res.company").browse(ids_of_value(&company_value));
        let user = env.model("res.users").browse(ids_of_value(&user_value));

        let all_digest_fields: Vec<String> = ret_value(
            recs.call("_get_all_kpi_fields", &[], &Object::new()).await?,
            "_get_all_kpi_fields",
        )?
        .as_slice()
        .map(|items| items.iter().map(Value::to_string).collect())
        .unwrap_or_default();
        let kpi_settings = ret_value(
            recs.call(
                "_get_kpi_custom_settings",
                &[company_value.clone(), user_value.clone()],
                &Object::new(),
            )
            .await?,
            "_get_kpi_custom_settings",
        )?;
        let empty_object = Object::new();
        let kpi_settings_module = kpi_settings.get("kpi_module").and_then(Value::as_object).unwrap_or(&empty_object);
        let kpi_settings_sequence = kpi_settings.get("kpi_sequence").and_then(Value::as_object).unwrap_or(&empty_object);
        let kpis_actions = kpi_settings.get("kpi_action").and_then(Value::as_object).unwrap_or(&empty_object);
        let kpi_settings_is_cross_company: Vec<String> = kpi_settings
            .get("is_cross_company")
            .and_then(Value::as_slice)
            .map(|items| items.iter().map(Value::to_string).collect())
            .unwrap_or_default();
        let wrong_fields =
            kpi_wrong_fields(&kpi_settings_is_cross_company, &kpi_settings_module, &all_digest_fields);
        if !wrong_fields.is_empty() {
            // `_logger.warning('Invalid field (%s) in kpi custom settings.', ...)` —
            // `log` is no dependency of this crate; `odoo::logging::Logger` stands in.
            odoo::logging::Logger::new(LOGGER_NAME)
                .warning(format!("Invalid field ({}) in kpi custom settings.", wrong_fields.join(", ")));
        }

        let mut digest_fields: Vec<String> = Vec::new();
        for field_name in &all_digest_fields {
            if recs.get(field_name).await?.is_truthy() {
                digest_fields.push(field_name.clone());
            }
        }
        // Python: `module_by_digest_field = {f: self._fields[f]._module for f
        // in digest_fields}` — the port's `FieldDef` carries no defining-module
        // attribute, so only the override table of `_get_kpi_custom_settings`
        // is known; every other field falls back to the default icon (see the
        // status file).
        let mut module_by_digest_field: HashMap<String, Option<String>> =
            digest_fields.iter().map(|name| (name.clone(), None)).collect();
        for (field_name, module) in kpi_settings_module {
            if let Some(entry) = module_by_digest_field.get_mut(field_name) {
                *entry = module.as_str().map(str::to_string);
            }
        }
        let mut icon_by_digest_field: HashMap<String, String> = HashMap::new();
        for (field_name, module_name) in &module_by_digest_field {
            icon_by_digest_field.insert(field_name.clone(), kpi_icon_for_module(module_name.as_deref()));
        }
        // Sort by kpi sequence defined in _get_kpi_custom_settings (and then by module name if not defined)
        digest_fields.sort_by(|a, b| {
            let sequence = |name: &str| kpi_settings_sequence.get(name).and_then(Value::as_i64).unwrap_or(10000000);
            let module = |name: &str| module_by_digest_field.get(name).and_then(|m| m.as_deref()).unwrap_or("");
            (sequence(a), module(a).to_string()).cmp(&(sequence(b), module(b).to_string()))
        });
        let mut kpis: Vec<Object> = digest_fields
            .iter()
            .map(|field_name| {
                // kpi_fullname = env['ir.model.fields']._get(self._name, field_name)
                //                .field_description
                let mut kpi = Object::new();
                kpi.insert("kpi_name".to_string(), Value::from(field_name.as_str()));
                kpi.insert(
                    "kpi_icon".to_string(),
                    Value::from(icon_by_digest_field.get(field_name).cloned().unwrap_or_default()),
                );
                kpi.insert(
                    "kpi_is_cross_company".to_string(),
                    Value::from(kpi_settings_is_cross_company.iter().any(|name| name == field_name)),
                );
                kpi.insert("kpi_fullname".to_string(), Value::Bool(false));
                kpi.insert("kpi_action".to_string(), Value::Bool(false));
                kpi.insert("kpi_col1".to_string(), Value::Object(Object::new()));
                kpi.insert("kpi_col2".to_string(), Value::Object(Object::new()));
                kpi.insert("kpi_col3".to_string(), Value::Object(Object::new()));
                kpi
            })
            .collect::<Vec<_>>();
        for field_name in &digest_fields {
            // the ir.model.fields record of the KPI (its description)
            let field_record = ret_records(
                env.model("ir.model.fields")
                    .call(
                        "_get",
                        &[Value::from(recs.model_name()), Value::from(field_name.as_str())],
                        &Object::new(),
                    )
                    .await?,
                &env.model("ir.model.fields"),
                "ir.model.fields._get",
            )?;
            let index = digest_fields.iter().position(|name| name == field_name).expect("field of the list");
            if !field_record.is_empty() {
                kpis[index].insert(
                    "kpi_fullname".to_string(),
                    field_record.get("field_description").await?,
                );
            }
        }

        let timeframes = ret_value(
            recs.call("_compute_timeframes", &[company_value.clone()], &Object::new()).await?,
            "_compute_timeframes",
        )?;
        let user_id = db_id(&user.id()?)?;
        let mut invalid_fields: Vec<String> = Vec::new();
        for (col_index, tf) in timeframes.as_slice().unwrap_or_default().iter().enumerate() {
            // tf = (tf_name, ((from, to), (previous from, previous to)))
            let tf_name = tf.idx(0).cloned().unwrap_or(Value::Bool(false));
            let (Some(current), Some(previous)) = (
                tf.idx(1).and_then(Value::as_slice).and_then(|r| r.first()).and_then(Value::as_slice),
                tf.idx(1).and_then(Value::as_slice).and_then(|r| r.get(1)).and_then(Value::as_slice),
            ) else {
                continue;
            };
            let current_digest = recs
                .with_context(vals! {
                    "start_datetime": current.first().cloned().unwrap_or(Value::Bool(false)),
                    "end_datetime": current.get(1).cloned().unwrap_or(Value::Bool(false)),
                })
                .with_user(user_id)
                .with_company(&company)
                .await?;
            let previous_digest = recs
                .with_context(vals! {
                    "start_datetime": previous.first().cloned().unwrap_or(Value::Bool(false)),
                    "end_datetime": previous.get(1).cloned().unwrap_or(Value::Bool(false)),
                })
                .with_user(user_id)
                .with_company(&company)
                .await?;
            for (index, field_name) in digest_fields.iter().enumerate() {
                let kpi_values = &mut kpis[index];
                // kpis_actions.get(field_name) — None when the KPI has no action
                kpi_values.insert(
                    "kpi_action".to_string(),
                    kpis_actions.get(field_name).cloned().unwrap_or(Value::Null),
                );
                let value_field = format!("{field_name}_value");
                let read: OdooResult<(Value, Value)> = async {
                    let compute_value = current_digest.get(&value_field).await?;
                    // Context start and end date is different each time so invalidate to recompute.
                    current_digest.invalidate_model(Some(&[value_field.as_str()]), true).await?;
                    let previous_value = previous_digest.get(&value_field).await?;
                    // Context start and end date is different each time so invalidate to recompute.
                    previous_digest.invalidate_model(Some(&[value_field.as_str()]), true).await?;
                    Ok((compute_value, previous_value))
                }
                .await;
                let (compute_value, previous_value) = match read {
                    Ok(values) => values,
                    // except AccessError: no access rights -> just skip that digest details from that user's digest email
                    Err(e) if matches!(e, OdooError::AccessError(_)) => {
                        invalid_fields.push(field_name.clone());
                        continue;
                    }
                    Err(e) => return Err(e),
                };
                let margin = ret_value(
                    recs.call(
                        "_get_margin_value",
                        &[compute_value.clone(), previous_value],
                        &Object::new(),
                    )
                    .await?,
                    "_get_margin_value",
                )?;
                let field = recs.class().get_field(&value_field)?;
                let compute_display = if field.ty == FieldType::Monetary {
                    let converted_amount =
                        odoo_tools::misc::format_decimalized_amount(compute_value.to_f64().unwrap_or(0.0), None);
                    ret_value(
                        recs.call(
                            "_format_currency_amount",
                            &[
                                Value::from(converted_amount),
                                rec_ids_value(&company.recs("currency_id").await?)?,
                            ],
                            &Object::new(),
                        )
                        .await?,
                        "_format_currency_amount",
                    )?
                } else if field.ty == FieldType::Float {
                    // "%.2f" % compute_value
                    Value::from(format!("{:.2}", compute_value.to_f64().unwrap_or(0.0)))
                } else {
                    compute_value
                };

                let col_key = format!("kpi_col{}", col_index + 1);
                if let Some(Value::Object(col)) = kpi_values.get_mut(&col_key) {
                    col.insert("value".to_string(), compute_display);
                    col.insert("margin".to_string(), margin);
                    col.insert("col_subtitle".to_string(), tf_name.clone());
                }
            }
        }

        // filter failed KPIs
        let result: Vec<Value> = kpis
            .iter()
            .filter(|kpi| {
                let name = kpi.get("kpi_name").and_then(Value::as_str).unwrap_or_default();
                !invalid_fields.iter().any(|invalid| invalid == name)
            })
            .map(|kpi| Value::Object(kpi.clone()))
            .collect();
        Ok(Ret::Value(Value::from_vec(result)))
    }
}

/// The `icon_by_digest_field` value of `_compute_kpis` (digest.py:311-316):
/// `ODOO_ICONS_CDN_URL + (OVERRIDDEN_ICON_BY_MODULE.get(module)
///                        or (module and modules.module.get_module_icon(module))
///                        or '/base/static/description/icon.png')`.
fn kpi_icon_for_module(module_name: Option<&str>) -> String {
    let Some(module_name) = module_name.filter(|name| !name.is_empty()) else {
        return format!("{ODOO_ICONS_CDN_URL}/base/static/description/icon.png");
    };
    if let Some(icon) = OVERRIDDEN_ICON_BY_MODULE.get(module_name) {
        return format!("{ODOO_ICONS_CDN_URL}{icon}");
    }
    todo!(
        "TODO(port): digest.py:313 uses modules.module.get_module_icon \
         (odoo-modules is not a dependency of this crate; unit modules-loading)"
    );
}

method! {
    /// `_calculate_kpi` (digest.py:449): Generic method that computes the KPI
    /// on a given model.
    ///
    /// :param model: Model on which we will compute the KPI
    ///     This model must have a "company_id" field
    /// :param digest_kpi_field: Field name on which we will write the KPI
    /// :param date_field: Field used for the date range
    /// :param additional_domain: Additional domain
    /// :param sum_field: Field to sum to obtain the KPI,
    ///     if None it will count the number of records
    /// :param is_cross_company: whether the KPI must be computed across
    ///     all companies or per company (default)
    pub(crate) async fn _calculate_kpi(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model: String = p.get("model", String::new())?;
        let digest_kpi_field: String = p.get("digest_kpi_field", String::new())?;
        let date_field: String = p.get("date_field", "create_date".to_string())?;
        let additional_domain: Option<Value> = p.opt("additional_domain")?;
        let sum_field: Option<String> = p.opt("sum_field")?;
        let is_cross_company: bool = p.get("is_cross_company", false)?;
        p.done()?;
        // start, end, companies = self._get_kpi_compute_parameters()
        let parameters = ret_value(
            recs.call("_get_kpi_compute_parameters", &[], &Object::new()).await?,
            "_get_kpi_compute_parameters",
        )?;
        let parameters = parameters
            .as_slice()
            .ok_or_else(|| OdooError::internal("_get_kpi_compute_parameters did not return a 3-tuple"))?
            .to_vec();
        let start = parameters.first().cloned().unwrap_or(Value::Bool(false)).to_string();
        let end = parameters.get(1).cloned().unwrap_or(Value::Bool(false)).to_string();
        let companies_ids = parameters.get(2).cloned().unwrap_or(Value::Bool(false));

        let company_field = ret_value(
            recs.call("_get_company_field", &[Value::from(model.as_str())], &Object::new()).await?,
            "_get_company_field",
        )?
        .to_string();

        let domain = calculate_kpi_domain(
            &date_field,
            &start,
            &end,
            &company_field,
            &companies_ids,
            additional_domain.as_ref(),
            is_cross_company,
        )?;

        let groupby: Vec<String> = if is_cross_company { Vec::new() } else { vec![company_field.clone()] };
        let aggregates: Vec<String> = match &sum_field {
            Some(sum_field) => vec![format!("{sum_field}:sum")],
            None => vec!["__count".to_string()],
        };
        let values = recs
            .model(&model)
            ._read_group(&domain, &groupby, &aggregates, &[], 0, None, None)
            .await?;

        if is_cross_company {
            // `value = values[0][0] or 0` — the aggregate of the single row
            let value = values
                .first()
                .and_then(|row| row.idx(0))
                .filter(|value| value.is_truthy())
                .cloned()
                .unwrap_or_else(|| v!(0));
            for digest in recs.iter() {
                digest.set(&digest_kpi_field, value.clone()).await?;
            }
        } else {
            let mut values_per_company: HashMap<i64, Value> = HashMap::new();
            for row in &values {
                if let (Some(company_id), Some(aggregate)) = (row.idx(0).and_then(Value::as_i64), row.idx(1)) {
                    values_per_company.insert(company_id, aggregate.clone());
                }
            }
            let default_company = recs.env().company().await?;
            let default_company_id = default_company.get("id").await?.as_i64();
            for digest in recs.iter() {
                // company = digest.company_id or self.env.company
                let company_id_value = digest.get("company_id").await?;
                let company_id = if company_id_value.is_truthy() {
                    company_id_value.as_i64()
                } else {
                    default_company_id
                };
                let value = company_id
                    .and_then(|company_id| values_per_company.get(&company_id))
                    .cloned()
                    .unwrap_or_else(|| v!(0));
                digest.set(&digest_kpi_field, value).await?;
            }
        }
        Ok(Ret::None)
    }
}

/// The `base_domain` of `_calculate_kpi` (digest.py:467-474): the date range,
/// restricted to the companies and extended with the additional domain; the
/// `Domain` objects travel as the legacy leaf list.
pub fn calculate_kpi_domain(
    date_field: &str,
    start: &str,
    end: &str,
    company_field: &str,
    companies_ids: &Value,
    additional_domain: Option<&Value>,
    is_cross_company: bool,
) -> OdooResult<Value> {
    let mut base_domain = Domain::condition(date_field, ">=", Value::from(start))
        .and_(Domain::condition(date_field, "<", Value::from(end)));
    if !is_cross_company {
        base_domain = base_domain.and_(Domain::condition(company_field, "in", companies_ids.clone()));
    }
    if let Some(additional_domain) = additional_domain {
        if additional_domain.is_truthy() {
            base_domain = base_domain.and_(Domain::new(additional_domain)?);
        }
    }
    Ok(Value::from_vec(base_domain.iter_legacy()))
}

method! {
    /// `_get_margin_value` (digest.py:534): the percentage margin between the
    /// two values, rounded to two digits.
    pub(crate) async fn _get_margin_value(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = recs;
        let mut p = Params::new(args, kwargs);
        let value: f64 = p.get("value", 0.0)?;
        let previous_value: f64 = p.get("previous_value", 0.0)?;
        p.done()?;
        Ok(Ret::Value(get_margin_value_impl(value, previous_value)?))
    }
}

/// The margin computation of `_get_margin_value` (digest.py:534-538).
pub fn get_margin_value_impl(value: f64, previous_value: f64) -> OdooResult<Value> {
    let mut margin = 0.0;
    if (value != previous_value) && (value != 0.0 && previous_value != 0.0) {
        // float_round((float(value-previous_value) / previous_value or 1) * 100,
        //             precision_digits=2)
        let ratio = (value - previous_value) / previous_value;
        let ratio = if ratio == 0.0 { 1.0 } else { ratio };
        margin = odoo_tools::float_utils::float_round(
            ratio * 100.0,
            Some(2),
            None,
            odoo_tools::float_utils::RoundingMethod::HalfUp,
        )?;
    }
    Ok(Value::from(margin))
}

method! {
    /// `_get_company_field` (digest.py:492): the company field of the KPI
    /// model (`res.users` is many2many'd through `company_ids`).
    pub(crate) async fn _get_company_field(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = recs;
        let mut p = Params::new(args, kwargs);
        let model: String = p.get("model", String::new())?;
        p.done()?;
        Ok(Ret::Value(Value::from(get_company_field_impl(&model))))
    }
}

/// The `'company_ids' if model in ['res.users'] else 'company_id'` of
/// `_get_company_field` (digest.py:492-493).
pub fn get_company_field_impl(model: &str) -> &'static str {
    if model == "res.users" {
        "company_ids"
    } else {
        "company_id"
    }
}

method! {
    /// `@api.model` (digest.py:495): the boolean KPI fields of the model, in
    /// registry order.
    pub(crate) async fn _get_all_kpi_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        let fields = all_kpi_fields_of(recs.class());
        Ok(Ret::Value(Value::from_vec(fields.iter().map(|name| Value::from(name.as_str())))))
    }
}

/// The `[field_name for field_name, field in self._fields.items()
/// if field.type == 'boolean' and field_name.startswith(('kpi_', 'x_kpi_',
/// 'x_studio_kpi_'))]` of `_get_all_kpi_fields` (digest.py:496-498).
pub fn all_kpi_fields_of(class: &ModelClass) -> Vec<String> {
    class
        .fields
        .iter()
        .filter(|(field_name, field)| {
            field.ty == FieldType::Boolean
                && (field_name.starts_with("kpi_")
                    || field_name.starts_with("x_kpi_")
                    || field_name.starts_with("x_studio_kpi_"))
        })
        .map(|(field_name, _)| field_name.clone())
        .collect()
}

method! {
    /// `@api.model` (digest.py:500): Allow to override kpi default settings
    /// (module and is_cross_company).
    ///
    /// Under the kpi_action key (dict), you can define per kpi, an optional
    /// action to display in digest email. The value will be concatenated with
    /// /odoo/action-{action} to build the action URL.
    ///
    /// Under the kpi_module key (dict), you can override the kpi module (by
    /// default where it is defined). The module is used to display the module
    /// icon next to the kpi. For example, if you want a kpi defined in
    /// stock_account use the stock or account module icon.
    ///
    /// Under the kpi_sequence key (dict), you can define the kpi order (field
    /// name -> sequence number).
    ///
    /// Under the is_cross_company key (set), add kpi that are cross company
    /// (considered as by company if not there).
    ///
    /// :rtype: dict[str, dict]
    pub(crate) async fn _get_kpi_custom_settings(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        let env = recs.env();
        let menu_administration_id = env
            .ref_("base.menu_administration", true)
            .await?
            .ok_or_else(|| OdooError::missing("base.menu_administration"))?
            .id()?
            .to_value();
        let menu_root_discuss_id = env
            .ref_("mail.menu_root_discuss", true)
            .await?
            .ok_or_else(|| OdooError::missing("mail.menu_root_discuss"))?
            .id()?
            .to_value();
        Ok(Ret::Value(v!({
            "kpi_action": v!({
                "kpi_res_users_connected": format!("base.action_res_users?menu_id={menu_administration_id}"),
                "kpi_mail_message_total": format!("mail.action_discuss?menu_id={menu_root_discuss_id}"),
            }),
            "kpi_module": v!({
                "kpi_mail_message_total": "mail",
                "kpi_res_users_connected": "base",
            }),
            "kpi_sequence": v!({
                "kpi_mail_message_total": 15500,
                "kpi_res_users_connected": 15505,
            }),
            "is_cross_company": v!(["kpi_mail_message_total"]),
        })))
    }
}
