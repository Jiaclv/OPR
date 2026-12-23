//! Port of `odoo/addons/portal/models/res_partner.py` (unit portal-mdl-ir_http):
//! the `res.partner` extension of the portal address forms — the fields a
//! portal customer may edit and the mandatory-field sets of the checkout
//! addresses.
//!
//! The `country_sudo` parameters of the mandatory-field methods cross the
//! dynamic calls as the country id (a recordset cannot travel through a
//! `Value`), so the sudo flag the Python caller put on the recordset does not
//! survive the crossing — the port browses the id on the caller's environment
//! (see the status file). The Python sets travel as arrays in
//! first-occurrence order.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::domains::Domain;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

/// The `Value` a dynamic call returned, when it must carry one (`Ret::None`
/// reads as the falsy `False`).
fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// The recordset a `Ret` is known to carry (`Ret::None` reads as the empty
/// recordset of ``model``, like a falsy Python recordset).
fn ret_records(ret: Ret, model: &Records, what: &str) -> OdooResult<Records> {
    match ret {
        Ret::Records(recs) => Ok(recs),
        Ret::None => Ok(model.browse(())),
        Ret::Value(_) => Err(OdooError::internal(format!("{what} did not return a recordset"))),
    }
}

/// The country a `country_sudo` argument carries (a recordset crossing as its
/// id; a falsy value is the empty recordset, like `res.country()`). The id
/// must be an `Int` (`as_i64`), not any falsy number (`int(False)` is `0`,
/// and `browse(0)` is Python's falsy-real-id assertion).
fn country_of(recs: &Records, value: &Value) -> OdooResult<Records> {
    match value.as_i64() {
        Some(id) => Ok(recs.model("res.country").browse(vec![odoo_orm::identifiers::Id::Db(id)])),
        None if !value.is_truthy() => Ok(recs.model("res.country").browse(())),
        None => Err(OdooError::internal(format!(
            "the country argument should be a record id, got {value}"
        ))),
    }
}

/// The union `a | b` of two Python sets, as arrays in first-occurrence order.
fn set_union(a: &mut Vec<Value>, b: &[Value]) {
    for item in b {
        if !a.contains(item) {
            a.push(item.clone());
        }
    }
}

/// The id of a single record as the `Value` a domain leaf carries (`None`
/// for an empty recordset, like Python's `record.id`).
fn first_id(recs: &Records) -> Value {
    recs.ids().first().map(odoo_orm::identifiers::Id::to_value).unwrap_or(null)
}

/// `class ResPartner(models.Model)`, `_inherit = 'res.partner'`
/// (res_partner.py:7).
pub struct ResPartner;

impl ModelDef for ResPartner {
    fn module(&self) -> &'static str {
        "portal"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["res.partner"])
    }

    fn fields(&self) -> Vec<FieldDef> {
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.model
            Method::new("_get_frontend_writable_fields", _get_frontend_writable_fields).model(),
            Method::new("_can_edit_country", _can_edit_country),
            Method::new("_has_confirmed_documents", _has_confirmed_documents),
            Method::new("_is_main_contact", _is_main_contact),
            Method::new("_can_be_edited_by_current_customer", _can_be_edited_by_current_customer),
            // @api.model
            Method::new("_get_current_partner", _get_current_partner).model(),
            Method::new("_get_delivery_address_domain", _get_delivery_address_domain),
            Method::new("_check_billing_address", _check_billing_address),
            Method::new("_check_delivery_address", _check_delivery_address),
            Method::new("_get_required_address_fields", _get_required_address_fields),
            Method::new("_get_mandatory_billing_address_fields", _get_mandatory_billing_address_fields),
            Method::new("_get_mandatory_delivery_address_fields", _get_mandatory_delivery_address_fields),
            Method::new("_needs_address", _needs_address),
            Method::new("_get_mandatory_address_fields", _get_mandatory_address_fields),
        ]
    }
}

odoo_orm::method! {
    /// `_get_frontend_writable_fields(self)` (res_partner.py:11), `@api.model`:
    /// Define the fields a portal/public user can change on their contact and
    /// address records.
    ///
    /// :rtype: set
    async fn _get_frontend_writable_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(v!([
            "name", "phone", "email", "street", "street2", "city", "city_id", "state_id",
            "country_id", "zip", "zipcode", "vat", "parent_name",
        ])))
    }
}

