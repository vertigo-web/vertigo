use parking_lot::{Mutex, RwLock};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, OnceLock},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use tokio::sync::mpsc::{UnboundedSender, error::TryRecvError, unbounded_channel};
use vertigo::{
    JsJson, JsJsonSerialize,
    dev::{
        command::{CommandForBrowser, ConsoleLogLevel, browser_response},
        command_wire::decode_dom_commands,
    },
};
use wasmtime::{Config, Engine, InstancePre, Module, ModuleVersionStrategy};

use crate::{
    build::get_hash,
    commons::{ErrorCode, spawn::SpawnOwner},
    serve::html::FetchCache,
};

use super::{
    compiled_wasm,
    html::HtmlResponse,
    mount_path::MountConfig,
    precompress::{Precompressed, precompress},
    request_headers::{
        RequestHeaders, accept_languages, forwarded_cookies, readable_cookies, withheld_cookies,
    },
    request_state::RequestState,
    response_state::ResponseState,
    timings::SsrProbe,
    wasm::{HostState, Message, WasmInstance, build_linker},
};

#[cfg(feature = "ssr-timings")]
use super::timings::SsrTimings;

pub fn get_now() -> Duration {
    let start = SystemTime::now();
    match start.duration_since(UNIX_EPOCH) {
        Ok(duration) => duration,
        Err(err) => {
            log::error!("Time went backwards: {err}");
            Duration::from_secs(0)
        }
    }
}

/// How long a page may render on the server. Past it, the page goes as the render left it, see
/// [`HtmlResponse::process_message`].
pub(crate) const SSR_TIMEOUT: Duration = Duration::from_secs(10);

pub type ServerStateMap = HashMap<String, Arc<ServerState>>;

static STATE: OnceLock<Arc<RwLock<ServerStateMap>>> = OnceLock::new();

#[derive(Clone)]
pub struct ServerState {
    engine: Engine,
    /// The module with its imports already resolved by name, once, at startup. Holds the
    /// [`Module`] internally, so there is no separate field for it.
    instance_pre: InstancePre<HostState>,
    /// What `Module::from_binary` cost at startup, or loading the module compiled ahead.
    module_compile: Duration,
    /// The build's files compressed at startup, if [`MountConfig::precompress`] asked for it.
    precompressed: Arc<Precompressed>,
    pub mount_config: MountConfig,
    pub port_watch: Option<u16>,
    /// The cookies the app read during SSR that the request had but the render may not read,
    /// already warned of, so each is warned of once.
    warned_cookies: Arc<Mutex<HashSet<String>>>,
}

impl ServerState {
    pub fn init(mount_config: &MountConfig) -> Result<(), ErrorCode> {
        Self::init_with_watch(mount_config, None)
    }

    pub fn init_with_watch(
        mount_config: &MountConfig,
        port_watch: Option<u16>,
    ) -> Result<(), ErrorCode> {
        let wasm = read_wasm(mount_config)?;
        let engine = ssr_engine(&wasm)?;

        let (module, module_compile) = build_module_wasm(&engine, mount_config, &wasm)?;

        // Import resolution happens here, once - a missing or mistyped import is a startup
        // failure naming the offending import, not a per-request one.
        let instance_pre = build_linker(&engine)?
            .instantiate_pre(&module)
            .map_err(|err| {
                log::error!("WASM import resolution failed: {err:?}");
                ErrorCode::ServeWasmInstanceFailed
            })?;

        let precompressed = if mount_config.precompress {
            precompress(mount_config.dest_dir(), &mount_config.dest_http_root())
        } else {
            Precompressed::new()
        };

        let mutex = STATE.get_or_init(|| Arc::new(RwLock::new(ServerStateMap::new())));

        let mut guard = mutex.write();
        guard.insert(
            mount_config.mount_point().to_string(),
            Arc::new(Self {
                engine,
                instance_pre,
                module_compile,
                precompressed: Arc::new(precompressed),
                mount_config: mount_config.clone(),
                port_watch,
                warned_cookies: Arc::default(),
            }),
        );

        Ok(())
    }

    /// How long compiling this mount point's wasm module took, at startup, or loading it if it was
    /// [compiled ahead](super::MountConfigBuilder::compiled_wasm).
    pub fn module_compile_time(&self) -> Duration {
        self.module_compile
    }

    pub(crate) fn precompressed(&self) -> Arc<Precompressed> {
        self.precompressed.clone()
    }

