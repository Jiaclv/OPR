//! Port of `odoo/addons/account/models/company.py` lines 1-70 (unit
//! account-mdl-company): the module-level content of the file — the month
//! selection of `fiscalyear_last_month`, the Peppol country tables, the storno
//! country sets, the hash-integrity batch size and the lock-date field lists.
//! The file has no class in this range: `class ResCompany` starts at line 73
//! and is ported by the units account-mdl-company_2 (`company_2.rs`, lines
//! 73-1541) and account-mdl-company_3 (`company_3.rs`, lines 1543-1646).
//!
//! The Python imports of the range (company.py:1-17) resolve to:
//! - `MAX_HASH_VERSION` — the canonical home is `account_move.rs`
//!   (`account/models/account_move.py:49`, imported at company.py:13),
//! - `ACCOUNT_DOMAIN` — the canonical home is `product.rs`
//!   (`account/models/product.py:10`, imported at company.py:14),
//! - `_ref_vat` / `company_default_for` — the base addon's `res_partner.py` /
//!   `res_company.py`; `company_2.rs` carries transcriptions until base is
//!   integrated,
//! - `Domain` (`odoo.fields.Domain`) — the `Value`-shaped domains of the
//!   methods (docs/ORM_DESIGN.md §11),
//! - `date_utils`, `format_list`, `SQL`, `is_html_empty`, `format_date` —
//!   `odoo_tools`.

use std::sync::Arc;

// (no `use odoo::prelude::*;`: the range declares only plain-string constants
// and nothing of the prelude is used — the prelude import would warn)
use odoo_orm::addon::ModelDef;

// ---------------------------------------------------------------------------
// MONTH_SELECTION (company.py:20).
// ---------------------------------------------------------------------------

/// `MONTH_SELECTION` (company.py:20): the months, as the `selection=` of
/// `fiscalyear_last_month` (company.py:78, ported by account-mdl-company_2).
pub static MONTH_SELECTION: &[(&str, &str)] = &[
    ("1", "January"),
    ("2", "February"),
    ("3", "March"),
    ("4", "April"),
    ("5", "May"),
    ("6", "June"),
    ("7", "July"),
    ("8", "August"),
    ("9", "September"),
    ("10", "October"),
    ("11", "November"),
    ("12", "December"),
];

// ---------------------------------------------------------------------------
// The Peppol country tables (company.py:35-53).
// ---------------------------------------------------------------------------

/// `PEPPOL_DEFAULT_COUNTRIES` (company.py:37): the countries where Peppol
/// should be used by default.
///
/// !!! KEEP ALIGNED WITH ACCOUNT_PEPPOL MANIFEST -> COUNTRIES
pub static PEPPOL_DEFAULT_COUNTRIES: &[&str] = &[
    "AT", "BE", "CH", "CY", "CZ", "DE", "DK", "EE", "ES", "FI", "FR", "IE", "IS", "LT", "LU", "LV", "MT", "NL", "NO",
    "SE", "SI", "SK",
];

#[allow(dead_code)] // kept for the real-crate API / not-yet-integrated units
/// `PEPPOL_MAILING_COUNTRIES` (company.py:44): the countries where the Peppol
/// footnote will be added when sending by mail.
pub static PEPPOL_MAILING_COUNTRIES: &[&str] = &["BE", "LU", "NL", "SE", "NO"];

/// The countries `PEPPOL_LIST` adds to `PEPPOL_DEFAULT_COUNTRIES`
/// (company.py:50-52). Python computes `PEPPOL_LIST =
/// PEPPOL_DEFAULT_COUNTRIES + [...]` at import time; the port keeps the two
/// tables apart and joins them in [`peppol_list`].
static PEPPOL_LIST_EXTRAS: &[&str] = &[
    "AD", "AL", "AX", "BA", "BG", "BL", "GB", "GF", "GP", "GR", "HR", "HU", "IT", "LI", "MC", "ME", "MF", "MK", "MQ",
    "NC", "PF", "PL", "PM", "PT", "RE", "RO", "RS", "SM", "TF", "TR", "VA", "WF", "YT",
];

/// `PEPPOL_LIST` (company.py:49): the countries where Peppol is accessible —
/// `PEPPOL_DEFAULT_COUNTRIES` followed by [`PEPPOL_LIST_EXTRAS`], in order.
///
/// The Python constant is a list a caller tests membership on
/// (`country_code in PEPPOL_LIST`); the port's callers use
/// `peppol_list().contains(code)`.
pub fn peppol_list() -> Vec<&'static str> {
    PEPPOL_DEFAULT_COUNTRIES.iter().chain(PEPPOL_LIST_EXTRAS.iter()).copied().collect()
}

// ---------------------------------------------------------------------------
// The storno country sets (company.py:55-56).
// ---------------------------------------------------------------------------

/// `STORNO_MANDATORY_COUNTRIES` (company.py:55): a Python `set`, ported as a
/// slice — the callers (`company.py:593, 598`, ported by
/// account-mdl-company_2) test membership and build the union with
/// [`STORNO_OPTIONAL_COUNTRIES`].
pub static STORNO_MANDATORY_COUNTRIES: &[&str] =
    &["BA", "CN", "CZ", "HR", "ME", "PL", "RO", "RS", "RU", "SI", "SK", "UA"];

