//! `res_partner.py` -- the address family of `ResPartner` (unit base-res-partner):
//! `_address_fields`, `_get_address_values`, `_update_address`
//! (res_partner.py:722-745) and the display-address family
//! (res_partner.py:1327-1398), plus the `country_name` property helper
//! (res_partner.py:409).

use std::sync::LazyLock;

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::{interpolate_address_format, ret_value, ADDRESS_FIELDS};

/// The `country_name` property (res_partner.py:409):
/// `return self.country_id.name or ''`. A `@property` is not a method of the
/// registry class; the port keeps it as a helper of this module.
pub(crate) async fn country_name(rec: &Records) -> OdooResult<String> {
    let name = rec.recs("country_id").await?.get("name").await?;
    Ok(if name.is_truthy() { name.to_string() } else { String::new() })
}

method! {
    /// `_address_fields(self)` (res_partner.py:722).
    ///
    /// Returns the list of address fields that are synced from the parent.
    pub async fn _address_fields(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::Value(address_fields()))
    }
}

/// The body of `_address_fields`, as a pure function.
pub(crate) fn address_fields() -> Value {
    Value::from_vec(ADDRESS_FIELDS.iter().map(|field| Value::from(*field)))
}

method! {
    /// `_formatting_address_fields(self)` (res_partner.py:727).
    ///
    /// Returns the list of address fields usable to format addresses.
    pub async fn _formatting_address_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `return self._address_fields()`
        let ret = recs.call("_address_fields", &[], &Object::new()).await?;
        ret_value(ret, "_address_fields").map(Ret::Value)
    }
}

method! {
    /// `_get_address_values(self)` (res_partner.py:731).
    ///
    /// Get address values from record if at least one value is set. Otherwise
    /// it is considered empty and nothing is returned.
    pub async fn _get_address_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let address_fields = ret_value(recs.call("_address_fields", &[], &Object::new()).await?, "_address_fields")?;
        let mut some_value_set = false;
        for field in address_fields.as_slice().unwrap_or_default() {
            if recs.get(field.as_str().unwrap_or_default()).await?.is_truthy() {
                some_value_set = true;
                break;
            }
        }
        if some_value_set {
            let ret = recs
                .call("_convert_fields_to_values", &[address_fields], &Object::new())
                .await?;
            return ret_value(ret, "_convert_fields_to_values").map(Ret::Value);
        }
        Ok(Ret::Value(v!({})))
    }
}