    pub fn global(mount_point: &str) -> Arc<ServerState> {
        let mutex = STATE.get_or_init(|| Arc::new(RwLock::new(ServerStateMap::new())));

        let guard = mutex.read();

        if let Some(state) = guard.get(mount_point) {
            return state.clone();
        }

        unreachable!();
    }

    pub async fn request(&self, url: &str) -> ResponseState {
        self.request_inner(url, RequestHeaders::default(), &SsrProbe::new())
            .await
    }

    /// [`ServerState::request`] for a browser request that carried cookies.
    ///
    /// `cookie` is the request's `Cookie` header. It goes out with every SSR fetch to the
    /// server's own origin (a relative URL, resolved against `ssr_fetch_base`), as the browser
    /// sends it with a same-origin `fetch` - so an API behind a session answers for the
    /// logged-in user and the page renders as it will look after hydration. Fetches to other
    /// origins never get it. With any cookies named with
    /// [`MountConfigBuilder::ssr_fetch_cookie`](super::MountConfigBuilder::ssr_fetch_cookie), only
    /// those go.
    ///
    /// The app itself can read during SSR only the cookies named with
    /// [`MountConfigBuilder::ssr_cookie`](super::MountConfigBuilder::ssr_cookie)
    /// (`get_driver().cookie_get()` returns nothing for the others): the header doesn't say which
    /// cookies are `HttpOnly`, and those are hidden from the browser's `document.cookie`, so
    /// exposing them would render differently than the browser can.
    pub async fn request_with_cookie(&self, url: &str, cookie: Option<&str>) -> ResponseState {
        let headers = RequestHeaders {
            cookie,
            ..RequestHeaders::default()
        };
        self.request_with_headers(url, headers).await
    }

    /// [`ServerState::request`] for a browser request, with the headers that change the page:
    /// the cookies, as in [`ServerState::request_with_cookie`], and the languages the browser
    /// prefers, which `get_driver().languages()` tells the app.
    pub async fn request_with_headers(
        &self,
        url: &str,
        headers: RequestHeaders<'_>,
    ) -> ResponseState {
        self.request_inner(url, headers, &SsrProbe::new()).await
    }

    /// [`ServerState::request`], with the per-phase breakdown of how the render was spent.
    #[cfg(feature = "ssr-timings")]
    pub async fn request_timed(&self, url: &str) -> (ResponseState, SsrTimings) {
        let probe = SsrProbe::new();
        let mark = probe.start();

        let response = self
            .request_inner(url, RequestHeaders::default(), &probe)
            .await;

        let timings = probe.finish(mark, response.body.len());
        (response, timings)
    }

