//! Server-pushed reactive collections over a single WebSocket.
//!
//! A caller subscribes with a [`WsQuery`] (a table + `where` clauses); the server
//! replies with an `Init` snapshot, then streams incremental `Set` / `Delete` frames
//! (optionally wrapped in `Batch`) as the underlying rows change. Each subscription is
//! reconciled into a key→row map and surfaced as a single reactive
//! [`WsCollection::items_sorted`] (`Computed<Option<Vec<T>>>`) the UI binds to —
//! `None` while the first snapshot is in flight, `Some(rows)` once loaded.
//!
//! This is the *server-driven* sibling of [`LazyListCache`](crate::LazyListCache):
//! where `LazyListCache` is built around client-initiated optimistic CRUD, here the
//! server owns the data and pushes every change down the socket. One [`WsSocket`] (one
//! connection) multiplexes many subscriptions, routing each frame to the right
//! collection by `query_id`. Subscriptions are reference-counted by [`DropResource`]:
//! the keepalive lives inside the `Computed`, so a collection unsubscribes
//! automatically when it is dropped, and all live subscriptions are re-sent on
//! reconnect.
//!
//! See the [guide](crate::guides::websocket_collection) for a worked example.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

use vertigo_macro::bind;

use crate::{
    Computed, DropResource, JsJsonDeserialize, Value, WebsocketConnection, WebsocketMessage,
    dev::ValueMut, get_driver, reactive::on_after_transaction, spawn,
    websocket_collection::ws_message_from::WsMessageData,
};

mod types;
mod ws_message_from;
mod ws_message_to;

pub use types::{CollectionWhereValue, IntoCollectionWhereValue, WsQuery};
pub use ws_message_from::{WsMessageKind, WsServerMessageFrom};

use self::{types::WebsocketQueryId, ws_message_to::WsClientMessageTo};

/// Callback invoked for each server frame routed to a subscription.
pub type Callback = Rc<dyn Fn(WsServerMessageFrom)>;

/// Supplies the auth token sent with every `Subscribe`.
///
/// Invoked when a subscription is made, and again for the live ones on reconnect, so it should
/// read the *current* token from wherever the app keeps it.
///
/// Return `None` as long as there is no token, f. ex. before the user logs in. The subscriptions
/// wait then, and it is invoked again after each [`transaction`](crate::transaction) until it
/// gives one - so with the token in a [`Value`], they go out as soon as it is set. Asked that
/// often, it should only read the token: a refresh of it started from here, f. ex., would start
/// again after each transaction.
///
/// ```rust
/// use std::rc::Rc;
/// use vertigo::{Value, WsSocket, bind, transaction};
///
/// let token = Value::new(None::<String>);
///
/// let socket = WsSocket::new(
///     "wss://example.com/ws",
///     Rc::new(bind!(token, || transaction(|context| token.get(context)))),
/// );
///
/// // The user logs in
/// token.set(Some("abc".to_string()));
/// ```
///
/// If the server requires no authentication, use `Rc::new(|| Some(String::new()))`: with `None`
/// they would wait forever.
pub type AuthTokenProvider = Rc<dyn Fn() -> Option<String>>;

struct Subscription {
    query: WsQuery,
    callback: Callback,
    /// Its place in the order the subscriptions were made, which `live` doesn't keep.
    made: u64,
}

thread_local! {
    /// Whether an [`AuthTokenProvider`] is being asked.
    static ASKING_FOR_TOKEN: Cell<bool> = const { Cell::new(false) };
}

/// The subscriptions of a [`WsSocket`], shared with the handler of its connection.
struct Subscriptions {
    live: ValueMut<HashMap<WebsocketQueryId, Subscription>>,
    /// The ones the server hasn't been told of on this connection, in the order they were made.
    to_send: ValueMut<Vec<WebsocketQueryId>>,
    /// `None` while the socket is down.
    connection: ValueMut<Option<WebsocketConnection>>,
    auth: AuthTokenProvider,
    /// Calls [`Self::send_waiting`] after each transaction, while they wait for a token.
    token_watch: ValueMut<Option<DropResource>>,
    /// How many have been made, see [`Subscription::made`].
    made: Cell<u64>,
}

