use crate::{
    Computed, DomNode, EmbedDom, Reactive, ToComputed, Value,
    dev::command::{LocationSetMode, LocationTarget},
    driver_module::api::api_location,
    transaction,
};

/// Router based on path or hash part of current location.
///
/// The route follows the address from the moment the router is made, also while nothing reads it,
/// f. ex. before the login, when the app shows no page yet.
///
/// The app itself sets the address where it may write a [`Value`]: in an event handler, a timer, a
/// task of [`spawn`](crate::spawn) or the main function. Set in a computed, a `subscribe` callback
/// or a render closure, it changes, but the route of a history router stays at the one from before.
/// So a page that leads to another one, f. ex. to the login form, sets it in a spawned task.
///
/// Note: If you want your app to support dynamic mount point,
/// you should use method [Driver::route_to_public](crate::Driver::route_to_public)
/// which will always prefix your route with mount point.
///
/// ```rust
/// use vertigo::{dom, DomNode, get_driver, router::Router};
///
/// #[derive(Clone, PartialEq, Debug)]
/// pub enum Route {
///     Page1,
///     Page2,
///     NotFound,
/// }
///
/// impl Route {
///     pub fn new(path: &str) -> Route {
///         match path {
///             "" | "/" | "/page1" => Self::Page1,
///             "/page2" => Self::Page2,
///             _ => Self::NotFound,
///         }
///     }
/// }
///
/// impl std::fmt::Display for Route {
///     fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
///         let str = match self {
///             Self::Page1 => "/",
///             Self::Page2 => "/page2",
///             Self::NotFound => "/404",
///         };
///         f.write_str(&get_driver().route_to_public(str))
///     }
/// }
///
/// impl From<String> for Route {
///     fn from(url: String) -> Self {
///         Route::new(url.as_str())
///     }
/// }
///
/// #[derive(Clone)]
/// pub struct State {
///     route: Router<Route>,
/// }
///
/// impl State {
///     pub fn component() -> DomNode {
///         let route = Router::new_history_router();
///
///         let state = State {
///             route,
///         };
///
///         render(state)
///     }
/// }
///
/// fn render(state: State) -> DomNode {
///     dom! {
///         <div>
///             "..."
///         </div>
///     }
/// }
/// ```
#[derive(Clone, PartialEq)]
pub struct Router<T: Clone + ToString + From<String> + PartialEq + 'static> {
    location_target: LocationTarget,
    pub route: Computed<T>,
}

impl<T: Clone + ToString + From<String> + PartialEq + 'static> Router<T> {
    /// Create new Router which sets route value upon hash change in browser bar.
    /// If callback is provided then it is fired instead.
    pub fn new_hash_router() -> Router<T> {
        Self::new(false)
    }

    /// Create new Router which sets route value upon url change (works with browser history)
    pub fn new_history_router() -> Router<T> {
        Self::new(true)
    }

    fn new(use_history_api: bool) -> Self {
        let location_target = match use_history_api {
            false => LocationTarget::Hash,
            true => LocationTarget::History,
        };

        let value = Value::new(T::from(api_location().get_location(location_target)));

        // From the start, not only while something reads the route: an address set before that,
        // f. ex. in a menu next to the login form, would be lost
        let listening = api_location().on_change(location_target, {
            let value = value.clone();
            move |url: String| value.set(T::from(url))
        });

        // The route keeps the listener, not the router, as an app may hold `route` alone
        let value = value.to_computed();
        let route = Computed::from(move |context| {
            let _listening = &listening;
            value.get(context)
        });

        Self {
            location_target,
            route,
        }
    }

    /// Go to `route`, with a new entry in browser's history. A history router scrolls to the
    /// fragment of the route's address, if it has one, as [Driver::history_push](crate::Driver::history_push)
    /// does.
    ///
    /// Not for a computed, a `subscribe` callback or a render closure, see [`Router`].
    pub fn set(&self, route: T) {
        api_location().push_location(
            self.location_target,
            LocationSetMode::Push,
            &route.to_string(),
        );
    }

    fn change(&self, change_fn: impl FnOnce(&mut T)) {
        transaction(|ctx| {
            let mut value = self.get(ctx);
            change_fn(&mut value);
            self.set(value);
        });
    }
}