odoo_orm::method! {
    /// `_can_edit_country(self)` (res_partner.py:21).
    async fn _can_edit_country(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        Ok(Ret::Value(v!(true)))
    }
}

odoo_orm::method! {
    /// `_has_confirmed_documents(self)` (res_partner.py:25): Return whether
    /// customer has any confirm documents or not.
    async fn _has_confirmed_documents(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        recs.ensure_one()?;
        Ok(Ret::Value(v!(false)))
    }
}

odoo_orm::method! {
    /// `_is_main_contact(self)` (res_partner.py:30): Return whether contact
    /// is main contact and not part of actual company.
    async fn _is_main_contact(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // if not self.parent_id:
        //     return True
        if !recs.get("parent_id").await?.is_truthy() {
            return Ok(Ret::Value(v!(true)));
        }
        // contact_children = self.commercial_partner_id.child_ids.filtered(
        //     lambda child: child.type == "contact")
        let contact_children = recs
            .recs("commercial_partner_id")
            .await?
            .recs("child_ids")
            .await?
            .filtered(|child| {
                Box::pin(async move { Ok(child.get("type").await?.as_str() == Some("contact")) })
            })
            .await?;
        // return (len(contact_children) == 1
        //     and contact_children == self
        //     and not self.commercial_partner_id.user_ids)
        let is_main = contact_children.len() == 1
            && contact_children == *recs
            && !recs.recs("commercial_partner_id").await?.recs("user_ids").await?.is_empty();
        Ok(Ret::Value(Value::from(is_main)))
    }
}

odoo_orm::method! {
    /// `_can_be_edited_by_current_customer(self, **kwargs)` (res_partner.py:44):
    /// Return whether partner can be edited by current user.
    async fn _can_be_edited_by_current_customer(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let (_extra_args, extra_kwargs) = p.remaining();
        p.done()?;
        recs.ensure_one()?;
        // current_partner = self._get_current_partner(**kwargs)
        let current_partner = ret_records(
            recs.call("_get_current_partner", &[], &extra_kwargs).await?,
            recs,
            "res.partner._get_current_partner",
        )?;
        // if self == current_partner:
        //     return True
        if *recs == current_partner {
            return Ok(Ret::Value(v!(true)));
        }
        // children_partner_ids = self.env['res.partner']._search([
        //     ('id', 'child_of', current_partner.commercial_partner_id.id),
        //     ('type', 'in', ('invoice', 'delivery', 'other'))])
        let commercial_partner_id = current_partner.recs("commercial_partner_id").await?.id()?.to_value();
        let query = recs
            .model("res.partner")
            ._search(
                &Domain::new(&v!([
                    v!(["id", "child_of", commercial_partner_id]),
                    v!(["type", "in", Value::Tuple(vec![
                        Value::from("invoice"), Value::from("delivery"), Value::from("other"),
                    ])]),
                ]))?,
                0,
                None,
                None,
                true,
                false,
            )
            .await?;
        // return self.id in children_partner_ids
        let self_id = recs.id()?.as_i64().unwrap_or_default();
        Ok(Ret::Value(Value::from(query.get_result_ids().await?.contains(&self_id))))
    }
}

odoo_orm::method! {
    /// `_get_current_partner(self, **kwargs)` (res_partner.py:57), `@api.model`:
    /// Get main partner of the current user base on logged in user and kwargs.
    async fn _get_current_partner(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let (_extra_args, _extra_kwargs) = p.remaining();
        p.done()?;
        // if self.env.user._is_public():
        //     return self.env['res.partner']
        // return self.env.user.partner_id
        let is_public = ret_value(
            recs.env().user().call("_is_public", &[], &Object::new()).await?,
            "res.users._is_public",
        )?;
        if is_public.is_truthy() {
            return Ok(Ret::Records(recs.model("res.partner")));
        }
        Ok(Ret::Records(recs.env().user().recs("partner_id").await?))
    }
}

odoo_orm::method! {
    /// `_get_delivery_address_domain(self)` (res_partner.py:63).
    async fn _get_delivery_address_domain(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // return Domain([
        //     ('id', 'child_of', self.ids),
        //     '|', ('type', 'in', ['delivery', 'other']), ('id', '=', self.id),
        // ])
        let mut ids: Vec<Value> = Vec::new();
        for id in recs.ids() {
            ids.push(id.to_value());
        }
        let domain = Domain::new(&v!([
            v!(["id", "child_of", Value::from_vec(ids)]),
            v!(["|", v!(["type", "in", v!(["delivery", "other"])]), v!(["id", "=", first_id(recs)])]),
        ]))?;
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }
}

