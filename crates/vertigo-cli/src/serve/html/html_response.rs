use actix_web::http::StatusCode;
use parking_lot::RwLock;
use std::{collections::HashMap, sync::Arc};
use tokio::sync::mpsc::UnboundedSender;
use vertigo::dev::{
    SsrFetchResponse,
    command::{CommandForWasm, DriverDomCommand},
};

use crate::serve::{
    html::{fetch_cache::FetchCache, html_build_response::build_response},
    mount_path::MountConfig,
    response_state::ResponseState,
    server_state::SSR_TIMEOUT,
    timings::SsrProbe,
    wasm::{Message, WasmInstance},
};

use super::{
    element::AllElements, fetch_url::resolve_fetch_url, page_caching::PageCaching,
    send_request::send_request,
};

pub struct HtmlResponse {
    sender: UnboundedSender<Message>,
    mount_path: MountConfig,
    inst: WasmInstance,
    all_elements: AllElements,
    fetch: Arc<RwLock<FetchCache>>,
    env: Arc<HashMap<String, String>>,
    status: StatusCode,
    probe: SsrProbe,
    /// Rendered page URL (without the mount point)
    local_url: String,
    /// `Cookie` header of the browser request, sent along with fetches to the own origin
    cookie: Option<String>,
    caching: PageCaching,
}

impl HtmlResponse {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        sender: UnboundedSender<Message>,
        mount_path: &MountConfig,
        inst: WasmInstance,
        env: Arc<HashMap<String, String>>,
        fetch: Arc<RwLock<FetchCache>>,
        probe: SsrProbe,
        local_url: &str,
        cookie: Option<String>,
    ) -> Self {
        Self {
            sender,
            mount_path: mount_path.clone(),
            inst,
            all_elements: AllElements::new(),
            fetch,
            env,
            status: StatusCode::default(),
            probe,
            local_url: local_url.to_string(),
            cookie,
            caching: PageCaching::default(),
        }
    }

    pub fn feed(&mut self, commands: Vec<DriverDomCommand>) {
        let mark = self.probe.start();
        self.all_elements.feed(commands);
        self.probe.dom_apply(mark);
    }

    pub fn awaiting_response(&self) -> bool {
        let guard = self.fetch.read();
        !guard.fetch_waiting.is_empty()
    }

    /// Measured here rather than at the call site in `ServerState`, because the timeout
    /// branch of `process_message` also builds a response and returns early, never reaching
    /// that call site.
    pub fn build_response(&self) -> ResponseState {
        let mark = self.probe.start();

        let mut response = build_response(
            &self.all_elements,
            &self.env,
            &self.mount_path,
            self.status,
            &self.fetch,
            &self.probe,
        );
        self.caching.apply(&mut response);

        self.probe.build_response(mark);
        response
    }

    /// The page as the render left it when it ran out of time, without what it was still
    /// waiting for. No cache may keep it (`no-store`), and unless the app has set an error
    /// status, it goes as `503` with `Retry-After`, so a crawler comes back for the whole page
    /// rather than index this one. A browser shows it all the same, and the app fetches what's
    /// missing after hydration.
    fn build_unfinished_response(&mut self) -> ResponseState {
        self.caching.ran_out_of_time();
        self.status = unfinished_status(self.status);

        let mut response = self.build_response();
        if response.status == StatusCode::SERVICE_UNAVAILABLE.as_u16() {
            // as long as the render had
            response
                .headers
                .insert("retry-after".into(), SSR_TIMEOUT.as_secs().to_string());
        }
        response
    }

    pub fn process_message(&mut self, message: Message) -> Option<ResponseState> {
        match message {
            Message::TimeoutAndSendResponse => {
                log::info!("timeout: {}", self.local_url);
                Some(self.build_unfinished_response())
            }
            Message::DomUpdate(update) => {
                self.feed(update);

                None
            }
            Message::Panic(message) => {
                let message =
                    message.unwrap_or_else(|| "panic message decoding problem".to_string());
                Some(ResponseState::internal_error(message))
            }
            Message::SetTimeoutZero { callback } => {
                self.inst
                    .wasm_command(CommandForWasm::TimerCall { callback });
                None
            }
            Message::FetchRequest { request, callback } => {
                let mut guard = self.fetch.write();

                if let Some(response) = guard.fetch_cache.get(&request) {
                    self.inst.send_fetch_response(callback, response.clone());
                    return None;
                }

                if let Some(callbacks) = guard.fetch_waiting.get_mut(&request) {
                    callbacks.push(callback);
                } else {
                    // Counted in this branch only: the one above coalesces onto a request
                    // already in flight and issues nothing.
                    self.probe.fetch_started();

                    // Cached under the original URL, so hydration finds relative ones too
                    let target = resolve_fetch_url(
                        &request.url,
                        self.mount_path.ssr_fetch_base.as_deref(),
                        self.mount_path.mount_point(),
                        &self.local_url,
                    );

                    if let Ok(target) = &target {
                        self.caching
                            .fetched(&request, target, self.cookie.as_deref());
                    }

                    actix_web::rt::spawn({
                        let request = request.clone();
                        let sender = self.sender.clone();
                        let cookie = self.cookie.clone();

                        async move {
                            let response = match target {
                                Ok(target) => send_request(request.clone(), target, cookie).await,
                                Err(message) => {
                                    log::error!("{message}");
                                    SsrFetchResponse::Err { message }
                                }
                            };

                            sender
                                .send(Message::FetchResponse { request, response })
                                .inspect_err(|err| {
                                    log::error!("Error sending fetch response: {err}")
                                })
                                .unwrap_or_default()
                        }
                    });

                    guard.fetch_waiting.insert(request, vec![callback]);
                }
                None
            }

            Message::FetchResponse { request, response } => {
                let mut guard = self.fetch.write();

                let exist = guard.fetch_cache.insert(request.clone(), response.clone());
                assert!(exist.is_none());

                let callback_list = guard.fetch_waiting.remove(&request);

                let Some(callback_list) = callback_list else {
                    unreachable!();
                };

                for callback_id in callback_list {
                    self.inst.send_fetch_response(callback_id, response.clone());
                }

                None
            }

            Message::SetStatus(status) => {
                match StatusCode::from_u16(status) {
                    Ok(status) => self.status = status,
                    Err(err) => log::error!("Invalid status code requested: {err}"),
                }
                None
            }

            Message::CookieRead => {
                self.caching.read_cookie();
                None
            }

            Message::LanguagesRead => {
                self.caching.read_languages();
                None
            }
        }
    }
}

/// The status of a page whose render ran out of time: the error the app has set, if any, or `503`.
fn unfinished_status(status: StatusCode) -> StatusCode {
    if status.is_client_error() || status.is_server_error() {
        status
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    }
}

#[cfg(test)]
mod tests {
    use actix_web::http::StatusCode;

    use super::unfinished_status;

    #[test]
    fn an_unfinished_page_is_unavailable() {
        assert_eq!(
            unfinished_status(StatusCode::OK),
            StatusCode::SERVICE_UNAVAILABLE
        );
    }

    #[test]
    fn an_unfinished_page_keeps_the_error_of_the_app() {
        assert_eq!(
            unfinished_status(StatusCode::NOT_FOUND),
            StatusCode::NOT_FOUND
        );
        assert_eq!(
            unfinished_status(StatusCode::BAD_GATEWAY),
            StatusCode::BAD_GATEWAY
        );
    }
}
