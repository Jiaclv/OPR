//! Port of `odoo/addons/product/controllers/catalog.py` (unit
//! product-ctl-catalog): `class ProductCatalogController(Controller)` and its
//! two JSON-RPC routes.
//!
//! Per docs/HTTP_DESIGN.md §3 every `@route` becomes a handler function plus a
//! `Route` entry; the model calls go through `req.env()?.model(...)`
//! dynamically. The bodies are factored into `order_lines_info_core` /
//! `update_order_line_info_core` taking the request environment and the JSON
//! params, so the control flow is testable without an HTTP request (the
//! handlers bind the route, the context update and the json response).

use std::sync::Arc;

use odoo::prelude::*;
use odoo_http::requestlib::Request;
use odoo_http::response::Response;
use odoo_http::routing_map::{Auth, BoxedHandler, Readonly, Route, RouteArgs, RouteType};
use odoo_orm::environments::Environment;
use odoo_orm::identifiers::Id;
use odoo_orm::method::Ret;
use odoo_orm::records::Records;

/// `ProductCatalogController.product_catalog_get_order_lines_info`
/// (catalog.py:8): return products information to be shown in the catalog.
///
/// :param string res_model: The order model.
/// :param int order_id: The order id.
/// :param list product_ids: The products currently displayed in the product
///                          catalog, as a list of `product.product` ids.
/// :rtype: dict
/// :return: A dict with the following structure:
///     {
///         product.id: {
///             'price': float,
///             'uomDisplayName': string,
///             'uomId': int,
///             'productUomFactor': float (optional),
///             'sellerUomFactor': float (optional),
///             'quantity': float (optional)
///             'productType': string,
///             'productUomDisplayName': string (optional),
///             'readOnly': bool (optional),
///         }
///     }
async fn product_catalog_get_order_lines_info(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    let result = order_lines_info_core(req.env()?, args).await?;
    req.make_json_response(&result, Default::default(), None, 200).await
}

/// `ProductCatalogController.product_catalog_update_order_line_info`
/// (catalog.py:37): update the given 'order' for a given product.
///
/// :param string res_model: The order model.
/// :param int order_id: The order id.
/// :param int product_id: The product, as a `product.product` id.
/// :return: A dictionary containing the product's unit price and any
///          additional values.
/// :rtype: dict
async fn product_catalog_update_order_line_info(req: &Request, args: RouteArgs) -> OdooResult<Response> {
    // request.update_context(catalog_update=True)
    req.update_context(catalog_update_overrides())?;
    let result = update_order_line_info_core(req.env()?, args).await?;
    req.make_json_response(&result, Default::default(), None, 200).await
}

/// The overrides of `request.update_context(catalog_update=True)`.
fn catalog_update_overrides() -> Object {
    vals! {"catalog_update": true}
}

/// The body of `product_catalog_get_order_lines_info` (catalog.py:31-34)
/// without the response: the JSON params bound, the order browsed and opened
/// on its (sudo) company.
async fn order_lines_info_core(env: Environment, args: RouteArgs) -> OdooResult<Value> {
    let mut kwargs = args.kwargs;
    let res_model = take_required_str(&mut kwargs, "res_model")?;
    let order_id = take_required_i64(&mut kwargs, "order_id")?;
    let product_ids = take_required(&mut kwargs, "product_ids")?;
    // Python: `order = self.env[res_model].browse(order_id)`
    let order = env.try_model(&res_model)?.browse(vec![Id::Db(order_id)]);
    // Python: `order.with_company(order.sudo().company_id)
    //          ._get_product_catalog_order_line_info(product_ids, **kwargs)`
    let company = order.sudo(true).recs("company_id").await?;
    let order = order.with_company(&company).await?;
    ret_value(
        order.call("_get_product_catalog_order_line_info", &[product_ids], &kwargs).await?,
        "_get_product_catalog_order_line_info",
    )
}

