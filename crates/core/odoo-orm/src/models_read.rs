//! Port of `odoo/orm/models.py` lines 2798-2819 and 3016-3339 — the reading
//! side of `BaseModel`: `read`, `_read_format`, `_fetch_field`, `fetch`,
//! `_determine_fields_to_fetch`, `_fetch_query`, `get_metadata` and
//! `get_base_url` (unit: orm-read).
//!
//! The access bookkeeping `env._add_to_access_cache(fetched)` of `fetch` and
//! `search_fetch` (environments.py, a warm-up of the read-access cache) is
//! skipped: the port keeps no such method (see the status file) — skipping it
//! only misses the cache, never a permission.

use std::collections::HashSet;

use indexmap::IndexMap;
use odoo::prelude::*;
use odoo_tools::sql::SQL;

use crate::domains::Domain;
use crate::fields::{FieldDef, FieldType};
use crate::identifiers::Id;
use crate::method::{Method, Params, Ret};
use crate::query::Query;
use crate::records::Records;

/// `odoo/tools/constants.py:16`: the size above which a recordset stops
/// prefetching (`BIG_RECORDSET_SIZE`).
pub const BIG_RECORDSET_SIZE: usize = 10_000;

/// `models.py:325`: the log-access columns read by `get_metadata`.
pub const LOG_ACCESS_COLUMNS: &[&str] = &["create_uid", "create_date", "write_uid", "write_date"];

/// `odoo.tools.split_every(n, iterable)`: the ids in chunks of ``n`` elements.
fn split_every(n: usize, ids: &[Id]) -> Vec<&[Id]> {
    ids.chunks(n.max(1)).collect()
}

impl Records {
    /// `read(fields=None, load='_classic_read')` (models.py:2798): read the
    /// requested fields for the records in ``self``, and return their values
    /// as a list of dicts. A high-level method that is not supposed to be
    /// overridden; see `_fetch_query` and `_read_format` to modify how fields
    /// are read from the database.
    pub async fn read(&self, fields: Option<&[&str]>, load: &str) -> OdooResult<Vec<Object>> {
        // Python: `if not fields: fields = list(self.fields_get(attributes=()))`
        let owned: Vec<String> = match fields {
            Some(fields) if !fields.is_empty() => fields.iter().map(|name| name.to_string()).collect(),
            _ => {
                let descriptions = self.fields_get(None, Some(&[])).await?;
                descriptions.keys().cloned().collect()
            }
        };
        let fields: Vec<&str> = owned.iter().map(String::as_str).collect();
        // Python: `elif not self and not self.env.su:` — check the field
        // access now, otherwise it is done during fetch()
        if self.is_empty() && !self.env().su() {
            self._determine_fields_to_fetch(Some(&fields), false).await?;
        }
        self.origin().fetch(Some(&fields)).await?;
        self._read_format(&fields, load).await
    }

    /// `_read_format(fnames, load='_classic_read')` (models.py:3016): return a
    /// list of dictionaries mapping field names to their values, with one
    /// dictionary per record that exists. The output format is the one
    /// expected from the `read` method; the values come from the cache
    /// without doing a query when it is avoidable.
    pub async fn _read_format(&self, fnames: &[&str], load: &str) -> OdooResult<Vec<Object>> {
        // Python: `data = [(record, {'id': record.id}) for record in self]`
        let mut data: Vec<(Records, Object)> = Vec::with_capacity(self.len());
        for record in self.iter() {
            let mut vals = Object::new();
            vals.insert("id".to_string(), record.id()?.to_value());
            data.push((record, vals));
        }
        let use_display_name = load == "_classic_read";
        for name in fnames {
            let field = self.class().get_field(name)?;
            if field.ty == FieldType::Properties {
                // Python: convert everything (record existences, display
                // name, ...) in batch with `convert_to_read_multi`
                let mut values_list = Vec::new();
                let mut records_ids = Vec::new();
                for (record, vals) in data.iter_mut() {
                    match record.get(name).await {
                        Ok(value) => {
                            values_list.push(value);
                            records_ids.push(record.ids()[0].clone());
                        }
                        Err(err) if err.exception_type() == "MissingError" => vals.clear(),
                        Err(err) => return Err(err),
                    }
                }
                let records = self.browse(records_ids);
                let results = crate::fields_properties::properties_convert_to_read_multi(field, &values_list, &records, true).await?;
                for ((_, vals), convert_result) in data.iter_mut().zip(results) {
                    vals.insert(name.to_string(), convert_result);
                }
                continue;
            }
            for (record, vals) in data.iter_mut() {
                // missing records have their vals empty
                if vals.is_empty() {
                    continue;
                }
                // Python: `vals[name] = convert(record[name], record,
                // use_display_name)`; a missing record clears its vals
                let value = match record.get(name).await {
                    Ok(value) => value,
                    Err(err) if err.exception_type() == "MissingError" => {
                        vals.clear();
                        continue;
                    }
                    Err(err) => return Err(err),
                };
                let converted = match (field.ty, load) {
                    (FieldType::Binary, "web") => binary_convert(field, &value, record).await?,
                    _ => field.convert_to_read(&value, record, use_display_name).await?,
                };
                vals.insert(name.to_string(), converted);
            }
        }
        // Python: `result = [vals for record, vals in data if vals]`
        Ok(data
            .into_iter()
            .filter_map(|(_, vals)| if vals.is_empty() { None } else { Some(vals) })
            .collect())
    }

    /// `_fetch_field(field)` (models.py:3079): read from the database in
    /// order to fetch ``field`` for ``self`` in cache.
    pub async fn _fetch_field(&self, field: &FieldDef) -> OdooResult<()> {
        // determine which fields can be prefetched. Python:
        // `if field.prefetch and self.env.context.get('prefetch_fields',
        // len(self) < BIG_RECORDSET_SIZE)` — the port's `prefetch` parameter
        // carries the boolean part of the Python prefetch group
        let prefetch = self
            .env()
            .context()
            .get("prefetch_fields")
            .map(Value::is_truthy)
            .unwrap_or(self.len() < BIG_RECORDSET_SIZE);
        let mut fnames = Vec::new();
        if field.prefetch == Some(true) && prefetch {
            // select fields with the same prefetch group, discarding the
            // fields with groups that the user may not access
            for (_, other) in &self.class().fields {
                if other.prefetch == field.prefetch && self.has_field_access(other, "read").await? {
                    fnames.push(other.name.clone());
                }
            }
            if !fnames.iter().any(|name| name == &field.name) {
                fnames.push(field.name.clone());
            }
        } else {
            fnames.push(field.name.clone());
        }
        let names: Vec<&str> = fnames.iter().map(String::as_str).collect();
        self.fetch(Some(&names)).await
    }

