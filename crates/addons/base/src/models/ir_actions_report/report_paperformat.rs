//! Port of `odoo/addons/base/models/report_paperformat.py` (unit base-ir-actions-report).

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, SelectionSpec};
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::prelude::*;

// see http://doc.qt.io/archives/qt-4.8/qprinter.html#PaperSize-enum
//
// One entry of the Python `PAPER_SIZES` list of dicts: a `custom` entry has no
// `width`/`height` (the record's `page_width`/`page_height` are used instead).
pub struct PaperSize {
    pub key: &'static str,
    pub description: &'static str,
    pub width: Option<f64>,
    pub height: Option<f64>,
}

/// The paper sizes of the `format` selection, in the Python order.
pub static PAPER_SIZES: &[PaperSize] = &[
    PaperSize { key: "A0", description: "A0  5   841 x 1189 mm", width: Some(841.0), height: Some(1189.0) },
    PaperSize { key: "A1", description: "A1  6   594 x 841 mm", width: Some(594.0), height: Some(841.0) },
    PaperSize { key: "A2", description: "A2  7   420 x 594 mm", width: Some(420.0), height: Some(594.0) },
    PaperSize { key: "A3", description: "A3  8   297 x 420 mm", width: Some(297.0), height: Some(420.0) },
    PaperSize { key: "A4", description: "A4  0   210 x 297 mm, 8.26 x 11.69 inches", width: Some(210.0), height: Some(297.0) },
    PaperSize { key: "A5", description: "A5  9   148 x 210 mm", width: Some(148.0), height: Some(210.0) },
    PaperSize { key: "A6", description: "A6  10  105 x 148 mm", width: Some(105.0), height: Some(148.0) },
    PaperSize { key: "A7", description: "A7  11  74 x 105 mm", width: Some(74.0), height: Some(105.0) },
    PaperSize { key: "A8", description: "A8  12  52 x 74 mm", width: Some(52.0), height: Some(74.0) },
    PaperSize { key: "A9", description: "A9  13  37 x 52 mm", width: Some(37.0), height: Some(52.0) },
    PaperSize { key: "B0", description: "B0  14  1000 x 1414 mm", width: Some(1000.0), height: Some(1414.0) },
    PaperSize { key: "B1", description: "B1  15  707 x 1000 mm", width: Some(707.0), height: Some(1000.0) },
    PaperSize { key: "B2", description: "B2  17  500 x 707 mm", width: Some(500.0), height: Some(707.0) },
    PaperSize { key: "B3", description: "B3  18  353 x 500 mm", width: Some(353.0), height: Some(500.0) },
    PaperSize { key: "B4", description: "B4  19  250 x 353 mm", width: Some(250.0), height: Some(353.0) },
    PaperSize { key: "B5", description: "B5  1   176 x 250 mm, 6.93 x 9.84 inches", width: Some(176.0), height: Some(250.0) },
    PaperSize { key: "B6", description: "B6  20  125 x 176 mm", width: Some(125.0), height: Some(176.0) },
    PaperSize { key: "B7", description: "B7  21  88 x 125 mm", width: Some(88.0), height: Some(125.0) },
    PaperSize { key: "B8", description: "B8  22  62 x 88 mm", width: Some(62.0), height: Some(88.0) },
    PaperSize { key: "B9", description: "B9  23  33 x 62 mm", width: Some(33.0), height: Some(62.0) },
    PaperSize { key: "B10", description: "B10    16  31 x 44 mm", width: Some(31.0), height: Some(44.0) },
    PaperSize { key: "C5E", description: "C5E 24  163 x 229 mm", width: Some(163.0), height: Some(229.0) },
    PaperSize { key: "Comm10E", description: "Comm10E 25  105 x 241 mm, U.S. Common 10 Envelope", width: Some(105.0), height: Some(241.0) },
    PaperSize { key: "DLE", description: "DLE 26 110 x 220 mm", width: Some(110.0), height: Some(220.0) },
    PaperSize { key: "Executive", description: "Executive 4   7.5 x 10 inches, 190.5 x 254 mm", width: Some(190.5), height: Some(254.0) },
    PaperSize { key: "Folio", description: "Folio 27  210 x 330 mm", width: Some(210.0), height: Some(330.0) },
    PaperSize { key: "Ledger", description: "Ledger  28  431.8 x 279.4 mm", width: Some(431.8), height: Some(279.4) },
    PaperSize { key: "Legal", description: "Legal    3   8.5 x 14 inches, 215.9 x 355.6 mm", width: Some(215.9), height: Some(355.6) },
    PaperSize { key: "Letter", description: "Letter 2 8.5 x 11 inches, 215.9 x 279.4 mm", width: Some(215.9), height: Some(279.4) },
    PaperSize { key: "Tabloid", description: "Tabloid 29 279.4 x 431.8 mm", width: Some(279.4), height: Some(431.8) },
    PaperSize { key: "custom", description: "Custom", width: None, height: None },
];

