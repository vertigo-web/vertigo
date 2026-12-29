use std::{future::Future, pin::Pin, rc::Rc};
use vertigo_macro::{AutoJsJson, store};

use crate::{
    Context, Css, DomNode, DropResource, FrameRequest, Instant, InstantType, JsJson,
    WebsocketMessage, WebsocketOptions,
    css::get_css_manager,
    dev::{
        FutureBox,
        command::{LocationSetMode, LocationTarget},
    },
    driver_module::{
        api::{
            api_animation_frame, api_browser_command, api_location, api_server_handler, api_timers,
            api_websocket,
        },
        dom::get_driver_dom,
        utils::futures_spawn::spawn_local,
    },
    fetch::request_builder::{RequestBuilder, ResponseBody},
    reactive::Graph,
    struct_mut::ValueMut,
    webgl::ImageLoad,
};

use super::api::DomAccess;

/// Placeholder where to put public build path at runtime (default /build)
pub const VERTIGO_PUBLIC_BUILD_PATH_PLACEHOLDER: &str = "%%VERTIGO_PUBLIC_BUILD_PATH%%";

/// Placeholder where to put public mount point at runtime (default /)
pub const VERTIGO_MOUNT_POINT_PLACEHOLDER: &str = "%%VERTIGO_MOUNT_POINT%%";

/// Env variable with the public path of the build directory, set by the server both for SSR
/// and for the browser - see [`Driver::public_build_path`].
pub const VERTIGO_PUBLIC_PATH_ENV: &str = "vertigo-public-path";

/// Env variable with the mount point of the app, set by the server both for SSR and for the
/// browser - see [`Driver::route_to_public`].
pub const VERTIGO_MOUNT_POINT_ENV: &str = "vertigo-mount-point";

#[derive(AutoJsJson, Debug, Clone, Copy, Hash, PartialEq, Eq, PartialOrd, Ord)]
pub enum FetchMethod {
    GET,
    HEAD,
    POST,
    PUT,
    DELETE,
    CONNECT,
    OPTIONS,
    TRACE,
    PATCH,
}

impl FetchMethod {
    pub fn to_str(&self) -> String {
        match self {
            Self::GET => "GET",
            Self::HEAD => "HEAD",
            Self::POST => "POST",
            Self::PUT => "PUT",
            Self::DELETE => "DELETE",
            Self::CONNECT => "CONNECT",
            Self::OPTIONS => "OPTIONS",
            Self::TRACE => "TRACE",
            Self::PATCH => "PATCH",
        }
        .into()
    }
}

type Executable = dyn Fn(Pin<Box<dyn Future<Output = ()> + 'static>>);

/// Result from request made using [RequestBuilder].
///
/// Variants:
/// - `Ok(status_code, response)` if request succeeded,
/// - `Err(response)` if request failed (because of network error for example).
pub type FetchResult = Result<(u32, ResponseBody), String>;

/// Getter for [Driver] singleton.
///
/// ```rust
/// use vertigo::get_driver;
///
/// let number = get_driver().get_random(1, 10);
/// ```
#[store]
pub fn get_driver() -> Rc<Driver> {
    let spawn_executor = {
        Rc::new(move |fut: Pin<Box<dyn Future<Output = ()> + 'static>>| {
            spawn_local(fut);
        })
    };

    let subscribe = crate::reactive::on_after_transaction(move || {
        get_driver_dom().flush_dom_changes();
    });

    Rc::new(Driver {
        spawn_executor,
        _subscribe: subscribe,
        subscription: ValueMut::new(None),
    })
}

