//! Port of the import machinery of
//! `odoo/addons/product/models/product_product.py` (unit
//! product-mdl-product_product): the `import_attribute_values` field and the
//! `_load_records_write` / `_load_records_create` / `load` overrides
//! (product_product.py:630-708, :887-893).

use std::collections::BTreeSet;

use odoo::prelude::*;
use odoo_orm::domains::Domain;
use odoo_orm::identifiers::Id;
use odoo_orm::method;
use odoo_orm::method::{Params, Ret};

use crate::product_product::{db_ids_of_value, rec_ids_value, ret_object, ret_records};

/// Python `split(values)` of `_load_records_write`: the set of
/// `(attribute, value)` tuples of one `import_attribute_values` cell.
fn split_attribute_values(values: &str) -> BTreeSet<Vec<String>> {
    values
        .split(',')
        .map(|attr| attr.split(':').map(str::trim).map(str::to_string).collect::<Vec<String>>())
        .collect()
}

method! {
    /// `_inverse_import_attribute_values(self)` (product_product.py:630).
    pub async fn _inverse_import_attribute_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        // Python: `raise ValueError('This field can only be used to import products.')`
        Err(OdooError::internal("This field can only be used to import products."))
    }
}

method! {
    /// `_compute_import_attribute_values(self)` (product_product.py:634),
    /// `@api.depends('product_template_attribute_value_ids')`.
    pub async fn _compute_import_attribute_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for product in recs.iter() {
            // Python: `product.import_attribute_values = ','.join(sorted(
            //     f'{ptav.attribute_line_id.attribute_id.name}:{ptav.product_attribute_value_id.name}'
            //     for ptav in product.product_template_attribute_value_ids))`
            let ptavs = product.recs("product_template_attribute_value_ids").await?;
            let mut values = Vec::with_capacity(ptavs.len());
            for ptav in ptavs.iter() {
                let attribute_name = ptav
                    .recs("attribute_line_id")
                    .await?
                    .recs("attribute_id")
                    .await?
                    .get("name")
                    .await?
                    .to_string();
                let value_name = ptav.recs("product_attribute_value_id").await?.get("name").await?.to_string();
                values.push(format!("{attribute_name}:{value_name}"));
            }
            values.sort();
            product.set("import_attribute_values", Value::from(values.join(","))).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_load_records_write(self, values)` (product_product.py:666).
    pub async fn _load_records_write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mut values: Object = p.get("values", Object::new())?;
        p.done()?;
        // Python: `import_attribute_values = values.get('import_attribute_values', '')`
        let import_attribute_values =
            values.get("import_attribute_values").and_then(Value::as_str).unwrap_or_default().to_string();
        if import_attribute_values.is_empty() {
            return cx.call_super(recs, args, kwargs).await;
        }
        // Python: `attribute_values = split(import_attribute_values)`
        let attribute_values = split_attribute_values(&import_attribute_values);
        // Python: `existing_values = split(self.import_attribute_values)`
        let existing_value_string = recs.get("import_attribute_values").await?.to_string();
        let existing_values = split_attribute_values(&existing_value_string);
        if attribute_values != existing_values {
            // Python: `raise ValidationError(self.env._('The exitings product has different attribute value.
            //     "%(imported_values)s" is not equivalent to "%(existing_values)s" for
            //     "%(external_id)s", "%(id)s"', imported_values=..., existing_values=...,
            //     external_id=self.get_external_id()[self.id], id=self.id))`
            let external_ids = ret_object(
                recs.call("get_external_id", &[], &Object::new()).await?,
                "product.product.get_external_id",
            )?;
            let external_id = recs
                .get("id")
                .await?
                .as_i64()
                .and_then(|id| external_ids.get(&id.to_string()))
                .cloned()
                .unwrap_or(Value::Str(String::new()));
            let id = recs.get("id").await?.to_string();
            return Err(OdooError::validation(format!(
                "The exitings product has different attribute value. \"{import_attribute_values}\" is not \
                 equivalent to \"{existing_value_string}\" for \"{}\", \"{id}\"",
                external_id.to_string(),
            )));
        }
        // Python: `values = {key: val for key, val in values.items()
        //     if val and key != 'import_attribute_values'}`
        let filtered = values
            .iter()
            .filter(|(key, val)| val.is_truthy() && key.as_str() != "import_attribute_values")
            .map(|(key, val)| (key.clone(), val.clone()))
            .collect::<Vec<(String, Value)>>();
        values = filtered.into_iter().collect();
        // Python: `return super()._load_records_write(values)`
        cx.call_super(recs, &[Value::Object(values)], &Object::new()).await
    }
}

method! {
    /// `_load_records_create(self, data_list)` (product_product.py:691): the
    /// import of products with attribute values, creating the attributes,
    /// values, templates, lines and template attribute values on the fly.
    pub async fn _load_records_create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let data_list: Value = p.get("data_list", Value::Null)?;
        p.done()?;
        let data_items = data_list.as_slice().unwrap_or_default().to_vec();
        let mut data_list: Vec<Object> = Vec::with_capacity(data_items.len());
        for item in &data_items {
            data_list.push(Object::from_value(item)?);
        }
        // Python: `with_import_values = [vals for vals in data_list if vals.get('import_attribute_values')]`
        //         `without_import_values = [vals for vals in data_list if not vals.get('import_attribute_values')]`
        let mut with_import_values: Vec<Object> = Vec::new();
        let mut without_import_values: Vec<Object> = Vec::new();
        for vals in data_list {
            if vals.get("import_attribute_values").map(Value::is_truthy).unwrap_or(false) {
                with_import_values.push(vals);
            } else {
                without_import_values.push(vals);
            }
        }
        if with_import_values.is_empty() {
            return cx.call_super(recs, args, kwargs).await;
        }
        // Python: `imported_product = super()._load_records_create(without_import_values)`
        let imported_product = ret_records(
            cx.call_super(
                recs,
                &[Value::from_vec(without_import_values.into_iter().map(Value::Object).collect::<Vec<Value>>())],
                &Object::new(),
            )
            .await?,
            "product.product._load_records_create super",
        )?;
        let mut with_import_values = with_import_values;
        for vals in with_import_values.iter_mut() {
            // Python: `vals['name'] = (vals.get('name') or '').strip()`
            let name = vals.get("name").map(Value::to_string).unwrap_or_default().trim().to_string();
            vals.insert("name".to_string(), Value::from(name.clone()));
            if name.is_empty() && !vals.get("product_tmpl_id").map(Value::is_truthy).unwrap_or(false) {
                // Python: `raise ValueError(self.env._('Unable to import products with attribute values
                //     but without name of product set'))`
                return Err(OdooError::internal(
                    "Unable to import products with attribute values but without name of product set",
                ));
            }
        }
        // Python: `contexted = self.sudo().with_context(
        //     create_product_product=False, update_product_template_attribute_values=True)`
        let contexted = recs
            .sudo(true)
            .with_context(vals! {"create_product_product": false, "update_product_template_attribute_values": true});
        let pt = contexted.model("product.template");
        let pp = contexted.model("product.product");
        let pa = contexted.model("product.attribute");
        let pav_model = contexted.model("product.attribute.value");
        let ptal = contexted.model("product.template.attribute.line");

        // ###############################################
        // # Search product.attribute.value or create it #
        // ###############################################

        // load/parse attribute value data
        // Python: `attribute_to_values = defaultdict(OrderedSet)` — attribute
        // name => list of value names, in insertion order
        let mut attribute_order: Vec<String> = Vec::new();
        let mut attribute_to_values: std::collections::HashMap<String, Vec<String>> = std::collections::HashMap::new();
        for vals in with_import_values.iter() {
            let import_values = vals.get("import_attribute_values").and_then(Value::as_str).unwrap_or_default().to_string();
            let mut current_values: Vec<String> = Vec::new();
            for value in import_values.split(',') {
                // Python: `attribute_name, value_name = value.split(':', 1) if ':' in value else (None, value)`
                let (attribute_name, value_name) = match value.split_once(':') {
                    Some((attribute_name, value_name)) => {
                        (Some(attribute_name.trim().to_string()), value_name.trim().to_string())
                    }
                    None => (None, value.trim().to_string()),
                };
                let Some(attribute_name) = attribute_name else {
                    // Python: `raise ValueError(self.env._("Unable to import products with attribute value
                    //     without attribute name (defined as: attribute:value): %s", ...))`
                    return Err(OdooError::internal(format!(
                        "Unable to import products with attribute value without attribute name (defined as: \
                         attribute:value): {import_values}"
                    )));
                };
                // Python: `if attribute_name in current_values:`
                if current_values.iter().any(|name| name == &attribute_name) {
                    // Python: `raise ValueError(self.env._("It is not possible to import different values
                    //     for the same attribute: %s", ...))`
                    return Err(OdooError::internal(format!(
                        "It is not possible to import different values for the same attribute: {import_values}"
                    )));
                }
                // Python: `if value_name in current_values[attribute_name]:`
                if current_values.contains(&value_name) {
                    // Python: `raise ValueError(self.env._("Duplicate values in attribute values are not
                    //     allowed: %s", ...))`
                    return Err(OdooError::internal(format!(
                        "Duplicate values in attribute values are not allowed: {import_values}"
                    )));
                }
                current_values.push(value_name.clone());
                let attribute_values = attribute_to_values.entry(attribute_name.clone()).or_default();
                if !attribute_values.contains(&value_name) {
                    attribute_values.push(value_name);
                }
                if !attribute_order.contains(&attribute_name) {
                    attribute_order.push(attribute_name);
                }
            }
        }

        // create missing attribute
        // Python: `pa_records = {}  # attribute_name => Record<'product.attribute'>`
        let mut pa_records: std::collections::HashMap<String, i64> = std::collections::HashMap::new();
        let pa_name_list =
            Value::from_vec(attribute_order.iter().map(|name| Value::from(name.clone())).collect::<Vec<Value>>());
        let existing_attributes = pa.search(&v!([v!(["name", "in", pa_name_list])]), 0, None, None).await?;
        for pa_record in existing_attributes.iter() {
            let name = pa_record.get("name").await?.to_string();
            pa_records.entry(name).or_insert(pa_record.get("id").await?.as_i64().unwrap_or_default());
        }
        // Python: `missing_pa = [{'name': attribute_name, 'create_variant': 'dynamic',
        //     'display_type': 'radio'} for attribute_name in attribute_to_values
        //     if attribute_name not in pa_records]`
        let mut missing_pa: Vec<Object> = Vec::new();
        for attribute_name in &attribute_order {
            if !pa_records.contains_key(attribute_name) {
                missing_pa.push(vals! {
                    "name": attribute_name.clone(),
                    "create_variant": "dynamic",
                    "display_type": "radio",
                });
            }
        }
        if !missing_pa.is_empty() {
            let created = ret_records(
                pa.call(
                    "create",
                    &[Value::from_vec(missing_pa.into_iter().map(Value::Object).collect::<Vec<Value>>())],
                    &Object::new(),
                )
                .await?,
                "product.attribute.create",
            )?;
            for pa_record in created.iter() {
                let name = pa_record.get("name").await?.to_string();
                pa_records.insert(name, pa_record.get("id").await?.as_i64().unwrap_or_default());
            }
        }

        // search attribute values
        // Python: `pa_pav_records = {}  # (attribute_name, value_name) => Record<'product.attribute.value'>`
        let mut pa_pav_records: std::collections::HashMap<(String, String), i64> = std::collections::HashMap::new();
        // Python: `pav_to_attribute` stands for `pav.attribute_id.id`, read on
        // the records of the search/create steps
        let mut pav_to_attribute: std::collections::HashMap<i64, i64> = std::collections::HashMap::new();
        // Python: `domain = Domain(False)`
        let mut domain = Domain::false_();
        for attribute_name in &attribute_order {
            let value_names = attribute_to_values.get(attribute_name).cloned().unwrap_or_default();
            // Python: `domain |= Domain('name', 'in', value_names) & Domain('attribute_id.name', '=', attribute_name)`
            let branch = Domain::condition(
                "name",
                "in",
                Value::from_vec(value_names.into_iter().map(Value::from).collect::<Vec<Value>>()),
            )
            .and_(Domain::condition("attribute_id.name", "=", v!(attribute_name)));
            domain = domain.or_(branch);
        }
        let existing_values = pav_model.search(&Value::from_vec(domain.iter_legacy()), 0, None, None).await?;
        for pav_record in existing_values.iter() {
            let attribute = pav_record.recs("attribute_id").await?;
            let attribute_id = attribute.get("id").await?.as_i64().unwrap_or_default();
            let attribute_name = attribute.get("name").await?.to_string();
            let value_name = pav_record.get("name").await?.to_string();
            let pav_id = pav_record.get("id").await?.as_i64().unwrap_or_default();
            pa_records.insert(attribute_name.clone(), attribute_id);
            pa_pav_records.insert((attribute_name, value_name), pav_id);
            pav_to_attribute.insert(pav_id, attribute_id);
        }

        // create missing attribute values
        // Python: `missing_pav = [{'name': value_name, 'attribute_id': pa_records[attribute_name].id} ...]`
        let mut missing_pav: Vec<Object> = Vec::new();
        for attribute_name in &attribute_order {
            let attribute_id = pa_records.get(attribute_name).copied().unwrap_or_default();
            for value_name in attribute_to_values.get(attribute_name).cloned().unwrap_or_default() {
                if !pa_pav_records.contains_key(&(attribute_name.clone(), value_name.clone())) {
                    missing_pav.push(vals! {
                        "name": value_name.clone(),
                        "attribute_id": attribute_id,
                    });
                }
            }
        }
        if !missing_pav.is_empty() {
            let created = ret_records(
                pav_model.call(
                    "create",
                    &[Value::from_vec(missing_pav.into_iter().map(Value::Object).collect::<Vec<Value>>())],
                    &Object::new(),
                )
                .await?,
                "product.attribute.value.create",
            )?;
            for pav_record in created.iter() {
                let attribute_name = pav_record.recs("attribute_id").await?.get("name").await?.to_string();
                let attribute_id = pav_record.recs("attribute_id").await?.get("id").await?.as_i64().unwrap_or_default();
                let value_name = pav_record.get("name").await?.to_string();
                let pav_id = pav_record.get("id").await?.as_i64().unwrap_or_default();
                pa_pav_records.insert((attribute_name, value_name), pav_id);
                pav_to_attribute.insert(pav_id, attribute_id);
            }
        }

        // ########################################
        // # Search product.template or create it #
        // ########################################

        // Python: `product_templates = PT.search(
        //     Domain('name', 'in', [vals['name'] for vals in with_import_values]) |
        //     Domain('id', 'in', [vals.get('product_tmpl_id') for vals in with_import_values]))`
        let names = with_import_values
            .iter()
            .map(|vals| Value::from(vals.get("name").map(Value::to_string).unwrap_or_default()))
            .collect::<Vec<Value>>();
        let template_ids = with_import_values
            .iter()
            .map(|vals| vals.get("product_tmpl_id").cloned().unwrap_or(Value::Bool(false)))
            .collect::<Vec<Value>>();
        let product_templates = ret_records(
            pt.call(
                "search",
                &[Value::from_vec(
                    Domain::condition("name", "in", Value::from_vec(names))
                        .or_(Domain::condition("id", "in", Value::from_vec(template_ids)))
                        .iter_legacy(),
                )],
                &Object::new(),
            )
            .await?,
            "product.template.search",
        )?;
        // Python: `id2template = dict(zip(product_templates.ids, product_templates))` — the
        // port keeps the template ids
        let mut id2template: std::collections::HashMap<i64, i64> = std::collections::HashMap::new();
        for record in product_templates.iter() {
            if let Some(id) = record.get("id").await?.as_i64() {
                id2template.insert(id, id);
            }
        }
        // Python: `name2template = dict(zip(product_templates.mapped('name'), product_templates))`
        let mut name2template: std::collections::HashMap<String, i64> = std::collections::HashMap::new();
        for record in product_templates.iter() {
            let name = record.get("name").await?.to_string();
            let id = record.get("id").await?.as_i64().unwrap_or_default();
            name2template.insert(name, id);
        }
        // Python: `template_vals_list = {}`
        let mut template_order: Vec<String> = Vec::new();
        let mut template_vals_list: std::collections::HashMap<String, Object> = std::collections::HashMap::new();
        for vals in with_import_values.iter() {
            let name = vals.get("name").map(Value::to_string).unwrap_or_default();
            // Python: `if name and name not in name2template and name not in template_vals_list:`
            if !name.is_empty() && !name2template.contains_key(&name) && !template_vals_list.contains_key(&name) {
                // Python: `{key: value for key, value in vals.items() if PT._fields[key].required}`
                let mut required_vals = Object::new();
                for (key, value) in vals.iter() {
                    let field = pt.class().get_field(key)?;
                    if field.required == Some(true) {
                        required_vals.insert(key.clone(), value.clone());
                    }
                }
                template_order.push(name.clone());
                template_vals_list.insert(name, required_vals);
            }
        }

        // create the first product to have default values
        // Python: `created_templates = PT.with_context(create_product_product=True).create(
        //     list(template_vals_list.values()))`
        let mut created_templates = pt.clone();
        if !template_order.is_empty() {
            let vals_list = template_order
                .iter()
                .filter_map(|name| template_vals_list.get(name))
                .map(|vals| Value::Object(vals.clone()))
                .collect::<Vec<Value>>();
            created_templates = ret_records(
                pt.with_context(vals! {"create_product_product": true})
                    .call("create", &[Value::from_vec(vals_list)], &Object::new())
                    .await?,
                "product.template.create",
            )?;
        }
        for record in created_templates.iter() {
            let id = record.get("id").await?.as_i64().unwrap_or_default();
            let name = record.get("name").await?.to_string();
            id2template.insert(id, id);
            name2template.insert(name, id);
        }

        // Python: `field_names = list(with_import_values[0])`
        let field_names = with_import_values[0].keys().cloned().collect::<Vec<String>>();
        // Python: `default_values = {values['product_tmpl_id'][0]: values for values in
        //     (product_templates.product_variant_id + created_templates.product_variant_id)
        //     .read(fields=['product_tmpl_id'] + field_names)}`
        let variants = product_templates
            .recs("product_variant_id")
            .await?
            .concat_one(&created_templates.recs("product_variant_id").await?)?;
        let mut read_fields = vec!["product_tmpl_id"];
        read_fields.extend(field_names.iter().map(String::as_str));
        let mut default_values: std::collections::HashMap<i64, Object> = std::collections::HashMap::new();
        if !variants.is_empty() {
            let rows = variants.read(Some(&read_fields), "_classic_read").await?;
            for row in rows {
                // Python: `values['product_tmpl_id'][0]` — the m2o read gives
                // the (id, name) pair; the port's read gives the id or the pair
                let template_value = row.get("product_tmpl_id").cloned().unwrap_or(Value::Bool(false));
                let template_id = template_value
                    .as_slice()
                    .and_then(|pair| pair.first().and_then(Value::as_i64))
                    .or_else(|| template_value.as_i64());
                if let Some(id) = template_id {
                    default_values.insert(id, row);
                }
            }
        }

        // Remove the useless product created with the product template.
        // It has no attribute value; it is not supposed to exist because we created some variants.
        // Python: `useless_products = PP.search(
        //     Domain('product_tmpl_id', 'in', id2template.keys()) &
        //     Domain('product_template_attribute_value_ids', '=', False))`
        let id2template_keys = Value::from_vec(id2template.keys().copied().map(Value::Int).collect::<Vec<Value>>());
        let useless_products = ret_records(
            pp.call(
                "search",
                &[Value::from_vec(
                    Domain::condition("product_tmpl_id", "in", id2template_keys)
                        .and_(Domain::condition("product_template_attribute_value_ids", "=", Value::Bool(false)))
                        .iter_legacy(),
                )],
                &Object::new(),
            )
            .await?,
            "product.product.search",
        )?;
        // Python: `useless_products._unlink_or_archive()`
        useless_products.call("_unlink_or_archive", &[], &Object::new()).await?;

        // ############################################################################
        // # Create product.template.attribute.line if not exists or update value_ids #
        // ############################################################################

        // Python: `pt_to_attribute_to_values` — `(template_id, attribute_id) => list(pav ids)`
        let mut ptal_order: Vec<(i64, i64)> = Vec::new();
        let mut pt_to_attribute_to_values: std::collections::HashMap<(i64, i64), Vec<i64>> = std::collections::HashMap::new();
        for vals in with_import_values.iter() {
            let import_values = vals.get("import_attribute_values").and_then(Value::as_str).unwrap_or_default().to_string();
            for value in import_values.split(',') {
                // Python: `attribute_name, value_name = value.split(':', 1)`
                let Some((attribute_name, value_name)) = value.split_once(':') else { continue };
                let attribute_name = attribute_name.trim();
                let value_name = value_name.trim();
                // Python: `pt = id2template.get(vals.get('product_tmpl_id')) or name2template.get(vals['name'])`
                let template_id = match vals.get("product_tmpl_id").and_then(Value::as_i64).and_then(|id| id2template.get(&id)) {
                    Some(id) => *id,
                    None => name2template
                        .get(&vals.get("name").map(Value::to_string).unwrap_or_default())
                        .copied()
                        .ok_or_else(|| OdooError::internal("the imported product has no template"))?,
                };
                // Python: `pav = pa_pav_records[attribute_name.strip(), value_name.strip()]`
                let pav_id = *pa_pav_records
                    .get(&(attribute_name.to_string(), value_name.to_string()))
                    .ok_or_else(|| OdooError::internal("the imported attribute value was not found"))?;
                // Python: `pt_to_attribute_to_values[pt.id, pav.attribute_id.id].append(pav)`
                let attribute_id = pav_to_attribute.get(&pav_id).copied().unwrap_or_default();
                let entry = pt_to_attribute_to_values.entry((template_id, attribute_id)).or_default();
                if !entry.contains(&pav_id) {
                    entry.push(pav_id);
                }
                if !ptal_order.contains(&(template_id, attribute_id)) {
                    ptal_order.push((template_id, attribute_id));
                }
            }
        }
        // Python: `domain = Domain(False); for template_id, attribute_id in pt_to_attribute_to_values:
        //     domain |= (Domain('product_tmpl_id', '=', template_id) & Domain('attribute_id', '=', attribute_id))`
        let mut ptal_domain = Domain::false_();
        for (template_id, attribute_id) in &ptal_order {
            let branch = Domain::condition("product_tmpl_id", "=", Value::Int(*template_id))
                .and_(Domain::condition("attribute_id", "=", Value::Int(*attribute_id)));
            ptal_domain = ptal_domain.or_(branch);
        }
        // Python: `template_attribute_to_ptal` — `(template_id, attribute_id) => ptal`
        let mut template_attribute_to_ptal: std::collections::HashMap<(i64, i64), i64> = std::collections::HashMap::new();
        let existing_ptals = ret_records(
            ptal.call("search", &[Value::from_vec(ptal_domain.iter_legacy())], &Object::new()).await?,
            "product.template.attribute.line.search",
        )?;
        for ptal_record in existing_ptals.iter() {
            let template_id = ptal_record.recs("product_tmpl_id").await?.get("id").await?.as_i64().unwrap_or_default();
            let attribute_id = ptal_record.recs("attribute_id").await?.get("id").await?.as_i64().unwrap_or_default();
            let ptal_id = ptal_record.get("id").await?.as_i64().unwrap_or_default();
            template_attribute_to_ptal.insert((template_id, attribute_id), ptal_id);
        }
        // Python: `ptals_to_create = []`
        let mut ptals_to_create: Vec<Object> = Vec::new();
        for (template_id, attribute_id) in &ptal_order {
            match template_attribute_to_ptal.get(&(*template_id, *attribute_id)) {
                Some(&ptal_id) => {
                    // Python: `ptal.value_ids |= ptal.value_ids.browse().union(pavs)` — add the new value ids
                    let mut ptal_record = ptal.browse(vec![Id::Db(ptal_id)]);
                    for record in existing_ptals.iter() {
                        if record.get("id").await.unwrap_or(Value::Bool(false)).as_i64() == Some(ptal_id) {
                            ptal_record = record.clone();
                            break;
                        }
                    }
                    let existing_values = ptal_record.recs("value_ids").await?;
                    let pav_ids =
                        pt_to_attribute_to_values.get(&(*template_id, *attribute_id)).cloned().unwrap_or_default();
                    let pavs = existing_values.browse(pav_ids.into_iter().map(Id::Db).collect::<Vec<_>>());
                    let combined = existing_values.union_one(&pavs)?;
                    ptal_record.set("value_ids", rec_ids_value(&combined)?).await?;
                }
                None => {
                    // Python: `ptals_to_create.append({'product_tmpl_id': template_id,
                    //     'attribute_id': attribute_id, 'value_ids': [value.id for value in pavs]})`
                    let value_ids = pt_to_attribute_to_values
                        .get(&(*template_id, *attribute_id))
                        .cloned()
                        .unwrap_or_default();
                    ptals_to_create.push(vals! {
                        "product_tmpl_id": *template_id,
                        "attribute_id": *attribute_id,
                        "value_ids": Value::from_vec(value_ids.into_iter().map(Value::Int).collect::<Vec<Value>>()),
                    });
                }
            }
        }
        if !ptals_to_create.is_empty() {
            let created = ret_records(
                ptal.call(
                    "create",
                    &[Value::from_vec(ptals_to_create.into_iter().map(Value::Object).collect::<Vec<Value>>())],
                    &Object::new(),
                )
                .await?,
                "product.template.attribute.line.create",
            )?;
            for ptal_record in created.iter() {
                let template_id = ptal_record.recs("product_tmpl_id").await?.get("id").await?.as_i64().unwrap_or_default();
                let attribute_id = ptal_record.recs("attribute_id").await?.get("id").await?.as_i64().unwrap_or_default();
                let ptal_id = ptal_record.get("id").await?.as_i64().unwrap_or_default();
                template_attribute_to_ptal.insert((template_id, attribute_id), ptal_id);
            }
        }

        // ############################################
        // # Get the product.template.attribute.value #
        // ############################################

        // Python: `template_value_to_ptav` — `(template_id, pav_id) => ptav`
        let mut template_value_to_ptav: std::collections::HashMap<(i64, i64), i64> = std::collections::HashMap::new();
        for (template_id, attribute_id) in &ptal_order {
            let Some(&ptal_id) = template_attribute_to_ptal.get(&(*template_id, *attribute_id)) else { continue };
            let mut ptal_record = ptal.browse(vec![Id::Db(ptal_id)]);
            for record in existing_ptals.iter() {
                if record.get("id").await.unwrap_or(Value::Bool(false)).as_i64() == Some(ptal_id) {
                    ptal_record = record.clone();
                    break;
                }
            }
            for pav_id in pt_to_attribute_to_values.get(&(*template_id, *attribute_id)).cloned().unwrap_or_default() {
                // Python: `template_attribute_to_ptal[template_id, attribute_id]
                //     .product_template_value_ids.filtered(
                //         lambda v: v.product_attribute_value_id.id == pav.id)`
                let ptav = ptal_record
                    .recs("product_template_value_ids")
                    .await?
                    .filtered(|v| {
                        Box::pin(async move {
                            Ok(v.recs("product_attribute_value_id").await?.get("id").await?.as_i64() == Some(pav_id))
                        })
                    })
                    .await?;
                if let Some(id) = ptav.int_ids()?.first() {
                    template_value_to_ptav.insert((*template_id, pav_id), *id);
                }
            }
        }

        // ##################################################
        // # Update data to import without constraint error #
        // ##################################################

        for vals in with_import_values.iter_mut() {
            // Python: `name = vals.pop('name')`
            let name = vals.shift_remove("name").map(|v| v.to_string()).unwrap_or_default();
            // Python: `if not vals.get('product_tmpl_id'): vals['product_tmpl_id'] = name2template[name].id`
            if !vals.get("product_tmpl_id").map(Value::is_truthy).unwrap_or(false) {
                let template_id = name2template
                    .get(&name)
                    .ok_or_else(|| OdooError::internal("the imported product has no template"))?;
                vals.insert("product_tmpl_id".to_string(), Value::Int(*template_id));
            }
            let template_id = vals.get("product_tmpl_id").and_then(Value::as_i64).unwrap_or_default();
            // Python: `vals['product_template_attribute_value_ids'] = [
            //     template_value_to_ptav[vals['product_tmpl_id'], pav.id].id
            //     for value in vals.pop('import_attribute_values').split(',')
            //     if ((p := value.split(':', 1)) and (pav := pa_pav_records[p[0].strip(), p[1].strip()]))]`
            let import_values = vals
                .shift_remove("import_attribute_values")
                .map(|v| v.to_string())
                .unwrap_or_default();
            let mut ptav_ids: Vec<Value> = Vec::new();
            for value in import_values.split(',') {
                let Some((attribute_name, value_name)) = value.split_once(':') else { continue };
                let Some(&pav_id) = pa_pav_records.get(&(attribute_name.trim().to_string(), value_name.trim().to_string()))
                else {
                    continue;
                };
                if let Some(&ptav_id) = template_value_to_ptav.get(&(template_id, pav_id)) {
                    ptav_ids.push(Value::Int(ptav_id));
                }
            }
            vals.insert("product_template_attribute_value_ids".to_string(), Value::from_vec(ptav_ids));
        }

        // If the imported cell/column is empty, use the default value (the first product value from the template)
        // Python: `new_data_list = [{key: value if value else
        //     default_values[vals['product_tmpl_id']].get(key, False)
        //     for key, value in vals.items() if key not in ('import_attribute_values', 'id')}
        //     for vals in with_import_values]`
        let mut new_data_list: Vec<Object> = Vec::with_capacity(with_import_values.len());
        for vals in with_import_values.iter() {
            let template_id = vals.get("product_tmpl_id").and_then(Value::as_i64).unwrap_or_default();
            let defaults = default_values.get(&template_id);
            let mut new_vals = Object::new();
            for (key, value) in vals.iter() {
                if key == "import_attribute_values" || key == "id" {
                    continue;
                }
                if value.is_truthy() {
                    new_vals.insert(key.clone(), value.clone());
                } else {
                    new_vals.insert(
                        key.clone(),
                        defaults.and_then(|d| d.get(key)).cloned().unwrap_or(Value::Bool(false)),
                    );
                }
            }
            new_data_list.push(new_vals);
        }
        // Python: `products = super()._load_records_create(new_data_list)`
        let products = ret_records(
            cx.call_super(
                recs,
                &[Value::from_vec(new_data_list.into_iter().map(Value::Object).collect::<Vec<Value>>())],
                &Object::new(),
            )
            .await?,
            "product.product._load_records_create super",
        )?;
        // Python: `return imported_product.exists() + products`
        let existing_imported = imported_product.exists().await?;
        Ok(existing_imported.concat_one(&products)?.into())
    }
}

