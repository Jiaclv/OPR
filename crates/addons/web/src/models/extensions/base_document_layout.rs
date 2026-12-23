//! Port of `odoo/addons/web/models/base_document_layout.py` (unit
//! web-extensions).
//!
//! The live preview renders through the qweb engine (`ir.qweb` /
//! `ir.ui.view._render_template`, units base-ir-qweb*): the calls go through
//! `recs.model(..).call(..)`, and the records the templates receive (the
//! wizard itself, the company list) travel as their `[model_name, id]`
//! references — the convention [`record_arg_value`] documents. The scss
//! compilation of the preview css goes through the base crate's
//! `assetsbundle::compile_inline_scss` (the `ScssStylesheetAsset(None,
//! inline=...)` shape).

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, MethodSpec, SanitizeSpec, SelectionSpec};
use odoo_orm::method::Method;
use odoo_orm::prelude::*;

/// `DEFAULT_PRIMARY = '#000000'` (base_document_layout.py:15).
const DEFAULT_PRIMARY: &str = "#000000";
/// `DEFAULT_SECONDARY = '#000000'` (base_document_layout.py:16).
const DEFAULT_SECONDARY: &str = "#000000";

/// `base.document.layout` (`models.TransientModel`,
/// `_name = 'base.document.layout'`): customise the company document layout
/// and display a live preview.
pub struct BaseDocumentLayout;