    /// `fetch(field_names=None)` (models.py:3100): make sure the given fields
    /// are in memory for the records in ``self``, by fetching what is
    /// necessary from the database. Non-stored computed fields are computed,
    /// and their dependencies are fetched with stored fields.
    pub async fn fetch(&self, field_names: Option<&[&str]>) -> OdooResult<()> {
        // Python: `self = self._origin` — filtered out new records
        let this = self.origin();
        // Python: `if not self or not (field_names is None or field_names): return`
        let has_names = field_names.is_some_and(|names| !names.is_empty());
        if this.is_empty() || !(field_names.is_none() || has_names) {
            return Ok(());
        }
        let fields_to_fetch = this._determine_fields_to_fetch(field_names, true).await?;

        // first determine a query that satisfies the domain and access rules
        let mut queries: Vec<Query> = Vec::new();
        // Python: `if any(field.column_type for field in fields_to_fetch):`
        if fields_to_fetch.iter().any(|field| field.column_type().is_some()) {
            for ids in split_every(BIG_RECORDSET_SIZE, this.ids()) {
                let domain = Domain::condition("id", "in", Value::from_vec(ids.iter().map(Id::to_value)));
                queries.push(this._search(&domain, 0, None, None, false, false).await?);
            }
        } else {
            // Python:
            //     try: self.check_access('read')
            //     except MissingError:
            //         self = self.exists()
            //         self.check_access('read')
            // Method fetch() should never raise a MissingError, but method
            // check_access() can; restrict 'self' to existing records to
            // avoid an extra exists() at the end of the method.
            let mut this = this;
            let access = this.check_access("read").await;
            if let Err(err) = access {
                if matches!(err, OdooError::MissingError(_)) {
                    this = this.exists().await?;
                    this.check_access("read").await?;
                } else {
                    return Err(err);
                }
            }
            if fields_to_fetch.is_empty() {
                return Ok(());
            }
            // The query is split into domains of BIG_RECORDSET_SIZE so no one
            // query would have a domain large enough to spill to disk.
            for ids in split_every(BIG_RECORDSET_SIZE, this.ids()) {
                queries.push(this.browse(ids)._as_query(false)?);
            }
            return fetch_query_part(&this, &queries, &fields_to_fetch, field_names).await;
        }
        fetch_query_part(&this, &queries, &fields_to_fetch, field_names).await
    }

    /// `_determine_fields_to_fetch(field_names=None, ignore_when_in_cache=
    /// False)` (models.py:3172): return the fields to fetch from database
    /// among the given field names, following the dependencies of computed
    /// fields. Used by `fetch` and `search_fetch`. An `AccessError` when
    /// trying to fetch fields the user does not have access to.
    pub async fn _determine_fields_to_fetch(
        &self,
        field_names: Option<&[&str]>,
        ignore_when_in_cache: bool,
    ) -> OdooResult<Vec<FieldDef>> {
        // Python: `if field_names is None:` — all the accessible fields
        // marked with `prefetch=True`
        let Some(field_names) = field_names else {
            let mut fields = Vec::new();
            for (_, field) in &self.class().fields {
                if field.prefetch == Some(true) && self.has_field_access(field, "read").await? {
                    fields.push(field.clone());
                }
            }
            return Ok(fields);
        };
        if field_names.is_empty() {
            return Ok(Vec::new());
        }
        let mut fields_to_fetch: Vec<FieldDef> = Vec::new();
        let mut fields_todo: std::collections::VecDeque<FieldDef> = std::collections::VecDeque::new();
        // Python: `fields_done = {self._fields['id']}` — trick: ignore 'id'
        let mut fields_done: HashSet<String> = HashSet::from(["id".to_string()]);
        for field_name in field_names {
            let Some(field) = self.class().field(field_name) else {
                return Err(OdooError::internal(format!(
                    "Invalid field {field_name:?} on {:?}",
                    self.model_name(),
                )));
            };
            self.check_field_access(field, "read").await?;
            fields_todo.push_back(field.clone());
        }
        while let Some(field) = fields_todo.pop_front() {
            if !fields_done.insert(field.name.clone()) {
                continue;
            }
            // Python: `if ignore_when_in_cache and not
            // any(field._cache_missing_ids(self)): continue` — the field is
            // already in cache: don't fetch it
            if ignore_when_in_cache && self.env().cache().get_missing_ids(self, &field).await?.is_empty() {
                continue;
            }
            if field.store == Some(true) {
                fields_to_fetch.push(field);
            } else {
                // optimization: fetch field dependencies
                let key = crate::fields::field_key(&field.model_name, &field.name);
                let depends = self.env().registry().field_depends.get(&key).cloned().unwrap_or_default();
                for dotname in depends {
                    let dep_name = dotname.split('.').next().unwrap_or_default();
                    let Some(dep_field) = self.class().field(dep_name) else { continue };
                    if (dep_field.store != Some(true) || dep_field.prefetch == Some(true))
                        && self.has_field_access(dep_field, "read").await?
                    {
                        fields_todo.push_back(dep_field.clone());
                    }
                }
            }
        }
        Ok(fields_to_fetch)
    }

