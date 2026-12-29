#![doc = include_str!("../README.md")]

//!
//! # Short-links to most commonly used things
//!
//! * DOM creation
//!   * [main] - Wraps function to be vertigo entry-point
//!   * [dom!] - Builds [DomNode] using RSX/rstml (HTML-like) syntax
//!   * [css!] - Builds [Css] using CSS-like syntax
//!   * [tw!] - Wraps tailwind class names
//!   * [component] - Wraps function to be used as component in RSX
//! * Data storing
//!   * [Value] - Read-write reactive value
//!   * [Computed] - Read-only (computed) reactive value
//!   * [keyed_computed_list] - Stable per-key [`Computed`]s from a reactive list
//!   * [LazyCache] - Lazy cache for fetched resources
//!   * [LazyListCache] - Lazy cache for fetched lists (optimized for CRUD operations)
//!   * [WsCollection] - Reactive collection driven by a server subscription over a WebSocket
//!   * [store] - Wraps function to be used as a store (singleton) generator
//! * Others
//!   * [bind!] - Auto-clones variables before use
//!   * [get_driver] - Access to browser facilities
//!   * [router::Router] - Hash or history routing
//!
//! # Guides
//!
//! * [guides::for_agents] - rules for coding agents (and humans in a hurry) writing an app with vertigo
//! * [guides::reactive_graph] - how `Value`, `Computed` and `subscribe` are wired together
//! * [guides::collection_key_and_list_renderers] - `CollectionKey` and the memoized list renderers
//! * [guides::lazy_list_cache] - `LazyListCache`: optimistic, per-item reactive list cache
//! * [guides::websocket_collection] - `WsCollection`: server-pushed reactive collections over a WebSocket

#![deny(rust_2018_idioms)]
#![cfg_attr(test, allow(clippy::panic_in_result_fn))]

pub mod audio;
mod auto_map;
mod canvas;
mod css;
pub mod dev;
mod dom;
mod dom_macro;
mod driver_module;
mod exports;
pub mod external_api;
mod fast_hash;
mod fetch;
mod future_box;
pub mod html_entities;
pub mod image;
mod instant;
mod keyed_computed_list;
pub mod reactive;
#[cfg(test)]
mod reactive_old;
pub mod render;
pub mod router;
mod struct_mut;
#[cfg(test)]
mod tests;
pub mod webgl;
pub mod webgpu;
mod websocket;
mod websocket_collection;

/// Long-form guides rendered as their own documentation pages.
///
/// These modules carry no code; each one embeds a markdown guide from the `docs/`
/// directory so it gets its own rustdoc page instead of being inlined into the
/// crate root.
pub mod guides {
    #[doc = include_str!("../docs/agents.md")]
    pub mod for_agents {}

    #[doc = include_str!("../docs/reactive-graph.md")]
    pub mod reactive_graph {}

    #[doc = include_str!("../docs/collection-key-and-list-renderers.md")]
    pub mod collection_key_and_list_renderers {}

    #[doc = include_str!("../docs/lazy-list-cache.md")]
    pub mod lazy_list_cache {}

    #[doc = include_str!("../docs/websocket-collection.md")]
    pub mod websocket_collection {}
}

// Exports from vertigo

