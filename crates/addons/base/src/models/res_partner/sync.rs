//! `res_partner.py` -- the commercial-fields and address synchronization
//! family of `ResPartner` (unit base-res-partner): `_convert_fields_to_values`
//! (715), `_commercial_fields` / `_synced_commercial_fields` (748-762),
//! `_get_commercial_values` / `_get_synced_commercial_values` (764-779),
//! `_apply_synced_identifiers` (781), `_write_commercial_sync` (805),
//! `_company_dependent_commercial_fields` (823), the sync of a new commercial
//! parent (829-852), `_commercial_sync_to_descendants` (854), `_fields_sync`
//! (873), `_children_sync` (924) and `_handle_first_contact_creation` (937).

use std::collections::HashSet;

use odoo::prelude::*;
use odoo_orm::fields::FieldType;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::ret_value;
use odoo_tools::partner_identifiers::INDIVIDUAL_CATEGORIES;

method! {
    /// `_convert_fields_to_values(self, field_names)` (res_partner.py:715).
    ///
    /// Returns dict of write() values for synchronizing ``field_names``
    pub async fn _convert_fields_to_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field_names: Vec<String> = p.get("field_names", Vec::new())?;
        p.done()?;
        let class = recs.class();
        for fname in &field_names {
            // Python: `self._fields[fname].type == 'one2many'`
            if class.get_field(fname)?.ty == FieldType::One2many {
                return Err(OdooError::internal(
                    "One2Many fields cannot be synchronized as part of `commercial_fields` or `address fields`",
                ));
            }
        }
        let mut values = Object::new();
        for fname in &field_names {
            values.insert(fname.clone(), recs.get(fname).await?);
        }
        // Python: `self._convert_to_write({...})`
        Ok(Ret::Value(Value::Object(recs.convert_to_write_values(&values).await?)))
    }
}

method! {
    /// `_commercial_fields(self)` (res_partner.py:748).
    ///
    /// Returns the list of fields that are managed by the commercial entity
    /// to which a partner belongs. These fields are meant to be hidden on
    /// partners that aren't `commercial entities` themselves, or synchronized
    /// at update (if present in _synced_commercial_fields), and will be
    /// delegated to the parent `commercial entity`. The list is meant to be
    /// extended by inheriting classes.
    pub async fn _commercial_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let synced = ret_value(
            recs.call("_synced_commercial_fields", &[], &Object::new()).await?,
            "_synced_commercial_fields",
        )?;
        let mut fields = synced.as_slice().unwrap_or_default().to_vec();
        fields.push(v!("industry_id"));
        Ok(Ret::Value(Value::Array(fields)))
    }
}

method! {
    /// `_synced_commercial_fields(self)` (res_partner.py:758).
    ///
    /// Returns the list of fields that are managed by the commercial entity
    /// to which a partner belongs. When modified on a children, update is
    /// propagated until the commercial entity.
    pub async fn _synced_commercial_fields(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::Value(v!(["vat", "additional_identifiers"])))
    }
}

method! {
    /// `_get_commercial_values(self)` (res_partner.py:764).
    ///
    /// Get commercial values from record. Return only set values, as they
    /// are considered individually, and only set values should be taken into
    /// account.
    pub async fn _get_commercial_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let commercial_fields = ret_value(recs.call("_commercial_fields", &[], &Object::new()).await?, "_commercial_fields")?;
        let mut set_fields = Vec::new();
        for field in commercial_fields.as_slice().unwrap_or_default() {
            if recs.get(field.as_str().unwrap_or_default()).await?.is_truthy() {
                set_fields.push(field.clone());
            }
        }
        if !set_fields.is_empty() {
            let ret = recs.call("_convert_fields_to_values", &[Value::Array(set_fields)], &Object::new()).await?;
            return ret_value(ret, "_convert_fields_to_values").map(Ret::Value);
        }
        Ok(Ret::Value(v!({})))
    }
}

method! {
    /// `_get_synced_commercial_values(self)` (res_partner.py:773).
    ///
    /// Get synchronized commercial values from ercord. Return only set values
    /// as for other commercial values.
    pub async fn _get_synced_commercial_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let synced_fields = ret_value(
            recs.call("_synced_commercial_fields", &[], &Object::new()).await?,
            "_synced_commercial_fields",
        )?;
        let mut set_fields = Vec::new();
        for field in synced_fields.as_slice().unwrap_or_default() {
            if recs.get(field.as_str().unwrap_or_default()).await?.is_truthy() {
                set_fields.push(field.clone());
            }
        }
        if !set_fields.is_empty() {
            let ret = recs.call("_convert_fields_to_values", &[Value::Array(set_fields)], &Object::new()).await?;
            return ret_value(ret, "_convert_fields_to_values").map(Ret::Value);
        }
        Ok(Ret::Value(v!({})))
    }
}

