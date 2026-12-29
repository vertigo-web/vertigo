use std::rc::Rc;

use crate::{
    AttrGroupValue, Computed, DomText, Drawing, DropFileItem, DropResource, EmbedDom, JsJson,
    dev::JsJsonListDecoder,
    driver_module::{StaticString, api::api_callbacks, get_driver_dom},
    get_driver,
    struct_mut::{ValueMut, VecDequeMut, VecMut},
};

use super::{
    attr_value::{AttrText, AttrValue, CssAttrValue, IntoAttrValue},
    callback::{Callback, Callback1},
    dom_element_class::{ClassState, DomElementClassMerge},
    dom_element_ref::DomElementRef,
    dom_id::DomId,
    dom_node::DomNode,
    events::{
        ClickEvent, DropFileEvent, IntersectionEvent, KeyboardEvent, MediaEvent, MessageEvent,
        PointerEvent, ResizeEvent, ScrollEvent, WheelEvent,
    },
};

/// A Real DOM representative - element kind
pub struct DomElement {
    id_dom: DomId,
    child_node: VecDequeMut<DomNode>,
    subscriptions: VecMut<DropResource>,
    /// See [`ClassState`]: inline until this element turns out to need a shared cell, which
    /// only a `css` or a reactive class does. `ValueMut` is a bare cell with no indirection
    /// of its own, so a static class allocates nothing at all.
    class_state: ValueMut<ClassState>,
}

impl DomElement {
    pub fn new(name: impl Into<StaticString>) -> Self {
        let name = name.into();
        let id_dom = DomId::from_name(name.as_str());

        get_driver_dom().create_node(id_dom, name);

        Self {
            id_dom,
            child_node: VecDequeMut::new(),
            subscriptions: VecMut::new(),
            class_state: ValueMut::new(ClassState::Empty),
        }
    }

    /// The shared merger, built on demand. Only a `css` or a reactive class needs one.
    fn class_manager(&self) -> DomElementClassMerge {
        self.class_state.change(|state| state.merger(self.id_dom))
    }

    /// An attribute whose name *and* value were literals in the source.
    ///
    /// Worth its own entry point rather than going through [`AttrValue`]: that enum has six
    /// variants, four of them reactive, and a literal can only ever be one of them. Reaching
    /// them through a shared non-generic function keeps `Computed`, `Value` and their drop
    /// glue linked into applications that never use a reactive attribute at all. This has no
    /// match to fold and nothing to allocate.
    #[inline]
    pub fn attr_static(self, name: &'static str, value: &'static str) -> Self {
        self.add_attr_static(name, value);
        self
    }

    #[inline]
    pub fn add_attr_static(&self, name: &'static str, value: &'static str) {
        if name == "class" {
            self.set_class(AttrText::Static(value));
        } else {
            self.set_attr_static(name, value);
        }
    }

    /// Out of line, as an app has hundreds of literal attributes and the way to the driver is
    /// longer than a call.
    #[inline(never)]
    fn set_attr_static(&self, name: &'static str, value: &'static str) {
        get_driver_dom().set_attr(self.id_dom, name, value);
    }

    /// The name is known when the element is built, so `class` is told apart from everything
    /// else here rather than on every write.
    ///
    /// Only `class` goes through the merger. Every other attribute captures the element's
    /// [`DomId`] - a `Copy` - and talks to the driver directly, so a reactive `href` no
    /// longer clones an `Rc` into its subscription and reaches into a cell to read back an id
    /// it could have kept.
    pub fn add_attr(&self, name: impl Into<StaticString>, value: impl IntoAttrValue) {
        let name = name.into();
        let value = value.into_attr_value();

        if name.as_str() == "class" {
            self.add_class_attr(value);
            return;
        }

        let id_dom = self.id_dom;
        let write = move |value: Option<AttrText>| match value {
            Some(value) => get_driver_dom().set_attr(id_dom, name.clone(), value.as_str()),
            None => get_driver_dom().remove_attr(id_dom, name.clone()),
        };

        match value {
            AttrValue::Static(value) => write(Some(AttrText::Static(value))),
            AttrValue::String(value) => write(Some(AttrText::Shared(value))),
            AttrValue::Computed(computed) => {
                self.subscribe(computed, move |value| write(Some(AttrText::from(value))));
            }
            AttrValue::ComputedOpt(computed) => {
                self.subscribe(computed, move |value| write(value.map(AttrText::from)));
            }
            AttrValue::Value(value) => {
                self.subscribe(value.to_computed(), move |value| {
                    write(Some(AttrText::from(value)))
                });
            }
            AttrValue::ValueOpt(value) => {
                self.subscribe(value.to_computed(), move |value| {
                    write(value.map(AttrText::from))
                });
            }
        };
    }

    /// A *static* class needs no merger - see [`ClassState`] - but a reactive one does, and
    /// at *build* time rather than at first fire, because the subscription has to capture it.
    fn add_class_attr(&self, value: AttrValue) {
        match value {
            AttrValue::Static(value) => {
                self.set_class(AttrText::Static(value));
            }
            AttrValue::String(value) => {
                self.set_class(AttrText::Shared(value));
            }
            AttrValue::Computed(computed) => {
                let class_manager = self.class_manager();

                self.subscribe(computed, move |value| {
                    class_manager.set_attribute(AttrText::from(value));
                });
            }
            AttrValue::ComputedOpt(computed) => {
                let class_manager = self.class_manager();

                self.subscribe(computed, move |value| match value {
                    Some(value) => class_manager.set_attribute(AttrText::from(value)),
                    None => class_manager.remove_attribute(),
                });
            }
            AttrValue::Value(value) => {
                let class_manager = self.class_manager();

                self.subscribe(value.to_computed(), move |value| {
                    class_manager.set_attribute(AttrText::from(value));
                });
            }
            AttrValue::ValueOpt(value) => {
                let class_manager = self.class_manager();

                self.subscribe(value.to_computed(), move |value| match value {
                    Some(value) => class_manager.set_attribute(AttrText::from(value)),
                    None => class_manager.remove_attribute(),
                });
            }
        }
    }

    fn set_class(&self, value: AttrText) {
        self.class_state
            .change(|state| state.set_attribute(self.id_dom, value));
    }

    pub fn add_attr_group(
        mut self,
        values: impl IntoIterator<Item = (impl Into<String>, impl Into<AttrGroupValue>)>,
    ) -> Self {
        for (key, value) in values.into_iter() {
            self = self.add_attr_group_item(key.into(), value.into());
        }
        self
    }