pub use auto_map::AutoMap;
pub use canvas::{
    Composite, Drawing, FillRule, ImageSmoothing, LineCap, LineJoin, Path2D, Rect, TextAlign,
    TextBaseline, ViewBox,
};
pub use css::{
    css_structs::{Css, CssGroup},
    tailwind_class::TwClass,
};
pub use dom::{
    attr_value::{AttrText, AttrValue, CssAttrValue, IntoAttrValue},
    dom_comment::{DomComment, MarkerContent},
    dom_display::DomDisplay,
    dom_element::DomElement,
    dom_element_ref::DomElementRef,
    dom_id::DomId,
    dom_node::DomNode,
    dom_text::DomText,
    events::{
        ClickEvent, ClickPosition, DropFileEvent, DropFileItem, IntersectionEvent, KeyDownEvent,
        KeyboardEvent, MediaEvent, MediaEventKind, MessageEvent, PointerEvent, PointerType,
        ResizeEvent, ScrollEvent, WheelDeltaMode, WheelEvent,
    },
};
pub use dom_macro::{AttrGroup, AttrGroupBinding, AttrGroupValue, EmbedDom};
pub use driver_module::{
    api::FrameRequest,
    driver::{Driver, FetchMethod, FetchResult, get_driver, static_path, transaction},
    js_value::{
        JsJson, JsJsonContext, JsJsonDeserialize, JsJsonNumber, JsJsonSerialize, JsObject,
        from_json, object_insert, read_variant, to_json,
    },
};
pub use exports::start_app;
pub use fetch::{
    form_body::{BrowserFile, FormBody, UploadProgress},
    lazy_cache::{self, LazyCache},
    lazy_list_cache::LazyListCache,
    request_builder::{RequestBody, RequestBuilder, RequestResponse, ResponseBody},
    resource::Resource,
};
pub use instant::{Instant, InstantType};
pub use keyed_computed_list::{KeyedListItem, keyed_computed_list};
pub use reactive::{ByRc, Computed, Context, DropResource, GraphId, Reactive, ToComputed, Value};
pub use render::RenderValue;
pub use render::collection::CollectionKey;
pub use websocket::{WebsocketClose, WebsocketConnection, WebsocketMessage, WebsocketOptions};
pub use websocket_collection::{
    AuthTokenProvider, CollectionWhereValue, IntoCollectionWhereValue, MergeFn, WsCollection,
    WsMessageKind, WsQuery, WsServerMessageFrom, WsSocket,
};

// Commonly used things
pub mod prelude {
    pub use crate::{Computed, Css, DomNode, ToComputed, Value, bind, component, css, dom};
}

/// Allows to create `Computed<(T1, T2, ...)>` out of `Value<T1>`, `Value<T2>`, ...
///
/// # Examples
///
/// ```
/// use vertigo::{Value, computed_tuple};
///
/// let value1 = Value::new(true);
/// let value2 = Value::new(5);
/// let value3 = Value::new("Hello tuple!".to_string());
///
/// let my_tuple = computed_tuple!(value1, value2, value3);
///
/// vertigo::transaction(|ctx| {
///    assert!(my_tuple.get(ctx).0);
///    assert_eq!(my_tuple.get(ctx).1, 5);
///    assert_eq!(&my_tuple.get(ctx).2, "Hello tuple!");
/// });
/// ```
///
/// ```
/// use vertigo::{Value, computed_tuple};
///
/// let values = (Value::new(true), Value::new(5));
/// let value3 = Value::new("Hello tuple!".to_string());
///
/// let my_tuple = computed_tuple!(a => values.0, b => values.1, c => value3);
///
/// vertigo::transaction(|ctx| {
///    assert!(my_tuple.get(ctx).0);
///    assert_eq!(my_tuple.get(ctx).1, 5);
///    assert_eq!(&my_tuple.get(ctx).2, "Hello tuple!");
/// });
/// ```
#[macro_export]
macro_rules! computed_tuple {
    ($($arg: tt),*) => {{
        let ($($arg),*) = ($($arg.clone()),*);
        $crate::Computed::from(move |ctx| {
            ($($arg.get(ctx)),*)
        })
    }};

    ($($name: ident => $arg: expr),*) => {{
        let ($($name),*) = ($(($arg).clone()),*);
        $crate::Computed::from(move |ctx| {
            ($($name.get(ctx)),*)
        })
    }};
}

// Re-export log module which can be used in vertigo plugins
pub use log;

/// Spawn a future - thus allowing to fire async functions in, for example, event handler. Handy when fetching resources from internet.
pub fn spawn(future: impl Future<Output = ()> + 'static) {
    get_driver().spawn(future)
}

