use std::{fmt::Debug, marker::PhantomData, rc::Rc};

use crate::{
    Computed, Context, DomNode, Instant, JsJsonDeserialize, RequestResponse, Resource, ToComputed,
    dev::SsrFetchRequest,
    driver_module::api::api_fetch_cache,
    fetch::{
        api_response::{ApiResponse, Payload},
        cache_value::{CacheValue, fetch_with_current_token, get_unique_id},
    },
    get_driver,
    struct_mut::ValueMut,
    transaction,
};

use super::request_builder::{RequestBuilder, ResponseBody};

type MapResponse<T> = Option<Result<T, String>>;

/// A structure similar to [Value](crate::Value) but supports Loading/Error states and automatic refresh
/// after defined amount of time.
///
/// When the server already fetched the value while rendering the page, a cache created during the
/// first render starts with that response, so hydration renders the same value without fetching it
/// again. One created later fetches, as the value may have changed since.
///
/// It takes that response at its word, until the TTL runs out. A cache with a bearer token only
/// takes one fetched with a token, but cookies can't be told apart like that: for data that
/// depends on them, either the server has to fetch with them (`ssr_fetch_cookie` in vertigo-cli),
/// or the app has to leave the cache alone during SSR, f. ex. render a spinner when
/// `get_driver().is_server()`.
///
/// ```rust
/// use vertigo::{LazyCache, RequestBuilder, AutoJsJson};
///
/// #[derive(AutoJsJson, PartialEq, Clone)]
/// pub struct Model {
///     id: i32,
///     name: String,
/// }
///
/// pub struct TodoState {
///     posts: LazyCache<Vec<Model>>,
/// }
///
/// impl TodoState {
///     pub fn new() -> Self {
///         let posts = RequestBuilder::get("https://some.api/posts")
///             .ttl_seconds(300)
///             .lazy_cache(|status, body| {
///                 if status == 200 {
///                     Some(body.into::<Vec<Model>>())
///                 } else {
///                     None
///                 }
///             });
///
///         TodoState {
///             posts
///         }
///     }
/// }
/// ```
///
/// See ["todo" example](../src/vertigo_demo/app/todo/state.rs.html) in vertigo-demo package for more.
pub struct LazyCache<T: PartialEq + 'static> {
    cache: Cache,
    _type: PhantomData<Rc<T>>,
}

impl<T: PartialEq + 'static> Debug for LazyCache<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LazyCache")
            .field("queued", &self.cache.queued)
            .finish()
    }
}

impl<T: PartialEq> Clone for LazyCache<T> {
    fn clone(&self) -> Self {
        LazyCache {
            cache: self.cache.clone(),
            _type: PhantomData,
        }
    }
}

impl<T: PartialEq> LazyCache<T> {
    pub fn new(
        request: RequestBuilder,
        map_response: impl Fn(u32, ResponseBody) -> MapResponse<T> + 'static,
    ) -> Self {
        // With `typed` below, the only code that depends on `T`. The cache keeps the value
        // as a `Payload`, so everything else it does is one copy for all types.
        let map_response =
            move |status, body| map_response(status, body).map(|value| value.map(Payload::new));

        Self {
            cache: Cache::new(request, Rc::new(map_response)),
            _type: PhantomData,
        }
    }
}

impl<T: PartialEq> LazyCache<T> {
    /// Get value (update if needed)
    pub fn get(&self, context: &Context) -> Resource<Rc<T>> {
        typed(self.cache.get(context))
    }

    /// Delete value so it will refresh on next access
    ///
    /// The answer to a request already on its way may be from before this call, so it's dropped,
    /// and the request goes again if something still reads the cache. Called more often than the
    /// server answers, it leaves nothing to show: to poll, use
    /// [`force_update`](LazyCache::force_update) with `false`.
    pub fn forget(&self) {
        self.cache.forget();
    }

    /// Force refresh the value now
    ///
    /// The answer to a request already on its way may be from before this call, so one more
    /// request follows it.
    pub fn force_update(&self, with_loading: bool) {
        self.cache.update(with_loading, true)
    }

    /// Injects an optimistic value into the cache immediately, without waiting for a server response.
    /// The cache will not auto-refresh until explicitly refreshed via [`force_update`](LazyCache::force_update)
    /// or TTL expires.
    ///
    /// With [`bearer_auth`](crate::RequestBuilder::bearer_auth), the value is for whoever has the
    /// token once the event is over - f. ex. for the user who has just logged in, when it's set
    /// together with their token.
    ///
    /// Typical optimistic update workflow:
    /// 1. Call `set_optimistic(new_state)` — UI updates immediately
    /// 2. Send the mutation request to the server
    /// 3. On success, call `force_update(false)` to silently reconcile with real server state
    /// 4. On failure, call `force_update(true)` to reload with a loading indicator
    pub fn optimistically_set(&self, value: T) {
        self.cache.set_own(Payload::new(value));
    }

    /// Mutates the optimistic value in the cache.
    /// This is useful when the state is large and you want to efficiently update it without replacing the entire object.
    /// Works only when the current state is `Resource::Ready`.
    ///
    /// NOTE: If you have a long list of objects, consider using [`LazyListCache`](crate::fetch::lazy_list_cache::LazyListCache) instead.
    pub fn optimistically_change(&self, modify: impl FnOnce(&mut T))
    where
        T: Clone,
    {
        if let Resource::Ready(current_value) = typed::<T>(self.cache.current()) {
            let mut new_value = (*current_value).clone();
            modify(&mut new_value);
            self.cache.replace_ready(Payload::new(new_value));
        }
    }

    /// Update the value if expired
    pub fn update(&self, with_loading: bool, force: bool) {
        self.cache.update(with_loading, force)
    }

    /// Fetch the value again now and wait until the new one is in the cache - unlike with
    /// [`force_update`](LazyCache::force_update), whose caller can't tell when that happens.
    /// The current value stays until then, without a loading state, and the response replaces
    /// it - an error as well, as with `force_update`.
    ///
    /// Reading the cache right after gives the new value. The page shows it once the task gives
    /// way - at its next `.await` that waits, or when it ends - as from one `.await` to the next
    /// a task runs in one transaction. So code that acts on what the new data renders, e.g.
    /// scrolls to the comment it brings, waits for the paint:
    ///
    /// ```rust
    /// use vertigo::{LazyCache, get_driver, js};
    ///
    /// async fn show_new_comment(comments: LazyCache<Vec<String>>) {
    ///     comments.refresh().await;
    ///     get_driver().next_paint().await;
    ///     js! { document.getElementById("new-comment").scrollIntoView() };
    /// }
    /// ```
    pub fn refresh(&self) -> impl Future<Output = ()> {
        // Not an `async fn`: that would wrap the future of `Cache::refresh` in one of its own
        // for each `T`.
        self.cache.refresh()
    }
}