    pub fn add_attr_group_item(self, key: String, value: AttrGroupValue) -> Self {
        // An event handler binds itself, so only the events an app passes in groups are in its
        // wasm. A match on a variant for each of them kept the code of all of them.
        match (key.as_str(), value) {
            ("css", AttrGroupValue::Css { css, class_name }) => {
                self.css_with_class_name(css, class_name)
            }
            (_, AttrGroupValue::Binding(binding)) if binding.key() == key => binding.bind(self),
            ("tw", AttrGroupValue::AttrValue(value)) => self.attr("class", value),
            (_, AttrGroupValue::AttrValue(value)) => self.attr(key, value),
            (_, _) => {
                crate::log::error!("Invalid attribute type for key {key}");
                self
            }
        }
    }

    pub fn add_child(&self, child_node: impl Into<DomNode>) {
        let child_node = child_node.into();

        let child_id = child_node.id_dom();
        get_driver_dom().insert_before(self.id_dom, child_id, None);

        self.child_node.push(child_node);
    }

    pub fn add_child_text(&self, text: impl Into<String>) {
        let text = text.into();
        self.add_child(DomNode::Text {
            node: DomText::new(text),
        });
    }

    pub fn attr(self, name: impl Into<StaticString>, value: impl IntoAttrValue) -> Self {
        self.add_attr(name, value);
        self
    }

    pub fn attrs<T: IntoAttrValue>(self, attrs: Vec<(impl Into<StaticString>, T)>) -> Self {
        for (name, value) in attrs.into_iter() {
            self.add_attr(name, value)
        }
        self
    }

    pub fn child(self, child_node: impl Into<DomNode>) -> Self {
        self.add_child(child_node);
        self
    }

    pub fn child_text(self, text: impl Into<String>) -> Self {
        self.add_child_text(text);
        self
    }

    pub fn children<C: Into<DomNode>>(self, children: Vec<C>) -> Self {
        for child_node in children.into_iter() {
            self.add_child(child_node)
        }
        self
    }

    /// The children of `{..values}` in [`dom!`](crate::dom!)
    #[doc(hidden)]
    pub fn add_children(&self, children: Vec<DomNode>) {
        for child_node in children {
            self.add_child(child_node)
        }
    }

    /// The child `{value}` in [`dom!`](crate::dom!).
    ///
    /// Out of line, so that the conversion and the insertion are once per type in an app, not
    /// once per child.
    #[doc(hidden)]
    #[inline(never)]
    pub fn add_embedded<T: EmbedDom>(&self, value: T) {
        self.add_child(value.embed())
    }

    pub fn css(self, css: impl Into<CssAttrValue>) -> Self {
        self.set_css(css.into(), None);
        self
    }

    pub fn css_with_class_name(
        self,
        css: impl Into<CssAttrValue>,
        debug_class_name: Option<String>,
    ) -> Self {
        self.set_css(css.into(), debug_class_name.map(StaticString::from));
        self
    }

    /// `css={css}` in [`dom!`](crate::dom!), out of line like [`Self::add_embedded`].
    #[doc(hidden)]
    #[inline(never)]
    pub fn add_css(&self, css: impl Into<CssAttrValue>, debug_class_name: Option<&'static str>) {
        self.set_css(css.into(), debug_class_name.map(StaticString::from));
    }

    /// Inline, so that the match folds in each of its callers, which know the variant from the
    /// type: an app without a reactive `css` doesn't get the code for one.
    #[inline]
    fn set_css(&self, css: CssAttrValue, debug_class_name: Option<StaticString>) {
        match css {
            CssAttrValue::Css(css) => {
                self.class_manager().set_css(css, debug_class_name);
            }
            CssAttrValue::Computed(css) => {
                let class_manager = self.class_manager();

                self.subscribe(css, move |css| {
                    class_manager.set_css(css, debug_class_name.clone());
                });
            }
        }
    }

    /// The picture of a `<canvas>`, see [`Drawing`]. Each new drawing clears the canvas and is
    /// drawn in its place, in the same batch of DOM changes as the rest of the transaction, so
    /// it never arrives before the canvas does. A drawing equal to the last is not sent again.
    ///
    /// During SSR the drawing isn't even worked out: a page from the server has no pictures in
    /// its canvases, the browser draws them.
    pub fn draw(self, drawing: impl Into<Computed<Drawing>>) -> Self {
        if get_driver().is_server() {
            return self;
        }
        let id = self.id_dom;

        self.subscribe(drawing.into(), move |drawing| {
            get_driver_dom().canvas_draw(id, drawing);
        });
        self
    }

    /// For an element that does something only when the app runs in the browser, f. ex.
    /// a button with `on_click`. The page from the server, all a browser without JavaScript
    /// ever gets, has it `hidden`, and it shows up once the app takes the page over.
    ///
    /// The element is there on both sides and only `hidden` differs, so the page from the
    /// server still matches the app's and hydration takes the element over. A `display` from
    /// the element's own CSS wins over `hidden`, though, so such an element needs
    /// `:is([hidden]) { display: none; }` in its `css!` as well. Not `[hidden]`, which in `css!`
    /// means the `Css` in a variable `hidden`.
    ///
    /// The app takes the page over after the page has loaded, so what comes after the element
    /// moves then, under the reader's eyes, and PageSpeed counts that as a layout shift. A
    /// stand-in of the same size in its place, see [`no_script_only`](Self::no_script_only),
    /// keeps the page still.
    ///
    /// ```rust
    /// use vertigo::{Value, bind, css, dom, dom_element};
    ///
    /// let count = Value::new(0);
    /// let style = css! {"
    ///     display: inline-flex;
    ///     :is([hidden]) { display: none; };
    /// "};
    /// let more = dom_element! {
    ///     <button css={style} on_click={bind!(count, |_| count.change(|count| *count += 1))}>
    ///         "More"
    ///     </button>
    /// }
    /// .script_only();
    ///
    /// let list = dom! {
    ///     <div>
    ///         <p>{count}</p>
    ///         {more}
    ///     </div>
    /// };
    /// ```
    pub fn script_only(self) -> Self {
        if get_driver().is_server() {
            return self.attr_static("hidden", "hidden");
        }
        self
    }

