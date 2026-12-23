use std::rc::Rc;

use vertigo_macro::store;

use crate::{
    JsJson,
    dev::command::{CommandForWasm, decode_json},
    driver_module::{driver::get_driver, get_driver_dom},
    reactive::default_graph,
};

use super::{api_animation_frame, api_fetch::api_fetch, api_location, api_timers, api_websocket};

#[store]
pub fn api_command_wasm() -> Rc<CommandWasmApi> {
    Rc::new(CommandWasmApi {})
}

pub struct CommandWasmApi {}

impl CommandWasmApi {
    /// Every event from the browser comes through here, but a frame to draw: a DOM event, a
    /// websocket message, a fetch response, a timer - and through the timer every step of async
    /// code - or a change of the location.
    pub fn command_from_js(self: &Rc<CommandWasmApi>, json: JsJson) -> JsJson {
        let command = decode_json::<CommandForWasm>(json)
            .inspect_err(|err| {
                log::error!("command_from_js -> decode error = {err}");
            })
            .ok();

        let Some(command) = command else {
            return JsJson::Null;
        };

        // One event, one transaction: whatever the app writes in it propagates once and reaches
        // the DOM in one batch. F. ex. a websocket message setting a value per row of a table
        // makes one DOM batch, not one per row.
        let response = get_driver().transaction(|_| match command {
            CommandForWasm::FetchExecResponse { response, callback } => {
                api_fetch().callback(callback, response);
                JsJson::Null
            }
            CommandForWasm::Websocket { callback, message } => {
                // After a close, how long the browser should wait before reconnecting.
                api_websocket().callback(callback, message)
            }
            CommandForWasm::TimerCall { callback } => {
                api_timers().callback_timeout(callback);
                JsJson::Null
            }
            CommandForWasm::LocationCall { callback, value } => {
                api_location().callback(callback, value);
                JsJson::Null
            }
            CommandForWasm::CallbackCall { callback_id, value } => {
                use crate::driver_module::api::callbacks::api_callbacks;
                api_callbacks().call(callback_id, value)
            }
        });

        // As after the mount: what `when_connect` queued once the hooks had fired would
        // otherwise wait for the next transaction. A no-op when nothing is queued.
        //
        // Not when the event came in the middle of another transaction, as the one telling of an
        // address the app itself sets does. That transaction flushes as it ends, and what it has
        // done by now is a part only: during the mount, all hydration would get of the page.
        if default_graph().is_idle() {
            get_driver_dom().flush_dom_changes();
        }

        response
    }

    /// A frame the browser is about to draw, at `time` in milliseconds, the timestamp of
    /// `requestAnimationFrame`. A call of its own (`vertigo_export_animation_frame`), not a
    /// command: it comes as often as the screen refreshes, or more, and a command would be
    /// encoded and decoded both ways each time. In a transaction too, as an event is.
    pub fn animation_frame(&self, time: f64) {
        get_driver().transaction(|_| api_animation_frame().frame(time));
        get_driver_dom().flush_dom_changes();
    }
}