/// The value a cache keeps, as the [`LazyCache`] of its type hands it out.
fn typed<T: 'static>(resource: Resource<Payload>) -> Resource<Rc<T>> {
    match resource {
        Resource::Ready(payload) => match payload.downcast() {
            Some(value) => Resource::Ready(value),
            // Can't happen: only `LazyCache<T>` puts values in its `Cache`, and only `T`s.
            None => Resource::Error(wrong_type()),
        },
        Resource::Loading => Resource::Loading,
        Resource::Error(message) => Resource::Error(message),
    }
}

fn wrong_type() -> String {
    "vertigo: LazyCache holds a value of another type".to_string()
}

/// All of a [`LazyCache`] but mapping the response ([`LazyCache::new`]) and handing out the
/// value ([`LazyCache::get`]) - the same code for every type a cache keeps.
#[derive(Clone)]
struct Cache {
    id: u64,
    value: CacheValue<ApiResponse>,
    queued: Rc<ValueMut<bool>>,
    /// If a forced update came while `queued`.
    again: Rc<ValueMut<bool>>,
    /// When the request was sent whose answer was taken in last, by [`get_unique_id`].
    answered: Rc<ValueMut<u64>>,
    request: Rc<RequestBuilder>,
    map_response: Rc<dyn Fn(u32, ResponseBody) -> MapResponse<Payload>>,
}

impl Cache {
    fn new(
        request: RequestBuilder,
        map_response: Rc<dyn Fn(u32, ResponseBody) -> MapResponse<Payload>>,
    ) -> Self {
        let init_value = match cached_response(&request) {
            Some((response, expiry)) => {
                ApiResponse::new(into_resource(response.into(map_response.as_ref())), expiry)
            }
            None => ApiResponse::Uninitialized,
        };

        Self {
            id: get_unique_id(),
            value: CacheValue::new(
                init_value,
                ApiResponse::Uninitialized,
                || {},
                request.get_bearer_auth(),
            ),
            queued: Rc::new(ValueMut::new(false)),
            again: Rc::new(ValueMut::new(false)),
            answered: Rc::new(ValueMut::new(0)),
            request: Rc::new(request),
            map_response,
        }
    }

    fn get(&self, context: &Context) -> Resource<Payload> {
        let api_response = self.value.get(context);

        // Another user's: a computed gets the value again once that's gone, and asks then
        let needs_update = match &api_response {
            Some(api_response) => api_response.needs_update(),
            None => !context.is_tracking(),
        };
        if !self.queued.get() && needs_update {
            self.update(false, false);
        }

        value_of(api_response)
    }

    /// The value now, outside of any reactive context.
    fn current(&self) -> Resource<Payload> {
        value_of(transaction(|context| self.value.get(context)))
    }

    fn forget(&self) {
        self.value.forget();
    }

    /// A value of the app's own, see [`LazyCache::optimistically_set`].
    fn set_own(&self, value: Payload) {
        self.value
            .set_own(ApiResponse::new(Resource::Ready(value), None));
    }

    /// A changed version of the value there is, for whoever it was for.
    fn replace_ready(&self, value: Payload) {
        self.value
            .replace(ApiResponse::new(Resource::Ready(value), None));
    }

    fn update(&self, with_loading: bool, force: bool) {
        if self.queued.get() {
            if force {
                self.again.set(true);
                if with_loading {
                    let value = self.value.clone();
                    // In a task, as below, because a render, which may call this, can't set values
                    get_driver().spawn(async move { value.set(ApiResponse::new_loading()) });
                }
            }
            return;
        }

        self.queued.set(true); //set lock

        let self_clone = self.clone();

        get_driver().spawn(async move {
            if !self_clone.queued.get() {
                log::error!("force_update_spawn: queued.get() in spawn -> expected false");
                return;
            }

            // The request goes only now, so a forced update that came since then needs no other
            let force = self_clone.again.change(std::mem::take) || force;
            let api_response = transaction(|context| self_clone.value.get(context));

            if force || api_response.is_none_or(|api_response| api_response.needs_update()) {
                self_clone.fetch(with_loading).await;
            }

            self_clone.unlock();
        });
    }

    /// Lets the next update in - at once if a forced one has come already, or if the answer was
    /// dropped and someone still waits for one.
    fn unlock(&self) {
        self.queued.set(false);
        if self.again.get() || self.value.is_wanted() {
            self.update(false, true);
        }
    }

    async fn refresh(&self) {
        // Held like in `update`, so that reading the cache meanwhile doesn't send a second
        // request. An update already on its way keeps its own - both then fetch, and the
        // response to the later request stays.
        let locked = !self.queued.get();
        if locked {
            self.queued.set(true);
        }

        // With its answer dropped, the new value is still to come
        while !self.fetch(false).await {}

        if locked {
            self.unlock();
        }
    }

    /// Gives `false` if the answer was dropped, as the cache was forgotten meanwhile.
    async fn fetch(&self, with_loading: bool) -> bool {
        if with_loading {
            self.value.set(ApiResponse::new_loading());
        }

        let (sent, response) = fetch_with_current_token(&self.request).await;

        if self.value.forgotten_since(sent) {
            return false;
        }
        // A `refresh` may have asked later and have its answer already, which is the newer one
        if self.answered.get() > sent && matches!(self.current(), Resource::Ready(_)) {
            return true;
        }
        self.answered.set(sent);

        let expiry = expiry(&self.request);
        let new_value = into_resource(response.into(self.map_response.as_ref()));

        self.value.set(ApiResponse::new(new_value, expiry));
        true
    }
}

/// The response the server fetched for `request` while rendering the page, and when it expires.
fn cached_response(request: &RequestBuilder) -> Option<(RequestResponse, Option<Instant>)> {
    let ssr_request = as_sent(request);
    let response = api_fetch_cache().get_response(&ssr_request)?;
    Some((RequestResponse::new(ssr_request, response), expiry(request)))
}

