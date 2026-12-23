//! Port of `odoo/addons/mail/models/mail_message_translation.py` (unit
//! mail-mdl-mail_message_link_preview): `MailMessageTranslation`
//! (`mail.message.translation`), the cached Google-Translate translations of
//! the message bodies.

use std::collections::HashMap;
use std::sync::LazyLock;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::fields_temporal::datetime_now;
use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_tools::date_utils::{DateLike, RelativeDelta};

/// `_logger = logging.getLogger(__name__)` (mail_message_translation.py:11).
pub const LOGGER_NAME: &str = "odoo.addons.mail.models.mail_message_translation";

/// Google Translate rejects an unlisted region instead of falling back to the
/// language (mail_message_translation.py:9).
pub static GOOGLE_LANG_CODES: LazyLock<HashMap<&'static str, &'static str>> = LazyLock::new(|| {
    HashMap::from([
        ("fr_CA", "fr-CA"),
        ("pt_AO", "pt-PT"),
        ("pt_PT", "pt-PT"),
        ("zh_CN", "zh-CN"),
        ("zh_HK", "zh-TW"),
        ("zh_TW", "zh-TW"),
    ])
});

/// `class MailMessageTranslation(models.Model)` (mail_message_translation.py:19):
/// `_name = 'mail.message.translation'`.
pub struct MailMessageTranslation;

impl ModelDef for MailMessageTranslation {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        // _name, _description
        ModelMeta::new("mail.message.translation").description("Message Translation")
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // message_id = fields.Many2one("mail.message", "Message", required=True,
            //     ondelete="cascade")
            FieldDef::many2one("message_id", "mail.message")
                .string("Message")
                .required(true)
                .ondelete("cascade"),
            // source_lang = fields.Char("Source Language", required=True,
            //     help="Result of the language detection based on its content.")
            FieldDef::char("source_lang")
                .string("Source Language")
                .required(true)
                .help("Result of the language detection based on its content."),
            // target_lang = fields.Char("Target Language", required=True,
            //     help="Language code used as the target for the translation request.")
            FieldDef::char("target_lang")
                .string("Target Language")
                .required(true)
                .help("Language code used as the target for the translation request."),
            // body = fields.Html("Translation Body", required=True, sanitize_style=True,
            //     help="String received from the translation request.")
            FieldDef::html("body")
                .string("Translation Body")
                .required(true)
                .html_option("sanitize_style", true)
                .help("String received from the translation request."),
            // create_date = fields.Datetime(index=True) — the redeclaration of the
            // log-access field, like in Python
            FieldDef::datetime("create_date").index(true),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.autovacuum
            Method::new("_gc_translations", _gc_translations).autovacuum(true),
            // @api.model
            Method::new("_get_request_lang", _get_request_lang).model(),
            // @api.model
            Method::new("_get_target_lang", _get_target_lang).model(),
            // @api.model
            Method::new("_get_source_lang_name", _get_source_lang_name).model(),
        ]
    }
}

