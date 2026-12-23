//! The browser, for the tests of code that asks it for something and goes on once it answers.
//!
//! What the app asks for - a request, a timer, a websocket, to hear of a new address - is kept
//! (`test_asked`) until the test answers it, so it's the test that says what comes first. An
//! answer comes as from the browser: through `command_from_js`, in an event of its own.

use crate::{
    JsJson, JsJsonSerialize,
    dev::{
        CallbackId, SsrFetchRequest, SsrFetchResponse, SsrFetchResponseContent,
        command::{
            CommandForBrowser, CommandForWasm, DriverDomCommand, LocationCallbackMode,
            LocationTarget, WebsocketMessageFromBrowser,
        },
        command_wire::decode_dom_commands,
    },
    driver_module::api::api_command_wasm,
    external_api::safe_wrappers::{test_asked, test_dom_batches},
};

fn event(command: CommandForWasm) {
    api_command_wasm().command_from_js(command.to_json());
}

/// Takes what `pick` knows out of what the app asked for, and leaves the rest.
fn take<T>(pick: impl Fn(&CommandForBrowser) -> Option<T>) -> Vec<T> {
    let mut picked = Vec::new();
    for command in test_asked().take() {
        match pick(&command) {
            Some(value) => picked.push(value),
            None => test_asked().push(command),
        }
    }
    picked
}

/// Runs what waits only for the browser to be done with the event - the tasks of `spawn`, each
/// time they are woken - until nothing does.
pub fn settle() {
    // Far more rounds than a test takes: a task that keeps waking itself fails it, not hangs
    for _ in 0..1_000 {
        let due = take(|command| match command {
            CommandForBrowser::TimerSet {
                callback,
                duration: 0,
                ..
            } => Some(*callback),
            _ => None,
        });

        if due.is_empty() {
            return;
        }

        for callback in due {
            event(CommandForWasm::TimerCall { callback });
        }
    }

    panic!("a task keeps waking itself");
}

/// A request on its way.
pub struct Request {
    sent: SsrFetchRequest,
    callback: CallbackId,
}

impl Request {
    pub fn url(&self) -> &str {
        &self.sent.url
    }

    /// What it carries in `Authorization`, f. ex. `Bearer abc`.
    pub fn authorization(&self) -> Option<&str> {
        self.sent.headers.get("Authorization").map(String::as_str)
    }

    /// The server answers it with `body` as JSON, and the app takes that in.
    pub fn answer(self, status: u32, body: JsJson) {
        self.arrive(status, body);
        settle();
    }

    /// The answer comes, and the task waiting for it takes it in at the next [`settle`] - so that
    /// an event may come in between.
    pub fn arrive(self, status: u32, body: JsJson) {
        event(CommandForWasm::FetchExecResponse {
            response: SsrFetchResponse::Ok {
                status,
                response: SsrFetchResponseContent::Json(body),
            },
            callback: self.callback,
        });
    }
}

/// The requests the app has sent since the last call.
pub fn requests() -> Vec<Request> {
    settle();
    take(|command| match command {
        CommandForBrowser::FetchExec {
            request, callback, ..
        } => Some(Request {
            sent: request.clone(),
            callback: *callback,
        }),
        _ => None,
    })
}

/// The only request the app has sent since the last call.
pub fn request() -> Request {
    let mut sent = requests();
    match (sent.pop(), sent.len()) {
        (Some(request), 0) => request,
        (last, before) => panic!(
            "expected one request, got {}",
            before + usize::from(last.is_some())
        ),
    }
}

/// The websocket the app has opened.
pub struct Websocket {
    callback: CallbackId,
}

impl Websocket {
    pub fn opened() -> Self {
        let opened = take(|command| match command {
            CommandForBrowser::WebsocketRegister { callback, .. } => Some(*callback),
            _ => None,
        });
        match opened.as_slice() {
            [callback] => Websocket {
                callback: *callback,
            },
            other => panic!("expected one websocket, got {}", other.len()),
        }
    }

    fn tell(&self, message: WebsocketMessageFromBrowser) {
        event(CommandForWasm::Websocket {
            callback: self.callback,
            message: message.to_json(),
        });
    }

    pub fn connect(&self) {
        self.tell(WebsocketMessageFromBrowser::Connected);
    }

    pub fn disconnect(&self) {
        self.tell(WebsocketMessageFromBrowser::Disconnected {
            code: 1006,
            reason: String::new(),
            connected: true,
        });
    }

    /// A message from the server.
    pub fn receive(&self, message: JsJson) {
        self.tell(WebsocketMessageFromBrowser::Message { message });
    }

    /// What the app has sent over it since the last call.
    pub fn sent(&self) -> Vec<JsJson> {
        settle();
        take(|command| match command {
            CommandForBrowser::WebsocketSendMessage { callback, message }
                if *callback == self.callback =>
            {
                Some(message.clone())
            }
            _ => None,
        })
    }
}

/// The browser goes to another address, f. ex. by a click on a link, and tells whoever listens
/// for `target`.
pub fn go_to(target: LocationTarget, address: &str) {
    for callback in address_listeners(target) {
        event(CommandForWasm::LocationCall {
            callback,
            value: address.to_string(),
        });
    }
}

/// Who hears of a new address now.
pub fn address_listeners(target: LocationTarget) -> Vec<CallbackId> {
    test_asked().map(|asked| {
        let mut listeners = Vec::new();
        for command in asked {
            if let CommandForBrowser::LocationCallback {
                target: of,
                mode,
                callback,
            } = command
                && *of == target
            {
                match mode {
                    LocationCallbackMode::Add => listeners.push(*callback),
                    LocationCallbackMode::Remove => listeners.retain(|id| id != callback),
                }
            }
        }
        listeners
    })
}

/// The DOM batches the browser gets while `run` goes.
pub fn dom_batches_during(run: impl FnOnce()) -> Vec<Vec<DriverDomCommand>> {
    test_dom_batches().take();
    run();

    let batches = test_dom_batches().take();
    batches
        .iter()
        .map(|batch| match decode_dom_commands(batch) {
            Ok(commands) => commands,
            Err(err) => panic!("the browser can't read a batch: {err}"),
        })
        .collect()
}