impl ModelDef for BaseDocumentLayout {
    fn module(&self) -> &'static str {
        "web"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("base.document.layout")
            .description("Company Document Layout")
            .transient()
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // company_id = fields.Many2one('res.company',
            //     default=lambda self: self.env.company, required=True)
            FieldDef::many2one("company_id", "res.company")
                .required(true)
                .default(MethodSpec::Default(Arc::new(|recs: &Records| {
                    Box::pin(async move {
                        let company = recs.env().company().await?;
                        Ok(company.id()?.to_value())
                    })
                }))),
            // logo = fields.Binary(related='company_id.logo', readonly=False)
            FieldDef::binary("logo").related("company_id.logo").readonly(false),
            // preview_logo = fields.Binary(related='logo', string="Preview logo")
            FieldDef::binary("preview_logo").related("logo").string("Preview logo"),
            // report_header = fields.Html(related='company_id.report_header', readonly=False)
            FieldDef::html("report_header").related("company_id.report_header").readonly(false),
            // report_footer = fields.Html(related='company_id.report_footer',
            //     readonly=False, default=_default_report_footer)
            FieldDef::html("report_footer")
                .related("company_id.report_footer")
                .readonly(false)
                .default("_default_report_footer"),
            // company_details = fields.Html(related='company_id.company_details',
            //     readonly=False, default=_default_company_details)
            FieldDef::html("company_details")
                .related("company_id.company_details")
                .readonly(false)
                .default("_default_company_details"),
            // is_company_details_empty = fields.Boolean(compute='_compute_empty_company_details')
            FieldDef::boolean("is_company_details_empty").compute("_compute_empty_company_details"),
            // The paper format changes won't be reflected in the preview.
            // paperformat_id = fields.Many2one(related='company_id.paperformat_id', readonly=False)
            FieldDef::many2one("paperformat_id", "report.paperformat")
                .related("company_id.paperformat_id")
                .readonly(false),
            // external_report_layout_id = fields.Many2one(
            //     related='company_id.external_report_layout_id', readonly=False)
            FieldDef::many2one("external_report_layout_id", "ir.ui.view")
                .related("company_id.external_report_layout_id")
                .readonly(false),
            // font = fields.Selection(related='company_id.font', readonly=False)
            FieldDef::selection("font", SelectionSpec::Static(vec![
                ("Lato".to_string(), "Lato".to_string()),
                ("Roboto".to_string(), "Roboto".to_string()),
                ("Open_Sans".to_string(), "Open Sans".to_string()),
                ("Montserrat".to_string(), "Montserrat".to_string()),
                ("Oswald".to_string(), "Oswald".to_string()),
                ("Raleway".to_string(), "Raleway".to_string()),
                ("Tajawal".to_string(), "Tajawal".to_string()),
                ("Noto_Sans_Mono".to_string(), "Noto Sans Mono".to_string()),
            ]))
            .related("company_id.font")
            .readonly(false),
            // primary_color = fields.Char(related='company_id.primary_color', readonly=False)
            FieldDef::char("primary_color").related("company_id.primary_color").readonly(false),
            // secondary_color = fields.Char(related='company_id.secondary_color', readonly=False)
            FieldDef::char("secondary_color").related("company_id.secondary_color").readonly(false),
            // custom_colors = fields.Boolean(compute="_compute_custom_colors", readonly=False)
            FieldDef::boolean("custom_colors")
                .compute("_compute_custom_colors")
                .readonly(false),
            // logo_primary_color = fields.Char(compute="_compute_logo_colors")
            FieldDef::char("logo_primary_color").compute("_compute_logo_colors"),
            // logo_secondary_color = fields.Char(compute="_compute_logo_colors")
            FieldDef::char("logo_secondary_color").compute("_compute_logo_colors"),
            // report_layout_id = fields.Many2one('report.layout')
            FieldDef::many2one("report_layout_id", "report.layout"),
            // report_tables_id = fields.Selection(related='company_id.report_tables_id',
            //     readonly=False, required=True)
            FieldDef::selection("report_tables_id", SelectionSpec::Static(vec![
                ("light".to_string(), "Light".to_string()),
                ("boxed".to_string(), "Boxed".to_string()),
                ("bold".to_string(), "Bold".to_string()),
                ("striped".to_string(), "Striped".to_string()),
                ("bubble".to_string(), "Bubble".to_string()),
                ("column".to_string(), "Column".to_string()),
                ("compact".to_string(), "Compact".to_string()),
            ]))
            .related("company_id.report_tables_id")
            .readonly(false)
            .required(true),
            // All the sanitization get disabled as we want true raw html to be passed to an iframe.
            // preview = fields.Html(compute='_compute_preview', sanitize=False)
            FieldDef::html("preview")
                .compute("_compute_preview")
                .sanitize(SanitizeSpec::Bool(false)),
            // Those following fields are required as a company to create invoice report
            // partner_id = fields.Many2one(related='company_id.partner_id', readonly=True)
            FieldDef::many2one("partner_id", "res.partner").related("company_id.partner_id").readonly(true),
            // phone = fields.Char(related='company_id.phone', readonly=True)
            FieldDef::char("phone").related("company_id.phone").readonly(true),
            // email = fields.Char(related='company_id.email', readonly=True)
            FieldDef::char("email").related("company_id.email").readonly(true),
            // website = fields.Char(related='company_id.website', readonly=True)
            FieldDef::char("website").related("company_id.website").readonly(true),
            // vat = fields.Char(related='company_id.vat', readonly=True)
            FieldDef::char("vat").related("company_id.vat").readonly(true),
            // name = fields.Char(related='company_id.name', readonly=True)
            FieldDef::char("name").related("company_id.name").readonly(true),
            // country_id = fields.Many2one(related="company_id.country_id", readonly=True)
            FieldDef::many2one("country_id", "res.country").related("company_id.country_id").readonly(true),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_default_report_footer", _default_report_footer).model(),
            Method::new("_default_company_details", _default_company_details).model(),
            Method::new("_compute_custom_colors", compute_custom_colors).depends(&[
                "logo_primary_color",
                "logo_secondary_color",
                "primary_color",
                "secondary_color",
            ]),
            Method::new("_compute_logo_colors", compute_logo_colors).depends(&["logo"]),
            Method::new("_compute_preview", compute_preview).depends(&[
                "report_layout_id",
                "logo",
                "font",
                "primary_color",
                "secondary_color",
                "report_header",
                "report_footer",
                "company_details",
                "report_tables_id",
            ]),
            Method::new("_get_preview_template", _get_preview_template),
            Method::new("_get_render_information", _get_render_information),
            Method::new("_onchange_company_id", onchange_company_id).onchange(&["company_id"]),
            Method::new("_onchange_custom_colors", onchange_custom_colors).onchange(&["custom_colors"]),
            Method::new("_onchange_report_layout_id", onchange_report_layout_id)
                .onchange(&["report_layout_id"]),
            Method::new("_onchange_logo", onchange_logo).onchange(&["logo"]),
            Method::new(
                "extract_image_primary_secondary_colors",
                extract_image_primary_secondary_colors,
            )
            .model(),
            Method::new("document_layout_save", document_layout_save),
            Method::new("_get_asset_style", _get_asset_style),
            Method::new("_get_css_for_preview", _get_css_for_preview).model(),
            Method::new("_compute_empty_company_details", compute_empty_company_details)
                .depends(&["company_details"]),
        ]
    }
}

/// The `[model_name, id]` reference of one record (a recordset cannot travel
/// through a `Value`, contract §14; the qweb templates receive the
/// references, like every `call` argument does).
fn record_arg_value(record: &Records) -> OdooResult<Value> {
    Ok(v!([record.model_name(), record.id()?.to_value()]))
}

/// The `[model_name, id]` references of the records of ``recs``.
fn record_references(recs: &Records) -> OdooResult<Value> {
    let mut references = Vec::new();
    for record in recs.iter() {
        references.push(record_arg_value(&record)?);
    }
    Ok(Value::from_vec(references))
}