impl Subscriptions {
    fn new(auth: AuthTokenProvider) -> Rc<Self> {
        Rc::new(Self {
            live: ValueMut::new(HashMap::new()),
            to_send: ValueMut::new(Vec::new()),
            connection: ValueMut::new(None),
            auth,
            token_watch: ValueMut::new(None),
            made: Cell::new(0),
        })
    }

    fn add(self: &Rc<Self>, query: WsQuery, callback: Callback) -> WebsocketQueryId {
        let query_id = WebsocketQueryId::next();
        let made = self.made.get();
        self.made.set(made + 1);
        let subscription = Subscription {
            query,
            callback,
            made,
        };
        self.live
            .change(|live| live.insert(query_id.clone(), subscription));
        self.to_send
            .change(|to_send| to_send.push(query_id.clone()));
        self.send_after_event();
        query_id
    }

    fn remove(&self, query_id: WebsocketQueryId) {
        self.live.change(|live| live.remove(&query_id));

        let waits = self.to_send.change(|to_send| {
            let at = to_send.iter().position(|waiting| *waiting == query_id);
            at.map(|at| to_send.remove(at)).is_some()
        });

        // The server has nothing to forget if it was never told, nor on a connection that is gone
        if !waits && let Some(connection) = self.connection.get() {
            connection.send(WsClientMessageTo::unsubscribe(query_id));
        }
    }

    /// The server knows none of the subscriptions on a new connection.
    fn connected(self: &Rc<Self>, connection: WebsocketConnection) {
        self.connection.set(Some(connection));

        let mut all = self.live.map(|live| {
            live.iter()
                .map(|(query_id, subscription)| (subscription.made, query_id.clone()))
                .collect::<Vec<_>>()
        });
        all.sort_unstable_by_key(|(made, _)| *made);
        self.to_send
            .set(all.into_iter().map(|(_, query_id)| query_id).collect());

        self.send_after_event();
    }

    /// Once the event is over, as a subscription may be made in the middle of a render, or in
    /// the transaction that sets the token.
    fn send_after_event(self: &Rc<Self>) {
        let subscriptions = self.clone();
        spawn(async move { subscriptions.send_waiting() });
    }

    /// Sends `Subscribe` for the ones waiting in `to_send`, or, when there is no token for them
    /// yet, comes back to it after each transaction.
    fn send_waiting(self: &Rc<Self>) {
        let connection = match self.connection.get() {
            Some(connection) if !self.to_send.map(Vec::is_empty) => connection,
            _ => {
                self.token_watch.set(None);
                return;
            }
        };

        // The app mostly reads the token in a transaction, after which every watch comes here
        if ASKING_FOR_TOKEN.replace(true) {
            return;
        }
        let token = (self.auth)();
        ASKING_FOR_TOKEN.set(false);

        let Some(token) = token else {
            self.watch_for_token();
            return;
        };
        self.token_watch.set(None);

        for query_id in self.to_send.change(std::mem::take) {
            let query = self
                .live
                .map(|live| live.get(&query_id).map(|live| live.query.clone()));
            if let Some(query) = query {
                connection.send(WsClientMessageTo::subscribe(query_id, token.clone(), query));
            }
        }
    }

    fn watch_for_token(self: &Rc<Self>) {
        if self.token_watch.map(Option::is_some) {
            return;
        }

        log::info!("ws-collection - no auth token yet, subscribing once there is one");

        let subscriptions = Rc::downgrade(self);
        self.token_watch.set(Some(on_after_transaction(move || {
            if let Some(subscriptions) = subscriptions.upgrade() {
                subscriptions.send_waiting();
            }
        })));
    }
}

/// One WebSocket connection shared across every subscription.
///
/// Construct once with [`WsSocket::new`] (commonly behind a [`store`](crate::store)
/// singleton so the whole app shares a single connection) and pass it to each
/// [`WsCollection`]. It owns the connection, keeps the set of live subscriptions keyed
/// by `query_id`, and on (re)connect re-sends a `Subscribe` for each one so collections
/// survive a dropped socket transparently.
pub struct WsSocket {
    _drop: DropResource,
    subscriptions: Rc<Subscriptions>,
}

