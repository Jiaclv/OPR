//! Port of `odoo/addons/base/models/res_company.py` and
//! `odoo/addons/base/models/res_country.py` (unit base-res-company).
//!
//! The two Python files are one porting unit; each maps to a submodule of
//! this file (one Python file per submodule, per the porting brief):
//! - [`res_company`]: the module-level helper `company_default_for`, the
//!   `res.company` model and its `ZeepOrmCache`;
//! - [`res_country`]: the country-code constant tables, `res.country`,
//!   `res.country.group` and `res.country.state`.

// The explicit `#[path]` keeps the resolution identical in the addon crate
// (where this file is `models/res_company.rs`) and in the unit scratch crate
// (where it is included through a `#[path]`): the submodules live in the
// `res_company/` directory next to this file.
#[path = "res_company/res_company.rs"]
pub mod res_company;
#[path = "res_company/res_country.rs"]
pub mod res_country;

#[cfg(test)]
#[path = "res_company/tests.rs"]
mod tests;

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::models_cached::{self, CachedSpec};

pub use self::res_company::{CompanyDefaultFor, ResCompany, ZeepOrmCache};
pub use self::res_country::{ResCountry, ResCountryGroup, ResCountryState};

/// The model classes of this unit, in the order of the Python files
/// (`res_company.py` first, then `res_country.py`).
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    // The `_cached_data_domain` / `_cached_data_fields` class attributes of
    // the two `CachedModel` subclasses (res_company.py:68-70, res_country.py:58):
    // the port registers them as `CachedSpec`s, like `res_currency` does.
    models_cached::set_cached_spec(
        "res.company",
        CachedSpec {
            cached_data_domain: v!([]),
            cached_data_fields: res_company::CACHED_DATA_FIELDS.iter().map(|fname| fname.to_string()).collect(),
        },
    );
    models_cached::set_cached_spec(
        "res.country",
        CachedSpec {
            cached_data_domain: v!([]),
            cached_data_fields: res_country::CACHED_DATA_FIELDS.iter().map(|fname| fname.to_string()).collect(),
        },
    );
    vec![
        Arc::new(ResCompany),
        Arc::new(ResCountry),
        Arc::new(ResCountryGroup),
        Arc::new(ResCountryState),
    ]
}