odoo_orm::method! {
    /// `_check_billing_address(self, **kwargs)` (res_partner.py:69): Check
    /// that all mandatory billing fields are filled for the given partner.
    ///
    /// :return: Whether all mandatory fields are filled.
    /// :rtype: bool
    async fn _check_billing_address(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let (_extra_args, extra_kwargs) = p.remaining();
        p.done()?;
        recs.ensure_one()?;
        // mandatory_billing_fields = self._get_mandatory_billing_address_fields(
        //     self.country_id, **kwargs)
        let country_id = recs.get("country_id").await?;
        let mandatory = ret_value(
            recs.call("_get_mandatory_billing_address_fields", &[country_id], &extra_kwargs).await?,
            "res.partner._get_mandatory_billing_address_fields",
        )?;
        // return all(self.read(mandatory_billing_fields)[0].values())
        check_all_fields_filled(recs, &mandatory).await
    }
}

odoo_orm::method! {
    /// `_check_delivery_address(self, **kwargs)` (res_partner.py:81): Check
    /// that all mandatory delivery fields are filled for the given partner.
    ///
    /// :param res.partner partner_sudo: The partner whose delivery address to
    ///   check.
    /// :return: Whether all mandatory fields are filled.
    /// :rtype: bool
    async fn _check_delivery_address(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let (_extra_args, extra_kwargs) = p.remaining();
        p.done()?;
        recs.ensure_one()?;
        // mandatory_delivery_fields = self._get_mandatory_delivery_address_fields(
        //     self.country_id, **kwargs)
        let country_id = recs.get("country_id").await?;
        let mandatory = ret_value(
            recs.call("_get_mandatory_delivery_address_fields", &[country_id], &extra_kwargs).await?,
            "res.partner._get_mandatory_delivery_address_fields",
        )?;
        // return all(self.read(mandatory_delivery_fields)[0].values())
        check_all_fields_filled(recs, &mandatory).await
    }
}

/// `all(self.read(mandatory_fields)[0].values())`: every value of the read
/// row is truthy (the row exists — the receiver is a singleton).
async fn check_all_fields_filled(recs: &Records, mandatory_fields: &Value) -> OdooResult<Ret> {
    let names: Vec<&str> = mandatory_fields
        .as_slice()
        .unwrap_or_default()
        .iter()
        .filter_map(|value| value.as_str())
        .collect();
    let row = recs
        .read(Some(&names), "_classic_read")
        .await?
        .into_iter()
        .next()
        .ok_or_else(|| OdooError::internal("IndexError: the read of a singleton returned no row"))?;
    Ok(Ret::Value(Value::from(row.values().all(Value::is_truthy))))
}

// Business Methods (Get address fields)

odoo_orm::method! {
    /// `_get_required_address_fields(self, address_type, country,
    /// use_delivery_as_billing=False, **kwargs)` (res_partner.py:96).
    async fn _get_required_address_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let address_type: String = p.get("address_type", String::new())?;
        let country: Value = p.get("country", Value::Null)?;
        let use_delivery_as_billing: bool = p.get("use_delivery_as_billing", false)?;
        let (_extra_args, extra_kwargs) = p.remaining();
        p.done()?;
        // required_address_fields = set()
        let mut required_address_fields: Vec<Value> = Vec::new();
        // if address_type == 'delivery' or use_delivery_as_billing:
        //     required_address_fields |= self._get_mandatory_delivery_address_fields(
        //         country, **kwargs)
        if address_type == "delivery" || use_delivery_as_billing {
            let fields = ret_value(
                recs.call("_get_mandatory_delivery_address_fields", &[country.clone()], &extra_kwargs).await?,
                "res.partner._get_mandatory_delivery_address_fields",
            )?;
            set_union(&mut required_address_fields, fields.as_slice().unwrap_or_default());
        }
        // if address_type == 'billing' or use_delivery_as_billing:
        //     required_address_fields |= self._get_mandatory_billing_address_fields(
        //         country, **kwargs)
        if address_type == "billing" || use_delivery_as_billing {
            let fields = ret_value(
                recs.call("_get_mandatory_billing_address_fields", &[country], &extra_kwargs).await?,
                "res.partner._get_mandatory_billing_address_fields",
            )?;
            set_union(&mut required_address_fields, fields.as_slice().unwrap_or_default());
        }
        Ok(Ret::Value(Value::from_vec(required_address_fields)))
    }
}