odoo_orm::method! {
    /// `_default_report_footer(self)` (base_document_layout.py:28): the
    /// phone, email, website and vat of the current company, joined with
    /// spaces. Python returns a `Markup(' ')`; the port returns the plain
    /// string (see the status file).
    async fn _default_report_footer(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        let company = recs.env().company().await?;
        // footer_fields = [field for field in [company.phone, company.email,
        //     company.website, company.vat] if isinstance(field, str) and len(field) > 0]
        let mut footer_fields = Vec::new();
        for field in ["phone", "email", "website", "vat"] {
            let value = company.get(field).await?;
            if value.as_str().is_some_and(|value| !value.is_empty()) {
                footer_fields.push(value.to_string());
            }
        }
        // return Markup(' ').join(footer_fields)
        Ok(Ret::Value(Value::from(footer_fields.join(" "))))
    }
}

odoo_orm::method! {
    /// `_default_company_details(self)` (base_document_layout.py:34): the
    /// contact address of the company partner, wrapped by
    /// `nl2br_enclose(..., 'div')` (unit base-ir-qweb-render).
    async fn _default_company_details(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        let company = recs.env().company().await?;
        let contact_address = company.recs("partner_id").await?.get("contact_address").await?;
        // return nl2br_enclose(company.partner_id.contact_address, 'div')
        let details = odoo_addon_base::models::ir_qweb_render::ir_qweb_fields::nl2br_enclose(&contact_address, "div");
        Ok(Ret::Value(Value::from(details)))
    }
}

odoo_orm::method! {
    /// `_compute_custom_colors(self)` (base_document_layout.py:77).
    async fn compute_custom_colors(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        for wizard in recs.iter() {
            // Force lower case on color to ensure that FF01AA == ff01aa
            let logo = wizard.get("logo").await?;
            let primary_color = wizard.get("primary_color").await?;
            let secondary_color = wizard.get("secondary_color").await?;
            let logo_primary = lowercase_or_empty(&wizard.get("logo_primary_color").await?);
            let logo_secondary = lowercase_or_empty(&wizard.get("logo_secondary_color").await?);
            let custom = logo.is_truthy()
                && primary_color.is_truthy()
                && secondary_color.is_truthy()
                && !(lowercase_or_empty(&primary_color) == logo_primary
                    && lowercase_or_empty(&secondary_color) == logo_secondary);
            wizard.set("custom_colors", custom).await?;
        }
        Ok(Ret::None)
    }
}

/// `value or ''`, lowercased (the Python keeps strings here).
fn lowercase_or_empty(value: &Value) -> String {
    let value = if value.is_truthy() { value.to_string() } else { String::new() };
    value.to_lowercase()
}