/// `request` as it is sent, its bearer token included. A cache looks up what the server fetched
/// by this too, so one with a token doesn't start with what a guest was given.
fn as_sent(request: &RequestBuilder) -> SsrFetchRequest {
    transaction(|context| request.clone().to_request_context(context))
}

fn expiry(request: &RequestBuilder) -> Option<Instant> {
    request
        .get_ttl()
        .map(|ttl| get_driver().now().add_duration(ttl))
}

/// What a cache shows of `api_response`, which is `None` for another bearer token.
fn value_of(api_response: Option<ApiResponse>) -> Resource<Payload> {
    api_response.map_or(Resource::Loading, |api_response| api_response.get_value())
}

fn into_resource(value: Result<Payload, String>) -> Resource<Payload> {
    match value {
        Ok(value) => Resource::Ready(value),
        Err(message) => Resource::Error(message),
    }
}

impl<T: Clone + PartialEq> ToComputed<Resource<Rc<T>>> for LazyCache<T> {
    fn to_computed(&self) -> Computed<Resource<Rc<T>>> {
        Computed::from({
            let state = self.clone();
            move |context| state.get(context)
        })
    }
}

impl<T: Clone + PartialEq> LazyCache<T> {
    pub fn to_computed(&self) -> Computed<Resource<Rc<T>>> {
        <Self as ToComputed<Resource<Rc<T>>>>::to_computed(self)
    }
}

impl<T: PartialEq> PartialEq for LazyCache<T> {
    fn eq(&self, other: &Self) -> bool {
        self.cache.id == other.cache.id
    }
}

impl<T: PartialEq + Clone> LazyCache<T> {
    pub fn render(&self, render: impl Fn(Rc<T>) -> DomNode + 'static) -> DomNode {
        crate::render::render_value(self.to_computed(), move |value| match value {
            Resource::Ready(value) => render(value),
            Resource::Loading => {
                use crate as vertigo;

                vertigo::dom! {
                    <div>
                        "Loading ..."
                    </div>
                }
            }
            Resource::Error(error) => {
                use crate as vertigo;

                vertigo::dom! {
                    <div>
                        "error = "
                        {error}
                    </div>
                }
            }
        })
    }
}

