//! Port of the ORM overrides of `IrUiView`, first part
//! (`odoo/addons/base/models/ir_ui_view.py`): `create` (L608), `write` (L658),
//! `unlink` (L681), `_update_field_translations` (L691) and `copy_data` (L694).

use odoo::prelude::*;
use odoo_orm::prelude::*;

use super::validate::id_value;

odoo_orm::method! {
    /// `create(self, vals_list)` (ir_ui_view.py:608, `@api.model_create_multi`):
    /// derive the type and name, save the arch in `arch_prev`, then validate
    /// the xml of the created views.
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list: Value = p.get("vals_list", v!([]))?;
        p.done()?;
        // the multi form is a list of dicts; a single dict is accepted too
        let mut vals_list: Vec<Object> = match &vals_list {
            Value::Object(object) => vec![object.clone()],
            Value::Array(items) | Value::Tuple(items) => items
                .iter()
                .map(|item| {
                    item.as_object()
                        .cloned()
                        .ok_or_else(|| OdooError::internal("create() expects a dict or a list of dicts"))
                })
                .collect::<OdooResult<Vec<_>>>()?,
            _ => return Err(OdooError::internal("create() expects a dict or a list of dicts")),
        };

        // Python: valid_types = self._fields['type']._selection -- the values
        // of the static selection of the `type` field
        let valid_types: Option<Vec<String>> = match &recs.class().get_field("type")?.args {
            odoo_orm::fields::FieldArgs::Selection { selection: Some(odoo_orm::fields::SelectionSpec::Static(pairs)), .. } => {
                Some(pairs.iter().map(|(value, _)| value.clone()).collect())
            }
            _ => None,
        };

        for values in &mut vals_list {
            if let Some(arch_db) = values.get("arch_db") {
                if !arch_db.is_truthy() {
                    // delete empty arch_db to avoid triggering _check_xml
                    // before _inverse_arch_base is called
                    values.shift_remove("arch_db");
                }
            }

            if !values.get("type").map(Value::is_truthy).unwrap_or(false) {
                let inherit_id = values.get("inherit_id").cloned().unwrap_or(null);
                if inherit_id.is_truthy() {
                    let parent_ids = inherit_id.to_i64().map(|id| vec![Id::Db(id)]).unwrap_or_default();
                    let parent = recs.browse(parent_ids);
                    values.insert("type".into(), parent.get("type").await?);
                } else {
                    // don't raise here for parse errors: the constraint that
                    // runs `self._check_xml` will do the job properly
                    let arch = values.get("arch").cloned().unwrap_or(null);
                    let arch_base = values.get("arch_base").cloned().unwrap_or(null);
                    if !arch.is_truthy() && !arch_base.is_truthy() {
                        // Python raises ValidationError, which the `except
                        // (etree.ParseError, ValueError, TypeError)` below does
                        // not catch
                        return Err(OdooError::validation("Missing view architecture."));
                    }
                    let source = if arch.is_truthy() { arch.to_string() } else { arch_base.to_string() };
                    if let Ok(tree) = odoo_tools::xml_utils::tree::XmlTree::parse_str(&source) {
                        if let Some(root) = tree.root_element() {
                            let view_type = root.tag().unwrap_or_default();
                            if let Some(valid_types) = &valid_types {
                                if !valid_types.contains(&view_type) {
                                    return Err(OdooError::validation(format!(
                                        "Invalid view type: '{}'.\n\
                                         You might have used an invalid starting tag in the architecture.\n\
                                         Allowed types are: {}",
                                        view_type,
                                        valid_types.join(", "),
                                    )));
                                }
                            }
                            values.insert("type".into(), Value::from(view_type));
                        }
                    }
                }
            }
            if !values.get("key").map(Value::is_truthy).unwrap_or(false)
                && values.get("type") == Some(&v!("qweb"))
            {
                // Python: "gen_key.%s" % str(uuid.uuid4())[:6]
                values.insert(
                    "key".into(),
                    v!(format!("gen_key.{}", uuid::Uuid::new_v4().to_string().chars().take(6).collect::<String>())),
                );
            }
            if !values.get("name").map(Value::is_truthy).unwrap_or(false) {
                let model = values.get("model").cloned().unwrap_or(null);
                let view_type = values.get("type").cloned().unwrap_or(null);
                values.insert("name".into(), Value::from(format!("{model} {view_type}")));
            }
            // Create might be called with either `arch` (xml files), `arch_base`
            // (form view) or `arch_db`.
            let arch_base = values.get("arch_base").cloned().unwrap_or(null);
            let arch_db = values.get("arch_db").cloned().unwrap_or(null);
            let arch = values.get("arch").cloned().unwrap_or(null);
            let arch_prev = if arch_base.is_truthy() {
                arch_base
            } else if arch_db.is_truthy() {
                arch_db
            } else {
                arch.clone()
            };
            values.insert("arch_prev".into(), arch_prev);
            // write on arch: bypass _inverse_arch()
            if values.contains_key("arch") {
                let arch = values.shift_remove("arch").unwrap_or(null);
                values.insert("arch_db".into(), arch);
                if recs.env().context().contains_key("install_filename") {
                    // we store the relative path to the resource instead of the
                    // absolute path, if found (it will be missing e.g. when
                    // importing data-only modules using base_import_module)
                    //
                    // Python: path_info = get_resource_from_path(...); if
                    // path_info: values['arch_fs'] = '/'.join(path_info[0:2]);
                    // values['arch_updated'] = False
                    todo!("TODO(port): ir_ui_view.py:648 uses odoo.modules.module.get_resource_from_path (unit modules-loading)");
                }
            }
            // values.update(self._compute_defaults(values))
            let defaults = recs.call("_compute_defaults", &[Value::Object(values.clone())], &Object::new()).await?;
            if let Ret::Value(Value::Object(defaults)) = defaults {
                *values = defaults;
            }
        }

        let result = cx
            .call_super(
                recs,
                &[Value::from_vec(
                    vals_list.into_iter().map(Value::Object).collect::<Vec<Value>>(),
                )],
                kwargs,
            )
            .await?;
        if let Ret::Records(result) = &result {
            result
                .with_context(vals! {"ir_ui_view_partial_validation": true})
                .call("_check_xml", &[], &Object::new())
                .await?;
        }
        Ok(result)
    }
}