/// Do bunch of operations on dependency graph without triggering anything in between.
///
/// When the outermost transaction ends, the changes spread in the order of the writes: first
/// what reads the values written, in the order they were written, then what reads that, and so
/// on. A part of the page that a refresh replaces leaves the graph with it and doesn't refresh
/// any more. So the order of writes can save work: write first what decides which part of the
/// page stays.
///
/// For example, leaving a page and forgetting the data it showed: change the address first.
/// The router's render then replaces the old page before the old page reacts to the forgotten
/// data - drawing its loading state and fetching the data once more, for nothing.
///
/// ```rust,no_run
/// use vertigo::{LazyCache, RequestBuilder, get_driver, store, transaction};
///
/// #[store(all = all_post_lists)]
/// fn post_list(page: &u32) -> LazyCache<Vec<String>> {
///     RequestBuilder::get(format!("/api/posts?page={page}"))
///         .lazy_cache(|status, body| (status == 200).then(|| body.into()))
/// }
///
/// fn after_post_deleted(next: &str) {
///     transaction(|_| {
///         get_driver().history_replace(next);
///         for list in all_post_lists() {
///             list.forget();
///         }
///     });
/// }
/// ```
#[inline(always)]
pub fn transaction<R, F: FnOnce(&Context) -> R>(f: F) -> R {
    transaction_graph().transaction(f)
}

/// The graph [`transaction`] runs on. Through the driver, which on its first use subscribes the
/// DOM to every transaction - in a function of its own, not in every caller.
#[inline(never)]
fn transaction_graph() -> Graph {
    get_driver();
    crate::reactive::default_graph()
}

/// The public path of a file of the build, which `include_static!` expands to.
///
/// Out of line, so that each file adds a call and its path, and not the way to the driver.
#[doc(hidden)]
#[inline(never)]
pub fn static_path(path: &'static str) -> String {
    get_driver().public_build_path(path)
}

/// Set of functions to communicate with the browser.
pub struct Driver {
    spawn_executor: Rc<Executable>,
    _subscribe: DropResource,
    subscription: ValueMut<Option<DomNode>>,
}

impl Driver {
    pub(crate) fn set_root(&self, root_view: DomNode) {
        self.subscription.set(Some(root_view));
    }

    /// Hands the mounted tree back, so it can be dropped deliberately.
    ///
    /// In the browser the app owns its tree until the tab closes, so nothing calls this. On
    /// the host it matters: `Driver` lives in a thread-local, and dropping a `DomNode` emits
    /// removal commands through *another* thread-local. Left to run at thread teardown those
    /// two race on destruction order, and reaching an already-dropped store aborts the
    /// process. Tests that mount call this before they finish.
    #[cfg(test)]
    pub(crate) fn take_root(&self) -> Option<DomNode> {
        self.subscription.change(|root| root.take())
    }

    /// Gets a cookie by name
    ///
    /// While the server renders the page, only the cookies it passes to the render are read, the
    /// others as empty: name the ones the page depends on with `MountConfigBuilder::ssr_cookie`
    /// of vertigo-cli, or `--ssr-cookie`, or the page changes when the app takes it over. The
    /// server warns in its log of a read of one the request has.
    pub fn cookie_get(&self, cname: &str) -> String {
        api_browser_command().cookie_get(cname.into())
    }

    /// Gets a JsJson cookie by name, which the server renders the page by as by
    /// [`Driver::cookie_get`]
    pub fn cookie_get_json(&self, cname: &str) -> JsJson {
        api_browser_command().cookie_json_get(cname.into())
    }

    /// Sets a cookie under provided name
    pub fn cookie_set(&self, cname: &str, cvalue: &str, expires_in: u64) {
        api_browser_command().cookie_set(cname.into(), cvalue.into(), expires_in);
    }

    /// Sets a cookie under provided name
    pub fn cookie_set_json(&self, cname: &str, cvalue: JsJson, expires_in: u64) {
        api_browser_command().cookie_json_set(cname.into(), cvalue, expires_in);
    }