    async fn request_inner(
        &self,
        url: &str,
        headers: RequestHeaders<'_>,
        probe: &SsrProbe,
    ) -> ResponseState {
        let (sender, mut receiver) = unbounded_channel::<Message>();

        let request = RequestState {
            url: url.to_string(),
            env: self.mount_config.env.clone(),
            languages: Arc::new(
                headers
                    .accept_language
                    .map(accept_languages)
                    .unwrap_or_default(),
            ),
            cookies: Arc::new(
                headers
                    .cookie
                    .map(|cookie| readable_cookies(cookie, &self.mount_config.ssr_cookies))
                    .unwrap_or_default(),
            ),
        };

        let withheld = headers
            .cookie
            .map(|cookie| withheld_cookies(cookie, &self.mount_config.ssr_cookies))
            .unwrap_or_default();

        let fetch = FetchCache::new();

        let instantiate_mark = probe.start();
        let handle_command = Arc::new({
            let sender = sender.clone();
            let probe = probe.clone();
            let ssr_cookies = self.mount_config.ssr_cookies.clone();
            let warned_cookies = self.warned_cookies.clone();

            move |request: RequestState, command| match command {
                CommandForBrowser::FetchCacheGet => {
                    browser_response::FetchCacheGet { data: None }.to_json()
                }
                CommandForBrowser::FetchExec {
                    request,
                    callback,
                    progress: _,
                    idle_timeout: _,
                } => {
                    sender
                        .send(Message::FetchRequest { callback, request })
                        .inspect_err(|err| log::error!("Error sending FetchRequest: {err}"))
                        .unwrap_or_default();

                    JsJson::Null
                }
                CommandForBrowser::SetStatus { status } => {
                    sender
                        .send(Message::SetStatus(status))
                        .inspect_err(|err| log::error!("Error sending FetchRequest: {err}"))
                        .unwrap_or_default();

                    JsJson::Null
                }
                CommandForBrowser::IsBrowser => {
                    let response = browser_response::IsBrowser { value: false };

                    response.to_json()
                }
                CommandForBrowser::GetDateNow => {
                    let time = get_now().as_millis();

                    let response = browser_response::GetDateNow { value: time as u64 };

                    response.to_json()
                }
                CommandForBrowser::WebsocketRegister {
                    host: _,
                    callback: _,
                    connect_timeout: _,
                } => JsJson::Null,
                CommandForBrowser::WebsocketUnregister { callback: _ } => JsJson::Null,
                CommandForBrowser::WebsocketSendMessage {
                    callback: _,
                    message: _,
                } => JsJson::Null,
                CommandForBrowser::TimerSet {
                    callback,
                    duration,
                    kind: _,
                } => {
                    if duration == 0 {
                        sender
                            .send(Message::SetTimeoutZero { callback })
                            .inspect_err(|err| log::error!("Error sending SetTimeoutZero: {err}"))
                            .unwrap_or_default();
                    }

                    JsJson::Null
                }
                CommandForBrowser::TimerClear { callback: _ } => JsJson::Null,
                // No frames are drawn on the server.
                CommandForBrowser::AnimationFrameStart | CommandForBrowser::AnimationFrameStop => {
                    JsJson::Null
                }
                CommandForBrowser::LocationCallback {
                    target: _,
                    mode: _,
                    callback: _,
                } => JsJson::Null,
                CommandForBrowser::LocationSet {
                    target: _,
                    mode: _,
                    value: _,
                } => JsJson::Null,
                CommandForBrowser::LocationGet { target: _ } => {
                    let url = request.url.clone();
                    browser_response::LocationGet { value: url }.to_json()
                }
                CommandForBrowser::CookieGet { name } => {
                    note_cookie_read(&sender, &ssr_cookies, &name);
                    warn_of_withheld_cookie(&withheld, &warned_cookies, &name);

                    browser_response::CookieGet {
                        value: request.cookie(&name),
                    }
                    .to_json()
                }
                CommandForBrowser::CookieSet {
                    name: _,
                    value: _,
                    expires_in: _,
                } => JsJson::Null,
                CommandForBrowser::CookieJsonGet { name } => {
                    note_cookie_read(&sender, &ssr_cookies, &name);
                    warn_of_withheld_cookie(&withheld, &warned_cookies, &name);

                    browser_response::CookieJsonGet {
                        value: request.cookie_json(&name),
                    }
                    .to_json()
                }
                CommandForBrowser::CookieJsonSet {
                    name: _,
                    value: _,
                    expires_in: _,
                } => JsJson::Null,
                // The browser's own: the server renders the page without any of it
                CommandForBrowser::LocalStorageGet { name: _ } => {
                    browser_response::LocalStorageGet { value: None }.to_json()
                }
                CommandForBrowser::LocalStorageSet { name: _, value: _ }
                | CommandForBrowser::LocalStorageRemove { name: _ } => JsJson::Null,
                CommandForBrowser::GetEnv { name } => {
                    let env_value = request.env(name);

                    browser_response::GetEnv { value: env_value }.to_json()
                }
                CommandForBrowser::Log {
                    kind,
                    message,
                    arg2: _,
                    arg3: _,
                    arg4: _,
                } => {
                    if kind == ConsoleLogLevel::Error {
                        log::warn!("{message}");
                    } else {
                        log::info!("{message}");
                    }

                    JsJson::Null
                }
                CommandForBrowser::TimezoneOffset => {
                    browser_response::TimezoneOffset { value: 0 }.to_json()
                }
                CommandForBrowser::Languages => {
                    sender
                        .send(Message::LanguagesRead)
                        .inspect_err(|err| log::error!("Error sending LanguagesRead: {err}"))
                        .unwrap_or_default();

                    browser_response::Languages {
                        value: request.languages.to_vec(),
                    }
                    .to_json()
                }
                CommandForBrowser::HistoryBack => JsJson::Null,
                // Images are loaded by the browser, for its canvases. Who waits to be told of
                // one waits on the server forever, as `Driver::load_image` asks only a browser.
                CommandForBrowser::ImagePreload {
                    url: _,
                    callback: _,
                } => JsJson::Null,
                // The pointer is locked in the browser, from its listeners.
                CommandForBrowser::PointerLock { dom_id: _ } => JsJson::Null,
                // The whole screen, too.
                CommandForBrowser::Fullscreen { dom_id: _ } => JsJson::Null,
                // And the focus.
                CommandForBrowser::FocusRemember { id: _ }
                | CommandForBrowser::FocusReturn { id: _ } => JsJson::Null,
                // No file is picked on the server.
                CommandForBrowser::FilesOf { dom_id: _ } => {
                    browser_response::FilesOf { value: Vec::new() }.to_json()
                }
                CommandForBrowser::FileRelease { id: _ } => JsJson::Null,
                // Nothing sounds on the server.
                CommandForBrowser::Audio { op: _ } => JsJson::Null,
                CommandForBrowser::GetRandom { min, max: _ } => {
                    browser_response::GetRandom { value: min }.to_json()
                }
                CommandForBrowser::JsApiCall { commands: _ } => JsJson::Null,
                // A picture is resized by a browser: `vertigo::image::resize` asks none here
                CommandForBrowser::Image { op: _ } => JsJson::Null,
                CommandForBrowser::DomBulkUpdate { commands } => {
                    // Host work, but reached from inside a wasm call - so this is
                    // phase-3 time measured within a phase-2 region, and `SsrTimings`
                    // subtracts it back out. See the module docs in `timings.rs`.
                    let blob_bytes = commands.len();
                    let decode_mark = probe.start();

                    match decode_dom_commands(&commands) {
                        Ok(list) => {
                            // Before the send, so the channel push is not counted as
                            // decoding.
                            probe.decoded(decode_mark, blob_bytes, list.len());

                            sender
                                .send(Message::DomUpdate(list))
                                .inspect_err(|err| log::error!("Error sending DomUpdate: {err}"))
                                .unwrap_or_default();
                        }
                        Err(err) => log::error!("Error decoding DomBulkUpdate: {err}"),
                    }

                    JsJson::Null
                }
            }
        });

        let mut inst = WasmInstance::new(
            &self.engine,
            &self.instance_pre,
            HostState {
                request,
                sender: sender.clone(),
                probe: probe.clone(),
                handle_command,
            },
        );
        probe.instantiate(instantiate_mark);

        // -- !!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!
        //TODO - ultimately, do not call call_vertigo_entry_function if something is returned by handle_url
        // -- !!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!!

        inst.call_vertigo_entry_function();

        if let Some(result) = inst.handle_url(url) {
            return result;
        }

        let spawn_resource = SpawnOwner::new({
            let sender = sender.clone();

            async move {
                tokio::time::sleep(SSR_TIMEOUT).await;
                let _ = sender.send(Message::TimeoutAndSendResponse);
            }
        });

        let mut html_response = HtmlResponse::new(
            sender.clone(),
            &self.mount_config,
            inst,
            self.mount_config.env.clone(),
            fetch,
            probe.clone(),
            url,
            headers
                .cookie
                .and_then(|cookie| forwarded_cookies(cookie, &self.mount_config.ssr_fetch_cookies)),
        );

        loop {
            let message = receiver.try_recv();

            match message {
                Ok(message) => {
                    if let Some(response) = html_response.process_message(message) {
                        return response;
                    };
                    continue;
                }
                Err(TryRecvError::Empty) => {} // continue this iteration
                Err(TryRecvError::Disconnected) => {
                    break; // send response to browser
                }
            }

            if html_response.awaiting_response() {
                // Parked on an SSR fetch: time the request spent, but not time it spent
                // working. Kept in its own bucket so it cannot be read as either.
                let wait_mark = probe.start();
                let message = receiver.recv().await;
                probe.fetch_wait(wait_mark);

                if let Some(message) = message
                    && let Some(response) = html_response.process_message(message)
                {
                    return response;
                };
            } else {
                break; // send response to browser
            }
        }

        spawn_resource.off();
        html_response.build_response()
    }
}