/// `STORNO_OPTIONAL_COUNTRIES` (company.py:56): a Python `set`, ported as a
/// slice.
pub static STORNO_OPTIONAL_COUNTRIES: &[&str] = &["AT", "CH", "DE", "IT", "MK"];

// ---------------------------------------------------------------------------
// The hash integrity and lock-date constants (company.py:58-70).
// ---------------------------------------------------------------------------

/// `INTEGRITY_HASH_BATCH_SIZE` (company.py:58): how many hashed moves the
/// re-hash loop of `_check_hash_integrity` fetches per round
/// (`company.py:1190`).
pub const INTEGRITY_HASH_BATCH_SIZE: i64 = 1000;

/// `SOFT_LOCK_DATE_FIELDS` (company.py:60): the lock dates a user can grant
/// an exception for (the `hard_lock_date` is not soft).
pub static SOFT_LOCK_DATE_FIELDS: &[&str] =
    &["fiscalyear_lock_date", "tax_lock_date", "sale_lock_date", "purchase_lock_date"];

/// `LOCK_DATE_FIELDS` (company.py:67): `SOFT_LOCK_DATE_FIELDS` followed by
/// `hard_lock_date` (`*SOFT_LOCK_DATE_FIELDS, 'hard_lock_date'`).
pub static LOCK_DATE_FIELDS: &[&str] = &[
    "fiscalyear_lock_date",
    "tax_lock_date",
    "sale_lock_date",
    "purchase_lock_date",
    "hard_lock_date",
];

/// The model classes of this file, in the order of the Python file. The range
/// this unit ports (lines 1-70) declares no class, so the list is empty until
/// the `ResCompany` units (account-mdl-company_2/_3) add theirs.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    Vec::new()
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_month_selection_contents() {
        // the months, in order — `fiscalyear_last_month`'s selection
        assert_eq!(MONTH_SELECTION.len(), 12);
        assert_eq!(MONTH_SELECTION[0], ("1", "January"));
        assert_eq!(MONTH_SELECTION[11], ("12", "December"));
        // the values are the month numbers, in sequence
        for (index, (value, _)) in MONTH_SELECTION.iter().enumerate() {
            assert_eq!(value, &(index + 1).to_string());
        }
    }

    #[test]
    fn test_peppol_tables_contents() {
        // !!! KEEP ALIGNED WITH ACCOUNT_PEPPOL MANIFEST -> COUNTRIES
        assert_eq!(
            PEPPOL_DEFAULT_COUNTRIES,
            &[
                "AT", "BE", "CH", "CY", "CZ", "DE", "DK", "EE", "ES", "FI", "FR", "IE", "IS", "LT", "LU", "LV", "MT",
                "NL", "NO", "SE", "SI", "SK",
            ],
        );
        assert_eq!(PEPPOL_MAILING_COUNTRIES, &["BE", "LU", "NL", "SE", "NO"]);
    }

    #[test]
    fn test_peppol_list_is_the_default_countries_followed_by_the_extras() {
        // company.py:49: `PEPPOL_LIST = PEPPOL_DEFAULT_COUNTRIES + [...]`
        let list = peppol_list();
        assert_eq!(list.len(), PEPPOL_DEFAULT_COUNTRIES.len() + PEPPOL_LIST_EXTRAS.len());
        for (index, country) in PEPPOL_DEFAULT_COUNTRIES.iter().enumerate() {
            assert_eq!(list[index], *country);
        }
        for (offset, country) in PEPPOL_LIST_EXTRAS.iter().enumerate() {
            assert_eq!(list[PEPPOL_DEFAULT_COUNTRIES.len() + offset], *country);
        }
        // the extras never repeat the default countries
        for country in PEPPOL_LIST_EXTRAS {
            assert!(!PEPPOL_DEFAULT_COUNTRIES.contains(country), "{country}");
        }
    }

    #[test]
    fn test_storno_country_sets() {
        assert_eq!(
            STORNO_MANDATORY_COUNTRIES,
            &["BA", "CN", "CZ", "HR", "ME", "PL", "RO", "RS", "RU", "SI", "SK", "UA"],
        );
        assert_eq!(STORNO_OPTIONAL_COUNTRIES, &["AT", "CH", "DE", "IT", "MK"]);
    }

    #[test]
    fn test_hash_and_lock_date_constants() {
        assert_eq!(INTEGRITY_HASH_BATCH_SIZE, 1000);
        assert_eq!(
            SOFT_LOCK_DATE_FIELDS,
            &["fiscalyear_lock_date", "tax_lock_date", "sale_lock_date", "purchase_lock_date"],
        );
        // `LOCK_DATE_FIELDS = [*SOFT_LOCK_DATE_FIELDS, 'hard_lock_date']`
        assert_eq!(
            LOCK_DATE_FIELDS,
            &[
                "fiscalyear_lock_date",
                "tax_lock_date",
                "sale_lock_date",
                "purchase_lock_date",
                "hard_lock_date",
            ],
        );
        assert_eq!(LOCK_DATE_FIELDS.len(), SOFT_LOCK_DATE_FIELDS.len() + 1);
        for field in SOFT_LOCK_DATE_FIELDS {
            assert!(LOCK_DATE_FIELDS.contains(field));
        }
        assert_eq!(LOCK_DATE_FIELDS[LOCK_DATE_FIELDS.len() - 1], "hard_lock_date");
    }

    #[test]
    fn test_defs_is_empty_for_this_range() {
        assert!(defs().is_empty());
    }
}
