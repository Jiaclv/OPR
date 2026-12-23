//! Port of `odoo/addons/iap/tools/iap_tools.py` (unit iap-tls-iap_tools):
//! the helpers the IAP-consuming addons use to talk to the IAP server —
//! email preparation for domain searches, the endpoint resolution and the
//! JSON-RPC call.
//!
//! The Python exceptions (`InsufficientCreditError`, `IAPServerError`, and
//! the `requests.RequestException` failures `iap_jsonrpc` lets through) have
//! no variants in the port's `OdooError` enum and the Python callers catch
//! them by type (`except InsufficientCreditError`, `except RequestException`):
//! they are carried by the local [`IapError`] enum ([`From<IapError> for
//! OdooError`] converts it for callers in `OdooResult` contexts).
//!
//! `requests` becomes `reqwest` (rustls): the network functions are `async`
//! (see the status file). The tests never touch the network: the
//! current-test guard, the payload construction, the error classification
//! and the endpoint resolution are exercised without one.

use std::collections::HashSet;
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use odoo::prelude::*;
use odoo_orm::environments::Environment;
use odoo_orm::method::Ret;
use odoo_tools::mail::email_normalize;

/// `DEFAULT_ENDPOINT` (iap_tools.py:14).
pub const DEFAULT_ENDPOINT: &str = "https://iap.odoo.com";

/// `odoo.modules.module.current_test`: the global the test framework flips
/// while tests run (`iap_jsonrpc` refuses to reach the IAP server when it is
/// set). The port has no `odoo::modules` crate yet, so the flag lives here
/// until the integrator moves it to the module machinery (see the status
/// file, "For the integrator").
pub static CURRENT_TEST: AtomicBool = AtomicBool::new(false);

/// `modules.module.current_test` (its truthiness: Python stores the test
/// name, the port only needs the flag).
pub fn current_test() -> bool {
    CURRENT_TEST.load(Ordering::Relaxed)
}

// --------------------------------------------------------------------------
// Tools globals
// --------------------------------------------------------------------------

