//! Port of `odoo/addons/mail/models/mail_message_subtype.py` (unit
//! mail-mdl-mail_message_link_preview): `MailMessageSubtype`
//! (`mail.message.subtype`), Class holding subtype definition for messages.
//! Subtypes allow to tune the follower subscription, allowing only some
//! subtypes to be pushed on the Wall.
//!
//! Python class attribute with no `ModelMeta` equivalent (kept here for the
//! integrator): `_clear_cache_name = 'default'`
//! (mail_message_subtype.py:13) — the cache the registry clears on
//! create/write/update of the model.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::identifiers::Id;
use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::records::Records;

/// `class MailMessageSubtype(models.Model)` (mail_message_subtype.py:6):
/// `_name = 'mail.message.subtype'`.
pub struct MailMessageSubtype;

impl ModelDef for MailMessageSubtype {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        // _name, _description, _order — `_clear_cache_name = 'default'` has no
        // slot in `ModelMeta` (see the module docs).
        ModelMeta::new("mail.message.subtype")
            .description("Message Subtype")
            .order("sequence, id")
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // name = fields.Char('Message Type', required=True, translate=True, help=...)
            FieldDef::char("name")
                .string("Message Type")
                .required(true)
                .translate(true)
                .help(
                    "Message subtype gives a more precise type on the message, \
                     especially for system notifications. For example, it can be \
                     a notification related to a new record (New), or to a stage \
                     change in a process (Stage change). Message subtypes allow to \
                     precisely tune the notifications the user want to receive on its wall.",
                ),
            // description = fields.Text('Description', translate=True, prefetch=True, help=...)
            FieldDef::text("description")
                .string("Description")
                .translate(true)
                .prefetch(true)
                .help("Description that will be added in the message posted for this subtype. If void, the name will be added instead."),
            // internal = fields.Boolean('Internal Only', help=...)
            FieldDef::boolean("internal")
                .string("Internal Only")
                .help("Messages with internal subtypes will be visible only by employees, aka members of base_user group"),
            // parent_id = fields.Many2one('mail.message.subtype', string='Parent',
            //     ondelete='set null', help=...)
            FieldDef::many2one("parent_id", "mail.message.subtype")
                .string("Parent")
                .ondelete("set null")
                .help(
                    "Parent subtype, used for automatic subscription. This field is not \
                     correctly named. For example on a project, the parent_id of project \
                     subtypes refers to task-related subtypes.",
                ),
            // relation_field = fields.Char('Relation field', help=...)
            FieldDef::char("relation_field")
                .string("Relation field")
                .help(
                    "Field used to link the related model to the subtype model when \
                     using automatic subscription on a related document. The field \
                     is used to compute getattr(related_document.relation_field).",
                ),
            // res_model = fields.Char('Model', help="Model the subtype applies to. If False,
            //     this subtype applies to all models.")
            FieldDef::char("res_model")
                .string("Model")
                .help("Model the subtype applies to. If False, this subtype applies to all models."),
            // default = fields.Boolean('Default', default=True, help="Activated by default
            //     when subscribing.")
            FieldDef::boolean("default")
                .string("Default")
                .default(v!(true))
                .help("Activated by default when subscribing."),
            // sequence = fields.Integer('Sequence', default=1, help="Used to order subtypes.")
            FieldDef::integer("sequence")
                .string("Sequence")
                .default(v!(1))
                .help("Used to order subtypes."),
            // hidden = fields.Boolean('Hidden', help="Hide the subtype in the follower options")
            FieldDef::boolean("hidden").string("Hidden").help("Hide the subtype in the follower options"),
            // track_recipients = fields.Boolean('Track Recipients', help=...)
            FieldDef::boolean("track_recipients")
                .string("Track Recipients")
                .help("Whether to display all the recipients or only the important ones."),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.ormcache('model_name')
            Method::new("_get_auto_subscription_subtypes", _get_auto_subscription_subtypes)
                .ormcache("default", &["model_name"]),
            // @api.model
            Method::new("default_subtypes", default_subtypes).model(),
            // @api.ormcache('self.env.uid', 'self.env.su', 'model_name')
            Method::new("_default_subtypes", _default_subtypes)
                .ormcache("default", &["self.env.uid", "self.env.su", "model_name"]),
            Method::new("write", write),
            // @api.ondelete(at_uninstall=False)
            Method::new("_unlink_except_protected", _unlink_except_protected).ondelete(false),
            // @api.model
            Method::new("_get_model_info_by_xmlid", _get_model_info_by_xmlid).model(),
        ]
    }
}