odoo_orm::method! {
    /// `write(self, vals)` (ir_ui_view.py:658): mark the arch as updated, drop
    /// the corresponding customizations, save the previous arch, then validate
    /// the xml of the changed views.
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        let mut vals = vals;

        // Keep track if view was modified. That will be useful for the --dev
        // mode to prefer modified arch over file arch.
        if !vals.contains_key("arch_updated")
            && (vals.contains_key("arch") || vals.contains_key("arch_base"))
            && !recs.env().context().contains_key("install_filename")
        {
            vals.insert("arch_updated".into(), v!(true));
        }

        // drop the corresponding view customizations (used for dashboards for
        // example), otherwise not all users would see the updated views
        let ids = Value::Tuple(recs.ids().iter().map(id_value).collect());
        let custom_view = recs
            .model("ir.ui.view.custom")
            .sudo(true)
            .call("search", &[v!([v!(["ref_id", "in", ids])])], &Object::new())
            .await?;
        if let Ret::Records(custom_view) = custom_view {
            if !custom_view.is_empty() {
                custom_view.call("unlink", &[], &Object::new()).await?;
            }
        }

        if vals.contains_key("arch_db") && !recs.env().context().get("no_save_prev").map(Value::is_truthy).unwrap_or(false) {
            // Python: vals['arch_prev'] = self.arch_db -- the first record of
            // the recordset (`False` on an empty one)
            let arch_db = match recs.iter().next() {
                Some(view) => view.get("arch_db").await?,
                None => null,
            };
            vals.insert("arch_prev".into(), arch_db);
        }

        let res = cx.call_super(recs, &[Value::Object(vals.clone())], kwargs).await?;

        // Check the xml of the view if it gets re-activated or changed.
        if vals.contains_key("active") || vals.contains_key("arch_db") || vals.contains_key("inherit_id") {
            recs.call("_check_xml", &[], &Object::new()).await?;
        }
        Ok(res)
    }
}

odoo_orm::method! {
    /// `unlink(self)` (ir_ui_view.py:681): if in uninstall mode and has
    /// children views, emulate an ondelete cascade.
    pub async fn unlink(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let context = recs.env().context();
        let force_delete = context.get("force_delete").map(Value::is_truthy).unwrap_or(false);
        let cascade_unlink_views = context.get("cascade_unlink_views").map(Value::is_truthy).unwrap_or(false);
        if (force_delete || cascade_unlink_views) && recs.get("inherit_children_ids").await?.is_truthy() {
            recs.recs("inherit_children_ids").await?.call("unlink", &[], &Object::new()).await?;
        }
        cx.call_super(recs, args, kwargs).await
    }
}

odoo_orm::method! {
    /// `_update_field_translations(self, field_name, translations, digest=None,
    /// source_lang='')` (ir_ui_view.py:691): never save the previous arch when
    /// updating translations.
    pub async fn _update_field_translations(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: super(IrUiView, self.with_context(no_save_prev=True))
        cx.call_super(&recs.with_context(vals! {"no_save_prev": true}), args, kwargs).await
    }
}

odoo_orm::method! {
    /// `copy_data(self, default=None)` (ir_ui_view.py:694): generate a new key
    /// for the copy when the default values carry none.
    pub async fn copy_data(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let default: Option<Object> = p.opt("default")?;
        p.done()?;
        // Python: default and 'key' not in default -- a falsy default (None or
        // an empty dict) means no
        let has_default_without_key = default
            .as_ref()
            .map(|d| !d.is_empty() && !d.contains_key("key"))
            .unwrap_or(false);
        let default = default.unwrap_or_default();

        let vals_list = cx.call_super(recs, &[], &vals! {"default": Value::Object(default.clone())}).await?;
        let Ret::Value(vals_list) = vals_list else {
            return Ok(vals_list);
        };
            if has_default_without_key {
                let mut vals_list = vals_list;
                for (view, vals) in recs.iter().zip(vals_list.as_array_mut().unwrap_or(&mut Vec::new())) {
                    let key = view.get("key").await?;
                    if key.is_truthy() {
                        let Some(vals) = vals.as_object_mut() else { continue };
                        if !vals.contains_key("key") {
                            // Python: default.get('key', view.key + '_%s' % str(uuid.uuid4())[:6])
                            let gen_key = format!(
                                "{}_{}",
                                key.to_string(),
                                uuid::Uuid::new_v4().to_string().chars().take(6).collect::<String>(),
                            );
                            vals.insert("key".into(), v!(gen_key));
                        }
                    }
                }
                return Ok(Ret::Value(vals_list));
            }
        Ok(Ret::Value(vals_list))
    }
}
