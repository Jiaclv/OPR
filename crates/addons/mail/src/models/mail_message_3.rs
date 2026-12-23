//! Port of `odoo/addons/mail/models/mail_message.py` line 1603 (unit
//! mail-mdl-mail_message_3):
//!
//! ```python
//! MailMessage._search_res_access.__override__ = False  # whitelist super()
//! ```
//!
//! The line whitelists `mail.message._search_res_access` as a non-overriding
//! method, so that the `super()` calls inside it (the fallback of the Python
//! `_search` machinery) are allowed. The Rust port has no `__override__`
//! attribute: a `Method` of a [`odoo_orm::method::MethodChain`] always may
//! call `MethodCtx::call_super` (contract §5), so the whitelist is part of the
//! calling convention itself and this line is dropped (see the unit status
//! file). The `_search_res_access` method itself is registered by unit
//! mail-mdl-mail_message_2 in `mail_message_2.rs`.

/// The model classes of this unit (none: the Python line defines no model and
/// no method — it only sets a `__override__` attribute on the method that
/// unit mail-mdl-mail_message_2 registers), for `models::all()`.
pub fn defs() -> Vec<std::sync::Arc<dyn odoo_orm::addon::ModelDef>> {
    Vec::new()
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    #[test]
    fn test_defs_is_empty() {
        // the Python line 1603 defines no model class
        assert!(super::defs().is_empty());
    }
}