impl<T: PartialEq + JsJsonDeserialize> LazyCache<T> {
    /// Helper to easily create a lazy cache of `Vec<T>` deserialized from provided URL base and route
    ///
    /// ```rust
    /// use vertigo::{LazyCache, AutoJsJson};
    ///
    /// #[derive(AutoJsJson, PartialEq, Clone)]
    /// pub struct Model {
    ///     id: i32,
    ///     name: String,
    /// }
    ///
    /// let posts = LazyCache::<Vec<Model>>::new_resource("https://some.api", "/posts", 60);
    /// ```
    pub fn new_resource(api: &str, path: &str, ttl: u64) -> Self {
        let url = [api, path].concat();

        LazyCache::new(
            get_driver().request_get(url).ttl_seconds(ttl),
            |status, body| {
                if status == 200 {
                    Some(body.into::<T>())
                } else {
                    None
                }
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use super::*;
    use crate::dev::{SsrFetchResponse, SsrFetchResponseContent};
    use crate::driver_module::api::{api_fetch, api_timers};
    use crate::tests::browser::{request, requests, settle};
    use crate::{DropResource, JsJson, JsJsonSerialize, Value};

    #[tokio::test]
    async fn test_lazy_cache_optimistically_set() {
        let cache = RequestBuilder::get("https://test.com/api").lazy_cache(|status, body| {
            if status == 200 {
                Some(body.into::<String>())
            } else {
                None
            }
        });

        // Before optimistic: Loading
        transaction(|context| {
            assert_eq!(cache.get(context), Resource::Loading);
        });

        // Inject optimistic value
        cache.optimistically_set("optimistic".to_string());

        // Immediately Ready — no fetch needed
        transaction(|context| {
            assert_eq!(
                cache.get(context),
                Resource::Ready(Rc::new("optimistic".to_string()))
            );
        });

        // Value should persist (expiry: None means no auto-expiry)
        tokio::task::yield_now().await;
        transaction(|context| {
            assert_eq!(
                cache.get(context),
                Resource::Ready(Rc::new("optimistic".to_string()))
            );
        });
    }

    #[tokio::test]
    async fn test_lazy_cache_optimistically_change() {
        let cache = RequestBuilder::get("https://test.com/api").lazy_cache(|status, body| {
            if status == 200 {
                Some(body.into::<Vec<String>>())
            } else {
                None
            }
        });

        transaction(|context| {
            assert_eq!(cache.get(context), Resource::Loading);
        });

        // Initialize with optimistic data
        cache.optimistically_set(vec!["first".to_string()]);

        transaction(|context| {
            assert_eq!(
                cache.get(context),
                Resource::Ready(Rc::new(vec!["first".to_string()]))
            );
        });

        // Change optimistic data
        cache.optimistically_change(|data| {
            data.push("second".to_string());
        });

        // Verify changes are applied immediately
        transaction(|context| {
            assert_eq!(
                cache.get(context),
                Resource::Ready(Rc::new(vec!["first".to_string(), "second".to_string()]))
            );
        });
    }

    #[tokio::test]
    async fn test_lazy_cache_initial_state() {
        let cache = RequestBuilder::get("https://test.com/api").lazy_cache(|status, body| {
            if status == 200 {
                Some(body.into::<String>())
            } else {
                None
            }
        });

        transaction(|context| {
            let result = cache.get(context);
            assert_eq!(result, Resource::Loading);
        });
    }

    /// The value the server fetched may be stale for a cache created after the first render,
    /// f. ex. by a route rendered anew after navigating away and back.
    #[tokio::test]
    async fn test_lazy_cache_starts_with_ssr_response_in_first_render_only() {
        use crate::{driver_module::api::ssr_fetched, exports::in_first_render};

        const URL: &str = "https://test.com/api";

        fn make_cache() -> LazyCache<String> {
            RequestBuilder::get(URL).lazy_cache(|status, body| {
                if status == 200 {
                    Some(body.into::<String>())
                } else {
                    None
                }
            })
        }

        ssr_fetched(URL, 200, JsJson::String("from server".to_string()));

        let created_in_first_render = in_first_render(make_cache);
        transaction(|context| {
            assert_eq!(
                created_in_first_render.get(context),
                Resource::Ready(Rc::new("from server".to_string()))
            );
        });

        let after = make_cache();
        transaction(|context| assert_eq!(after.get(context), Resource::Loading));
    }

    /// The server fetched with the member's token, and leaves it out of what it puts in the page.
    #[tokio::test]
    async fn test_lazy_cache_with_bearer_token_starts_with_ssr_response() {
        use crate::{driver_module::api::ssr_fetched_request, exports::in_first_render};

        const URL: &str = "https://test.com/api/private";

        ssr_fetched_request(
            RequestBuilder::get(URL).to_request(Some("member".to_string())),
            200,
            JsJson::String("the member's".to_string()),
        );

        let member = in_first_render(|| {
            RequestBuilder::get(URL)
                .bearer_auth(Some("member".to_string()))
                .lazy_cache(|status, body| (status == 200).then(|| body.into::<String>()))
        });
        transaction(|context| {
            assert_eq!(
                member.get(context),
                Resource::Ready(Rc::new("the member's".to_string()))
            );
        });
    }

    /// The server rendered the page for a guest, so a cache with a token fetches for itself.
    #[tokio::test]
    async fn test_lazy_cache_with_bearer_token_skips_ssr_response_of_a_guest() {
        use crate::{driver_module::api::ssr_fetched, exports::in_first_render};

        const URL: &str = "https://test.com/api/private";

        ssr_fetched(URL, 200, JsJson::String("a guest's".to_string()));

        let member = in_first_render(|| {
            RequestBuilder::get(URL)
                .bearer_auth(Some("member".to_string()))
                .lazy_cache(|status, body| (status == 200).then(|| body.into::<String>()))
        });
        transaction(|context| assert_eq!(member.get(context), Resource::Loading));
    }

    #[tokio::test]
    async fn test_lazy_cache_refresh_waits_for_the_new_value() {
        let calls = Rc::new(std::cell::Cell::new(0));
        api_fetch().set_mock_handler({
            let calls = calls.clone();
            move |_request| {
                calls.set(calls.get() + 1);
                SsrFetchResponse::Ok {
                    status: 200,
                    response: SsrFetchResponseContent::Json(JsJson::String(format!(
                        "response {}",
                        calls.get()
                    ))),
                }
            }
        });

        let cache = RequestBuilder::get("https://test.com/api")
            .lazy_cache(|status, body| (status == 200).then(|| body.into::<String>()));
        cache.optimistically_set("old".to_string());

        for expected in ["response 1", "response 2"] {
            cache.refresh().await;
            transaction(|context| {
                assert_eq!(
                    cache.get(context),
                    Resource::Ready(Rc::new(expected.to_string()))
                );
            });
        }
        assert_eq!(calls.get(), 2);
    }

    #[tokio::test]
    async fn test_lazy_cache_reads_a_text_response() {
        api_fetch().set_mock_handler(|_request| SsrFetchResponse::Ok {
            status: 200,
            response: SsrFetchResponseContent::Text("# Notes".to_string()),
        });

        let cache = RequestBuilder::get("https://test.com/notes.md").lazy_cache(|status, body| {
            match (status, body) {
                (200, ResponseBody::Text(text)) => Some(Ok(text)),
                _ => None,
            }
        });
        cache.refresh().await;

        transaction(|context| {
            assert_eq!(
                cache.get(context),
                Resource::Ready(Rc::new("# Notes".to_string()))
            );
        });
    }

    #[tokio::test]
    async fn test_lazy_cache_refresh_in_a_transaction_reads_the_new_value() {
        use std::task::{Context as TaskContext, Poll, Waker};

        api_fetch().set_mock_handler(|_request| SsrFetchResponse::Ok {
            status: 200,
            response: SsrFetchResponseContent::Json(JsJson::String("new".to_string())),
        });

        let cache = RequestBuilder::get("https://test.com/api")
            .lazy_cache(|status, body| (status == 200).then(|| body.into::<String>()));
        cache.optimistically_set("old".to_string());
        transaction(|context| cache.get(context));

        // In the browser a task goes on in a timer its waker sets, and from one `.await` to the
        // next it runs in that event's transaction - so the read after the response comes
        // before the wave. Here: one poll, in one transaction.
        let mut task = std::pin::pin!(async {
            cache.refresh().await;
            transaction(|context| cache.get(context))
        });
        let read = transaction(|_| {
            task.as_mut()
                .poll(&mut TaskContext::from_waker(Waker::noop()))
        });

        assert_eq!(
            read,
            Poll::Ready(Resource::Ready(Rc::new("new".to_string())))
        );
    }

    #[tokio::test]
    async fn test_lazy_cache_changes_in_one_transaction_build_on_each_other() {
        let cache = RequestBuilder::get("https://test.com/api")
            .lazy_cache(|status, body| (status == 200).then(|| body.into::<Vec<String>>()));
        cache.optimistically_set(Vec::new());
        transaction(|context| cache.get(context));

        transaction(|_| {
            cache.optimistically_change(|list| list.push("first".to_string()));
            cache.optimistically_change(|list| list.push("second".to_string()));
        });

        transaction(|context| {
            assert_eq!(
                cache.get(context),
                Resource::Ready(Rc::new(vec!["first".to_string(), "second".to_string()]))
            );
        });
    }

    #[tokio::test]
    async fn test_lazy_cache_to_computed() {
        let cache = RequestBuilder::get("https://test.com/api").lazy_cache(|status, body| {
            if status == 200 {
                Some(body.into::<String>())
            } else {
                None
            }
        });

        let computed = cache.to_computed();

        transaction(|context| {
            let result = computed.get(context);
            assert_eq!(result, Resource::Loading);
        });
    }

    #[tokio::test]
    async fn test_lazy_cache_token_revalidation() {
        let local = tokio::task::LocalSet::new();
        local
            .run_until(async {
                // Mock timers to execute 0ms timeouts in next tick
                api_timers().set_mock_handler(|duration, callback_id, _kind| {
                    if duration == 0 {
                        tokio::task::spawn_local(async move {
                            api_timers().callback_timeout(callback_id);
                        });
                    }
                });

                let token = Value::new(Some("token1".to_string()));

                let cache = RequestBuilder::get("https://test.com/api")
                    .bearer_auth(token.to_computed())
                    .lazy_cache(|status, body| {
                        if status == 200 {
                            Some(body.into::<String>())
                        } else {
                            None
                        }
                    });

                let api = api_fetch();
                let call_count = Rc::new(crate::dev::ValueMut::new(0));

                {
                    let call_count = call_count.clone();
                    api.set_mock_handler(move |request| {
                        call_count.change(|val| *val += 1);
                        let auth = request
                            .headers
                            .get("Authorization")
                            .cloned()
                            .unwrap_or_default();
                        SsrFetchResponse::Ok {
                            status: 200,
                            response: SsrFetchResponseContent::Json(JsJson::String(format!(
                                "response for {}",
                                auth
                            ))),
                        }
                    });
                }

                // 1. Initial access and keep observed
                let _drop = cache.to_computed().subscribe(|_| {});

                transaction(|context| {
                    let res = cache.get(context);
                    assert_eq!(res, Resource::Loading);
                });

                // Small sleep to let spawned tasks run
                tokio::task::yield_now().await;

                // 2. Check data
                transaction(|context| {
                    let res = cache.get(context);
                    if let Resource::Ready(val) = res {
                        assert_eq!(val.as_str(), "response for Bearer token1");
                    } else {
                        panic!("Expected Ready, got {:?}", res);
                    }
                });
                // Once. Subscribing to the token is not a token change, so it does not
                // invalidate what was just fetched - this used to count 2.
                assert_eq!(call_count.get(), 1);

                // 3. Change token
                transaction(|_| {
                    token.set(Some("token2".to_string()));
                });

                // Wait for revalidation
                tokio::task::yield_now().await;
                tokio::task::yield_now().await;

                // 4. Check data again
                transaction(|context| {
                    let res = cache.get(context);
                    if let Resource::Ready(val) = res {
                        assert_eq!(val.as_str(), "response for Bearer token2");
                    } else {
                        panic!("Expected Ready after token change, got {:?}", res);
                    }
                });
                assert_eq!(call_count.get(), 2);
            })
            .await;
    }

    /// The text of whoever has the token.
    fn cache_of(token: &Value<Option<String>>) -> LazyCache<String> {
        RequestBuilder::get("https://test.com/api")
            .bearer_auth(token.to_computed())
            .lazy_cache(|status, body| (status == 200).then(|| body.into::<String>()))
    }

    /// A page shown before the login: its request goes without a token, which comes before the
    /// answer does.
    #[test]
    fn test_lazy_cache_asks_again_when_the_token_comes_before_the_answer() {
        let token = Value::new(None);
        let cache = cache_of(&token);
        let _shown = cache.to_computed().subscribe(|_| {});

        let guest = request();
        assert_eq!(guest.authorization(), None);
        token.set(Some("member".to_string()));
        guest.answer(401, JsJson::Null);

        let member = request();
        assert_eq!(member.authorization(), Some("Bearer member"));
        transaction(|context| assert_eq!(cache.get(context), Resource::Loading));

        member.answer(200, "for the member".to_string().to_json());
        transaction(|context| {
            assert_eq!(
                cache.get(context),
                Resource::Ready(Rc::new("for the member".to_string()))
            );
        });
        assert!(requests().is_empty(), "one request was enough");
    }

    /// Bob logs in while Ann's data is being refreshed.
    #[test]
    fn test_lazy_cache_refresh_brings_nothing_of_the_user_before() {
        let token = Value::new(Some("ann".to_string()));
        let cache = cache_of(&token);
        let seen = Rc::new(RefCell::new(Vec::new()));
        let _shown = cache.to_computed().subscribe({
            let seen = seen.clone();
            move |value| seen.borrow_mut().push(value)
        });
        request().answer(200, "ann 1".to_string().to_json());

        let refreshed = Rc::new(Cell::new(false));
        get_driver().spawn({
            let cache = cache.clone();
            let refreshed = refreshed.clone();
            async move {
                cache.refresh().await;
                refreshed.set(true);
            }
        });
        let for_ann = request();
        seen.borrow_mut().clear();

        token.set(Some("bob".to_string()));
        for_ann.answer(200, "ann 2".to_string().to_json());
        assert!(!refreshed.get(), "the answer for Bob isn't there yet");

        let for_bob = request();
        assert_eq!(for_bob.authorization(), Some("Bearer bob"));
        for_bob.answer(200, "bob 1".to_string().to_json());
        assert!(refreshed.get());
        assert_eq!(
            *seen.borrow(),
            [
                Resource::Loading,
                Resource::Ready(Rc::new("bob 1".to_string()))
            ]
        );
    }

    /// An app of before may forget the cache on a new token itself. From a subscription that's
    /// refused, with an error, and the cache forgets on its own.
    #[test]
    fn test_lazy_cache_asks_again_whatever_the_app_does_on_a_new_token() {
        let token = Value::new(Some("ann".to_string()));
        let cache = cache_of(&token);
        let _app = token.to_computed().subscribe({
            let cache = cache.clone();
            move |_| cache.forget()
        });
        let _shown = cache.to_computed().subscribe(|_| {});
        request().answer(200, "ann 1".to_string().to_json());

        token.set(Some("bob".to_string()));
        assert_eq!(request().authorization(), Some("Bearer bob"));
    }

    type Seen = Rc<RefCell<Vec<Resource<Rc<String>>>>>;

    /// A page showing the cache, and what it got, in turn.
    fn show(cache: &LazyCache<String>) -> (DropResource, Seen) {
        let seen = Seen::default();
        let page = cache.to_computed().subscribe({
            let seen = seen.clone();
            move |value| seen.borrow_mut().push(value)
        });
        (page, seen)
    }

    fn text(text: &str) -> Resource<Rc<String>> {
        Resource::Ready(Rc::new(text.to_string()))
    }

    /// Refreshes it in a task, and tells whether that has ended.
    fn refresh(cache: &LazyCache<String>) -> Rc<Cell<bool>> {
        let refreshed = Rc::new(Cell::new(false));
        get_driver().spawn({
            let cache = cache.clone();
            let refreshed = refreshed.clone();
            async move {
                cache.refresh().await;
                refreshed.set(true);
            }
        });
        refreshed
    }

    /// The app saves something while the value is on its way, and asks for it again.
    #[test]
    fn test_lazy_cache_update_during_another_asks_once_more() {
        let cache = cache_of(&Value::new(None));
        let (_shown, seen) = show(&cache);
        let from_before = request();
        cache.force_update(false);
        cache.force_update(false);
        assert!(requests().is_empty(), "two on their way");
        from_before.answer(200, "before".to_string().to_json());

        request().answer(200, "after".to_string().to_json());
        assert!(requests().is_empty(), "asked again");
        assert_eq!(
            *seen.borrow(),
            [Resource::Loading, text("before"), text("after")]
        );
    }

    #[test]
    fn test_lazy_cache_updates_before_the_request_goes_are_one() {
        let cache = cache_of(&Value::new(None));
        let (_shown, seen) = show(&cache);
        cache.optimistically_set("the app's".to_string());
        cache.force_update(false);
        cache.force_update(false);

        request().answer(200, "the server's".to_string().to_json());
        assert!(requests().is_empty(), "asked again");
        assert_eq!(
            *seen.borrow(),
            [Resource::Loading, text("the app's"), text("the server's")]
        );
    }

    #[test]
    fn test_lazy_cache_update_with_loading_during_a_quiet_one_shows_it() {
        let cache = cache_of(&Value::new(None));
        let (_shown, seen) = show(&cache);
        request().answer(200, "1".to_string().to_json());

        cache.force_update(false);
        let quiet = request();
        cache.force_update(true);
        settle();
        assert_eq!(
            *seen.borrow(),
            [Resource::Loading, text("1"), Resource::Loading]
        );
        quiet.answer(200, "2".to_string().to_json());
        assert_eq!(seen.borrow().last(), Some(&text("2")));

        request().answer(200, "3".to_string().to_json());
        assert_eq!(seen.borrow().last(), Some(&text("3")));
    }

    /// `refresh` ends with its own answer, whatever is to follow.
    #[test]
    fn test_lazy_cache_update_during_a_refresh_asks_once_more() {
        let cache = cache_of(&Value::new(None));
        let refreshed = refresh(&cache);
        let from_before = request();
        cache.force_update(false);
        from_before.answer(200, "before".to_string().to_json());
        assert!(refreshed.get());

        request().answer(200, "after".to_string().to_json());
        assert!(requests().is_empty(), "asked again");
        transaction(|context| assert_eq!(cache.get(context), text("after")));
    }

    /// `refresh` asks also while an update is on its way, the answer to which may come last.
    #[test]
    fn test_lazy_cache_puts_no_older_answer_over_the_one_to_a_refresh() {
        let cache = cache_of(&Value::new(None));
        let (_shown, seen) = show(&cache);
        let from_before = request();
        refresh(&cache);
        request().answer(200, "after".to_string().to_json());
        from_before.answer(200, "before".to_string().to_json());
        assert_eq!(*seen.borrow(), [Resource::Loading, text("after")]);

        // It's better than an error, though
        cache.force_update(false);
        let from_before = request();
        refresh(&cache);
        request().answer(500, JsJson::Null);
        assert!(matches!(seen.borrow().last(), Some(Resource::Error(_))));
        from_before.answer(200, "before".to_string().to_json());
        assert_eq!(seen.borrow().last(), Some(&text("before")));
    }

    /// The app saves something while the value is on its way, and forgets it.
    #[test]
    fn test_lazy_cache_forgotten_during_an_update_shows_no_older_answer() {
        let cache = cache_of(&Value::new(None));
        let (_shown, seen) = show(&cache);
        request().answer(200, "1".to_string().to_json());

        cache.force_update(false);
        let from_before = request();
        cache.forget();
        cache.forget();
        assert!(requests().is_empty(), "two on their way");
        from_before.answer(200, "2".to_string().to_json());

        request().answer(200, "3".to_string().to_json());
        assert!(requests().is_empty(), "asked again");
        assert_eq!(
            *seen.borrow(),
            [Resource::Loading, text("1"), Resource::Loading, text("3")]
        );
    }

    /// There is nothing to forget yet, but the answer.
    #[test]
    fn test_lazy_cache_forgotten_during_the_first_load_asks_again() {
        let cache = cache_of(&Value::new(None));
        let (_shown, seen) = show(&cache);
        let from_before = request();
        cache.forget();
        from_before.answer(500, JsJson::Null);

        // And once more, while that one is on its way
        let from_before = request();
        cache.forget();
        from_before.answer(200, "before".to_string().to_json());

        request().answer(200, "after".to_string().to_json());
        assert!(requests().is_empty(), "asked again");
        assert_eq!(*seen.borrow(), [Resource::Loading, text("after")]);
    }

    /// `forget` alone sends nothing: the next page to show the cache does.
    #[test]
    fn test_lazy_cache_forgotten_with_nobody_reading_waits_for_the_next_read() {
        let cache = cache_of(&Value::new(None));
        let (left, _) = show(&cache);
        let from_before = request();
        cache.forget();
        drop(left);
        from_before.answer(200, "before".to_string().to_json());
        assert!(requests().is_empty(), "asked for the page left");

        let (_shown, seen) = show(&cache);
        request().answer(200, "after".to_string().to_json());
        assert_eq!(*seen.borrow(), [Resource::Loading, text("after")]);
    }

    #[test]
    fn test_lazy_cache_forgotten_and_updated_during_another_asks_once_more() {
        for (forgets_first, with_loading) in
            [(true, true), (true, false), (false, true), (false, false)]
        {
            let cache = cache_of(&Value::new(None));
            let (_shown, seen) = show(&cache);
            let from_before = request();
            if forgets_first {
                cache.forget();
            }
            cache.force_update(with_loading);
            if !forgets_first {
                cache.forget();
            }
            from_before.answer(200, "before".to_string().to_json());

            request().answer(200, "after".to_string().to_json());
            assert!(requests().is_empty(), "asked again");
            assert_eq!(*seen.borrow(), [Resource::Loading, text("after")]);
        }
    }

    /// `refresh` is to end with the new value in the cache, also with nobody reading it yet.
    #[test]
    fn test_lazy_cache_forgotten_during_a_refresh_ends_it_with_the_newer_answer() {
        let cache = cache_of(&Value::new(None));
        let refreshed = refresh(&cache);
        let from_before = request();
        cache.forget();
        from_before.answer(200, "before".to_string().to_json());
        assert!(!refreshed.get(), "the value isn't there yet");

        request().answer(200, "after".to_string().to_json());
        assert!(refreshed.get());
        assert!(requests().is_empty(), "asked again");
        transaction(|context| assert_eq!(cache.get(context), text("after")));
    }

    #[test]
    fn test_lazy_cache_keeps_what_the_app_sets_after_forgetting() {
        let cache = cache_of(&Value::new(None));
        let (_shown, seen) = show(&cache);
        let from_before = request();
        cache.forget();
        cache.optimistically_set("the app's".to_string());
        from_before.answer(200, "before".to_string().to_json());

        assert!(requests().is_empty(), "asked again");
        assert_eq!(*seen.borrow(), [Resource::Loading, text("the app's")]);
    }

    /// The request that goes again with Bob's token is from after both.
    #[test]
    fn test_lazy_cache_forgotten_with_a_new_token_asks_once_more() {
        let token = Value::new(Some("ann".to_string()));
        let cache = cache_of(&token);
        let (_shown, seen) = show(&cache);
        let for_ann = request();
        token.set(Some("bob".to_string()));
        cache.forget();
        for_ann.answer(200, "ann 1".to_string().to_json());

        let for_bob = request();
        assert_eq!(for_bob.authorization(), Some("Bearer bob"));
        for_bob.answer(200, "bob 1".to_string().to_json());
        assert!(requests().is_empty(), "asked again");
        assert_eq!(*seen.borrow(), [Resource::Loading, text("bob 1")]);
    }

    /// Fetched ahead for Ann, f. ex. by `refresh`, and first shown to Bob.
    #[test]
    fn test_lazy_cache_shows_nothing_fetched_for_another_user() {
        let token = Value::new(Some("ann".to_string()));
        let cache = cache_of(&token);
        cache.force_update(false);
        request().answer(200, "ann 1".to_string().to_json());

        token.set(Some("bob".to_string()));
        let (shown, seen) = show(&cache);
        let for_bob = request();
        assert_eq!(for_bob.authorization(), Some("Bearer bob"));
        for_bob.answer(200, "bob 1".to_string().to_json());
        assert_eq!(
            *seen.borrow(),
            [Resource::Loading, text("bob 1")],
            "not even for a moment"
        );
        drop(shown);

        // Ann is back, and what is fetched for her while nothing shows it is hers
        token.set(Some("ann".to_string()));
        cache.force_update(false);
        request().answer(200, "ann 2".to_string().to_json());
        let _shown = cache.to_computed().subscribe(|_| {});
        assert!(requests().is_empty(), "it has what it needs");
        transaction(|context| {
            assert_eq!(
                cache.get(context),
                Resource::Ready(Rc::new("ann 2".to_string()))
            );
        });
    }

    /// Fetched for Ann, and read in a transaction once Bob has logged in, without being shown.
    #[test]
    fn test_lazy_cache_gives_a_read_nothing_fetched_for_another_user() {
        let token = Value::new(Some("ann".to_string()));
        let cache = cache_of(&token);
        cache.force_update(false);
        request().answer(200, "ann 1".to_string().to_json());

        token.set(Some("bob".to_string()));
        transaction(|context| assert_eq!(cache.get(context), Resource::Loading));
        let for_bob = request();
        assert_eq!(for_bob.authorization(), Some("Bearer bob"));
        for_bob.answer(200, "bob 1".to_string().to_json());
        transaction(|context| assert_eq!(cache.get(context), text("bob 1")));
    }

    /// The app has the profile of whoever logs in from the answer to the login, and sets it with
    /// their token, in one event.
    #[test]
    fn test_lazy_cache_keeps_what_the_app_sets_on_login() {
        for shown_before in [false, true] {
            let token = Value::new(None);
            let cache = cache_of(&token);
            let before = shown_before.then(|| {
                let page = cache.to_computed().subscribe(|_| {});
                request().answer(401, JsJson::Null);
                page
            });

            transaction(|_| {
                token.set(Some("bob".to_string()));
                cache.optimistically_set("bob's".to_string());
                cache.optimistically_change(|profile| profile.push_str(", changed"));
            });
            let (_shown, seen) = show(&cache);
            assert!(
                requests().is_empty(),
                "asked the server, shown before: {shown_before}"
            );
            assert_eq!(*seen.borrow(), [text("bob's, changed")]);
            drop(before);

            // It's Bob's only
            token.set(Some("carol".to_string()));
            assert_eq!(request().authorization(), Some("Bearer carol"));
        }
    }

    /// Bob's answer has come, and the page is shown before the task waiting for it takes it in.
    #[test]
    fn test_lazy_cache_keeps_an_answer_that_comes_before_it_is_shown() {
        let token = Value::new(Some("ann".to_string()));
        let cache = cache_of(&token);
        cache.force_update(false);
        request().answer(200, "ann 1".to_string().to_json());

        token.set(Some("bob".to_string()));
        cache.force_update(false);
        request().arrive(200, "bob 1".to_string().to_json());
        let (_shown, seen) = show(&cache);
        settle();

        assert!(requests().is_empty(), "asked again");
        assert_eq!(*seen.borrow(), [Resource::Loading, text("bob 1")]);
    }

    /// The token changes each time before the answer comes, so the cache gives up at last.
    #[test]
    fn test_lazy_cache_gives_up_when_the_token_changes_during_each_request() {
        let token = Value::new(Some("t0".to_string()));
        let cache = cache_of(&token);
        let refreshed = Rc::new(Cell::new(false));
        get_driver().spawn({
            let cache = cache.clone();
            let refreshed = refreshed.clone();
            async move {
                cache.refresh().await;
                refreshed.set(true);
            }
        });

        for at in 1..=5 {
            let sent = request();
            token.set(Some(format!("t{at}")));
            sent.answer(200, "of the same user".to_string().to_json());
        }

        assert!(refreshed.get());
        assert!(requests().is_empty(), "asked again");
        transaction(|context| assert!(matches!(cache.get(context), Resource::Error(_))));
    }

    /// The value there is in the event of the login is the one for a guest still.
    #[test]
    fn test_lazy_cache_changed_on_login_is_not_for_the_user_before() {
        let token = Value::new(None);
        let cache = cache_of(&token);
        refresh(&cache);
        request().answer(200, "for a guest".to_string().to_json());

        transaction(|_| {
            token.set(Some("ann".to_string()));
            cache.optimistically_change(|text| text.push_str(", changed by Ann"));
        });
        settle();
        token.set(None);

        let (_shown, seen) = show(&cache);
        request().answer(200, "for a guest".to_string().to_json());
        assert_eq!(*seen.borrow(), [Resource::Loading, text("for a guest")]);
    }

    /// Logging out leaves the page, and the app sets the token first, so that the page reacts
    /// before the router's render takes it away. It doesn't ask the server as a guest on its way
    /// out.
    #[test]
    fn test_lazy_cache_left_page_does_not_ask_with_the_token_of_the_logout() {
        let token = Value::new(Some("ann".to_string()));
        let cache = cache_of(&token);

        // As deep as the route of a `Router`: a computed over the one of its value. An app maps it.
        let route = Value::new(1);
        let page_of_route = route
            .to_computed()
            .when_connect(|| DropResource::new(|| {}))
            .map(|route| route);
        let page = Rc::new(RefCell::new(None));
        let _router = page_of_route.subscribe({
            let cache = cache.clone();
            move |route| {
                let new_page = (route == 1).then(|| cache.to_computed().subscribe(|_| {}));
                let old = page.replace(new_page);
                drop(old);
            }
        });
        request().answer(200, "ann 1".to_string().to_json());

        transaction(|_| {
            token.set(None);
            route.set(2);
        });

        assert!(requests().is_empty(), "the page left asked");
    }

    #[tokio::test]
    async fn test_lazy_cache_set_same_computed_token() {
        let local = tokio::task::LocalSet::new();
        local
            .run_until(async {
                // Mock timers to execute 0ms timeouts in next tick
                api_timers().set_mock_handler(|duration, callback_id, _kind| {
                    if duration == 0 {
                        tokio::task::spawn_local(async move {
                            api_timers().callback_timeout(callback_id);
                        });
                    }
                });

                let token_val = Value::new(Some("token1".to_string()));
                let token_computed = token_val.to_computed();

                let rb =
                    RequestBuilder::get("https://test.com/api").bearer_auth(token_computed.clone());

                let call_count = Rc::new(crate::dev::ValueMut::new(0));
                {
                    let call_count = call_count.clone();
                    api_fetch().set_mock_handler(move |request| {
                        call_count.change(|val| *val += 1);
                        let auth = request
                            .headers
                            .get("Authorization")
                            .cloned()
                            .unwrap_or_default();
                        SsrFetchResponse::Ok {
                            status: 200,
                            response: SsrFetchResponseContent::Json(JsJson::String(format!(
                                "resp:{}",
                                auth
                            ))),
                        }
                    });
                }

                let cache = rb.clone().lazy_cache(|status, body| {
                    if status == 200 {
                        Some(body.into::<String>())
                    } else {
                        None
                    }
                });

                let _drop = cache.to_computed().subscribe(|_| {});

                tokio::task::yield_now().await;
                tokio::task::yield_now().await;

                transaction(|context| {
                    let res = cache.get(context);
                    if let Resource::Ready(val) = res {
                        assert_eq!(val.as_str(), "resp:Bearer token1");
                    } else {
                        panic!("Expected Ready, got {:?}", res);
                    }
                });
                assert_eq!(call_count.get(), 1);

                // Setting SAME token computed again on the request builder
                let _ = rb.bearer_auth(token_computed.clone());

                tokio::task::yield_now().await;
                tokio::task::yield_now().await;

                // Should NOT have fetched again yet because token content didn't change and Computed instance is the same
                assert_eq!(call_count.get(), 1);

                // Change content of the same Computed
                transaction(|_| {
                    token_val.set(Some("token2".to_string()));
                });

                tokio::task::yield_now().await;
                tokio::task::yield_now().await;

                transaction(|context| {
                    let res = cache.get(context);
                    if let Resource::Ready(val) = res {
                        assert_eq!(val.as_str(), "resp:Bearer token2");
                    } else {
                        panic!("Expected Ready after token change, got {:?}", res);
                    }
                });
                assert_eq!(call_count.get(), 2);
            })
            .await;
    }

    /// `vertigo::transaction` docs: leaving a page and forgetting its data in one transaction,
    /// the address goes first, so the router's render replaces the page before the page reacts
    /// to the forgotten data - drawing its loading state and fetching once more, for nothing.
    #[tokio::test]
    async fn test_lazy_cache_left_page_does_not_react_when_the_address_is_written_first() {
        use std::cell::{Cell, RefCell};
        let local = tokio::task::LocalSet::new();
        local
            .run_until(async {
                api_timers().set_mock_handler(|duration, callback_id, _kind| {
                    if duration == 0 {
                        tokio::task::spawn_local(async move {
                            api_timers().callback_timeout(callback_id);
                        });
                    }
                });
                let calls = Rc::new(Cell::new(0));
                api_fetch().set_mock_handler({
                    let calls = calls.clone();
                    move |_request| {
                        calls.set(calls.get() + 1);
                        SsrFetchResponse::Ok {
                            status: 200,
                            response: SsrFetchResponseContent::Json(JsJson::String(
                                "fetched".to_string(),
                            )),
                        }
                    }
                });

                let cache = RequestBuilder::get("https://test.com/api")
                    .lazy_cache(|status, body| (status == 200).then(|| body.into::<String>()));
                cache.optimistically_set("shown".to_string());

                // As deep as the route of a `Router`: the value, its computed, and one over
                // that, which the render reads.
                let route = Value::new(1u32);
                let route_read = route
                    .to_computed()
                    .when_connect(|| crate::DropResource::new(|| {}));

                let seen: Rc<RefCell<Vec<Resource<Rc<String>>>>> =
                    Rc::new(RefCell::new(Vec::new()));
                let page: Rc<RefCell<Option<crate::DropResource>>> = Rc::new(RefCell::new(None));
                let _router = route_read.subscribe({
                    let cache = cache.clone();
                    let seen = seen.clone();
                    let page = page.clone();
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
                assert_eq!(
                    *seen.borrow(),
                    vec![Resource::Ready(Rc::new("shown".to_string()))]
                );
                seen.borrow_mut().clear();

                transaction(|_| {
                    route.set(2);
                    cache.forget();
                });
                for _ in 0..5 {
                    tokio::task::yield_now().await;
                }

                assert_eq!(
                    *seen.borrow(),
                    Vec::<Resource<Rc<String>>>::new(),
                    "the page left reacted"
                );
                assert_eq!(calls.get(), 0, "fetched for the page left");
            })
            .await;
    }
}