// Re-export self for tests and macros used in vertigo crate
extern crate self as vertigo;

// Below re-exports from vertigo_macro

/// Allows to include a static file
///
/// This will place the file along with the rest of generated files. The macro returns a public path to the file with it's hash in name.
pub use vertigo_macro::include_static;

/// Allows to trace tailwind class names.
///
/// To use tailwind class name outside of literal tw attribute value, wrap it with `tw!` macro, so it gets traced by tailwind bundler.
///
/// Note that use of tailwind automatically adds tailwind base css sheet which zeroes various default rules.
///
/// Classes used in the app crate after [main] (also in its body) don't get bundled - see its docs.
///
/// ```rust
/// use vertigo::{dom, tw};
///
/// let my_class = tw!("flex");
///
/// dom! {
///     <div tw={my_class}>
///         <p>"One"</p>
///         <p>"Two"</p>
///     </div>
/// };
/// ```
pub use vertigo_macro::tw;

/// Allows to conveniently clone values into closure.
///
/// ```rust
/// use vertigo::{bind, dom, Value};
///
/// let count = Value::new(0);
///
/// let increment = bind!(count, |_| {
///     count.change(|value| {
///         *value += 1;
///     });
/// });
///
/// dom! {
///     <div>
///         <p>"Counter: " { count }</p>
///         <button on_click={increment}>"+"</button>
///     </div>
/// };
/// ```
///
/// Binding complex names results in last part being accessible inside:
///
/// ```rust
/// use vertigo::bind;
///
/// struct Point {
///     pub x: i32,
///     pub y: i32,
/// }
///
/// let point = Point { x: 1, y: 2 };
///
/// let callback = bind!(point.x, point.y, || {
///     println!("Point: ({x}, {y})");
/// });
/// ```
pub use vertigo_macro::bind;

/// Allows to create an event handler based on provided arguments which is wrapped in Rc
pub use vertigo_macro::bind_rc;

/// Allows to create an event handler based on provided arguments which launches an asynchronous action
pub use vertigo_macro::bind_spawn;

/// Macro for creating `JsJson` from structures and structures from `JsJson`.
///
/// Used for fetching and sending objects over the network.
///
/// Enums representation is compatible with serde's "external tagging" which is the default.
///
/// # Options
///
/// ## Container Options
///
/// * `rename_all = "..."`: Rename all fields according to the given case convention.
///   Supported values: `PascalCase`, `camelCase`, `snake_case`, `kebab-case`, `SHOUTY_SNAKE_CASE`, `UPPERCASE`, `lowercase`.
///
/// ## Field Options
///
/// * `default`: Default value for the field if it is missing in the JSON.
///   If no value is provided, `Default::default()` is used.
/// * `rename = "..."`: Rename the field to the given string.
/// * `stringify`: Serialize the field using `Display` and deserialize using `FromStr`. Useful for foreign structs.
///
/// # Example
///
/// ```rust
/// use vertigo::AutoJsJson;
///
/// #[derive(AutoJsJson)]
/// #[js_json(rename_all = "camelCase")]
/// pub struct Post {
///     pub id: i64,
///     pub name: String,
///     #[js_json(default)]
///     pub visible: bool,
///     #[js_json(stringify)]
///     pub status: Status,
/// }
///
/// #[derive(Clone)]
/// pub enum Status {
///     Active,
///     Inactive,
/// }
///
/// impl std::fmt::Display for Status {
///     fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
///         match self {
///             Status::Active => write!(f, "active"),
///             Status::Inactive => write!(f, "inactive"),
///         }
///     }
/// }
///
/// impl std::str::FromStr for Status {
///     type Err = String;
///
///     fn from_str(s: &str) -> Result<Self, Self::Err> {
///         match s {
///             "active" => Ok(Status::Active),
///             "inactive" => Ok(Status::Inactive),
///             _ => Err("Invalid status".to_string()),
///         }
///     }
/// }
///
/// let post = Post {
///     id: 1,
///     name: "Hello".to_string(),
///     visible: true,
///     status: Status::Active,
/// };
///
/// let js_json = vertigo::to_json(post);
///
/// let post2 = vertigo::from_json::<Post>(js_json);
/// ```
///
/// # Creating newtypes for foreign types
///
/// Option `stringify` can be used for newtypes to serialize them using `Display` and deserialize using `FromStr`.
///
/// ```rust
/// use vertigo::AutoJsJson;
///
/// // Let's say we have a type that implements `Display` and `FromStr`
/// // but doesn't support JsJson serialization
/// struct ForeignType(i64);
///
/// # impl std::fmt::Display for ForeignType {
/// #     fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
/// #         write!(f, "{}", self.0)
/// #     }
/// # }
/// # impl std::str::FromStr for ForeignType {
/// #     type Err = String;
/// #
/// #     fn from_str(s: &str) -> Result<Self, Self::Err> {
/// #         Ok(ForeignType(s.parse().map_err(|_| "Invalid value".to_string())?))
/// #     }
/// # }
///
/// // We can use `stringify` option to serialize it
/// // using `Display` and deserialize using `FromStr`
/// #[derive(AutoJsJson)]
/// struct MyType(#[js_json(stringify)] ForeignType);
pub use vertigo_macro::AutoJsJson;

