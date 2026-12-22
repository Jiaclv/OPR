//! `res_partner.py` -- the compute, constrains and onchange methods of
//! `ResPartner` whose `def` lies in lines 132-1399 (unit base-res-partner):
//! application statistics (412), street split (428), avatars (432-472),
//! complete name (474-491), lang (494-501), languages count (504), timezone
//! offset (510), salesperson (515), main user (522), partner share (539),
//! same-VAT partner (547), VAT label (577), address type label (581),
//! address computes (592-609), commercial partner (604), checks (612-627),
//! onchanges (630-657), formatted email (660-690), barcode (693-709),
//! users email (712), has VAT (960-966), is company / is public (969-983)
//! and the display name (1193-1226).

use std::sync::LazyLock;

use odoo::prelude::*;
use odoo_orm::fields_selection;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_orm::records::ContextReplace;

use super::address::str_or_empty;
use super::{eu_extra_vat_code, ret_value};

/// `ResPartner._complete_name_displayed_types` (res_partner.py:284): the
/// partner types that must be added to a partner's complete name.
const COMPLETE_NAME_DISPLAYED_TYPES: &[&str] = &["invoice", "delivery", "other"];

method! {
    /// `_compute_application_statistics(self)` (res_partner.py:412).
    pub async fn _compute_application_statistics(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let result = ret_value(
            recs.call("_compute_application_statistics_hook", &[], &Object::new()).await?,
            "_compute_application_statistics_hook",
        )?;
        for p in recs.iter() {
            // Python: `result.get(p.id, [])` -- the hook keys its dict by ids
            let key = p.id()?.as_i64().map(|id| id.to_string()).unwrap_or_default();
            let value = result
                .as_object()
                .and_then(|object| object.get(&key))
                .cloned()
                .unwrap_or_else(|| v!([]));
            p.set("application_statistics", value).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_application_statistics_hook(self)` (res_partner.py:417).
    ///
    /// Hook for override, as overriding compute method does not update
    /// cache accordingly. All overrides receive False instead of previously
    /// assigned value.
    pub async fn _compute_application_statistics_hook(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `return defaultdict(list)`
        Ok(Ret::Value(v!({})))
    }
}

method! {
    /// `_get_street_split(self)` (res_partner.py:428).
    pub async fn _get_street_split(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let street = recs.get("street").await?;
        let street = if street.is_truthy() { street.as_str().unwrap_or_default() } else { "" };
        // odoo.tools.business_data.street_split
        let parts = odoo_tools::business_data::street_split(street);
        Ok(Ret::Value(Value::Object(
            parts.into_iter().map(|(key, value)| (key, Value::from(value))).collect(),
        )))
    }
}

method! {
    /// `_compute_avatar_1920(self)` (res_partner.py:432).
    pub async fn _compute_avatar_1920(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        cx.call_super(recs, args, kwargs).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_avatar_1024(self)` (res_partner.py:436).
    pub async fn _compute_avatar_1024(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        cx.call_super(recs, args, kwargs).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_avatar_512(self)` (res_partner.py:440).
    pub async fn _compute_avatar_512(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        cx.call_super(recs, args, kwargs).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_avatar_256(self)` (res_partner.py:444).
    pub async fn _compute_avatar_256(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        cx.call_super(recs, args, kwargs).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_avatar_128(self)` (res_partner.py:448).
    pub async fn _compute_avatar_128(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        cx.call_super(recs, args, kwargs).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_avatar(self, avatar_field, image_field)` (res_partner.py:451).
    pub async fn _compute_avatar(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let avatar_field: String = p.get("avatar_field", String::new())?;
        let image_field: String = p.get("image_field", String::new())?;
        p.done()?;
        let partners_with_internal_user = recs
            .filtered(|partner| {
                Box::pin(async move {
                    if partner.get("type").await?.as_str() == Some("contact") {
                        return Ok(true);
                    }
                    let users = partner.recs("user_ids").await?;
                    for user in users.iter() {
                        if !user.get("share").await?.is_truthy() {
                            return Ok(true);
                        }
                    }
                    Ok(false)
                })
            })
            .await?;
        // Python: `super(ResPartner, partners_with_internal_user)._compute_avatar(...)`
        let super_args = [Value::from(avatar_field.as_str()), Value::from(image_field.as_str())];
        cx.call_super(&partners_with_internal_user, &super_args, &Object::new()).await?;

        let partners_without_image = recs
            .difference(&partners_with_internal_user)?
            .filtered(|partner| {
                let image_field = image_field.clone();
                Box::pin(async move { Ok(!partner.get(&image_field).await?.is_truthy()) })
            })
            .await?;

        // Python: `tools.groupby(partners_without_image, key=..._avatar_get_placeholder_path())`
        // -- consecutive records with the same placeholder path
        let mut groups: Vec<(String, Vec<Id>)> = Vec::new();
        for partner in partners_without_image.iter() {
            let path = ret_value(
                partner.call("_avatar_get_placeholder_path", &[], &Object::new()).await?,
                "_avatar_get_placeholder_path",
            )?
            .to_string();
            match groups.last_mut() {
                Some((key, ids)) if *key == path => ids.push(partner.id()?),
                _ => groups.push((path, vec![partner.id()?])),
            }
        }
        for (_, ids) in groups {
            let group_partners = recs.model("res.partner").browse(ids);
            let first = group_partners.at(0)?;
            let placeholder = ret_value(
                first.call("_avatar_get_placeholder", &[], &Object::new()).await?,
                "_avatar_get_placeholder",
            )?;
            group_partners.set(&avatar_field, placeholder).await?;
        }

        let with_image = recs
            .difference(&partners_with_internal_user)?
            .difference(&partners_without_image)?;
        for partner in with_image.iter() {
            let image = partner.get(&image_field).await?;
            partner.set(&avatar_field, image).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_avatar_get_placeholder_path(self)` (res_partner.py:463).
    pub async fn _avatar_get_placeholder_path(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        if recs.get("is_company").await?.is_truthy() {
            return Ok(Ret::Value(v!("base/static/img/avatar_placeholder_company.png")));
        }
        match recs.get("type").await?.as_str() {
            Some("delivery") => return Ok(Ret::Value(v!("base/static/img/avatar_placeholder_delivery.png"))),
            Some("invoice") => return Ok(Ret::Value(v!("base/static/img/avatar_placeholder_invoice.png"))),
            Some("other") => return Ok(Ret::Value(v!("base/static/img/avatar_placeholder_other.png"))),
            _ => {}
        }
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `_get_complete_name(self)` (res_partner.py:474).
    pub async fn _get_complete_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let type_field = recs.class().get_field("type")?;
        let selection = fields_selection::selection_description_selection(type_field, recs).await?;
        let type_description: Object =
            selection.into_iter().map(|(key, label)| (key, Value::from(label))).collect();

        let mut name = str_or_empty(recs.get("name").await?).to_string();
        let parent = recs.recs("parent_id").await?;
        if !parent.is_empty() {
            let type_ = recs.get("type").await?;
            if name.is_empty()
                && type_.as_str().is_some_and(|type_| COMPLETE_NAME_DISPLAYED_TYPES.contains(&type_))
            {
                // Python: `type_description[self.type]` -- a KeyError for an
                // unknown type; the port raises the internal equivalent
                let label = type_
                    .as_str()
                    .and_then(|type_| type_description.get(type_))
                    .ok_or_else(|| OdooError::internal(format!("KeyError: {}", type_.py_repr())))?;
                name = label.to_string();
            }
            let hide_company = recs.env().context().get("partner_display_name_hide_company").is_some_and(Value::is_truthy);
            let is_company = recs.get("is_company").await?;
            if !is_company.is_truthy() && !hide_company {
                let company_name = recs.get("commercial_company_name").await?;
                let company_name = if company_name.is_truthy() {
                    company_name.to_string()
                } else {
                    // Python: `self.sudo().parent_id.name`
                    recs.sudo(true).recs("parent_id").await?.get("name").await?.to_string()
                };
                name = format!("{company_name}, {name}");
            }
        }
        Ok(Ret::Value(Value::from(name.trim())))
    }
}

method! {
    /// `_compute_complete_name(self)` (res_partner.py:489).
    pub async fn _compute_complete_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for partner in recs.iter() {
            // Python: `partner.with_context({})._get_complete_name()` -- the
            // context is cleared
            let cleared = partner.with_context(ContextReplace(Object::new()));
            let name = ret_value(cleared.call("_get_complete_name", &[], &Object::new()).await?, "_get_complete_name")?;
            partner.set("complete_name", name).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_lang(self)` (res_partner.py:494).
    ///
    /// While creating / updating child contact, take the parent lang by
    /// default if any. 0therwise, fallback to default context / DB lang
    pub async fn _compute_lang(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for partner in recs.iter() {
            let parent = partner.recs("parent_id").await?;
            let lang = if !parent.is_empty() {
                let parent_lang = parent.get("lang").await?;
                if parent_lang.is_truthy() {
                    parent_lang
                } else {
                    default_lang(&partner).await?
                }
            } else if !partner.get("lang").await?.is_truthy() {
                default_lang(&partner).await?
            } else {
                partner.get("lang").await?
            };
            partner.set("lang", lang).await?;
        }
        Ok(Ret::None)
    }
}

/// `partner.default_get(['lang']).get('lang') or partner.env.lang`.
async fn default_lang(partner: &Records) -> OdooResult<Value> {
    let defaults = partner.call("default_get", &[v!(["lang"])], &Object::new()).await?;
    let defaults = ret_value(defaults, "default_get")?;
    let lang = defaults.get("lang").cloned().unwrap_or(Value::Null);
    if lang.is_truthy() {
        return Ok(lang);
    }
    // Python: `partner.env.lang` -- `None` when no language is set
    Ok(partner.env().lang().await?.map(Value::from).unwrap_or(Value::Null))
}

method! {
    /// `_compute_active_lang_count(self)` (res_partner.py:504).
    pub async fn _compute_active_lang_count(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let installed = recs.model("res.lang").call("get_installed", &[], &Object::new()).await?;
        let lang_count: i64 = match installed {
            Ret::Value(value) => value.len().unwrap_or(0) as i64,
            Ret::Records(records) => records.len() as i64,
            Ret::None => 0,
        };
        for partner in recs.iter() {
            partner.set("active_lang_count", lang_count).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_tz_offset(self)` (res_partner.py:510).
    pub async fn _compute_tz_offset(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        // Python: `datetime.datetime.now(ZoneInfo(partner.tz or 'UTC')).strftime('%z')`
        todo!("TODO(port): res_partner.py:512 needs zoneinfo (chrono-tz), which is not a dependency of this unit yet")
    }
}

method! {
    /// `_compute_user_id(self)` (res_partner.py:515).
    ///
    /// Synchronize sales rep with parent if partner is a person
    pub async fn _compute_user_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let targets = recs
            .filtered(|partner| {
                Box::pin(async move {
                    let user_id = partner.recs("user_id").await?;
                    let is_company = partner.get("is_company").await?;
                    let parent_user = partner.recs("parent_id").await?.recs("user_id").await?;
                    Ok(user_id.is_empty() && !is_company.is_truthy() && !parent_user.is_empty())
                })
            })
            .await?;
        for partner in targets.iter() {
            let parent_user = partner.recs("parent_id").await?.recs("user_id").await?;
            let value = if parent_user.is_empty() { Value::Null } else { parent_user.id()?.to_value() };
            partner.set("user_id", value).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_main_user_id(self)` (res_partner.py:522).
    pub async fn _compute_main_user_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let mut partners = recs.clone();
        let own = partners.intersect(&recs.env().user().recs("partner_id").await?)?;
        if !own.is_empty() {
            own.set("main_user_id", recs.env().user().id()?.to_value()).await?;
            partners = partners.difference(&own)?;
        }
        let active_users = partners.recs("user_ids").await?.filtered_field("active").await?;
        for partner in partners.iter() {
            let users = partner.recs("user_ids").await?.intersect(&active_users)?;
            if users.is_empty() {
                // Special case for OdooBot as its user might be archived.
                let partner_root = xmlid_to_res_id(recs, "base.partner_root").await?;
                if partner.id()?.as_i64() == Some(partner_root) {
                    let user_root = xmlid_to_res_id(recs, "base.user_root").await?;
                    partner.set("main_user_id", user_root).await?;
                    continue;
                }
            }
            // Python: `users.sorted(lambda u: (not u.share, -u.id), reverse=True)[:1]`
            let first = users
                .sorted_by(
                    |user| async move {
                        let share = user.get("share").await?;
                        let id = user.id()?.as_i64().unwrap_or(0);
                        Ok(v!([!share.is_truthy(), -id]))
                    },
                    true,
                )
                .await?;
            let value = if first.is_empty() { Value::Null } else { first.id()?.to_value() };
            partner.set("main_user_id", value).await?;
        }
        Ok(Ret::None)
    }
}

/// `self.env["ir.model.data"]._xmlid_to_res_id(xml_id)`.
async fn xmlid_to_res_id(recs: &Records, xml_id: &str) -> OdooResult<i64> {
    let ret = recs
        .model("ir.model.data")
        .call("_xmlid_to_res_id", &[Value::from(xml_id)], &Object::new())
        .await?;
    ret_value(ret, "_xmlid_to_res_id")?
        .to_i64()
        .ok_or_else(|| OdooError::internal(format!("_xmlid_to_res_id({xml_id:?}) did not return an id")))
}

method! {
    /// `_compute_partner_share(self)` (res_partner.py:539).
    pub async fn _compute_partner_share(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let super_partner = recs
            .model("res.users")
            .browse(odoo::init::SUPERUSER_ID)
            .recs("partner_id")
            .await?;
        // Python: `if super_partner in self:`
        if recs.contains(&super_partner)? {
            super_partner.set("partner_share", false).await?;
        }
        for partner in recs.difference(&super_partner)?.iter() {
            let user_ids = partner.recs("user_ids").await?;
            // `not partner.user_ids or not any(not user.share for user in partner.user_ids)`
            let mut all_share = user_ids.is_empty();
            for user in user_ids.iter() {
                if user.get("share").await?.is_truthy() {
                    all_share = false;
                    break;
                }
            }
            partner.set("partner_share", all_share).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_same_vat_partner_id(self)` (res_partner.py:547).
    pub async fn _compute_same_vat_partner_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for partner in recs.iter() {
            // use _origin to deal with onchange()
            let partner_id = partner.origin().id()?.as_i64();
            // active_test = False because if a partner has been deactivated you still want to raise the error,
            // so that you can reactivate it instead of creating a new one, which would lose its history.
            let partner_model = partner.with_context(vals! {"active_test": false}).sudo(true);
            let vat = partner.get("vat").await?;
            let mut vats = vec![vat.clone()];

            let country = partner.recs("country_id").await?;
            let has_vat = partner.get("has_vat").await?;
            if has_vat.is_truthy() && !country.is_empty() {
                let group_codes = country.get("country_group_codes").await?;
                let has_eu_prefix = group_codes
                    .as_slice()
                    .unwrap_or_default()
                    .iter()
                    .any(|code| code.as_str() == Some("EU_PREFIX"));
                if has_eu_prefix {
                    let starts_with_prefix = starts_with_two_letters(&vat);
                    if starts_with_prefix {
                        vats.push(Value::from(vat_slice_after_two(&vat)));
                    } else {
                        let code = str_or_empty(country.get("code").await?).to_string();
                        vats.push(Value::from(format!("{code}{}", vat.to_string())));
                        if let Some(new_code) = eu_extra_vat_code(&code) {
                            vats.push(Value::from(format!("{new_code}{}", vat.to_string())));
                        }
                    }
                }
            }
            let mut domain = vec![v!(["vat", "in", Value::Array(vats)])];
            if !country.is_empty() {
                let country_id = country.id()?.to_value();
                domain.push(v!(["country_id", "in", v!([country_id, null])]));
            }
            let company = partner.recs("company_id").await?;
            if !company.is_empty() {
                let company_id = company.id()?.to_value();
                domain.push(v!(["company_id", "in", v!([null, company_id])]));
            }
            if let Some(partner_id) = partner_id {
                domain.push(v!(["id", "!=", partner_id]));
                domain.push(v!(["!", v!(["id", "child_of", partner_id])]));
            }
            // For VAT number being only one character, we will skip the check just like the regular check_vat
            let found = partner_model.search(&Value::Array(domain), 0, Some(1), None).await?;
            // `partner.has_vat and not partner.parent_id and Partner.search(domain, limit=1)`
            let parent = partner.recs("parent_id").await?;
            let value = if has_vat.is_truthy() && parent.is_empty() && !found.is_empty() {
                found.id()?.to_value()
            } else {
                Value::Bool(false)
            };
            partner.set("same_vat_partner_id", value).await?;
        }
        Ok(Ret::None)
    }
}

/// `vat[:2].isalpha()` -- Python slices by characters and `str.isalpha()`
/// only requires every sliced character to be a letter.
pub(crate) fn starts_with_two_letters(vat: &Value) -> bool {
    let Some(vat) = vat.as_str() else { return false };
    let head: Vec<char> = vat.chars().take(2).collect();
    !head.is_empty() && head.iter().all(|c| c.is_alphabetic())
}

/// `vat[2:]` as a string.
pub(crate) fn vat_slice_after_two(vat: &Value) -> String {
    vat.as_str().map(|vat| vat.chars().skip(2).collect::<String>()).unwrap_or_default()
}

method! {
    /// `_compute_vat_label(self)` (res_partner.py:577).
    pub async fn _compute_vat_label(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let label = recs.env().company().await?.recs("country_id").await?.get("vat_label").await?;
        recs.set("vat_label", if label.is_truthy() { label } else { v!("Tax ID") }).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_type_address_label(self)` (res_partner.py:581).
    pub async fn _compute_type_address_label(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for partner in recs.iter() {
            let label = match partner.get("type").await?.as_str() {
                Some("invoice") => v!("Invoice Address"),
                Some("delivery") => v!("Delivery Address"),
                _ => v!("Address"),
            };
            partner.set("type_address_label", label).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_address(self)` (res_partner.py:592).
    pub async fn _compute_address(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for partner in recs.iter() {
            let contact_address = display_address_of(&partner, false, "\n").await?;
            let address = display_address_of(&partner, true, "\n").await?;
            let contact_address_inline = display_address_of(&partner, false, ", ").await?;
            let address_inline = display_address_of(&partner, true, ", ").await?;
            partner.set("contact_address", contact_address).await?;
            partner.set("address", address).await?;
            partner.set("contact_address_inline", contact_address_inline).await?;
            partner.set("address_inline", address_inline).await?;
        }
        Ok(Ret::None)
    }
}

/// `partner._display_address(without_name=..., separator=...)`.
async fn display_address_of(partner: &Records, without_name: bool, separator: &str) -> OdooResult<Value> {
    let kwargs = vals! {"without_name": without_name, "separator": separator};
    let ret = partner.call("_display_address", &[], &kwargs).await?;
    ret_value(ret, "_display_address")
}

method! {
    /// `_compute_get_ids(self)` (res_partner.py:599).
    pub async fn _compute_get_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for partner in recs.iter() {
            partner.set("self", partner.id()?.to_value()).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_commercial_partner(self)` (res_partner.py:604).
    pub async fn _compute_commercial_partner(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for partner in recs.iter() {
            let parent = partner.recs("parent_id").await?;
            let value = if parent.is_empty() {
                partner.id()?.to_value()
            } else {
                // Python: `partner.commercial_partner_id = partner.parent_id.commercial_partner_id`
                let commercial = parent.recs("commercial_partner_id").await?;
                if commercial.is_empty() { Value::Null } else { commercial.id()?.to_value() }
            };
            partner.set("commercial_partner_id", value).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_parent_id(self)` (res_partner.py:612).
    pub async fn _check_parent_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // self._has_cycle() -- the BaseModel method, ported in the ORM
        let has_cycle = odoo_orm::models_misc::has_cycle(recs, None).await?;
        if has_cycle {
            return Err(OdooError::validation("You cannot create recursive Partner hierarchies."));
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_partner_company(self)` (res_partner.py:617).
    ///
    /// Check that for every partner which has a company,
    /// if there exists a company linked to that partner,
    /// the company_id set on the partner is that company
    pub async fn _check_partner_company(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let partners = recs
            .filtered(|partner| {
                Box::pin(async move {
                    Ok(partner.get("is_company").await?.is_truthy() && partner.get("company_id").await?.is_truthy())
                })
            })
            .await?;
        let partner_ids = Value::from_vec(partners.ids().iter().map(Id::to_value).collect::<Vec<_>>());
        let companies = recs
            .model("res.company")
            .search_fetch(&v!([v!(["partner_id", "in", partner_ids])]), Some(&["partner_id"]), 0, None, None)
            .await?;
        for company in companies.iter() {
            // Python: `company != company.partner_id.company_id`
            let company_of_partner = company.recs("partner_id").await?.recs("company_id").await?;
            let same = !company_of_partner.is_empty() && company_of_partner.ids() == company.ids();
            if !same {
                return Err(OdooError::validation(
                    "The company assigned to this partner does not match the company this partner represents.",
                ));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `onchange_parent_id(self)` (res_partner.py:630).
    pub async fn onchange_parent_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let parent = recs.recs("parent_id").await?;
        if parent.is_empty() {
            return Ok(Ret::None);
        }
        // return values in result, as this method is used by _fields_sync()
        let parent_address = ret_value(parent.call("_get_address_values", &[], &Object::new()).await?, "_get_address_values")?;
        let origin_type = recs.origin().get("type").await?;
        let own_type = recs.get("type").await?;
        let effective_type = if origin_type.is_truthy() { origin_type } else { own_type };
        // `(partner.type or self.type) == 'contact' and bool(parent_address)`
        if effective_type.as_str() == Some("contact") && parent_address.is_truthy() {
            return Ok(Ret::Value(v!({"value": parent_address})));
        }
        Ok(Ret::Value(v!({})))
    }
}

method! {
    /// `_onchange_country_id(self)` (res_partner.py:645).
    pub async fn _onchange_country_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let country = recs.recs("country_id").await?;
        let state_country = recs.recs("state_id").await?.recs("country_id").await?;
        if !country.is_empty() && country.ids() != state_country.ids() {
            recs.set("state_id", false).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_onchange_state(self)` (res_partner.py:650).
    pub async fn _onchange_state(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let state_country = recs.recs("state_id").await?.recs("country_id").await?;
        let country = recs.recs("country_id").await?;
        if !state_country.is_empty() && country.ids() != state_country.ids() {
            recs.set("country_id", state_country.id()?.to_value()).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_onchange_company_id(self)` (res_partner.py:655).
    pub async fn _onchange_company_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let parent = recs.recs("parent_id").await?;
        if !parent.is_empty() {
            recs.set("company_id", parent.get("company_id").await?).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_email_formatted(self)` (res_partner.py:660).
    ///
    /// Compute formatted email for partner, using formataddr. Be defensive
    /// in computation, notably
    ///
    ///   * double format: if email already holds a formatted email like
    ///     'Name' <email@domain.com> we should not use it as it to compute
    ///     email formatted like "Name <'Name' <email@domain.com>>";
    ///   * multi emails: sometimes this field is used to hold several addresses
    ///     like email1@domain.com, email2@domain.com. We currently let this value
    ///     untouched, but remove any formatting from multi emails;
    ///   * invalid email: if something is wrong, keep it in email_formatted as
    ///     this eases management and understanding of failures at mail.mail,
    ///     mail.notification and mailing.trace level;
    ///   * void email: email_formatted is False, as we cannot do anything with
    ///     it;
    pub async fn _compute_email_formatted(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for partner in recs.iter() {
            let name = partner.get("name").await?;
            let name = if name.is_truthy() { name.as_str().unwrap_or_default() } else { "" };
            let email = partner.get("email").await?;
            let email = if email.is_truthy() { email.as_str().unwrap_or_default() } else { "" };
            partner.set("email_formatted", compute_email_formatted_value(name, email)?).await?;
        }
        Ok(Ret::None)
    }
}

/// The pure core of `_compute_email_formatted`: the value the field takes for
/// one partner (`Value::Null` for Python `False`). The expectations are those
/// of `base/tests/test_res_partner.py::test_email_formatted`.
pub(crate) fn compute_email_formatted_value(name: &str, email: &str) -> OdooResult<Value> {
    // Python: `partner.name or u"False"`
    let display_name = if name.is_empty() { "False" } else { name };
    let emails_normalized = odoo_tools::mail::email_normalize_all(email);
    if !emails_normalized.is_empty() {
        // note: multi-email input leads to invalid email like "Name" <email1, email2>
        // but this is current behavior in Odoo 14+ and some servers allow it
        return Ok(Value::from(formataddr(display_name, &emails_normalized.join(","))?));
    } else if !email.is_empty() {
        return Ok(Value::from(formataddr(display_name, email)?));
    }
    Ok(Value::Null)
}

/// `tools.formataddr((name, address))` -- Python's default charset is utf-8.
fn formataddr(name: &str, address: &str) -> OdooResult<String> {
    odoo_tools::mail::formataddr((name, address), "utf-8")
}

method! {
    /// `_check_barcode_unicity(self)` (res_partner.py:693).
    pub async fn _check_barcode_unicity(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // `barcodes = {partner.barcode for partner in self if partner.barcode}`
        let mut barcodes: Vec<Value> = Vec::new();
        for partner in recs.iter() {
            let barcode = partner.get("barcode").await?;
            if barcode.is_truthy() && !barcodes.iter().any(|seen| seen.py_eq(&barcode)) {
                barcodes.push(barcode);
            }
        }
        if barcodes.is_empty() {
            return Ok(Ret::None);
        }

        let has_duplicate = if barcodes.len() == 1 {
            recs.model("res.partner")
                .search_count(&v!([v!(["barcode", "=", barcodes[0].clone()])]), Some(2))
                .await?
                > 1
        } else {
            let groups = recs
                .model("res.partner")
                ._read_group(
                    &v!([v!(["barcode", "in", Value::Array(barcodes.clone())])]),
                    &["barcode".to_string()],
                    &[],
                    &[v!(["__count", ">", 1])],
                    0,
                    Some(1),
                    None,
                )
                .await?;
            !groups.is_empty()
        };
        if has_duplicate {
            return Err(OdooError::validation("Another partner already has this barcode"));
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_users_email(self)` (res_partner.py:712).
    pub async fn _check_users_email(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `self.user_ids.filtered('active')._check_email()` -- the
        // method belongs to res.users (unit base-res-users)
        recs.recs("user_ids").await?.filtered_field("active").await?.call("_check_email", &[], &Object::new()).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_has_vat(self)` (res_partner.py:960).
    pub async fn _compute_has_vat(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for partner in recs.iter() {
            let vat = partner.get("vat").await?;
            let has_vat = vat.is_truthy()
                && vat.as_str() != Some("/")
                && vat.as_str() != Some("na")
                && vat.as_str() != Some("NA");
            partner.set("has_vat", has_vat).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_sql_has_vat(self, table)` (res_partner.py:965).
    ///
    /// The `FieldDef::compute_sql` slot exists in the ORM (`ComputeSqlSpec`),
    /// but nothing consumes it yet: the search/read path never calls the
    /// producer, and a `SQL` object cannot cross `Ret` (no token on
    /// `odoo_tools::sql::SQL`, unlike `TableSQL`/`Query`). The body would be
    /// `let table = TableSQL::from_token(table); SQL::format("%s NOT IN
    /// ('/', 'na', 'NA', '')", [table.get_path_sql("vat")])`; it stays a
    /// documented `todo!()` until the ORM wires the producer in.
    pub async fn _compute_sql_has_vat(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        // Python: `return SQL("%s NOT IN ('/', 'na', 'NA', '')", table.vat)`
        todo!(
            "TODO(port): res_partner.py:965 -- the ORM has the ComputeSqlSpec slot but no \
             consumer and SQL has no token to cross Ret (odoo-orm gap)"
        )
    }
}

method! {
    /// `_compute_is_company(self)` (res_partner.py:969).
    ///
    /// By default, a partner is considered as a company if they are their own
    /// commercial entity (see computed field), and if their VAT is considered as being
    /// valid, based on a default heuristic (not void, '/', 'na' or 'NA').
    ///
    /// Each localization can then further refine this definition according to legal
    /// definition of what is a company (e.g. more strict VAT, specific field usage,
    /// ...)
    pub async fn _compute_is_company(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for partner in recs.iter() {
            let commercial = partner.recs("commercial_partner_id").await?;
            let has_vat = partner.get("has_vat").await?;
            partner
                .set("is_company", commercial.ids() == partner.ids() && has_vat.is_truthy())
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_is_public(self)` (res_partner.py:980).
    pub async fn _compute_is_public(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for partner in recs.with_context(vals! {"active_test": false}).iter() {
            let users = partner.recs("user_ids").await?;
            // Python: `partner.is_public = users and any(user._is_public() for user in users)`
            let mut is_public = false;
            if !users.is_empty() {
                for user in users.iter() {
                    let ret = user.call("_is_public", &[], &Object::new()).await?;
                    if ret_value(ret, "_is_public")?.is_truthy() {
                        is_public = true;
                        break;
                    }
                }
            }
            partner.set("is_public", is_public).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_display_name(self)` (res_partner.py:1193).
    pub async fn _compute_display_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let type_field = recs.class().get_field("type")?;
        let selection = fields_selection::selection_description_selection(type_field, recs).await?;
        let type_description: Object =
            selection.into_iter().map(|(key, label)| (key, Value::from(label))).collect();
        let context = recs.env().context();
        let formatted = context.get("formatted_display_name").is_some_and(Value::is_truthy);
        let show_email = context.get("show_email").is_some_and(Value::is_truthy);
        let show_db_id = context.get("partner_show_db_id").is_some_and(Value::is_truthy);
        let show_address = context.get("show_address").is_some_and(Value::is_truthy);
        let show_identifier = context.get("show_identifier").is_some_and(Value::is_truthy);
        for partner in recs.iter() {
            let mut name;
            if formatted {
                name = str_or_empty(partner.get("name").await?).to_string();
                let parent = partner.sudo(true).recs("parent_id").await?;
                if !parent.is_empty() {
                    let parent_name = parent.get("name").await?;
                    let own_name = str_or_empty(partner.get("name").await?).to_string();
                    let type_label = match partner.get("type").await?.as_str() {
                        Some(type_) => type_description.get(type_).map(Value::to_string).unwrap_or_default(),
                        None => String::new(),
                    };
                    // Python: the contact's own name is used when set, else the
                    // label of its type (`partner.name or type_description.get(...)`)
                    let shown = if own_name.is_empty() { type_label } else { own_name };
                    name = format!("{} \t --{shown}--", parent_name.to_string());
                }
                if show_email && partner.get("email").await?.is_truthy() {
                    name = format!("{name} \t --{}--", partner.get("email").await?.to_string());
                } else if show_db_id {
                    name = format!("{name} \t --{}--", partner.id()?.as_i64().map(|id| id.to_string()).unwrap_or_default());
                }
            } else {
                let lang = recs.env().lang().await?.map(Value::from).unwrap_or(Value::Null);
                let with_lang = partner.with_context(vals! {"lang": lang});
                name = ret_value(with_lang.call("_get_complete_name", &[], &Object::new()).await?, "_get_complete_name")?
                    .to_string();
                if show_db_id {
                    name = format!("{name} ({})", partner.id()?.as_i64().map(|id| id.to_string()).unwrap_or_default());
                }
                if show_email && partner.get("email").await?.is_truthy() {
                    name = format!("{name} <{}>", partner.get("email").await?.to_string());
                }
                if show_address {
                    name = format!("{name}\n{}", partner.get("address").await?.to_string());
                }
                if show_identifier {
                    let vat = partner.get("vat").await?;
                    let identifier = if vat.is_truthy() {
                        vat
                    } else {
                        // res_partner.py:1830 -- unit base-res-partner-2
                        let ret = partner.call("_get_preferred_legal_entity_identifier_vals", &[], &Object::new()).await?;
                        ret_value(ret, "_get_preferred_legal_entity_identifier_vals")?
                            .get("value")
                            .cloned()
                            .unwrap_or(Value::Null)
                    };
                    if identifier.is_truthy() {
                        if show_address {
                            name = format!("{name} \n {}", identifier.to_string());
                        } else {
                            name = format!("{name} - {}", identifier.to_string());
                        }
                    }
                }
            }
            // Remove extra empty lines
            static SPACES_BEFORE_NEWLINE_RE: LazyLock<regex::Regex> =
                LazyLock::new(|| regex::Regex::new(r"\s+\n").unwrap());
            let name = SPACES_BEFORE_NEWLINE_RE.replace_all(&name, "\n").into_owned();
            partner.set("display_name", name.trim()).await?;
        }
        Ok(Ret::None)
    }
}