/// Tells the render that the page depends on the cookie `name`, if it's one the app may read on
/// the server: the others read as empty, whoever asks.
fn note_cookie_read(sender: &UnboundedSender<Message>, ssr_cookies: &[String], name: &str) {
    if ssr_cookies.iter().any(|cookie| cookie == name) {
        sender
            .send(Message::CookieRead)
            .inspect_err(|err| log::error!("Error sending CookieRead: {err}"))
            .unwrap_or_default();
    }
}

/// Warns that the app read the cookie `name` during SSR, which the request has with a value but the
/// render may not read: the app got it empty and rendered the page as without it, while in the
/// browser it gets the value, so the page changes when the app takes it over. Once for each
/// cookie, as long as the server runs.
fn warn_of_withheld_cookie(
    withheld: &HashSet<String>,
    warned: &Mutex<HashSet<String>>,
    name: &str,
) {
    if first_withheld_read(withheld, warned, name) {
        log::warn!(
            "The app read the cookie {name:?} while the server rendered the page, which the \
             render may not read: it got it empty, while the browser has it, so the page changes \
             when the app takes it over. If the page depends on it, name it with \
             MountConfigBuilder::ssr_cookie or --ssr-cookie, unless it is HttpOnly. Said once \
             for each cookie."
        );
    }
}