method! {
    /// `_update_address(self, vals)` (res_partner.py:739).
    ///
    /// Filter values from vals that are liked to address definition, and
    /// update recordset using super().write to avoid loops and side effects
    /// due to synchronization of address fields through partner hierarchy.
    pub async fn _update_address(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        let address_fields = ret_value(recs.call("_address_fields", &[], &Object::new()).await?, "_address_fields")?;
        let field_names: Vec<&str> = address_fields
            .as_slice()
            .unwrap_or_default()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        let mut addr_vals = Object::new();
        for field in field_names {
            if let Some(value) = vals.get(field) {
                addr_vals.insert(field.to_string(), value.clone());
            }
        }
        if !addr_vals.is_empty() {
            // Python: `super().write(addr_vals)` -- the base implementation,
            // without the res.partner override
            recs.write(addr_vals).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_default_address_format(self)` (res_partner.py:1327).
    pub async fn _get_default_address_format(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::Value(v!("%(street)s\n%(street2)s\n%(city)s %(state_code)s %(zip)s\n%(country_name)s")))
    }
}

method! {
    /// `_get_address_format(self)` (res_partner.py:1330).
    pub async fn _get_address_format(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let address_format = recs.recs("country_id").await?.get("address_format").await?;
        if address_format.is_truthy() {
            return Ok(Ret::Value(address_format));
        }
        ret_value(recs.call("_get_default_address_format", &[], &Object::new()).await?, "_get_default_address_format")
            .map(Ret::Value)
    }
}

method! {
    /// `_prepare_display_address(self, without_name=False)` (res_partner.py:1333).
    pub async fn _prepare_display_address(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let without_name: bool = p.get("without_name", false)?;
        p.done()?;
        // get the information that will be injected into the display format
        // get the address format
        let address_format = ret_value(recs.call("_get_address_format", &[], &Object::new()).await?, "_get_address_format")?;
        let mut address_format = address_format.to_string();
        let state = recs.recs("state_id").await?;
        let country = recs.recs("country_id").await?;
        // Python: `defaultdict(str, {...})` -- every missing key is ""
        let mut args = Object::new();
        args.insert("state_code".to_string(), str_or_empty(state.get("code").await?));
        args.insert("state_name".to_string(), str_or_empty(state.get("name").await?));
        args.insert("country_code".to_string(), str_or_empty(country.get("code").await?));
        args.insert("country_name".to_string(), Value::from(country_name(recs).await?));
        args.insert(
            "parent_name".to_string(),
            str_or_empty(recs.get("commercial_company_name").await?),
        );
        let formatting_fields = ret_value(
            recs.call("_formatting_address_fields", &[], &Object::new()).await?,
            "_formatting_address_fields",
        )?;
        for field in formatting_fields.as_slice().unwrap_or_default() {
            let Some(field) = field.as_str() else { continue };
            args.insert(field.to_string(), str_or_empty(recs.get(field).await?));
        }
        if without_name {
            args.insert("parent_name".to_string(), v!(""));
        } else if !recs.recs("parent_id").await?.is_empty() {
            address_format = format!("%(parent_name)s\n{address_format}");
        }
        Ok(Ret::Value(v!([Value::from(address_format), Value::Object(args)])))
    }
}

/// Python `value or ''` for the string fields of the address.
pub(crate) fn str_or_empty(value: Value) -> Value {
    if value.is_truthy() { value } else { v!("") }
}

method! {
    /// `_display_address(self, without_name=False, separator='\n')`
    /// (res_partner.py:1352).
    ///
    /// The purpose of this function is to build and return an address formatted accordingly to the
    /// standards of the country where it belongs.
    ///
    /// :param without_name: if address contains name
    /// :returns: the address formatted in a display that fit its country habits (or the default ones
    ///     if not country is specified)
    /// :rtype: string
    pub async fn _display_address(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let without_name: bool = p.get("without_name", false)?;
        let separator: String = p.get("separator", "\n".to_string())?;
        p.done()?;
        let prepared = recs.call("_prepare_display_address", &[Value::from(without_name)], &Object::new()).await?;
        let Ret::Value(prepared) = prepared else {
            return Err(OdooError::internal("_prepare_display_address did not return a value"));
        };
        let parts = prepared
            .as_slice()
            .filter(|parts| parts.len() == 2)
            .ok_or_else(|| OdooError::internal("_prepare_display_address did not return a pair"))?;
        let address_format = parts[0].to_string();
        let args = parts[1].as_object().cloned().unwrap_or_default();
        let address = format_display_address(&address_format, &args);
        Ok(Ret::Value(Value::from(join_address_lines(&address, &separator))))
    }
}

/// `separator.join(val for line in address.splitlines() if (val := line.strip()))`.
pub(crate) fn join_address_lines(address: &str, separator: &str) -> String {
    address
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(separator)
}

/// The body of `_display_address` after `_prepare_display_address`:
/// `address_format % args` (a `defaultdict(str)`: missing keys are empty),
/// then `re.sub(r' {2,}', ' ', address)` -- remove extra spaces.
pub(crate) fn format_display_address(address_format: &str, args: &Object) -> String {
    static EXTRA_SPACES_RE: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r" {2,}").unwrap());
    let address = interpolate_address_format(address_format, args);
    EXTRA_SPACES_RE.replace_all(&address, " ").into_owned()
}

method! {
    /// `_display_address_depends(self)` (res_partner.py:1367): the field
    /// dependencies of method `_display_address()`.
    pub async fn _display_address_depends(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `self._formatting_address_fields() + ['country_id', 'parent_id', 'state_id']`
        let formatting_fields = ret_value(
            recs.call("_formatting_address_fields", &[], &Object::new()).await?,
            "_formatting_address_fields",
        )?;
        let mut fields = formatting_fields.as_slice().unwrap_or_default().to_vec();
        fields.push(v!("country_id"));
        fields.push(v!("parent_id"));
        fields.push(v!("state_id"));
        Ok(Ret::Value(Value::Array(fields)))
    }
}

method! {
    /// `get_import_templates(self)` (res_partner.py:1374).
    pub async fn get_import_templates(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::Value(v!([v!({
            "label": "Template for Contacts",
            "template": "/base/static/xls/contacts_import_template.xlsx",
        })])))
    }
}

method! {
    /// `_check_import_consistency(self, vals_list)` (res_partner.py:1381).
    ///
    /// The values created by an import are generated by a name search, field by field.
    /// As a result there is no check that the field values are consistent with each others.
    /// We check that if the state is given a value, it does belong to the given country, or we remove it.
    ///
    /// Deviation: Python fixes the list of dicts in place; the calling
    /// convention cannot mutate the caller's values, so the cleaned list is
    /// *returned* and `create` uses it (see the status file).
    pub async fn _check_import_consistency(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list_values: Vec<Value> = p.get("vals_list", Vec::new())?;
        p.done()?;
        let mut vals_list: Vec<Object> = vals_list_values
            .into_iter()
            .map(|vals| vals.as_object().cloned().unwrap_or_default())
            .collect();
        let states = recs.model("res.country.state");
        // `{vals['state_id'] for vals in vals_list if vals.get('state_id')}`
        let mut state_ids: Vec<Value> = Vec::new();
        for vals in &vals_list {
            if let Some(state_id) = vals.get("state_id").filter(|value| value.is_truthy()) {
                if !state_ids.contains(state_id) {
                    state_ids.push(state_id.clone());
                }
            }
        }
        let state_to_country = states
            .search_read(
                Some(&v!([v!(["id", "in", Value::Array(state_ids.clone())])])),
                Some(vec!["country_id".to_string()]),
                0,
                None,
                None,
                Object::new(),
            )
            .await?;
        for vals in &mut vals_list {
            let Some(state_id) = vals.get("state_id").filter(|value| value.is_truthy()) else {
                continue;
            };
            // `next(c['country_id'][0] for c in state_to_country if c['id'] == vals.get('state_id'))`
            let country_id = find_state_country(&state_to_country, state_id)?
                .ok_or_else(|| OdooError::internal("iterator exhausted: no country for the imported state"))?;
            let state = states.browse(vec![Id::from_value(state_id)?]);
            let state_country = state.recs("country_id").await?;
            if state_country.id()?.as_i64() != Some(country_id) {
                let state_domain = v!([
                    v!(["code", "=", state.get("code").await?]),
                    v!(["country_id", "=", country_id]),
                ]);
                let state = states.search(&state_domain, 0, Some(1), None).await?;
                // `vals['state_id'] = state.id  # replace state or remove it if not found`
                vals.insert(
                    "state_id".to_string(),
                    if state.is_empty() { Value::Null } else { state.id()?.to_value() },
                );
            }
        }
        Ok(Ret::Value(Value::from_vec(vals_list.into_iter().map(Value::Object))))
    }
}

/// `c['country_id'][0]` for the read row whose `id` matches `state_id`
/// (`None` when Python's generator would raise `StopIteration`).
fn find_state_country(state_to_country: &Value, state_id: &Value) -> OdooResult<Option<i64>> {
    for row in state_to_country.as_slice().unwrap_or_default() {
        let Some(row_object) = row.as_object() else { continue };
        if row_object.get("id").map(|id| id.py_eq(state_id)) == Some(true) {
            let country = row_object.get("country_id").ok_or_else(|| {
                OdooError::internal("search_read row of res.country.state has no country_id")
            })?;
            let first = country
                .as_slice()
                .and_then(|parts| parts.first())
                .and_then(Value::as_i64)
                .ok_or_else(|| OdooError::internal("country_id of res.country.state is not a (id, name) pair"))?;
            return Ok(Some(first));
        }
    }
    Ok(None)
}