    /// The opposite of [`script_only`](Self::script_only): a stand-in for a browser without
    /// JavaScript, f. ex. a link to the next page in place of a button that shows more. It comes
    /// from the server as it is and goes `hidden` once the app takes the page over. A `display`
    /// from its own CSS wins over `hidden` here too, see [`script_only`](Self::script_only).
    ///
    /// Not a field, though: the reader can type into it before the app takes the page over, and
    /// it would go `hidden` with what they typed - and, hidden, still be sent with its form.
    /// Keep the field on both sides instead, with a `script_only` button that fills it.
    ///
    /// ```rust
    /// use vertigo::{Value, bind, dom, dom_element};
    ///
    /// let shown = Value::new(10);
    /// let more = dom_element! {
    ///     <button on_click={bind!(shown, |_| shown.change(|shown| *shown += 10))}>"More"</button>
    /// }
    /// .script_only();
    /// let next = dom_element! { <a href="?shown=20">"More"</a> }.no_script_only();
    ///
    /// let footer = dom! {
    ///     <nav>
    ///         {more}
    ///         {next}
    ///     </nav>
    /// };
    /// ```
    pub fn no_script_only(self) -> Self {
        if get_driver().is_browser() {
            return self.attr_static("hidden", "hidden");
        }
        self
    }

    pub fn get_ref(&self) -> DomElementRef {
        DomElementRef::new(self.id_dom)
    }

    #[cfg(test)]
    pub fn get_children(&self) -> &VecDequeMut<DomNode> {
        &self.child_node
    }

    /// A key pressed anywhere on the page, wherever the focus is: it listens on the document.
    /// Return `true` when the key was handled, so the browser doesn't do what it would, f. ex.
    /// scroll the page on an arrow. See [`KeyboardEvent`].
    pub fn hook_key_down(
        self,
        on_hook_key_down: impl Into<Callback1<KeyboardEvent, bool>>,
    ) -> Self {
        self.hook_key_down_rc(Rc::new(on_hook_key_down.into()))
    }

    pub fn hook_key_down_rc(self, on_hook_key_down: Rc<Callback1<KeyboardEvent, bool>>) -> Self {
        self.on_keyboard("hook_keydown", on_hook_key_down)
    }

    /// A key let go anywhere on the page, wherever the focus is: it listens on the document, as
    /// [`hook_key_down`](Self::hook_key_down). A key let go while the window has no focus comes
    /// up elsewhere, and isn't told. See [`KeyboardEvent`].
    pub fn hook_key_up(self, on_hook_key_up: impl Into<Callback1<KeyboardEvent, bool>>) -> Self {
        self.hook_key_up_rc(Rc::new(on_hook_key_up.into()))
    }

    pub fn hook_key_up_rc(self, on_hook_key_up: Rc<Callback1<KeyboardEvent, bool>>) -> Self {
        self.on_keyboard("hook_keyup", on_hook_key_up)
    }

    /// The window got the focus (`true`) or lost it (`false`), f. ex. to another window or to the
    /// browser's own bar. Keys let go meanwhile come up elsewhere, so a game lets go of the keys
    /// it holds, and may pause. Whether the window has the focus when the hook starts is
    /// `document.hasFocus()`.
    ///
    /// ```rust
    /// use vertigo::{Value, bind, dom};
    ///
    /// let paused = Value::new(false);
    /// let focus = bind!(paused, |focused: bool| {
    ///     if !focused {
    ///         paused.set(true);
    ///     }
    /// });
    ///
    /// dom! {
    ///     <div hook_window_focus={focus}>"Paused: " {paused.map(|paused| paused.to_string())}</div>
    /// };
    /// ```
    pub fn hook_window_focus(self, on_hook_window_focus: impl Into<Callback1<bool, ()>>) -> Self {
        self.hook_window_focus_rc(Rc::new(on_hook_window_focus.into()))
    }

    pub fn hook_window_focus_rc(self, on_hook_window_focus: Rc<Callback1<bool, ()>>) -> Self {
        self.on_state("hook_window_focus", on_hook_window_focus)
    }

    /// The page shown (`true`) or hidden (`false`): its tab left for another, the window
    /// minimized, the screen locked - f. ex. to pause a game, whose animation frames stop while
    /// it's hidden. Whether the page shows when the hook starts is `document.visibilityState`.
    pub fn hook_visibility(self, on_hook_visibility: impl Into<Callback1<bool, ()>>) -> Self {
        self.hook_visibility_rc(Rc::new(on_hook_visibility.into()))
    }

    pub fn hook_visibility_rc(self, on_hook_visibility: Rc<Callback1<bool, ()>>) -> Self {
        self.on_state("hook_visibility", on_hook_visibility)
    }

    /// The page scrolled - see [`ScrollEvent`], here of the whole page: where it's scrolled to,
    /// how big it is and how much of it the window shows. Like `hook_key_down`, it listens on the
    /// document. A page scrolled when the hook starts - back where it was after a reload, or by
    /// the visitor before the app started - tells where it is right after, as no scroll would
    /// until the next one.
    ///
    /// ```rust
    /// use vertigo::{ScrollEvent, Value, bind, dom};
    ///
    /// // How much of the page its reader has scrolled through
    /// let read = Value::new(0.0);
    /// let on_scroll = bind!(read, |page: ScrollEvent| {
    ///     let scrollable = page.scroll_height - page.client_height;
    ///     read.set(if scrollable > 0.0 { page.scroll_top / scrollable } else { 1.0 });
    /// });
    ///
    /// dom! {
    ///     <p hook_scroll={on_scroll}>"Read: " {read.map(|read| format!("{:.0}%", read * 100.0))}</p>
    /// };
    /// ```
    pub fn hook_scroll(self, on_hook_scroll: impl Into<Callback1<ScrollEvent, ()>>) -> Self {
        self.hook_scroll_rc(Rc::new(on_hook_scroll.into()))
    }

    pub fn hook_scroll_rc(self, on_hook_scroll: Rc<Callback1<ScrollEvent, ()>>) -> Self {
        self.on_scroll_event("hook_scroll", on_hook_scroll)
    }

    /// The pointer locked to this element (`true`) or let go (`false`): by
    /// [`DomElementRef::request_pointer_lock`], by [`Driver::exit_pointer_lock`], by the browser
    /// on Esc, or locked to another element. A game opens its menu when it's let go, as the page
    /// doesn't hear the Esc which let it go.
    ///
    /// [`DomElementRef::request_pointer_lock`]: crate::DomElementRef::request_pointer_lock
    /// [`Driver::exit_pointer_lock`]: crate::Driver::exit_pointer_lock
    pub fn hook_pointer_lock(self, on_hook_pointer_lock: impl Into<Callback1<bool, ()>>) -> Self {
        self.hook_pointer_lock_rc(Rc::new(on_hook_pointer_lock.into()))
    }

    pub fn hook_pointer_lock_rc(self, on_hook_pointer_lock: Rc<Callback1<bool, ()>>) -> Self {
        self.on_state("hook_pointerlock", on_hook_pointer_lock)
    }