/// `_MAIL_PROVIDERS` (iap_tools.py:21-48): the generic email providers and
/// the frequent typos, kept verbatim — including the entries with a trailing
/// space, which are distinct members of the Python set.
static _MAIL_PROVIDERS: &[&str] = &[
    "gmail.com", "hotmail.com", "yahoo.com", "qq.com", "outlook.com", "163.com", "yahoo.fr", "live.com", "hotmail.fr",
    "icloud.com", "126.com", "me.com", "free.fr", "ymail.com", "msn.com", "mail.com", "orange.fr", "aol.com",
    "wanadoo.fr", "live.fr", "mail.ru", "yahoo.co.in", "rediffmail.com", "hku.hk", "googlemail.com", "gmx.de",
    "sina.com", "skynet.be", "laposte.net", "yahoo.co.uk", "yahoo.co.id", "web.de", "gmail.com ", "outlook.fr",
    "telenet.be", "yahoo.es", "naver.com", "hotmail.co.uk", "gmai.com", "foxmail.com", "hku.hku", "bluewin.ch",
    "sfr.fr", "libero.it", "mac.com", "rocketmail.com", "protonmail.com", "gmx.com", "gamil.com", "hotmail.es",
    "gmx.net", "comcast.net", "yahoo.com.mx", "linkedin.com", "yahoo.com.br", "yahoo.in", "yahoo.ca", "t-online.de",
    "139.com", "yandex.ru", "yahoo.com.hk", "yahoo.de", "yeah.net", "yandex.com", "nwytg.net", "neuf.fr",
    "yahoo.com.ar", "outlook.es", "abv.bg", "aliyun.com", "yahoo.com.tw", "ukr.net", "live.nl", "wp.pl", "hotmail.it",
    "live.com.mx", "zoho.com", "live.co.uk", "sohu.com", "twoomail.com", "yahoo.com.sg", "yahoo.com.vn",
    "windowslive.com", "gmail", "vols.utk.edu", "email.com", "tiscali.it", "yahoo.it", "gmx.ch", "trbvm.com",
    "nwytg.com", "mvrht.com", "nyit.edu", "o2.pl", "live.cn", "gmial.com", "seznam.cz", "live.be", "videotron.ca",
    "gmil.com", "live.ca", "hotmail.de", "sbcglobal.net", "connect.hku.hk", "yahoo.com.au", "att.net", "live.in",
    "btinternet.com", "gmx.fr", "voila.fr", "shaw.ca", "prodigy.net.mx", "vip.qq.com", "yahoo.com.ph", "bigpond.com",
    "7thcomputing.com", "freenet.de", "alice.it", "esi.dz", "bk.ru", "mail.odoo.com", "gmail.con", "fiu.edu",
    "gmal.com", "useemlikefun.com", "google.com", "trbvn.com", "yopmail.com", "ya.ru", "hotmail.co.th", "arcor.de",
    "hotmail.ca", "21cn.com", "live.de", "outlook.de", "gmailcom", "unal.edu.co", "tom.com", "yahoo.gr", "gmx.at",
    "inbox.lv", "ziggo.nl", "xs4all.nl", "sapo.pt", "live.com.au", "nate.com", "online.de", "sina.cn", "gmail.co",
    "rogers.com", "mailinator.com", "cox.net", "hotmail.be", "verizon.net", "yahoo.co.jp", "usa.com",
    "consultant.com", "hotmai.com", "189.cn", "sky.com", "eezee-it.com", "opayq.com", "maildrop.cc", "home.nl",
    "virgilio.it", "outlook.be", "hanmail.net", "uol.com.br", "hec.ca", "terra.com.br", "inbox.ru", "tin.it",
    "list.ru", "hotmail.com ", "safecoms.com", "smile.fr", "sprintit.fi", "uniminuto.edu.co", "bol.com.br",
    "bellsouth.net", "nirmauni.ac.in", "ldc.edu.in", "ig.com.br", "engineer.com", "scarlet.be", "inbox.com",
    "gmaill.com", "freemail.hu", "live.it", "blackwaretech.com", "byom.de", "dispostable.com", "dayrep.com",
    "aim.com", "prixgen.com", "gmail.om", "asterisk-tech.mn", "in.com", "aliceadsl.fr", "lycos.com", "topnet.tn",
    "teleworm.us", "kedgebs.com", "supinfo.com", "posteo.de", "yahoo.com ", "op.pl", "gmail.fr", "grr.la", "oci.fr",
    "aselcis.com", "optusnet.com.au", "mailcatch.com", "rambler.ru", "protonmail.ch", "prisme.ch", "bbox.fr",
    "orbitalu.com", "netcourrier.com", "iinet.net.au", "cegetel.net", "proton.me", "dbmail.com", "club-internet.fr",
    "outlook.jp", "eim.ae", "pm.me", "ik.me", "etik.com", "ikmail.com",
    // Dummy entries
    "example.com",
];

/// `_MAIL_DOMAIN_BLACKLIST = _MAIL_PROVIDERS | {'odoo.com'}` (iap_tools.py:49).
static _MAIL_DOMAIN_BLACKLIST: OnceLock<HashSet<&'static str>> = OnceLock::new();

fn mail_domain_blacklist() -> &'static HashSet<&'static str> {
    _MAIL_DOMAIN_BLACKLIST.get_or_init(|| _MAIL_PROVIDERS.iter().copied().chain(["odoo.com"]).collect())
}

/// `_STATES_FILTER_COUNTRIES_WHITELIST` (iap_tools.py:53-55): the country
/// codes for which we should offer state filtering when mining new leads.
/// See `crm.iap.lead.mining.request#_compute_available_state_ids()` or
/// task-2471703 for more details.
pub const _STATES_FILTER_COUNTRIES_WHITELIST: [&str; 10] =
    ["AR", "AU", "BR", "CA", "IN", "MY", "MX", "NZ", "AE", "US"];

// --------------------------------------------------------------------------
// Tools
// --------------------------------------------------------------------------