    /// The value kept under `name` in the browser's `localStorage`, for the page's origin and
    /// across visits, or `None` if nothing is.
    ///
    /// Unlike a cookie it isn't sent to the server, and it holds megabytes, not 4 KB. So the
    /// server has none of it: while it renders the page, this is always `None`, and a page that
    /// shows what was kept reads it after the browser took the page over, f. ex. in
    /// [`Driver::on_animation_frame`] or an event, or the browser's first render differs from
    /// the server's. Off the browser, as in an app's tests on the host, the storage is a map of
    /// the thread, so a test reads back what it stored.
    ///
    /// Nothing tells the page when another of its tabs changes the value: this reads it as it is
    /// now, so a page open in two tabs reads it again rather than keeping what it read once.
    ///
    /// ```rust
    /// use vertigo::get_driver;
    ///
    /// let driver = get_driver();
    /// driver.local_storage_set("theme", "dark");
    /// assert_eq!(driver.local_storage_get("theme"), Some("dark".to_string()));
    ///
    /// driver.local_storage_remove("theme");
    /// assert_eq!(driver.local_storage_get("theme"), None);
    /// ```
    pub fn local_storage_get(&self, name: &str) -> Option<String> {
        api_browser_command().local_storage_get(name.into())
    }

    /// Keeps `value` under `name` in the browser's `localStorage`, for the next visits too,
    /// replacing what was there. A browser that has no room left, or keeps nothing for the
    /// page (f. ex. with its storage blocked), keeps nothing and tells why in the console.
    /// See [`Driver::local_storage_get`].
    ///
    /// ```rust
    /// use vertigo::get_driver;
    ///
    /// get_driver().local_storage_set("theme", "dark");
    /// get_driver().local_storage_set("theme", "light");
    /// assert_eq!(get_driver().local_storage_get("theme").as_deref(), Some("light"));
    /// ```
    pub fn local_storage_set(&self, name: &str, value: &str) {
        api_browser_command().local_storage_set(name.into(), value.into());
    }

    /// Forgets what the browser's `localStorage` keeps under `name`, if anything. See
    /// [`Driver::local_storage_get`].
    ///
    /// ```rust
    /// use vertigo::get_driver;
    ///
    /// get_driver().local_storage_set("draft", "Dear");
    /// get_driver().local_storage_remove("draft");
    /// get_driver().local_storage_remove("draft");
    /// assert_eq!(get_driver().local_storage_get("draft"), None);
    /// ```
    pub fn local_storage_remove(&self, name: &str) {
        api_browser_command().local_storage_remove(name.into());
    }

    /// Go back in client's (browser's) history
    pub fn history_back(&self) {
        api_browser_command().history_back();
    }

    /// Go to `new_url` with a new entry in client's (browser's) history, as a followed link does.
    /// A history [Router](crate::router::Router) gets it as its route, fragment included.
    ///
    /// With a fragment (`/post#comment-5`) the page scrolls to the element it names once it is
    /// on the page - after the render this change brings about, or later with the page's data.
    /// Without one the page stays where it is.
    pub fn history_push(&self, new_url: &str) {
        api_location().push_location(LocationTarget::History, LocationSetMode::Push, new_url);
    }

    /// Replace current location, without a new entry in client's (browser's) history. Scrolls
    /// to the fragment the same way as [Driver::history_push].
    pub fn history_replace(&self, new_url: &str) {
        api_location().push_location(LocationTarget::History, LocationSetMode::Replace, new_url);
    }

    /// Make `func` fire every `time` seconds.
    #[must_use]
    pub fn set_interval(&self, time: u32, func: impl Fn() + 'static) -> DropResource {
        api_timers().interval(time, func)
    }