method! {
    /// `load(self, fields, data)` (product_product.py:888), `@api.model`.
    pub async fn load(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fields: Vec<String> = p.get("fields", Vec::new())?;
        let data: Value = p.get("data", Value::Null)?;
        p.done()?;
        // Python: `if 'import_attribute_values' in fields and not self.env.context.get('from_template_import'):`
        if fields.iter().any(|name| name == "import_attribute_values")
            && !recs.env().context().get("from_template_import").map(Value::is_truthy).unwrap_or(false)
        {
            // Python: `res = self.env['product.template'].load(fields, data)`
            let mut res = ret_object(
                recs.model("product.template")
                    .call(
                        "load",
                        &[Value::from_vec(fields.iter().map(Value::from).collect::<Vec<Value>>()), data],
                        &Object::new(),
                    )
                    .await?,
                "product.template.load",
            )?;
            // Python: `res['ids'] = self.search(Domain('product_tmpl_id', 'in', res['ids'])).ids`
            let res_ids = res.get("ids").cloned().unwrap_or(Value::Bool(false));
            let products = ret_records(
                recs.call(
                    "search",
                    &[v!([v!([
                        "product_tmpl_id",
                        "in",
                        db_ids_of_value(&res_ids).into_iter().map(Value::Int).collect::<Vec<Value>>(),
                    ])])],
                    &Object::new(),
                )
                .await?,
                "product.product.search",
            )?;
            res.insert("ids".to_string(), rec_ids_value(&products)?);
            return Ok(Ret::Value(Value::Object(res)));
        }
        cx.call_super(recs, args, kwargs).await
    }
}
