//! Port of `odoo/addons/account/models/account_move.py` lines 4504-4572 (unit
//! account-mdl-account_move_4): the payment reference methods of
//! `AccountMove` (RF creditor references, the Odoo and Number formats).
//!
//! The two ISO methods call
//! `odoo.addons.account.tools.structured_reference.format_structured_reference_iso`,
//! whose module has no porting unit and depends on the third-party
//! `python-stdnum` (ISO 11649 mod-97-10 check digits): those call sites stay
//! `todo!()`.

use odoo::prelude::*;

use odoo_orm::method::{Params, Ret};
use odoo_orm::records::Records;

use super::ret_value;

/// `journal_identifier` (account_move.py:4512): the journal code when it is
/// plain ASCII alphanumeric, else the journal id.
async fn journal_identifier(recs: &Records) -> OdooResult<String> {
    let journal = recs.recs("journal_id").await?;
    let code = journal.get("code").await?;
    let is_identifier = code
        .as_str()
        .map(|code| code.is_ascii() && code.chars().all(|c| c.is_ascii_alphanumeric()))
        .unwrap_or(false);
    if is_identifier {
        Ok(code.to_string())
    } else {
        Ok(journal.id()?.to_value().to_string())
    }
}

/// `str(n).zfill(6)` — the zero-padded decimal form of ``n``.
fn zfill(n: &str, width: usize) -> String {
    format!("{n:0>width$}")
}

/// Python `s[-21:]`: the last 21 characters (or the whole string).
fn tail(s: &str, width: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() > width {
        chars[chars.len() - width..].iter().collect()
    } else {
        s.to_string()
    }
}

odoo_orm::method! {
    /// `_get_invoice_reference_euro_invoice()` (account_move.py:4504): this
    /// computes the reference based on the RF Creditor Reference. The data of
    /// the reference is the journal short code and the database id number of
    /// the invoice. For instance, if a journal code is INV and an invoice is
    /// issued with id 37, the check number is 67 so the reference will be
    /// 'RF67 INV0 0003 7'.
    pub(crate) async fn _get_invoice_reference_euro_invoice(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let journal_identifier = journal_identifier(recs).await?;
        // Python: `format_structured_reference_iso(f'{journal_identifier}{str(self.id).zfill(6)}')`
        let number = format!("{journal_identifier}{}", zfill(&recs.id()?.to_value().to_string(), 6));
        todo!(
            "TODO(port): account_move.py:4513 uses account.tools.structured_reference.format_structured_reference_iso \
             (python-stdnum ISO 11649 mod-97-10 check digits; the tools module has no porting unit and the dependency is not in the workspace); \
             the number to format is {number:?}"
        )
    }
}

odoo_orm::method! {
    /// `_get_invoice_reference_euro_partner()` (account_move.py:4515): this
    /// computes the reference based on the RF Creditor Reference. The data of
    /// the reference is the user defined reference of the partner or the
    /// database id number of the parter. For instance, if an invoice is
    /// issued for the partner with internal reference 'food buyer 654', the
    /// digits will be extracted and used as the data. This will lead to a
    /// check number equal to 00 and the reference will be 'RF00 654'. If no
    /// reference is set for the partner, its id in the database will be used.
    pub(crate) async fn _get_invoice_reference_euro_partner(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let journal_identifier = journal_identifier(recs).await?;
        let partner = recs.recs("partner_id").await?;
        // Python: `partner_ref_nr = re.sub(r'\D', '', partner_ref or '')[-21:] or str(self.partner_id.id)[-21:]`
        let partner_ref = partner.get("ref").await?;
        let digits: String = partner_ref
            .as_str()
            .unwrap_or("")
            .chars()
            .filter(|c| c.is_ascii_digit())
            .collect();
        let partner_ref_nr = {
            let digits = tail(&digits, 21);
            if digits.is_empty() {
                tail(&partner.id()?.to_value().to_string(), 21)
            } else {
                digits
            }
        };
        // Python: `partner_ref_nr = f'{journal_identifier}{partner_ref_nr}'[-21:]`
        let partner_ref_nr = tail(&format!("{journal_identifier}{partner_ref_nr}"), 21);
        todo!(
            "TODO(port): account_move.py:4531 uses account.tools.structured_reference.format_structured_reference_iso \
             (python-stdnum ISO 11649 mod-97-10 check digits; the tools module has no porting unit and the dependency is not in the workspace); \
             the number to format is {partner_ref_nr:?}"
        )
    }
}