/// The paper size entry of ``key`` (`next(ps for ps in PAPER_SIZES if
/// ps['key'] == record.format)`); `None` never happens through the selection.
pub fn paper_size_by_key(key: &str) -> Option<&'static PaperSize> {
    PAPER_SIZES.iter().find(|ps| ps.key == key)
}

/// The `selection` list of the `format` field
/// (`[(ps['key'], ps['description']) for ps in PAPER_SIZES]`).
pub fn paper_size_selection() -> Vec<(String, String)> {
    PAPER_SIZES
        .iter()
        .map(|ps| (ps.key.to_string(), ps.description.to_string()))
        .collect()
}

/// The body of `_compute_print_page_size` for one record: the page size in mm,
/// `(width, height)`, for the given format, explicit page size and orientation
/// (`record.orientation == 'Landscape'` swaps the sizes).
fn print_page_size(
    format: Option<&str>,
    page_width: i64,
    page_height: i64,
    orientation: Option<&str>,
) -> OdooResult<(f64, f64)> {
    let (mut width, mut height) = (0.0, 0.0);
    // `if record.format:` -- an empty or unset format means 0 x 0
    if let Some(format) = format.filter(|format| !format.is_empty()) {
        if format == "custom" {
            width = page_width as f64;
            height = page_height as f64;
        } else {
            let paper_size = paper_size_by_key(format).ok_or_else(|| {
                OdooError::internal(format!("no paper size with key {format:?}"))
            })?;
            width = paper_size.width.unwrap_or(0.0);
            height = paper_size.height.unwrap_or(0.0);
        }
    }

    if orientation == Some("Landscape") {
        // swap sizes
        std::mem::swap(&mut width, &mut height);
    }

    Ok((width, height))
}

/// `report.paperformat` (a `models.Model`).
pub struct ReportPaperformat;

impl ModelDef for ReportPaperformat {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("report.paperformat").description("Paper Format Config")
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").string("Name").required(true),
            FieldDef::boolean("default").string("Default paper format?"),
            FieldDef::selection("format", SelectionSpec::Static(paper_size_selection()))
                .string("Paper size")
                .default(v!("A4"))
                .help("Select Proper Paper size"),
            FieldDef::float("margin_top").string("Top Margin (mm)").default(v!(40)),
            FieldDef::float("margin_bottom").string("Bottom Margin (mm)").default(v!(20)),
            FieldDef::float("margin_left").string("Left Margin (mm)").default(v!(7)),
            FieldDef::float("margin_right").string("Right Margin (mm)").default(v!(7)),
            FieldDef::integer("page_height").string("Page height (mm)").default(v!(false)),
            FieldDef::integer("page_width").string("Page width (mm)").default(v!(false)),
            FieldDef::selection(
                "orientation",
                SelectionSpec::Static(vec![
                    ("Landscape".into(), "Landscape".into()),
                    ("Portrait".into(), "Portrait".into()),
                ]),
            )
            .string("Orientation")
            .default(v!("Landscape")),
            FieldDef::boolean("header_line").string("Display a header line").default(v!(false)),
            FieldDef::integer("header_spacing").string("Header spacing").default(v!(35)),
            FieldDef::boolean("disable_shrinking").string("Disable smart shrinking"),
            FieldDef::integer("dpi").string("Output DPI").required(true).default(v!(90)),
            FieldDef::one2many("report_ids", "ir.actions.report", "paperformat_id")
                .string("Associated reports")
                .help("Explicitly associated reports"),
            FieldDef::float("print_page_width")
                .string("Print page width (mm)")
                .compute("_compute_print_page_size"),
            FieldDef::float("print_page_height")
                .string("Print page height (mm)")
                .compute("_compute_print_page_size"),
            FieldDef::boolean("css_margins").string("Use css margins").default(v!(false)),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_check_format_or_page", _check_format_or_page).constrains(&["format"]),
            Method::new("_compute_print_page_size", _compute_print_page_size),
        ]
    }
}

