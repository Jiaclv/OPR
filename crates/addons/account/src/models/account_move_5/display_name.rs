//! `_get_move_display_name` of `account.move`
//! (`odoo/addons/account/models/account_move.py` lines 5530-5568).

use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::{call_value, shorten_text};

method! {
    /// `_get_move_display_name(self, show_ref=False)` (account_move.py:5530):
    /// helper to get the display name of an invoice depending of its type.
    pub async fn _get_move_display_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let show_ref: bool = p.get("show_ref", false)?;
        p.done()?;
        recs.ensure_one()?;
        let display_residual = recs.env().context().get("name_as_amount_residual").cloned();
        if recs
            .env()
            .context()
            .get("name_as_amount_total")
            .map_or(false, |value| value.is_truthy())
            || display_residual.as_ref().map_or(false, |value| value.is_truthy())
        {
            let amount = if display_residual.as_ref().map_or(false, |value| value.is_truthy()) {
                recs.get("amount_residual").await?
            } else {
                recs.get("amount_total").await?
            };
            // currency_amount = self.currency_id.format(amount)
            let currency_amount = call_value(
                recs
                    .recs("currency_id")
                    .await?
                    .call("format", &[amount], &Object::new())
                    .await?,
            )
            .to_string();
            let state = recs.get("state").await?;
            if super::quick_edit::is_sale_document(recs, true).await? && state == v!("posted") {
                let ref_ = recs.get("ref").await?;
                let ref_part = if ref_.is_truthy() { format!(" - {ref_}") } else { String::new() };
                let name = recs.get("name").await?;
                return Ok(Ret::Value(Value::from(format!(
                    "{}{} at {}",
                    name.to_string(),
                    ref_part,
                    currency_amount
                ))));
            }
            let label = if super::quick_edit::is_purchase_document(recs, true).await? {
                let ref_ = recs.get("ref").await?;
                let name = recs.get("name").await?;
                // (self.ref or self.name or "")
                if ref_.is_truthy() {
                    ref_.to_string()
                } else if name.is_truthy() {
                    name.to_string()
                } else {
                    String::new()
                }
            } else {
                let name = recs.get("name").await?;
                if name.is_truthy() {
                    name.to_string()
                } else {
                    String::new()
                }
            };
            if !label.is_empty() {
                if state == v!("draft") {
                    return Ok(Ret::Value(Value::from(format!("{label} at {currency_amount} (Draft)"))));
                }
                return Ok(Ret::Value(Value::from(format!("{label} at {currency_amount}"))));
            }
            return Ok(Ret::Value(Value::from(format!("Draft ({currency_amount})"))));
        }

        let mut name = String::new();
        let state = recs.get("state").await?;
        if state == v!("draft") {
            let move_type = recs.get("move_type").await?.to_string();
            name += match move_type.as_str() {
                "out_invoice" => "Draft Invoice",
                "out_refund" => "Draft Credit Note",
                "in_invoice" => "Draft Bill",
                "in_refund" => "Draft Vendor Credit Note",
                "out_receipt" => "Draft Sales Receipt",
                "in_receipt" => "Draft Purchase Receipt",
                "entry" => "Draft Entry",
                _ => return Err(OdooError::internal(format!("KeyError: '{move_type}'"))),
            };
        }
        let move_name = recs.get("name").await?;
        if move_name.is_truthy() && move_name != v!("/") {
            name = format!("{} {}", name, move_name.to_string()).trim().to_string();
            if recs.env().context().get("input_full_display_name").map_or(false, Value::is_truthy) {
                let partner = recs.recs("partner_id").await?;
                if !partner.is_empty() {
                    name += &format!(", {}", partner.get("name").await?.to_string());
                }
                let date = recs.get("date").await?;
                if date.is_truthy() {
                    // format_date(self.env, self.date) — the env lang
                    // resolution (`odoo.tools.misc.get_lang`) is not ported
                    // yet; the port formats with the default en_US patterns.
                    let formatted = odoo_tools::misc::lang::format_date(
                        &date,
                        &odoo_tools::misc::lang::LangInfo::default_en_us(),
                        None,
                    )?;
                    name += &format!(", {formatted}");
                }
            }
        }
        let ref_ = recs.get("ref").await?;
        if show_ref && ref_.is_truthy() {
            name += &format!(" ({})", shorten_text(&ref_.to_string(), 50));
        }
        Ok(Ret::Value(Value::from(name)))
    }
}