/// Whether `name` is a cookie of the request the render may not read, not warned of yet on this
/// server; it counts as warned of from now on.
fn first_withheld_read(
    withheld: &HashSet<String>,
    warned: &Mutex<HashSet<String>>,
    name: &str,
) -> bool {
    withheld.contains(name) && warned.lock().insert(name.to_string())
}

/// The build's wasm
pub(super) fn read_wasm(mount_path: &MountConfig) -> Result<Vec<u8>, ErrorCode> {
    let wasm_path = mount_path.get_wasm_fs_path();
    std::fs::read(&wasm_path).map_err(|error| {
        log::error!("Problem reading the path: wasm_path={wasm_path}, error={error}");
        ErrorCode::ServeWasmReadFailed
    })
}

/// The engine the pages of the app in `wasm` are rendered with. A module compiled ahead has to be
/// compiled for the same configuration, so it's set only here, and from the same wasm: wasmtime
/// refuses one saved with another version, in which the wasm's hash is.
pub(super) fn ssr_engine(wasm: &[u8]) -> Result<Engine, ErrorCode> {
    let version = format!(
        "{} {}",
        ModuleVersionStrategy::WasmtimeVersion.as_str(),
        get_hash(wasm)
    );

    let mut config = Config::new();
    config
        .module_version(ModuleVersionStrategy::Custom(version))
        .and_then(|config| Engine::new(config))
        .map_err(|err| {
            log::error!("Can't set up wasmtime: error={err:#}");
            ErrorCode::ServeWasmCompileFailed
        })
}

fn build_module_wasm(
    engine: &Engine,
    mount_path: &MountConfig,
    wasm_content: &[u8],
) -> Result<(Module, Duration), ErrorCode> {
    log::info!(
        "Mounting {} -> {}",
        mount_path.mount_point(),
        mount_path.get_wasm_fs_path()
    );

    if let Some(path) = &mount_path.compiled_wasm
        && let Some(loaded) = compiled_wasm::load(engine, path)
    {
        return Ok(loaded);
    }

    let now = Instant::now();

    let module = match Module::from_binary(engine, wasm_content) {
        Ok(module) => module,
        Err(err) => {
            log::error!("Wasm compilation error: error={err:#}");
            return Err(ErrorCode::ServeWasmCompileFailed);
        }
    };

    let elapsed = now.elapsed();
    log::info!("WASM module compiled in {} ms.", elapsed.as_millis());
    Ok((module, elapsed))
}

#[cfg(test)]
mod tests {
    use std::{collections::HashSet, path::PathBuf};

    use parking_lot::Mutex;

    use crate::commons::ErrorCode;

    use super::{
        super::{MountConfig, MountConfigBuilder},
        ServerState, build_module_wasm, compiled_wasm, first_withheld_read, read_wasm, ssr_engine,
    };

    /// A wasm module with a function calling one it imports from the server, and a custom section
    /// holding `name`
    fn wasm(name: &str) -> Vec<u8> {
        let mut wasm = b"\0asm\x01\0\0\0".to_vec();
        // (type (func (param i64)))
        wasm.extend(b"\x01\x05\x01\x60\x01\x7e\x00");
        // (import "mod" "panic_message" (func (type 0)))
        wasm.extend(b"\x02\x15\x01\x03mod\x0dpanic_message\x00\x00");
        // (func (type 0) local.get 0 call 0)
        wasm.extend(b"\x03\x02\x01\x00\x0a\x08\x01\x06\x00\x20\x00\x10\x00\x0b");
        let len = name.len() as u8;
        wasm.extend([0, len + 1, len]);
        wasm.extend(name.as_bytes());
        wasm
    }