odoo_orm::method! {
    /// `@api.constrains('format') def _check_format_or_page(self)`:
    /// a format and an explicit page width/height cannot be set together.
    async fn _check_format_or_page(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python: `if self.filtered(lambda x: x.format != 'custom' and (x.page_width or x.page_height)):`
        for record in recs.iter() {
            let format = record.get("format").await?;
            let page_width = record.get("page_width").await?;
            let page_height = record.get("page_height").await?;
            if format.as_str() != Some("custom") && (page_width.is_truthy() || page_height.is_truthy()) {
                return Err(OdooError::validation(
                    "You can select either a format or a specific page width/height, but not both.",
                ));
            }
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `def _compute_print_page_size(self)`: the compute of
    /// `print_page_width` / `print_page_height`.
    async fn _compute_print_page_size(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for record in recs.iter() {
            let format = record.get("format").await?;
            let page_width = record.get("page_width").await?.to_i64().unwrap_or(0);
            let page_height = record.get("page_height").await?.to_i64().unwrap_or(0);
            let orientation = record.get("orientation").await?;
            let (width, height) =
                print_page_size(format.as_str(), page_width, page_height, orientation.as_str())?;
            record.set("print_page_width", width).await?;
            record.set("print_page_height", height).await?;
        }
        Ok(Ret::None)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use odoo_orm::environments::Environment;
    use odoo_orm::fields::FieldDef;
    use odoo_orm::identifiers::{Id, NewId};
    use odoo_orm::method::MethodCtx;
    use odoo_orm::model_class::{MethodChain, ModelClass};
    use odoo_orm::records::Records;
    use odoo_orm::registry::Registry;

    use super::*;

    /// A minimal `block_on` (the unit crate has no async dev-dependency; every
    /// awaited call in these tests completes without ever yielding).
    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        use std::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};
        fn noop(_: *const ()) {}
        static VTABLE: RawWakerVTable =
            RawWakerVTable::new(|data| RawWaker::new(data, &VTABLE), noop, noop, noop);
        let waker = unsafe { Waker::from_raw(RawWaker::new(std::ptr::null(), &VTABLE)) };
        let mut cx = Context::from_waker(&waker);
        let mut future = std::pin::pin!(future);
        loop {
            match future.as_mut().poll(&mut cx) {
                Poll::Ready(output) => return output,
                Poll::Pending => std::thread::yield_now(),
            }
        }
    }

    // Install the base method chains on a fixture class, like the registry
    // composition does (`field_set` and friends call `check_access` & co.).
    fn with_base_methods(mut class: ModelClass) -> ModelClass {
        let mut chains: Vec<(String, Vec<Method>)> = Vec::new();
        for method in odoo_orm::models::base_model_methods() {
            match chains.iter_mut().find(|(name, _)| *name == method.name) {
                Some((_, methods)) => methods.push(method),
                None => chains.push((method.name.to_string(), vec![method])),
            }
        }
        for (name, methods) in chains {
            class.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
        }
        class
    }

    // `ir.default._get_model_defaults` stand-in: no defaults are set.
    odoo_orm::method! {
        async fn stub_empty_defaults(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let mut p = Params::new(args, kwargs);
            let _rest = p.remaining();
            p.done()?;
            let _ = recs;
            Ok(Ret::Value(v!({})))
        }
    }

    /// A registry with `report.paperformat` only (plus an `ir.default` stub --
    /// the field machinery looks it up in the registry).
    fn paperformat_env() -> (Environment, Arc<ModelClass>) {
        let mut registry = Registry::init("test_db_paperformat", Vec::new());
        let mut ir_default = ModelClass::new("ir.default", ModelMeta::new("ir.default"));
        ir_default.fields.insert("id".into(), FieldDef::id());
        let mut ir_default = with_base_methods(ir_default);
        ir_default.methods.insert(
            "_get_model_defaults".into(),
            Arc::new(MethodChain::from_methods([Method::new(
                "_get_model_defaults",
                stub_empty_defaults,
            )])),
        );
        registry.set_model("ir.default", Arc::new(ir_default));
        let mut class = ModelClass::new("report.paperformat", ModelMeta::new("report.paperformat"));
        class.fields.insert("id".into(), FieldDef::id());
        for field in ModelDef::fields(&ReportPaperformat) {
            class.fields.insert(field.name.clone(), field);
        }
        let mut class = with_base_methods(class);
        for method in ModelDef::methods(&ReportPaperformat) {
            class.methods.insert(
                method.name.to_string(),
                Arc::new(MethodChain::from_methods([method])),
            );
        }
        let class = with_model_name(class, "report.paperformat");
        registry.set_model("report.paperformat", Arc::new(class.clone()));
        (Environment::detached(Arc::new(registry)), Arc::new(class))
    }

    // Give the fixture fields their model name (the registry setup does it);
    // the field machinery resolves `field.model_name` in the registry.
    fn with_model_name(mut class: ModelClass, model: &str) -> ModelClass {
        for field in class.fields.values_mut() {
            if field.model_name.is_empty() {
                field.model_name = model.to_string();
            }
        }
        class
    }

    /// Run a method function directly on a fixture recordset (the method chain
    /// holds only that one implementation).
    async fn call(recs: &Records, name: &'static str, func: odoo_orm::method::MethodFn) -> OdooResult<Ret> {
        let chain = Arc::new(MethodChain::from_methods(vec![Method::new(name, func)]));
        let mut cx = MethodCtx::new(chain, 0);
        func(recs, &[], &Object::new(), &mut cx).await
    }

    #[test]
    fn test_paper_sizes_table_matches_python() {
        // spot checks against the Python `PAPER_SIZES` entries
        let a4 = paper_size_by_key("A4").unwrap();
        assert_eq!(a4.description, "A4  0   210 x 297 mm, 8.26 x 11.69 inches");
        assert_eq!(a4.width, Some(210.0));
        assert_eq!(a4.height, Some(297.0));
        let letter = paper_size_by_key("Letter").unwrap();
        assert_eq!((letter.width, letter.height), (Some(215.9), Some(279.4)));
        let b10 = paper_size_by_key("B10").unwrap();
        assert_eq!(b10.description, "B10    16  31 x 44 mm");
        let custom = paper_size_by_key("custom").unwrap();
        assert_eq!(custom.description, "Custom");
        assert_eq!((custom.width, custom.height), (None, None));
        assert!(paper_size_by_key("nope").is_none());
        // 31 entries in the Python table
        assert_eq!(PAPER_SIZES.len(), 31);
        // first and last entries, in order
        assert_eq!(PAPER_SIZES[0].key, "A0");
        assert_eq!(PAPER_SIZES[PAPER_SIZES.len() - 1].key, "custom");
    }

    #[test]
    fn test_paper_size_selection() {
        let selection = paper_size_selection();
        assert_eq!(selection.len(), PAPER_SIZES.len());
        assert_eq!(selection[0], ("A0".to_string(), "A0  5   841 x 1189 mm".to_string()));
        assert!(selection.contains(&("custom".to_string(), "Custom".to_string())));
    }

    #[test]
    fn test_print_page_size() {
        // no format: 0 x 0, orientation still applied (0 x 0 either way)
        assert_eq!(print_page_size(None, 0, 0, Some("Portrait")).unwrap(), (0.0, 0.0));
        assert_eq!(print_page_size(Some(""), 0, 0, Some("Landscape")).unwrap(), (0.0, 0.0));
        // A4 landscape (the default orientation): the sizes are swapped
        assert_eq!(print_page_size(Some("A4"), 0, 0, Some("Landscape")).unwrap(), (297.0, 210.0));
        // A4 portrait
        assert_eq!(print_page_size(Some("A4"), 0, 0, Some("Portrait")).unwrap(), (210.0, 297.0));
        // unset orientation is not 'Landscape'
        assert_eq!(print_page_size(Some("A4"), 0, 0, None).unwrap(), (210.0, 297.0));
        // custom: the explicit page size, swapped in landscape
        assert_eq!(print_page_size(Some("custom"), 200, 100, Some("Landscape")).unwrap(), (100.0, 200.0));
        assert_eq!(print_page_size(Some("custom"), 200, 100, Some("Portrait")).unwrap(), (200.0, 100.0));
        // Letter landscape: 279.4 x 215.9
        assert_eq!(print_page_size(Some("Letter"), 0, 0, Some("Landscape")).unwrap(), (279.4, 215.9));
        // an unknown key is a StopIteration in Python (`next(...)`)
        assert!(print_page_size(Some("nope"), 0, 0, Some("Portrait")).is_err());
    }

    #[test]
    fn test_compute_print_page_size() {
        block_on(async {
            let (env, class) = paperformat_env();
            // a new record: `set` stays in the record cache, no database
            let recs = Records::new(env, class, vec![Id::New(NewId::new())]);
            recs.set("format", "A4").await.unwrap();
            recs.set("orientation", "Landscape").await.unwrap();
            call(&recs, "_compute_print_page_size", _compute_print_page_size).await.unwrap();
            assert_eq!(recs.get("print_page_width").await.unwrap().to_f64(), Some(297.0));
            assert_eq!(recs.get("print_page_height").await.unwrap().to_f64(), Some(210.0));

            // portrait keeps the table sizes
            recs.set("orientation", "Portrait").await.unwrap();
            call(&recs, "_compute_print_page_size", _compute_print_page_size).await.unwrap();
            assert_eq!(recs.get("print_page_width").await.unwrap().to_f64(), Some(210.0));
            assert_eq!(recs.get("print_page_height").await.unwrap().to_f64(), Some(297.0));

            // custom uses the explicit page size
            recs.set("format", "custom").await.unwrap();
            recs.set("page_width", 200).await.unwrap();
            recs.set("page_height", 100).await.unwrap();
            call(&recs, "_compute_print_page_size", _compute_print_page_size).await.unwrap();
            assert_eq!(recs.get("print_page_width").await.unwrap().to_f64(), Some(200.0));
            assert_eq!(recs.get("print_page_height").await.unwrap().to_f64(), Some(100.0));

            // no format: 0 x 0
            recs.set("format", false).await.unwrap();
            call(&recs, "_compute_print_page_size", _compute_print_page_size).await.unwrap();
            assert_eq!(recs.get("print_page_width").await.unwrap().to_f64(), Some(0.0));
            assert_eq!(recs.get("print_page_height").await.unwrap().to_f64(), Some(0.0));
        })
    }

    #[test]
    fn test_check_format_or_page() {
        block_on(async {
            let (env, class) = paperformat_env();
            // a new record: `set` stays in the record cache, no database
            let recs = Records::new(env, class, vec![Id::New(NewId::new())]);

            // a format alone is fine
            recs.set("format", "A4").await.unwrap();
            call(&recs, "_check_format_or_page", _check_format_or_page).await.unwrap();
            // `custom` with an explicit page size is fine
            recs.set("format", "custom").await.unwrap();
            recs.set("page_width", 200).await.unwrap();
            call(&recs, "_check_format_or_page", _check_format_or_page).await.unwrap();
            // a format with an explicit page size is refused (the record is filtered on)
            recs.set("format", "A4").await.unwrap();
            let err = call(&recs, "_check_format_or_page", _check_format_or_page).await.unwrap_err();
            assert!(err.is_user_error(), "{err}");
            assert!(
                err.to_string().contains("either a format or a specific page width/height"),
                "{err}"
            );
            // no format with an explicit page size is refused too (Python filters on
            // `x.format != 'custom' and (x.page_width or x.page_height)`)
            recs.set("format", false).await.unwrap();
            let err = call(&recs, "_check_format_or_page", _check_format_or_page).await.unwrap_err();
            assert!(err.is_user_error(), "{err}");
            // clearing the page sizes makes it valid again
            recs.set("page_width", 0).await.unwrap();
            recs.set("page_height", 0).await.unwrap();
            call(&recs, "_check_format_or_page", _check_format_or_page).await.unwrap();
        })
    }

    #[test]
    fn test_field_defaults_match_python() {
        // the defaults of the Python field declarations
        let fields = ModelDef::fields(&ReportPaperformat);
        let default_of = |name: &str| -> Option<odoo::Value> {
            fields
                .iter()
                .find(|field| field.name == name)
                .map(|field| match &field.default {
                    Some(odoo_orm::fields::MethodSpec::Static(value)) => value.clone(),
                    _ => panic!("no static default for {name}"),
                })
        };
        assert_eq!(default_of("format").unwrap().as_str(), Some("A4"));
        assert_eq!(default_of("margin_top").unwrap().to_f64(), Some(40.0));
        assert_eq!(default_of("margin_bottom").unwrap().to_f64(), Some(20.0));
        assert_eq!(default_of("margin_left").unwrap().to_f64(), Some(7.0));
        assert_eq!(default_of("margin_right").unwrap().to_f64(), Some(7.0));
        assert_eq!(default_of("page_height").unwrap().is_truthy(), false);
        assert_eq!(default_of("page_width").unwrap().is_truthy(), false);
        assert_eq!(default_of("orientation").unwrap().as_str(), Some("Landscape"));
        assert_eq!(default_of("header_line").unwrap().is_truthy(), false);
        assert_eq!(default_of("header_spacing").unwrap().to_i64(), Some(35));
        assert_eq!(default_of("dpi").unwrap().to_i64(), Some(90));
        assert_eq!(default_of("css_margins").unwrap().is_truthy(), false);
    }
}