    /// This element shown on the whole screen (`true`) or no longer (`false`): by
    /// [`DomElementRef::request_fullscreen`], by [`Driver::exit_fullscreen`], by the browser on
    /// Esc, or another element shown there.
    ///
    /// [`DomElementRef::request_fullscreen`]: crate::DomElementRef::request_fullscreen
    /// [`Driver::exit_fullscreen`]: crate::Driver::exit_fullscreen
    pub fn hook_fullscreen(self, on_hook_fullscreen: impl Into<Callback1<bool, ()>>) -> Self {
        self.hook_fullscreen_rc(Rc::new(on_hook_fullscreen.into()))
    }

    pub fn hook_fullscreen_rc(self, on_hook_fullscreen: Rc<Callback1<bool, ()>>) -> Self {
        self.on_state("hook_fullscreen", on_hook_fullscreen)
    }

    /// The listener of `event_name` for a state of the page which is either on or off.
    fn on_state(self, event_name: &'static str, callback: Rc<Callback1<bool, ()>>) -> Self {
        let callback = self.install_callback1(callback);

        self.add_event_listener(event_name, move |data| {
            match data {
                JsJson::True => callback(true),
                JsJson::False => callback(false),
                _ => log::error!("Invalid data: {event_name}: {}", data.typename()),
            }

            JsJson::Null
        })
    }

    /// A pointer moved anywhere on the page, also outside the element and without capturing it,
    /// f. ex. to go on dragging past the element's edges onto targets with `on_pointer_up`. Like
    /// `hook_key_down`, it listens on the document. The position is still from the corner of the
    /// element with the hook. See [`PointerEvent`].
    pub fn hook_pointer_move(
        self,
        on_hook_pointer_move: impl Into<Callback1<PointerEvent, ()>>,
    ) -> Self {
        self.hook_pointer_move_rc(Rc::new(on_hook_pointer_move.into()))
    }

    pub fn hook_pointer_move_rc(
        self,
        on_hook_pointer_move: Rc<Callback1<PointerEvent, ()>>,
    ) -> Self {
        self.on_pointer("hook_pointermove", on_hook_pointer_move)
    }

    /// A mouse button released, or a finger or a pen lifted, anywhere on the page - f. ex. to end
    /// dragging also when it's let go outside of the element. Like `hook_key_down`, it listens on
    /// the document, so it comes after the `on_pointer_up` of the elements under the pointer. The
    /// position is from the corner of the element with the hook. See [`PointerEvent`].
    pub fn hook_pointer_up(
        self,
        on_hook_pointer_up: impl Into<Callback1<PointerEvent, ()>>,
    ) -> Self {
        self.hook_pointer_up_rc(Rc::new(on_hook_pointer_up.into()))
    }

    pub fn hook_pointer_up_rc(self, on_hook_pointer_up: Rc<Callback1<PointerEvent, ()>>) -> Self {
        self.on_pointer("hook_pointerup", on_hook_pointer_up)
    }

    /// The browser took a pointer over anywhere on the page, f. ex. to scroll it with a finger,
    /// and no more of its events come. Like `hook_key_down`, it listens on the document. See
    /// [`PointerEvent`].
    pub fn hook_pointer_cancel(
        self,
        on_hook_pointer_cancel: impl Into<Callback1<PointerEvent, ()>>,
    ) -> Self {
        self.hook_pointer_cancel_rc(Rc::new(on_hook_pointer_cancel.into()))
    }

    pub fn hook_pointer_cancel_rc(
        self,
        on_hook_pointer_cancel: Rc<Callback1<PointerEvent, ()>>,
    ) -> Self {
        self.on_pointer("hook_pointercancel", on_hook_pointer_cancel)
    }

    /// A mouse button pressed, or a finger or a pen put down, anywhere on the page but on the
    /// element and what is in it, wherever that lies - f. ex. to close a popup when its user goes
    /// on elsewhere. The press goes on to what it fell on, so a click beside the popup both closes
    /// it and does what it does there. Like `hook_key_down`, it listens on the document. The
    /// position is from the corner of the element with the hook. See [`PointerEvent`].
    ///
    /// ```rust
    /// use vertigo::{Value, bind, dom};
    ///
    /// let open = Value::new(true);
    /// let close = bind!(open, |_| open.set(false));
    /// let menu = dom! {
    ///     <div hook_pointer_down_outside={close}>
    ///         <button>"Settings"</button>
    ///     </div>
    /// };
    /// ```
    pub fn hook_pointer_down_outside(
        self,
        on_hook_pointer_down_outside: impl Into<Callback1<PointerEvent, ()>>,
    ) -> Self {
        self.hook_pointer_down_outside_rc(Rc::new(on_hook_pointer_down_outside.into()))
    }

    pub fn hook_pointer_down_outside_rc(
        self,
        on_hook_pointer_down_outside: Rc<Callback1<PointerEvent, ()>>,
    ) -> Self {
        self.on_pointer("hook_pointerdown_outside", on_hook_pointer_down_outside)
    }

    /// Messages the page that holds this one in a frame sends to it with
    /// `frame.contentWindow.postMessage`, f. ex. the access token of whoever is logged into the
    /// page around. Like `hook_key_down`, it listens on the page, not on the element. Only the
    /// messages from the parent window come - not from a frame of this page, the page itself or
    /// a worker - but any page may hold this one in a frame, so check where a message came from
    /// ([`MessageEvent::origin`]) before trusting it. A page that isn't in a frame hears nothing.
    ///
    /// The parent may send as soon as the frame has loaded, before the wasm starts. What it sent
    /// by then comes first, right after the first render, to the hooks there are then. One that
    /// comes later - with a route opened later, or with data still on its way - gets only what
    /// the parent sends from then on. So put the hook on an element that's there from the start,
    /// or ask the parent for what it has, as here:
    ///
    /// ```rust
    /// use vertigo::{JsJson, MessageEvent, Value, bind, dom, get_driver, js};
    ///
    /// let token = Value::new(None::<String>);
    ///
    /// let on_parent = bind!(token, |message: MessageEvent| {
    ///     if message.origin != "https://cms.example.com" {
    ///         return;
    ///     }
    ///     if let JsJson::Object(data) = &message.data
    ///         && let Some(JsJson::String(sent)) = data.get("token")
    ///     {
    ///         token.set(Some(sent.clone()));
    ///     }
    /// });
    ///
    /// // The page around hands the token over once asked. On the server there is none.
    /// if get_driver().is_browser() {
    ///     js! { window.parent.postMessage("token", "https://cms.example.com") };
    /// }
    ///
    /// let signed_in = token.map(|token| token.is_some().to_string());
    ///
    /// dom! {
    ///     <div hook_parent_message={on_parent}>"Signed in: " {signed_in}</div>
    /// };
    /// ```
    pub fn hook_parent_message(
        self,
        on_hook_parent_message: impl Into<Callback1<MessageEvent, ()>>,
    ) -> Self {
        self.hook_parent_message_rc(Rc::new(on_hook_parent_message.into()))
    }