impl WsSocket {
    /// Opens a connection to `url` and returns a handle ready to [`subscribe`](Self::subscribe).
    ///
    /// `auth` is consulted for the token sent with every `Subscribe` (see
    /// [`AuthTokenProvider`]). The connection is reconnected by the driver; every live
    /// subscription is re-sent automatically when it comes back up.
    pub fn new(url: impl Into<String>, auth: AuthTokenProvider) -> Self {
        Self::new_internal(url.into(), auth, None)
    }

    /// Like `new`, but sets a callback for error messages from the server.
    pub fn new_with_error_cb(
        url: impl Into<String>,
        auth: AuthTokenProvider,
        error_cb: impl Fn(WsMessageData) + 'static,
    ) -> Self {
        Self::new_internal(url.into(), auth, Some(Rc::new(error_cb)))
    }

    fn new_internal(
        url: String,
        auth: AuthTokenProvider,
        error_cb: Option<Rc<dyn Fn(WsMessageData)>>,
    ) -> Self {
        let subscriptions = Subscriptions::new(auth);

        let websocket = get_driver().websocket(
            url.as_str(),
            bind!(subscriptions, error_cb, |message| {
                match message {
                    WebsocketMessage::Connection(connection) => {
                        log::info!("ws-collection - connection ...");
                        subscriptions.connected(connection);
                    }
                    WebsocketMessage::Message(message) => {
                        // Tolerant: a single undecodable frame (e.g. server/client protocol
                        // drift) is logged and skipped — connection and other subscriptions live on.
                        let parsed = match WsServerMessageFrom::from_js_json(message) {
                            Ok(p) => p,
                            Err(err) => {
                                log::error!("ws-collection - skipping undecodable frame: {err}");
                                return;
                            }
                        };
                        dispatch(&subscriptions, parsed, &error_cb);
                    }
                    WebsocketMessage::Binary(_) => {
                        log::error!("ws-collection - skipping a binary frame");
                    }
                    WebsocketMessage::Close(close) => {
                        log::info!("ws-collection - close {} ...", close.code);
                        subscriptions.connection.set(None);
                    }
                }
            }),
        );

        // The subscriptions may outlive the socket, with nothing to send any more
        let drop = DropResource::new(bind!(subscriptions, || {
            websocket.off();
            subscriptions.connection.set(None);
        }));

        Self {
            _drop: drop,
            subscriptions,
        }
    }

    /// Registers a subscription for `query` and starts receiving frames.
    ///
    /// `callback` is invoked for every `Init` / `Set` / `Delete` frame routed to this
    /// subscription's `query_id`. Returns a [`DropResource`] that owns the
    /// subscription: drop it to send an `Unsubscribe` and stop receiving updates - or nothing,
    /// when its `Subscribe` hasn't gone yet.
    /// Higher-level callers normally use [`WsCollection`] rather than this directly.
    pub fn subscribe(&self, query: WsQuery, callback: Callback) -> DropResource {
        let query_id = self.subscriptions.add(query, callback);

        let subscriptions = self.subscriptions.clone();
        DropResource::new(move || subscriptions.remove(query_id))
    }
}

/// Routes a parsed server message. `Batch` is unwrapped recursively (each inner message
/// re-enters here); `Message` is logged at the socket level (not delivered to subscriptions);
/// `Init`/`Set`/`Delete` are dispatched to the matching subscription's callback by `query_id`.
fn dispatch(
    subscriptions: &Subscriptions,
    parsed: WsServerMessageFrom,
    error_cb: &Option<Rc<dyn Fn(WsMessageData)>>,
) {
    match parsed {
        WsServerMessageFrom::Batch(items) => {
            for item in items {
                dispatch(subscriptions, item, error_cb);
            }
        }
        WsServerMessageFrom::Message(data) => match data.kind {
            WsMessageKind::Error => {
                if let Some(cb) = error_cb {
                    cb(data)
                } else {
                    log::error!(
                        "ws-collection - server reported error (query_id={:?}): {}",
                        data.query_id,
                        data.message,
                    );
                }
            }
            WsMessageKind::Log => log::info!(
                "ws-collection - server log (query_id={:?}): {}",
                data.query_id,
                data.message,
            ),
        },
        other => {
            let Some(query_id) = other.query_id() else {
                return;
            };
            // Called with the map let go of, as it may end its own subscription
            let callback = subscriptions
                .live
                .map(|live| live.get(&query_id).map(|live| live.callback.clone()));
            match callback {
                Some(callback) => callback(other),
                None => log::warn!("ws-collection - no subscription for query_id={query_id:?}"),
            }
        }
    }
}

