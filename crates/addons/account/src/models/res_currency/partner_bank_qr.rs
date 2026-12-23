//! The QR-code hooks of `ResPartnerBank`
//! (`odoo/addons/account/models/res_partner_bank.py` lines 185-324, unit
//! account-mdl-res_currency): `_build_qr_code_vals`, the public
//! `build_qr_code_url/base64/value` and the generation hooks the
//! localization modules override.
//!
//! The vals dict Python passes around (`{'qr_method', 'amount', 'currency',
//! 'debtor_partner', 'free_communication', 'structured_communication'}`)
//! cannot carry recordsets in the port's `Value` (contract Â§14): the currency
//! and the debtor partner travel as ids, like any dynamic-call argument, and
//! the hooks browse them back on their comodel.
//!
//! `_get_qr_code_url` renders the report URL with
//! `werkzeug.urls.url_encode(params)`; the port implements the same
//! form-encoding for the flat string parameters of the hooks
//! (`quote_plus`-shaped, see the status file, Deviations).

use odoo::prelude::*;

use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_orm::records::Records;

use super::super::shared::{ids_of_value, ret_value};

/// The ids of a value argument browsed on a comodel (`currency` /
/// `debtor_partner` of the QR vals).
fn browsed(recs: &Records, value: &Value, comodel: &str) -> Records {
    recs.env().model(comodel).browse(ids_of_value(value))
}

/// `werkzeug.urls.url_encode(params)` for the flat string parameters of the
/// QR hooks: `key=value&...` with the values `quote_plus`-encoded (letters,
/// digits and `_.-*~` safe, spaces as `+`).
fn url_encode(params: &Object) -> String {
    params
        .iter()
        .map(|(key, value)| format!("{}={}", quote_plus(key), quote_plus(&value.to_string())))
        .collect::<Vec<_>>()
        .join("&")
}