    /// Make `func` fire before every frame the browser draws (`requestAnimationFrame`), until
    /// the returned [DropResource] is dropped. It gets the time of the frame in milliseconds,
    /// the same for every callback of the frame, so the time between two frames tells how far
    /// to move an animation. The time is on the page's `performance.now()` clock, which starts
    /// when the page loads, so it can't be compared with [Driver::now].
    ///
    /// All the callbacks of a frame run in one transaction, so whatever they change reaches the
    /// DOM in one batch, in time for the frame. The browser draws about as often as the screen
    /// refreshes, and not at all in a background tab or during SSR.
    ///
    /// ```rust
    /// use vertigo::{Value, dom, get_driver};
    ///
    /// // Seconds since the clock appeared, for as long as it's on the page.
    /// let seconds = Value::with_connect(0, |seconds| {
    ///     let seconds = seconds.clone();
    ///     let start = std::cell::Cell::new(None);
    ///
    ///     get_driver().on_animation_frame(move |time| {
    ///         let first = start.get().unwrap_or(time);
    ///         start.set(Some(first));
    ///         // The page only changes when a whole second has gone.
    ///         seconds.set(((time - first) / 1000.0) as u32);
    ///     })
    /// });
    ///
    /// dom! {
    ///     <p>{seconds}</p>
    /// };
    /// ```
    #[doc(alias = "requestAnimationFrame")]
    #[doc(alias = "request_animation_frame")]
    #[must_use]
    pub fn on_animation_frame(&self, func: impl Fn(f64) + 'static) -> DropResource {
        api_animation_frame().on_frame(func)
    }

    /// Makes `func` fire once before the next frame the browser draws, each time the returned
    /// [FrameRequest] asks for it: asked for more than once between two frames, it still fires
    /// once. It gets the time of the frame, as [Driver::on_animation_frame] does, and runs in the
    /// same transaction as the callbacks of that. Nothing runs until it's asked for, nor after
    /// the last clone of the [FrameRequest] is dropped.
    ///
    /// For a picture drawn anew only when something changes, f. ex. with
    /// [`WebGl`](crate::webgl::WebGl): each change asks for the frame, so changes coming
    /// together are drawn once, in time for the frame. A picture moving all the time takes
    /// [Driver::on_animation_frame].
    ///
    /// ```rust
    /// use std::{cell::Cell, rc::Rc};
    /// use vertigo::{Value, dom_element, get_driver};
    /// use vertigo::webgl::{ClearBuffers, WebGl};
    ///
    /// let canvas = dom_element! { <canvas /> };
    /// let gl = WebGl::new(&canvas.get_ref());
    /// let shade = Value::new(0.5_f32);
    /// let last = Rc::new(Cell::new(0.0_f32));
    ///
    /// // Drawn once in a frame at most, however often the shade changes in it.
    /// let redraw = get_driver().on_requested_frame({
    ///     let last = last.clone();
    ///     move |_time| {
    ///         gl.clear_color(last.get(), last.get(), last.get(), 1.0);
    ///         gl.clear(ClearBuffers::COLOR);
    ///     }
    /// });
    /// canvas.append_drop_resource(shade.to_computed().subscribe({
    ///     let redraw = redraw.clone();
    ///     move |shade| {
    ///         last.set(shade);
    ///         redraw.request();
    ///     }
    /// }));
    /// ```
    #[doc(alias = "requestAnimationFrame")]
    #[must_use]
    pub fn on_requested_frame(&self, func: impl Fn(f64) + 'static) -> FrameRequest {
        api_animation_frame().on_requested_frame(func)
    }

    /// Ends once the browser has drawn what the app changed so far. Long work in wasm blocks the
    /// page until it's done, so this comes before it, to show f. ex. "Processing…" first.
    ///
    /// The browser draws only a visible page: in a background tab this waits until the tab is
    /// shown, and during SSR it never ends.
    ///
    /// ```rust
    /// use vertigo::{Value, get_driver};
    ///
    /// // Pieces of long work, one at a time, with the page telling which one it's at.
    /// async fn process(pieces: Vec<Vec<u8>>, at: Value<Option<usize>>) {
    ///     for (number, piece) in pieces.iter().enumerate() {
    ///         at.set(Some(number + 1));
    ///         get_driver().next_paint().await;
    ///         heavy(piece);
    ///     }
    ///     at.set(None);
    /// }
    /// # fn heavy(_piece: &[u8]) {}
    /// ```
    #[doc(alias = "requestAnimationFrame")]
    #[must_use]
    pub fn next_paint(&self) -> FutureBox<()> {
        api_animation_frame().next_paint()
    }