method! {
    /// `_apply_synced_identifiers(self, source_identifiers)` (res_partner.py:781).
    ///
    /// Mirror the *synced* identifiers of ``source_identifiers`` onto every record
    /// in ``self``, while keeping per-contact identifiers untouched.
    /// Per-contact identifiers are those flagged ``synced=False`` in their metadata, and
    /// individual identifiers, which stay on their own record.
    pub async fn _apply_synced_identifiers(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let source_identifiers: Option<Object> = p.opt("source_identifiers")?;
        p.done()?;
        let all_metadata = ret_value(
            recs.call("_get_all_identifiers_metadata", &[], &Object::new()).await?,
            "_get_all_identifiers_metadata",
        )?;
        let metadata_of = |key: &str| -> Object {
            all_metadata
                .as_object()
                .and_then(|object| object.get(key))
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default()
        };
        let is_shared = |key: &str| -> bool {
            let metadata = metadata_of(key);
            // `metadata.get('synced', True)`
            let synced = metadata.get("synced").map_or(true, Value::is_truthy);
            let category = metadata.get("category").and_then(Value::as_str);
            // `metadata.get('category') not in INDIVIDUAL_CATEGORIES`
            synced && !category.is_some_and(|category| INDIVIDUAL_CATEGORIES.contains(&category))
        };
        let source = source_identifiers.unwrap_or_default();
        let mut synced = Object::new();
        for (key, value) in &source {
            if is_shared(key) {
                synced.insert(key.clone(), value.clone());
            }
        }
        for record in recs.iter() {
            let existing_value = record.get("additional_identifiers").await?;
            let existing = existing_value.as_object().cloned().unwrap_or_default();
            let mut own = Object::new();
            for (key, value) in &existing {
                if !is_shared(key) {
                    own.insert(key.clone(), value.clone());
                }
            }
            let mut has_own_individual = false;
            for key in own.keys() {
                let ret = record.call("_is_individual_identifier", &[Value::from(key.as_str())], &Object::new()).await?;
                if ret_value(ret, "_is_individual_identifier")?.is_truthy() {
                    has_own_individual = true;
                    break;
                }
            }
            // Python: `own if any(...) else own | synced`
            let merged = if has_own_individual {
                own
            } else {
                let mut merged = own;
                for (key, value) in &synced {
                    merged.entry(key.clone()).or_insert_with(|| value.clone());
                }
                merged
            };
            if Value::Object(merged.clone()).py_eq(&existing_value) {
                continue;
            }
            let write_vals = vals! {"additional_identifiers": Value::Object(merged)};
            record.call("write", &[Value::Object(write_vals)], &Object::new()).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_write_commercial_sync(self, sync_vals)` (res_partner.py:805).
    ///
    /// Apply commercial-fields ``sync_vals`` to ``self``.
    /// ``additional_identifiers`` is special-cased so only its flagged synced keys
    /// are propagated; the remaining fields are written as-is.
    pub async fn _write_commercial_sync(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let sync_vals: Object = p.get("sync_vals", Object::new())?;
        p.done()?;
        let mut sync_vals = sync_vals;
        if sync_vals.contains_key("additional_identifiers") {
            let identifiers = sync_vals.shift_remove("additional_identifiers").unwrap_or(Value::Null);
            recs.call("_apply_synced_identifiers", &[identifiers], &Object::new()).await?;
        }
        if sync_vals.contains_key("vat") {
            let individuals = recs
                .filtered(|partner| {
                    Box::pin(async move {
                        let identifiers = partner.get("additional_identifiers").await?;
                        for key in identifiers.as_object().map(Object::keys).unwrap_or_default() {
                            let ret = partner
                                .call("_is_individual_identifier", &[Value::from(key.as_str())], &Object::new())
                                .await?;
                            if ret_value(ret, "_is_individual_identifier")?.is_truthy() {
                                return Ok(true);
                            }
                        }
                        Ok(false)
                    })
                })
                .await?;
            let mut without_vat = sync_vals.clone();
            without_vat.shift_remove("vat");
            individuals.call("write", &[Value::Object(without_vat)], &Object::new()).await?;
            recs.difference(&individuals)?
                .call("write", &[Value::Object(sync_vals)], &Object::new())
                .await?;
        } else {
            recs.call("write", &[Value::Object(sync_vals)], &Object::new()).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_company_dependent_commercial_fields(self)` (res_partner.py:823).
    pub async fn _company_dependent_commercial_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let commercial_fields = ret_value(recs.call("_commercial_fields", &[], &Object::new()).await?, "_commercial_fields")?;
        let mut fields = Vec::new();
        for field in commercial_fields.as_slice().unwrap_or_default() {
            let Some(fname) = field.as_str() else { continue };
            // Python: `self._fields[fname].company_dependent`
            if recs.class().get_field(fname)?.company_dependent {
                fields.push(Value::from(fname));
            }
        }
        Ok(Ret::Value(Value::Array(fields)))
    }
}

method! {
    /// `_commercial_sync_from_company(self)` (res_partner.py:829).
    ///
    /// Handle sync of commercial fields when a new parent commercial entity is set,
    /// as if they were related fields
    pub async fn _commercial_sync_from_company(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let commercial_partner = recs.recs("commercial_partner_id").await?;
        // Python: `if commercial_partner != self:`
        if commercial_partner.ids() != recs.ids() {
            let sync_vals = ret_value(
                commercial_partner.call("_get_commercial_values", &[], &Object::new()).await?,
                "_get_commercial_values",
            )?;
            if sync_vals.is_truthy() {
                recs.call("_write_commercial_sync", &[sync_vals.clone()], &Object::new()).await?;
                recs.call("_commercial_sync_to_descendants", &[], &Object::new()).await?;
            }
            recs.call("_company_dependent_commercial_sync", &[], &Object::new()).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_company_dependent_commercial_sync(self)` (res_partner.py:840).
    ///
    /// Propagate sync of company dependant commercial fields to other
    /// commpanies.
    pub async fn _company_dependent_commercial_sync(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let fields_to_sync = ret_value(
            recs.call("_company_dependent_commercial_fields", &[], &Object::new()).await?,
            "_company_dependent_commercial_fields",
        )?;
        if !fields_to_sync.is_truthy() {
            return Ok(Ret::None);
        }
        let companies = recs.model("res.company").sudo(true).search(&v!([]), 0, None, None).await?;
        let current_company = recs.env().company().await?;
        for company_sudo in companies.iter() {
            // Python: `if company_sudo == self.env.company: continue`
            if company_sudo.ids() == current_company.ids() {
                continue; // already handled by _commercial_sync_from_company
            }
            let self_in_company = recs.with_company(&company_sudo).await?;
            let commercial = self_in_company.recs("commercial_partner_id").await?;
            let vals = ret_value(
                commercial.call("_convert_fields_to_values", &[fields_to_sync.clone()], &Object::new()).await?,
                "_convert_fields_to_values",
            )?;
            self_in_company.call("write", &[Value::Object(vals.as_object().cloned().unwrap_or_default())], &Object::new()).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_commercial_sync_to_descendants(self, fields_to_sync=None)` (res_partner.py:854).
    ///
    /// Handle sync of commercial fields to descendants
    pub async fn _commercial_sync_to_descendants(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fields_to_sync: Option<Value> = p.opt("fields_to_sync")?;
        p.done()?;
        let commercial_partner = recs.recs("commercial_partner_id").await?;
        let fields_to_sync = match fields_to_sync {
            Some(fields) if fields.is_truthy() => fields,
            _ => ret_value(recs.call("_commercial_fields", &[], &Object::new()).await?, "_commercial_fields")?,
        };
        let sync_vals = ret_value(
            commercial_partner.call("_convert_fields_to_values", &[fields_to_sync.clone()], &Object::new()).await?,
            "_convert_fields_to_values",
        )?;
        let sync_children = recs
            .recs("child_ids")
            .await?
            .filtered(|child| Box::pin(async move { Ok(!child.get("is_company").await?.is_truthy()) }))
            .await?;
        // Python: `tools.OrderedSet()` -- insertion-ordered id set
        let mut children_ids_to_sync: Vec<Id> = Vec::new();
        let mut seen: HashSet<Id> = HashSet::new();
        let field_defs: Vec<odoo_orm::fields::FieldDef> = fields_to_sync
            .as_slice()
            .unwrap_or_default()
            .iter()
            .filter_map(|field| field.as_str().and_then(|fname| recs.class().field(fname)).cloned())
            .collect();
        for child in sync_children.iter() {
            let mut differs = false;
            for field in &field_defs {
                let child_value = child.get(&field.name).await?;
                let converted = field.convert_to_write(&child_value, recs).await?;
                let sync_value = sync_vals.as_object().and_then(|vals| vals.get(&field.name)).cloned().unwrap_or(Value::Null);
                if !converted.py_eq(&sync_value) {
                    differs = true;
                    break;
                }
            }
            if differs {
                let id = child.id()?;
                if seen.insert(id.clone()) {
                    children_ids_to_sync.push(id);
                }
            }
            child
                .call("_commercial_sync_to_descendants", &[fields_to_sync.clone()], &Object::new())
                .await?;
        }
        if !children_ids_to_sync.is_empty() {
            let children_to_sync = recs.model("res.partner").browse(children_ids_to_sync);
            children_to_sync.call("_write_commercial_sync", &[sync_vals], &Object::new()).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_fields_sync(self, values)` (res_partner.py:873).
    ///
    /// Sync commercial fields and address fields from company and to children.
    /// Also synchronize address to parent. This somehow mimics related fields
    /// to the parent, with more control. This method should be called after
    /// updating values in cache e.g. self should contain new values.
    ///
    /// :param dict values: updated values, triggering sync
    pub async fn _fields_sync(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let values: Object = p.get("values", Object::new())?;
        p.done()?;
        recs.fetch(Some(&["parent_id", "type", "commercial_partner_id"])).await?;
        // 1. From UPSTREAM: sync from parent
        let parent_set = values.get("parent_id").is_some_and(Value::is_truthy);
        let type_is_contact = values.get("type").map(|type_| type_.py_eq(&v!("contact"))).unwrap_or(false);
        if parent_set || type_is_contact {
            let parent = recs.recs("parent_id").await?;
            // 1a. Commercial fields: sync if parent changed
            if parent_set {
                let address = address_values_of(recs).await?;
                let parent_address = address_values_of(&parent).await?;
                let own_type = recs.get("type").await?;
                if own_type.as_str() == Some("contact")
                    && address.is_truthy()
                    && parent_address.is_truthy()
                    && !address.py_eq(&parent_address)
                {
                    // If current partner has a different address set, change it's type so we don't lost it
                    recs.set("type", "other").await?;
                }
                recs.sudo(true).call("_commercial_sync_from_company", &[], &Object::new()).await?;
            }
            // 1b. Address fields: sync if parent or use_parent changed *and* both are now set
            let own_type = recs.get("type").await?;
            if !parent.is_empty() && own_type.as_str() == Some("contact") {
                let address_values = address_values_of(&parent).await?;
                if address_values.is_truthy() {
                    recs.call("_update_address", &[Value::Object(address_values.as_object().cloned().unwrap_or_default())], &Object::new()).await?;
                }
            }
        }

        // 2. To UPSTREAM: sync parent address, as well as editable synchronized commercial fields
        let parent = recs.recs("parent_id").await?;
        let own_type = recs.get("type").await?;
        let address_fields = ret_value(recs.call("_address_fields", &[], &Object::new()).await?, "_address_fields")?;
        let synced_fields = ret_value(
            recs.call("_synced_commercial_fields", &[], &Object::new()).await?,
            "_synced_commercial_fields",
        )?;
        let address_to_upstream = !parent.is_empty()
            && own_type.as_str() == Some("contact")
            && (values.keys().any(|key| value_in(&address_fields, key)) || values.contains_key("parent_id"))
            && any_field_differs(recs, &parent, &address_fields).await?;
        if address_to_upstream {
            let new_address = address_values_of(recs).await?;
            parent
                .call("write", &[Value::Object(new_address.as_object().cloned().unwrap_or_default())], &Object::new())
                .await?; // is going to trigger _fields_sync again
        }
        let commercial = recs.recs("commercial_partner_id").await?;
        let commercial_to_upstream = !parent.is_empty()
            && commercial.ids() != recs.ids()
            && (values.keys().any(|key| value_in(&synced_fields, key)) || values.contains_key("parent_id"))
            && any_field_differs(recs, &parent, &synced_fields).await?;
        if commercial_to_upstream {
            let new_synced_commercials =
                ret_value(recs.call("_get_synced_commercial_values", &[], &Object::new()).await?, "_get_synced_commercial_values")?;
            parent.call("_write_commercial_sync", &[new_synced_commercials], &Object::new()).await?;
        }

        // 3. To DOWNSTREAM: sync children
        recs.call("_children_sync", &[Value::Object(values)], &Object::new()).await?;
        Ok(Ret::None)
    }
}

/// Whether the list value `fields` contains the field name `name`.
fn value_in(fields: &Value, name: &str) -> bool {
    fields.as_slice().unwrap_or_default().iter().any(|field| field.as_str() == Some(name))
}

/// `self._get_address_values()`, as an `Object` (Python dict).
async fn address_values_of(recs: &Records) -> OdooResult<Value> {
    let ret = recs.call("_get_address_values", &[], &Object::new()).await?;
    ret_value(ret, "_get_address_values")
}

/// `any(self[fname] != self.parent_id[fname] for fname in fields)`.
async fn any_field_differs(recs: &Records, parent: &Records, fields: &Value) -> OdooResult<bool> {
    for field in fields.as_slice().unwrap_or_default() {
        let Some(fname) = field.as_str() else { continue };
        if !recs.get(fname).await?.py_eq(&parent.get(fname).await?) {
            return Ok(true);
        }
    }
    Ok(false)
}

method! {
    /// `_children_sync(self, values)` (res_partner.py:924).
    pub async fn _children_sync(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let values: Object = p.get("values", Object::new())?;
        p.done()?;
        let child_ids = recs.recs("child_ids").await?;
        if child_ids.is_empty() {
            return Ok(Ret::None);
        }
        // 2a. Commercial Fields: sync if commercial entity
        let commercial = recs.recs("commercial_partner_id").await?;
        if commercial.ids() == recs.ids() {
            // Python: `fields_to_sync = values.keys() & self._commercial_fields()`
            let commercial_fields = ret_value(recs.call("_commercial_fields", &[], &Object::new()).await?, "_commercial_fields")?;
            let fields_to_sync: Vec<Value> = values
                .keys()
                .filter(|key| value_in(&commercial_fields, key))
                .map(|key| Value::from(key.as_str()))
                .collect();
            recs.sudo(true)
                .call("_commercial_sync_to_descendants", &[Value::Array(fields_to_sync)], &Object::new())
                .await?;
        }
        // 2b. Address fields: sync if address changed
        let address_fields = ret_value(recs.call("_address_fields", &[], &Object::new()).await?, "_address_fields")?;
        if values.keys().any(|key| value_in(&address_fields, key)) {
            let contacts = child_ids
                .filtered(|child| Box::pin(async move { Ok(child.get("type").await?.as_str() == Some("contact")) }))
                .await?;
            contacts
                .call("_update_address", &[Value::Object(values)], &Object::new())
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_handle_first_contact_creation(self)` (res_partner.py:937).
    ///
    /// On creation of first contact for a company (or root) that has no address, assume contact address
    /// was meant to be company address
    pub async fn _handle_first_contact_creation(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let parent = recs.recs("parent_id").await?;
        let address_fields = ret_value(recs.call("_address_fields", &[], &Object::new()).await?, "_address_fields")?;
        let parent_is_company = parent.get("is_company").await?.is_truthy();
        let parent_has_parent = !parent.recs("parent_id").await?.is_empty();
        let some_address_set = any_field_truthy(recs, &address_fields).await?;
        let parent_address_set = any_field_truthy(&parent, &address_fields).await?;
        let is_first_child = parent.recs("child_ids").await?.len() == 1;
        if (parent_is_company || !parent_has_parent)
            && some_address_set
            && !parent_address_set
            && is_first_child
        {
            let addr_vals = ret_value(
                recs.call("_convert_fields_to_values", &[address_fields], &Object::new()).await?,
                "_convert_fields_to_values",
            )?;
            parent
                .call("_update_address", &[Value::Object(addr_vals.as_object().cloned().unwrap_or_default())], &Object::new())
                .await?;
        }
        Ok(Ret::None)
    }
}

/// `any(self[f] for f in address_fields)`.
async fn any_field_truthy(recs: &Records, address_fields: &Value) -> OdooResult<bool> {
    for field in address_fields.as_slice().unwrap_or_default() {
        if recs.get(field.as_str().unwrap_or_default()).await?.is_truthy() {
            return Ok(true);
        }
    }
    Ok(false)
}
