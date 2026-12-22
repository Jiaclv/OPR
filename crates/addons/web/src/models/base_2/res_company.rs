//! Port of the `res.company` extension of `odoo/addons/web/models/models.py`
//! (unit web-base-2, Python lines 2489-2523): keeping the company report
//! style asset up to date when a style field changes.

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::method::{Params, Ret};
use odoo_orm::prelude::*;

use super::shared::{as_object, call_value};

/// The fields whose change updates the report style asset
/// (`style_fields`, models.py:2495 and 2502).
const STYLE_FIELDS: [&str; 5] =
    ["external_report_layout_id", "font", "primary_color", "secondary_color", "report_tables_id"];

method! {
    /// `create(vals_list)` (models.py:2493): create the companies, then
    /// update the style asset when one of the values touches a style field
    /// (the registered method).
    pub(crate) async fn create(
        recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list: Vec<Value> = p.get("vals_list", Vec::new())?;
        p.done()?;
        let companies = cx.call_super(recs, args, kwargs).await?;
        if vals_list.iter().any(|values| {
            let values = as_object(values.clone());
            STYLE_FIELDS.iter().any(|field| values.contains_key(*field))
        }) {
            update_asset_style_impl(recs).await?;
        }
        Ok(companies)
    }
}

method! {
    /// `write(vals)` (models.py:2500): write the values, then update the
    /// style asset when one of them touches a style field (the registered
    /// method).
    pub(crate) async fn write(
        recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals = as_object(p.get("vals", v!({}))?);
        p.done()?;
        let res = cx.call_super(recs, args, kwargs).await?;
        if STYLE_FIELDS.iter().any(|field| vals.contains_key(*field)) {
            update_asset_style_impl(recs).await?;
        }
        Ok(res)
    }
}

method! {
    /// `_get_asset_style_raw(self)` (models.py:2507): the rendered style of
    /// every company — one bundle for everyone, so this method necessarily
    /// updates the style for every company at once (the registered method).
    pub(crate) async fn get_asset_style_raw(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx
    ) -> OdooResult<Ret>
    {
        p_no_args(args, kwargs)?;
        Ok(Ret::Value(get_asset_style_raw_impl(recs).await?))
    }
}

/// The body of `_get_asset_style_raw`: the raw bytes of the rendered
/// `web.styles_company_report` template.
async fn get_asset_style_raw_impl(recs: &Records) -> OdooResult<Value> {
    // company_ids = self.sudo().search([])
    let company_ids = recs.sudo(true).search(&v!([]), 0, None, None).await?;
    // company_styles = self.env['ir.qweb']._render('web.styles_company_report',
    //     {'company_ids': company_ids}, raise_if_not_found=False)
    // — the recordset travels as ids (contract §13; the style template
    // iterates the companies)
    let company_ids = Value::from(company_ids.int_ids()?);
    let styles = call_value(
        &recs.model("ir.qweb"),
        "_render",
        &[v!("web.styles_company_report"), v!({"company_ids": company_ids})],
        &vals!({"raise_if_not_found": false}),
    )
    .await?;
    // return BinaryBytes(company_styles.encode())
    Ok(Value::binary(styles.to_string().into_bytes()))
}

method! {
    /// `_update_asset_style(self)` (models.py:2516): write the rendered
    /// style into the `web.asset_styles_company_report` attachment when it
    /// changed (the registered method).
    pub(crate) async fn update_asset_style(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx
    ) -> OdooResult<Ret>
    {
        p_no_args(args, kwargs)?;
        update_asset_style_impl(recs).await?;
        Ok(Ret::None)
    }
}

/// The body of `_update_asset_style`.
async fn update_asset_style_impl(recs: &Records) -> OdooResult<()> {
    let Some(asset_attachment) = recs.env().ref_("web.asset_styles_company_report", false).await? else {
        return Ok(());
    };
    let asset_attachment = asset_attachment.sudo(true);
    let data = get_asset_style_raw_impl(recs).await?;
    let current = asset_attachment.get("raw").await?;
    if !data.py_eq(&current) {
        asset_attachment.set("raw", data).await?;
    }
    Ok(())
}

/// The two methods above take no argument (a `TypeError` when given one).
fn p_no_args(args: &[Value], kwargs: &Object) -> OdooResult<()> {
    let p = Params::new(args, kwargs);
    p.done()
}