/// Macro which transforms a provided function into a component that can be used in [dom!] macro
///
/// ```rust
/// use vertigo::prelude::*;
///
/// #[component]
/// pub fn Header(name: Value<String>) {
///     dom! {
///         <div>"Hello" {name}</div>
///     }
/// }
///
/// let name = Value::new("world".to_string());
///
/// dom! {
///     <div>
///        <Header name={name} />
///     </div>
/// };
/// ```
///
/// ```rust
/// use vertigo::{bind, component, dom, AttrGroup, Value};
///
/// #[component]
/// pub fn Input<'a>(label: &'a str, value: Value<String>, input: AttrGroup) {
///     let on_input = bind!(value, |new_value: String| {
///         value.set(new_value);
///     });
///
///     dom! {
///         <div>
///             {label}
///             <input {value} {on_input} {..input} />
///         </div>
///     }
/// }
///
/// let value = Value::new("world".to_string());
///
/// dom! {
///     <div>
///        <Input label="Hello" {value} input:name="hello_value" />
///     </div>
/// };
/// ```
///
/// Note: [AttrGroup] allows to dynamically pass arguments to some child node.
///
/// ## Default props
///
/// A param can declare a default, `#[default = <constant expression>]`. Where the compiler has
/// default field values ([rust-lang/rust#132162](https://github.com/rust-lang/rust/issues/132162)),
/// `{..}` in the tag fills the props left out with their defaults. For now that's nightly, with
/// `#![feature(default_field_values)]` in each crate using `{..}` - the crate declaring the
/// component doesn't need it.
///
/// ```rust,ignore
/// #![feature(default_field_values)]
///
/// use vertigo::{component, dom};
///
/// #[component]
/// pub fn Chart(title: String, #[default = 0.0] padding: f64, #[default = true] legend: bool) {
///     dom! { <div>{title}</div> }
/// }
///
/// dom! { <Chart title="Sales" {..} /> };
/// ```
///
/// Other compilers ignore the defaults, so there every prop has to be given, as before. Mind that
/// `prop={}` gives `Default::default()`, not the declared default. Defaults are constants, so
/// `String::new()` works but `"text".to_string()` doesn't.
pub use vertigo_macro::component;