    /// A build in a directory of its own, and a mount taking its wasm from `app.cwasm` there
    fn build(test: &str) -> std::io::Result<(PathBuf, MountConfig)> {
        let dest_dir =
            std::env::temp_dir().join(format!("vertigo-compiled-{test}-{}", std::process::id()));
        std::fs::create_dir_all(&dest_dir)?;
        let wasm_path = dest_dir.join("app.wasm");
        std::fs::write(&wasm_path, wasm("app"))?;
        std::fs::write(
            dest_dir.join("index.json"),
            serde_json::json!({"run_js": "wasm_run.js", "wasm": wasm_path}).to_string(),
        )?;

        // Tests share the mounted apps
        let Ok(config) = MountConfigBuilder::new(format!("/{test}"), dest_dir.to_string_lossy())
            .compiled_wasm(dest_dir.join("app.cwasm"))
            .build()
        else {
            panic!("index.json in {dest_dir:?} should read");
        };

        Ok((dest_dir, config))
    }

    /// What the server does with the build and the file as they are now
    fn loads_from_file(config: &MountConfig) -> Result<bool, ErrorCode> {
        let wasm = read_wasm(config)?;
        let engine = ssr_engine(&wasm)?;
        build_module_wasm(&engine, config, &wasm)?;
        let path = config.compiled_wasm.as_deref();
        Ok(path.is_some_and(|path| compiled_wasm::load(&engine, path).is_some()))
    }

    #[test]
    fn a_module_compiled_ahead_is_not_compiled_again() -> std::io::Result<()> {
        let (dest_dir, config) = build("ahead")?;

        assert!(
            config
                .save_compiled_wasm(dest_dir.join("app.cwasm"))
                .is_ok()
        );
        // Nothing left behind under the name it had while being written
        assert_eq!(std::fs::read_dir(&dest_dir)?.count(), 3);
        assert!(matches!(loads_from_file(&config), Ok(true)));
        assert!(ServerState::init(&config).is_ok());

        // Another build: the file is of the previous one
        std::fs::write(dest_dir.join("app.wasm"), wasm("app2"))?;
        assert!(matches!(loads_from_file(&config), Ok(false)));
        assert!(ServerState::init(&config).is_ok());

        // A build without its wasm doesn't start, though the file would load
        std::fs::remove_file(dest_dir.join("app.wasm"))?;
        assert!(matches!(
            loads_from_file(&config),
            Err(ErrorCode::ServeWasmReadFailed)
        ));

        std::fs::remove_dir_all(&dest_dir)
    }

    #[test]
    fn the_server_takes_the_module_from_the_file() -> Result<(), Box<dyn std::error::Error>> {
        let (dest_dir, config) = build("taken")?;
        let app = wasm("app");
        let engine = ssr_engine(&app).map_err(|err| format!("{err:?}"))?;

        // One with no imports in place of the build's, to tell them apart
        let empty = engine.precompile_module(b"\0asm\x01\0\0\0")?;
        std::fs::write(dest_dir.join("app.cwasm"), empty)?;

        assert!(matches!(
            build_module_wasm(&engine, &config, &app),
            Ok((module, _)) if module.imports().len() == 0
        ));

        Ok(std::fs::remove_dir_all(&dest_dir)?)
    }

    #[test]
    fn a_file_that_is_no_compiled_module_leaves_compiling_to_the_server() -> std::io::Result<()> {
        let (dest_dir, config) = build("fallback")?;

        // None yet
        assert!(matches!(loads_from_file(&config), Ok(false)));

        std::fs::write(dest_dir.join("app.cwasm"), "Ala ma kota")?;
        assert!(matches!(loads_from_file(&config), Ok(false)));

        std::fs::remove_dir_all(&dest_dir)
    }

    #[test]
    fn wasm_that_does_not_compile_saves_no_file() -> std::io::Result<()> {
        let (dest_dir, config) = build("broken")?;
        std::fs::write(dest_dir.join("app.wasm"), "Ala ma kota")?;

        assert!(matches!(
            config.save_compiled_wasm(dest_dir.join("app.cwasm")),
            Err(ErrorCode::ServeWasmCompileFailed)
        ));
        assert!(!dest_dir.join("app.cwasm").exists());

        std::fs::remove_dir_all(&dest_dir)
    }

    #[test]
    fn a_cookie_withheld_from_the_render_is_warned_of_once() {
        let withheld = HashSet::from(["side".to_string()]);
        let warned = Mutex::new(HashSet::new());

        assert!(first_withheld_read(&withheld, &warned, "side"));
        assert!(!first_withheld_read(&withheld, &warned, "side"));
        // One the render may read, or the request doesn't have, reads the same in the browser
        assert!(!first_withheld_read(&withheld, &warned, "lang"));
    }
}