method! {
    /// `_gc_translations(self)` (mail_message_translation.py:40),
    /// `@api.autovacuum`: remove the translations older than two weeks.
    pub async fn _gc_translations(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // treshold = fields.Datetime().now() - relativedelta(weeks=2)
        let treshold = datetime_now()
            .sub_relative(RelativeDelta::weeks(2))
            .ok_or_else(|| OdooError::internal("_gc_translations: invalid treshold date"))?;
        // self.search([("create_date", "<", treshold)]).unlink()
        let domain = v!([v!(["create_date", "<", Value::Datetime(treshold)])]);
        recs.search(&domain, 0, None, None).await?.unlink().await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_get_request_lang(self, frontend_lang)` (mail_message_translation.py:45),
    /// `@api.model`: Return the language the current user or guest reads
    /// messages in.
    ///
    /// :param frontend_lang: language of the website the request comes from
    pub async fn _get_request_lang(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let frontend_lang: Value = p.get("frontend_lang", Value::Null)?;
        p.done()?;
        let user = recs.env().user();
        // return frontend_lang if self.env.user._is_public() else self.env.user.lang
        let is_public = super::ret_value(
            user.call("_is_public", &[], &Object::new()).await?,
            "res.users._is_public",
        )?;
        if is_public.is_truthy() {
            Ok(Ret::Value(frontend_lang))
        } else {
            Ok(Ret::Value(user.get("lang").await?))
        }
    }
}

method! {
    /// `_get_target_lang(self, request_lang)` (mail_message_translation.py:53),
    /// `@api.model`: Return the Google Translate code of the given language.
    pub async fn _get_target_lang(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let request_lang: String = p.get("request_lang", String::new())?;
        p.done()?;
        Ok(Ret::Value(target_lang_of(&request_lang).into()))
    }
}

method! {
    /// `_get_source_lang_name(self, source_lang, request_lang)`
    /// (mail_message_translation.py:58), `@api.model`: Return the name of the
    /// given source language, in the given language.
    ///
    /// The Python body uses `babel.Locale(source_lang).get_display_name(request_lang)`
    /// and falls back on the code itself on `babel.UnknownLocaleError`; the
    /// port has no babel crate in the unit dependencies.
    pub async fn _get_source_lang_name(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let source_lang: String = p.get("source_lang", String::new())?;
        let _request_lang: String = p.get("request_lang", String::new())?;
        p.done()?;
        let _ = source_lang;
        todo!("TODO(port): mail_message_translation.py:61 babel.Locale(source_lang).get_display_name needs the babel crate (not listed in the unit dependencies)")
    }
}

/// The body of `_get_target_lang`: the Google Translate code of the language
/// (`GOOGLE_LANG_CODES` first, then the language part of the code).
pub fn target_lang_of(request_lang: &str) -> String {
    if let Some(target) = GOOGLE_LANG_CODES.get(request_lang) {
        return (*target).to_string();
    }
    request_lang.split('_').next().unwrap_or_default().to_string()
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_google_lang_codes_match_the_python_table() {
        assert_eq!(GOOGLE_LANG_CODES.len(), 6);
        assert_eq!(GOOGLE_LANG_CODES.get("fr_CA"), Some(&"fr-CA"));
        assert_eq!(GOOGLE_LANG_CODES.get("pt_AO"), Some(&"pt-PT"));
        assert_eq!(GOOGLE_LANG_CODES.get("pt_PT"), Some(&"pt-PT"));
        assert_eq!(GOOGLE_LANG_CODES.get("zh_CN"), Some(&"zh-CN"));
        assert_eq!(GOOGLE_LANG_CODES.get("zh_HK"), Some(&"zh-TW"));
        assert_eq!(GOOGLE_LANG_CODES.get("zh_TW"), Some(&"zh-TW"));
    }

    /// `_get_target_lang` (mail_message_translation.py:55): the table first,
    /// then `request_lang.split("_")[0]`.
    #[test]
    fn test_target_lang_of() {
        assert_eq!(target_lang_of("fr_CA"), "fr-CA");
        assert_eq!(target_lang_of("pt_AO"), "pt-PT");
        assert_eq!(target_lang_of("zh_HK"), "zh-TW");
        assert_eq!(target_lang_of("en_US"), "en");
        assert_eq!(target_lang_of("fr"), "fr");
        assert_eq!(target_lang_of(""), "");
    }

    #[test]
    fn test_meta_and_fields_match_the_python_definitions() {
        let def = MailMessageTranslation;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("mail.message.translation"));
        assert_eq!(meta.description.as_deref(), Some("Message Translation"));

        let fields = def.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, vec!["message_id", "source_lang", "target_lang", "body", "create_date"]);
        let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        // message_id: Many2one("mail.message", "Message", required=True, ondelete="cascade")
        let message_id = field("message_id");
        assert_eq!(message_id.comodel(), Some("mail.message"));
        assert_eq!(message_id.string.as_deref(), Some("Message"));
        assert_eq!(message_id.required, Some(true));
        assert!(matches!(
            &message_id.args,
            odoo_orm::fields::FieldArgs::Many2one { ondelete: Some(policy), .. } if policy == "cascade"
        ));
        // body: Html("Translation Body", required=True, sanitize_style=True)
        let body = field("body");
        assert_eq!(body.ty, odoo_orm::fields::FieldType::Html);
        assert_eq!(body.required, Some(true));
        // create_date: Datetime(index=True)
        assert_eq!(field("create_date").index, Some(odoo_orm::fields::IndexSpec::BTree));
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = MailMessageTranslation.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_gc_translations",
                "_get_request_lang",
                "_get_target_lang",
                "_get_source_lang_name",
            ]
        );
        assert!(
            methods.iter().find(|m| m.name == "_gc_translations").unwrap().flags.autovacuum,
            "_gc_translations is @api.autovacuum"
        );
    }
}