/// The body of `product_catalog_update_order_line_info` (catalog.py:50-54)
/// after `request.update_context`: the order browsed and opened on its
/// company, the product and uom browsed, the update dispatched.
async fn update_order_line_info_core(env: Environment, args: RouteArgs) -> OdooResult<Value> {
    let mut kwargs = args.kwargs;
    let res_model = take_required_str(&mut kwargs, "res_model")?;
    let order_id = take_required_i64(&mut kwargs, "order_id")?;
    let product_id = take_required_i64(&mut kwargs, "product_id")?;
    // Python: `quantity=0, uom_id=False` — the handler defaults
    let quantity = kwargs.get("quantity").and_then(Value::to_f64).unwrap_or(0.0);
    let uom_id = kwargs.get("uom_id").and_then(Value::as_i64);
    kwargs.shift_remove("quantity");
    kwargs.shift_remove("uom_id");
    // Python: `order = self.env[res_model].browse(order_id)`
    let order = env.try_model(&res_model)?.browse(vec![Id::Db(order_id)]);
    // Python: `order = order.with_company(order.company_id)` (no sudo here)
    let company = order.recs("company_id").await?;
    let order = order.with_company(&company).await?;
    // Python: `product = order.env["product.product"].browse(product_id)`
    let product = order.model("product.product").browse(vec![Id::Db(product_id)]);
    // Python: `uom = order.env["uom.uom"].browse(uom_id) or product.uom_id` —
    // `browse(False)` is the empty recordset
    let mut uom = match uom_id {
        Some(uom_id) => order.model("uom.uom").browse(vec![Id::Db(uom_id)]),
        None => order.model("uom.uom").browse(()),
    };
    if uom.is_empty() {
        uom = product.recs("uom_id").await?;
    }
    ret_value(
        order.call("_update_order_line_info", &[rec_ids_value(&product)?, v!(quantity), rec_ids_value(&uom)?], &kwargs).await?,
        "_update_order_line_info",
    )
}

/// The `Value` a dynamic call returned, when it must carry one (`Ret::None`
/// reads as the falsy `False`).
fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        Ret::None => Ok(Value::Bool(false)),
        Ret::Records(_) => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// The ids of a recordset as the `Value` a dynamic call carries (an empty
/// recordset gives `False`, like a falsy Python recordset).
fn rec_ids_value(recs: &Records) -> OdooResult<Value> {
    let mut ids = Vec::with_capacity(recs.len());
    for id in recs.ids() {
        ids.push(Value::Int(id.as_i64().ok_or_else(|| {
            OdooError::internal(format!("cannot use the new id {id:?} as an int"))
        })?));
    }
    if ids.is_empty() {
        return Ok(Value::Bool(false));
    }
    Ok(Value::from_vec(ids))
}

/// A required JSON-RPC string parameter: the `TypeError` of a missing Python
/// positional argument.
fn take_required_str(kwargs: &mut Object, name: &str) -> OdooResult<String> {
    match kwargs.shift_remove(name) {
        Some(value) => value
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| OdooError::internal(format!("expected str for {name:?}, got {}", value.py_repr()))),
        None => Err(OdooError::internal(format!(
            "missing 1 required positional argument: {name:?}"
        ))),
    }
}

/// A required JSON-RPC integer parameter.
fn take_required_i64(kwargs: &mut Object, name: &str) -> OdooResult<i64> {
    match kwargs.shift_remove(name) {
        Some(value) => value.to_i64().ok_or_else(|| {
            OdooError::internal(format!("expected int for {name:?}, got {}", value.py_repr()))
        }),
        None => Err(OdooError::internal(format!(
            "missing 1 required positional argument: {name:?}"
        ))),
    }
}

/// A required JSON-RPC parameter of any shape.
fn take_required(kwargs: &mut Object, name: &str) -> OdooResult<Value> {
    kwargs.shift_remove(name).ok_or_else(|| {
        OdooError::internal(format!("missing 1 required positional argument: {name:?}"))
    })
}

