//! Port of the translation helpers of `AccountChartTemplate`
//! (`odoo/addons/account/models/chart_template.py` lines 1433-1553):
//! `_get_untranslatable_fields_target_language`,
//! `_get_untranslatable_fields_to_translate`,
//! `_get_translatable_template_model_fields`,
//! `_get_untranslated_translatable_template_model_records` and
//! `_get_field_translation`.

use odoo::prelude::*;
use odoo_orm::domains::Domain;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_tools::sql::{CursorSqlExt, SqlArg, SQL};

use super::TEMPLATE_MODELS;

method! {
    /// `_get_untranslatable_fields_target_language(self, template_code, company)`
    /// (chart_template.py:1433).
    ///
    /// Return the code of the language we want to translate the untranslatable
    /// fields into.
    ///
    /// Note: In case this function is called during module installation
    ///   * The active user is the super user.
    ///   * There is no 'lang' in the context.
    pub async fn _get_untranslatable_fields_target_language(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret> {
        let mut p = Params::new(args, kwargs);
        let _template_code: Value = p.get("template_code", Value::Null)?;
        let company_value: Value = p.get("company", Value::Null)?;
        p.done()?;
        // `company.partner_id.lang or get_lang(self.env).code`
        let company = super::recs_of_value(&company_value, recs, "res.company");
        let partner_lang = super::field_or_false(&company.recs("partner_id").await?, "lang").await?;
        if partner_lang.is_truthy() {
            return Ok(Ret::Value(partner_lang));
        }
        // `get_lang(self.env).code` — the tools-level resolver of the port
        Ok(Ret::Value(Value::from(odoo_tools::misc::get_lang(&Value::Null, None).code)))
    }
}

method! {
    /// `_get_untranslatable_fields_to_translate(self)` (chart_template.py:1441).
    ///
    /// Return information about the untranslatable fields we want to translate
    /// anyway.
    ///
    /// :return: Dictionary mapping the model name to the list of all its
    ///          untranslatable fields that we want to translate anyway
    pub async fn _get_untranslatable_fields_to_translate(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret> {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        let mut fields = Object::new();
        fields.insert("account.journal".into(), v!(["code"]));
        Ok(Ret::Value(Value::Object(fields)))
    }
}

method! {
    /// `_get_translatable_template_model_fields(self)` (chart_template.py:1454):
    /// for each model of `TEMPLATE_MODELS`, the fields with `translate=True`.
    pub async fn _get_translatable_template_model_fields(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret> {
        Params::new(args, kwargs).done()?;
        let mut fields = Object::new();
        for model in TEMPLATE_MODELS {
            // `self.env[model]._fields` — an unknown model is the `KeyError`
            // of the Python source
            let model_recs = recs.env().try_model(model)?;
            let translated: Vec<Value> = model_recs
                .class()
                .fields
                .values()
                .filter(|field| field.is_translated())
                .map(|field| Value::from(field.name.as_str()))
                .collect();
            fields.insert(model.to_string(), Value::from_vec(translated));
        }
        Ok(Ret::Value(Value::Object(fields)))
    }
}

method! {
    /// `_get_untranslated_translatable_template_model_records(self, langs, companies)`
    /// (chart_template.py:1460).
    ///
    /// Return information about the records of any model in TEMPLATE_MODELS
    /// (and belonging to companies) that need to be translated. Records are in
    /// need of translation if they have a translatable field which is missing a
    /// translation (into any of the languages given in langs).
    ///
    /// :param langs: The codes of the languages into which we want to translate
    ///               the records.
    /// :param companies: Records belonging to these companies will be considered.
    /// :return: The records which information will be returned are those records
    ///          that have at least 1 untranslated translatable field. A field is
    ///          'untranslated' if it does not have a translation for all
    ///          languages in langs. The returned value is a List of tuples:
    ///              (model, xmlid (without module prefix), module, dictionary
    ///               from name to value for each translatable field)
    ///
    /// The Python source formats the query with named SQL arguments; the port
    /// formats the same query positionally (`SQL::format`), the rendered SQL
    /// is equivalent (see the status file).
    pub async fn _get_untranslated_translatable_template_model_records(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret> {
        let mut p = Params::new(args, kwargs);
        let langs_value: Value = p.get("langs", Value::Null)?;
        let companies_value: Value = p.get("companies", Value::Null)?;
        p.done()?;
        let langs: Vec<String> = langs_value
            .as_slice()
            .map(|items| items.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
            .unwrap_or_default();
        let companies = super::recs_of_value(&companies_value, recs, "res.company");
        // `if not langs or not companies: return []`
        if langs.is_empty() || companies.is_empty() {
            return Ok(Ret::Value(Value::Array(Vec::new())));
        }
        let company_ids = companies.int_ids()?;

        let translatable_model_fields = super::ret_object(
            recs.call("_get_translatable_template_model_fields", &[], &Object::new()).await?,
            "_get_translatable_template_model_fields",
        )?;

        // Generate a list of queries; exactly 1 per model
        let mut queries: Vec<SQL> = Vec::new();
        for model in TEMPLATE_MODELS {
            let translatable_fields = super::data::template_fields_of(&translatable_model_fields, model);
            if translatable_fields.is_empty() {
                continue;
            }
            let company_id_field = if *model == "account.account" { "company_ids" } else { "company_id" };
            let model_recs = recs.env().try_model(model)?;

            let mut flushed: Vec<&str> = vec!["id", company_id_field];
            flushed.extend(translatable_fields.iter().map(String::as_str));
            model_recs.flush_model(Some(&flushed)).await?;

            // `self.env[model]._search([(company_id_field, 'in', company_ids)],
            //  bypass_access=True)`
            let company_ids_value =
                Value::from_vec(company_ids.iter().map(|id| Value::Int(*id)).collect::<Vec<_>>());
            let domain = Domain::new_internal(&v!([v!([company_id_field, "in", company_ids_value])]))?;
            let query = model_recs._search(&domain, 0, None, None, true, true).await?;

            // `query.table._with_model(query.table._model
            //   .with_context(prefetch_langs=True))`
            let table_model = query
                .table()
                .model()
                .cloned()
                .ok_or_else(|| OdooError::internal("the query table has no model"))?;
            let raw_table = query.table().with_model(table_model.with_context(vals! {"prefetch_langs": true}));

            // We only want records that have at least 1 missing translation in
            // any of its translatable fields
            let mut missing_translation_clauses: Vec<SQL> = Vec::new();
            let mut translatable_field_column_args: Vec<SqlArg> = Vec::new();
            for field in &translatable_fields {
                let field_sql = raw_table.get_field_sql(field).await?;
                for lang in &langs {
                    // `SQL("(%s ->> %s) IS NULL", raw_table[field], lang)`
                    missing_translation_clauses.push(SQL::format(
                        "(%s ->> %s) IS NULL",
                        [field_sql.clone().into(), lang.as_str().into()],
                    )?);
                }
                // `SQL("%s", field), raw_table[field]` — the field name is a
                // plain parameter
                translatable_field_column_args.push(SQL::format("%s", [SqlArg::from(field.as_str())])?.into());
                translatable_field_column_args.push(field_sql.into());
            }
            let where_clause = query.where_clause()?;
            let where_clause = if where_clause.is_truthy() { where_clause } else { SQL::new("TRUE")? };

            // The Python source uses named SQL arguments (`%(model)s`...); the
            // port formats the same query positionally.
            let sql_code = r#"
                 SELECT %s AS model,
                        model_data.name AS xmlid,
                        model_data.module AS module,
                        json_build_object(%s) AS fields
                   FROM %s
                   JOIN ir_model_data model_data ON model_data.model = %s
                                                AND %s = model_data.res_id
                  WHERE %s
                        AND (%s)
                "#;
            queries.push(SQL::format(
                sql_code,
                [
                    Value::from(*model).into(),
                    SQL::new(", ")?.join(translatable_field_column_args)?.into(),
                    query.from_clause()?.into(),
                    Value::from(*model).into(),
                    query.table().id()?.into(),
                    where_clause.into(),
                    SQL::new(" OR ")?
                        .join(missing_translation_clauses.into_iter().map(SqlArg::Sql))?
                        .into(),
                ],
            )?);
        }

        let query = SQL::new(" UNION ALL ")?.join(queries.into_iter().map(SqlArg::Sql))?;
        // the queried models have been flushed already as part of the loop
        // building the queries per model
        recs.env().model("ir.model.data").flush_model(Some(&["res_id", "model", "name"])).await?;
        let rows = recs.env().cr().fetchall_sql(&query).await?;
        Ok(Ret::Value(Value::from_vec(
            rows.into_iter().map(Value::Tuple).collect::<Vec<Value>>(),
        )))
    }
}

method! {
    /// `_get_field_translation(self, record, fname, lang)` (chart_template.py:1532).
    ///
    /// Return the value for language lang for field with fname from record (or
    /// None if none exists).
    ///
    /// :param record: record formatted like in the template data (generated by
    ///                _get_chart_template_data)
    /// :param fname: the name of a field (in record) as string
    /// :param lang: the code of a res.lang
    /// :return record[fname] translated into lang (or None)
    pub async fn _get_field_translation(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let record_value: Value = p.get("record", Value::Null)?;
        let fname: String = p.get("fname", String::new())?;
        let lang: String = p.get("lang", String::new())?;
        p.done()?;
        let record = record_value
            .as_object()
            .ok_or_else(|| OdooError::internal("record must be a template data dict"))?;
        // `generic_lang = lang.split('_')[0]` — manage generic locale (i.e.
        // `fr` instead of `fr_BE`)
        let generic_lang = lang.split('_').next().unwrap_or_default();
        // `record.get('__translation_module__', {}).get(fname, 'account')`
        let translation_module = record
            .get("__translation_module__")
            .and_then(Value::as_object)
            .and_then(|modules| modules.get(&fname))
            .and_then(Value::as_str)
            .unwrap_or("account")
            .to_string();
        // `record.get(f"{fname}@{lang}") or record.get(f"{fname}@{generic_lang}")`
        let at_lang = format!("{fname}@{lang}");
        let at_generic = format!("{fname}@{generic_lang}");
        let translation = record
            .get(&at_lang)
            .filter(|value| value.is_truthy())
            .or_else(|| record.get(&at_generic).filter(|value| value.is_truthy()))
            .cloned();
        // `if translation or fname not in record: return translation`
        if translation.as_ref().map(Value::is_truthy).unwrap_or(false) || !record.contains_key(&fname) {
            return Ok(Ret::Value(translation.unwrap_or(Value::Null)));
        }
        // `code_translations.get_python_translations(module, lang).get(record[fname])`
        // (with the generic-locale fallback) — the odoo.modules port of
        // `odoo.tools.translate`.
        let source = record.get(&fname).cloned().unwrap_or(Value::Bool(false));
        let source_str = source.to_string();
        let code_translations = odoo_modules::translate_io::code::code_translations();
        let translated = code_translations
            .get_python_translations(&translation_module, &lang)?
            .get(&source_str)
            .cloned()
            .or_else(|| {
                code_translations
                    .get_python_translations(&translation_module, &generic_lang)
                    .ok()
                    .and_then(|translations| translations.get(&source_str).cloned())
            })
            .map(Value::from)
            .unwrap_or(Value::Null);
        Ok(Ret::Value(translated))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A null-cursor environment carrying the chart template model with its
    /// `_get_field_translation` method — the pure paths never touch the
    /// recordset.
    fn null_env() -> odoo_orm::environments::Environment {
        let mut registry = odoo_orm::registry::Registry::init("test_db_translation", Vec::new());
        let mut class = odoo_orm::model_class::ModelClass::new(
            "account.chart.template",
            odoo_orm::model_class::ModelMeta::new("account.chart.template"),
        );
        class.methods.insert(
            "_get_field_translation".to_string(),
            std::sync::Arc::new(odoo_orm::model_class::MethodChain::from_methods(vec![
                odoo_orm::method::Method::new("_get_field_translation", _get_field_translation),
            ])),
        );
        registry.set_model("account.chart.template", std::sync::Arc::new(class));
        odoo_orm::environments::Environment::null_cursor(std::sync::Arc::new(registry))
    }

    async fn translate(record: Value, fname: &str, lang: &str) -> OdooResult<Value> {
        let env = null_env();
        let recs = env.model("account.chart.template");
        let ret = recs
            .call("_get_field_translation", &[record, v!(fname), v!(lang)], &Object::new())
            .await
            .expect("_get_field_translation");
        Ok(super::super::into_value(ret))
    }

    /// The pure paths of `_get_field_translation` (chart_template.py:1532):
    /// the exact-language value, then the generic locale, then `None` for a
    /// field missing from the record.
    #[tokio::test]
    async fn test_get_field_translation_pure_paths() {
        let record = vals! {"name": "Account", "name@fr": "Compte", "name@fr_FR": "Compte (FR)"};

        // `record.get(f"{fname}@{lang}")` — the exact locale wins
        let translation = translate(Value::Object(record.clone()), "name", "fr_FR").await.expect("translation");
        assert_eq!(translation, v!("Compte (FR)"));

        // `or record.get(f"{fname}@{generic_lang}")` — the generic fallback
        let record_no_exact = vals! {"name": "Account", "name@fr": "Compte"};
        let translation =
            translate(Value::Object(record_no_exact), "name", "fr_FR").await.expect("translation");
        assert_eq!(translation, v!("Compte"));

        // `fname not in record` → the `None` of the Python source
        let record_other = vals! {"code": "INV"};
        let translation = translate(Value::Object(record_other), "name", "fr_FR").await.expect("translation");
        assert!(translation.is_null());

        // a falsy translation with the field present falls through to the
        // code_translations branch of the Python source — not covered here
        // (that branch is a todo, see the status file)
    }
}