    /// Loads the image at `url` in the background, so that a drawing asking for it later has it
    /// at once instead of being drawn without it first, see [`Drawing::draw_image`]. Each image
    /// loads once, whether a drawing or this asked for it first, and stays loaded until a drawing
    /// or a texture asks for it ([`WebGl::texture_image_url`],
    /// [`WebGpu::create_texture_from_url`]), then as long as [`Drawing::draw_image`] says. Nothing
    /// happens during SSR.
    ///
    /// ```rust
    /// use vertigo::get_driver;
    ///
    /// // The atlas the map is drawn with when zoomed in, loaded while the player looks around.
    /// get_driver().preload_image("/assets/atlas-large.webp");
    /// ```
    ///
    /// [`Drawing::draw_image`]: crate::Drawing::draw_image
    /// [`WebGl::texture_image_url`]: crate::webgl::WebGl::texture_image_url
    /// [`WebGpu::create_texture_from_url`]: crate::webgpu::WebGpu::create_texture_from_url
    pub fn preload_image(&self, url: impl Into<String>) {
        api_browser_command().image_preload(url.into());
    }

    /// Loads the image at `url` as [`Self::preload_image`] does, and tells what became of it once
    /// it is in, of its size, or failed to load: f. ex. a page keeps a map under "Loading…" until
    /// the images its drawings ask for are in, so that it isn't seen drawn without them first.
    /// An image loaded already is told of at once. Dropping the future doesn't stop the image
    /// loading. On the server, where nothing loads, it never ends.
    ///
    /// ```rust
    /// use vertigo::{Value, get_driver, webgl::ImageLoad};
    ///
    /// // Whether the atlas the map is drawn with is in, loaded or not.
    /// let ready = Value::new(false);
    /// get_driver().spawn({
    ///     let ready = ready.clone();
    ///     async move {
    ///         if let ImageLoad::Failed { url } = get_driver().load_image("/assets/atlas.webp").await {
    ///             vertigo::log::error!("{url} didn't load, the map is drawn without it");
    ///         }
    ///         ready.set(true);
    ///     }
    /// });
    /// ```
    #[must_use]
    pub fn load_image(&self, url: impl Into<String>) -> FutureBox<ImageLoad> {
        api_browser_command().image_load(url.into())
    }

    /// Lets go of the pointer locked to an element with
    /// [`DomElementRef::request_pointer_lock`](crate::DomElementRef::request_pointer_lock), f. ex.
    /// when a game opens its menu. Nothing happens when no element holds it.
    pub fn exit_pointer_lock(&self) {
        api_browser_command().pointer_lock(None);
    }

    /// Leaves the whole screen an element was shown on with
    /// [`DomElementRef::request_fullscreen`](crate::DomElementRef::request_fullscreen). Nothing
    /// happens when no element is on it.
    pub fn exit_fullscreen(&self) {
        api_browser_command().fullscreen(None);
    }

    /// Remembers the element with the focus now, and gives the focus back to it once the
    /// returned [DropResource] is dropped, if the focus got lost by then - f. ex. a dialog gives
    /// it back to the button that opened it. Otherwise the focus would go nowhere with the dialog
    /// taken off the page, and the keyboard would start again from the top of the page.
    ///
    /// The focus goes back once the browser is done with the event the drop came from, so after
    /// the element holding it is taken off the page, and after a Tab or a click moved the focus.
    /// It stays on an element that is still on the page, f. ex. a field clicked or tabbed to
    /// beside a popup that closed then, in its `on_blur` too. The page isn't scrolled to the
    /// element given the focus back, as with a `<dialog>` closed. Nothing happens when no element
    /// had the focus, or the one that had it is no longer on the page. Nothing is remembered off
    /// the browser, as during SSR.
    ///
    /// The element is the one with the focus when this is called, before the changes to the page
    /// made with the call. A dialog opened from a menu item, in the change that takes the menu
    /// off the page, remembers the item then, and the focus goes nowhere once it's closed.
    ///
    /// ```rust
    /// use vertigo::{Value, bind, dom, dom_element, get_driver};
    ///
    /// let open = Value::new(false);
    /// let show = bind!(open, |_| open.set(true));
    /// let dialog = open.to_computed().render_value_option(move |shown| {
    ///     shown.then(|| {
    ///         let close = bind!(open, |_| open.set(false));
    ///         let dialog = dom_element! {
    ///             <div role="dialog">
    ///                 <button on_click={close} autofocus="autofocus">"Close"</button>
    ///             </div>
    ///         };
    ///         // The focus goes back to "Settings" when the dialog goes
    ///         dialog.append_drop_resource(get_driver().remember_focus());
    ///         dialog.into()
    ///     })
    /// });
    ///
    /// dom! {
    ///     <div>
    ///         <button on_click={show}>"Settings"</button>
    ///         {dialog}
    ///     </div>
    /// };
    /// ```
    #[doc(alias = "activeElement")]
    #[must_use]
    pub fn remember_focus(&self) -> DropResource {
        api_browser_command().remember_focus()
    }