/// The routes of the file, in the order of the Python decorators.
pub fn defs() -> Vec<Route> {
    let mut routes = Vec::new();
    routes.push(Route {
        // @route("/product/catalog/order_lines_info", auth="user", type="jsonrpc",
        //        readonly=True)
        path: "/product/catalog/order_lines_info",
        methods: &[],
        type_: RouteType::JsonRpc,
        auth: Auth::User,
        // not set on the decorator: the per-type default (enforced for 'http')
        csrf: None,
        readonly: Readonly::Fixed(true),
        save_session: None,
        cors: None,
        routing: Object::new(),
        handler: Arc::new(|req: &'_ Request, args: RouteArgs| -> BoxedHandler<'_> {
            Box::pin(async move { product_catalog_get_order_lines_info(req, args).await })
        }),
    });
    routes.push(Route {
        // @route("/product/catalog/update_order_line_info", auth="user",
        //        type="jsonrpc")
        path: "/product/catalog/update_order_line_info",
        methods: &[],
        type_: RouteType::JsonRpc,
        auth: Auth::User,
        csrf: None,
        readonly: Readonly::Fixed(false),
        save_session: None,
        cors: None,
        routing: Object::new(),
        handler: Arc::new(|req: &'_ Request, args: RouteArgs| -> BoxedHandler<'_> {
            Box::pin(async move { product_catalog_update_order_line_info(req, args).await })
        }),
    });
    routes
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use odoo_http::routing_map::{Auth, Readonly, RouteType};
    use odoo_orm::environments::Environment;
    use odoo_orm::fields::FieldDef;
    use odoo_orm::method;
    use odoo_orm::method::Method;
    use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
    use odoo_orm::prelude::*;
    use odoo_orm::registry::Registry;

    use super::*;

    /// The route table against the Python decorators.
    #[test]
    fn test_defs_route_table() {
        let routes = defs();
        assert_eq!(routes.len(), 2);
        let (info, update) = (&routes[0], &routes[1]);
        assert_eq!(info.path, "/product/catalog/order_lines_info");
        assert_eq!(update.path, "/product/catalog/update_order_line_info");
        for route in [&info, &update] {
            assert!(route.methods.is_empty(), "all methods on {}", route.path);
            assert_eq!(route.type_, RouteType::JsonRpc);
            assert_eq!(route.auth, Auth::User);
            assert_eq!(route.csrf, None);
            assert_eq!(route.save_session, None);
            assert_eq!(route.cors, None);
            assert!(route.routing.is_empty(), "no routing extras on {}", route.path);
        }
        // readonly=True only on order_lines_info
        assert!(matches!(info.readonly, Readonly::Fixed(true)), "info readonly");
        assert!(matches!(update.readonly, Readonly::Fixed(false)), "update readonly");
    }

    /// The required-parameter guards of the two cores.
    #[tokio::test]
    async fn test_missing_required_parameters() {
        let registry = Arc::new(Registry::init("product_ctl_catalog_params", Vec::new()));
        let env = Environment::null_cursor(registry);
        // no params at all
        let err = order_lines_info_core(env.clone(), RouteArgs::default()).await.unwrap_err();
        assert!(format!("{err}").contains("missing 1 required positional argument"), "{err}");
        // the update core takes res_model first
        let err = update_order_line_info_core(env, RouteArgs::default()).await.unwrap_err();
        assert!(format!("{err}").contains("missing 1 required positional argument"), "{err}");
    }

    // `res.users._get_company_ids()` of the fixture user (the company 1).
    method! {
        async fn fixture_user_company_ids(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            Ok(Ret::Value(v!([1])))
        }
    }

    // The mock `test.order._get_product_catalog_order_line_info` fixture: it
    // echoes the product_ids argument and the company of its environment, so
    // the test can assert what the controller forwarded.
    method! {
        async fn fixture_order_lines_info(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let mut p = Params::new(args, kwargs);
            let product_ids: Value = p.get("product_ids", Value::Null)?;
            let (_, extra) = p.remaining();
            Ok(Ret::Value(vals! {
                "product_ids": product_ids,
                "company_id": super::rec_ids_value(&recs.env().company().await.unwrap())?,
                "child_field": extra.get("child_field").cloned().unwrap_or(Value::Null),
            }.into()))
        }
    }

    // The mock `test.order._update_order_line_info` fixture: it echoes the
    // product, the quantity and the uom the controller forwarded.
    method! {
        async fn fixture_update_order_line_info(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
            -> OdooResult<Ret>
        {
            let mut p = Params::new(args, kwargs);
            let product: Value = p.get("product", Value::Null)?;
            let quantity: f64 = p.get("quantity", 0.0)?;
            let uom: Value = p.get("uom", Value::Null)?;
            let (_, extra) = p.remaining();
            Ok(Ret::Value(vals! {
                "product": product,
                "quantity": quantity,
                "uom": uom,
                "catalog_update": extra.get("catalog_update").cloned().unwrap_or(Value::Bool(false)),
            }.into()))
        }
    }

    /// Install the base method chains, then the unit's methods (the mocks).
    fn install_methods(class: &mut ModelClass, unit_methods: Vec<Method>) {
        let mut all: Vec<Method> = unit_methods;
        all.extend(odoo_orm::models::base_model_methods());
        let mut chains: Vec<(String, Vec<Method>)> = Vec::new();
        for method in all {
            let name = method.name.to_string();
            match chains.iter_mut().find(|(existing, _)| *existing == name) {
                Some((_, methods)) => methods.push(method),
                None => chains.push((name, vec![method])),
            }
        }
        for (name, methods) in chains {
            class.methods.insert(name, Arc::new(MethodChain::from_methods(methods)));
        }
    }

    /// A registry with the `test.order` model (a `company_id` and the two
    /// catalog mocks), the products and uoms, on the null cursor; the order
    /// row is seeded in the cache (the null cursor fetches no rows).
    async fn test_env() -> Environment {
        let mut registry = Registry::init("product_ctl_catalog", Vec::new());
        let mut order = ModelClass::new("test.order", ModelMeta::new("test.order"));
        for field in [
            FieldDef::id(),
            FieldDef::char("display_name"),
            FieldDef::many2one("company_id", "res.company"),
        ] {
            let name = field.name.clone();
            let mut field = field;
            field.setup_attrs("test.order", &name);
            order.fields.insert(name, field);
        }
        install_methods(
            &mut order,
            vec![
                Method::new("_get_product_catalog_order_line_info", fixture_order_lines_info),
                Method::new("_update_order_line_info", fixture_update_order_line_info),
            ],
        );
        registry.set_model("test.order", Arc::new(order));
        for model in ["product.product", "uom.uom", "res.company"] {
            let mut class = ModelClass::new(model, ModelMeta::new(model));
            for field in [
                FieldDef::id(),
                FieldDef::char("display_name"),
                FieldDef::many2one("uom_id", "uom.uom"),
            ] {
                let name = field.name.clone();
                let mut field = field;
                field.setup_attrs(model, &name);
                class.fields.insert(name, field);
            }
            registry.set_model(model, Arc::new(class));
        }
        let mut users = ModelClass::new("res.users", ModelMeta::new("res.users"));
        users.fields.insert("id".to_string(), FieldDef::id());
        users.methods.insert(
            "_get_company_ids".to_string(),
            Arc::new(MethodChain::from_methods(vec![Method::new("_get_company_ids", fixture_user_company_ids).model()])),
        );
        registry.set_model("res.users", Arc::new(users));

        let env = Environment::null_cursor(Arc::new(registry));
        // the order and company rows exist only in the cache of the fixture
        env.model("test.order")
            .browse(vec![Id::Db(1)])
            .update_cache(vals! {"company_id": 3}, false)
            .await
            .unwrap();
        env.model("res.company")
            .browse(vec![Id::Db(3)])
            .update_cache(vals! {}, false)
            .await
            .unwrap();
        env.model("product.product")
            .browse(vec![Id::Db(7)])
            .update_cache(vals! {"uom_id": 5}, false)
            .await
            .unwrap();
        env
    }

    #[tokio::test]
    async fn test_order_lines_info_forwards_to_the_order_model() {
        let env = test_env().await;
        let mut kwargs = Object::new();
        kwargs.insert("res_model".into(), v!("test.order"));
        kwargs.insert("order_id".into(), v!(1));
        kwargs.insert("product_ids".into(), v!([7]));
        kwargs.insert("child_field".into(), v!("line_ids"));
        let result = order_lines_info_core(env, RouteArgs { path: Object::new(), kwargs })
            .await
            .unwrap();
        let result = result.as_object().unwrap();
        // the product_ids argument and the extra kwargs reached the order
        // model, opened on the company of the order (3 — the
        // `allowed_company_ids` context `with_company` set, read back by the
        // mock through env.company())
        assert_eq!(result.get("product_ids"), Some(&v!([7])));
        assert_eq!(result.get("company_id"), Some(&v!([3])));
        assert_eq!(result.get("child_field"), Some(&v!("line_ids")));
    }

    #[tokio::test]
    async fn test_update_order_line_info_forwards_product_quantity_uom() {
        let env = test_env().await;
        let mut kwargs = Object::new();
        kwargs.insert("res_model".into(), v!("test.order"));
        kwargs.insert("order_id".into(), v!(1));
        kwargs.insert("product_id".into(), v!(7));
        kwargs.insert("quantity".into(), v!(3.0));
        kwargs.insert("uom_id".into(), v!(5));
        kwargs.insert("catalog_update".into(), v!(true));
        let result = update_order_line_info_core(env, RouteArgs { path: Object::new(), kwargs })
            .await
            .unwrap();
        let result = result.as_object().unwrap();
        assert_eq!(result.get("product"), Some(&v!([7])));
        assert_eq!(result.get("quantity"), Some(&v!(3.0)));
        assert_eq!(result.get("uom"), Some(&v!([5])));
    }

    /// `uom_id=False`: the uom falls back on the product's (`browse(False)`
    /// is the empty recordset, `or product.uom_id`).
    #[tokio::test]
    async fn test_update_order_line_info_falls_back_on_the_product_uom() {
        let env = test_env().await;
        let mut kwargs = Object::new();
        kwargs.insert("res_model".into(), v!("test.order"));
        kwargs.insert("order_id".into(), v!(1));
        kwargs.insert("product_id".into(), v!(7));
        // no quantity / no uom_id: the defaults `quantity=0, uom_id=False`
        let result = update_order_line_info_core(env, RouteArgs { path: Object::new(), kwargs })
            .await
            .unwrap();
        let result = result.as_object().unwrap();
        assert_eq!(result.get("quantity"), Some(&v!(0.0)));
        assert_eq!(result.get("uom"), Some(&v!([5])), "product.uom_id");
    }

    /// The `catalog_update` context flag reaches the dynamic call only through
    /// the request (`req.update_context`), not through the kwargs the core
    /// forwards: a caller-set kwarg stays in the kwargs, the flag itself is a
    /// request-level concern (tested on the handler binding shape — the core
    /// never injects it).
    #[tokio::test]
    async fn test_update_order_line_info_does_not_inject_the_flag() {
        let env = test_env().await;
        let mut kwargs = Object::new();
        kwargs.insert("res_model".into(), v!("test.order"));
        kwargs.insert("order_id".into(), v!(1));
        kwargs.insert("product_id".into(), v!(7));
        let result = update_order_line_info_core(env, RouteArgs { path: Object::new(), kwargs })
            .await
            .unwrap();
        let result = result.as_object().unwrap();
        assert_eq!(result.get("catalog_update"), Some(&Value::Bool(false)));
    }

    /// The context overrides the update handler applies
    /// (`request.update_context(catalog_update=True)`).
    #[test]
    fn test_catalog_update_context_overrides() {
        let overrides = catalog_update_overrides();
        assert_eq!(overrides.get("catalog_update"), Some(&v!(true)));
        assert_eq!(overrides.len(), 1);
    }
}
