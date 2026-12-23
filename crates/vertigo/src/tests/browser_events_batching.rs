//! An event from the browser reaches the DOM as one batch, however many values the app sets in
//! it, without the app opening a transaction of its own.
//!
//! Events come through `command_from_js`, which runs each in one transaction. Before, each
//! `Value::set` in a handler closed an outermost transaction of its own, so every one of them
//! fired the flush hook and went to the browser as a batch of its own.

use std::rc::Rc;

use crate::{self as vertigo, dom};
use crate::{
    DropResource, JsJson, JsJsonSerialize, Value,
    dev::command::{CommandForWasm, DriverDomCommand},
    driver_module::{
        api::{api_callbacks, api_command_wasm},
        driver::get_driver,
        get_driver_dom,
    },
    exports::mount,
    router::Router,
    struct_mut::ValueMut,
    tests::browser::dom_batches_during,
    transaction,
};

/// Three values on a mounted page.
fn mounted_labels() -> [Value<String>; 3] {
    let labels = ["a", "b", "c"].map(|label| Value::new(label.to_string()));
    let [a, b, c] = labels.clone();
    mount(move || {
        dom! {
            <html>
                <head />
                <body>
                    <p>{a}</p>
                    <p>{b}</p>
                    <p>{c}</p>
                </body>
            </html>
        }
    });
    labels
}

/// A DOM event, as the browser delivers it.
fn dispatch_event(handler: impl Fn(JsJson) -> JsJson + 'static) {
    let (callback_id, _registration) = api_callbacks().register(handler);
    let event = CommandForWasm::CallbackCall {
        callback_id,
        value: JsJson::Null,
    };
    api_command_wasm().command_from_js(event.to_json());
}

/// Mounts three values on a page, delivers one DOM event whose handler gets them, and returns
/// the DOM batches the browser got for the event.
fn batches_for_event(
    handler: impl Fn(&[Value<String>; 3]) + 'static,
) -> Vec<Vec<DriverDomCommand>> {
    let labels = mounted_labels();

    let batches = dom_batches_during(|| {
        dispatch_event(move |_| {
            handler(&labels);
            JsJson::Null
        })
    });

    // Release the tree while the stores it drops into are still alive - see
    // `Driver::take_root` - and before an assertion can fail and leave it to thread teardown.
    drop(get_driver().take_root());
    batches
}

fn text_updates(batch: &[DriverDomCommand]) -> usize {
    batch
        .iter()
        .filter(|command| matches!(command, DriverDomCommand::UpdateText { .. }))
        .count()
}

#[test]
fn an_event_setting_several_values_reaches_the_dom_as_one_batch() {
    let batches = batches_for_event(|labels| {
        for (i, label) in labels.iter().enumerate() {
            label.set(format!("new {i}"));
        }
    });

    assert_eq!(batches.len(), 1, "one event, one batch: {batches:?}");
    assert_eq!(text_updates(&batches[0]), 3);
}

#[test]
fn a_transaction_of_the_apps_own_nests_in_the_events() {
    let batches = batches_for_event(|labels| {
        transaction(|_| {
            labels[0].set("x".to_string());
            labels[1].set("y".to_string());
        });
        labels[2].set("z".to_string());
    });

    assert_eq!(batches.len(), 1, "{batches:?}");
    assert_eq!(text_updates(&batches[0]), 3);
}

#[test]
fn an_event_that_changes_nothing_sends_nothing() {
    let batches = batches_for_event(|_| {});

    assert!(batches.is_empty(), "{batches:?}");
}

/// `when_connect` runs once the changes of the event have gone to the browser. What it changes on
/// the page goes too, and doesn't wait for the next event.
#[test]
fn what_when_connect_changes_after_an_event_reaches_the_dom() {
    let connected = Value::new(()).to_computed().when_connect(|| {
        get_driver_dom().insert_css(None, "a { color: red }".to_string());
        DropResource::new(|| {})
    });

    let page = Rc::new(ValueMut::new(None));

    let batches = dom_batches_during(|| {
        let page = page.clone();
        dispatch_event(move |_| {
            page.set(Some(connected.clone().subscribe(|_| {})));
            JsJson::Null
        })
    });

    assert_eq!(batches.len(), 1, "{batches:?}");
}

/// The callbacks of a frame run in one transaction too, however many there are: each draws its
/// own part of the page, and the browser gets the frame as one batch.
#[test]
fn the_callbacks_of_an_animation_frame_reach_the_dom_as_one_batch() {
    let labels = mounted_labels();

    let _callbacks = labels
        .clone()
        .map(|label| get_driver().on_animation_frame(move |time| label.set(format!("{time}"))));

    let batches = dom_batches_during(|| api_command_wasm().animation_frame(16.0));

    drop(get_driver().take_root());

    assert_eq!(batches.len(), 1, "one frame, one batch: {batches:?}");
    assert_eq!(text_updates(&batches[0]), 3);
}

/// A page drawn after an event sets the address as it's drawn. The browser tells the routers of it
/// at once, in an event inside the first one, which has drawn a part of the page by then.
#[test]
fn an_address_set_by_the_page_an_event_draws_does_not_cut_the_batch() {
    let label = Value::new("a".to_string());

    mount({
        let label = label.clone();
        move || {
            let router = Router::<String>::new_history_router();
            let page = label.render_value(move |label| {
                let page = dom! { <p>{&label}</p> };
                router.set(format!("/{label}"));
                page
            });

            dom! {
                <html>
                    <head />
                    <body>{page}</body>
                </html>
            }
        }
    });

    let batches = dom_batches_during(|| {
        dispatch_event(move |_| {
            label.set("b".to_string());
            JsJson::Null
        })
    });

    drop(get_driver().take_root());

    assert_eq!(batches.len(), 1, "one event, one batch: {batches:?}");
}