    /// `_fetch_query(query, fields)` (models.py:3231): fetch the given fields
    /// from the given query, put them in cache, and return the fetched
    /// records. May be overridden to change what fields to actually fetch, or
    /// to change the values that are put in cache.
    pub async fn _fetch_query(&self, query: &Query, fields: &[FieldDef]) -> OdooResult<Records> {
        // determine columns fields and those with their own read() method
        let mut column_fields: IndexMap<String, FieldDef> = IndexMap::new();
        let mut other_fields: IndexMap<String, FieldDef> = IndexMap::new();
        for field in fields {
            if field.name == "id" {
                continue;
            }
            // Python: `assert field.store or field.compute_sql` — the port
            // has no compute_sql (dropped with the SQL-computed fields)
            debug_assert!(field.store == Some(true), "{} is not stored", field.display_name());
            let target = if field.column_type().is_some() { &mut column_fields } else { &mut other_fields };
            target.insert(field.name.clone(), field.clone());
        }

        let fetched = if !column_fields.is_empty() {
            // the query may involve several tables: we need fully-qualified
            // names. Python wraps each field SQL with its `to_flush` fields;
            // the port's SQL carries no flush bookkeeping (see the status
            // file), so the term is used as is
            let mut sql_terms = vec![SQL::identifier_sub(&self.class().table(), "id")?];
            for field in column_fields.values() {
                sql_terms.push(query.table().get(&field.name)?);
            }
            // select the given columns from the rows in the query
            let rows = self.env().execute_query(&query.select(&sql_terms)?).await?;
            if rows.is_empty() {
                return Ok(self.browse(()));
            }
            // rows = [(id1, a1, b1), (id2, a2, b2), ...]
            // column_values = [(id1, id2, ...), (a1, a2, ...), (b1, b2, ...)]
            let width = sql_terms.len();
            let mut column_values: Vec<Vec<Value>> = vec![Vec::with_capacity(rows.len()); width];
            for row in &rows {
                for (index, value) in row.iter().enumerate() {
                    column_values[index].push(value.clone());
                }
            }
            let ids = column_values.remove(0);
            let ids = ids.iter().map(Id::from_value).collect::<OdooResult<Vec<_>>>()?;
            let fetched = self.browse(ids);
            // store values in cache, but without overwriting (Python:
            // `field._insert_cache(fetched, values)`, a `cache.setdefault`)
            for (field, values) in column_fields.values().zip(column_values) {
                self.env().cache().update(&fetched, field, values, false).await?;
            }
            fetched
        } else {
            // Python: `fetched = self.browse(query)` — a recordset over the
            // query result; the port materializes the ids, since its
            // recordsets hold ids (contract §6)
            let ids = query.get_result_ids().await?;
            self.browse(ids.into_iter().map(Id::Db).collect::<Vec<_>>())
        };

        // process non-column fields
        if !fetched.is_empty() {
            for field in other_fields.values() {
                // Python: `field.read(fetched)` — dispatched per type
                match field.ty {
                    FieldType::One2many | FieldType::Many2many => crate::fields_relational::read(field, &fetched).await?,
                    FieldType::Binary | FieldType::Image => crate::fields_binary::read(field, &fetched).await?,
                    _ => {
                        return Err(OdooError::internal(format!(
                            "Method read() undefined on {}",
                            field.display_name(),
                        )))
                    }
                }
            }
        }
        Ok(fetched)
    }

    /// `get_metadata()` (models.py:3288): return some metadata about the
    /// given records: `id`, `create_uid`, `create_date`, `write_uid`,
    /// `write_date`, `xmlid`, `noupdate` and `xmlids` per record.
    pub async fn get_metadata(&self) -> OdooResult<Vec<Object>> {
        // Python: `IrModelData = self.env['ir.model.data'].sudo()`
        let ir_model_data = self.env().model("ir.model.data").sudo(true);
        let mut res: Vec<Object> = if self.class().log_access() {
            self.read(Some(LOG_ACCESS_COLUMNS), "_classic_read").await?
        } else {
            // Python: `[{'id': x} for x in self.ids]`
            self.ids()
                .iter()
                .map(|id| {
                    let mut row = Object::new();
                    row.insert("id".to_string(), id.to_value());
                    row
                })
                .collect()
        };

        // Python: `xml_data = defaultdict(list)`; the search is dynamic
        // (`ir.model.data`, unit base-ir-model-data)
        let domain = v!([
            v!(["model", "=", self.model_name()]),
            v!(["res_id", "in", Value::from_vec(self.ids().iter().map(Id::to_value))]),
        ]);
        let fields = Value::from_vec([v!("res_id"), v!("noupdate"), v!("module"), v!("name")]);
        let kwargs = vals! {"order": "id DESC"};
        let imds = match ir_model_data.call("search_read", &[domain, fields], &kwargs).await? {
            Ret::Value(value) => value.as_slice().map(<[Value]>::to_vec).unwrap_or_default(),
            _ => return Err(OdooError::internal("ir.model.data.search_read() did not return a value")),
        };
        let mut xml_data: IndexMap<i64, Vec<Value>> = IndexMap::new();
        for imd in &imds {
            let res_id = imd.get("res_id").and_then(Value::as_i64).unwrap_or_default();
            let module = imd.get("module").and_then(Value::as_str).unwrap_or_default();
            let name = imd.get("name").and_then(Value::as_str).unwrap_or_default();
            let mut entry = Object::new();
            entry.insert("xmlid".to_string(), Value::from(format!("{module}.{name}")));
            entry.insert("noupdate".to_string(), imd.get("noupdate").cloned().unwrap_or(Value::Bool(false)));
            xml_data.entry(res_id).or_default().push(Value::Object(entry));
        }

        for row in &mut res {
            let id = row.get("id").and_then(Value::as_i64).unwrap_or_default();
            let entries = xml_data.get(&id).cloned().unwrap_or_default();
            // Python: `main = xml_data.get(r['id'], [{}])[-1]`
            let main = entries.last().and_then(Value::as_object).cloned().unwrap_or_default();
            let xmlid = main.get("xmlid").cloned().unwrap_or(Value::Bool(false));
            let noupdate = main.get("noupdate").cloned().unwrap_or(Value::Bool(false));
            row.insert("xmlid".to_string(), xmlid);
            row.insert("noupdate".to_string(), noupdate);
            // Python: `r['xmlids'] = xml_data.get(r['id'], [])[::-1]`
            row.insert("xmlids".to_string(), Value::from_vec(entries.into_iter().rev()));
        }
        Ok(res)
    }

    /// `get_base_url()` (models.py:3329): return rooturl for a specific
    /// record — the `web.base.url` ir.config_parameter by default.
    pub async fn get_base_url(&self) -> OdooResult<String> {
        if self.len() > 1 {
            return Err(OdooError::internal(format!("Expected singleton or no record: {self}")));
        }
        // Python: `self.env['ir.config_parameter'].sudo().get_str('web.base.url')`
        // (unit base-ir-config)
        let ret = self
            .env()
            .model("ir.config_parameter")
            .sudo(true)
            .call("get_str", &[v!("web.base.url")], &Object::new())
            .await?;
        match ret {
            Ret::Value(value) => Ok(value.to_string()),
            _ => Err(OdooError::internal("ir.config_parameter.get_str() did not return a value")),
        }
    }
}