/// `mail_prepare_for_domain_search(email, min_email_length=0)`
/// (iap_tools.py:62): return an email address to use for a domain-based
/// search. For generic email providers like gmail (see
/// `_MAIL_DOMAIN_BLACKLIST`) we consider each email as being independant
/// (and return the whole email). Otherwise we return only the right-part of
/// the email (aka "mydomain.com" if email is "Raoul Lachignole"
/// `<raoul@mydomain.com>`).
///
/// :param min_email_length: skip if email has not the sufficient minimal
///   length, indicating a probably fake / wrong value (skip if 0);
///
/// The Python returns `False` where the port returns `None`.
pub fn mail_prepare_for_domain_search(email: &str, min_email_length: usize) -> Option<String> {
    if email.is_empty() {
        return None;
    }
    let email_tocheck = email_normalize(email, false).unwrap_or_else(|| email.to_lowercase());

    if !email_tocheck.is_empty() && min_email_length > 0 && email_tocheck.chars().count() < min_email_length {
        return None;
    }

    match email_tocheck.rsplit_once('@') {
        // `parts = email_tocheck.rsplit('@', maxsplit=1)`; `len(parts) == 1`
        None => Some(email_tocheck),
        Some((_, email_domain)) => {
            if !mail_domain_blacklist().contains(email_domain) {
                Some(format!("@{email_domain}"))
            } else {
                Some(email_tocheck)
            }
        }
    }
}

/// `iap_get_endpoint(env)` (iap_tools.py:90): the IAP endpoint configured on
/// the database, `DEFAULT_ENDPOINT` when not set (the Python `or` also falls
/// back on the default for a falsy value).
pub async fn iap_get_endpoint(env: &Environment) -> OdooResult<String> {
    let parameter = env.try_model("ir.config_parameter")?;
    let result = parameter.sudo(true).call("get_str", &[v!("iap.endpoint")], &Object::new()).await?;
    Ok(match result {
        Ret::Value(value) => value.as_str().filter(|url| !url.is_empty()).map(str::to_string),
        _ => None,
    }
    .unwrap_or_else(|| DEFAULT_ENDPOINT.to_string()))
}

/// `InsufficientCreditError` (iap_tools.py:95): the IAP account has not
/// enough credits for the call.
#[derive(Debug, Clone, PartialEq)]
pub struct InsufficientCreditError {
    /// `response['error']['data'].get('message')` (`None` when the server
    /// sent no message, like the Python exception argument).
    pub message: Option<String>,
    /// `credit_error.data`: the `data` of the JSON-RPC error.
    pub data: Value,
}

impl fmt::Display for InsufficientCreditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.message {
            Some(message) => f.write_str(message),
            None => f.write_str("None"),
        }
    }
}

/// `IAPServerError` (iap_tools.py:99): an error occurred on the IAP server.
/// It extends `requests.HTTPError` in Python — as it is a subclass of
/// `RequestException`, it makes error handling on the caller side easier;
/// [`IapError::is_request_exception`] keeps that classification.
#[derive(Debug, Clone, PartialEq)]
pub struct IapServerError(pub String);

impl fmt::Display for IapServerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The exceptions `iap_jsonrpc` raises, as one enum: the port's `OdooError`
/// has no variant for the IAP exceptions, and the Python callers catch them
/// by type — `except InsufficientCreditError` (never wrapped by
/// `raise_user_error`) and `except RequestException` (which covers
/// `IAPServerError` and the other request failures).
#[derive(Debug, Clone, PartialEq)]
pub enum IapError {
    /// `InsufficientCreditError`.
    InsufficientCredit(InsufficientCreditError),
    /// `IAPServerError` (a subclass of `requests.HTTPError`).
    IapServer(IapServerError),
    /// Any other `requests.RequestException` (timeout, connection error,
    /// undecodable response...), and the errors raised while reading the
    /// JSON-RPC response (the Python `KeyError`/`AttributeError`/`TypeError`
    /// of the response handling).
    Request(OdooError),
    /// The generic `UserError` of `raise_user_error=True`.
    User(OdooError),
}

impl IapError {
    /// `except RequestException`: `IAPServerError` and the other request
    /// failures share `requests.RequestException` in Python.
    pub fn is_request_exception(&self) -> bool {
        matches!(self, IapError::IapServer(_) | IapError::Request(_))
    }

