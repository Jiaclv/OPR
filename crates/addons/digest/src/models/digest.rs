//! Port of `odoo/addons/digest/models`: digest.py (572), digest_tip.py (22),
//! res_config_settings.py (10), res_users.py (19) (unit digest-mdl-digest).
//!
//! One submodule per Python file under `digest/`; `digest_digest.rs` further
//! splits digest.py's methods by topic (`send`, `kpi`). `defs()` lists the
//! model classes in the order of the Python files.

use std::sync::Arc;

#[allow(unused_imports)]
use odoo::prelude::*;

use odoo_orm::addon::ModelDef;

// The unit scratch crate includes this file through a `#[path]` attribute,
// under which the child-module lookup does not use the `digest/` subdirectory
// — name the files explicitly (this is also where the real crate resolves
// them).
#[path = "digest/digest_digest.rs"]
pub mod digest_digest;
#[path = "digest/digest_tip.rs"]
pub mod digest_tip;
#[path = "digest/res_config_settings.rs"]
pub mod res_config_settings;
#[path = "digest/res_users.rs"]
pub mod res_users;

/// The model classes of this unit, in the order of the Python files, for
/// `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![
        Arc::new(digest_digest::DigestDigest),
        Arc::new(digest_tip::DigestTip),
        Arc::new(res_config_settings::ResConfigSettings),
        Arc::new(res_users::ResUsers),
    ]
}