odoo_orm::method! {
    /// `_get_mandatory_billing_address_fields(self, country_sudo, **kwargs)`
    /// (res_partner.py:111): Return the set of mandatory billing field names.
    ///
    /// :param res.country country_sudo: The country to use to build the set
    ///   of mandatory fields.
    /// :return: The set of mandatory billing field names.
    /// :rtype: set
    async fn _get_mandatory_billing_address_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let country_sudo: Value = p.get("country_sudo", Value::Null)?;
        let (_extra_args, extra_kwargs) = p.remaining();
        p.done()?;
        // base_fields = {'name', 'email'}
        // if not self._needs_address(**kwargs):
        //     return base_fields
        // base_fields.add('phone')  # not required for quick checkout (event)
        // return base_fields | self._get_mandatory_address_fields(country_sudo, **kwargs)
        let mut base_fields = mandatory_base_fields(recs, &extra_kwargs).await?;
        let mandatory = ret_value(
            recs.call("_get_mandatory_address_fields", &[country_sudo], &extra_kwargs).await?,
            "res.partner._get_mandatory_address_fields",
        )?;
        set_union(&mut base_fields, mandatory.as_slice().unwrap_or_default());
        Ok(Ret::Value(Value::from_vec(base_fields)))
    }
}

odoo_orm::method! {
    /// `_get_mandatory_delivery_address_fields(self, country_sudo, **kwargs)`
    /// (res_partner.py:124): Return the set of mandatory delivery field
    /// names.
    ///
    /// :param res.country country_sudo: The country to use to build the set
    ///   of mandatory fields.
    /// :return: The set of mandatory delivery field names.
    /// :rtype: set
    async fn _get_mandatory_delivery_address_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let country_sudo: Value = p.get("country_sudo", Value::Null)?;
        let (_extra_args, extra_kwargs) = p.remaining();
        p.done()?;
        // base_fields = {'name', 'email'}
        // if not self._needs_address(**kwargs):
        //     return base_fields
        // base_fields.add('phone')  # not required for quick checkout (event)
        // return base_fields | self._get_mandatory_address_fields(country_sudo, **kwargs)
        let mut base_fields = mandatory_base_fields(recs, &extra_kwargs).await?;
        let mandatory = ret_value(
            recs.call("_get_mandatory_address_fields", &[country_sudo], &extra_kwargs).await?,
            "res.partner._get_mandatory_address_fields",
        )?;
        set_union(&mut base_fields, mandatory.as_slice().unwrap_or_default());
        Ok(Ret::Value(Value::from_vec(base_fields)))
    }
}

/// The `{name, email}` base set, extended with `phone` when the record needs
/// an address (the shared shape of the billing and delivery methods).
async fn mandatory_base_fields(recs: &Records, kwargs: &Object) -> OdooResult<Vec<Value>> {
    let mut base_fields = vec![v!("name"), v!("email")];
    let needs_address = ret_value(
        recs.call("_needs_address", &[], kwargs).await?,
        "res.partner._needs_address",
    )?;
    if !needs_address.is_truthy() {
        return Ok(base_fields);
    }
    base_fields.push(v!("phone")); // not required for quick checkout (event)
    Ok(base_fields)
}

odoo_orm::method! {
    /// `_needs_address(self, **_kwargs)` (res_partner.py:137): Hook meant to
    /// be overridden in other modules.
    async fn _needs_address(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let (_extra_args, _extra_kwargs) = p.remaining();
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(v!(true)))
    }
}

odoo_orm::method! {
    /// `_get_mandatory_address_fields(self, country_sudo, **_kwargs)`
    /// (res_partner.py:141): Return the set of common mandatory address
    /// fields.
    ///
    /// :param res.country country_sudo: The country to use to build the set
    ///   of mandatory fields.
    /// :return: The set of common mandatory address field names.
    /// :rtype: set
    async fn _get_mandatory_address_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let country_sudo: Value = p.get("country_sudo", Value::Null)?;
        let (_extra_args, _extra_kwargs) = p.remaining();
        p.done()?;
        let country = country_of(recs, &country_sudo)?;
        // field_names = {
        //     'street', country_sudo._get_partner_city_field(), 'country_id'}
        let city_field = ret_value(
            country.call("_get_partner_city_field", &[], &Object::new()).await?,
            "res.country._get_partner_city_field",
        )?;
        let mut field_names = vec![v!("street"), city_field, v!("country_id")];
        // if country_sudo.state_required:
        //     field_names.add('state_id')
        if country.get("state_required").await?.is_truthy() {
            field_names.push(v!("state_id"));
        }
        // if country_sudo.zip_applicability == 'required':
        //     field_names.add('zip')
        if country.get("zip_applicability").await?.as_str() == Some("required") {
            field_names.push(v!("zip"));
        }
        Ok(Ret::Value(Value::from_vec(field_names)))
    }
}