fn map_to_sorted_vec<T: Clone>(opt: Option<HashMap<String, T>>) -> Option<Vec<T>> {
    opt.map(|map| {
        let mut entries: Vec<(String, T)> = map.into_iter().collect();
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        entries.into_iter().map(|(_, v)| v).collect()
    })
}

/// Reconciles an incoming `Set` model (`new`) against the previously stored one
/// (`prev`), returning the model to store. The default merge simply returns
/// `new` (full replacement); callers can opt into a custom merge via
/// [`WsCollection::new_with_merge`] to carry forward fields that live updates
/// omit (e.g. an image URL only present in the initial snapshot).
pub type MergeFn<T> = Rc<dyn Fn(T, &T) -> T>;

fn default_merge<T>() -> MergeFn<T> {
    Rc::new(|new, _prev| new)
}

/// A single server-pushed subscription reconciled into a reactive list.
///
/// Wraps one [`WsSocket::subscribe`] and folds its `Init`/`Set`/`Delete` frames into a
/// key→row map, exposed as [`items_sorted`](Self::items_sorted). The socket
/// subscription is kept alive by a [`DropResource`] captured inside the
/// `items_sorted` `Computed`, so callers typically destructure the struct and keep
/// only `items_sorted` — the subscription lives exactly as long as that `Computed`.
///
/// Pick a constructor by how the query is supplied:
/// - [`new`](Self::new) / [`new_with_merge`](Self::new_with_merge) — a fixed,
///   long-lived query known up front.
/// - [`empty`](Self::empty) + [`set_query`](Self::set_query) — the query changes over
///   time (e.g. a filter); each swap clears the list back to loading (`None`).
/// - [`extend_query`](Self::extend_query) — swap the query *without* clearing, so the
///   current rows stay visible until the new snapshot lands (e.g. growing a page).
pub struct WsCollection<T: Clone + PartialEq + 'static> {
    /// Snapshot of the current rows as a vector sorted by key — stable ordering
    /// across re-issues so callers comparing `PartialEq` see consistent results.
    /// `None` until the first `Init` snapshot arrives (i.e. the loading state).
    pub items_sorted: Computed<Option<Vec<T>>>,
    socket: Rc<WsSocket>,
    state: Value<Option<HashMap<String, T>>>,
    active_drop: Rc<RefCell<Option<DropResource>>>,
    merge: MergeFn<T>,
}

