//! The model classes of the addon: one module per porting unit under
//! `src/models/`, each listing its classes with `defs()`.

use std::sync::Arc;

use odoo_orm::addon::ModelDef;


pub mod ai_agent;
pub mod ai_embedding;
pub mod ai_session;
pub mod ai_session_2;
pub mod ai_skill;
pub mod ai_web_page;
pub mod mail_call_artifact;

/// Every model class of the addon (`ModelDef` implementations, one per
/// Python class; `_inherit` extensions included).
pub fn all() -> Vec<Arc<dyn ModelDef>> {
    let mut all = Vec::new();
    all.extend(ai_agent::defs());
    all.extend(ai_embedding::defs());
    all.extend(ai_session::defs());
    all.extend(ai_session_2::defs());
    all.extend(ai_skill::defs());
    all.extend(ai_web_page::defs());
    all.extend(mail_call_artifact::defs());
    all
}