/// The classes of this file, for the unit's `defs()`.
pub fn defs() -> Vec<std::sync::Arc<dyn ModelDef>> {
    vec![std::sync::Arc::new(ResPartner)]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The method registrations of the extension, with the decorators.
    #[test]
    fn extension_shape() {
        assert_eq!(
            ResPartner.methods().iter().map(|method| method.name).collect::<Vec<_>>(),
            [
                "_get_frontend_writable_fields",
                "_can_edit_country",
                "_has_confirmed_documents",
                "_is_main_contact",
                "_can_be_edited_by_current_customer",
                "_get_current_partner",
                "_get_delivery_address_domain",
                "_check_billing_address",
                "_check_delivery_address",
                "_get_required_address_fields",
                "_get_mandatory_billing_address_fields",
                "_get_mandatory_delivery_address_fields",
                "_needs_address",
                "_get_mandatory_address_fields",
            ],
        );
        // @api.model on _get_frontend_writable_fields and _get_current_partner
        let model_methods: Vec<&str> =
            ResPartner.methods().iter().filter(|m| m.flags.model).map(|m| m.name).collect();
        assert_eq!(model_methods, vec!["_get_frontend_writable_fields", "_get_current_partner"]);
    }

    /// The frontend-writable fields, in the literal order of the Python set
    /// display.
    #[tokio::test]
    async fn frontend_writable_fields() {
        let fields = _get_frontend_writable_fields(&empty_records(), &[], &Object::new(), &mut test_ctx())
            .await
            .unwrap();
        assert_eq!(
            ret_value(fields, "x").unwrap(),
            v!([
                "name", "phone", "email", "street", "street2", "city", "city_id", "state_id",
                "country_id", "zip", "zipcode", "vat", "parent_name",
            ]),
        );
    }

    /// The set union keeps the first-occurrence order, like the port's set
    /// convention.
    #[test]
    fn set_union_order() {
        let mut base = vec![v!("name"), v!("email"), v!("phone")];
        set_union(&mut base, &[v!("street"), v!("email"), v!("zip")]);
        assert_eq!(
            base,
            vec![v!("name"), v!("email"), v!("phone"), v!("street"), v!("zip")],
        );
    }

    /// The country of a falsy id is the empty recordset stand-in (the id-only
    /// crossing); a non-id truthy value is an internal error.
    #[tokio::test]
    async fn country_of_falsy_and_bad_values() {
        let recs = empty_records();
        assert!(country_of(&recs, &v!(false)).unwrap().is_empty());
        assert!(country_of(&recs, &null).unwrap().is_empty());
        assert_eq!(country_of(&recs, &v!(42)).unwrap().ids().len(), 1);
        assert!(country_of(&recs, &v!([1, 2])).is_err());
        assert!(country_of(&recs, &v!("nope")).is_err());
    }

    // -- test plumbing ------------------------------------------------------

    /// An environment over a minimal registry (res.partner and res.country
    /// classes) for the direct method calls that never touch `recs` (or only
    /// browse ids).
    fn empty_records() -> Records {
        let mut registry = odoo_orm::registry::Registry::init("test_db", Vec::new());
        for name in ["res.partner", "res.country"] {
            let mut class = ModelClass::new(name, ModelMeta::new(name));
            class.fields.insert("id".into(), FieldDef::id());
            registry.set_model(name, std::sync::Arc::new(class));
        }
        let env = odoo_orm::environments::Environment::detached(std::sync::Arc::new(registry));
        env.model("res.partner")
    }

    /// A `MethodCtx` for the direct calls of the tests (the chain is empty;
    /// the tested bodies never call `super()`).
    fn test_ctx() -> MethodCtx {
        MethodCtx::new(std::sync::Arc::new(MethodChain::from_methods(vec![])), 0)
    }
}
