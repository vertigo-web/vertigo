use std::{collections::HashSet, rc::Rc};

use crate::{
    Computed, Context, DomNode, JsJsonDeserialize, RequestResponse, Resource, Value,
    driver_module::api::api_fetch_cache,
    fetch::{
        cache_value::{CacheValue, fetch_with_current_token, get_unique_id},
        request_builder::{RequestBuilder, ResponseBody},
    },
    get_driver,
    render::collection::CollectionKey,
    struct_mut::{HashMapMut, ValueMut},
    transaction,
};

/// Outcome of parsing a response body: `None` to ignore the response (e.g. wrong
/// status), `Some(Ok(value))` on success, or `Some(Err(message))` on a parse error.
pub type MapResponse<V> = Option<Result<V, String>>;
/// Builds the [`RequestBuilder`] used to fetch a single item identified by `K`.
pub type ItemRequestCallback<K> = Rc<dyn Fn(&K) -> RequestBuilder>;
/// Parses an HTTP status and body into a [`MapResponse`] for a value of type `V`.
pub type MapResponseCallback<V> = Rc<dyn Fn(u32, ResponseBody) -> MapResponse<V>>;
/// A single list element exposed as its own reactive [`Computed`], yielding
/// `None` when the item is absent or filtered out. See [`LazyListCache::granular`].
pub type GranularItem<T> = Computed<Option<T>>;
/// The result of [`LazyListCache::granular`]: a [`Resource`] wrapping the list of
/// per-item reactive [`GranularItem`]s.
pub type GranularList<T> = Resource<Rc<Vec<GranularItem<T>>>>;

/// Per-item storage holding the server-provided original and an optional optimistic override.
pub struct ListItem<V: Clone + PartialEq + 'static> {
    pub original: Value<V>,
    /// `None` = no active override;
    /// `Some(None)` = optimistically removed;
    /// `Some(Some(v))` = optimistic override in effect.
    pub override_val: Value<Option<Option<V>>>,
}

impl<V: Clone + PartialEq + 'static> ListItem<V> {
    fn new(value: V) -> Self {
        ListItem {
            original: Value::new(value),
            override_val: Value::new(None),
        }
    }
}

#[derive(Clone, PartialEq)]
enum ListCacheState {
    Uninitialized,
    Loading,
    Ready,
    Error(String),
}

/// A lazy cache for lists that stores items in an ordered dict `T::Key -> ListItem<T::Value>`.
///
/// Each item has a reactive `original` (from the server) and an optional `override_val`
/// (from [`optimistically_set_item`](LazyListCache::optimistically_set_item)). All reads —
/// [`get`](LazyListCache::get), [`granular`](LazyListCache::granular) and
/// [`get_by_key`](LazyListCache::get_by_key) — are override-aware: they return the override
/// when active, otherwise the server-confirmed original.
///
/// `T` is a marker type implementing [`CollectionKey`].
///
/// See [Lazy List](https://github.com/vertigo-web/vertigo/blob/optimistic-update/demo/app/src/app/lazy_list/state.rs) example in the demo.
///
/// ## State transitions
///
/// ```text
/// UPDATE FLOW -- editing a server-confirmed item (key=2)
///
///  ┌────────────────────────────────┐
///  │ keys: ..2..                    │
///  │ orig=v0, override=None         │
///  │ placeholder: empty             │
///  └────────────────────────────────┘
///                  │
///                  │ optimistically_set_item
///                  ▼
///  ┌────────────────────────────────┐
///  │ keys: ..2..                    │
///  │ orig=v0, override=Some(v1)     │
///  │ placeholder: empty             │
///  └────────────────────────────────┘
///          │                   │
///    update_item            rollback
///     (success)              (failure)
///          │                   │
///          ▼                   ▼
///  ┌──────────────────┐  ┌──────────────────┐
///  │ keys: ..2..      │  │ keys: ..2..      │
///  │ orig=v1          │  │ orig=v0          │
///  │ override=None    │  │ override=None    │
///  │ placeholder: -   │  │ placeholder: -   │
///  └──────────────────┘  └──────────────────┘
///
///
/// CREATE FLOW -- new item, temp id=0, server assigns id=42
///
///  ┌────────────────────────────────┐
///  │ keys: 1 2 3                    │
///  │ placeholder: empty             │
///  └────────────────────────────────┘
///                  │
///                  │ optimistically_set_item
///                  ▼
///  ┌──────────────────────────────────────┐
///  │ keys: 1 2 3 0                        │
///  │ orig=draft, override=Some(draft)     │
///  │ placeholder: 0                       │
///  └──────────────────────────────────────┘
///          │                            │
///  update_item_with_old_key         rollback
///        (success)                  (failure)
///          │                            │
///          ▼                            ▼
///  ┌──────────────────────┐  ┌──────────────────┐
///  │ keys: 1 2 3 42       │  │ keys: 1 2 3      │
///  │ orig=saved           │  │ placeholder: -   │
///  │ override=None        │  └──────────────────┘
///  │ placeholder: -       │
///  └──────────────────────┘
/// ```
pub struct LazyListCache<T: CollectionKey + 'static> {
    id: u64,
    state: CacheValue<ListCacheState>,
    /// Insertion-ordered list of currently-visible keys: keys from the last server response plus
    /// any keys that were inserted optimistically and have not been rolled back. Reactive, so
    /// consumers (e.g. [`granular`](LazyListCache::granular)) re-evaluate when items are added,
    /// removed, or re-keyed via mutation methods. Shared, as every reader of a single row
    /// ([`get_by_key`](LazyListCache::get_by_key)) reads it too.
    keys: Value<Rc<Vec<T::Key>>>,
    /// Per-item reactive data, keyed for O(1) lookup.
    items: Rc<HashMapMut<T::Key, ListItem<T::Value>>>,

    /// Request for the list
    list_request: Rc<RequestBuilder>,
    /// If request for the list is queued
    list_queued: Rc<ValueMut<bool>>,
    /// If a forced update came while `list_queued`
    list_again: Rc<ValueMut<bool>>,
    /// Map response for the list
    list_map_response: MapResponseCallback<Vec<T::Value>>,

    /// Request for the items
    item_request: Option<ItemRequestCallback<T::Key>>,
    /// If request for particular item is queued
    item_queued: Rc<HashMapMut<T::Key, ()>>,
    /// Map response for the items
    item_map_response: Option<MapResponseCallback<T::Value>>,

    /// Keys that exist only as optimistic placeholders (not yet confirmed by the server).
    /// [`rollback`](LazyListCache::rollback) fully removes these instead of merely clearing
    /// the override, so a failed create doesn't leave its draft visible in the list.
    optimistic_placeholders: Rc<HashMapMut<T::Key, ()>>,

    /// When a row was last saved, deleted or fetched alone, by [`get_unique_id`]. Kept only for
    /// the answers still to come, see [`changed_since`](Self::changed_since).
    changed: Rc<HashMapMut<T::Key, u64>>,
}

impl<T: CollectionKey> std::fmt::Debug for LazyListCache<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LazyListCache")
            .field("id", &self.id)
            .finish()
    }
}

impl<T: CollectionKey> Clone for LazyListCache<T> {
    fn clone(&self) -> Self {
        LazyListCache {
            id: self.id,
            state: self.state.clone(),
            keys: self.keys.clone(),
            items: self.items.clone(),
            list_queued: self.list_queued.clone(),
            list_again: self.list_again.clone(),
            list_request: self.list_request.clone(),
            list_map_response: self.list_map_response.clone(),
            item_request: self.item_request.clone(),
            item_map_response: self.item_map_response.clone(),
            item_queued: self.item_queued.clone(),
            optimistic_placeholders: self.optimistic_placeholders.clone(),
            changed: self.changed.clone(),
        }
    }
}

impl<T: CollectionKey> PartialEq for LazyListCache<T> {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl<T: CollectionKey> LazyListCache<T> {
    /// Create a cache from a list-endpoint `request` and a `map_response` parser.
    ///
    /// The cache starts `Uninitialized` and fetches lazily on the first read
    /// ([`get`](Self::get) / [`get_by_key`](Self::get_by_key) / [`granular`](Self::granular)).
    /// When the server already fetched the list while rendering the page, a cache created during
    /// the first render starts with that response instead, so hydration renders the same list
    /// without fetching it again. One created later fetches, as the list may have changed since.
    /// Usually constructed via [`RequestBuilder::lazy_list_cache`](crate::RequestBuilder::lazy_list_cache);
    /// add per-item fetching with [`with_item_fetch`](Self::with_item_fetch).
    pub fn new(
        request: RequestBuilder,
        map_response: impl Fn(u32, ResponseBody) -> MapResponse<Vec<T::Value>> + 'static,
    ) -> Self {
        let list_map_response: MapResponseCallback<Vec<T::Value>> = Rc::new(map_response);
        let items = Rc::new(HashMapMut::new());
        let optimistic_placeholders = Rc::new(HashMapMut::new());
        let changed = Rc::new(HashMapMut::new());

        // The initial values are passed to `Value::new` rather than set afterwards, as `new` can be
        // called inside a computed or a render, where setting a value is not allowed.
        let (state, keys) = {
            // As it is sent, so that a cache with a token doesn't start with what a guest was given
            let ssr_request = transaction(|context| request.clone().to_request_context(context));

            match api_fetch_cache().get_response(&ssr_request) {
                Some(response) => {
                    match RequestResponse::new(ssr_request, response)
                        .into(list_map_response.as_ref())
                    {
                        Ok(new_items) => {
                            let keys = new_items.iter().map(T::get_key).collect::<Vec<_>>();
                            for item in new_items {
                                items.insert(T::get_key(&item), ListItem::new(item));
                            }
                            (ListCacheState::Ready, keys)
                        }
                        Err(message) => (ListCacheState::Error(message), Vec::new()),
                    }
                }
                None => (ListCacheState::Uninitialized, Vec::new()),
            }
        };

        let keys = Value::new(Rc::new(keys));

        // The rows of another user go with the state, and their optimistic edits with them
        let forget = {
            let items = items.clone();
            let keys = keys.clone();
            let optimistic_placeholders = optimistic_placeholders.clone();
            let changed = changed.clone();
            move || {
                // Dropped once the maps are let go
                let _rows = items.mem_replace(Default::default());
                let _placeholders = optimistic_placeholders.mem_replace(Default::default());
                let _changed = changed.mem_replace(Default::default());
                keys.set(Rc::default());
            }
        };

        LazyListCache {
            id: get_unique_id(),
            state: CacheValue::new(
                state,
                ListCacheState::Uninitialized,
                forget,
                request.get_bearer_auth(),
            ),
            keys,
            items,
            list_queued: Rc::new(ValueMut::new(false)),
            list_again: Rc::new(ValueMut::new(false)),
            list_request: Rc::new(request),
            list_map_response,
            item_request: None,
            item_map_response: None,
            item_queued: Rc::new(HashMapMut::new()),
            optimistic_placeholders,
            changed,
        }
    }