/// The tail of `fetch` (models.py:3141-3170), shared by both branches: fetch
/// the fields of every query, force the computation of the non-stored fields
/// named in ``field_names``, and possibly raise for the records that could
/// not be read. ``this`` is the (possibly narrowed) recordset Python keeps in
/// ``self``.
async fn fetch_query_part(
    this: &Records,
    queries: &[Query],
    fields_to_fetch: &[FieldDef],
    field_names: Option<&[&str]>,
) -> OdooResult<()> {
    // Python: `fetched = self.browse().union(
    //     self._fetch_query(query, fields_to_fetch) for query in queries)`
    let mut parts = Vec::with_capacity(queries.len());
    for query in queries {
        parts.push(this._fetch_query(query, fields_to_fetch).await?);
    }
    let fetched = this.browse(()).union(parts)?;
    let env = this.env();
    // Python: `if not env.su: env._add_to_access_cache(fetched)` — a warm-up
    // of the read-access cache (environments.py); the port keeps no such
    // method (the same skip as `_search`, see its status file): skipping it
    // only misses the cache, never a permission.
    // force computation of fields
    for field_name in field_names.into_iter().flatten() {
        let field = this.class().get_field(field_name)?;
        if field.store != Some(true) && !env.cache().get_missing_ids(&fetched, field).await?.is_empty() {
            let _ = fetched.mapped(field_name).await?;
        }
    }
    // possibly raise exception for the records that could not be read.
    // Python compares the ids as sets; the port's recordset equality is
    // order-sensitive, so the sets are compared here
    let same_ids = {
        let this_ids: HashSet<&Id> = this.ids().iter().collect();
        let fetched_ids: HashSet<&Id> = fetched.ids().iter().collect();
        this_ids == fetched_ids
    };
    if !env.su() && !same_ids {
        // Python:
        //     forbidden = (self - fetched).exists()
        //     if not forbidden: return
        //     if forbidden.has_access('read'):
        //         self.sudo().fetch(field_names)
        //     else:
        //         forbidden.invalidate_recordset([f.name for f in fields_to_fetch])
        //         domain = self._access_domain('read')
        //         raise forbidden._make_access_error_message('read', domain)
        let forbidden = this.difference(&fetched)?.exists().await?;
        if forbidden.is_empty() {
            return Ok(());
        }
        // Given that we have a cache of read permissions, the record may be
        // inaccessible from the query, however it was marked as accessible.
        // In such a case, read the fields in sudo. (Box::pin cuts the
        // fetch → fetch_query_part recursion, like Python's `self.sudo().fetch()`.)
        if forbidden.has_access("read").await? {
            Box::pin(this.sudo(true).fetch(field_names)).await?;
        } else {
            // avoid cache pollution
            let fnames: Vec<&str> = fields_to_fetch.iter().map(|field| field.name.as_str()).collect();
            forbidden.invalidate_recordset(Some(&fnames), true).await?;
            let domain = this.access_domain("read").await?;
            return Err(forbidden.make_access_error_message("read", &domain).await?);
        }
    }
    Ok(())
}

/// The `binary_convert(value, record, use_display_name)` closure of
/// `_read_format` (models.py:3050): the `load == 'web'` format of binary
/// fields, with the file name, the content (for new records) and the size.
async fn binary_convert(field: &FieldDef, value: &Value, record: &Records) -> OdooResult<Value> {
    // Python: `if not value: return False`
    if !crate::fields_binary::binary_is_truthy(value) {
        return Ok(Value::Bool(false));
    }
    let content = crate::fields_binary::binary_content(value).unwrap_or_default();
    let mut res = Object::new();
    // Python: include the file name
    let filename = crate::fields_binary::binary_filename(value);
    if !filename.is_empty() && filename != field.name {
        res.insert("filename".to_string(), Value::from(filename));
    }
    // Python: for NewIds, always include the content
    // (`include_content = not any(record._ids)`)
    if record.ids().iter().all(|id| !id.is_truthy()) {
        res.insert("content".to_string(), Value::from(crate::fields_binary::base64_encode(content)));
    }
    // Python: `res['size'] = value.size`
    res.insert("size".to_string(), Value::from(content.len() as i64));
    // Python: `res['checksum'] = value.checksum` — the sha1 of the content
    // (`BinaryValue.checksum`, fields_binary.py:441, backed by
    // `Attachment._compute_checksum`: `hashlib.sha1(bin_data or b'').hexdigest()`)
    use sha1::{Digest, Sha1};
    let mut hasher = Sha1::new();
    hasher.update(content);
    res.insert("checksum".to_string(), Value::from(hex::encode(hasher.finalize())));
    Ok(Value::Object(res))
}

// ---------------------------------------------------------------------------
// The registered methods (docs/ORM_DESIGN.md §5).
// ---------------------------------------------------------------------------

