//! Test fixtures for unit base-ir-ui-view-2 (`#[cfg(test)]` only): a
//! registry with an `ir.ui.view` class carrying this unit's registered
//! methods plus stubs for the methods owned by the sibling units
//! (base-ir-ui-view, base-ir-ui-view-base), so the validators can be driven
//! without a database.

use std::cell::RefCell;
use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::environments::Environment;
use odoo_orm::fields::{FieldDef, SelectionSpec};
use odoo_orm::method;
use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
use odoo_orm::prelude::*;
use odoo_orm::registry::Registry;

thread_local! {
    /// The messages the `_log_view_warning` stub captured.
    static LOGGED: RefCell<Vec<String>> = RefCell::new(Vec::new());
}

/// Take (and clear) the captured `_log_view_warning` messages.
pub fn take_logged() -> Vec<String> {
    LOGGED.with(|logged| std::mem::take(&mut *logged.borrow_mut()))
}

method! {
    /// The `_raise_view_error` stub (unit base-ir-ui-view): the Python method
    /// raises; the stub returns the message as the error. The serialized node
    /// is the second positional argument of the call shape this unit uses.
    async fn stub_raise_view_error(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let _ = (recs, kwargs);
        let message = args.first().map(Value::to_string).unwrap_or_default();
        Err(OdooError::internal(format!("ViewError: {message}")))
    }
}

method! {
    /// The `_log_view_warning` stub (unit base-ir-ui-view): captures the
    /// message instead of logging it.
    async fn stub_log_view_warning(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let _ = (recs, kwargs);
        let message = args.first().map(Value::to_string).unwrap_or_default();
        LOGGED.with(|logged| logged.borrow_mut().push(message));
        Ok(Ret::None)
    }
}

method! {
    /// A trivial method for the button-validation fixtures.
    async fn stub_noop(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let _ = (recs, args, kwargs);
        let _ = recs;
        Ok(Ret::None)
    }
}

method! {
    /// The BaseModel `default_get` stub: an empty dict.
    async fn stub_base_default_get(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _fields: Option<Vec<String>> = p.opt("fields")?;
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(Value::Object(Object::new())))
    }
}

fn chain(methods: Vec<Method>) -> Arc<MethodChain> {
    Arc::new(MethodChain::from_methods(methods))
}

/// The fixture `ir.ui.view` class: this unit's registered methods and the
/// stubs of the sibling units' methods this unit calls dynamically.
pub fn view_class() -> Arc<ModelClass> {
    let mut class = ModelClass::new("ir.ui.view", ModelMeta::new("ir.ui.view"));
    class.fields.insert("id".to_string(), FieldDef::id());
    class.fields.insert(
        "type".to_string(),
        FieldDef::selection(
            "type",
            SelectionSpec::Static(vec![
                ("form".to_string(), "Form".to_string()),
                ("list".to_string(), "List".to_string()),
                ("kanban".to_string(), "Kanban".to_string()),
                ("calendar".to_string(), "Calendar".to_string()),
                ("graph".to_string(), "Graph".to_string()),
                ("pivot".to_string(), "Pivot".to_string()),
                ("search".to_string(), "Search".to_string()),
                ("activity".to_string(), "Activity".to_string()),
                ("qweb".to_string(), "qWeb".to_string()),
            ]),
        ),
    );
    class.fields.insert("key".to_string(), FieldDef::char("key"));
    class.fields.insert("model".to_string(), FieldDef::char("model"));

    // stubs of unit base-ir-ui-view's methods this unit calls dynamically
    class.methods.insert(
        "_raise_view_error".to_string(),
        chain(vec![Method::new("_raise_view_error", stub_raise_view_error)]),
    );
    class.methods.insert(
        "_log_view_warning".to_string(),
        chain(vec![Method::new("_log_view_warning", stub_log_view_warning)]),
    );
    // the registered methods of this unit
    for method in super::IrUiView2.methods() {
        class.methods.insert(method.name.to_string(), chain(vec![method]));
    }
    Arc::new(class)
}

/// `m1`: partner_id (many2one to m2), name, and an unsearchable `hidden`.
fn m1_class() -> Arc<ModelClass> {
    let mut class = ModelClass::new("m1", ModelMeta::new("m1"));
    class.fields.insert("id".to_string(), FieldDef::id());
    class.fields.insert("name".to_string(), FieldDef::char("name"));
    class.fields.insert("partner_id".to_string(), FieldDef::many2one("partner_id", "m2"));
    class.fields.insert("hidden".to_string(), FieldDef::char("hidden").store(false));
    Arc::new(class)
}

/// `m2`: the comodel of m1.partner_id.
fn m2_class() -> Arc<ModelClass> {
    let mut class = ModelClass::new("m2", ModelMeta::new("m2"));
    class.fields.insert("id".to_string(), FieldDef::id());
    class.fields.insert("name".to_string(), FieldDef::char("name"));
    Arc::new(class)
}