    /// Configure per-item fetching. Returns `self` for chaining.
    ///
    /// `item_request` builds a `RequestBuilder` for a given key (e.g. `GET /items/{id}`).
    /// `item_map_response` parses the response into a single `T::Value`.
    pub fn with_item_fetch(
        self,
        item_request: impl Fn(&T::Key) -> RequestBuilder + 'static,
        item_map_response: impl Fn(u32, ResponseBody) -> MapResponse<T::Value> + 'static,
    ) -> Self {
        LazyListCache {
            item_request: Some(Rc::new(item_request)),
            item_map_response: Some(Rc::new(item_map_response)),
            ..self
        }
    }

    /// Fetch a single item by key and update its `original` value in the cache.
    /// No-op if per-item fetching was not configured via [`with_item_fetch`](Self::with_item_fetch).
    /// Deduplicates in-flight requests for the same key.
    pub fn fetch_item(&self, key: T::Key) {
        let (req_fn, resp_fn) = match (&self.item_request, &self.item_map_response) {
            (Some(r), Some(m)) => (r.clone(), m.clone()),
            _ => return,
        };

        if self.item_queued.get_and_map(&key, |_| ()).is_some() {
            return;
        }
        self.item_queued.insert(key.clone(), ());

        let self_clone = self.clone();
        get_driver().spawn(async move {
            // An answer from before `forget` is dropped, and the item asked for again
            let (sent, response) = loop {
                let (sent, response) = fetch_with_current_token(&req_fn(&key)).await;
                if !self_clone.state.forgotten_since(sent) {
                    break (sent, response);
                }
            };
            let new_value = response.into(resp_fn.as_ref());

            // The rows of the user before go first, as in each change the app makes itself
            self_clone.state.renew();
            if let Ok(item) = new_value
                && !self_clone.changed_since(&T::get_key(&item), sent)
            {
                let item_key = T::get_key(&item);
                // The answer for a list asked for earlier doesn't take it back
                self_clone.changed.insert(item_key.clone(), sent);
                // The server has it, so `rollback` of an edit shown before that keeps the row
                self_clone.optimistic_placeholders.remove(&item_key);
                if self_clone
                    .items
                    .must_change(&item_key, |list_item| list_item.original.set(item.clone()))
                    .is_none()
                {
                    // Item not yet in cache — insert it and append to key order.
                    self_clone
                        .items
                        .insert(item_key.clone(), ListItem::new(item));
                    self_clone.keys.change(|current_keys| {
                        if !current_keys.contains(&item_key) {
                            Rc::make_mut(current_keys).push(item_key);
                        }
                    });
                }
            }

            self_clone.item_queued.retain(|k, _| *k != key);
        });
    }

    /// Get the full list of items in insertion order, **as the user currently sees it**:
    /// optimistic overrides are applied.
    ///
    /// For each item, an active optimistic *edit* replaces the value, an optimistic *insert*
    /// appears, and an optimistic *removal* drops the row from the list entirely (so the deletion
    /// is reflected immediately, before [`remove_item`](Self::remove_item) confirms it). Items
    /// without an active override fall back to their server-confirmed `original` — matching
    /// [`get_by_key`](Self::get_by_key) applied across the whole list.
    pub fn get(&self, context: &Context) -> Resource<Rc<Vec<T::Value>>> {
        match self.read_state(context) {
            None | Some(ListCacheState::Uninitialized | ListCacheState::Loading) => {
                Resource::Loading
            }
            Some(ListCacheState::Error(e)) => Resource::Error(e),
            Some(ListCacheState::Ready) => {
                let keys = self.keys.get(context);
                let list = keys
                    .iter()
                    .filter_map(|k| {
                        self.items
                            .get_and_map(k, |item| {
                                match item.override_val.get(context) {
                                    // Active override: edit/insert -> value, removal -> drop the row.
                                    Some(override_val) => override_val,
                                    // No override: fall back to the server-confirmed original.
                                    None => Some(item.original.get(context)),
                                }
                            })
                            // outer Option: key missing; inner Option: optimistically removed.
                            .flatten()
                    })
                    .collect::<Vec<_>>();
                Resource::Ready(Rc::new(list))
            }
        }
    }

    /// Get the list as individually reactive [`Computed`] items, each yielding `Option<T::Value>`,
    /// **as the user currently sees it**: optimistic overrides are applied.
    ///
    /// Unlike [`get`](Self::get), which returns the whole list as a single reactive unit, this
    /// method wraps every element in its own [`Computed`]. Subscribers re-evaluate only for the
    /// specific items that changed, making it efficient for large lists with sparse updates.
    ///
    /// Each item's [`Computed`] reflects optimistic state: an active edit/insert yields the
    /// override value, and an optimistically *removed* row yields `None` so it disappears from the
    /// rendered list (mirroring [`get`](Self::get) / [`get_by_key`](Self::get_by_key)).
    ///
    /// When `filter` is `Some`, each `Computed` applies the predicate and returns `None` for
    /// items that do not pass, allowing the UI to hide or skip them without recomputing the rest.
    /// The override and the filter compose — a removed row is `None` regardless of the filter, and
    /// a surviving row is then subject to the predicate.
    pub fn granular<F>(&self, ctx: &Context, filter: Option<F>) -> GranularList<T::Value>
    where
        F: Fn(&T::Value) -> bool + Clone + 'static,
    {
        match self.read_state(ctx) {
            None | Some(ListCacheState::Uninitialized | ListCacheState::Loading) => {
                Resource::Loading
            }
            Some(ListCacheState::Error(e)) => Resource::Error(e),
            Some(ListCacheState::Ready) => {
                let keys = self.keys.get(ctx);
                let items = self.items.clone();
                let list = keys
                    .iter()
                    .cloned()
                    .map(|k| {
                        let items = items.clone();
                        let filter = filter.clone();
                        Computed::from(move |ctx| {
                            let item = items
                                .get_and_map(&k, |item| match item.override_val.get(ctx) {
                                    // Active override: edit/insert -> value, removal -> None.
                                    Some(override_val) => override_val,
                                    // No override: fall back to the server original.
                                    None => Some(item.original.get(ctx)),
                                })
                                // outer Option: key missing; inner Option: removed / no value.
                                .flatten();
                            if let Some(filter) = &filter {
                                item.filter(filter)
                            } else {
                                item
                            }
                        })
                    })
                    .collect::<Vec<_>>();
                Resource::Ready(Rc::new(list))
            }
        }
    }

    /// Get one item by key. Returns the active override when set, otherwise the original.
    /// Returns `Resource::Loading` when the list has not yet loaded (unless an override is set).
    pub fn get_by_key(&self, context: &Context, key: &T::Key) -> Resource<Rc<T::Value>> {
        // Nothing of another user's shows, not even an optimistic edit
        let Some(state) = self.read_state(context) else {
            return Resource::Loading;
        };

        // The row may come or go while the state stays, and only the keys tell of that
        self.keys.get(context);

        // Override wins regardless of fetch state.
        match self
            .items
            .get_and_map(key, |item| item.override_val.get(context))
        {
            Some(Some(Some(v))) => return Resource::Ready(Rc::new(v)),
            Some(Some(None)) => return Resource::Loading,
            _ => (),
        }

        match state {
            ListCacheState::Uninitialized | ListCacheState::Loading => Resource::Loading,
            ListCacheState::Error(e) => Resource::Error(e),
            ListCacheState::Ready => {
                match self
                    .items
                    .get_and_map(key, |item| item.original.get(context))
                {
                    Some(v) => Resource::Ready(Rc::new(v)),
                    None => Resource::Error(format!("key {key:?} not found")),
                }
            }
        }
    }

    /// The state, `None` while it's for another bearer token, for a read in `context` - after
    /// which the list is fetched if there is none.
    fn read_state(&self, context: &Context) -> Option<ListCacheState> {
        let state = self.state.get(context);

        // Another user's: a computed gets the state again once that's gone, and asks then
        let needs_update = match &state {
            Some(state) => *state == ListCacheState::Uninitialized,
            None => !context.is_tracking(),
        };
        if needs_update && !self.list_queued.get() {
            self.update(false, false);
        }

        state
    }

    /// Clear the cache so it will refetch on next access.
    ///
    /// The answer to a request already on its way may be from before this call, so it's dropped,
    /// and the request goes again if something still reads the list. Called more often than the
    /// server answers, it leaves nothing to show: to poll, use
    /// [`force_update`](Self::force_update) with `false`.
    pub fn forget(&self) {
        self.state.forget();
    }

    /// Fetch the list again now.
    ///
    /// Without `with_loading` what there is, f. ex. the rows on the page, stays until the answer
    /// comes and replaces it - an error as well. With it the list is [`Resource::Loading`] until
    /// then.
    ///
    /// The answer to a request already on its way may be from before this call, so one more
    /// request follows it.
    pub fn force_update(&self, with_loading: bool) {
        self.update(with_loading, true);
    }

    /// Insert or update an optimistic override for one item. Does not modify the server-originated data.
    /// If the key is not yet in the dict (e.g. cache is still loading or this is a brand-new item),
    /// a placeholder entry is created and the key is appended to the ordered key list so the item
    /// becomes immediately visible to consumers iterating the list.
    pub fn optimistically_set_item(&self, item: T::Value) {
        self.state.renew();

        let key = T::get_key(&item);
        let updated = self.items.must_change(&key, |list_item| {
            list_item.override_val.set(Some(Some(item.clone())))
        });
        if updated.is_none() {
            // Key not yet loaded from server — create a placeholder and register the key.
            let list_item = ListItem {
                original: Value::new(item.clone()),
                override_val: Value::new(Some(Some(item))),
            };
            self.items.insert(key.clone(), list_item);
            self.optimistic_placeholders.insert(key.clone(), ());
            self.keys.change(|current_keys| {
                if !current_keys.contains(&key) {
                    Rc::make_mut(current_keys).push(key);
                }
            });
        }
    }