    pub fn hook_parent_message_rc(
        self,
        on_hook_parent_message: Rc<Callback1<MessageEvent, ()>>,
    ) -> Self {
        self.on_message_event("hook_parent_message", on_hook_parent_message)
    }

    pub fn id_dom(&self) -> DomId {
        self.id_dom
    }

    /// The element got the focus: from the keyboard, a click or a tap, or `focus()`. It doesn't
    /// come from the children, as with [`on_blur`](Self::on_blur) - for that, see
    /// [`on_focus_in`](Self::on_focus_in).
    pub fn on_focus(self, on_focus: impl Into<Callback<()>>) -> Self {
        self.on_focus_rc(Rc::new(on_focus.into()))
    }

    pub fn on_focus_rc(self, on_focus: Rc<Callback<()>>) -> Self {
        let on_focus = self.install_callback(on_focus);

        self.add_event_listener("focus", move |_data| {
            on_focus();
            JsJson::Null
        })
    }

    pub fn on_blur(self, on_blur: impl Into<Callback<()>>) -> Self {
        self.on_blur_rc(Rc::new(on_blur.into()))
    }

    pub fn on_blur_rc(self, on_blur: Rc<Callback<()>>) -> Self {
        let on_blur = self.install_callback(on_blur);

        self.add_event_listener("blur", move |_data| {
            on_blur();
            JsJson::Null
        })
    }

    /// The element, or one inside it, got the focus - the DOM's `focusin`, which comes from the
    /// children too, unlike [`on_focus`](Self::on_focus). The focus going from one element inside
    /// to another comes as [`on_focus_out`](Self::on_focus_out) and then this, before the browser
    /// shows anything, so a flag kept by the pair tells whether the focus is in the element. Mind
    /// that browsers don't all tell when the element with the focus is taken off the page.
    ///
    /// F. ex. the buttons of a box show while the keyboard is on any of them:
    ///
    /// ```rust
    /// use vertigo::{Value, bind, dom};
    ///
    /// let inside = Value::new(false);
    /// let style = inside.map(|inside| format!("opacity: {}", if inside { 1 } else { 0 }));
    ///
    /// dom! {
    ///     <div
    ///         style={style}
    ///         on_focus_in={bind!(inside, || inside.set(true))}
    ///         on_focus_out={bind!(inside, || inside.set(false))}
    ///     >
    ///         <button>"Edit"</button>
    ///         <button>"Delete"</button>
    ///     </div>
    /// };
    /// ```
    pub fn on_focus_in(self, on_focus_in: impl Into<Callback<()>>) -> Self {
        self.on_focus_in_rc(Rc::new(on_focus_in.into()))
    }

    pub fn on_focus_in_rc(self, on_focus_in: Rc<Callback<()>>) -> Self {
        let on_focus_in = self.install_callback(on_focus_in);

        self.add_event_listener("focusin", move |_data| {
            on_focus_in();
            JsJson::Null
        })
    }

    /// The element, or one inside it, lost the focus - the DOM's `focusout`, the pair of
    /// [`on_focus_in`](Self::on_focus_in), which comes from the children too, unlike
    /// [`on_blur`](Self::on_blur).
    ///
    /// ```rust
    /// use vertigo::{Value, bind, dom};
    ///
    /// let inside = Value::new(false);
    ///
    /// dom! {
    ///     <form
    ///         on_focus_in={bind!(inside, || inside.set(true))}
    ///         on_focus_out={bind!(inside, || inside.set(false))}
    ///     >
    ///         <input name="title" />
    ///         <input name="author" />
    ///     </form>
    /// };
    /// ```
    pub fn on_focus_out(self, on_focus_out: impl Into<Callback<()>>) -> Self {
        self.on_focus_out_rc(Rc::new(on_focus_out.into()))
    }

    pub fn on_focus_out_rc(self, on_focus_out: Rc<Callback<()>>) -> Self {
        let on_focus_out = self.install_callback(on_focus_out);

        self.add_event_listener("focusout", move |_data| {
            on_focus_out();
            JsJson::Null
        })
    }

    pub fn on_change(self, on_change: impl Into<Callback1<String, ()>>) -> Self {
        self.on_change_rc(Rc::new(on_change.into()))
    }

    pub fn on_change_rc(self, on_change: Rc<Callback1<String, ()>>) -> Self {
        let on_change = self.install_callback1(on_change);

        self.add_event_listener("change", move |data| {
            if let JsJson::String(text) = data {
                on_change(text);
            } else {
                log::error!("Invalid data: on_change: {}", data.typename());
            }

            JsJson::Null
        })
    }

    /// `change` of a checkbox or a radio button, with whether it is checked now. [`Self::on_change`]
    /// gets the `value` attribute, which a click doesn't change.
    pub fn on_change_checked(self, on_change_checked: impl Into<Callback1<bool, ()>>) -> Self {
        self.on_change_checked_rc(Rc::new(on_change_checked.into()))
    }

    pub fn on_change_checked_rc(self, on_change_checked: Rc<Callback1<bool, ()>>) -> Self {
        let on_change_checked = self.install_callback1(on_change_checked);

        self.add_event_listener("change_checked", move |data| {
            match data {
                JsJson::True => on_change_checked(true),
                JsJson::False => on_change_checked(false),
                _ => log::error!("Invalid data: on_change_checked: {}", data.typename()),
            }

            JsJson::Null
        })
    }

    /// `change` of a file input, with the files picked into it, read. The input keeps them, as a
    /// file input does. The same file picked again is no change to the browser, so to take files
    /// one pick after another, put a new input in place of the used one - f. ex. render it from
    /// a `Value` counting the picks.
    pub fn on_change_file(self, on_change_file: impl Into<Callback1<DropFileEvent, ()>>) -> Self {
        self.on_change_file_rc(Rc::new(on_change_file.into()))
    }