crate::method! {
    /// `read(fields=None, load='_classic_read')` (models.py:2798).
    pub async fn read(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fields: Option<Vec<String>> = p.opt("fields")?;
        let load: String = p.get("load", "_classic_read".to_string())?;
        p.done()?;
        let names = fields.as_deref().map(|fields| fields.iter().map(String::as_str).collect::<Vec<_>>());
        let rows = recs.read(names.as_deref(), &load).await?;
        Ok(Ret::Value(Value::from_vec(rows)))
    }

    /// `_read_format(fnames, load='_classic_read')` (models.py:3016).
    #[allow(non_snake_case)]
    pub async fn _read_format(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fnames: Vec<String> = p.get("fnames", Vec::new())?;
        let load: String = p.get("load", "_classic_read".to_string())?;
        p.done()?;
        let names = fnames.iter().map(String::as_str).collect::<Vec<_>>();
        let rows = recs._read_format(&names, &load).await?;
        Ok(Ret::Value(Value::from_vec(rows)))
    }

    /// `_fetch_field(field)` (models.py:3079). Deviation: a `Field` object
    /// cannot travel through `call` (contract §13), the registered form takes
    /// the field *name*.
    #[allow(non_snake_case)]
    pub async fn _fetch_field(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field_name: String = p.get("field", String::new())?;
        p.done()?;
        let field = recs.class().get_field(&field_name)?;
        recs._fetch_field(field).await?;
        Ok(Ret::None)
    }

    /// `fetch(field_names=None)` (models.py:3100).
    pub async fn fetch(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field_names: Option<Vec<String>> = p.opt("field_names")?;
        p.done()?;
        let names = field_names.as_deref().map(|names| names.iter().map(String::as_str).collect::<Vec<_>>());
        recs.fetch(names.as_deref()).await?;
        Ok(Ret::None)
    }

    /// `_determine_fields_to_fetch(field_names=None, ignore_when_in_cache=
    /// False)` (models.py:3172). Deviation: the Python returns `Field`
    /// objects, which cannot travel through `call` (contract §13); the
    /// registered form returns the field *names*.
    #[allow(non_snake_case)]
    pub async fn _determine_fields_to_fetch(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field_names: Option<Vec<String>> = p.opt("field_names")?;
        let ignore_when_in_cache: bool = p.get("ignore_when_in_cache", false)?;
        p.done()?;
        let names = field_names.as_deref().map(|names| names.iter().map(String::as_str).collect::<Vec<_>>());
        let fields = recs._determine_fields_to_fetch(names.as_deref(), ignore_when_in_cache).await?;
        Ok(Ret::Value(Value::from_vec(fields.into_iter().map(|field| Value::from(field.name.as_str())))))
    }

    /// `_fetch_query(query, fields)` (models.py:3231). Deviation: the `Query`
    /// argument cannot travel through `call` (contract §13) — use the
    /// inherent [`Records::_fetch_query`]; the registered form only exists so
    /// that the method chain is complete (addons override `_fetch_query`).
    #[allow(non_snake_case)]
    pub async fn _fetch_query(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Err(OdooError::internal(
            "_fetch_query() takes a Query object, which cannot travel through call(); use the inherent Records::_fetch_query",
        ))
    }

    /// `get_metadata()` (models.py:3288).
    pub async fn get_metadata(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let rows = recs.get_metadata().await?;
        Ok(Ret::Value(Value::from_vec(rows)))
    }

    /// `get_base_url()` (models.py:3329).
    pub async fn get_base_url(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let url = recs.get_base_url().await?;
        Ok(Ret::Value(Value::from(url)))
    }
}

