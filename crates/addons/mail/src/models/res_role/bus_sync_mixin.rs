//! Port of `odoo/addons/mail/models/discuss/bus_sync_mixin.py` (unit
//! mail-mdl-res_role): the `BusSyncMixin` model (`bus.sync.mixin`).

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

/// `class BusSyncMixin(models.AbstractModel)` (discuss/bus_sync_mixin.py:10).
pub struct BusSyncMixin;

impl ModelDef for BusSyncMixin {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("bus.sync.mixin") // _name
            .description("Mixin for Bus Sync") // _description
            .abstract_() // models.AbstractModel
    }

    fn fields(&self) -> Vec<FieldDef> {
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_sync_field_names", _sync_field_names),
            Method::new("_store_sync_extra_fields", _store_sync_extra_fields),
            Method::new("write", write),
        ]
    }
}

method! {
    /// `_sync_field_names(self, res)` (discuss/bus_sync_mixin.py:14): fill the
    /// field names to sync in res. Override in specific models. Keys are bus
    /// subchannel or (main channel_id, subchannel) names, values are
    /// `Store.FieldList` to sync.
    ///
    /// The Python body is empty; the ``res`` mapping is a
    /// `mail.tools.discuss.Store` structure (mail tools unit), carried as a
    /// `Value` until it is ported.
    pub async fn _sync_field_names(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        p.done()?;
        let _ = recs;
        Ok(Ret::None)
    }
}

method! {
    /// `_store_sync_extra_fields(self, res)` (discuss/bus_sync_mixin.py:20):
    /// fill extra field names to sync in res. Override in specific models.
    /// :param res: list of field names that will be sync
    ///
    /// The Python body is empty; the ``res`` parameter is a
    /// `mail.tools.discuss.Store.FieldList` (mail tools unit), carried as a
    /// `Value` until it is ported.
    pub async fn _store_sync_extra_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _res: Value = p.get("res", Value::Null)?;
        p.done()?;
        let _ = recs;
        Ok(Ret::None)
    }
}

method! {
    /// `write(self, vals)` (discuss/bus_sync_mixin.py:26): compare the synced
    /// field values before and after the write and push the changed ones on
    /// the bus.
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _vals: Value = p.get("vals", Value::Null)?;
        p.done()?;
        // Python:
        //
        // ```python
        // stores = Store.Stores()
        // manager_by_bus_target = LazyDict(lambda bus_target: Store.FieldListManager(stores, self, bus_target))
        // self._sync_field_names(manager_by_bus_target)
        // get_vals = Store.FieldListManager.get_val_by_field_by_store_by_record
        // old_val_by_field_by_store_by_record = get_vals(manager_by_bus_target.values(), self)
        // result = super().write(vals)
        // new_val_by_field_by_store_by_record = get_vals(manager_by_bus_target.values(), self)
        // for record in self:
        //     for store, new_vals_by_field in new_val_by_field_by_store_by_record[record].items():
        //         field_list = Store.FieldList(store, record)
        //         for field, new_value in new_vals_by_field.items():
        //             if new_value != old_val_by_field_by_store_by_record[record][store][field]:
        //                 # Copy to avoid sharing the same Store.Attr for multiple stores/records.
        //                 # Store.Many for instance mutates self.sort to None after sorting records,
        //                 # which would cause incorrect behavior if the same instance is reused.
        //                 field_list.append(copy.copy(field))
        //         if field_list:
        //             record._store_sync_extra_fields(field_list)
        //             store.add(record, field_list)
        // return result
        // ```
        // TODO(port): bus_sync_mixin.py:27 uses mail.tools.discuss.Store (mail tools unit)
        todo!("TODO(port): bus_sync_mixin.py:27 uses mail.tools.discuss.Store (mail tools unit)")
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_describes_the_python_class() {
        let def = BusSyncMixin;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("bus.sync.mixin"));
        assert_eq!(meta.description.as_deref(), Some("Mixin for Bus Sync"));
        assert!(meta.abstract_);
        assert!(def.fields().is_empty());
        let methods = BusSyncMixin.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(names, vec!["_sync_field_names", "_store_sync_extra_fields", "write"]);
    }
}