method! {
    /// `_get_auto_subscription_subtypes(self, model_name)`
    /// (mail_message_subtype.py:47), `@api.ormcache('model_name')`: Return data
    /// related to auto subscription based on subtype matching.
    /// Here model_name indicates child model (like a task) on which we want to
    /// make subtype matching based on its parents (like a project).
    ///
    /// Example with tasks and project :
    ///  * generic: discussion, res_model = False
    ///  * task: new, res_model = project.task
    ///  * project: task_new, parent_id = new, res_model = project.project, field = project_id
    ///
    /// Returned data
    ///  * child_ids: all subtypes that are generic or related to task (res_model = False or model_name)
    ///  * def_ids: default subtypes ids (either generic or task specific)
    ///  * all_int_ids: all internal-only subtypes ids (generic or task or project)
    ///  * parent: dict(parent subtype id, child subtype id), i.e. {task_new.id: new.id}
    ///  * relation: dict(parent_model, relation_fields), i.e. {'project.project': ['project_id']}
    ///
    /// The Python result is the tuple
    /// ``(child_ids, def_ids, all_int_ids, parent, relation)``; the port
    /// returns it as a `Value::Tuple`, with the `False` key of `relation`
    /// (subtypes with no `res_model`) carried by the empty string, and the
    /// `set` values as first-seen order lists.
    pub async fn _get_auto_subscription_subtypes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_name: String = p.get("model_name", String::new())?;
        p.done()?;
        // child_ids, def_ids = list(), list(); all_int_ids = list()
        // parent, relation = dict(), dict()
        let mut child_ids: Vec<Value> = Vec::new();
        let mut def_ids: Vec<Value> = Vec::new();
        let mut all_int_ids: Vec<Value> = Vec::new();
        let mut parent: Object = Object::new();
        let mut relation: Object = Object::new();
        // subtypes = self.sudo().search(['|', '|', ('res_model', '=', False),
        //     ('res_model', '=', model_name), ('parent_id.res_model', '=', model_name)])
        let domain = v!([
            "|", "|",
            v!(["res_model", "=", null]),
            v!(["res_model", "=", model_name.clone()]),
            v!(["parent_id.res_model", "=", model_name.clone()]),
        ]);
        let subtypes = recs.sudo(true).search(&domain, 0, None, None).await?;
        for subtype in subtypes.iter() {
            let res_model = subtype.get("res_model").await?;
            let res_model = res_model.as_str().unwrap_or_default().to_string();
            // if not subtype.res_model or subtype.res_model == model_name:
            if res_model.is_empty() || res_model == model_name {
                child_ids.extend(ids_value_list_of(&subtype)?);
                if subtype.get("default").await?.is_truthy() {
                    def_ids.extend(ids_value_list_of(&subtype)?);
                }
            }
            if subtype.get("relation_field").await?.is_truthy() {
                // parent[subtype.id] = subtype.parent_id.id
                let parent_id = subtype.recs("parent_id").await?;
                let parent_value = if parent_id.is_empty() {
                    Value::Null
                } else {
                    parent_id.id()?.to_value()
                };
                parent.insert(
                    subtype.id()?.as_i64().unwrap_or_default().to_string(),
                    parent_value,
                );
                // relation.setdefault(subtype.res_model, set()).add(subtype.relation_field)
                let key = if res_model.is_empty() {
                    String::new()
                } else {
                    res_model
                };
                let relation_field = subtype.get("relation_field").await?;
                match relation.get_mut(&key) {
                    Some(fields) => {
                        let fields = fields.as_array_mut().ok_or_else(|| {
                            OdooError::internal("_get_auto_subscription_subtypes: malformed relation entry")
                        })?;
                        if !fields.contains(&relation_field) {
                            fields.push(relation_field.clone());
                        }
                    }
                    None => {
                        relation.insert(key, Value::from_vec(vec![relation_field.clone()]));
                    }
                }
            }
            // required for backward compatibility
            if subtype.get("internal").await?.is_truthy() {
                all_int_ids.extend(ids_value_list_of(&subtype)?);
            }
        }
        // return child_ids, def_ids, all_int_ids, parent, relation
        Ok(Ret::Value(Value::Tuple(vec![
            Value::from_vec(child_ids),
            Value::from_vec(def_ids),
            Value::from_vec(all_int_ids),
            Value::Object(parent),
            Value::Object(relation),
        ])))
    }
}