odoo_orm::method! {
    /// `_get_invoice_reference_number_invoice()` (account_move.py:4533): this
    /// computes the reference based on the Number format. Return the number
    /// of the invoice, defined on the journal sequence.
    pub(crate) async fn _get_invoice_reference_number_invoice(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `ref = self._get_invoice_reference_odoo_invoice() or ''`
        let ref_value = ret_value(
            recs.call("_get_invoice_reference_odoo_invoice", &[], &Object::new()).await?,
            "_get_invoice_reference_odoo_invoice",
        )?;
        let reference = ref_value.to_string();
        Ok(Ret::Value(Value::from(
            reference.chars().filter(|c| c.is_ascii_digit()).collect::<String>(),
        )))
    }
}

odoo_orm::method! {
    /// `_get_invoice_reference_number_partner()` (account_move.py:4540): this
    /// computes the reference based on the Number format. The data used is
    /// the reference set on the partner or its database id otherwise. For
    /// instance if the reference of the customer is 'customer 97', the
    /// reference will be '97'.
    pub(crate) async fn _get_invoice_reference_number_partner(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `ref = self._get_invoice_reference_odoo_partner()`
        let ref_value = ret_value(
            recs.call("_get_invoice_reference_odoo_partner", &[], &Object::new()).await?,
            "_get_invoice_reference_odoo_partner",
        )?;
        let reference = ref_value.to_string();
        Ok(Ret::Value(Value::from(
            reference.chars().filter(|c| c.is_ascii_digit()).collect::<String>(),
        )))
    }
}

odoo_orm::method! {
    /// `_get_invoice_reference_odoo_invoice()` (account_move.py:4549): this
    /// computes the reference based on the Odoo format. We simply return the
    /// number of the invoice, defined on the journal sequence.
    pub(crate) async fn _get_invoice_reference_odoo_invoice(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        Ok(Ret::Value(recs.get("name").await?))
    }
}

odoo_orm::method! {
    /// `_get_invoice_reference_odoo_partner()` (account_move.py:4557): this
    /// computes the reference based on the Odoo format. The data used is the
    /// reference set on the partner or its database id otherwise. For
    /// instance if the reference of the customer is 'dumb customer 97', the
    /// reference will be 'CUST/dumb customer 97'.
    pub(crate) async fn _get_invoice_reference_odoo_partner(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let partner = recs.recs("partner_id").await?;
        let partner_ref = partner.get("ref").await?;
        // Python: `ref = self.partner_id.ref or str(self.partner_id.id)`
        let reference = if partner_ref.is_truthy() {
            partner_ref.to_string()
        } else {
            partner.id()?.to_value().to_string()
        };
        Ok(Ret::Value(Value::from(format!("CUST/{reference}"))))
    }
}

odoo_orm::method! {
    /// `_get_invoice_computed_reference()` (account_move.py:4567): the
    /// reference of the format the journal configures
    /// (`invoice_reference_model` x `invoice_reference_type`).
    pub(crate) async fn _get_invoice_computed_reference(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let journal = recs.recs("journal_id").await?;
        let model = journal.get("invoice_reference_model").await?.to_string();
        let reference_type = journal.get("invoice_reference_type").await?.to_string();
        // Python: `ref_function = getattr(self, f'_get_invoice_reference_{model}_{type}', None)`
        let method_name = format!("_get_invoice_reference_{model}_{reference_type}");
        if recs.class().method_chain(&method_name).is_none() {
            return Err(OdooError::user(
                "The combination of reference model and reference type on the journal is not implemented",
            ));
        }
        let reference = ret_value(
            recs.call(&method_name, &[], &Object::new()).await?,
            &method_name,
        )?;
        Ok(Ret::Value(reference))
    }
}

// The pure string helpers of the range are tested here; the ISO formatting
// itself is a `todo!` (python-stdnum).
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_zfill_pads_to_the_width() {
        // Python: str(37).zfill(6) -> '000037'
        assert_eq!(zfill("37", 6), "000037");
        assert_eq!(zfill("1234567", 6), "1234567");
        assert_eq!(zfill("", 6), "000000");
    }

    #[test]
    fn test_tail_keeps_the_last_characters() {
        // Python: 'CUST/abcdefghij0123456789'[-21:]
        assert_eq!(tail("CUST/abcdefghij0123456789", 21), "/abcdefghij0123456789");
        assert_eq!(tail("654", 21), "654");
        assert_eq!(tail("", 21), "");
        // a 21-character string is unchanged
        assert_eq!(tail("012345678901234567890", 21), "012345678901234567890");
    }
}
