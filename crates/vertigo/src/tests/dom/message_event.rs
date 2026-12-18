//! `on_message` and `hook_parent_message`: the event as the driver sends it.

use std::{cell::RefCell, rc::Rc};

use crate::{self as vertigo, dom};
use crate::{
    DomNode, JsJson, JsJsonSerialize, MessageEvent,
    dev::{
        CallbackId,
        command::{CommandForWasm, DriverDomCommand},
        inspect::{log_start, log_take},
    },
    driver_module::api::api_command_wasm,
};

type Got = Rc<RefCell<Vec<MessageEvent>>>;

/// A callback that keeps the events it gets in `got`.
fn keeping(got: &Got) -> impl Fn(MessageEvent) + 'static {
    let got = got.clone();
    move |event| got.borrow_mut().push(event)
}

/// The id of the callback the driver calls for `event_name`, among the commands logged.
fn callback_id(commands: Vec<DriverDomCommand>, event_name: &str) -> CallbackId {
    let callback_id = commands.into_iter().find_map(|command| match command {
        DriverDomCommand::CallbackAdd {
            event_name: name,
            callback_id,
            ..
        } if name == event_name => Some(callback_id),
        _ => None,
    });

    let Some(callback_id) = callback_id else {
        panic!("no {event_name} listener");
    };

    callback_id
}

/// A frame with `on_message` that keeps the events it gets in `got`, and the id of the callback
/// the driver calls for it.
fn frame_with_on_message(got: &Got) -> (DomNode, CallbackId) {
    let on_message = keeping(got);

    log_start();
    let element = dom! { <iframe src="https://player.example.com/" {on_message} /> };

    (element, callback_id(log_take(), "message"))
}

/// An element with `hook_parent_message`, which hears the page that holds this one in a frame.
fn element_with_hook_parent_message(got: &Got) -> (DomNode, CallbackId) {
    let hook_parent_message = keeping(got);

    log_start();
    let element = dom! { <div {hook_parent_message} /> };

    (element, callback_id(log_take(), "hook_parent_message"))
}

/// The event, delivered as the driver does it, and the reply the driver gets.
fn deliver(callback_id: CallbackId, value: JsJson) -> JsJson {
    let command = CommandForWasm::CallbackCall { callback_id, value };
    api_command_wasm().command_from_js(command.to_json())
}

fn text(value: &str) -> JsJson {
    JsJson::String(value.to_string())
}

#[test]
fn the_callback_gets_where_the_message_came_from_and_what_it_said() {
    for element_with_callback in [frame_with_on_message, element_with_hook_parent_message] {
        let got = Rc::new(RefCell::new(Vec::new()));
        let (_element, callback_id) = element_with_callback(&got);

        let reply = deliver(
            callback_id,
            JsJson::List(vec![text("https://cms.example.com"), text("abc")]),
        );

        assert_eq!(reply, JsJson::Null);
        assert_eq!(
            *got.borrow(),
            [MessageEvent {
                origin: "https://cms.example.com".to_string(),
                data: text("abc"),
            }]
        );
    }
}

#[test]
fn an_event_that_is_not_a_message_reaches_no_callback() {
    for element_with_callback in [frame_with_on_message, element_with_hook_parent_message] {
        let got = Rc::new(RefCell::new(Vec::new()));
        let (_element, callback_id) = element_with_callback(&got);

        // The message without its origin
        deliver(callback_id, JsJson::List(vec![text("abc")]));
        deliver(callback_id, JsJson::Null);

        assert!(got.borrow().is_empty());
    }
}