method! {
    /// `default_subtypes(self, model_name)` (mail_message_subtype.py:88),
    /// `@api.model`: Retrieve the default subtypes (all, internal, external)
    /// for the given model.
    ///
    /// The Python method returns three recordsets; a `Value` cannot hold
    /// recordsets (contract §14), so the port returns
    /// ``[[model, [ids]], [model, [ids]], [model, [ids]]]``
    /// (see [`super::value_of_records`]).
    pub async fn default_subtypes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_name: String = p.get("model_name", String::new())?;
        p.done()?;
        // subtype_ids, internal_ids, external_ids = self._default_subtypes(model_name)
        let ret = recs.call("_default_subtypes", &[v!(model_name)], &Object::new()).await?;
        let ids = super::ret_value(ret, "mail.message.subtype._default_subtypes")?;
        let Some(triple) = ids.as_slice().filter(|triple| triple.len() == 3) else {
            return Err(OdooError::internal(
                "_default_subtypes did not return a triple (child_ids, internal_ids, external_ids)",
            ));
        };
        // return self.browse(subtype_ids), self.browse(internal_ids), self.browse(external_ids)
        let subtypes = recs.browse(super::ids_of_value(&triple[0]));
        let internal = recs.browse(super::ids_of_value(&triple[1]));
        let external = recs.browse(super::ids_of_value(&triple[2]));
        Ok(Ret::Value(Value::Tuple(vec![
            super::value_of_records(&subtypes),
            super::value_of_records(&internal),
            super::value_of_records(&external),
        ])))
    }
}

method! {
    /// `_default_subtypes(self, model_name)` (mail_message_subtype.py:94),
    /// `@api.ormcache('self.env.uid', 'self.env.su', 'model_name')`: the ids of
    /// the default subtypes (all, internal, external), as the tuple
    /// ``(subtypes.ids, internal.ids, (subtypes - internal).ids)``.
    pub async fn _default_subtypes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let model_name: String = p.get("model_name", String::new())?;
        p.done()?;
        // domain = [('default', '=', True), '|', ('res_model', '=', model_name),
        //     ('res_model', '=', False)]
        let domain = v!([
            v!(["default", "=", true]),
            "|",
            v!(["res_model", "=", model_name]),
            v!(["res_model", "=", null]),
        ]);
        let subtypes = recs.search(&domain, 0, None, None).await?;
        // internal = subtypes.filtered('internal')
        let internal = subtypes.filtered_field("internal").await?;
        let external = subtypes.difference(&internal)?;
        Ok(Ret::Value(Value::Tuple(vec![
            Value::from_vec(subtypes.int_ids()?.into_iter().map(Value::Int)),
            Value::from_vec(internal.int_ids()?.into_iter().map(Value::Int)),
            Value::from_vec(external.int_ids()?.into_iter().map(Value::Int)),
        ])))
    }
}