odoo_orm::method! {
    /// `_compute_logo_colors(self)` (base_document_layout.py:91).
    async fn compute_logo_colors(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        for wizard in recs.iter() {
            // wizard.logo_primary_color, wizard.logo_secondary_color = \
            //     wizard.extract_image_primary_secondary_colors(wizard.logo)
            let logo = wizard.get("logo").await?;
            let colors = recs
                .call("extract_image_primary_secondary_colors", &[logo], &Object::new())
                .await?;
            let Ret::Value(colors) = colors else {
                return Err(OdooError::internal(
                    "extract_image_primary_secondary_colors did not return a value",
                ));
            };
            wizard
                .set("logo_primary_color", colors.idx(0).cloned().unwrap_or(null))
                .await?;
            wizard
                .set("logo_secondary_color", colors.idx(1).cloned().unwrap_or(null))
                .await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_preview(self)` (base_document_layout.py:96): compute a qweb
    /// based preview to display on the wizard.
    async fn compute_preview(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        // styles = self._get_asset_style()
        let styles = get_asset_style(recs).await?;

        for wizard in recs.iter() {
            let report_layout_id = wizard.recs("report_layout_id").await?;
            if !report_layout_id.is_empty() {
                // wizard.preview = wizard.env['ir.ui.view']._render_template(
                //     wizard._get_preview_template(), wizard._get_render_information(styles))
                let template = wizard.call("_get_preview_template", &[], &Object::new()).await?;
                let information = wizard.call("_get_render_information", &[styles.clone()], &Object::new()).await?;
                let preview = wizard
                    .model("ir.ui.view")
                    .call("_render_template", &[template_value(template)?, information_value(information)?], &Object::new())
                    .await?;
                let preview = match preview {
                    Ret::Value(preview) => preview,
                    _ => return Err(OdooError::internal("_render_template did not return a value")),
                };
                wizard.set("preview", preview).await?;
            } else {
                wizard.set("preview", v!(false)).await?;
            }
        }
        Ok(Ret::None)
    }
}

/// The template name returned by `_get_preview_template`.
fn template_value(template: Ret) -> OdooResult<Value> {
    match template {
        Ret::Value(template) => Ok(template),
        _ => Err(OdooError::internal("_get_preview_template did not return a value")),
    }
}

/// The values dict returned by `_get_render_information`.
fn information_value(information: Ret) -> OdooResult<Value> {
    match information {
        Ret::Value(information) => Ok(information),
        _ => Err(OdooError::internal("_get_render_information did not return a value")),
    }
}

odoo_orm::method! {
    /// `_get_preview_template(self)` (base_document_layout.py:109).
    async fn _get_preview_template(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        Ok(Ret::Value(v!("web.report_invoice_wizard_preview")))
    }
}

odoo_orm::method! {
    /// `_get_render_information(self, styles)` (base_document_layout.py:112).
    async fn _get_render_information(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let styles: Value = p.get("styles", null)?;
        p.done()?;
        recs.ensure_one()?;
        // preview_css = self._get_css_for_preview(styles, self.id)
        let preview_css = recs
            .call("_get_css_for_preview", &[styles.clone(), recs.id()?.to_value()], &Object::new())
            .await?;
        let preview_css = match preview_css {
            Ret::Value(preview_css) => preview_css,
            _ => return Err(OdooError::internal("_get_css_for_preview did not return a value")),
        };
        // Python carries the `is_html_empty` function in the values; the
        // port's qweb engine resolves its helpers by name, so only the
        // company and the preview css travel (see the status file).
        let mut information = Object::new();
        information.insert("company".to_string(), record_arg_value(recs)?);
        information.insert("preview_css".to_string(), preview_css);
        Ok(Ret::Value(Value::Object(information)))
    }
}

odoo_orm::method! {
    /// `_onchange_company_id(self)` (base_document_layout.py:122).
    async fn onchange_company_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        for wizard in recs.iter() {
            let company = wizard.recs("company_id").await?;
            wizard.set("logo", company.get("logo").await?).await?;
            wizard.set("report_header", company.get("report_header").await?).await?;
            // company_details and report_footer can store empty strings (set by the user)
            // or false (meaning the user didn't set a value). Since both are falsy values,
            // we use isinstance of string to differentiate them
            let company_report_footer = company.get("report_footer").await?;
            if company_report_footer.as_str().is_some() {
                wizard.set("report_footer", company_report_footer).await?;
            }
            let company_details = company.get("company_details").await?;
            if company_details.as_str().is_some() {
                wizard.set("company_details", company_details).await?;
            }
            wizard.set("paperformat_id", company.get("paperformat_id").await?).await?;
            wizard
                .set("external_report_layout_id", company.get("external_report_layout_id").await?)
                .await?;
            wizard.set("font", company.get("font").await?).await?;
            wizard.set("primary_color", company.get("primary_color").await?).await?;
            wizard.set("secondary_color", company.get("secondary_color").await?).await?;

            // wizard_layout = wizard.env["report.layout"].search(
            //     [('view_id.key', '=', wizard.company_id.external_report_layout_id.key)])
            let layout = company.recs("external_report_layout_id").await?;
            let key = if layout.is_empty() { null } else { layout.get("key").await? };
            let domain = v!([v!(["view_id.key", "=", key])]);
            let mut wizard_layout = wizard.model("report.layout").search(&domain, 0, None, None).await?;
            // wizard.report_layout_id = wizard_layout or wizard_layout.search([], limit=1)
            if wizard_layout.is_empty() {
                wizard_layout = wizard_layout.search(&v!([]), 0, Some(1), None).await?;
            }
            wizard
                .set(
                    "report_layout_id",
                    if wizard_layout.is_empty() {
                        v!(false)
                    } else {
                        wizard_layout.id()?.to_value()
                    },
                )
                .await?;

            let primary_color = wizard.get("primary_color").await?;
            if !primary_color.is_truthy() {
                let logo_primary = wizard.get("logo_primary_color").await?;
                wizard
                    .set(
                        "primary_color",
                        if logo_primary.is_truthy() { logo_primary } else { v!(DEFAULT_PRIMARY) },
                    )
                    .await?;
            }
            let secondary_color = wizard.get("secondary_color").await?;
            if !secondary_color.is_truthy() {
                let logo_secondary = wizard.get("logo_secondary_color").await?;
                wizard
                    .set(
                        "secondary_color",
                        if logo_secondary.is_truthy() { logo_secondary } else { v!(DEFAULT_SECONDARY) },
                    )
                    .await?;
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_onchange_custom_colors(self)` (base_document_layout.py:145).
    async fn onchange_custom_colors(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        for wizard in recs.iter() {
            let logo = wizard.get("logo").await?;
            let custom_colors = wizard.get("custom_colors").await?;
            if logo.is_truthy() && !custom_colors.is_truthy() {
                let logo_primary = wizard.get("logo_primary_color").await?;
                wizard
                    .set(
                        "primary_color",
                        if logo_primary.is_truthy() { logo_primary } else { v!(DEFAULT_PRIMARY) },
                    )
                    .await?;
                let logo_secondary = wizard.get("logo_secondary_color").await?;
                wizard
                    .set(
                        "secondary_color",
                        if logo_secondary.is_truthy() { logo_secondary } else { v!(DEFAULT_SECONDARY) },
                    )
                    .await?;
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_onchange_report_layout_id(self)` (base_document_layout.py:152).
    async fn onchange_report_layout_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        for wizard in recs.iter() {
            // wizard.external_report_layout_id = wizard.report_layout_id.view_id
            let view_id = wizard.recs("report_layout_id").await?.get("view_id").await?;
            wizard.set("external_report_layout_id", view_id).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_onchange_logo(self)` (base_document_layout.py:157).
    async fn onchange_logo(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        for wizard in recs.iter() {
            // It is admitted that if the user puts the original image back, it won't change colors
            let company = wizard.recs("company_id").await?;
            // at that point wizard.logo has been assigned the value present in DB
            let logo = wizard.get("logo").await?;
            let company_logo = company.get("logo").await?;
            let company_primary = company.get("primary_color").await?;
            let company_secondary = company.get("secondary_color").await?;
            if logo.py_eq(&company_logo) && company_primary.is_truthy() && company_secondary.is_truthy() {
                continue;
            }
            let logo_primary = wizard.get("logo_primary_color").await?;
            if logo_primary.is_truthy() {
                wizard.set("primary_color", logo_primary).await?;
            }
            let logo_secondary = wizard.get("logo_secondary_color").await?;
            if logo_secondary.is_truthy() {
                wizard.set("secondary_color", logo_secondary).await?;
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `extract_image_primary_secondary_colors(self, logo,
    /// white_threshold=225, mitigate=175)` (base_document_layout.py:171):
    /// identifies dominant colors.
    ///
    /// First resizes the original image to improve performance, then discards
    /// transparent colors and white-ish colors, then calls the averaging
    /// method twice to evaluate both primary and secondary colors.
    ///
    /// :param logo: logo to process
    /// :param white_threshold: arbitrary value defining the maximum value a color can reach
    /// :param mitigate: arbitrary value defining the maximum value a band can reach
    ///
    /// :return: a 2-value tuple with hex values of primary and secondary colors
    async fn extract_image_primary_secondary_colors(
        _recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let logo: Value = p.get("logo", null)?;
        let white_threshold: i64 = p.get("white_threshold", 225)?;
        let mitigate: i64 = p.get("mitigate", 175)?;
        p.done()?;
        let (primary, secondary) = extract_colors(&logo, white_threshold, mitigate)?;
        Ok(Ret::Value(Value::from((primary, secondary))))
    }
}

/// The body of `extract_image_primary_secondary_colors`, without the `self`
/// (the Python method is `@api.model` and never uses it).
fn extract_colors(logo: &Value, white_threshold: i64, mitigate: i64) -> OdooResult<(Value, Value)> {
    let no_colors = (v!(false), v!(false));
    // if not logo: return False, False
    if !logo.is_truthy() {
        return Ok(no_colors);
    }
    // if isinstance(logo, str): logo = BinaryBytes(base64.b64decode(logo)) — the
    // port decodes the base64 string (or takes the binary) here; a decoding
    // failure is caught like the Python `except Exception` below.
    let logo_bytes = match Vec::<u8>::from_value(logo) {
        Ok(bytes) => bytes,
        Err(_) => return Ok(no_colors),
    };

    // try:
    //     # Catches exceptions caused by logo not being an image
    //     image = tools.ImageProcess(logo.content).image
    // except Exception:
    //     return False, False
    if odoo_tools::image::ImageProcess::new(&logo_bytes, true).is_err() {
        return Ok(no_colors);
    }
    // if not image: return False, False — the port's `ImageProcess` keeps no
    // image for an empty source, an SVG or a WEBP (the same three conditions
    // as `ImageProcess::new`).
    if !image_process_has_image(&logo_bytes) {
        return Ok(no_colors);
    }
    // The decoded image of `ImageProcess::new` (the field is private): the
    // same decode + EXIF-orientation fix the constructor runs.
    let image = odoo_tools::image::image_fix_orientation(
        odoo_tools::image::binary_to_image(&logo_bytes)?,
        &logo_bytes,
    );

    // base_w, base_h = image.size
    // w = ceil(50 * base_w / base_h); h = 50
    let (base_w, base_h) = (image.width(), image.height());
    let w = ((50.0 * base_w as f64 / base_h as f64).ceil()) as u32;
    let h = 50;
    // Converts to RGBA (if already RGBA, this is a noop)
    let image_converted = image.to_rgba8();
    // image_resized = image_converted.resize((w, h), resample=Resampling.NEAREST)
    let image_resized = image::imageops::resize(&image_converted, w, h, image::imageops::FilterType::Nearest);
    // colors = [color for color in image_resized.getcolors(w * h) if ...] —
    // the histogram of the resized image; the order is deterministic
    // (sorted by the RGBA bytes; Pillow's getcolors order is unspecified).
    let mut counts: std::collections::BTreeMap<[u8; 4], u64> = std::collections::BTreeMap::new();
    for pixel in image_resized.pixels() {
        *counts.entry(pixel.0).or_insert(0) += 1;
    }
    let histogram: Vec<(u64, [u8; 4])> = counts.into_iter().map(|(rgba, count)| (count, rgba)).collect();
    primary_secondary_from_colors(histogram, white_threshold, mitigate as u8)
}

/// Whether `ImageProcess::new` keeps an image for this source: false for an
/// empty source, an SVG or a WEBP — the exact conditions the constructor
/// checks (`image.rs`).
fn image_process_has_image(source: &[u8]) -> bool {
    // don't process empty source or SVG
    if source.is_empty() || source.first() == Some(&b'<') {
        return false;
    }
    // don't process WEBP, but still verify its resolution like the other formats
    if source.len() >= 15 && &source[0..4] == b"RIFF" && &source[8..15] == b"WEBPVP8" {
        return false;
    }
    true
}

/// The pure second half of `extract_image_primary_secondary_colors`
/// (base_document_layout.py:206-231): filter the color histogram of the
/// resized logo, then pick the primary and secondary colors.
fn primary_secondary_from_colors(
    histogram: Vec<(u64, [u8; 4])>,
    white_threshold: i64,
    mitigate: u8,
) -> OdooResult<(Value, Value)> {
    // colors = [color for color in image_resized.getcolors(w * h)
    //           if not (color[1][0] > white_threshold and
    //                   color[1][1] > white_threshold and
    //                   color[1][2] > white_threshold) and color[1][3] > 0]
    let mut colors: Vec<(u64, [u8; 4])> = histogram
        .into_iter()
        .filter(|(_count, rgba)| {
            !(rgba[0] as i64 > white_threshold
                && rgba[1] as i64 > white_threshold
                && rgba[2] as i64 > white_threshold)
                && rgba[3] > 0
        })
        .collect();
    // if not colors: May happen when the whole image is white
    if colors.is_empty() {
        return Ok((v!(false), v!(false)));
    }
    // primary, remaining = tools.average_dominant_color(colors, mitigate=mitigate)
    let (primary, mut remaining) = odoo_tools::image::average_dominant_color(&mut colors, mitigate, 140)?;
    // secondary = tools.average_dominant_color(remaining, mitigate=mitigate)[0]
    //            if remaining else primary
    let secondary = if !remaining.is_empty() {
        odoo_tools::image::average_dominant_color(&mut remaining, mitigate, 140)?.0
    } else {
        primary
    };

    // Lightness and saturation are calculated here.
    // - If both colors have a similar lightness, the most colorful becomes primary
    // - When the difference in lightness is too great, the brightest color becomes primary
    let l_primary = odoo_tools::image::get_lightness(&primary);
    let l_secondary = odoo_tools::image::get_lightness(&secondary);
    let (primary, secondary) =
        if (l_primary < 0.2 && l_secondary < 0.2) || (l_primary >= 0.2 && l_secondary >= 0.2) {
            let s_primary = odoo_tools::image::get_saturation(&primary);
            let s_secondary = odoo_tools::image::get_saturation(&secondary);
            if s_primary < s_secondary {
                (secondary, primary)
            } else {
                (primary, secondary)
            }
        } else if l_secondary > l_primary {
            (secondary, primary)
        } else {
            (primary, secondary)
        };

    // return tools.rgb_to_hex(primary), tools.rgb_to_hex(secondary)
    Ok((
        v!(odoo_tools::image::rgb_to_hex(&primary)),
        v!(odoo_tools::image::rgb_to_hex(&secondary)),
    ))
}

odoo_orm::method! {
    /// `document_layout_save(self)` (base_document_layout.py:233): meant to be
    /// overridden.
    async fn document_layout_save(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        // return self.env.context.get('report_action') or {'type': 'ir.actions.act_window_close'}
        let report_action = recs.env().context().get("report_action").filter(|value| value.is_truthy());
        Ok(Ret::Value(
            report_action.cloned().unwrap_or_else(|| v!({"type": "ir.actions.act_window_close"})),
        ))
    }
}

/// The body of `_get_asset_style`.
async fn get_asset_style(recs: &Records) -> OdooResult<Value> {
    // company_styles = self.env['ir.qweb']._render('web.styles_company_report',
    //     {'company_ids': self}, raise_if_not_found=False)
    let company_ids = record_references(recs)?;
    let values = v!({"company_ids": company_ids});
    let styles = recs
        .model("ir.qweb")
        .call(
            "_render",
            &[v!("web.styles_company_report"), values],
            &vals! {"raise_if_not_found": false},
        )
        .await?;
    match styles {
        Ret::Value(styles) => Ok(styles),
        Ret::None => Ok(null),
        _ => Err(OdooError::internal("_render did not return a value")),
    }
}

odoo_orm::method! {
    /// `_get_asset_style(self)` (base_document_layout.py:237): compile the
    /// style template. It is a qweb template expecting company ids to
    /// generate all the code in one batch. We give a useless company_ids arg,
    /// but provide the PREVIEW_ID arg that will prepare the template for
    /// '_get_css_for_preview' processing later.
    ///
    /// :return:
    async fn _get_asset_style(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        let styles = get_asset_style(recs).await?;
        Ok(Ret::Value(styles))
    }
}

odoo_orm::method! {
    /// `_get_css_for_preview(self, scss, new_id)` (base_document_layout.py:251):
    /// compile the scss into css.
    async fn _get_css_for_preview(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let scss: Value = p.get("scss", null)?;
        let new_id: Value = p.get("new_id", null)?;
        p.done()?;
        let scss_str = scss.as_str().unwrap_or_default();

        // if not scss.strip(): return ""
        if scss_str.trim().is_empty() {
            return Ok(Ret::Value(v!("")));
        }
        let _ = new_id;
        // asset = ScssStylesheetAsset(None, inline='// css_for_preview')
        // css_code = asset.compile(scss)
        let css_code = odoo_addon_base::models::assetsbundle::compile_inline_scss(
            recs.env(),
            "// css_for_preview",
            scss_str,
        )?;
        // return Markup(css_code) if isinstance(scss, Markup) else css_code:
        // the port has no Markup marker, the css travels as a plain string
        Ok(Ret::Value(Value::from(css_code)))
    }
}

odoo_orm::method! {
    /// `_compute_empty_company_details(self)` (base_document_layout.py:262).
    /// In recent change when an html field is empty a <p> balise remains with
    /// a <br> in it, but when company details is empty we want to put the
    /// info of the company.
    async fn compute_empty_company_details(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = (args, kwargs);
        for record in recs.iter() {
            // record.is_company_details_empty = not html2plaintext(record.company_details or '')
            let company_details = record.get("company_details").await?;
            let plaintext =
                odoo_tools::mail::html2plaintext(company_details.as_str(), None, false);
            record.set("is_company_details_empty", plaintext.is_empty()).await?;
        }
        Ok(Ret::None)
    }
}

/// The classes of this file, for `extensions::defs()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(BaseDocumentLayout)]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn color(count: u64, rgba: [u8; 4]) -> (u64, [u8; 4]) {
        (count, rgba)
    }

    /// `tools.rgb_to_hex((r, g, b))` for the test expectations.
    fn rgb_to_hex_of(r: u8, g: u8, b: u8) -> String {
        odoo_tools::image::rgb_to_hex(&[r, g, b])
    }

    #[test]
    fn test_primary_secondary_from_colors_picks_red_and_its_dark_shade() {
        // a red-dominant logo: red is the dominant color, the darker red stays
        // secondary; no mitigation (brightest 170 <= 175) and no swap (the
        // lightnesses sit on both sides of the 0.2 limit, so only the second
        // comparison runs, and the secondary is not brighter)
        let histogram = vec![color(1, [170, 0, 0, 255]), color(1, [85, 0, 0, 255])];
        let (primary, secondary) = primary_secondary_from_colors(histogram, 225, 175).unwrap();
        assert_eq!(primary, v!(rgb_to_hex_of(170, 0, 0)));
        assert_eq!(secondary, v!(rgb_to_hex_of(85, 0, 0)));
    }

    #[test]
    fn test_primary_secondary_from_colors_filters_white_and_transparent() {
        // a white-ish histogram: everything is filtered out (whole image white)
        let histogram = vec![color(2, [255, 255, 255, 255]), color(1, [250, 250, 250, 0])];
        let (primary, secondary) = primary_secondary_from_colors(histogram, 225, 175).unwrap();
        assert_eq!(primary, v!(false));
        assert_eq!(secondary, v!(false));
        // transparent colors are dropped (alpha 0) even when not white-ish;
        // the only remaining color is both primary and secondary, mitigated to
        // 175 per band (brightest 200 > 175: `dominant / (brightest / 175)`)
        let histogram = vec![color(1, [10, 10, 10, 0]), color(1, [200, 0, 0, 255])];
        let (primary, secondary) = primary_secondary_from_colors(histogram, 225, 175).unwrap();
        assert_eq!(primary, v!(rgb_to_hex_of(175, 0, 0)));
        assert_eq!(secondary, v!(rgb_to_hex_of(175, 0, 0)));
    }

    #[test]
    fn test_primary_secondary_from_colors_single_color() {
        // one color only: primary == secondary, each band divided by
        // (brightest / 175) as the brightest band is above the mitigation
        let histogram = vec![color(5, [10, 200, 30, 255])];
        let (primary, secondary) = primary_secondary_from_colors(histogram, 225, 175).unwrap();
        assert_eq!(primary, v!(rgb_to_hex_of(8, 175, 26)));
        assert_eq!(secondary, v!(rgb_to_hex_of(8, 175, 26)));
    }

    #[test]
    fn test_extract_colors_falsy_and_invalid_logos() {
        // `if not logo: return False, False`
        assert_eq!(extract_colors(&v!(false), 225, 175).unwrap(), (v!(false), v!(false)));
        assert_eq!(extract_colors(&v!(""), 225, 175).unwrap(), (v!(false), v!(false)));
        // an SVG has no image in `ImageProcess` (web/tests
        // test_extract_primary_secondary_on_svg passes the raw SVG bytes)
        let svg = Value::binary(b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>");
        assert_eq!(extract_colors(&svg, 225, 175).unwrap(), (v!(false), v!(false)));
        // a non-image binary is caught by the `except Exception`
        assert_eq!(
            extract_colors(&Value::binary(b"not an image"), 225, 175).unwrap(),
            (v!(false), v!(false))
        );
        // an invalid base64 string as well (BinaryBytes(b64decode(...)))
        assert_eq!(
            extract_colors(&v!("!!!definitely not base64!!!"), 225, 175).unwrap(),
            (v!(false), v!(false))
        );
    }

    #[test]
    fn test_default_constants() {
        assert_eq!(DEFAULT_PRIMARY, "#000000");
        assert_eq!(DEFAULT_SECONDARY, "#000000");
    }

    #[tokio::test]
    async fn test_get_css_for_preview_compiles_the_scss() {
        use std::sync::Arc as StdArc;

        // the compile resolves `web/static/lib/bootstrap/scss` through the
        // addons_path: a temporary addons directory carries it for the test
        // (the config is a process-wide singleton -- the lock serializes the
        // mutating tests)
        static CONFIG_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _guard = CONFIG_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let temp = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(temp.path().join("web/static/lib/bootstrap/scss")).unwrap();
        let saved = odoo::config::config().addons_path.clone();
        odoo::config::update_config(|cfg| {
            cfg.addons_path = vec![temp.path().to_string_lossy().into_owned()]
        });

        // `_get_css_for_preview` is a @api.model method that never touches the
        // record: a scratch model with the one method, on a detached registry
        let mut class =
            odoo_orm::model_class::ModelClass::new("base.document.layout", ModelMeta::new("base.document.layout"));
        class.methods.insert(
            "_get_css_for_preview".to_string(),
            StdArc::new(odoo_orm::model_class::MethodChain::from_methods(vec![Method::new(
                "_get_css_for_preview",
                _get_css_for_preview,
            )])),
        );
        let mut registry = odoo_orm::registry::Registry::init("web-bdl-test", Vec::new());
        registry.set_model("base.document.layout", StdArc::new(class));
        let env = odoo_orm::environments::Environment::detached(StdArc::new(registry));
        let recs = env.model("base.document.layout");

        // if not scss.strip(): return ""
        let ret = recs.call("_get_css_for_preview", &[v!("   "), v!(1)], &Object::new()).await.unwrap();
        let Ret::Value(empty) = ret else { panic!("expected a value") };

        // asset = ScssStylesheetAsset(None, inline='// css_for_preview');
        // css_code = asset.compile(scss): the variable is evaluated
        let ret = recs
            .call(
                "_get_css_for_preview",
                &[v!("$c: red; h1 { color: $c; }"), v!(1)],
                &Object::new(),
            )
            .await
            .unwrap();
        let Ret::Value(compiled) = ret else { panic!("expected a value") };

        // a scss syntax error surfaces (CompileError -> OdooError)
        let errored = recs
            .call("_get_css_for_preview", &[v!(".a { color: ; }"), v!(1)], &Object::new())
            .await
            .is_err();

        // restore the config before the assertions
        odoo::config::update_config(|cfg| cfg.addons_path = saved);
        assert_eq!(empty, v!(""));
        assert!(
            compiled.as_str().unwrap_or_default().starts_with("h1 {\n  color: red;\n}"),
            "{compiled}"
        );
        assert!(errored);
    }
}