    /// Optimistically mark an item as removed. The entry stays in the cache but
    /// [`get_by_key`](Self::get_by_key) reports it as `Resource::Loading` until either
    /// [`remove_item`](Self::remove_item) confirms the deletion or [`rollback`](Self::rollback)
    /// reverts the override. No-op if the key is not in the cache.
    pub fn optimistically_remove_item(&self, key: &T::Key) {
        self.state.renew();

        self.items
            .must_change(key, |list_item| list_item.override_val.set(Some(None)));
    }

    /// Provide a new item (f. ex. returned from a create or update request) and remove the override.
    /// Always ensures the key is present in the ordered key list so newly-created items become
    /// visible even when an optimistic placeholder was inserted earlier.
    ///
    /// If the server may have assigned a different key than the one used in the optimistic
    /// placeholder (a typical create flow with a temporary client-side id), use
    /// [`update_item_with_old_key`](Self::update_item_with_old_key) instead so the placeholder
    /// gets re-keyed in place rather than leaving an orphan under the old key.
    pub fn update_item(&self, item: T::Value) {
        self.state.renew();

        let key = T::get_key(&item);
        if self
            .items
            .must_change(&key, |list_item| {
                list_item.original.set(item.clone());
                list_item.override_val.set(None);
            })
            .is_none()
        {
            // Key not yet in cache — insert it as a committed original.
            self.items.insert(key.clone(), ListItem::new(item));
        }
        self.optimistic_placeholders.remove(&key);
        self.mark_changed(&key);
        self.keys.change(|current_keys| {
            if !current_keys.contains(&key) {
                Rc::make_mut(current_keys).push(key);
            }
        });
    }

    /// Like [`update_item`](Self::update_item), but for cases where the server assigns a different
    /// key than the one used in the optimistic placeholder (typical create flow with a temporary
    /// client-side id). The entry is re-keyed in place: the position of `old_key` in the ordered
    /// key list is preserved, and any optimistic override under `old_key` is cleared.
    ///
    /// If `old_key` and `T::get_key(&item)` are equal this delegates to [`update_item`](Self::update_item).
    pub fn update_item_with_old_key(&self, old_key: &T::Key, item: T::Value) {
        let new_key = T::get_key(&item);
        if &new_key == old_key {
            self.update_item(item);
            return;
        }
        self.state.renew();

        // Drop the placeholder under old_key.
        self.items.remove(old_key);
        self.optimistic_placeholders.remove(old_key);
        // Insert (or update) under the new key.
        if self
            .items
            .must_change(&new_key, |list_item| {
                list_item.original.set(item.clone());
                list_item.override_val.set(None);
            })
            .is_none()
        {
            self.items.insert(new_key.clone(), ListItem::new(item));
        }
        self.optimistic_placeholders.remove(&new_key);
        self.mark_changed(old_key);
        self.mark_changed(&new_key);
        // Replace old_key with new_key in the ordered keys list, preserving position.
        self.keys.change(|keys| {
            let keys = Rc::make_mut(keys);
            let old_pos = keys.iter().position(|k| k == old_key);
            let already_has_new = keys.contains(&new_key);
            match (old_pos, already_has_new) {
                (Some(pos), false) => keys[pos] = new_key.clone(),
                (Some(pos), true) => {
                    keys.remove(pos);
                }
                (None, false) => keys.push(new_key.clone()),
                (None, true) => {}
            }
        });
    }

    /// Remove a single item from the cache: drops it from `items`, from the ordered key list,
    /// and clears any placeholder marker. Typically called after a successful `DELETE` to confirm
    /// a prior [`optimistically_remove_item`](Self::optimistically_remove_item).
    pub fn remove_item(&self, key: &T::Key) {
        self.state.renew();

        self.items.remove(key);
        self.optimistic_placeholders.remove(key);
        self.mark_changed(key);
        self.keys
            .change(|current_keys| Rc::make_mut(current_keys).retain(|k| k != key));
    }

    /// Commit the current override into the original value without contacting the server.
    ///
    /// - If the override holds a value, it becomes the new `original` and the override is cleared.
    /// - If the override marks the item as removed (`Some(None)`), the entry is dropped from
    ///   both `items` and the ordered key list.
    /// - If there is no active override, this is a no-op.
    ///
    /// Either way the placeholder marker is cleared, since a successful commit is treated as
    /// confirmation — a subsequent [`rollback`](Self::rollback) on the same key will only clear
    /// overrides, not delete the row.
    pub fn commit(&self, key: &T::Key) {
        self.items.must_change(key, |list_item| {
            transaction(|ctx| {
                if let Some(override_val) = list_item.override_val.get(ctx) {
                    self.mark_changed(key);
                    if let Some(override_val) = override_val {
                        list_item.original.set(override_val.clone());
                        list_item.override_val.set(None);
                    } else {
                        self.items.remove(key);
                        self.keys
                            .change(|keys| Rc::make_mut(keys).retain(|k| k != key));
                    }
                }
            });
        });
        // Treat a successful commit as confirmation, dropping the placeholder marker.
        self.optimistic_placeholders.remove(key);
    }

    /// Discard the optimistic override for a key, restoring the original server value.
    /// If the key was inserted purely optimistically (no server confirmation has ever been
    /// recorded), the entry is fully removed from the list — both `items` and `keys` — so a
    /// failed create doesn't leave its draft visible.
    pub fn rollback(&self, key: &T::Key) {
        if self.optimistic_placeholders.remove(key).is_some() {
            self.items.remove(key);
            self.keys
                .change(|current_keys| Rc::make_mut(current_keys).retain(|k| k != key));
        } else {
            self.items
                .must_change(key, |list_item| list_item.override_val.set(None));
        }
    }

    /// Reactively view the whole list as a [`Computed`], backed by [`get`](Self::get) (so it
    /// reflects the list as the user currently sees it, with optimistic overrides applied).
    pub fn to_computed(&self) -> Computed<Resource<Rc<Vec<T::Value>>>> {
        let state = self.clone();
        Computed::from(move |context| state.get(context))
    }

    /// Render the list, supplying a default `"Loading ..."` / `"error = ..."` view for
    /// the non-ready [`Resource`] states and delegating the ready case to `render`.
    ///
    /// For per-row reactivity, prefer rendering each row from its own [`Computed`] over
    /// [`get_by_key`](Self::get_by_key) instead.
    pub fn render(&self, render: impl Fn(Rc<Vec<T::Value>>) -> DomNode + 'static) -> DomNode {
        crate::render::render_value(self.to_computed(), move |value| match value {
            Resource::Ready(value) => render(value),
            Resource::Loading => {
                use crate as vertigo;
                vertigo::dom! { <div>"Loading ..."</div> }
            }
            Resource::Error(error) => {
                use crate as vertigo;
                vertigo::dom! { <div>"error = " {error}</div> }
            }
        })
    }

    /// Remembers that the row has just been saved or deleted.
    fn mark_changed(&self, key: &T::Key) {
        // With no request on its way, all the answers to come are from after this
        if self.list_queued.get() || self.item_queued.get(key).is_some() {
            self.changed.insert(key.clone(), get_unique_id());
        }
    }

    /// Whether the row has changed since a request was `sent`. The answer may be from before that,
    /// so it leaves the row as it is.
    fn changed_since(&self, key: &T::Key, sent: u64) -> bool {
        self.changed.get(key).is_some_and(|changed| changed > sent)
    }

    fn update(&self, with_loading: bool, force: bool) {
        if with_loading {
            self.state.set(ListCacheState::Loading);
        }

        if self.list_queued.get() {
            if force {
                self.list_again.set(true);
            }
            return;
        }
        self.list_queued.set(true);

        let self_clone = self.clone();

        get_driver().spawn(async move {
            // The request goes only now, so a forced update that came since then needs no other
            let force = self_clone.list_again.change(std::mem::take) || force;
            let state = transaction(|ctx| self_clone.state.get(ctx));
            let nothing_yet = matches!(state, None | Some(ListCacheState::Uninitialized));

            if force || nothing_yet {
                // What there is stays until the answer, unless `with_loading` has taken it away
                if nothing_yet {
                    self_clone.state.set(ListCacheState::Loading);
                }

                let (sent, response) = fetch_with_current_token(&self_clone.list_request).await;

                // One from before `forget` is dropped, and asked for again below if someone waits
                if !self_clone.state.forgotten_since(sent) {
                    match response.into(self_clone.list_map_response.as_ref()) {
                        Ok(items_vec) => {
                            // The rows of the token there was before, if it changed meanwhile, go
                            self_clone.state.renew();
                            self_clone.apply_response(items_vec, sent);
                            self_clone.state.set(ListCacheState::Ready);
                        }
                        Err(msg) => {
                            self_clone.state.set(ListCacheState::Error(msg));
                        }
                    }
                }
            }

            self_clone.list_queued.set(false);
            if self_clone.list_again.get() || self_clone.state.is_wanted() {
                self_clone.update(false, true);
            }
        });
    }