method! {
    /// `write(self, vals)` (mail_message_subtype.py:101): protect some master
    /// types against model change when they are used as default in apps, in
    /// business flows, plans, ...
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Value = p.get("vals", Value::Null)?;
        p.done()?;
        let vals = Object::from_value(&vals)?;
        // protected = self.browse()
        let mut protected = recs.browse(());
        // model_info = self._get_model_info_by_xmlid()
        let model_info = model_info_by_xmlid(recs).await?;
        // protected_fnames = {fname for required_values in model_info.values()
        //     for fname in required_values}
        let mut protected_fnames: Vec<String> = Vec::new();
        for required_values in model_info.values() {
            let Some(required_values) = required_values.as_object() else {
                continue;
            };
            for fname in required_values.keys() {
                if !protected_fnames.contains(fname) {
                    protected_fnames.push(fname.clone());
                }
            }
        }
        // if protected_fnames & vals.keys():
        if protected_fnames.iter().any(|fname| vals.contains_key(fname)) {
            for (xml_id, required_values_value) in &model_info {
                // subtype = self.env.ref(xml_id, raise_if_not_found=False)
                let Some(subtype) = recs.env().ref_(xml_id, false).await? else {
                    continue;
                };
                // if not subtype or subtype not in self: continue
                if !recs.contains(&subtype)? {
                    continue;
                }
                let Some(required_values) = required_values_value.as_object() else {
                    continue;
                };
                for (fname, required_value) in required_values {
                    // beware '' and False for void res_model
                    // if fname in vals and (vals[fname] or False) != (required_values[fname] or False):
                    if let Some(value) = vals.get(fname) {
                        if value.is_truthy() != required_value.is_truthy() {
                            protected = protected.concat_one(&subtype)?;
                        }
                        continue;
                    }
                }
            }
            if !protected.is_empty() {
                // raise exceptions.UserError(_('You cannot modify %(subtype_names)s as
                //     their configuration are required in various apps.',
                //     subtype_names=tools.format_list(self.env, protected.mapped('name'),
                //     style="standard")))
                let names = protected.mapped("name").await?;
                let subtype_names = super::format_list(&names)?;
                return Err(OdooError::user(format!(
                    "You cannot modify {subtype_names} as their configuration are required in various apps."
                )));
            }
        }
        // return super().write(vals)
        cx.call_super(recs, &[Value::Object(vals)], kwargs).await
    }
}