/// The base methods of this module, for [`crate::models::base_model_methods`].
pub fn base_methods() -> Vec<Method> {
    vec![
        Method::new("read", read).readonly(),
        Method::new("_read_format", _read_format).private(),
        Method::new("_fetch_field", _fetch_field).private(),
        Method::new("fetch", fetch).private(),
        Method::new("_determine_fields_to_fetch", _determine_fields_to_fetch).private(),
        Method::new("_fetch_query", _fetch_query).private(),
        Method::new("get_metadata", get_metadata),
        Method::new("get_base_url", get_base_url),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::environments::Environment;
    use crate::method::MethodCtx;
    use crate::model_class::{MethodChain, ModelClass, ModelMeta};
    use crate::registry::Registry;
    use std::sync::Arc;

    /// Set the field up on its model (`Field._setup_attrs__`), like the
    /// registry composition does.
    fn defined(model: &str, field: FieldDef) -> FieldDef {
        let name = field.name.clone();
        let mut field = field;
        field.setup_attrs(model, &name);
        field
    }

    /// Install the base method chains on a class, plus the given extras —
    /// most-derived first, like the registry composition (the extras stand
    /// for the overrides this fixture provides).
    fn install_base_methods_with(mut class: ModelClass, extras: &[(&'static str, crate::method::MethodFn)]) -> ModelClass {
        let mut chains: IndexMap<String, Vec<Method>> = IndexMap::new();
        for (name, func) in extras {
            chains.entry(name.to_string()).or_default().push(Method::new(name, *func));
        }
        for method in crate::models::base_model_methods() {
            chains.entry(method.name.to_string()).or_default().push(method);
        }
        for (name, methods) in chains {
            class.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
        }
        class
    }

    /// A registry with `res.partner(name, active, note(no prefetch), secret
    /// (groups), description(computed))`, `res.users(has_groups)`,
    /// `ir.model.data(search_read)` and `ir.config_parameter(get_str)`, with
    /// the base method chains installed. The ids 1 and 2 exist in cache.
    fn test_env(su: bool) -> (Environment, Arc<ModelClass>) {
        let mut registry = Registry::init("test_db_read", Vec::new());

        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        class.fields.insert("id".into(), defined("res.partner", FieldDef::id()));
        class.fields.insert("active".into(), defined("res.partner", FieldDef::boolean("active").store(true)));
        class.fields.insert("name".into(), defined("res.partner", FieldDef::char("name").store(true)));
        class.fields.insert(
            "note".into(),
            defined("res.partner", FieldDef::text("note").store(true).prefetch(false)),
        );
        class.fields.insert(
            "secret".into(),
            defined("res.partner", FieldDef::char("secret").store(true).groups("base.group_secret")),
        );
        // the log-access columns, read by get_metadata (the comodel res.users
        // is registered below)
        class.fields.insert(
            "create_uid".into(),
            defined("res.partner", FieldDef::many2one("create_uid", "res.users").store(true)),
        );
        class.fields.insert(
            "create_date".into(),
            defined("res.partner", FieldDef::datetime("create_date").store(true)),
        );
        class.fields.insert(
            "write_uid".into(),
            defined("res.partner", FieldDef::many2one("write_uid", "res.users").store(true)),
        );
        class.fields.insert(
            "write_date".into(),
            defined("res.partner", FieldDef::datetime("write_date").store(true)),
        );
        class.fields.insert(
            "description".into(),
            defined(
                "res.partner",
                // a non-stored computed field, depending on name (the registry
                // composition fills `field_depends`; done below)
                FieldDef::char("description").compute("_compute_description"),
            ),
        );
        let class = Arc::new(install_base_methods_with(class, &[("_compute_description", dummy)]));
        registry.set_model("res.partner", Arc::clone(&class));

        // res.users: the `has_groups` the field access checks call; the test
        // user is in no group
        let mut users = ModelClass::new("res.users", ModelMeta::new("res.users"));
        users.fields.insert("id".into(), defined("res.users", FieldDef::id()));
        users.fields.insert("name".into(), defined("res.users", FieldDef::char("name").store(true)));
        users.fields.insert(
            "display_name".into(),
            defined("res.users", FieldDef::char("display_name").compute("_compute_display_name")),
        );
        registry.set_model("res.users", Arc::new(install_base_methods_with(users, &[
            ("has_groups", user_has_groups),
            ("_has_group", user_has_groups),
        ])));

        let mut ir_data = ModelClass::new("ir.model.data", ModelMeta::new("ir.model.data"));
        ir_data.fields.insert("id".into(), defined("ir.model.data", FieldDef::id()));
        registry.set_model("ir.model.data", Arc::new(install_base_methods_with(ir_data, &[
            ("search_read", search_read_empty),
        ])));

        let mut ir_config = ModelClass::new("ir.config_parameter", ModelMeta::new("ir.config_parameter"));
        ir_config.fields.insert("id".into(), defined("ir.config_parameter", FieldDef::id()));
        registry.set_model("ir.config_parameter", Arc::new(install_base_methods_with(ir_config, &[
            ("get_str", get_str_base_url),
        ])));

        // ir.model._get, used by check_field_access for the error messages
        let mut ir_model = ModelClass::new("ir.model", ModelMeta::new("ir.model"));
        ir_model.fields.insert("id".into(), defined("ir.model", FieldDef::id()));
        ir_model.fields.insert("name".into(), defined("ir.model", FieldDef::char("name").store(true)));
        let ir_model = Arc::new(install_base_methods_with(ir_model, &[("_get", ir_model_get)]));
        registry.set_model("ir.model", Arc::clone(&ir_model));

        // the dependency of the computed description field
        registry.field_depends.insert(
            crate::fields::field_key("res.partner", "description"),
            vec!["name".to_string()],
        );

        let env = Environment::detached_as(Arc::new(registry), 2, su);
        // the `name` read of ir.model passes through `field_get`, whose field
        // access call site is a todo for the integrated crate: memoize it
        env.memoize_field_access(crate::fields::field_key("ir.model", "name"));
        // the values of the two records, as `fetch()` would put them in cache
        futures::executor::block_on(async {
            let model = env.model("ir.model").browse(vec![Id::Db(1)]);
            model
                .env()
                .cache()
                .set(&model, &model.class().get_field("name").unwrap().clone(), v!("Contact"), false)
                .await
                .unwrap();
            let users = env.model("res.users").browse(vec![Id::Db(1)]);
            users
                .env()
                .cache()
                .set(&users, &users.class().get_field("name").unwrap().clone(), v!("Mitchell Admin"), false)
                .await
                .unwrap();
            // the `display_name` read of the many2one values goes through
            // `field_get`, whose cache-miss branches are still todos of the
            // recordset unit; caching it keeps the fixture query-free
            users
                .env()
                .cache()
                .set(&users, &users.class().get_field("display_name").unwrap().clone(), v!("Mitchell Admin"), false)
                .await
                .unwrap();
            let class = env.registry().get_model("res.partner").unwrap();
            let recs = Records::new(env.clone(), class, vec![Id::Db(1), Id::Db(2)]);
            let name = recs.class().get_field("name").unwrap().clone();
            let active = recs.class().get_field("active").unwrap().clone();
            let note = recs.class().get_field("note").unwrap().clone();
            let secret = recs.class().get_field("secret").unwrap().clone();
            let create_uid = recs.class().get_field("create_uid").unwrap().clone();
            let create_date = recs.class().get_field("create_date").unwrap().clone();
            let write_uid = recs.class().get_field("write_uid").unwrap().clone();
            let write_date = recs.class().get_field("write_date").unwrap().clone();
            for (index, record) in recs.iter().enumerate() {
                let partner = format!("Partner {}", index + 1);
                record.env().cache().set(&record, &name, Value::from(partner), false).await.unwrap();
                record.env().cache().set(&record, &active, Value::from(true), false).await.unwrap();
                record.env().cache().set(&record, &note, v!("some notes"), false).await.unwrap();
                record.env().cache().set(&record, &secret, v!("top secret"), false).await.unwrap();
                record.env().cache().set(&record, &create_uid, v!(1), false).await.unwrap();
                record.env().cache().set(&record, &create_date, v!("2024-01-01 00:00:00"), false).await.unwrap();
                record.env().cache().set(&record, &write_uid, v!(1), false).await.unwrap();
                record.env().cache().set(&record, &write_date, v!("2024-01-02 00:00:00"), false).await.unwrap();
            }
        });
        (env, class)
    }

    /// Dummy compute method: the compute machinery belongs to the field units.
    fn dummy<'a>(_recs: &'a Records, _args: &'a [Value], _kwargs: &'a Object, _cx: &'a mut MethodCtx)
        -> crate::method::BoxedMethod<'a>
    {
        Box::pin(async { Ok(Ret::None) })
    }

    crate::method! {
        async fn user_has_groups(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Ok(Ret::Value(Value::Bool(false)))
        }

        async fn ir_model_get(recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Ok(Ret::Records(recs.model("ir.model").browse(vec![Id::Db(1)])))
        }

        async fn search_read_empty(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Ok(Ret::Value(Value::Array(Vec::new())))
        }

        async fn get_str_base_url(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Ok(Ret::Value(v!("http://localhost:8069")))
        }
    }

    fn make_recs(env: &Environment, class: &Arc<ModelClass>, ids: &[i64]) -> Records {
        Records::new(env.clone(), Arc::clone(class), ids.iter().map(|id| Id::Db(*id)).collect::<Vec<_>>())
    }

    #[tokio::test]
    async fn test_read_empty_recordset_and_field_list() {
        let (env, class) = test_env(true);
        let empty = make_recs(&env, &class, &[]);
        // read() without fields: the accessible field names from
        // `fields_get(attributes=())`, then fetch (no-op on the empty
        // recordset) and the empty result
        let rows = empty.read(None, "_classic_read").await.unwrap();
        assert!(rows.is_empty());
        // the registered form
        let ret = empty.call("read", &[], &Object::new()).await.unwrap();
        assert!(matches!(ret, Ret::Value(Value::Array(rows)) if rows.is_empty()));
    }

    #[tokio::test]
    async fn test_read_unknown_field() {
        let (env, class) = test_env(true);
        let recs = make_recs(&env, &class, &[1]);
        // Python: `raise ValueError(f"Invalid field {field_name!r} on {self._name!r}")`
        let err = recs.read(Some(&["unknown"]), "_classic_read").await.unwrap_err();
        assert!(err.to_string().contains("Invalid field"), "{err}");
        assert!(err.to_string().contains("unknown"), "{err}");
        assert!(err.to_string().contains("res.partner"), "{err}");
        // through the registered form
        let err = recs.call("read", &[v!(["unknown"])], &Object::new()).await.unwrap_err();
        assert!(err.to_string().contains("Invalid field"), "{err}");
    }

    #[tokio::test]
    async fn test_read_empty_recordset_checks_field_access() {
        // Python: `elif not self and not self.env.su:` — an empty recordset
        // checks the field access even though fetch() would return early
        let (env, class) = test_env(false);
        let empty = make_recs(&env, &class, &[]);
        let err = empty.read(Some(&["secret"]), "_classic_read").await.unwrap_err();
        assert!(matches!(err, OdooError::AccessError(_)), "{err}");
        // a field without groups passes the check, and the empty recordset
        // reads to an empty result
        let rows = empty.read(Some(&["name"]), "_classic_read").await.unwrap();
        assert!(rows.is_empty());
        // in superuser mode the check is skipped
        let (env, class) = test_env(true);
        let empty = make_recs(&env, &class, &[]);
        let rows = empty.read(Some(&["secret"]), "_classic_read").await.unwrap();
        assert!(rows.is_empty());
    }

    /// `read()` goes through `fetch()` (models.py:3100, landed): when the
    /// requested fields are all in cache, nothing is fetched (the else branch
    /// of `fetch` checks the access and returns early), and the values come
    /// from the cache.
    #[tokio::test]
    async fn test_read_fetches_through_the_query_builder() {
        let (env, class) = test_env(true);
        let recs = make_recs(&env, &class, &[1]);
        let rows = recs.read(Some(&["name"]), "_classic_read").await.unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].get("name").and_then(Value::as_str), Some("Partner 1"));
    }

    #[tokio::test]
    async fn test_read_format_shape() {
        let (env, class) = test_env(true);
        let recs = make_recs(&env, &class, &[1, 2]);
        // one dict per record, `id` first, then the fields in order
        let rows = recs._read_format(&["name", "active"], "_classic_read").await.unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].get("id").and_then(Value::as_i64), Some(1));
        assert_eq!(rows[0].get("name").and_then(Value::as_str), Some("Partner 1"));
        assert_eq!(rows[0].get("active").map(Value::is_truthy), Some(true));
        assert_eq!(rows[1].get("id").and_then(Value::as_i64), Some(2));
        assert_eq!(rows[1].get("name").and_then(Value::as_str), Some("Partner 2"));
        // the keys of a row: id + the requested fields, in order
        let keys: Vec<&str> = rows[0].keys().map(String::as_str).collect();
        assert_eq!(keys, ["id", "name", "active"]);
        // `use_display_name` is only about the load mode
        let rows = recs._read_format(&["name"], "web").await.unwrap();
        assert_eq!(rows[0].get("name").and_then(Value::as_str), Some("Partner 1"));
        // the registered form
        let ret = recs.call("_read_format", &[v!(["name"])], &Object::new()).await.unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value.as_slice().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn test_determine_fields_to_fetch_prefetch_list() {
        let (env, class) = test_env(true);
        let recs = make_recs(&env, &class, &[1]);
        // no field names: the accessible fields marked prefetch=True — the id
        // field is never prefetched (fields_misc.py:97), nor the `note` field
        let fields = recs._determine_fields_to_fetch(None, false).await.unwrap();
        let names: Vec<&str> = fields.iter().map(|field| field.name.as_str()).collect();
        assert!(names.contains(&"name"), "{names:?}");
        assert!(names.contains(&"active"), "{names:?}");
        assert!(!names.contains(&"id"), "{names:?}");
        assert!(!names.contains(&"note"), "{names:?}");
        assert!(!names.contains(&"description"), "{names:?}");
    }

    #[tokio::test]
    async fn test_determine_fields_to_fetch_dependencies() {
        let (env, class) = test_env(true);
        let recs = make_recs(&env, &class, &[1]);
        // a non-stored computed field: its stored dependencies are fetched
        // instead (models.py:3220-3227)
        let fields = recs._determine_fields_to_fetch(Some(&["description"]), false).await.unwrap();
        let names: Vec<&str> = fields.iter().map(|field| field.name.as_str()).collect();
        assert_eq!(names, vec!["name"], "{names:?}");
        // stored fields are returned as is
        let fields = recs._determine_fields_to_fetch(Some(&["name", "note"]), false).await.unwrap();
        let names: Vec<&str> = fields.iter().map(|field| field.name.as_str()).collect();
        assert_eq!(names, vec!["name", "note"]);
        // empty field names: nothing to fetch
        let fields = recs._determine_fields_to_fetch(Some(&[]), false).await.unwrap();
        assert!(fields.is_empty());
        // unknown field: the ValueError of Python
        let err = recs._determine_fields_to_fetch(Some(&["unknown"]), false).await.unwrap_err();
        assert!(err.to_string().contains("Invalid field"), "{err}");
        // the registered form returns the field names
        let ret = recs
            .call("_determine_fields_to_fetch", &[v!(["name"])], &vals! {"ignore_when_in_cache": false})
            .await
            .unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value.as_slice().unwrap(), &[v!("name")]);
    }

    #[tokio::test]
    async fn test_determine_fields_to_fetch_ignores_cached_fields() {
        let (env, class) = test_env(true);
        let recs = make_recs(&env, &class, &[1]);
        // `name` is already in cache for the record: with
        // ignore_when_in_cache it is not fetched again
        let fields = recs._determine_fields_to_fetch(Some(&["name"]), true).await.unwrap();
        assert!(fields.is_empty(), "{fields:?}");
        // `note` is only cached for ids 1 and 2 of the fixture; a third id
        // misses in cache and is fetched
        let recs3 = make_recs(&env, &class, &[3]);
        let fields = recs3._determine_fields_to_fetch(Some(&["note"]), true).await.unwrap();
        let names: Vec<&str> = fields.iter().map(|field| field.name.as_str()).collect();
        assert_eq!(names, vec!["note"]);
    }

    /// `_fetch_field(name)` prefetches every accessible field of the same
    /// prefetch group. The fixture caches all the group fields, so `fetch()`
    /// (models.py:3100, landed) checks the access and returns without a query.
    #[tokio::test]
    async fn test_fetch_field_prefetches_the_group() {
        let (env, class) = test_env(true);
        let recs = make_recs(&env, &class, &[1]);
        let field = recs.class().get_field("name").unwrap().clone();
        recs._fetch_field(&field).await.unwrap();
        // the prefetch group values are readable through the cache
        let rows = recs.read(Some(&["secret"]), "_classic_read").await.unwrap();
        assert_eq!(rows[0].get("secret").and_then(Value::as_str), Some("top secret"));
    }

    /// A no-prefetch field fetches itself only; it is already cached, so
    /// `fetch()` returns early.
    #[tokio::test]
    async fn test_fetch_field_without_prefetch() {
        let (env, class) = test_env(true);
        let recs = make_recs(&env, &class, &[1]);
        let note = recs.class().get_field("note").unwrap().clone();
        recs._fetch_field(&note).await.unwrap();
    }

    /// `prefetch_fields=False` in the context: the field only, cached.
    #[tokio::test]
    async fn test_fetch_field_without_prefetch_context() {
        let (env, class) = test_env(true);
        let recs = make_recs(&env, &class, &[1]).with_context(vals! {"prefetch_fields": false});
        let field = recs.class().get_field("name").unwrap().clone();
        recs._fetch_field(&field).await.unwrap();
    }

    /// `get_metadata` without log access: only the id, then the xml keys
    /// added from `ir.model.data` (empty here).
    #[tokio::test]
    async fn test_get_metadata_keys_without_log_access() {
        let (_env, class) = test_env(true);
        let mut class = (*class).clone();
        class.meta.log_access = false;
        let class = Arc::new(install_base_methods_with(class, &[]));
        let mut registry = Registry::init("test_db_read_nolog", Vec::new());
        registry.set_model("res.partner", Arc::clone(&class));
        let mut ir_data = ModelClass::new("ir.model.data", ModelMeta::new("ir.model.data"));
        ir_data.fields.insert("id".into(), defined("ir.model.data", FieldDef::id()));
        registry.set_model("ir.model.data", Arc::new(install_base_methods_with(ir_data, &[
            ("search_read", search_read_empty),
        ])));
        let env = Environment::detached(Arc::new(registry));
        let recs = Records::new(env, Arc::clone(&class), vec![Id::Db(1), Id::Db(2)]);
        let rows = recs.get_metadata().await.unwrap();
        assert_eq!(rows.len(), 2);
        for (index, row) in rows.iter().enumerate() {
            let keys: Vec<&String> = row.keys().collect();
            assert_eq!(keys.len(), 4, "{row:?}");
            for key in ["id", "xmlid", "noupdate", "xmlids"] {
                assert!(row.contains_key(key), "missing {key} in {row:?}");
            }
            assert_eq!(row.get("id").and_then(Value::as_i64), Some(index as i64 + 1));
            assert_eq!(row.get("xmlid"), Some(&Value::Bool(false)));
            assert_eq!(row.get("noupdate"), Some(&Value::Bool(false)));
            assert_eq!(row.get("xmlids").and_then(Value::as_slice), Some(&[] as &[Value]));
        }
        // the registered form
        let ret = recs.call("get_metadata", &[], &Object::new()).await.unwrap();
        let Ret::Value(Value::Array(rows)) = ret else { panic!("expected a value") };
        assert_eq!(rows.len(), 2);
    }

    /// `get_metadata` of a log-access model reads its columns through
    /// `read()`; the fixture caches them, so no query is needed and the rows
    /// carry the log-access values plus the xml keys.
    #[tokio::test]
    async fn test_get_metadata_log_access_reads_columns() {
        let (env, class) = test_env(true);
        let recs = make_recs(&env, &class, &[1]);
        let rows = recs.get_metadata().await.unwrap();
        assert_eq!(rows.len(), 1);
        let row = &rows[0];
        // the many2one value reads as (id, display_name)
        let create_uid = row.get("create_uid").and_then(Value::as_slice).expect("a (id, name) pair");
        assert_eq!(create_uid[0], v!(1));
        assert_eq!(create_uid[1].as_str(), Some("Mitchell Admin"));
        assert!(row.get("create_date").is_some(), "{row:?}");
    }

    #[tokio::test]
    async fn test_get_base_url() {
        let (env, class) = test_env(true);
        let recs = make_recs(&env, &class, &[1]);
        // Python: `raise ValueError("Expected singleton or no record: %s" % self)`
        let multi = make_recs(&env, &class, &[1, 2]);
        let err = multi.get_base_url().await.unwrap_err();
        assert!(err.to_string().contains("Expected singleton or no record"), "{err}");
        // the singleton reads the ir.config_parameter
        let url = recs.get_base_url().await.unwrap();
        assert_eq!(url, "http://localhost:8069");
        // the registered form
        let ret = recs.call("get_base_url", &[], &Object::new()).await.unwrap();
        let Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value.as_str(), Some("http://localhost:8069"));
    }

    /// The `load == 'web'` format of a binary field (models.py:3050): the
    /// file name, the content of new records and the sha1 checksum
    /// (`Attachment._compute_checksum`).
    #[tokio::test]
    async fn test_binary_convert_web_format() {
        let (env, class) = test_env(true);
        let record = make_recs(&env, &class, &[]);
        let field = crate::fields::FieldDef::binary("datas");
        let value = Value::Binary(b"hello".to_vec());
        let res = binary_convert(&field, &value, &record).await.unwrap();
        let res = res.as_object().expect("a dict");
        assert_eq!(res.get("size"), Some(&Value::Int(5)));
        // sha1("hello")
        assert_eq!(
            res.get("checksum").and_then(Value::as_str),
            Some("aaf4c61ddcc5e8a2dabede0f3b482cd9aea9434d")
        );
        // a new record always includes the content
        assert!(res.get("content").is_some(), "{res:?}");
    }
}