/// Macro that allows to evaluate pseudo-JavaScript expressions.
///
/// Example 1:
///
/// ```rust
/// use vertigo::js;
///
/// let referrer = js!{ document.referrer };
/// ```
///
/// Example 2:
///
/// ```rust
/// # use vertigo::js;
/// let max_y = js!{ window.scrollMaxY };
/// js! { window.scrollTo(0, max_y) };
/// ```
///
/// Can be used with [DomElementRef]:
///
/// ```rust
/// use vertigo::{js, dom_element};
///
/// let node = dom_element! { <input /> };
/// let node_ref = node.get_ref();
/// js! { #node_ref.focus() };
/// ```
///
/// Passing an object as an argument is a little more complicated, but possible:
///
/// ```rust
/// # use vertigo::js;
/// js! {
///     window.scrollTo(
///         vec![
///             ("top", 100000.into()),
///             ("behavior", "smooth".into()),
///         ]
///     )
/// };
/// ```
#[macro_export]
macro_rules! js {
    // Convert `#ref_node.anything` into `#[ref_node] anything` which can be handled by js_inner macro.
    ( #$ident:ident.$expr:expr ) => {
        $crate::js_inner! { #[$ident] $expr }
    };
    // Otherwise be transparent.
    ( $expr:expr ) => {
        $crate::js_inner! { $expr }
    };
}

/// Used internally by [js!] macro.
pub use vertigo_macro::js_inner;

/// Marco that marks an entry point of the app
///
/// Note: Html, head and body tags are required by vertigo to properly take over the DOM
///
/// Note 2: When using external tailwind, make sure the source `tailwind.css` file is in the same directory as usage of this macro.
///
/// Note 3: Tailwind classes get bundled when this macro expands, so out of the app crate it sees
/// only those preceding it in the source - including modules declared before it. Classes used
/// in its own body, in items after it, or in modules declared after it are silently left out of
/// the bundle (dependencies are fine). Keep this function at the end of the crate root and move
/// `tw` usages out of its body, e.g. into a component.
///
/// ```rust
/// use vertigo::prelude::*;
///
/// #[vertigo::main]
/// fn app() -> DomNode {
///     dom! {
///         <html>
///             <head/>
///             <body>
///                 <div>"Hello world"</div>
///             </body>
///         </html>
///     }
/// }
/// ```
pub use vertigo_macro::main;

/// Allows to create [DomNode] using RSX/rstml (HTML-like) syntax.
///
/// Simple DOM with a param embedded:
///
/// ```rust
/// use vertigo::dom;
///
/// let value = "world";
///
/// dom! {
///     <div>
///         <h3>"Hello " {value} "!"</h3>
///         <p>"Good morning!"</p>
///     </div>
/// };
/// ```
///
/// Mapping and embedding an `Option`:
///
/// ```rust
/// use vertigo::dom;
///
/// let name = "John";
/// let occupation = Some("Lumberjack");
///
/// dom! {
///     <div>
///         <h3>"Hello " {name} "!"</h3>
///         {..occupation.map(|occupation| dom! { <p>"Occupation: " {occupation}</p> })}
///     </div>
/// };
/// ```
///
/// Note the spread operator which utilizes the fact that `Option` is iterable in Rust.
///
/// SVG and MathML go in as they do in HTML. An element belongs to what its parent does, so the
/// link and its title here are the ones of SVG:
///
/// ```rust
/// use vertigo::dom;
///
/// dom! {
///     <svg width="24" height="24">
///         <a href="/">
///             <title>"Home"</title>
///             <path d="M3 11 L12 3 L21 11 V21 H3 Z" />
///         </a>
///     </svg>
/// };
/// ```
///
/// Only a part of an SVG created in one event and put into its `<svg>` in a later one has no
/// parent to tell yet. If it is one of the elements HTML has too, write it with `svg:` there:
/// `<svg:a>`, `<svg:title>`, `<svg:style>`, `<svg:script>`.
pub use vertigo_macro::dom;

/// Allows to create [DomElement] using HTML tags.
///
/// Unlike [DomNode] generated by the [dom!] macro, it can't generate multiple nodes at top level,
/// but allows to mangle with the outcome a little more, for example using [DomElement::add_child].
pub use vertigo_macro::dom_element;

/// Version of [dom!] macro that additionally emits compiler warning with generated code.
pub use vertigo_macro::dom_debug;

/// Allows to create [Css] styles for usage in [dom!] macro.
///
/// ```rust
/// use vertigo::{css, dom};
///
/// let green_on_red = css! {"
///     color: green;
///     background-color: red;
/// "};
///
/// dom! {
///    <div css={green_on_red}>"Tomato stem"</div>
/// };
/// ```
///
/// ```rust
/// use vertigo::{css, Css, dom};
///
/// fn css_menu_item(active: bool) -> Css {
///     let bg_color = if active { "lightblue" } else { "lightgreen" };
///
///     css! {"
///         cursor: pointer;
///         background-color: {bg_color};
///
///         :hover {
///             text-decoration: underline;
///         }
///     "}
/// }
///
/// dom! {
///     <a css={css_menu_item(true)}>"Active item"</a>
///     <a css={css_menu_item(false)}>"Inactive item"</a>
/// };
/// ```
///
/// A value goes in as it is. If a bracket, a quote or a comment in it has no pair, its declaration
/// is left out, and the log has an error. Any other CSS gets through, also one that styles the rest
/// of the page, so check a value that comes from a visitor.
///
/// See [tooltip demo](https://github.com/vertigo-web/vertigo/blob/master/demo/app/src/app/styling/tooltip.rs) for more complex example.
pub use vertigo_macro::css;

/// Constructs a CSS block that can be manually pushed into existing [Css] styles instance.
///
/// ```rust
/// use vertigo::{css, css_block};
///
/// let mut green_style = css! {"
///     color: green;
/// "};
///
/// green_style.push_str(
///     css_block! {"
///         font-style: italic;
///    "}
/// );
/// ```
pub use vertigo_macro::css_block;

/// Wraps a function generating a resource out of parameters, and creates a store.
///
/// Accessing the store from different locations uses always the same store
/// as data is kept using [LocalKey](std::thread::LocalKey).
///
/// The function body runs once for each new set of arguments, and every call returns a clone
/// of what it made. A store without arguments runs it on its first call.
///
/// ```rust
/// use vertigo::{AutoJsJson, LazyCache, RequestBuilder, store};
///
/// #[derive(AutoJsJson, PartialEq)]
/// struct CommentModel {
///     id: i32,
///     name: String,
/// }
///
/// #[store]
/// fn get_post(post_id: &String) -> LazyCache<Vec<CommentModel>> {
///     RequestBuilder
///         ::get(format!("https://jsonplaceholder.typicode.com/posts/{post_id}/comments"))
///         .ttl_minutes(10)
///         .lazy_cache(|status, body| {
///             if status == 200 {
///                 Some(body.into::<Vec<CommentModel>>())
///             } else {
///                 None
///             }
///         })
/// }
/// ```
///
/// With arguments, `#[store(all = name)]` makes also a function `name` giving all the values
/// the store has made so far, in no particular order - e.g. to forget every list fetched, when
/// something they may show is gone:
///
/// ```rust
/// use vertigo::{AutoJsJson, LazyCache, RequestBuilder, store};
///
/// #[derive(AutoJsJson, PartialEq)]
/// struct Post {
///     id: i32,
///     title: String,
/// }
///
/// #[store(all = all_post_lists)]
/// fn post_list(page: &u32) -> LazyCache<Vec<Post>> {
///     RequestBuilder::get(format!("/api/posts?page={page}"))
///         .lazy_cache(|status, body| (status == 200).then(|| body.into()))
/// }
///
/// fn after_post_deleted() {
///     for list in all_post_lists() {
///         list.forget();
///     }
/// }
/// ```
///
/// The values are then in a [`thread_local!`] next to both functions rather than in the store's
/// body, so `all` works for a free function only, not for one in an `impl`.
///
/// When forgetting goes with leaving the page that shows the values, change the address first,
/// in the same [`transaction`] - see there why.
pub use vertigo_macro::store;