    /// Gets current value of monotonic clock.
    pub fn now(&self) -> Instant {
        Instant::now()
    }

    /// Gets current UTC timestamp
    pub fn utc_now(&self) -> InstantType {
        api_browser_command().get_date_now()
    }

    /// Gets browsers time zone offset in seconds
    ///
    /// Compatible with chrono's `FixedOffset::east_opt` method.
    pub fn timezone_offset(&self) -> i32 {
        api_browser_command().timezone_offset()
    }

    /// The languages the user prefers, the most preferred first, as language tags (`"pl-PL"`,
    /// `"pl"`, `"en"`): `navigator.languages` in the browser, and the `Accept-Language` header of
    /// the request while the server renders the page. Browsers send the header from the same
    /// list, so a page that picks its language from this renders the same on both sides.
    ///
    /// Empty when there's no telling, f. ex. a request without the header.
    ///
    /// ```rust
    /// use vertigo::get_driver;
    ///
    /// let polish = get_driver()
    ///     .languages()
    ///     .iter()
    ///     .any(|tag| tag.split('-').next() == Some("pl"));
    /// ```
    #[doc(alias = "navigator.languages")]
    #[doc(alias = "Accept-Language")]
    pub fn languages(&self) -> Vec<String> {
        api_browser_command().languages()
    }

    /// Create new [RequestBuilder] for GETs
    ///
    /// This is a more complex version of [fetch](struct.Driver.html#method.fetch)
    #[must_use]
    pub fn request_get(&self, url: impl Into<String>) -> RequestBuilder {
        RequestBuilder::get(url)
    }

    /// Create new RequestBuilder for POSTs (more complex version of [fetch](struct.Driver.html#method.fetch))
    #[must_use]
    pub fn request_post(&self, url: impl Into<String>) -> RequestBuilder {
        RequestBuilder::post(url)
    }

    /// Create new RequestBuilder for PATCHes
    #[must_use]
    pub fn request_patch(&self, url: impl Into<String>) -> RequestBuilder {
        RequestBuilder::patch(url)
    }

    /// Create new RequestBuilder for PUTs
    #[must_use]
    pub fn request_put(&self, url: impl Into<String>) -> RequestBuilder {
        RequestBuilder::put(url)
    }

    /// Create new RequestBuilder for DELETEs
    #[must_use]
    pub fn request_delete(&self, url: impl Into<String>) -> RequestBuilder {
        RequestBuilder::delete(url)
    }

    #[must_use]
    pub fn sleep(&self, time: u32) -> FutureBox<()> {
        let (sender, future) = FutureBox::new();

        api_timers().set_timeout_and_detach(time, move || {
            sender.publish(());
        });

        future
    }

    pub fn get_random(&self, min: u32, max: u32) -> u32 {
        api_browser_command().get_random(min, max)
    }

    pub fn get_random_from<K: Clone>(&self, list: &[K]) -> Option<K> {
        let len = list.len();

        if len < 1 {
            return None;
        }

        let max_index = len - 1;

        let index = self.get_random(0, max_index as u32);
        Some(list[index as usize].clone())
    }

