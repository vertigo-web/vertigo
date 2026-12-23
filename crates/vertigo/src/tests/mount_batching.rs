//! The mount has to reach the browser as one DOM batch.
//!
//! Hydration gets a single shot - at the first `DomBulkUpdate` - and it starts its walk from
//! the `<body>` vnode. `<body>` is created late: after the whole `<head>` subtree, and after
//! anything the app built in a statement before the `dom!` block (which is the demo's shape -
//! it builds its header first). So anything that flushes while the tree is still being built
//! ships a batch with no root in it, hydration matches nothing, and the server-rendered
//! document is thrown away.
//!
//! With `init_app` running outside any transaction, the first such binding closed an
//! *outermost* transaction and fired the hook.
//! Now `mount` wraps construction in one transaction, which makes those nested.
//!
//! An event flushes as it ends too, and one may come while the tree is being built: the browser
//! tells the routers of an address the app sets before the call setting it returns.

use crate::{self as vertigo, component, dom};
use crate::{
    DomNode, Value, dev::command::DriverDomCommand, driver_module::driver::get_driver,
    exports::mount, router::Router, tests::browser::dom_batches_during,
};

/// The shape the demo has: a subtree carrying a reactive binding, built as a statement
/// *before* the `dom!` that creates `<html>`/`<head>`/`<body>`.
fn app_with_a_binding_built_before_the_root() -> DomNode {
    let title = Value::new("a title".to_string());
    let label = Value::new("a label".to_string());

    // Subscribes on construction - this is what used to flush.
    let header = dom! { <div>{label}</div> };

    dom! {
        <html>
            <head>
                <title>{title}</title>
            </head>
            <body>
                <div>{header}</div>
            </body>
        </html>
    }
}

/// Mount, and return the batches the browser gets.
fn mount_capturing_batches(init_app: impl FnOnce() -> DomNode) -> Vec<Vec<DriverDomCommand>> {
    let batches = dom_batches_during(|| mount(init_app));

    // Release the tree while the stores it drops into are still alive - see
    // `Driver::take_root`. Dropping it at thread teardown aborts the process.
    drop(get_driver().take_root());

    batches
}

/// One batch for the whole mount, however the tree was assembled.
#[test]
fn mount_emits_a_single_batch() {
    let batches = mount_capturing_batches(app_with_a_binding_built_before_the_root);

    assert_eq!(
        batches.len(),
        1,
        "the mount should reach the browser as one batch - hydration only ever sees the first \
         one, so a second means the rest of the tree is never matched"
    );
}

/// ...and that batch carries the roots hydration starts its walk from.
///
/// `<html>`, `<head>` and `<body>` are the only ids assigned by name (`DomId::from_name`).
/// `<body>` is the last of the three to be created - `dom!` evaluates a parent before its
/// children, so it goes `<html>`, then the whole `<head>` subtree, then `<body>` - which makes
/// its presence what says the batch was not cut short. Hydration bails without id 3.
#[test]
fn first_batch_contains_the_document_roots() {
    let batches = mount_capturing_batches(app_with_a_binding_built_before_the_root);

    let Some(first) = batches.first() else {
        panic!("the mount should emit some commands");
    };

    let created: Vec<u64> = first
        .iter()
        .filter_map(|command| match command {
            DriverDomCommand::CreateNode { id, .. } => Some(id.to_u64()),
            _ => None,
        })
        .collect();

    for (id, name) in [(1, "html"), (2, "head"), (3, "body")] {
        assert!(
            created.contains(&id),
            "<{name}> (id {id}) should be in the first batch, got {created:?}"
        );
    }
}

/// A page that leads to another one, f. ex. to the login form.
#[component]
fn Redirect(router: Router<String>) {
    router.set("/login".to_string());
    dom! { <p>{router.route}</p> }
}

/// Here a batch cut short does have the roots, so hydration would match them and lose the rest of
/// the page without a word.
#[test]
fn an_address_set_in_the_middle_of_the_mount_does_not_cut_the_batch() {
    let batches = mount_capturing_batches(|| {
        let router = Router::new_history_router();

        dom! {
            <html>
                <head />
                <body>
                    <h1>"A title"</h1>
                    <Redirect {router} />
                </body>
            </html>
        }
    });

    let [batch] = batches.as_slice() else {
        panic!("the mount should reach the browser as one batch: {batches:?}");
    };

    let texts: Vec<&str> = batch
        .iter()
        .filter_map(|command| match command {
            DriverDomCommand::CreateText { value, .. } => Some(value.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(texts, ["A title", "/login"], "the page of the address set");
}