    pub fn on_change_file_rc(self, on_change_file: Rc<Callback1<DropFileEvent, ()>>) -> Self {
        let on_change_file = self.install_callback1(on_change_file);

        self.add_event_listener("change_file", move |data| {
            let params = data.map_list(|mut params: JsJsonListDecoder| {
                let files = params.get_vec("change file", |item: JsJson| {
                    item.map_list(|mut item: JsJsonListDecoder| {
                        let name = item.get_string("name")?;
                        let data = item.get_buffer("data")?;

                        Ok(DropFileItem::new(name, data))
                    })
                })?;

                Ok(DropFileEvent::new(files))
            });

            match params {
                Ok(params) => {
                    on_change_file(params);
                }
                Err(error) => {
                    log::error!("on_change_file -> params decode error -> {error}");
                }
            };

            JsJson::Null
        })
    }

    /// The browser's default action still happens unless the callback calls
    /// [`ClickEvent::prevent_default`].
    pub fn on_click(self, on_click: impl Into<Callback1<ClickEvent, ()>>) -> Self {
        self.on_click_rc(Rc::new(on_click.into()))
    }

    pub fn on_click_rc(self, on_click: Rc<Callback1<ClickEvent, ()>>) -> Self {
        let on_click = self.install_callback1(on_click);

        self.add_event_listener("click", move |data| {
            let click_event = ClickEvent::from_driver(data);
            on_click(click_event.clone());
            JsJson::from(click_event)
        })
    }

    pub fn on_dropfile(self, on_dropfile: impl Into<Callback1<DropFileEvent, ()>>) -> Self {
        self.on_dropfile_rc(Rc::new(on_dropfile.into()))
    }

    pub fn on_dropfile_rc(self, on_dropfile: Rc<Callback1<DropFileEvent, ()>>) -> Self {
        let on_dropfile = self.install_callback1(on_dropfile);

        self.add_event_listener("drop", move |data| {
            let params = data.map_list(|mut params: JsJsonListDecoder| {
                let files = params.get_vec("drop file", |item: JsJson| {
                    item.map_list(|mut item: JsJsonListDecoder| {
                        let name = item.get_string("name")?;
                        let data = item.get_buffer("data")?;

                        Ok(DropFileItem::new(name, data))
                    })
                })?;

                Ok(DropFileEvent::new(files))
            });

            match params {
                Ok(params) => {
                    on_dropfile(params);
                }
                Err(error) => {
                    log::error!("on_dropfile -> params decode error -> {error}");
                }
            };

            JsJson::Null
        })
    }

    pub fn on_input(self, on_input: impl Into<Callback1<String, ()>>) -> Self {
        self.on_input_rc(Rc::new(on_input.into()))
    }

    pub fn on_input_rc(self, on_input: Rc<Callback1<String, ()>>) -> Self {
        let on_input = self.install_callback1(on_input);

        self.add_event_listener("input", move |data| {
            if let JsJson::String(text) = data {
                on_input(text);
            } else {
                log::error!("Invalid data: on_input: {}", data.typename());
            }

            JsJson::Null
        })
    }

    pub fn on_intersect(self, on_intersect: impl Into<Callback1<IntersectionEvent, ()>>) -> Self {
        self.on_intersect_rc(Rc::new(on_intersect.into()))
    }

    /// Observe this element with a browser `IntersectionObserver`. The callback
    /// fires whenever the element's intersection with the (default) root
    /// changes, receiving an [IntersectionEvent](crate::IntersectionEvent).
    /// Dropping the element disconnects the observer.
    pub fn on_intersect_rc(self, on_intersect: Rc<Callback1<IntersectionEvent, ()>>) -> Self {
        let on_intersect = self.install_callback1(on_intersect);

        self.add_event_listener("intersect", move |data| {
            match get_intersection_event(data) {
                Ok(event) => {
                    on_intersect(event);
                }
                Err(error) => {
                    log::error!("on_intersect -> params decode error -> {error}");
                }
            }

            JsJson::Null
        })
    }

    /// A key pressed while this element or one in it has the focus. Return `true` when the key
    /// was handled, so the browser doesn't do what it would, f. ex. type it into an input. See
    /// [`KeyboardEvent`].
    pub fn on_key_down(self, on_key_down: impl Into<Callback1<KeyboardEvent, bool>>) -> Self {
        self.on_key_down_rc(Rc::new(on_key_down.into()))
    }

    pub fn on_key_down_rc(self, on_key_down: Rc<Callback1<KeyboardEvent, bool>>) -> Self {
        self.on_keyboard("keydown", on_key_down)
    }

    /// A key let go while this element or one in it has the focus. See [`KeyboardEvent`].
    pub fn on_key_up(self, on_key_up: impl Into<Callback1<KeyboardEvent, bool>>) -> Self {
        self.on_key_up_rc(Rc::new(on_key_up.into()))
    }

    pub fn on_key_up_rc(self, on_key_up: Rc<Callback1<KeyboardEvent, bool>>) -> Self {
        self.on_keyboard("keyup", on_key_up)
    }

    /// The keyboard listener of `event_name`, replying whether the browser's default action was
    /// prevented.
    fn on_keyboard(
        self,
        event_name: &'static str,
        callback: Rc<Callback1<KeyboardEvent, bool>>,
    ) -> Self {
        let callback = self.install_callback1(callback);

        self.add_event_listener(event_name, move |data| match get_keyboard_event(data) {
            Ok(event) => JsJson::from(callback(event)),
            Err(error) => {
                log::error!("{event_name} -> params decode error -> {error}");
                JsJson::False
            }
        })
    }

    pub fn on_load(self, on_load: impl Into<Callback<()>>) -> Self {
        self.on_load_rc(Rc::new(on_load.into()))
    }

    pub fn on_load_rc(self, on_load: Rc<Callback<()>>) -> Self {
        let on_load = self.install_callback(on_load);

        self.add_event_listener("load", move |_data| {
            on_load();
            JsJson::Null
        })
    }

    /// What happens to this `<video>` or `<audio>`: it plays, stops, moves on, gets more data or
    /// can't be played - with its whole state after. See [`MediaEvent`].
    ///
    /// Only a `<video>` and an `<audio>` play. `dom!` doesn't compile `on_media` on another
    /// element, and on one made otherwise the driver logs an error:
    ///
    /// ```compile_fail
    /// use vertigo::{MediaEvent, dom};
    ///
    /// let on_media = |_: MediaEvent| {};
    ///
    /// dom! {
    ///     <div {on_media} />
    /// };
    /// ```
    pub fn on_media(self, on_media: impl Into<Callback1<MediaEvent, ()>>) -> Self {
        self.on_media_rc(Rc::new(on_media.into()))
    }