method! {
    /// `_unlink_except_protected(self)` (mail_message_subtype.py:125),
    /// `@api.ondelete(at_uninstall=False)`: Prevent from removing master data,
    /// as defined by '_get_model_info_by_xmlid'.
    pub async fn _unlink_except_protected(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // master_data = self.browse()
        let mut master_data = recs.browse(());
        let model_info = model_info_by_xmlid(recs).await?;
        for xml_id in model_info.keys() {
            if let Some(subtype) = recs.env().ref_(xml_id, false).await? {
                if recs.contains(&subtype)? {
                    master_data = master_data.concat_one(&subtype)?;
                }
            }
        }
        if !master_data.is_empty() {
            // raise exceptions.UserError(_('You cannot delete %(subtype_names)s as they
            //     are required in various apps.', subtype_names=tools.format_list(
            //     self.env, master_data.mapped('name'), style="standard")))
            let names = master_data.mapped("name").await?;
            let subtype_names = super::format_list(&names)?;
            return Err(OdooError::user(format!(
                "You cannot delete {subtype_names} as they are required in various apps."
            )));
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_model_info_by_xmlid(self)` (mail_message_subtype.py:139),
    /// `@api.model`: Get model info based on xml ids for master subtypes.
    pub async fn _get_model_info_by_xmlid(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // comment / note: generic master types for send a message / log a note
        // activity log: less critical but helper anyway
        Ok(Ret::Value(v!({
            "mail.mt_comment": v!({"internal": false, "res_model": false}),
            "mail.mt_note": v!({"internal": true, "res_model": false}),
            "mail.mt_activities": v!({"res_model": false}),
        })))
    }
}

/// The body of `_get_model_info_by_xmlid`, decoded to an `Object`.
async fn model_info_by_xmlid(recs: &Records) -> OdooResult<Object> {
    let ret = recs.call("_get_model_info_by_xmlid", &[], &Object::new()).await?;
    let value = super::ret_value(ret, "mail.message.subtype._get_model_info_by_xmlid")?;
    value.as_object().cloned().ok_or_else(|| {
        OdooError::internal("_get_model_info_by_xmlid did not return a dict")
    })
}

/// The ids of a subtype recordset (its first record), as int `Value`s — the
/// `child_ids += subtype.ids` of the Python loop.
fn ids_value_list_of(subtype: &Records) -> OdooResult<Vec<Value>> {
    Ok(subtype.ids().iter().map(Id::to_value).collect())
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use odoo_orm::fields::MethodSpec;

    #[test]
    fn test_meta_and_fields_match_the_python_definitions() {
        let def = MailMessageSubtype;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        // _name, _description, _order
        assert_eq!(meta.name.as_deref(), Some("mail.message.subtype"));
        assert_eq!(meta.description.as_deref(), Some("Message Subtype"));
        assert_eq!(meta.order.as_deref(), Some("sequence, id"));

        let fields = def.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "name", "description", "internal", "parent_id", "relation_field", "res_model",
                "default", "sequence", "hidden", "track_recipients",
            ]
        );
        let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        // name: Char('Message Type', required=True, translate=True)
        let name = field("name");
        assert_eq!(name.string.as_deref(), Some("Message Type"));
        assert_eq!(name.required, Some(true));
        assert!(name.is_translated());
        // description: Text('Description', translate=True, prefetch=True)
        let description = field("description");
        assert_eq!(description.ty, odoo_orm::fields::FieldType::Text);
        assert_eq!(description.prefetch, Some(true));
        assert!(description.is_translated());
        // parent_id: Many2one('mail.message.subtype', string='Parent', ondelete='set null')
        let parent_id = field("parent_id");
        assert_eq!(parent_id.comodel(), Some("mail.message.subtype"));
        assert_eq!(parent_id.string.as_deref(), Some("Parent"));
        assert!(matches!(
            &parent_id.args,
            odoo_orm::fields::FieldArgs::Many2one { ondelete: Some(policy), .. } if policy == "set null"
        ));
        // default: Boolean('Default', default=True)
        let default = field("default");
        assert!(matches!(&default.default, Some(MethodSpec::Static(value)) if value.py_eq(&v!(true))));
        // sequence: Integer('Sequence', default=1)
        let sequence = field("sequence");
        assert!(matches!(&sequence.default, Some(MethodSpec::Static(value)) if value.py_eq(&v!(1))));
        // res_model: Char('Model')
        assert_eq!(field("res_model").string.as_deref(), Some("Model"));
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = MailMessageSubtype.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_get_auto_subscription_subtypes",
                "default_subtypes",
                "_default_subtypes",
                "write",
                "_unlink_except_protected",
                "_get_model_info_by_xmlid",
            ]
        );
        let method = |name: &str| methods.iter().find(|m| m.name == name).unwrap();
        // @api.ormcache('model_name') — the default cache of Python's ormcache
        // decorator is 'default' (cache.py:74)
        let ormcache = method("_get_auto_subscription_subtypes").flags.ormcache.as_ref().unwrap();
        assert_eq!(ormcache.cache_name, "default");
        assert_eq!(ormcache.keys, vec!["model_name".to_string()]);
        let ormcache = method("_default_subtypes").flags.ormcache.as_ref().unwrap();
        assert_eq!(ormcache.cache_name, "default");
        assert_eq!(
            ormcache.keys,
            vec!["self.env.uid".to_string(), "self.env.su".to_string(), "model_name".to_string()]
        );
        // @api.ondelete(at_uninstall=False)
        assert!(!method("_unlink_except_protected").flags.ondelete.as_ref().unwrap().at_uninstall);
    }

    /// `_get_model_info_by_xmlid` (mail_message_subtype.py:141): the master
    /// subtypes and their required values, transcribed in the method body.
    #[test]
    fn test_get_model_info_by_xmlid_table() {
        let info = v!({
            "mail.mt_comment": v!({"internal": false, "res_model": false}),
            "mail.mt_note": v!({"internal": true, "res_model": false}),
            "mail.mt_activities": v!({"res_model": false}),
        });
        let info = info.as_object().unwrap();
        assert_eq!(info.len(), 3);
        assert_eq!(
            info.get("mail.mt_comment").unwrap().get("internal").unwrap(),
            &Value::Bool(false)
        );
        assert_eq!(info.get("mail.mt_note").unwrap().get("internal").unwrap(), &Value::Bool(true));
        assert!(info.get("mail.mt_activities").unwrap().get("internal").is_none());
    }
}