    /// `except InsufficientCreditError`.
    pub fn is_insufficient_credit(&self) -> bool {
        matches!(self, IapError::InsufficientCredit(_))
    }
}

impl fmt::Display for IapError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IapError::InsufficientCredit(error) => write!(f, "{error}"),
            IapError::IapServer(error) => write!(f, "{error}"),
            IapError::Request(error) | IapError::User(error) => write!(f, "{error}"),
        }
    }
}

impl From<IapError> for OdooError {
    fn from(error: IapError) -> OdooError {
        match error {
            IapError::InsufficientCredit(error) => {
                OdooError::user(error.message.unwrap_or_else(|| "InsufficientCreditError".to_string()))
            }
            IapError::IapServer(error) => OdooError::internal(error.0),
            IapError::Request(error) | IapError::User(error) => error,
        }
    }
}

/// `iap_jsonrpc(url, method='call', params=None, timeout=15,
/// raise_user_error=False)` (iap_tools.py:104).
///
/// Calls the provided JSON-RPC endpoint, unwraps the result and returns
/// JSON-RPC errors as exceptions.
///
/// - `method`: JSON-RPC method to call;
/// - `params`: params to pass to the JSON-RPC call;
/// - `timeout`: timeout in seconds to wait for a response;
/// - `raise_user_error`: raises a generic `UserError` exception if an error
///   occurs — useful if you don't want to handle the exception yourself and
///   just want to show a generic message to the user;
/// - raises `InsufficientCreditError` in case of insufficient IAP credits
///   (never wrapped by `raise_user_error`);
/// - raises a `requests.RequestException` (`IapError::Request` or
///   `IapError::IapServer`) in case of an error during the request and
///   `raise_user_error` is false.
pub async fn iap_jsonrpc(
    url: &str,
    method: &str,
    params: Option<Value>,
    timeout: u64,
    raise_user_error: bool,
) -> Result<Value, IapError> {
    // `if modules.module.current_test:`
    if current_test() {
        return Err(if raise_user_error {
            IapError::User(OdooError::user("Unavailable during tests.")) // pylint: disable=missing-gettext
        } else {
            IapError::IapServer(IapServerError("Unavailable during tests.".to_string()))
        });
    }

    match _iap_jsonrpc(url, method, params, timeout).await {
        // `except InsufficientCreditError: raise`
        Err(error @ IapError::InsufficientCredit(_)) => Err(error),
        // `except Exception as e:` — wrap when asked, re-raise otherwise
        Err(_) if raise_user_error => Err(IapError::User(OdooError::user(format!(
            "An error occurred while reaching {url}. Please contact Odoo support if this error persists."
        )))),
        other => other,
    }
}

/// The payload of `_iap_jsonrpc` (iap_tools.py:136-141): `params` is the
/// Python `None` (JSON `null`) when not given, and `id` is a uuid4 hex.
fn jsonrpc_payload(method: &str, params: Option<Value>) -> serde_json::Value {
    serde_json::json!({
        "jsonrpc": "2.0",
        "method": method,
        "params": params.map(|params| params.to_json()),
        "id": uuid::Uuid::new_v4().simple().to_string(),
    })
}

