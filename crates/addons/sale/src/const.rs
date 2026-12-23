//! Port of `odoo/addons/sale/const.py` (unit sale-tls-const): the constants
//! of the `sale` addon. In Python this file is imported with
//! `from . import const` (`sale/__init__.py`), hence the `r#const` module
//! name — `const` is a Rust keyword.

#[allow(unused_imports)]
use odoo::prelude::*;

/// Mapping of config parameters to the crons they toggle.
///
/// Python: `PARAM_CRON_MAPPING = {"sale.async_emails": "sale.send_pending_emails_cron"}`
/// (const.py:4). Consumers: `sale/__init__.py:16` iterates `.items()`,
/// `ir_config_parameter.py:45` returns it as the `_get_param_cron_mapping()`
/// mapping and indexes it by `config.key`.
pub static PARAM_CRON_MAPPING: &[(&str, &str)] =
    &[("sale.async_emails", "sale.send_pending_emails_cron")];

/// `PARAM_CRON_MAPPING[key]` — the XMLID of the cron a config parameter
/// toggles (`None` = the Python `KeyError`; the callers test the key first
/// or iterate the mapping).
pub fn get(key: &str) -> Option<&'static str> {
    PARAM_CRON_MAPPING
        .iter()
        .find(|(param, _)| *param == key)
        .map(|(_, cron_xmlid)| *cron_xmlid)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The table keeps its single Python entry (const.py:4).
    #[test]
    fn test_param_cron_mapping_values() {
        assert_eq!(
            PARAM_CRON_MAPPING,
            &[("sale.async_emails", "sale.send_pending_emails_cron")]
        );
        assert_eq!(PARAM_CRON_MAPPING.len(), 1);
        // `PARAM_CRON_MAPPING.items()`
        let mut items = PARAM_CRON_MAPPING.iter();
        assert_eq!(
            items.next(),
            Some(&("sale.async_emails", "sale.send_pending_emails_cron"))
        );
        assert_eq!(items.next(), None);
    }

    /// `PARAM_CRON_MAPPING[key]` and a missing key.
    #[test]
    fn test_get() {
        assert_eq!(
            get("sale.async_emails"),
            Some("sale.send_pending_emails_cron")
        );
        assert_eq!(get("sale.unknown_param"), None);
        assert_eq!(get(""), None);
    }
}