impl<T: Clone + PartialEq + JsJsonDeserialize + 'static> WsCollection<T> {
    /// Static, long-lived subscription. Callers commonly destructure the
    /// struct and keep only `items_sorted`; the `DropResource` is captured by
    /// the `map` closure so it stays alive for as long as the Computed (and
    /// thus the underlying socket subscribe) does.
    pub fn new(socket: Rc<WsSocket>, query: WsQuery) -> Self {
        Self::new_with_merge(socket, query, default_merge())
    }

    /// Like [`Self::new`], but reconciles each `Set` against the previously
    /// stored row via `merge` instead of replacing it outright. Used where live
    /// updates omit fields present at init (e.g. an image only sent in the snapshot).
    pub fn new_with_merge(socket: Rc<WsSocket>, query: WsQuery, merge: MergeFn<T>) -> Self {
        let state: Value<Option<HashMap<String, T>>> = Value::new(None);
        let keepalive = socket.subscribe(
            query,
            Self::make_message_callback(state.clone(), merge.clone()),
        );
        let items_sorted = state.clone().map(move |opt| {
            let _ = &keepalive;
            map_to_sorted_vec(opt)
        });
        Self {
            items_sorted,
            socket,
            state,
            active_drop: Rc::new(RefCell::new(None)),
            merge,
        }
    }

    /// Construct with no active subscription. Caller must hold the struct
    /// alive (e.g. inside an `Rc`) and invoke [`Self::set_query`] to start
    /// receiving rows; the socket subscribe lives as long as the struct.
    pub fn empty(socket: Rc<WsSocket>) -> Self {
        let state: Value<Option<HashMap<String, T>>> = Value::new(None);
        let items_sorted = state.clone().map(map_to_sorted_vec);
        Self {
            items_sorted,
            socket,
            state,
            active_drop: Rc::new(RefCell::new(None)),
            merge: default_merge(),
        }
    }

    /// Replace the active subscription with one driven by `query`. Only valid
    /// for collections built via [`Self::empty`]; the row map is cleared back
    /// to `None` (loading) when actually re-issuing, and live `Set`/`Delete`
    /// updates resume once the new `Init` arrives.
    pub fn set_query(&self, query: WsQuery) {
        let had_previous = self.active_drop.replace(None).is_some();
        if had_previous {
            self.state.set(None);
        }
        let drop = self.socket.subscribe(
            query,
            Self::make_message_callback(self.state.clone(), self.merge.clone()),
        );
        self.active_drop.replace(Some(drop));
    }

    /// Replace the active subscription with `query` without resetting `state`
    /// to `None`. The current row map stays visible until the new `Init` lands
    /// and replaces it — used by pagination so growing the window doesn't
    /// flash the list to a loading state.
    pub fn extend_query(&self, query: WsQuery) {
        self.active_drop.replace(None);
        let drop = self.socket.subscribe(
            query,
            Self::make_message_callback(self.state.clone(), self.merge.clone()),
        );
        self.active_drop.replace(Some(drop));
    }

    fn make_message_callback(
        state: Value<Option<HashMap<String, T>>>,
        merge: MergeFn<T>,
    ) -> Callback {
        Rc::new(move |message| match message {
            WsServerMessageFrom::Init(data) => {
                let mut map = HashMap::new();
                for item in data.list {
                    match crate::from_json::<T>(item.model) {
                        Ok(model) => {
                            map.insert(item.id, model);
                        }
                        Err(err) => {
                            log::error!("ws-collection - init: skip row id={:?}: {err}", item.id);
                        }
                    }
                }
                state.set(Some(map));
            }
            WsServerMessageFrom::Set(data) => match crate::from_json::<T>(data.model) {
                Ok(model) => {
                    let merge = merge.clone();
                    state.change(move |opt| {
                        let map = opt.get_or_insert_with(HashMap::new);
                        let merged = match map.get(&data.model_id) {
                            Some(prev) => (merge)(model, prev),
                            None => model,
                        };
                        map.insert(data.model_id, merged);
                    });
                }
                Err(err) => {
                    log::error!("ws-collection - set: could not decode model: {err}");
                }
            },
            WsServerMessageFrom::Delete(data) => {
                state.change(|opt| {
                    if let Some(map) = opt {
                        map.remove(&data.model_id);
                    }
                });
            }
            WsServerMessageFrom::Batch(_) | WsServerMessageFrom::Message(_) => {}
        })
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::{
        ws_message_from::{WsInitData, WsInitDataModel},
        *,
    };
    use crate::{
        AutoJsJson, JsJsonSerialize, from_json,
        tests::browser::{Websocket, settle},
        to_json, transaction,
    };

    type Token = Value<Option<String>>;

    /// A socket taking its token from `token`, and the connection of the browser, not there yet.
    fn socket_with(token: &Token) -> (Rc<WsSocket>, Websocket) {
        let token = token.clone();
        let socket = WsSocket::new(
            "wss://example.com/ws",
            Rc::new(move || transaction(|context| token.get(context))),
        );
        (Rc::new(socket), Websocket::opened())
    }

    fn subscribe(socket: &WsSocket, table: &str) -> DropResource {
        socket.subscribe(WsQuery::and(table), Rc::new(|_| {}))
    }

    /// What has gone to the server since the last call.
    fn sent(websocket: &Websocket) -> Vec<String> {
        websocket
            .sent()
            .into_iter()
            .map(|message| match from_json::<WsClientMessageTo>(message) {
                Ok(WsClientMessageTo::Subscribe { auth, query, .. }) => {
                    format!("subscribe {} as {auth}", query.table)
                }
                Ok(WsClientMessageTo::Unsubscribe { .. }) => "unsubscribe".to_string(),
                Err(err) => panic!("not a message to the server: {err}"),
            })
            .collect()
    }

    #[test]
    fn a_subscription_waits_for_the_token() {
        let token = Token::new(None);
        let (socket, websocket) = socket_with(&token);
        websocket.connect();

        let _items = subscribe(&socket, "items");
        let _users = subscribe(&socket, "users");
        assert!(sent(&websocket).is_empty());

        token.set(Some("abc".to_string()));
        assert_eq!(
            sent(&websocket),
            ["subscribe items as abc", "subscribe users as abc"],
            "in the order they were made"
        );

        // Once there is a token, one made later doesn't wait
        let _orders = subscribe(&socket, "orders");
        assert_eq!(sent(&websocket), ["subscribe orders as abc"]);
    }

    /// The usual start: the collections are made before the socket connects.
    #[test]
    fn a_connection_gets_the_subscriptions_in_the_order_they_were_made() {
        let (socket, websocket) = socket_with(&Token::new(Some("abc".to_string())));
        let tables = ["a", "b", "c", "d", "e", "f", "g", "h"];
        let _all = tables.map(|table| subscribe(&socket, table));
        let expected = tables.map(|table| format!("subscribe {table} as abc"));

        websocket.connect();
        assert_eq!(sent(&websocket), expected);

        websocket.disconnect();
        websocket.connect();
        assert_eq!(sent(&websocket), expected, "on the next connection too");
    }

    /// The server answers each `Subscribe` sent since the last call with one row, `model`.
    fn answer_with_row(websocket: &Websocket, model: impl JsJsonSerialize + Clone) {
        for message in websocket.sent() {
            let Ok(WsClientMessageTo::Subscribe { query_id, .. }) = from_json(message) else {
                panic!("expected a subscribe");
            };
            let row = WsInitDataModel {
                id: "1".to_string(),
                model: to_json(model.clone()),
            };
            websocket.receive(to_json(WsServerMessageFrom::Init(WsInitData {
                query_id,
                list: vec![row],
            })));
        }
    }

    /// A collection shown before the login.
    #[test]
    fn a_collection_loads_once_the_token_is_there() {
        #[derive(Clone, Debug, PartialEq, AutoJsJson)]
        struct Item {
            name: String,
        }
        let item = Item {
            name: "One".to_string(),
        };

        let token = Token::new(None);
        let (socket, websocket) = socket_with(&token);
        websocket.connect();
        let items = WsCollection::<Item>::new(socket.clone(), WsQuery::and("items")).items_sorted;
        let _shown = items.clone().subscribe(|_| {});
        transaction(|context| assert_eq!(items.get(context), None));

        token.set(Some("abc".to_string()));
        answer_with_row(&websocket, item.clone());
        transaction(|context| assert_eq!(items.get(context), Some(vec![item])));
    }

    #[test]
    fn a_callback_may_end_its_own_subscription() {
        let (socket, websocket) = socket_with(&Token::new(Some("abc".to_string())));
        websocket.connect();

        let subscription = Rc::new(RefCell::new(None));
        let ends_itself = {
            let subscription = subscription.clone();
            move |_| drop(subscription.take())
        };
        subscription.replace(Some(
            socket.subscribe(WsQuery::and("items"), Rc::new(ends_itself)),
        ));

        answer_with_row(&websocket, 1);
        assert!(subscription.borrow().is_none());
        assert_eq!(sent(&websocket), ["unsubscribe"]);
    }

    #[test]
    fn a_subscription_dropped_while_it_waits_is_never_sent() {
        let token = Token::new(None);
        let (socket, websocket) = socket_with(&token);
        websocket.connect();

        let items = subscribe(&socket, "items");
        assert!(sent(&websocket).is_empty());
        drop(items);

        token.set(Some("abc".to_string()));
        assert!(sent(&websocket).is_empty(), "nor is an unsubscribe");
    }

    #[test]
    fn a_subscription_dropped_in_the_event_it_was_made_in_is_never_sent() {
        let token = Token::new(Some("abc".to_string()));
        let (socket, websocket) = socket_with(&token);
        websocket.connect();

        drop(subscribe(&socket, "items"));
        assert!(sent(&websocket).is_empty());

        let users = subscribe(&socket, "users");
        assert_eq!(sent(&websocket), ["subscribe users as abc"]);
        drop(users);
        assert_eq!(sent(&websocket), ["unsubscribe"]);
    }

    #[test]
    fn each_connection_gets_every_subscription_once() {
        let token = Token::new(None);
        let (socket, websocket) = socket_with(&token);
        let _items = subscribe(&socket, "items");

        // The first connection ends with the token still not there
        websocket.connect();
        assert!(sent(&websocket).is_empty());
        websocket.disconnect();
        websocket.connect();
        assert!(sent(&websocket).is_empty());

        token.set(Some("abc".to_string()));
        assert_eq!(sent(&websocket), ["subscribe items as abc"]);

        // And then with the token there is at the time
        token.set(Some("def".to_string()));
        assert!(sent(&websocket).is_empty());
        websocket.disconnect();
        websocket.connect();
        assert_eq!(sent(&websocket), ["subscribe items as def"]);
    }

    #[test]
    fn a_token_that_comes_with_the_connection_down_waits_for_the_next_one() {
        let token = Token::new(None);
        let (socket, websocket) = socket_with(&token);
        websocket.connect();
        let _items = subscribe(&socket, "items");
        assert!(sent(&websocket).is_empty());

        websocket.disconnect();
        token.set(Some("abc".to_string()));
        assert!(sent(&websocket).is_empty(), "there is nobody to send it to");

        websocket.connect();
        assert_eq!(sent(&websocket), ["subscribe items as abc"]);
    }

    #[test]
    fn a_socket_dropped_leaves_nothing_to_send() {
        let token = Token::new(None);
        let (socket, websocket) = socket_with(&token);
        websocket.connect();
        let items = subscribe(&socket, "items");
        settle();

        drop(socket);
        token.set(Some("abc".to_string()));
        drop(items);
        assert!(sent(&websocket).is_empty());
    }

    /// The provider is the app's code, asked after each transaction - but only while something
    /// waits for the token.
    #[test]
    fn the_token_is_asked_for_only_while_something_waits_for_it() {
        let token = Token::new(None);
        let asked = Rc::new(Cell::new(0));
        // Two sockets, as each read of the token is a transaction, after which both would ask
        let [(socket, websocket), (other_socket, other_websocket)] = [(), ()].map(|_| {
            let token = token.clone();
            let asked = asked.clone();
            let socket = WsSocket::new(
                "wss://example.com/ws",
                Rc::new(move || {
                    asked.set(asked.get() + 1);
                    transaction(|context| token.get(context))
                }),
            );
            let websocket = Websocket::opened();
            websocket.connect();
            (socket, websocket)
        });

        let something = Value::new(0);
        let asked_after_transaction = || {
            settle();
            let before = asked.get();
            something.change(|value| *value += 1);
            asked.get() - before
        };

        assert_eq!(asked_after_transaction(), 0, "nothing to subscribe");

        let items = subscribe(&socket, "items");
        assert_eq!(asked_after_transaction(), 1);
        let _others = subscribe(&other_socket, "others");
        assert_eq!(asked_after_transaction(), 2, "once for each socket");

        drop(items);
        assert_eq!(asked_after_transaction(), 1, "gone with the subscription");

        let _items = subscribe(&socket, "items");
        settle();
        token.set(Some("abc".to_string()));
        assert_eq!(sent(&websocket), ["subscribe items as abc"]);
        assert_eq!(sent(&other_websocket), ["subscribe others as abc"]);
        assert_eq!(
            asked_after_transaction(),
            0,
            "they have what they waited for"
        );
    }
}