impl<T: Clone + PartialEq + ToString + From<String>> Reactive<T> for Router<T> {
    fn set(&self, value: T) {
        Router::set(self, value)
    }

    fn get(&self, context: &crate::Context) -> T {
        self.route.get(context)
    }

    fn change(&self, change_fn: impl FnOnce(&mut T)) {
        Router::change(self, change_fn)
    }
}

impl<T: Clone + PartialEq + ToString + From<String>> ToComputed<T> for Router<T> {
    fn to_computed(&self) -> Computed<T> {
        self.route.to_computed()
    }
}

impl<T: Clone + PartialEq + ToString + From<String>> EmbedDom for Router<T> {
    fn embed(self) -> DomNode {
        self.route.embed()
    }
}

impl<T: Clone + PartialEq + ToString + From<String>> Default for Router<T> {
    fn default() -> Self {
        Router::new(true)
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc, thread};
    use vertigo_macro::store;

    use crate::{
        Computed, DropResource,
        dev::command::LocationTarget,
        router::Router,
        tests::browser::{address_listeners, go_to},
        transaction,
    };

    /// The address itself.
    type Address = String;

    /// Reads the route as a page does, and keeps what it was given.
    fn show(route: &Computed<Address>) -> (Rc<RefCell<Vec<Address>>>, DropResource) {
        let shown = Rc::new(RefCell::new(Vec::new()));
        let page = route.clone().subscribe({
            let shown = shown.clone();
            move |route| shown.borrow_mut().push(route)
        });
        (shown, page)
    }

    /// A menu next to the login form: the page it leads to isn't there before the login. It then
    /// comes at once, and not after the one of the address from before.
    #[test]
    fn test_hears_of_an_address_set_before_anything_reads_the_route() {
        for (router, target) in [
            (
                Router::<Address>::new_history_router(),
                LocationTarget::History,
            ),
            (Router::<Address>::new_hash_router(), LocationTarget::Hash),
        ] {
            go_to(target, "/users");
            transaction(|context| assert_eq!(router.route.get(context), "/users"));

            let (shown, _page) = show(&router.route);
            assert_eq!(*shown.borrow(), ["/users"]);

            go_to(target, "/orders");
            assert_eq!(*shown.borrow(), ["/users", "/orders"]);
        }
    }

    /// As after a logout: the page is gone, and the next one is chosen before the login.
    #[test]
    fn test_hears_of_an_address_set_after_the_page_is_gone() {
        let router = Router::<Address>::new_history_router();
        let (_, page) = show(&router.route);
        go_to(LocationTarget::History, "/users");
        drop(page);

        go_to(LocationTarget::History, "/orders");
        let (shown, _page) = show(&router.route);
        assert_eq!(*shown.borrow(), ["/orders"]);
    }

    /// An app may keep the route alone.
    #[test]
    fn test_listens_as_long_as_the_route_is_held() {
        let route = Router::<Address>::new_history_router().route;
        go_to(LocationTarget::History, "/users");
        transaction(|context| assert_eq!(route.get(context), "/users"));
        assert_eq!(address_listeners(LocationTarget::History).len(), 1);

        drop(route);
        assert!(
            address_listeners(LocationTarget::History).is_empty(),
            "still listens"
        );
    }

    /// The state of an app, with a page showing it.
    #[store]
    fn app() -> Rc<(Router<Address>, DropResource)> {
        let router = Router::new_history_router();
        let (_, page) = show(&router.route);
        Rc::new((router, page))
    }

    /// As a test of an app does. The stores the router uses are made after the app's, so the thread
    /// takes them down before it. A panic then aborts the process, with all the other tests.
    #[test]
    fn test_a_thread_with_a_router_in_a_store_ends() {
        let ended = thread::spawn(|| drop(app())).join();
        assert!(ended.is_ok());
    }
}