/// `urllib.parse.quote_plus`: percent-encode everything but the safe bytes,
/// spaces as `+`.
fn quote_plus(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'-' | b'*' | b'~' => {
                out.push(byte as char)
            }
            b' ' => out.push('+'),
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

method! {
    /// `_build_qr_code_vals(self, amount, free_communication,
    /// structured_communication, currency, debtor_partner, qr_method=None,
    /// silent_errors=True)` (res_partner_bank.py:185): the QR-code vals
    /// needed to generate the QR-code report link to pay this account with
    /// the given parameters, or None if no QR-code could be generated.
    ///
    /// :param amount: The amount to be paid
    /// :param free_communication: Free communication to add to the payment when generating one with the QR-code
    /// :param structured_communication: Structured communication to add to the payment when generating one with the QR-code
    /// :param currency: The currency in which amount is expressed
    /// :param debtor_partner: The partner to which this QR-code is aimed (so the one who will have to pay)
    /// :param qr_method: The QR generation method to be used to make the QR-code. If None, the first one giving a result will be used.
    /// :param silent_errors: If true, forbids errors to be raised if some tested QR-code format can't be generated because of incorrect data.
    pub async fn _build_qr_code_vals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let amount: Value = p.get("amount", Value::Bool(false))?;
        let free_communication: Value = p.get("free_communication", Value::Bool(false))?;
        let structured_communication: Value = p.get("structured_communication", Value::Bool(false))?;
        let currency_value: Value = p.get("currency", Value::Bool(false))?;
        let debtor_value: Value = p.get("debtor_partner", Value::Bool(false))?;
        let qr_method: Option<String> = p.opt("qr_method")?;
        let silent_errors: bool = p.get("silent_errors", true)?;
        p.done()?;
        if recs.is_empty() {
            return Ok(Ret::None);
        }
        recs.ensure_one()?;
        let currency = browsed(recs, &currency_value, "res.currency");
        if currency.is_empty() {
            return Err(OdooError::user(
                "Currency must always be provided in order to generate a QR-code",
            ));
        }
        let currency_ids = super::super::shared::rec_ids_value(&currency)?;
        let debtor_partner = browsed(recs, &debtor_value, "res.partner");
        let debtor_ids = super::super::shared::rec_ids_value(&debtor_partner)?;

        let available = ret_value(
            recs.call("get_available_qr_methods_in_sequence", &[], &Object::new()).await?,
            "get_available_qr_methods_in_sequence",
        )?;
        let available_pairs: Vec<(String, String)> = available
            .as_slice()
            .map(|items| {
                items
                    .iter()
                    .map(|pair| {
                        let parts = pair.as_slice().unwrap_or(&[]);
                        (
                            parts.first().map(Value::to_string).unwrap_or_default(),
                            parts.get(1).map(Value::to_string).unwrap_or_default(),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        // `candidate_methods = qr_method and [(qr_method, dict(available_qr_methods)[qr_method])] or available_qr_methods`
        let candidate_methods: Vec<(String, String)> = match &qr_method {
            Some(method) => {
                match available_pairs.iter().find(|(code, _name)| code == method) {
                    Some(pair) => vec![pair.clone()],
                    // Python raises KeyError on a missing method
                    None => {
                        return Err(OdooError::internal(format!(
                            "KeyError: the QR-code method {method:?} is not available"
                        )))
                    }
                }
            }
            None => available_pairs,
        };
        for (candidate_method, candidate_name) in candidate_methods {
            // `_get_error_messages_for_qr` answers the message or None; the
            // port's dynamic-call `None` reads as the falsy False
            let error_answer = ret_value(
                recs.call("_get_error_messages_for_qr", &[v!(candidate_method.clone()), debtor_ids.clone(), currency_ids.clone()], &Object::new())
                    .await?,
                "_get_error_messages_for_qr",
            )?;
            let mut error_message: Option<String> = error_answer.as_str().map(str::to_string);
            if error_message.is_none() {
                let check_answer = ret_value(
                    recs.call(
                        "_check_for_qr_code_errors",
                        &[
                            v!(candidate_method.clone()),
                            amount.clone(),
                            currency_ids.clone(),
                            debtor_ids.clone(),
                            free_communication.clone(),
                            structured_communication.clone(),
                        ],
                        &Object::new(),
                    )
                    .await?,
                    "_check_for_qr_code_errors",
                )?;
                error_message = check_answer.as_str().map(str::to_string);
                if error_message.is_none() {
                    return Ok(Ret::Value(v!({
                        "qr_method": candidate_method,
                        "amount": amount,
                        "currency": currency_ids,
                        "debtor_partner": debtor_ids,
                        "free_communication": free_communication,
                        "structured_communication": structured_communication,
                    })));
                }
            }
            if !silent_errors {
                let Some(error_message) = error_message else {
                    // Python: `... + error_message` with None is a TypeError
                    return Err(OdooError::internal(
                        "TypeError: cannot concatenate a missing error message",
                    ));
                };
                return Err(OdooError::user(format!(
                    "The following error prevented '{candidate_name}' QR-code to be generated though it was detected as eligible: {error_message}"
                )));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `build_qr_code_url(self, amount, free_communication,
    /// structured_communication, currency, debtor_partner, qr_method=None,
    /// silent_errors=True)` (res_partner_bank.py:226).
    pub async fn build_qr_code_url(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let vals = build_vals(recs, args, kwargs).await?;
        let Some(vals) = vals else { return Ok(Ret::None) };
        // `return self._get_qr_code_url(**vals)`
        recs.call("_get_qr_code_url", &[], &vals).await
    }
}

method! {
    /// `build_qr_code_base64(self, amount, free_communication,
    /// structured_communication, currency, debtor_partner, qr_method=None,
    /// silent_errors=True)` (res_partner_bank.py:232).
    pub async fn build_qr_code_base64(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let vals = build_vals(recs, args, kwargs).await?;
        let Some(vals) = vals else { return Ok(Ret::None) };
        // `return self._get_qr_code_base64(**vals)`
        recs.call("_get_qr_code_base64", &[], &vals).await
    }
}

method! {
    /// `build_qr_code_value(self, amount, free_communication,
    /// structured_communication, currency, debtor_partner, qr_method=None,
    /// silent_errors=True)` (res_partner_bank.py:238).
    pub async fn build_qr_code_value(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let vals = build_vals(recs, args, kwargs).await?;
        let Some(vals) = vals else { return Ok(Ret::None) };
        // `params = vals and self._get_qr_code_generation_params(**vals)`
        let params = ret_value(
            recs.call("_get_qr_code_generation_params", &[], &vals).await?,
            "_get_qr_code_generation_params",
        )?;
        // `return params.get('value') if params else None`
        if params.is_truthy() {
            Ok(Ret::Value(params.get("value").cloned().unwrap_or(Value::Bool(false))))
        } else {
            Ok(Ret::None)
        }
    }
}

/// `vals = self._build_qr_code_vals(...)` for the three public builders.
async fn build_vals(recs: &Records, args: &[Value], kwargs: &Object) -> OdooResult<Option<Object>> {
    match recs.call("_build_qr_code_vals", args, kwargs).await? {
        Ret::Value(value) => match value.as_object() {
            Some(object) => Ok(Some(object.clone())),
            None => Ok(None),
        },
        Ret::None => Ok(None),
        Ret::Records(_) => Err(OdooError::internal("_build_qr_code_vals did not return a dict")),
    }
}

method! {
    /// `_get_qr_vals(self, qr_method, amount, currency, debtor_partner,
    /// free_communication, structured_communication)` (res_partner_bank.py:243):
    /// the base mixin carries no QR values.
    pub async fn _get_qr_vals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        Ok(Ret::None)
    }
}

method! {
    /// `_get_qr_code_generation_params(self, qr_method, amount, currency,
    /// debtor_partner, free_communication, structured_communication)`
    /// (res_partner_bank.py:246): the base mixin cannot generate a QR-code.
    pub async fn _get_qr_code_generation_params(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        // Python: `raise NotImplementedError()`
        Err(OdooError::internal("NotImplementedError"))
    }
}

method! {
    /// `_get_qr_code_url(self, qr_method, amount, currency, debtor_partner,
    /// free_communication, structured_communication)` (res_partner_bank.py:249):
    /// the report URL of the QR-code, or None.
    ///
    /// Hook for extension, to support the different QR generation methods.
    /// This function uses the provided qr_method to try generation a QR-code
    /// for the given data. It it succeeds, it returns the report URL to make
    /// this QR-code; else None.
    pub async fn _get_qr_code_url(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = Params::new(args, kwargs);
        // `params = self._get_qr_code_generation_params(qr_method, amount, ...)`
        let params = ret_value(
            recs.call("_get_qr_code_generation_params", &[], kwargs).await?,
            "_get_qr_code_generation_params",
        )?;
        // `return '/report/barcode/?' + werkzeug.urls.url_encode(params) if params else None`
        if params.is_truthy() {
            let Some(object) = params.as_object() else {
                return Err(OdooError::internal("_get_qr_code_generation_params did not return a dict"));
            };
            Ok(Ret::Value(Value::from(format!("/report/barcode/?{}", url_encode(object)))))
        } else {
            Ok(Ret::None)
        }
    }
}

method! {
    /// `_get_qr_code_base64(self, qr_method, amount, currency, debtor_partner,
    /// free_communication, structured_communication)` (res_partner_bank.py:265):
    /// the QR code in base64 url, or None.
    ///
    /// Hook for extension, to support the different QR generation methods.
    /// This function uses the provided qr_method to try generation a QR-code
    /// for the given data. It it succeeds, it returns QR code in base64 url;
    /// else None.
    pub async fn _get_qr_code_base64(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = Params::new(args, kwargs);
        // `params = self._get_qr_code_generation_params(qr_method, amount, ...)`
        let params = ret_value(
            recs.call("_get_qr_code_generation_params", &[], kwargs).await?,
            "_get_qr_code_generation_params",
        )?;
        if params.is_truthy() {
            // `barcode = self.env['ir.actions.report'].barcode(**params)`
            let params_object = params
                .as_object()
                .cloned()
                .ok_or_else(|| OdooError::internal("_get_qr_code_generation_params did not return a dict"))?;
            let barcode = match recs.model("ir.actions.report").call("barcode", &[], &params_object).await {
                Ok(ret) => ret_value(ret, "ir.actions.report.barcode")?,
                Err(err) => {
                    // `except (ValueError, AttributeError): raise
                    //  werkzeug.exceptions.HTTPException(description='Cannot convert into barcode.')`
                    if err.is_user_error() {
                        return Err(OdooError::internal("Cannot convert into barcode."));
                    }
                    return Err(err);
                }
            };
            // `return image_data_uri(barcode)`
            let Some(bytes) = barcode.as_binary() else {
                return Err(OdooError::internal("Cannot convert into barcode."));
            };
            Ok(Ret::Value(Value::from(odoo_tools::image::image_data_uri(bytes))))
        } else {
            Ok(Ret::None)
        }
    }
}

method! {
    /// `_get_available_qr_methods(self)` (res_partner_bank.py:287),
    /// `@api.model`: the QR-code generation methods that are available on
    /// this db, in the form of a list of (code, name, sequence) elements,
    /// where 'code' is a unique string identifier, 'name' the name to display
    /// to the user to designate the method, and 'sequence' is a positive
    /// integer indicating the order in which those mehtods need to be
    /// checked, to avoid shadowing between them (lower sequence means more
    /// prioritary).
    pub async fn _get_available_qr_methods(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        Ok(Ret::Value(v!([])))
    }
}

method! {
    /// `get_available_qr_methods_in_sequence(self)` (res_partner_bank.py:298),
    /// `@api.model`: same as `_get_available_qr_methods` but without
    /// returning the sequence, and using it directly to order the returned
    /// list.
    pub async fn get_available_qr_methods_in_sequence(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let all_available = ret_value(
            recs.call("_get_available_qr_methods", &[], &Object::new()).await?,
            "_get_available_qr_methods",
        )?;
        let mut triples: Vec<(String, String, i64)> = all_available
            .as_slice()
            .map(|items| {
                items
                    .iter()
                    .map(|triple| {
                        let parts = triple.as_slice().unwrap_or(&[]);
                        (
                            parts.first().map(Value::to_string).unwrap_or_default(),
                            parts.get(1).map(Value::to_string).unwrap_or_default(),
                            parts.get(2).and_then(Value::as_i64).unwrap_or_default(),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        // `all_available.sort(key=lambda x: x[2])` â€” a stable sort, as Python
        triples.sort_by_key(|(_code, _name, sequence)| *sequence);
        Ok(Ret::Value(Value::from_vec(
            triples.into_iter().map(|(code, name, _sequence)| v!([code, name])).collect::<Vec<_>>(),
        )))
    }
}

method! {
    /// `_get_error_messages_for_qr(self, qr_method, debtor_partner, currency)`
    /// (res_partner_bank.py:306): tells whether or not the criteria to apply
    /// QR-generation method qr_method are met for a payment on this account,
    /// in the given currency, by debtor_partner. This does not impeach
    /// generation errors, it only checks that this type of QR-code *should
    /// be* possible to generate. If not, returns an adequate error message to
    /// be displayed to the user if need be. Consistency of the required field
    /// needs then to be checked by _check_for_qr_code_errors().
    /// :returns:  None if the qr method is eligible, or the error message
    pub async fn _get_error_messages_for_qr(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        Ok(Ret::None)
    }
}

method! {
    /// `_check_for_qr_code_errors(self, qr_method, amount, currency,
    /// debtor_partner, free_communication, structured_communication)`
    /// (res_partner_bank.py:317): checks the data before generating a
    /// QR-code for the specified qr_method (this method must have been
    /// checked for eligbility by _get_error_messages_for_qr() first).
    ///
    /// Returns None if no error was found, or a string describing the first
    /// error encountered so that it can be reported to the user.
    pub async fn _check_for_qr_code_errors(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    use odoo_orm::model_class::{MethodChain, ModelClass};
    use odoo_orm::registry::Registry;

    #[test]
    fn test_url_encode_is_werkzeug_url_encode() {
        let mut params = Object::new();
        params.insert("qr_method".to_string(), v!("sct"));
        params.insert("amount".to_string(), v!(42));
        params.insert("communication".to_string(), v!("a b&c/d"));
        assert_eq!(
            url_encode(&params),
            "qr_method=sct&amount=42&communication=a+b%26c%2Fd",
        );
        // the safe characters stay
        let mut params = Object::new();
        params.insert("x".to_string(), v!("a.b-c*d~e"));
        assert_eq!(url_encode(&params), "x=a.b-c*d~e");
    }

    #[tokio::test]
    async fn test_get_available_qr_methods_in_sequence_sorts_by_sequence() {
        let mut registry = Registry::init("test_db", Vec::new());
        let mut class = ModelClass::new("res.partner.bank", ModelMeta::new("res.partner.bank"));
        class.fields.insert("id".into(), FieldDef::id());
        let mut chains: std::collections::HashMap<String, Vec<Method>> = std::collections::HashMap::new();
        for method in odoo_orm::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for method in super::super::ResPartnerBank.methods() {
            chains.entry(method.name.to_string()).or_default().insert(0, method);
        }
        // a `_get_available_qr_methods` standing for a localization's, more
        // derived than the unit's empty base
        chains
            .entry("_get_available_qr_methods".to_string())
            .or_default()
            .insert(0, Method::new("_get_available_qr_methods", fake_available_methods));
        class.methods = chains
            .into_iter()
            .map(|(name, methods)| (name, Arc::new(MethodChain::from_methods(methods))))
            .collect();
        registry.set_model("res.partner.bank", Arc::new(class));
        let env = odoo_orm::environments::Environment::detached(Arc::new(registry));
        let class = env.registry().models.get("res.partner.bank").unwrap().clone();
        let recs = Records::new(env, class, ());
        let pairs = match recs.call("get_available_qr_methods_in_sequence", &[], &Object::new()).await.unwrap() {
            Ret::Value(value) => value,
            _ => panic!("expected a value"),
        };
        // sorted by the sequence, each pair (code, name) kept
        assert_eq!(pairs, v!([v!(["zed", "Zengin"]), v!(["abs", "ABS QR"])]));
    }

    // The fake `_get_available_qr_methods`: two methods out of order.
    method! {
        async fn fake_available_methods(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Ok(Ret::Value(v!([v!(["abs", "ABS QR", 2]), v!(["zed", "Zengin", 1])])))
        }
    }

    #[tokio::test]
    async fn test_build_qr_code_vals_needs_a_currency_and_an_empty_recordset() {
        let mut registry = Registry::init("test_db", Vec::new());
        let mut class = ModelClass::new("res.partner.bank", ModelMeta::new("res.partner.bank"));
        class.fields.insert("id".into(), FieldDef::id());
        let mut chains: std::collections::HashMap<String, Vec<Method>> = std::collections::HashMap::new();
        for method in odoo_orm::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for method in super::super::ResPartnerBank.methods() {
            chains.entry(method.name.to_string()).or_default().insert(0, method);
        }
        class.methods = chains
            .into_iter()
            .map(|(name, methods)| (name, Arc::new(MethodChain::from_methods(methods))))
            .collect();
        registry.set_model("res.partner.bank", Arc::new(class));
        // `_build_qr_code_vals` browses the currency and debtor partner
        let mut currency = ModelClass::new("res.currency", ModelMeta::new("res.currency"));
        currency.fields.insert("id".into(), FieldDef::id());
        registry.set_model("res.currency", Arc::new(currency));
        let mut partner = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        partner.fields.insert("id".into(), FieldDef::id());
        registry.set_model("res.partner", Arc::new(partner));
        let env = odoo_orm::environments::Environment::detached(Arc::new(registry));
        let class = env.registry().models.get("res.partner.bank").unwrap().clone();
        let empty = Records::new(env.clone(), class.clone(), ());
        // `if not self: return None`
        assert!(matches!(
            empty.call("_build_qr_code_vals", &[], &vals! {"currency": v!(1), "debtor_partner": v!(1)}).await.unwrap(),
            Ret::None
        ));
        // a currency is mandatory
        let recs = Records::new(env, class, vec![odoo_orm::identifiers::Id::Db(1)]);
        let err = recs
            .call("_build_qr_code_vals", &[], &vals! {"currency": Value::Bool(false), "debtor_partner": v!(1)})
            .await
            .unwrap_err();
        assert!(
            err.to_string().contains("Currency must always be provided in order to generate a QR-code"),
            "{err}",
        );
    }

    #[tokio::test]
    async fn test_build_qr_code_url_without_methods_is_none() {
        let mut registry = Registry::init("test_db", Vec::new());
        let mut class = ModelClass::new("res.partner.bank", ModelMeta::new("res.partner.bank"));
        class.fields.insert("id".into(), FieldDef::id());
        let mut chains: std::collections::HashMap<String, Vec<Method>> = std::collections::HashMap::new();
        for method in odoo_orm::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for method in super::super::ResPartnerBank.methods() {
            chains.entry(method.name.to_string()).or_default().insert(0, method);
        }
        class.methods = chains
            .into_iter()
            .map(|(name, methods)| (name, Arc::new(MethodChain::from_methods(methods))))
            .collect();
        registry.set_model("res.partner.bank", Arc::new(class));
        let mut currency = ModelClass::new("res.currency", ModelMeta::new("res.currency"));
        currency.fields.insert("id".into(), FieldDef::id());
        let mut chains_currency: std::collections::HashMap<String, Vec<Method>> = std::collections::HashMap::new();
        for method in odoo_orm::models::base_model_methods() {
            chains_currency.entry(method.name.to_string()).or_default().push(method);
        }
        currency.methods = chains_currency
            .into_iter()
            .map(|(name, methods)| (name, Arc::new(MethodChain::from_methods(methods))))
            .collect();
        registry.set_model("res.currency", Arc::new(currency));
        let mut partner = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        partner.fields.insert("id".into(), FieldDef::id());
        registry.set_model("res.partner", Arc::new(partner));
        let env = odoo_orm::environments::Environment::detached(Arc::new(registry));
        let class = env.registry().models.get("res.partner.bank").unwrap().clone();
        let recs = Records::new(env, class, vec![odoo_orm::identifiers::Id::Db(1)]);
        // no QR method available (the base `_get_available_qr_methods` is
        // empty): no vals, no URL
        assert!(matches!(
            recs.call(
                "build_qr_code_url",
                &[],
                &vals! {
                    "amount": v!(100.0),
                    "free_communication": v!(""),
                    "structured_communication": v!(""),
                    "currency": v!(1),
                    "debtor_partner": v!(1),
                }
            )
            .await
            .unwrap(),
            Ret::None
        ));
    }
}