/// The fixture registry: the view class plus the m1/m2 models used by the
/// field-path tests.
fn registry() -> Arc<Registry> {
    let mut registry = Registry::init("base-ir-ui-view-2-tests", Vec::new());
    registry.set_model("ir.ui.view", view_class());
    registry.set_model("m1", m1_class());
    registry.set_model("m2", m2_class());
    Arc::new(registry)
}

fn env() -> Environment {
    Environment::detached(registry())
}

/// An empty recordset of `ir.ui.view`.
pub fn view_recs() -> Records {
    Records::new(env(), view_class(), ())
}

/// A single-record recordset of `ir.ui.view` (database id 1, no database
/// behind it -- the tests only call methods that do not read fields).
pub fn view_recs_single() -> Records {
    Records::new(env(), view_class(), vec![Id::Db(1)])
}

/// An ad-hoc `test.model` with the given fields, for the field-driven
/// validators.
pub fn model_recs(fields: Vec<FieldDef>) -> Records {
    let mut class = ModelClass::new("test.model", ModelMeta::new("test.model"));
    class.fields.insert("id".to_string(), FieldDef::id());
    for field in fields {
        class.fields.insert(field.name.clone(), field);
    }
    Records::new(env(), Arc::new(class), ())
}

/// A `test.model` with registered object actions for `_validate_tag_button`.
pub fn button_model_recs() -> Records {
    let mut class = ModelClass::new("test.model", ModelMeta::new("test.model"));
    class.fields.insert("id".to_string(), FieldDef::id());
    class.methods
        .insert("action_ok".to_string(), chain(vec![Method::new("action_ok", stub_noop)]));
    class.methods.insert(
        "_private_action".to_string(),
        chain(vec![Method::new("_private_action", stub_noop).private()]),
    );
    Records::new(env(), Arc::new(class), ())
}

/// Alias of [`view_recs`] for the tests that use the registry through the
/// environment (`_check_field_paths`, `_validate_view`).
pub fn registry_recs() -> Records {
    view_recs()
}

/// A minimal `block_on` for the tests: the unit scratch crate has no async
/// runtime dependency, and every future driven here completes without real
/// I/O (the fixtures never reach the database).
pub fn block_on<F: std::future::Future>(future: F) -> F::Output {
    use std::sync::mpsc;
    use std::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};

    enum Signal {
        Wake,
    }

    fn raw_waker(sender: std::sync::Arc<mpsc::Sender<Signal>>) -> RawWaker {
        unsafe fn clone(ptr: *const ()) -> RawWaker {
            let arc = std::sync::Arc::from_raw(ptr as *const mpsc::Sender<Signal>);
            let cloned = arc.clone();
            std::mem::forget(arc);
            raw_waker(cloned)
        }
        unsafe fn wake(ptr: *const ()) {
            let arc = std::sync::Arc::from_raw(ptr as *const mpsc::Sender<Signal>);
            let _ = arc.send(Signal::Wake);
        }
        unsafe fn wake_by_ref(ptr: *const ()) {
            let arc = std::sync::Arc::from_raw(ptr as *const mpsc::Sender<Signal>);
            let _ = arc.send(Signal::Wake);
            std::mem::forget(arc);
        }
        unsafe fn drop_waker(ptr: *const ()) {
            drop(std::sync::Arc::from_raw(ptr as *const mpsc::Sender<Signal>));
        }
        static VTABLE: RawWakerVTable =
            RawWakerVTable::new(clone, wake, wake_by_ref, drop_waker);
        RawWaker::new(std::sync::Arc::into_raw(sender) as *const (), &VTABLE)
    }

    let (sender, receiver) = mpsc::channel::<Signal>();
    let waker = unsafe { Waker::from_raw(raw_waker(std::sync::Arc::new(sender))) };
    let mut context = Context::from_waker(&waker);
    let mut future = Box::pin(future);
    loop {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(output) => return output,
            Poll::Pending => match receiver.recv() {
                Ok(Signal::Wake) => continue,
                Err(_) => panic!("the test future was dropped without completing"),
            },
        }
    }
}

/// The wizard recordset for `default_get`, with the BaseModel stub behind the
/// override in the method chain, and the given context.
pub fn wizard_default_get_recs(context: Object) -> Records {
    let mut class =
        ModelClass::new("reset.view.arch.wizard", ModelMeta::new("reset.view.arch.wizard"));
    class.fields.insert("id".to_string(), FieldDef::id());
    class.methods.insert(
        "default_get".to_string(),
        chain(vec![
            Method::new("default_get", super::wizard::default_get),
            Method::new("default_get", stub_base_default_get),
        ]),
    );
    Records::new(env(), Arc::new(class), ()).with_context(context)
}