/// `_iap_jsonrpc(url, method, params, timeout)` (iap_tools.py:135): the
/// request itself, with the `requests.Timeout` / `requests.RequestException`
/// handling of the Python `try` block.
async fn _iap_jsonrpc(url: &str, method: &str, params: Option<Value>, timeout: u64) -> Result<Value, IapError> {
    let payload = jsonrpc_payload(method, params);

    log::info!(target: "odoo.addons.iap.tools.iap_tools", "iap jsonrpc {url}");
    let started = Instant::now();

    // `req = requests.post(url, json=payload, timeout=timeout)`
    // `req.raise_for_status()` then `response = req.json()`
    let response: serde_json::Value = async {
        let client = reqwest::Client::builder().build()?;
        let response = client
            .post(url)
            .json(&payload)
            .timeout(Duration::from_secs(timeout))
            .send()
            .await?
            .error_for_status()?;
        let json = response.json::<serde_json::Value>().await?;
        // `_logger.info("iap jsonrpc %s responded in %.3f seconds", url, ...)`
        log::info!(
            target: "odoo.addons.iap.tools.iap_tools",
            "iap jsonrpc {url} responded in {:.3} seconds",
            started.elapsed().as_secs_f64(),
        );
        Ok(json)
    }
    .await
    .map_err(|error: reqwest::Error| {
        // `except requests.Timeout:` / `except requests.RequestException as e:`
        if error.is_timeout() {
            log::warn!(target: "odoo.addons.iap.tools.iap_tools", "iap jsonrpc {url} timed out");
        } else {
            // `e.__class__.__name__` has no reqwest equivalent: the error
            // itself is logged (`exception_to_unicode(e)`)
            log::warn!(target: "odoo.addons.iap.tools.iap_tools", "iap jsonrpc {url} failed, {error}");
        }
        IapError::Request(OdooError::internal(error.to_string()))
    })?;

    // `response` must be a dict (Python: `response.get('result')` fails with
    // an AttributeError on any other shape, caught by `iap_jsonrpc`).
    let Some(response) = response.as_object() else {
        return Err(IapError::Request(OdooError::internal(
            "AttributeError: the JSON-RPC response has no 'get' attribute",
        )));
    };

    if let Some(error) = response.get("error") {
        // `name = response['error']['data'].get('name').rpartition('.')[-1]`
        let Some(error) = error.as_object() else {
            return Err(IapError::Request(OdooError::internal(
                "TypeError: the 'error' entry of the JSON-RPC response is not subscriptable",
            )));
        };
        let Some(data) = error.get("data") else {
            return Err(IapError::Request(OdooError::internal("KeyError: 'data'")));
        };
        let data_value = Value::from_json(data.clone());
        let Some(data) = data_value.as_object() else {
            return Err(IapError::Request(OdooError::internal(format!(
                "AttributeError: '{}' object has no attribute 'get'",
                data_value.type_name()
            ))));
        };
        let Some(name) = data.get("name") else {
            return Err(IapError::Request(OdooError::internal(
                "AttributeError: 'NoneType' object has no attribute 'rpartition'",
            )));
        };
        let Some(name) = name.as_str() else {
            return Err(IapError::Request(OdooError::internal(format!(
                "AttributeError: '{}' object has no attribute 'rpartition'",
                name.type_name()
            ))));
        };
        let name = name.rsplit('.').next().unwrap_or(name);

        if name == "InsufficientCreditError" {
            // `credit_error.data = response['error']['data']`
            return Err(IapError::InsufficientCredit(InsufficientCreditError {
                message: data.get("message").and_then(Value::as_str).map(str::to_string),
                data: data_value,
            }));
        }
        log::warn!(target: "odoo.addons.iap.tools.iap_tools", "iap jsonrpc {url} failed, an error occurred on the IAP server");
        // `IAPServerError` is a `RequestException`: the Python `except
        // requests.RequestException` of the same `try` logs it again.
        log::warn!(
            target: "odoo.addons.iap.tools.iap_tools",
            "iap jsonrpc {url} failed, IAPServerError: An error occurred on the IAP server"
        );
        return Err(IapError::IapServer(IapServerError(
            "An error occurred on the IAP server".to_string(),
        )));
    }

    // `return response.get('result')`
    Ok(response.get("result").map(|result| Value::from_json(result.clone())).unwrap_or(null))
}