    /// Initiate a websocket connection. Provided callback should handle a single [WebsocketMessage].
    ///
    /// The connection is kept up until the returned [DropResource] is dropped: after a close, or
    /// an attempt to connect that failed, the callback gets [WebsocketMessage::Close], and a new
    /// [WebsocketMessage::Connection] once it reconnects. The wait between attempts grows while
    /// they keep failing, see [WebsocketOptions]. The callback can call
    /// [WebsocketClose::stop_reconnecting](crate::WebsocketClose::stop_reconnecting) to give up.
    ///
    /// A page that goes into the browser's back/forward cache closes its websockets the same way
    /// and connects them again when the user comes back to it.
    #[must_use]
    pub fn websocket<F: Fn(WebsocketMessage) + 'static>(
        &self,
        host: impl Into<String>,
        callback: F,
    ) -> DropResource {
        self.websocket_with_options(host, WebsocketOptions::default(), callback)
    }

    /// [Driver::websocket] with its own timeout and waits between attempts.
    #[must_use]
    pub fn websocket_with_options<F: Fn(WebsocketMessage) + 'static>(
        &self,
        host: impl Into<String>,
        options: WebsocketOptions,
        callback: F,
    ) -> DropResource {
        api_websocket().websocket(host, options, callback)
    }

    /// Spawn a future - thus allowing to fire async functions in, for example, event handler. Handy when fetching resources from internet.
    pub fn spawn(&self, future: impl Future<Output = ()> + 'static) {
        let future = Box::pin(future);
        let spawn_executor = self.spawn_executor.clone();
        spawn_executor(future);
    }

    /// Fire provided function in a way that all reactive updates made by this function
    /// run once, as if the changes were done all at once. They spread in the order of the
    /// writes - see [`transaction`](crate::transaction).
    #[inline(always)]
    pub fn transaction<R, F: FnOnce(&Context) -> R>(&self, func: F) -> R {
        crate::reactive::transaction(func)
    }

    /// Allows to access different objects in the browser (See [js!](crate::js) macro for convenient use).
    pub fn dom_access(&self) -> DomAccess {
        DomAccess::default()
    }

    /// Function added for diagnostic purposes. It allows you to check whether a block with a transaction is missing somewhere.
    pub fn on_after_transaction(&self, callback: impl Fn() + 'static) -> DropResource {
        crate::reactive::on_after_transaction(callback)
    }

    /// Return true if the code is executed client-side (in the browser).
    ///
    /// ```rust
    /// use vertigo::{dom, get_driver};
    ///
    /// let component = if get_driver().is_browser() {
    ///     dom! { <div>"My dynamic component"</div> }
    /// } else {
    ///     dom! { <div>"Loading... (if not loaded check if JavaScript is enabled)"</div> }
    /// };
    /// ```
    pub fn is_browser(&self) -> bool {
        api_browser_command().is_browser()
    }

    pub fn is_server(&self) -> bool {
        !self.is_browser()
    }

    /// Get any env variable set upon starting vertigo server.
    pub fn env(&self, name: impl Into<String>) -> Option<String> {
        let name = name.into();
        api_browser_command().get_env(name)
    }

    /// Get public path to build directory where the browser can access WASM and other build files.
    ///
    /// The server passes the path in env during SSR as well as to the browser, so the path is
    /// the same on both sides - also where it gets encoded, e.g. into a query string.
    pub fn public_build_path(&self, path: impl Into<String>) -> String {
        let path = path.into();
        match self.env(VERTIGO_PUBLIC_PATH_ENV) {
            Some(public_path) => path.replace(VERTIGO_PUBLIC_BUILD_PATH_PLACEHOLDER, &public_path),
            // A server that doesn't pass it replaces the placeholder in the finished HTML
            None if !self.is_browser() => path,
            // Fallback to default dest_dir
            None => path.replace(VERTIGO_PUBLIC_BUILD_PATH_PLACEHOLDER, "/build"),
        }
    }

    /// Convert relative route to public path (with mount point attached)
    ///
    /// The server passes the mount point in env during SSR as well as to the browser, so the
    /// route is the same on both sides - also where it gets encoded, e.g. as the page to return
    /// to after logging in (`/login?back=%2Fpanel%2F`).
    pub fn route_to_public(&self, path: impl Into<String>) -> String {
        let path = path.into();
        match self.env(VERTIGO_MOUNT_POINT_ENV) {
            Some(mount_point) if mount_point != "/" => [mount_point, path].concat(),
            Some(_) => path,
            // A server that doesn't pass it replaces this placeholder in the finished HTML
            None if !self.is_browser() => [VERTIGO_MOUNT_POINT_PLACEHOLDER, &path].concat(),
            None => path,
        }
    }

    /// Convert path in the url to relative route in the app.
    pub fn route_from_public(&self, path: impl Into<String>) -> String {
        let path: String = path.into();

        if api_browser_command().is_browser() {
            // In the browser use env variable attached during SSR
            let mount_point = api_browser_command()
                .get_env(VERTIGO_MOUNT_POINT_ENV)
                .unwrap_or_else(|| "/".to_string());
            if mount_point != "/" {
                path.trim_start_matches(&mount_point).to_string()
            } else {
                path
            }
        } else {
            // On the server no need to do anything
            path
        }
    }

    /// Register handler that intercepts defined urls and generates plaintext responses during SSR.
    ///
    /// Should return `None` in the handler if regular HTML should be generated by the App.
    ///
    /// ```rust
    /// use vertigo::get_driver;
    ///
    /// get_driver().plains(|url| {
    ///    if url == "/robots.txt" {
    ///       Some("User-Agent: *\nDisallow: /search".to_string())
    ///    } else {
    ///       None
    ///    }
    /// });
    /// ```
    pub fn plains(&self, callback: impl Fn(&str) -> Option<String> + 'static) {
        api_server_handler().plains(callback);
    }

    /// Allow to set custom HTTP status code during SSR
    ///
    /// ```rust
    /// use vertigo::get_driver;
    ///
    /// get_driver().set_status(404)
    /// ```
    pub fn set_status(&self, status: u16) {
        if self.is_server() {
            api_browser_command().set_status(status);
        }
    }

    /// Adds this CSS to manager producing a class name, which is returned
    ///
    /// There shouldn't be need to use it manually. It's used by `css!` macro.
    pub fn class_name_for(&self, css: &Css) -> String {
        get_css_manager().get_class_name(css)
    }

    /// Register css bundle
    ///
    /// There shouldn't be need to use it manually. It's used by `main!` macro.
    pub fn register_bundle(&self, bundle: impl Into<String>) {
        get_css_manager().register_bundle(bundle.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::external_api::safe_wrappers::test_env;

    fn set_env(name: &str, value: &str) {
        test_env().insert(name.into(), value.into());
    }

    #[test]
    fn public_paths_are_built_from_env_during_ssr_too() {
        let driver = get_driver();
        let style = format!("{VERTIGO_PUBLIC_BUILD_PATH_PLACEHOLDER}/style.css");

        // An older server passes neither, and replaces the placeholders in the finished HTML
        assert_eq!(
            driver.route_to_public("/users/"),
            format!("{VERTIGO_MOUNT_POINT_PLACEHOLDER}/users/")
        );
        assert_eq!(driver.public_build_path(style.clone()), style);

        set_env(VERTIGO_MOUNT_POINT_ENV, "/panel");
        set_env(VERTIGO_PUBLIC_PATH_ENV, "/panel/build");
        assert_eq!(driver.route_to_public("/users/"), "/panel/users/");
        assert_eq!(driver.public_build_path(style), "/panel/build/style.css");

        set_env(VERTIGO_MOUNT_POINT_ENV, "/");
        assert_eq!(driver.route_to_public("/users/"), "/users/");
    }
}