    /// Takes in the answer to a request sent at `sent`. The rows changed since then stay as they
    /// are, and the deleted ones don't come back.
    fn apply_response(&self, new_items: Vec<T::Value>, sent: u64) {
        let mut new_keys: Vec<T::Key> = new_items
            .iter()
            .map(T::get_key)
            .filter(|key| {
                !self.changed_since(key, sent) || self.items.get_and_map(key, |_| ()).is_some()
            })
            .collect();
        let mut new_key_set: HashSet<T::Key> = new_keys.iter().cloned().collect();
        for key in transaction(|ctx| self.keys.get(ctx)).iter() {
            if self.changed_since(key, sent) && new_key_set.insert(key.clone()) {
                new_keys.push(key.clone());
            }
        }

        // Remove items no longer present in the response.
        self.items.retain(|k, _| new_key_set.contains(k));

        // Update originals for existing items; insert new ones.
        for item in new_items {
            let key = T::get_key(&item);
            if self.changed_since(&key, sent) {
                continue;
            }
            if self
                .items
                .must_change(&key, |list_item| list_item.original.set(item.clone()))
                .is_none()
            {
                self.items.insert(key, ListItem::new(item));
            }
        }

        // Server response is the source of truth — every key it returns is now confirmed,
        // and any unreturned placeholder has just been dropped above. Either way, no entry
        // remains a placeholder after a refresh - unless its key has changed since, as a
        // temporary id may be in use again.
        self.optimistic_placeholders
            .retain(|key, _| self.changed_since(key, sent));
        // The next list is asked for only now, so what is left is for the items on their way
        self.changed
            .retain(|key, _| self.item_queued.get(key).is_some());

        self.keys.set(Rc::new(new_keys));
    }
}

impl<T: CollectionKey> LazyListCache<T>
where
    T::Value: JsJsonDeserialize,
{
    /// Create a `LazyListCache` that deserializes `Vec<T::Value>` from the given URL.
    pub fn new_resource(api: &str, path: &str, ttl: u64) -> Self {
        let url = [api, path].concat();
        LazyListCache::new(
            get_driver().request_get(url).ttl_seconds(ttl),
            |status, body| {
                if status == 200 {
                    Some(body.into::<Vec<T::Value>>())
                } else {
                    None
                }
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;
    use crate::{
        JsJson, Resource,
        driver_module::api::{ssr_fetched, ssr_fetched_request},
        tests::browser::{request, requests},
        transaction,
    };

    #[derive(Clone, PartialEq, Debug)]
    struct Item {
        id: i32,
        name: String,
    }

    struct ItemKey;

    impl CollectionKey for ItemKey {
        type Key = i32;
        type Value = Item;

        fn get_key(val: &Item) -> i32 {
            val.id
        }
    }

    fn make_cache() -> LazyListCache<ItemKey> {
        LazyListCache::new(RequestBuilder::get("https://test.example/items"), |_, _| {
            None
        })
    }

    fn seed(cache: &LazyListCache<ItemKey>) {
        let items = vec![
            Item {
                id: 1,
                name: "One".to_string(),
            },
            Item {
                id: 2,
                name: "Two".to_string(),
            },
            Item {
                id: 3,
                name: "Three".to_string(),
            },
        ];
        cache.apply_response(items, get_unique_id());
        cache.state.set(ListCacheState::Ready);
    }

    fn get_by_key(cache: &LazyListCache<ItemKey>, key: i32) -> Resource<Rc<Item>> {
        transaction(|ctx| cache.get_by_key(ctx, &key))
    }

    fn get_list(cache: &LazyListCache<ItemKey>) -> Rc<Vec<Item>> {
        transaction(|ctx| match cache.get(ctx) {
            Resource::Ready(v) => v,
            other => panic!("expected Ready, got {:?}", other),
        })
    }

    // --- get (override-aware whole-list view) ---

    #[test]
    fn test_get_returns_ordered_items() {
        let cache = make_cache();
        seed(&cache);

        let list = get_list(&cache);
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].id, 1);
        assert_eq!(list[1].id, 2);
        assert_eq!(list[2].id, 3);
        assert_eq!(list[1].name, "Two");
    }

    #[test]
    fn test_get_returns_loading_before_fetch() {
        let cache = make_cache();
        transaction(|ctx| assert_eq!(cache.get(ctx), Resource::Loading));
    }

    #[test]
    fn test_get_applies_optimistic_edit() {
        let cache = make_cache();
        seed(&cache);

        cache.optimistically_set_item(Item {
            id: 2,
            name: "Two-override".to_string(),
        });

        let list = get_list(&cache);
        assert_eq!(list[1].name, "Two-override");
    }

    #[test]
    fn test_get_omits_optimistically_removed() {
        let cache = make_cache();
        seed(&cache);

        cache.optimistically_remove_item(&2);

        // Row 2 disappears immediately, before remove_item confirms.
        let list = get_list(&cache);
        assert_eq!(list.iter().map(|i| i.id).collect::<Vec<_>>(), vec![1, 3]);
    }

    #[test]
    fn test_get_includes_optimistic_insert() {
        let cache = make_cache();
        seed(&cache);

        cache.optimistically_set_item(Item {
            id: 42,
            name: "New".to_string(),
        });

        let list = get_list(&cache);
        assert_eq!(
            list.iter().map(|i| i.id).collect::<Vec<_>>(),
            vec![1, 2, 3, 42]
        );
        assert_eq!(list[3].name, "New");
    }

    // --- get_by_key ---

    #[test]
    fn test_get_by_key_falls_back_to_original() {
        let cache = make_cache();
        seed(&cache);

        assert_eq!(
            get_by_key(&cache, 2),
            Resource::Ready(Rc::new(Item {
                id: 2,
                name: "Two".to_string()
            }))
        );
    }

    #[test]
    fn test_get_by_key_loading_when_not_ready() {
        let cache = make_cache();
        assert_eq!(get_by_key(&cache, 1), Resource::Loading);
    }

    #[test]
    fn test_get_by_key_error_when_key_missing() {
        let cache = make_cache();
        seed(&cache);
        assert!(matches!(get_by_key(&cache, 99), Resource::Error(_)));
    }

    // --- optimistically_set_item ---

    #[test]
    fn test_override_visible_via_get_by_key() {
        let cache = make_cache();
        seed(&cache);

        cache.optimistically_set_item(Item {
            id: 2,
            name: "Two-override".to_string(),
        });

        assert_eq!(
            get_by_key(&cache, 2),
            Resource::Ready(Rc::new(Item {
                id: 2,
                name: "Two-override".to_string()
            }))
        );
    }

    #[test]
    fn test_override_does_not_modify_original() {
        let cache = make_cache();
        seed(&cache);

        cache.optimistically_set_item(Item {
            id: 2,
            name: "Two-override".to_string(),
        });

        // get() shows the override...
        assert_eq!(get_list(&cache)[1].name, "Two-override");

        // ...but the underlying server-confirmed original is untouched: rolling back restores it.
        cache.rollback(&2);
        assert_eq!(get_list(&cache)[1].name, "Two");
    }

    #[test]
    fn test_override_other_keys_unaffected() {
        let cache = make_cache();
        seed(&cache);

        cache.optimistically_set_item(Item {
            id: 2,
            name: "Two-override".to_string(),
        });

        assert_eq!(
            get_by_key(&cache, 1),
            Resource::Ready(Rc::new(Item {
                id: 1,
                name: "One".to_string()
            }))
        );
        assert_eq!(
            get_by_key(&cache, 3),
            Resource::Ready(Rc::new(Item {
                id: 3,
                name: "Three".to_string()
            }))
        );
    }

    #[test]
    fn test_override_works_while_loading() {
        let cache = make_cache();

        cache.optimistically_set_item(Item {
            id: 1,
            name: "One".to_string(),
        });

        assert_eq!(
            get_by_key(&cache, 1),
            Resource::Ready(Rc::new(Item {
                id: 1,
                name: "One".to_string()
            }))
        );
        // full list is still Loading
        transaction(|ctx| assert_eq!(cache.get(ctx), Resource::Loading));
    }

    #[test]
    fn test_override_update_same_key() {
        let cache = make_cache();
        seed(&cache);

        cache.optimistically_set_item(Item {
            id: 2,
            name: "v1".to_string(),
        });
        cache.optimistically_set_item(Item {
            id: 2,
            name: "v2".to_string(),
        });

        assert_eq!(
            get_by_key(&cache, 2),
            Resource::Ready(Rc::new(Item {
                id: 2,
                name: "v2".to_string()
            }))
        );
    }

    // --- rollback ---

    #[test]
    fn test_rollback_restores_original() {
        let cache = make_cache();
        seed(&cache);

        cache.optimistically_set_item(Item {
            id: 2,
            name: "Two-override".to_string(),
        });
        cache.rollback(&2);

        assert_eq!(
            get_by_key(&cache, 2),
            Resource::Ready(Rc::new(Item {
                id: 2,
                name: "Two".to_string()
            }))
        );
    }

    #[test]
    fn test_rollback_noop_for_unknown_key() {
        let cache = make_cache();
        seed(&cache);

        cache.rollback(&99); // should not panic

        let list = get_list(&cache);
        assert_eq!(list.len(), 3);
    }

    // --- apply_response (refresh preserves overrides) ---

    #[test]
    fn test_refresh_preserves_override() {
        let cache = make_cache();
        seed(&cache);

        cache.optimistically_set_item(Item {
            id: 2,
            name: "Two-override".to_string(),
        });

        // Server returns updated data
        let items = vec![
            Item {
                id: 1,
                name: "One-v2".to_string(),
            },
            Item {
                id: 2,
                name: "Two-v2".to_string(),
            },
            Item {
                id: 3,
                name: "Three-v2".to_string(),
            },
        ];
        cache.apply_response(items, get_unique_id());
        cache.state.set(ListCacheState::Ready);

        // get() applies overrides: item 2 keeps its override, while un-overridden rows show the
        // refreshed server values.
        let list = get_list(&cache);
        assert_eq!(list[0].name, "One-v2");
        assert_eq!(list[1].name, "Two-override");
        assert_eq!(list[2].name, "Three-v2");

        // get_by_key still shows override
        assert_eq!(
            get_by_key(&cache, 2),
            Resource::Ready(Rc::new(Item {
                id: 2,
                name: "Two-override".to_string()
            }))
        );

        // Rolling back reveals the refreshed server original underneath.
        cache.rollback(&2);
        assert_eq!(get_list(&cache)[1].name, "Two-v2");
    }

    // --- create flow (optimistic insert + update_item commit) ---

    #[test]
    fn test_optimistic_set_then_update_item_appears_in_list() {
        // Mirrors the panel's create-peer flow: optimistic insert, then commit on POST 200.
        let cache = make_cache();
        seed(&cache);

        let new_item = Item {
            id: 42,
            name: "New".to_string(),
        };

        cache.optimistically_set_item(new_item.clone());

        // Optimistic placeholder is already visible via get() (placeholder original = optimistic).
        let list = get_list(&cache);
        assert!(list.iter().any(|i| i.id == 42 && i.name == "New"));

        // Server confirms — commit the optimistic insert.
        cache.update_item(new_item.clone());

        let list = get_list(&cache);
        assert_eq!(list.len(), 4);
        assert!(list.iter().any(|i| i.id == 42 && i.name == "New"));

        // After update_item, the override is cleared so get_by_key returns the committed original.
        assert_eq!(get_by_key(&cache, 42), Resource::Ready(Rc::new(new_item)));
    }

    #[test]
    fn test_update_item_inserts_unknown_key() {
        let cache = make_cache();
        seed(&cache);

        cache.update_item(Item {
            id: 99,
            name: "Ninety-nine".to_string(),
        });

        let list = get_list(&cache);
        assert_eq!(list.len(), 4);
        assert!(list.iter().any(|i| i.id == 99));
    }

    #[test]
    fn test_keys_reactivity_via_computed() {
        // Subscribers wrapped in a Computed must re-evaluate when keys change.
        let cache = make_cache();
        seed(&cache);

        let computed = {
            let cache = cache.clone();
            Computed::from(move |ctx| match cache.get(ctx) {
                Resource::Ready(v) => v.iter().map(|i| i.id).collect::<Vec<_>>(),
                _ => Vec::new(),
            })
        };

        let initial = transaction(|ctx| computed.get(ctx));
        assert_eq!(initial, vec![1, 2, 3]);

        cache.update_item(Item {
            id: 4,
            name: "Four".to_string(),
        });

        let after = transaction(|ctx| computed.get(ctx));
        assert_eq!(after, vec![1, 2, 3, 4]);
    }

    // --- update_item_with_old_key (re-keying create flow) ---

    #[test]
    fn test_update_item_with_old_key_rekeys_in_place() {
        // Mirrors a typical create flow: optimistic insert under a temp id (0), then the server
        // returns the created entity with a real id (42). The placeholder should be re-keyed to
        // 42 at the same position in the list, and lookups by 0 should fail.
        let cache = make_cache();
        seed(&cache);

        cache.optimistically_set_item(Item {
            id: 0,
            name: "draft".to_string(),
        });

        // Optimistic placeholder is appended at the end: [1, 2, 3, 0].
        let list = get_list(&cache);
        assert_eq!(
            list.iter().map(|i| i.id).collect::<Vec<_>>(),
            vec![1, 2, 3, 0]
        );

        cache.update_item_with_old_key(
            &0,
            Item {
                id: 42,
                name: "Saved".to_string(),
            },
        );

        // Position is preserved: [1, 2, 3, 42], not [1, 2, 3, 0, 42].
        let list = get_list(&cache);
        assert_eq!(
            list.iter().map(|i| i.id).collect::<Vec<_>>(),
            vec![1, 2, 3, 42]
        );
        assert_eq!(list[3].name, "Saved");

        // Old key is gone.
        assert!(matches!(get_by_key(&cache, 0), Resource::Error(_)));
        // New key resolves with the committed original.
        assert_eq!(
            get_by_key(&cache, 42),
            Resource::Ready(Rc::new(Item {
                id: 42,
                name: "Saved".to_string()
            }))
        );
    }

    #[test]
    fn test_update_item_with_old_key_same_key_acts_as_update() {
        let cache = make_cache();
        seed(&cache);

        cache.optimistically_set_item(Item {
            id: 2,
            name: "draft".to_string(),
        });
        cache.update_item_with_old_key(
            &2,
            Item {
                id: 2,
                name: "Saved".to_string(),
            },
        );

        let list = get_list(&cache);
        assert_eq!(list.len(), 3);
        assert_eq!(list[1].name, "Saved");
    }

    // --- rollback of optimistic create (placeholder) ---

    #[test]
    fn test_rollback_removes_optimistic_placeholder() {
        // A failed optimistic create must not leave a draft visible in the list.
        let cache = make_cache();
        seed(&cache);

        cache.optimistically_set_item(Item {
            id: 99,
            name: "draft".to_string(),
        });

        // Visible during the optimistic phase.
        let list = get_list(&cache);
        assert!(list.iter().any(|i| i.id == 99));

        cache.rollback(&99);

        // Fully gone.
        let list = get_list(&cache);
        assert_eq!(list.len(), 3);
        assert!(!list.iter().any(|i| i.id == 99));
        assert!(matches!(get_by_key(&cache, 99), Resource::Error(_)));
    }

    #[test]
    fn test_rollback_existing_item_only_clears_override() {
        // For server-confirmed items, rollback must continue to behave as before:
        // clear the override, restore the original, but never delete the row.
        let cache = make_cache();
        seed(&cache);

        cache.optimistically_set_item(Item {
            id: 2,
            name: "Two-override".to_string(),
        });
        cache.rollback(&2);

        let list = get_list(&cache);
        assert_eq!(list.len(), 3);
        assert_eq!(list[1].name, "Two");
    }

    // --- delete flow (remove_item / optimistically_remove_item) ---

    #[test]
    fn test_optimistic_then_remove_item_reactivity_via_granular() {
        // Full delete flow: optimistically_remove_item drops the row immediately; the later
        // remove_item commit keeps it gone. Verify the granular consumer stays consistent.
        let cache = make_cache();
        seed(&cache);

        let computed = {
            let cache = cache.clone();
            Computed::from(
                move |ctx| match cache.granular::<fn(&Item) -> bool>(ctx, None) {
                    Resource::Ready(items) => items
                        .iter()
                        .filter_map(|item| item.get(ctx).map(|v| v.id))
                        .collect::<Vec<_>>(),
                    _ => Vec::new(),
                },
            )
        };

        assert_eq!(transaction(|ctx| computed.get(ctx)), vec![1, 2, 3]);

        cache.optimistically_remove_item(&2);
        // Optimistic removal is reflected immediately.
        assert_eq!(transaction(|ctx| computed.get(ctx)), vec![1, 3]);

        // Committing the deletion keeps the row gone.
        cache.remove_item(&2);
        assert_eq!(transaction(|ctx| computed.get(ctx)), vec![1, 3]);
    }

    // --- granular (override-aware per-item view) ---

    // Resolve a granular list into (id, name) pairs for the items that are present.
    fn granular_pairs(cache: &LazyListCache<ItemKey>) -> Vec<(i32, String)> {
        transaction(|ctx| match cache.granular::<fn(&Item) -> bool>(ctx, None) {
            Resource::Ready(items) => items
                .iter()
                .filter_map(|item| item.get(ctx).map(|v| (v.id, v.name)))
                .collect::<Vec<_>>(),
            _ => panic!("expected Ready"),
        })
    }

    #[test]
    fn test_granular_applies_optimistic_edit() {
        let cache = make_cache();
        seed(&cache);

        cache.optimistically_set_item(Item {
            id: 2,
            name: "Two-override".to_string(),
        });

        assert_eq!(
            granular_pairs(&cache),
            vec![
                (1, "One".to_string()),
                (2, "Two-override".to_string()),
                (3, "Three".to_string()),
            ]
        );
    }

    #[test]
    fn test_granular_omits_optimistically_removed() {
        let cache = make_cache();
        seed(&cache);

        // optimistically_remove_item flips override_val to Some(None) without touching `keys`,
        // so the removed key is still in the snapshot — the per-item Computed must yield None.
        cache.optimistically_remove_item(&2);

        assert_eq!(
            granular_pairs(&cache)
                .into_iter()
                .map(|(id, _)| id)
                .collect::<Vec<_>>(),
            vec![1, 3]
        );
    }

    #[test]
    fn test_granular_includes_optimistic_insert() {
        let cache = make_cache();
        seed(&cache);

        cache.optimistically_set_item(Item {
            id: 42,
            name: "New".to_string(),
        });

        assert_eq!(
            granular_pairs(&cache)
                .into_iter()
                .map(|(id, _)| id)
                .collect::<Vec<_>>(),
            vec![1, 2, 3, 42]
        );
    }

    #[test]
    fn test_granular_reactivity_on_remove() {
        // A subscriber over granular must see the row drop the moment it is
        // optimistically removed — without waiting for remove_item.
        let cache = make_cache();
        seed(&cache);

        let computed = {
            let cache = cache.clone();
            Computed::from(
                move |ctx| match cache.granular::<fn(&Item) -> bool>(ctx, None) {
                    Resource::Ready(items) => items
                        .iter()
                        .filter_map(|item| item.get(ctx).map(|v| v.id))
                        .collect::<Vec<_>>(),
                    _ => Vec::new(),
                },
            )
        };

        assert_eq!(transaction(|ctx| computed.get(ctx)), vec![1, 2, 3]);

        cache.optimistically_remove_item(&2);
        // The optimistic removal is reflected immediately.
        assert_eq!(transaction(|ctx| computed.get(ctx)), vec![1, 3]);

        // Rolling back restores it.
        cache.rollback(&2);
        assert_eq!(transaction(|ctx| computed.get(ctx)), vec![1, 2, 3]);
    }

    #[test]
    fn test_granular_filter_composes_with_override() {
        let cache = make_cache();
        seed(&cache);

        // Edit id=1 so it would pass a "name starts with O" filter only via the override.
        cache.optimistically_set_item(Item {
            id: 1,
            name: "Other".to_string(),
        });
        // Optimistically remove id=3.
        cache.optimistically_remove_item(&3);

        let filter = |item: &Item| item.name.starts_with('O');
        let ids = transaction(|ctx| match cache.granular(ctx, Some(filter)) {
            Resource::Ready(items) => items
                .iter()
                .filter_map(|item| item.get(ctx).map(|v| v.id))
                .collect::<Vec<_>>(),
            _ => panic!("expected Ready"),
        });

        // id=1 -> "Other" passes; id=2 -> "Two" fails the filter; id=3 -> removed (None).
        assert_eq!(ids, vec![1]);
    }

    #[test]
    fn test_remove_item_after_optimistically_remove_item() {
        // The full delete flow: optimistic mark, then commit on server success.
        let cache = make_cache();
        seed(&cache);

        cache.optimistically_remove_item(&2);
        cache.remove_item(&2);

        let list = get_list(&cache);
        assert_eq!(list.iter().map(|i| i.id).collect::<Vec<_>>(), vec![1, 3]);
        assert!(matches!(get_by_key(&cache, 2), Resource::Error(_)));
    }

    #[test]
    fn test_update_item_clears_placeholder_so_later_rollback_keeps_row() {
        // After update_item commits an optimistic create, a subsequent rollback (e.g. on a
        // follow-up edit) must NOT delete the now-confirmed row.
        let cache = make_cache();
        seed(&cache);

        let new_item = Item {
            id: 99,
            name: "draft".to_string(),
        };
        cache.optimistically_set_item(new_item.clone());
        cache.update_item(Item {
            id: 99,
            name: "Saved".to_string(),
        });

        // User edits optimistically and then cancels.
        cache.optimistically_set_item(Item {
            id: 99,
            name: "draft-edit".to_string(),
        });
        cache.rollback(&99);

        let list = get_list(&cache);
        assert_eq!(list.len(), 4);
        assert!(list.iter().any(|i| i.id == 99 && i.name == "Saved"));
    }

    // --- clone / PartialEq ---

    #[test]
    fn test_clone_eq() {
        let cache = make_cache();
        assert_eq!(cache, cache.clone());
        assert_ne!(cache, make_cache());
    }

    // --- response fetched during server-side rendering ---

    const SSR_URL: &str = "https://test.example/items";

    fn names(names: &[&str]) -> JsJson {
        JsJson::List(
            names
                .iter()
                .map(|name| JsJson::String(name.to_string()))
                .collect(),
        )
    }

    /// Cache with the list made of names in the response body
    fn make_parsing_cache() -> LazyListCache<ItemKey> {
        make_parsing_cache_for(RequestBuilder::get(SSR_URL))
    }

    /// [`make_parsing_cache`] for `request`
    fn make_parsing_cache_for(request: RequestBuilder) -> LazyListCache<ItemKey> {
        LazyListCache::new(request, |status, body| {
            (status == 200).then(|| {
                body.into::<Vec<String>>().map(|names| {
                    names
                        .into_iter()
                        .zip(1..)
                        .map(|(name, id)| Item { id, name })
                        .collect()
                })
            })
        })
    }

    #[test]
    fn test_starts_with_list_fetched_during_ssr() {
        ssr_fetched(SSR_URL, 200, names(&["One", "Two"]));

        let cache = make_parsing_cache();

        let list = get_list(&cache);
        let list_names = list
            .iter()
            .map(|item| item.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(list_names, ["One", "Two"]);
        assert_eq!(
            get_by_key(&cache, 2),
            Resource::Ready(Rc::new(Item {
                id: 2,
                name: "Two".to_string()
            }))
        );

        // Ready without asking the server again
        assert!(!cache.list_queued.get());
    }

    /// The server fetched with the member's token, and leaves it out of what it puts in the page.
    #[test]
    fn test_starts_with_list_fetched_during_ssr_with_bearer_token() {
        ssr_fetched_request(
            RequestBuilder::get(SSR_URL).to_request(Some("member".to_string())),
            200,
            names(&["One", "Two"]),
        );

        let member = make_parsing_cache_for(
            RequestBuilder::get(SSR_URL).bearer_auth(Some("member".to_string())),
        );

        assert_eq!(get_list(&member).len(), 2);
        assert!(!member.list_queued.get());
    }

    /// The server rendered the page for a guest, so a cache with a token fetches for itself.
    #[test]
    fn test_with_bearer_token_skips_list_fetched_during_ssr_for_a_guest() {
        ssr_fetched(SSR_URL, 200, names(&["One", "Two"]));

        let member = make_parsing_cache_for(
            RequestBuilder::get(SSR_URL).bearer_auth(Some("member".to_string())),
        );

        transaction(|ctx| assert_eq!(member.get(ctx), Resource::Loading));
        assert!(member.list_queued.get());
    }

    /// The list of whoever has the token.
    fn cache_of(token: &Value<Option<String>>) -> LazyListCache<ItemKey> {
        make_parsing_cache_for(RequestBuilder::get(SSR_URL).bearer_auth(token.to_computed()))
    }

    fn names_in(cache: &LazyListCache<ItemKey>) -> Vec<String> {
        get_list(cache)
            .iter()
            .map(|item| item.name.clone())
            .collect()
    }

    /// Shown for the first time, it keeps the list the server fetched: the token it starts to
    /// watch then isn't a new one.
    #[test]
    fn test_keeps_list_fetched_during_ssr_when_shown() {
        ssr_fetched_request(
            RequestBuilder::get(SSR_URL).to_request(Some("member".to_string())),
            200,
            names(&["One", "Two"]),
        );

        let member = cache_of(&Value::new(Some("member".to_string())));
        let _shown = member.to_computed().subscribe(|_| {});

        assert!(requests().is_empty(), "asked the server again");
        assert_eq!(names_in(&member), ["One", "Two"]);
    }

    /// A page shown before the login: the server refuses, and then the token comes.
    #[test]
    fn test_asks_again_with_a_token_that_comes_after_the_answer() {
        let token = Value::new(None);
        let cache = cache_of(&token);
        let _shown = cache.to_computed().subscribe(|_| {});

        request().answer(401, JsJson::Null);
        transaction(|ctx| assert!(matches!(cache.get(ctx), Resource::Error(_))));

        token.set(Some("member".to_string()));
        let member = request();
        assert_eq!(member.authorization(), Some("Bearer member"));
        member.answer(200, names(&["One", "Two"]));

        assert_eq!(names_in(&cache), ["One", "Two"]);
        assert!(requests().is_empty(), "one request was enough");
    }

    #[test]
    fn test_asks_again_with_a_token_that_comes_before_the_answer() {
        let token = Value::new(None);
        let cache = cache_of(&token);
        let _shown = cache.to_computed().subscribe(|_| {});

        let guest = request();
        token.set(Some("member".to_string()));
        guest.answer(401, JsJson::Null);

        let member = request();
        assert_eq!(member.authorization(), Some("Bearer member"));
        transaction(|ctx| assert_eq!(cache.get(ctx), Resource::Loading));
        member.answer(200, names(&["One"]));

        assert_eq!(names_in(&cache), ["One"]);
        assert!(requests().is_empty(), "one request was enough");
    }

    /// Bob logs in after Ann: her rows go at once, not when his come.
    #[test]
    fn test_shows_no_rows_of_the_user_before() {
        let token = Value::new(Some("ann".to_string()));
        let cache = cache_of(&token);
        let _shown = cache.to_computed().subscribe(|_| {});
        request().answer(200, names(&["Ann's"]));
        assert_eq!(names_in(&cache), ["Ann's"]);

        token.set(Some("bob".to_string()));
        let for_bob = request();
        transaction(|ctx| {
            assert_eq!(cache.get(ctx), Resource::Loading);
            assert_eq!(cache.get_by_key(ctx, &1), Resource::Loading);
        });

        for_bob.answer(200, names(&["Bob's"]));
        assert_eq!(names_in(&cache), ["Bob's"]);
    }

    /// Ann's edit is still on its way to the server when Bob logs in.
    #[test]
    fn test_shows_no_optimistic_edit_of_the_user_before() {
        let token = Value::new(Some("ann".to_string()));
        let cache = cache_of(&token);
        let _shown = cache.to_computed().subscribe(|_| {});
        request().answer(200, names(&["Ann's"]));
        cache.optimistically_set_item(Item {
            id: 1,
            name: "Ann's draft".to_string(),
        });

        token.set(Some("bob".to_string()));
        let for_bob = request();
        transaction(|ctx| assert_eq!(cache.get_by_key(ctx, &1), Resource::Loading));

        for_bob.answer(200, names(&["Bob's"]));
        assert_eq!(names_in(&cache), ["Bob's"]);
    }

    /// Bob adds a row after his login, to a list fetched for Ann and not shown since.
    #[test]
    fn test_keeps_an_optimistic_row_of_the_user_there_is() {
        let token = Value::new(Some("ann".to_string()));
        let cache = cache_of(&token);
        cache.force_update(false);
        request().answer(200, names(&["Ann's"]));

        token.set(Some("bob".to_string()));
        let draft = Item {
            id: 7,
            name: "Bob's draft".to_string(),
        };
        cache.optimistically_set_item(draft.clone());
        let _shown = cache.to_computed().subscribe(|_| {});

        transaction(|ctx| {
            assert_eq!(cache.get_by_key(ctx, &7), Resource::Ready(Rc::new(draft)));
            assert_eq!(cache.get_by_key(ctx, &1), Resource::Loading);
        });
        assert_eq!(request().authorization(), Some("Bearer bob"));
    }

    /// Fetched again while nothing shows it, and Bob logs in before the answer comes.
    #[test]
    fn test_takes_the_rows_for_a_token_that_comes_during_a_fetch() {
        let token = Value::new(Some("ann".to_string()));
        let cache = cache_of(&token);
        cache.force_update(false);
        request().answer(200, names(&["Ann's"]));

        cache.force_update(false);
        let for_ann = request();
        token.set(Some("bob".to_string()));
        for_ann.answer(200, names(&["Ann's"]));
        request().answer(200, names(&["Bob's"]));

        assert_eq!(names_in(&cache), ["Bob's"]);
    }

    /// Fetched for Ann, and read by Bob: in a transaction, and then on a page.
    #[test]
    fn test_gives_no_rows_fetched_for_another_user() {
        let token = Value::new(Some("ann".to_string()));
        let cache = cache_of(&token);
        cache.force_update(false);
        request().answer(200, names(&["Ann's"]));

        token.set(Some("bob".to_string()));
        transaction(|ctx| assert_eq!(cache.get(ctx), Resource::Loading));
        let seen = Rc::new(RefCell::new(Vec::new()));
        let _shown = cache.to_computed().subscribe({
            let seen = seen.clone();
            move |list| seen.borrow_mut().push(list)
        });
        let for_bob = request();
        assert_eq!(for_bob.authorization(), Some("Bearer bob"));
        for_bob.answer(200, names(&["Bob's"]));

        let bobs = Item {
            id: 1,
            name: "Bob's".to_string(),
        };
        assert_eq!(
            *seen.borrow(),
            [Resource::Loading, Resource::Ready(Rc::new(vec![bobs]))]
        );
    }

    /// An item asked for with Ann's token, which comes once Bob has logged in.
    #[test]
    fn test_puts_no_item_of_the_user_before_in_the_list() {
        let token = Value::new(Some("ann".to_string()));
        let cache = cache_of(&token).with_item_fetch(
            {
                let token = token.clone();
                move |key| {
                    RequestBuilder::get(format!("{SSR_URL}/{key}")).bearer_auth(token.to_computed())
                }
            },
            |status, body| {
                (status == 200).then(|| body.into::<String>().map(|name| Item { id: 7, name }))
            },
        );
        let _shown = cache.to_computed().subscribe(|_| {});
        request().answer(200, names(&["Ann's"]));

        cache.fetch_item(7);
        let anns_item = request();
        token.set(Some("bob".to_string()));
        anns_item.answer(200, JsJson::String("Ann's item".to_string()));

        let for_bob = requests();
        assert!(
            for_bob
                .iter()
                .all(|request| request.authorization() == Some("Bearer bob"))
        );
        let (items, lists): (Vec<_>, Vec<_>) = for_bob
            .into_iter()
            .partition(|request| request.url().ends_with("/7"));
        assert_eq!((items.len(), lists.len()), (1, 1));

        for list in lists {
            list.answer(200, names(&["Bob's"]));
        }
        assert_eq!(names_in(&cache), ["Bob's"]);

        for item in items {
            item.answer(200, JsJson::String("Bob's item".to_string()));
        }
        assert_eq!(names_in(&cache), ["Bob's", "Bob's item"]);
    }

    /// The rows stay on the page while they are asked for again, and the answer renders anew only
    /// what it changes.
    #[test]
    fn test_quiet_update_keeps_the_rows_until_the_answer() {
        let cache = make_parsing_cache();
        let shown = Rc::new(RefCell::new(Vec::new()));
        let _page = cache.to_computed().subscribe({
            let shown = shown.clone();
            move |list| shown.borrow_mut().push(list)
        });
        request().answer(200, names(&["One"]));
        shown.borrow_mut().clear();

        cache.force_update(false);
        let nothing_new = request();
        assert_eq!(names_in(&cache), ["One"]);
        nothing_new.answer(200, names(&["One"]));
        assert!(shown.borrow().is_empty(), "rendered anew: {shown:?}");

        cache.force_update(false);
        request().answer(200, names(&["One", "Two"]));
        assert_eq!(names_in(&cache), ["One", "Two"]);
        assert_eq!(shown.borrow().len(), 1, "not at once: {shown:?}");
    }

    #[test]
    fn test_update_with_loading_hides_the_rows_until_the_answer() {
        let cache = make_parsing_cache();
        let _page = cache.to_computed().subscribe(|_| {});
        request().answer(200, names(&["One"]));

        cache.force_update(true);
        let changed = request();
        transaction(|ctx| assert_eq!(cache.get(ctx), Resource::Loading));
        changed.answer(200, names(&["Two"]));
        assert_eq!(names_in(&cache), ["Two"]);
    }

    /// As with a `LazyCache`: an error replaces the rows, and stays until a better answer.
    #[test]
    fn test_quiet_update_gives_an_error_until_the_next_answer() {
        let cache = make_parsing_cache();
        let _page = cache.to_computed().subscribe(|_| {});
        request().answer(200, names(&["One"]));

        cache.force_update(false);
        request().answer(500, JsJson::Null);
        transaction(|ctx| assert!(matches!(cache.get(ctx), Resource::Error(_))));

        cache.force_update(false);
        let better = request();
        transaction(|ctx| assert!(matches!(cache.get(ctx), Resource::Error(_))));
        better.answer(200, names(&["One"]));
        assert_eq!(names_in(&cache), ["One"]);
    }

    /// A page asking for fresh rows as it opens, before it reads them for the first time.
    #[test]
    fn test_quiet_update_before_the_first_read_is_the_only_request() {
        let cache = make_parsing_cache();
        cache.force_update(false);
        let _page = cache.to_computed().subscribe(|_| {});

        let first = request();
        transaction(|ctx| assert_eq!(cache.get(ctx), Resource::Loading));
        first.answer(200, names(&["One"]));
        assert_eq!(names_in(&cache), ["One"]);
        assert!(requests().is_empty(), "asked again");
    }

    /// Two rows deleted one after the other, and the list asked for again after each.
    #[test]
    fn test_update_during_another_asks_once_more() {
        let cache = make_parsing_cache();
        let _page = cache.to_computed().subscribe(|_| {});
        request().answer(200, names(&["One", "Two", "Three"]));

        cache.force_update(false);
        let before_the_second = request();
        cache.force_update(false);
        cache.force_update(false);
        assert!(requests().is_empty(), "two on their way");
        before_the_second.answer(200, names(&["One", "Two"]));
        assert_eq!(names_in(&cache), ["One", "Two"]);

        request().answer(200, names(&["One"]));
        assert_eq!(names_in(&cache), ["One"]);
        assert!(requests().is_empty(), "asked again");
    }

    #[test]
    fn test_updates_before_the_request_goes_are_one() {
        let cache = make_parsing_cache();
        let _page = cache.to_computed().subscribe(|_| {});
        cache.force_update(true);
        cache.force_update(false);

        let only = request();
        transaction(|ctx| assert_eq!(cache.get(ctx), Resource::Loading));
        only.answer(200, names(&["One"]));
        assert_eq!(names_in(&cache), ["One"]);
        assert!(requests().is_empty(), "asked again");
    }

    #[test]
    fn test_update_with_loading_during_a_quiet_one_hides_the_rows() {
        let cache = make_parsing_cache();
        let _page = cache.to_computed().subscribe(|_| {});
        request().answer(200, names(&["One"]));

        cache.force_update(false);
        let quiet = request();
        cache.force_update(true);
        transaction(|ctx| assert_eq!(cache.get(ctx), Resource::Loading));
        quiet.answer(200, names(&["One"]));
        assert_eq!(names_in(&cache), ["One"]);

        request().answer(200, names(&["Two"]));
        assert_eq!(names_in(&cache), ["Two"]);
    }

    /// The server has built its answer before it saved and deleted what the app has in the
    /// meantime.
    #[test]
    fn test_answer_from_before_a_change_does_not_take_it_back() {
        let cache = make_parsing_cache();
        let _page = cache.to_computed().subscribe(|_| {});
        request().answer(200, names(&["One", "Two", "Three", "Four"]));

        cache.force_update(false);
        let from_before = request();
        let item = |id, name: &str| Item {
            id,
            name: name.to_string(),
        };
        cache.update_item(item(1, "One, saved"));
        cache.remove_item(&2);
        cache.optimistically_set_item(item(3, "Three, saved"));
        cache.commit(&3);
        cache.optimistically_remove_item(&4);
        cache.commit(&4);
        cache.optimistically_set_item(item(0, "A draft"));
        cache.update_item_with_old_key(&0, item(5, "Five, saved"));
        // Under the same temporary id
        cache.optimistically_set_item(item(0, "Another draft"));

        from_before.answer(200, names(&["One", "Two", "Three", "Four"]));
        assert_eq!(
            names_in(&cache),
            ["One, saved", "Three, saved", "Five, saved", "Another draft"]
        );
        let rows = transaction(|ctx| cache.granular::<fn(&Item) -> bool>(ctx, None));
        assert!(
            matches!(rows, Resource::Ready(rows) if rows.len() == 4),
            "an empty row for one deleted"
        );
        cache.rollback(&0);
        assert_eq!(
            names_in(&cache),
            ["One, saved", "Three, saved", "Five, saved"]
        );

        // The server has them all by now, and it's its rows that count again
        cache.force_update(false);
        request().answer(200, names(&["One, by someone else", "Two, made again"]));
        assert_eq!(
            names_in(&cache),
            ["One, by someone else", "Two, made again"]
        );
    }

    #[test]
    fn test_answers_for_an_item_and_the_list_do_not_take_back_what_came_later() {
        let cache = make_parsing_cache().with_item_fetch(
            |key| RequestBuilder::get(format!("{SSR_URL}/{key}")),
            |status, body| {
                (status == 200).then(|| body.into::<String>().map(|name| Item { id: 1, name }))
            },
        );
        let _page = cache.to_computed().subscribe(|_| {});
        request().answer(200, names(&["One", "Two"]));

        // The item is asked for after the list, and comes first
        cache.force_update(false);
        let list = request();
        cache.fetch_item(1);
        request().answer(200, JsJson::String("One, fetched".to_string()));
        list.answer(200, names(&["One", "Two"]));
        assert_eq!(names_in(&cache), ["One, fetched", "Two"]);

        // It's saved, and also in the list, before it comes
        cache.fetch_item(1);
        let from_before = request();
        cache.update_item(Item {
            id: 1,
            name: "One, saved".to_string(),
        });
        cache.force_update(false);
        request().answer(200, names(&["One, saved", "Two"]));
        from_before.answer(200, JsJson::String("One, fetched".to_string()));
        assert_eq!(names_in(&cache), ["One, saved", "Two"]);

        // It's deleted before it comes
        cache.fetch_item(1);
        let from_before = request();
        cache.remove_item(&1);
        from_before.answer(200, JsJson::String("One, saved".to_string()));
        assert_eq!(names_in(&cache), ["Two"]);
    }

    /// The app shows an edit of a row the list doesn't have yet, and the server doesn't save it.
    #[test]
    fn test_rollback_keeps_a_row_fetched_while_its_edit_was_shown() {
        for list_comes_after in [false, true] {
            let cache = make_parsing_cache().with_item_fetch(
                |key| RequestBuilder::get(format!("{SSR_URL}/{key}")),
                |status, body| {
                    (status == 200).then(|| body.into::<String>().map(|name| Item { id: 2, name }))
                },
            );
            let _page = cache.to_computed().subscribe(|_| {});
            request().answer(200, names(&["One"]));

            cache.force_update(false);
            let list = request();
            cache.fetch_item(2);
            let fetched = request();
            cache.optimistically_set_item(Item {
                id: 2,
                name: "Two, edited".to_string(),
            });
            fetched.answer(200, JsJson::String("Two".to_string()));
            if list_comes_after {
                list.answer(200, names(&["One", "Two"]));
            }
            assert_eq!(names_in(&cache), ["One", "Two, edited"]);

            cache.rollback(&2);
            assert_eq!(
                names_in(&cache),
                ["One", "Two"],
                "the list comes after the row: {list_comes_after}"
            );
        }
    }

    /// A page of the list, and the names on it, in turn: `None` is the loading.
    fn show(
        cache: &LazyListCache<ItemKey>,
    ) -> (crate::DropResource, Rc<RefCell<Vec<Option<String>>>>) {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let page = cache.to_computed().subscribe({
            let seen = seen.clone();
            move |list| {
                seen.borrow_mut().push(match list {
                    Resource::Ready(list) => {
                        let names: Vec<_> = list.iter().map(|item| item.name.as_str()).collect();
                        Some(names.join(", "))
                    }
                    _ => None,
                })
            }
        });
        (page, seen)
    }

    /// The app deletes a row while the list is on its way, and forgets the list.
    #[test]
    fn test_forgotten_during_an_update_shows_no_older_answer() {
        let cache = make_parsing_cache();
        let (_page, seen) = show(&cache);
        request().answer(200, names(&["One", "Two", "Three"]));

        cache.force_update(false);
        let from_before = request();
        cache.forget();
        cache.forget();
        assert!(requests().is_empty(), "two on their way");
        from_before.answer(200, names(&["One", "Two"]));

        request().answer(200, names(&["One"]));
        assert!(requests().is_empty(), "asked again");
        let text = |text: &str| Some(text.to_string());
        assert_eq!(
            *seen.borrow(),
            [None, text("One, Two, Three"), None, text("One")]
        );
    }

    /// `forget` alone sends nothing: the next page to show the list does.
    #[test]
    fn test_forgotten_with_nobody_reading_waits_for_the_next_read() {
        let cache = make_parsing_cache();
        let left = cache.to_computed().subscribe(|_| {});
        let from_before = request();
        cache.forget();
        drop(left);
        from_before.answer(200, names(&["One", "Two"]));
        assert!(requests().is_empty(), "asked for the page left");

        let _page = cache.to_computed().subscribe(|_| {});
        request().answer(200, names(&["One"]));
        assert_eq!(names_in(&cache), ["One"]);
    }

    #[test]
    fn test_forgotten_and_updated_during_another_asks_once_more() {
        for (forgets_first, with_loading) in
            [(true, true), (true, false), (false, true), (false, false)]
        {
            let cache = make_parsing_cache();
            let (_page, seen) = show(&cache);
            let from_before = request();
            if forgets_first {
                cache.forget();
            }
            cache.force_update(with_loading);
            if !forgets_first {
                cache.forget();
            }
            from_before.answer(200, names(&["One", "Two"]));

            request().answer(200, names(&["One"]));
            assert!(requests().is_empty(), "asked again");
            assert_eq!(*seen.borrow(), [None, Some("One".to_string())]);
        }
    }

    /// The item is on its way too, and comes after the list that is newer than it.
    #[test]
    fn test_item_forgotten_on_its_way_is_asked_for_again() {
        let cache = make_parsing_cache().with_item_fetch(
            |key| RequestBuilder::get(format!("{SSR_URL}/{key}")),
            |status, body| {
                (status == 200).then(|| body.into::<String>().map(|name| Item { id: 1, name }))
            },
        );
        let (shown, _page) = show_item(&cache, 1);
        request().answer(200, names(&["One"]));

        cache.fetch_item(1);
        let from_before = request();
        cache.forget();
        request().answer(200, names(&["One, saved"]));
        from_before.answer(200, JsJson::String("One, fetched".to_string()));
        assert_eq!(shown.borrow().as_deref(), Some("One, saved"));

        request().answer(200, JsJson::String("One, saved and fetched".to_string()));
        assert_eq!(shown.borrow().as_deref(), Some("One, saved and fetched"));
        assert!(requests().is_empty(), "asked again");
    }

    /// Ann deletes a row while the list is on its way, and Bob, who logs in then, has one with the
    /// same key.
    #[test]
    fn test_hides_no_row_for_what_the_user_before_did() {
        let token = Value::new(Some("ann".to_string()));
        let cache = cache_of(&token);
        let _page = cache.to_computed().subscribe(|_| {});
        request().answer(200, names(&["Ann's"]));

        cache.force_update(false);
        let for_ann = request();
        cache.remove_item(&1);
        token.set(Some("bob".to_string()));
        for_ann.answer(200, names(&["Ann's"]));
        request().answer(200, names(&["Bob's"]));
        assert_eq!(names_in(&cache), ["Bob's"]);
    }

    /// Ann logs in, does something with a row on a page that doesn't show the list, and logs out.
    /// The guest there is then has no token, as the one before her.
    #[test]
    fn test_changes_no_rows_of_the_user_before() {
        fn item(id: i32) -> Item {
            Item {
                id,
                name: "Ann's".to_string(),
            }
        }
        type Change = fn(&LazyListCache<ItemKey>);
        let what_ann_does: [(&str, Change); 6] = [
            ("sets", |cache| cache.optimistically_set_item(item(1))),
            ("hides", |cache| cache.optimistically_remove_item(&1)),
            ("saves", |cache| cache.update_item(item(7))),
            ("saves under another key", |cache| {
                cache.update_item_with_old_key(&1, item(7))
            }),
            ("deletes", |cache| cache.remove_item(&1)),
            ("fetches", |cache| cache.fetch_item(7)),
        ];

        let in_the_event_of_the_login = [false, true];
        for ((what, does), at_once) in what_ann_does
            .into_iter()
            .flat_map(|what| in_the_event_of_the_login.map(|at_once| (what, at_once)))
        {
            let token = Value::new(None);
            let cache = cache_of(&token).with_item_fetch(
                |key| RequestBuilder::get(format!("{SSR_URL}/{key}")),
                |status, body| {
                    (status == 200).then(|| body.into::<String>().map(|name| Item { id: 7, name }))
                },
            );
            cache.force_update(false);
            request().answer(200, names(&["One", "Two"]));

            if at_once {
                transaction(|_| {
                    token.set(Some("ann".to_string()));
                    does(&cache);
                });
            } else {
                token.set(Some("ann".to_string()));
                does(&cache);
            }
            for item in requests() {
                item.answer(200, JsJson::String("Ann's".to_string()));
            }
            token.set(None);

            let (_page, seen) = show(&cache);
            for list in requests() {
                list.answer(200, names(&["One", "Two"]));
            }
            let shown: Vec<_> = seen.borrow().iter().flatten().cloned().collect();
            assert_eq!(
                shown,
                ["One, Two"],
                "after Ann {what} a row, as she logs in: {at_once}"
            );
        }
    }

    /// Bob logs in while the list is on its way, and nothing shows it.
    #[test]
    fn test_answer_does_not_take_back_a_change_of_the_user_there_is() {
        let token = Value::new(Some("ann".to_string()));
        let cache = cache_of(&token);
        cache.force_update(false);
        let for_ann = request();
        token.set(Some("bob".to_string()));
        for_ann.answer(200, names(&["Ann's"]));

        let from_before = request();
        cache.remove_item(&1);
        cache.update_item(Item {
            id: 2,
            name: "Two, saved".to_string(),
        });
        from_before.answer(200, names(&["One", "Two"]));
        assert_eq!(names_in(&cache), ["Two, saved"]);
    }

    /// The page of one item: the name it shows, `None` while there is no such item.
    fn show_item(
        cache: &LazyListCache<ItemKey>,
        key: i32,
    ) -> (Rc<RefCell<Option<String>>>, crate::DropResource) {
        let shown = Rc::new(RefCell::new(None));
        let page = Computed::from({
            let cache = cache.clone();
            move |ctx| cache.get_by_key(ctx, &key)
        })
        .subscribe({
            let shown = shown.clone();
            move |item| {
                *shown.borrow_mut() = match item {
                    Resource::Ready(item) => Some(item.name.clone()),
                    _ => None,
                }
            }
        });
        (shown, page)
    }

    /// Someone else makes the item the page is of, and then deletes it.
    #[test]
    fn test_page_of_an_item_hears_from_quiet_updates_that_it_comes_and_goes() {
        let cache = make_parsing_cache();
        let (shown, _page) = show_item(&cache, 2);
        request().answer(200, names(&["One"]));
        assert_eq!(*shown.borrow(), None);

        cache.force_update(false);
        request().answer(200, names(&["One", "Two"]));
        assert_eq!(shown.borrow().as_deref(), Some("Two"));

        cache.force_update(false);
        request().answer(200, names(&["One"]));
        assert_eq!(*shown.borrow(), None, "shows an item deleted since");
    }

    #[test]
    fn test_page_of_an_item_hears_of_what_the_app_does_with_it() {
        let cache = make_cache().with_item_fetch(
            |key| RequestBuilder::get(format!("{SSR_URL}/{key}")),
            |status, body| {
                (status == 200).then(|| body.into::<String>().map(|name| Item { id: 42, name }))
            },
        );
        seed(&cache);
        let (shown, _page) = show_item(&cache, 42);
        let item = |name: &str| Item {
            id: 42,
            name: name.to_string(),
        };
        assert_eq!(*shown.borrow(), None);

        cache.optimistically_set_item(item("a draft"));
        assert_eq!(shown.borrow().as_deref(), Some("a draft"));
        cache.rollback(&42);
        assert_eq!(*shown.borrow(), None, "not saved");

        cache.update_item(item("saved"));
        assert_eq!(shown.borrow().as_deref(), Some("saved"));
        cache.remove_item(&42);
        assert_eq!(*shown.borrow(), None, "deleted");

        cache.fetch_item(42);
        request().answer(200, JsJson::String("fetched".to_string()));
        assert_eq!(shown.borrow().as_deref(), Some("fetched"));
        cache.optimistically_remove_item(&42);
        cache.commit(&42);
        assert_eq!(*shown.borrow(), None, "deleted for good");

        cache.update_item_with_old_key(&3, item("saved under another key"));
        assert_eq!(shown.borrow().as_deref(), Some("saved under another key"));
        cache.update_item_with_old_key(
            &42,
            Item {
                id: 3,
                name: "Three".to_string(),
            },
        );
        assert_eq!(*shown.borrow(), None, "under its old key");
    }

    /// `vertigo::transaction` docs, the same as for a `LazyCache`: leaving a page and forgetting
    /// its data in one transaction, the address goes first, so the router's render replaces the
    /// page before the page reacts to the forgotten data.
    #[test]
    fn test_left_page_does_not_react_when_the_address_is_written_first() {
        let cache = make_cache();
        seed(&cache);

        // As deep as the route of a `Router`: a computed over the one of its value
        let route = Value::new(1);
        let route_read = route
            .to_computed()
            .when_connect(|| crate::DropResource::new(|| {}));

        let seen = Rc::new(RefCell::new(Vec::new()));
        let page = Rc::new(RefCell::new(None));
        let _router = route_read.subscribe({
            let cache = cache.clone();
            let seen = seen.clone();
            move |route| {
                let new_page = (route == 1).then(|| {
                    let seen = seen.clone();
                    cache
                        .to_computed()
                        .subscribe(move |value| seen.borrow_mut().push(value))
                });
                let old = page.replace(new_page);
                drop(old);
            }
        });
        seen.borrow_mut().clear();

        transaction(|_| {
            route.set(2);
            cache.forget();
        });

        assert!(requests().is_empty(), "fetched for the page left");
        assert!(seen.borrow().is_empty(), "the page left reacted");
    }

    #[test]
    fn test_starts_with_error_fetched_during_ssr() {
        ssr_fetched(SSR_URL, 500, JsJson::Null);

        let cache = make_parsing_cache();

        transaction(|ctx| {
            assert_eq!(
                cache.get(ctx),
                Resource::Error("Unhandled response code 500".to_string())
            )
        });
        assert!(!cache.list_queued.get());
    }

    #[test]
    fn test_fetches_list_not_fetched_during_ssr() {
        ssr_fetched("https://test.example/other", 200, names(&["One"]));

        let cache = make_parsing_cache();

        transaction(|ctx| assert_eq!(cache.get(ctx), Resource::Loading));
        assert!(cache.list_queued.get());
    }

    /// The list the server fetched may be stale for a cache created after the first render,
    /// f. ex. by a route rendered anew after navigating away and back.
    #[test]
    fn test_fetches_list_when_created_after_first_render() {
        ssr_fetched(SSR_URL, 200, names(&["One", "Two"]));

        let in_first_render = crate::exports::in_first_render(make_parsing_cache);
        assert_eq!(get_list(&in_first_render).len(), 2);
        assert!(!in_first_render.list_queued.get());

        let after = make_parsing_cache();
        transaction(|ctx| assert_eq!(after.get(ctx), Resource::Loading));
        assert!(after.list_queued.get());
    }
}