// --------------------------------------------------------------------------
// Tests
// --------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    use std::sync::{Arc, Mutex};

    use odoo::sql_db::Cursor;
    use odoo_orm::method::{BoxedMethod, Method, MethodCtx, Params};
    use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
    use odoo_orm::records::Records;
    use odoo_orm::registry::Registry;

    /// Serializes the tests that flip `CURRENT_TEST` (and the network ones),
    /// so they cannot observe each other's flag.
    static TEST_GUARD: Mutex<()> = Mutex::new(());

    /// `_STATES_FILTER_COUNTRIES_WHITELIST`, as written in the Python source.
    #[test]
    fn states_filter_countries_whitelist() {
        assert_eq!(
            _STATES_FILTER_COUNTRIES_WHITELIST,
            ["AR", "AU", "BR", "CA", "IN", "MY", "MX", "NZ", "AE", "US"]
        );
    }

    /// `mail_prepare_for_domain_search` (iap_tools.py:62-87): the docstring
    /// example and the blacklist/length branches.
    #[test]
    fn mail_prepare_for_domain_search_examples() {
        // the docstring example: a company domain is reduced to @domain
        assert_eq!(
            mail_prepare_for_domain_search("\"Raoul Lachignole\" <raoul@mydomain.com>", 0).as_deref(),
            Some("@mydomain.com"),
        );
        // generic email providers keep the whole email
        assert_eq!(mail_prepare_for_domain_search("raoul@gmail.com", 0).as_deref(), Some("raoul@gmail.com"));
        // `odoo.com` is in the blacklist union too
        assert_eq!(mail_prepare_for_domain_search("raoul@odoo.com", 0).as_deref(), Some("raoul@odoo.com"));
        // no '@': the casefolded email
        assert_eq!(mail_prepare_for_domain_search("Raoul", 0).as_deref(), Some("raoul"));
        // an empty email is False
        assert_eq!(mail_prepare_for_domain_search("", 0), None);
        // min_email_length: too short, skipped
        assert_eq!(mail_prepare_for_domain_search("a@mydomain.com", 20), None);
        assert_eq!(mail_prepare_for_domain_search("a@mydomain.com", 5).as_deref(), Some("@mydomain.com"));
    }

    /// The JSON-RPC payload of `_iap_jsonrpc` (iap_tools.py:136-141).
    #[test]
    fn jsonrpc_payload_shape() {
        let payload = jsonrpc_payload("my.method", Some(v!({"db": "test", "token": "t"})));
        assert_eq!(payload["jsonrpc"], "2.0");
        assert_eq!(payload["method"], "my.method");
        assert_eq!(payload["params"]["db"], "test");
        assert_eq!(payload["params"]["token"], "t");
        // `id`: a uuid4 hex — 32 hexadecimal characters
        let id = payload["id"].as_str().expect("an id");
        assert_eq!(id.len(), 32);
        assert!(id.chars().all(|c| c.is_ascii_hexdigit()), "{id}");
        // `params=None` is sent as JSON null
        let payload = jsonrpc_payload("call", None);
        assert!(payload["params"].is_null());
    }

    /// `iap_jsonrpc` refuses to run during tests (iap_tools.py:118-122): an
    /// `IAPServerError`, or the generic `UserError` with
    /// `raise_user_error=True`.
    #[tokio::test]
    async fn unavailable_during_tests() {
        let _guard = TEST_GUARD.lock().unwrap();
        CURRENT_TEST.store(true, Ordering::Relaxed);

        let error = iap_jsonrpc("https://iap.example.com/call", "call", None, 15, false).await.unwrap_err();
        let IapError::IapServer(error) = error else {
            panic!("expected an IAPServerError, got {error:?}");
        };
        assert_eq!(error.0, "Unavailable during tests.");

        let error = iap_jsonrpc("https://iap.example.com/call", "call", None, 15, true).await.unwrap_err();
        let IapError::User(error) = error else {
            panic!("expected a UserError, got {error:?}");
        };
        assert_eq!(error.to_string(), "Unavailable during tests.");
        assert!(error.is_user_error());

        CURRENT_TEST.store(false, Ordering::Relaxed);
    }

    /// The `raise_user_error` wrapping of the request failures
    /// (iap_tools.py:128-132): the unreachable loopback address makes the
    /// request fail without any network.
    #[tokio::test]
    async fn request_failures_wrap_into_a_user_error() {
        let _guard = TEST_GUARD.lock().unwrap();
        let url = "http://127.0.0.1:1/iap/jsonrpc";

        let error = iap_jsonrpc(url, "call", None, 15, true).await;
        let IapError::User(error) = error.unwrap_err() else {
            panic!("expected a UserError");
        };
        assert!(
            error.to_string().contains(&format!("An error occurred while reaching {url}")),
            "{error}"
        );
        assert!(error.to_string().contains("Please contact Odoo support if this error persists."), "{error}");

        // without `raise_user_error`, the request exception comes back
        let error = iap_jsonrpc(url, "call", None, 15, false).await;
        assert!(matches!(error.unwrap_err(), IapError::Request(_)));
    }

    /// The error classification helpers ([`IapError`]) and the conversion
    /// into `OdooError` for callers in `OdooResult` contexts.
    #[test]
    fn iap_error_classification() {
        let credit = IapError::InsufficientCredit(InsufficientCreditError {
            message: Some("not enough credits".to_string()),
            data: v!({"name": "InsufficientCreditError"}),
        });
        assert!(credit.is_insufficient_credit());
        assert!(!credit.is_request_exception());
        assert_eq!(credit.to_string(), "not enough credits");

        let server = IapError::IapServer(IapServerError("An error occurred on the IAP server".to_string()));
        // `IAPServerError` extends `requests.HTTPError`
        assert!(server.is_request_exception());
        assert!(!server.is_insufficient_credit());
        let as_odoo_error: OdooError = server.clone().into();
        assert_eq!(as_odoo_error.to_string(), "An error occurred on the IAP server");
        assert!(!as_odoo_error.is_user_error());

        // a credit error without message displays like Python `str(None)`
        let credit = IapError::InsufficientCredit(InsufficientCreditError { message: None, data: null });
        assert_eq!(credit.to_string(), "None");
        let as_odoo_error: OdooError = credit.into();
        assert!(as_odoo_error.is_user_error());
    }

    // -- iap_get_endpoint ---------------------------------------------------

    /// `ir.config_parameter.get_str` standing in for the base model: the
    /// parameter values are read from the environment context, `False` when
    /// absent (like the base implementation without a database).
    fn get_str_stub<'a>(recs: &'a Records, args: &'a [Value], kwargs: &'a Object, _cx: &'a mut MethodCtx) -> BoxedMethod<'a> {
        Box::pin(async move {
            let mut p = Params::new(args, kwargs);
            let key: String = p.get("key", String::new())?;
            p.done()?;
            let value = recs.env().context().get(&key).cloned().unwrap_or(Value::Bool(false));
            Ok(Ret::Value(value))
        })
    }

    /// A superuser environment on a null cursor, with `ir.config_parameter`
    /// (and the `get_str` stand-in above) registered on the registry.
    fn test_env(context: Object) -> Environment {
        let mut registry = Registry::init("test_db", Vec::new());
        let mut class = ModelClass::new("ir.config_parameter", ModelMeta::new("ir.config_parameter"));
        class.methods.insert(
            "get_str".to_string(),
            Arc::new(MethodChain::from_methods(vec![Method::new("get_str", get_str_stub)])),
        );
        registry.set_model("ir.config_parameter", Arc::new(class));
        Environment::new(Cursor::null("test_db"), odoo::init::SUPERUSER_ID, context, true, Arc::new(registry))
            .expect("environment")
    }

    /// `iap_get_endpoint` (iap_tools.py:90-92): the configured parameter,
    /// `DEFAULT_ENDPOINT` when absent or falsy.
    #[tokio::test]
    async fn iap_get_endpoint_reads_the_parameter() {
        let env = test_env(vals! {"iap.endpoint": "https://custom.example"});
        assert_eq!(iap_get_endpoint(&env).await.unwrap(), "https://custom.example");
    }

    /// The `or DEFAULT_ENDPOINT` of the Python: a missing parameter, and a
    /// falsy one, fall back on the default endpoint.
    #[tokio::test]
    async fn iap_get_endpoint_defaults() {
        let env = test_env(Object::new());
        assert_eq!(iap_get_endpoint(&env).await.unwrap(), DEFAULT_ENDPOINT);

        let env = test_env(vals! {"iap.endpoint": ""});
        assert_eq!(iap_get_endpoint(&env).await.unwrap(), DEFAULT_ENDPOINT);
    }
}