    pub fn on_media_rc(self, on_media: Rc<Callback1<MediaEvent, ()>>) -> Self {
        let on_media = self.install_callback1(on_media);

        self.add_event_listener("media", move |data| {
            match MediaEvent::from_driver(data) {
                Ok(event) => on_media(event),
                Err(error) => log::error!("on_media -> params decode error -> {error}"),
            }

            JsJson::Null
        })
    }

    /// Messages the page in this frame (`<iframe>`) sends to the page with `parent.postMessage`,
    /// f. ex. a widget telling how tall it wants to be. Check where a message came from
    /// ([`MessageEvent::origin`]) before trusting it.
    ///
    /// A frame of a page rendered on the server loads before the wasm starts. What it sent by
    /// then comes first, right after the first render.
    ///
    /// Only an `<iframe>` has a page of its own to hear from. `dom!` doesn't compile `on_message`
    /// on another element, and on one made otherwise the driver logs an error:
    ///
    /// ```compile_fail
    /// use vertigo::{MessageEvent, dom};
    ///
    /// let on_message = |_: MessageEvent| {};
    ///
    /// dom! {
    ///     <div {on_message} />
    /// };
    /// ```
    pub fn on_message(self, on_message: impl Into<Callback1<MessageEvent, ()>>) -> Self {
        self.on_message_rc(Rc::new(on_message.into()))
    }

    pub fn on_message_rc(self, on_message: Rc<Callback1<MessageEvent, ()>>) -> Self {
        self.on_message_event("message", on_message)
    }

    /// `on_message` and `hook_parent_message`: the same message, from a frame or from the parent.
    fn on_message_event(
        self,
        event_name: &'static str,
        callback: Rc<Callback1<MessageEvent, ()>>,
    ) -> Self {
        let callback = self.install_callback1(callback);

        self.add_event_listener(event_name, move |data| {
            match MessageEvent::from_driver(data) {
                Ok(event) => callback(event),
                Err(error) => log::error!("{event_name} -> params decode error -> {error}"),
            }

            JsJson::Null
        })
    }

    pub fn on_mouse_down(self, on_mouse_down: impl Into<Callback<bool>>) -> Self {
        self.on_mouse_down_rc(Rc::new(on_mouse_down.into()))
    }

    pub fn on_mouse_down_rc(self, on_mouse_down: Rc<Callback<bool>>) -> Self {
        let on_mouse_down = self.install_callback(on_mouse_down);

        self.add_event_listener("mousedown", move |_data| {
            if on_mouse_down() {
                JsJson::True
            } else {
                JsJson::False
            }
        })
    }

    pub fn on_mouse_enter(self, on_mouse_enter: impl Into<Callback<()>>) -> Self {
        self.on_mouse_enter_rc(Rc::new(on_mouse_enter.into()))
    }

    pub fn on_mouse_enter_rc(self, on_mouse_enter: Rc<Callback<()>>) -> Self {
        let on_mouse_enter = self.install_callback(on_mouse_enter);

        self.add_event_listener("mouseenter", move |_data| {
            on_mouse_enter();
            JsJson::Null
        })
    }

    pub fn on_mouse_leave(self, on_mouse_leave: impl Into<Callback<()>>) -> Self {
        self.on_mouse_leave_rc(Rc::new(on_mouse_leave.into()))
    }

    pub fn on_mouse_leave_rc(self, on_mouse_leave: Rc<Callback<()>>) -> Self {
        let on_mouse_leave = self.install_callback(on_mouse_leave);

        self.add_event_listener("mouseleave", move |_data| {
            on_mouse_leave();
            JsJson::Null
        })
    }

    pub fn on_mouse_up(self, on_mouse_up: impl Into<Callback<bool>>) -> Self {
        self.on_mouse_up_rc(Rc::new(on_mouse_up.into()))
    }

    pub fn on_mouse_up_rc(self, on_mouse_up: Rc<Callback<bool>>) -> Self {
        let on_mouse_up = self.install_callback(on_mouse_up);

        self.add_event_listener("mouseup", move |_data| {
            if on_mouse_up() {
                JsJson::True
            } else {
                JsJson::False
            }
        })
    }

    /// A mouse button pressed, or a finger or a pen touching the screen. See [`PointerEvent`].
    pub fn on_pointer_down(self, on_pointer_down: impl Into<Callback1<PointerEvent, ()>>) -> Self {
        self.on_pointer_down_rc(Rc::new(on_pointer_down.into()))
    }

    pub fn on_pointer_down_rc(self, on_pointer_down: Rc<Callback1<PointerEvent, ()>>) -> Self {
        self.on_pointer("pointerdown", on_pointer_down)
    }

    /// A pointer moved over the element, or anywhere once the element captured it. See
    /// [`PointerEvent`].
    pub fn on_pointer_move(self, on_pointer_move: impl Into<Callback1<PointerEvent, ()>>) -> Self {
        self.on_pointer_move_rc(Rc::new(on_pointer_move.into()))
    }

    pub fn on_pointer_move_rc(self, on_pointer_move: Rc<Callback1<PointerEvent, ()>>) -> Self {
        self.on_pointer("pointermove", on_pointer_move)
    }

    /// A mouse button released, or a finger or a pen lifted. See [`PointerEvent`].
    pub fn on_pointer_up(self, on_pointer_up: impl Into<Callback1<PointerEvent, ()>>) -> Self {
        self.on_pointer_up_rc(Rc::new(on_pointer_up.into()))
    }

    pub fn on_pointer_up_rc(self, on_pointer_up: Rc<Callback1<PointerEvent, ()>>) -> Self {
        self.on_pointer("pointerup", on_pointer_up)
    }

    /// The browser took the pointer over, f. ex. to scroll the page with a finger, and no more of
    /// its events come - not even the one of releasing it. See [`PointerEvent`].
    pub fn on_pointer_cancel(
        self,
        on_pointer_cancel: impl Into<Callback1<PointerEvent, ()>>,
    ) -> Self {
        self.on_pointer_cancel_rc(Rc::new(on_pointer_cancel.into()))
    }

    pub fn on_pointer_cancel_rc(self, on_pointer_cancel: Rc<Callback1<PointerEvent, ()>>) -> Self {
        self.on_pointer("pointercancel", on_pointer_cancel)
    }

    fn on_pointer(
        self,
        event_name: &'static str,
        callback: Rc<Callback1<PointerEvent, ()>>,
    ) -> Self {
        let callback = self.install_callback1(callback);

        self.add_event_listener(event_name, move |data| {
            match PointerEvent::from_driver(data) {
                Ok(event) => {
                    callback(event.clone());
                    JsJson::from(event)
                }
                Err(error) => {
                    log::error!("{event_name} -> params decode error -> {error}");
                    JsJson::Null
                }
            }
        })
    }

    /// How big the element is as drawn, once it's on the page and whenever that changes - see
    /// [`ResizeEvent`]. Dropping the element stops watching it.
    pub fn on_resize(self, on_resize: impl Into<Callback1<ResizeEvent, ()>>) -> Self {
        self.on_resize_rc(Rc::new(on_resize.into()))
    }

    pub fn on_resize_rc(self, on_resize: Rc<Callback1<ResizeEvent, ()>>) -> Self {
        let on_resize = self.install_callback1(on_resize);

        self.add_event_listener("resize", move |data| {
            match ResizeEvent::from_driver(data) {
                Ok(event) => on_resize(event),
                Err(error) => log::error!("on_resize -> params decode error -> {error}"),
            }

            JsJson::Null
        })
    }

    /// The content of the element scrolled - see [`ScrollEvent`]. It can't be stopped, as it has
    /// happened already, so f. ex. a layer that follows the content just moves after it.
    pub fn on_scroll(self, on_scroll: impl Into<Callback1<ScrollEvent, ()>>) -> Self {
        self.on_scroll_rc(Rc::new(on_scroll.into()))
    }

    pub fn on_scroll_rc(self, on_scroll: Rc<Callback1<ScrollEvent, ()>>) -> Self {
        self.on_scroll_event("scroll", on_scroll)
    }

    /// The listener of `event_name` for a scroll, of the element or of the page.
    fn on_scroll_event(
        self,
        event_name: &'static str,
        callback: Rc<Callback1<ScrollEvent, ()>>,
    ) -> Self {
        let callback = self.install_callback1(callback);

        self.add_event_listener(event_name, move |data| {
            match ScrollEvent::from_driver(data) {
                Ok(event) => callback(event),
                Err(error) => log::error!("{event_name} -> params decode error -> {error}"),
            }

            JsJson::Null
        })
    }

    pub fn on_submit(self, on_submit: impl Into<Callback<()>>) -> Self {
        self.on_submit_rc(Rc::new(on_submit.into()))
    }

    pub fn on_submit_rc(self, on_submit: Rc<Callback<()>>) -> Self {
        let on_submit = self.install_callback(on_submit);

        self.add_event_listener("submit", move |_data| {
            on_submit();
            JsJson::Null
        })
    }

    /// The wheel scrolls the page, and in Chrome and Firefox with Ctrl held zooms it, unless the
    /// callback calls [`WheelEvent::prevent_default`]. The listener isn't passive, so the browser
    /// waits for the callback before it scrolls: keep it short.
    pub fn on_wheel(self, on_wheel: impl Into<Callback1<WheelEvent, ()>>) -> Self {
        self.on_wheel_rc(Rc::new(on_wheel.into()))
    }

    pub fn on_wheel_rc(self, on_wheel: Rc<Callback1<WheelEvent, ()>>) -> Self {
        let on_wheel = self.install_callback1(on_wheel);

        self.add_event_listener("wheel", move |data| match WheelEvent::from_driver(data) {
            Ok(event) => {
                on_wheel(event.clone());
                JsJson::from(event)
            }
            Err(error) => {
                log::error!("on_wheel -> params decode error -> {error}");
                JsJson::Null
            }
        })
    }

    pub fn append_drop_resource(&self, resource: DropResource) {
        self.subscriptions.push(resource);
    }

    fn subscribe<T: Clone + PartialEq + 'static>(
        &self,
        value: Computed<T>,
        call: impl Fn(T) + 'static,
    ) {
        let client = value.subscribe(call);
        self.subscriptions.push(client);
    }

    fn add_event_listener(
        self,
        name: &'static str,
        callback: impl Fn(JsJson) -> JsJson + 'static,
    ) -> Self {
        let (callback_id, drop) = api_callbacks().register(callback);

        let drop_event = DropResource::new(move || {
            get_driver_dom().callback_remove(self.id_dom, name, callback_id);
            drop.off();
        });

        get_driver_dom().callback_add(self.id_dom, name, callback_id);
        self.subscriptions.push(drop_event);
        self
    }

    fn install_callback<R: 'static>(
        &self,
        callback: Rc<Callback<R>>,
    ) -> Rc<dyn Fn() -> R + 'static> {
        let (callback, drop) = callback.subscribe();
        if let Some(drop) = drop {
            self.subscriptions.push(drop);
        }
        callback
    }

    fn install_callback1<T: 'static, R: 'static>(
        &self,
        callback: Rc<Callback1<T, R>>,
    ) -> Rc<dyn Fn(T) -> R + 'static> {
        let (callback, drop) = callback.subscribe();
        if let Some(drop) = drop {
            self.subscriptions.push(drop);
        }
        callback
    }
}

impl Drop for DomElement {
    fn drop(&mut self) {
        get_driver_dom().remove_node(self.id_dom);
    }
}

fn get_intersection_event(data: JsJson) -> Result<IntersectionEvent, String> {
    data.map_list(|mut params: JsJsonListDecoder| {
        let is_intersecting = params.get_bool("isIntersecting")?;
        let intersection_ratio = params.get_f64("intersectionRatio")?;
        let bounding_top = params.get_f64("boundingTop")?;
        let bounding_bottom = params.get_f64("boundingBottom")?;
        let bounding_height = params.get_f64("boundingHeight")?;
        params.expect_no_more()?;

        Ok(IntersectionEvent {
            is_intersecting,
            intersection_ratio,
            bounding_top,
            bounding_bottom,
            bounding_height,
        })
    })
}

/// The event as the driver sends it. The order MUST match `keyboard` in `callbackManager.ts`.
fn get_keyboard_event(data: JsJson) -> Result<KeyboardEvent, String> {
    data.map_list(|mut params: JsJsonListDecoder| {
        let key = params.get_string("key")?;
        let code = params.get_string("code")?;
        let alt_key = params.get_bool("altKey")?;
        let ctrl_key = params.get_bool("ctrlKey")?;
        let shift_key = params.get_bool("shiftKey")?;
        let meta_key = params.get_bool("metaKey")?;
        let repeat = params.get_bool("repeat")?;
        let is_composing = params.get_bool("isComposing")?;
        params.expect_no_more()?;

        Ok(KeyboardEvent {
            key,
            code,
            alt_key,
            ctrl_key,
            shift_key,
            meta_key,
            repeat,
            is_composing,
        })
    })
}
