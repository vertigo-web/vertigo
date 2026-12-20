use std::collections::BTreeMap;
use std::rc::Rc;
use std::time::Duration;

use crate::{
    BrowserFile, CollectionKey, Computed, Context, FetchMethod, FormBody, JsJson,
    JsJsonDeserialize, JsJsonSerialize, LazyCache, LazyListCache, UploadProgress, Value,
    dev::{SsrFetchRequest, SsrFetchRequestBody, SsrFetchResponse, SsrFetchResponseContent},
    driver_module::api::api_fetch,
    from_json, transaction,
};

/// The body of a request, see [`RequestBuilder::body`].
#[derive(Debug, Clone)]
pub enum RequestBody {
    Json(JsJson),
    /// `multipart/form-data`, see [`RequestBuilder::body_form`].
    Form(FormBody),
}

/// The body of a response, as [`RequestBuilder::lazy_cache`] and [`RequestResponse::into`] hand it
/// over: JSON, or text for anything else, f. ex. a Markdown file from
/// [`include_static!`](crate::include_static).
///
/// ```rust
/// use vertigo::{RequestBuilder, ResponseBody};
///
/// let notes = RequestBuilder::get("/notes.md").lazy_cache(|status, body| match (status, body) {
///     (200, ResponseBody::Text(text)) => Some(Ok(text)),
///     _ => None,
/// });
/// ```
#[derive(Debug, Clone)]
pub enum ResponseBody {
    /// A body that parses as JSON (an empty one is `null`).
    Json(JsJson),
    /// Any other body: one served as `text/plain`, or one that doesn't parse as JSON.
    Text(String),
}

impl ResponseBody {
    /// The value of a JSON body, or why there is none.
    pub fn into<T: JsJsonDeserialize>(self) -> Result<T, String> {
        match self {
            ResponseBody::Json(json) => from_json::<T>(json),
            ResponseBody::Text(_) => Err("Expected JSON response, got text".to_string()),
        }
    }
}

/// Builder for typed requests.
#[derive(Clone)]
pub struct RequestBuilder {
    method: FetchMethod,
    url: String,
    headers: BTreeMap<String, String>,
    bearer_auth: Computed<Option<String>>,
    body: Option<RequestBody>,
    ttl: Option<Duration>,
    /// What hears the progress of the upload, as the browser tells it - decoded there, so that
    /// an app not asking for it doesn't carry the code decoding it.
    upload_progress: Option<Rc<dyn Fn(JsJson)>>,
    idle_timeout: Option<Duration>,
}

impl RequestBuilder {
    pub fn new(method: FetchMethod, url: impl Into<String>) -> Self {
        let init_bearer = Value::<Option<String>>::new(None);

        Self {
            method,
            url: url.into(),
            headers: BTreeMap::new(),
            bearer_auth: init_bearer.to_computed(),
            body: None,
            ttl: None,
            upload_progress: None,
            idle_timeout: None,
        }
    }

    #[must_use]
    pub fn get(url: impl Into<String>) -> Self {
        Self::new(FetchMethod::GET, url)
    }

    #[must_use]
    pub fn post(url: impl Into<String>) -> Self {
        Self::new(FetchMethod::POST, url)
    }

    #[must_use]
    pub fn put(url: impl Into<String>) -> Self {
        Self::new(FetchMethod::PUT, url)
    }

    #[must_use]
    pub fn patch(url: impl Into<String>) -> Self {
        Self::new(FetchMethod::PATCH, url)
    }

    #[must_use]
    pub fn delete(url: impl Into<String>) -> Self {
        Self::new(FetchMethod::DELETE, url)
    }

    #[must_use]
    pub fn body(mut self, body: RequestBody) -> Self {
        self.body = Some(body);
        self
    }

    pub fn get_bearer_auth(&self) -> Computed<Option<String>> {
        self.bearer_auth.clone()
    }

    /// The token to send in the `Authorization` header, as `Bearer ...` - with `None` the request
    /// goes without it. A [`Computed`] for one that comes later, f. ex. with the login, or changes.
    ///
    /// A [`LazyCache`] or a [`LazyListCache`] keeps what it fetched for that token only. With
    /// another one - also one refreshed for the same user - it has nothing until it asks with the
    /// new token: one on the page is loading again and asks, and one that isn't does so when it's
    /// read. An answer still on its way then is dropped, and the request goes again - five times
    /// at most, as a token changing more often than the server answers would have it go forever.
    /// Then the cache has an error.
    ///
    /// ```rust
    /// use vertigo::{RequestBuilder, Value};
    ///
    /// let token = Value::new(None::<String>);
    ///
    /// let orders = RequestBuilder::get("/api/orders")
    ///     .bearer_auth(token.to_computed())
    ///     .lazy_cache(|status, body| (status == 200).then(|| body.into::<Vec<String>>()));
    ///
    /// // The user logs in: what the server refused a guest is asked for again
    /// token.set(Some("abc".to_string()));
    /// ```
    #[must_use]
    pub fn bearer_auth(mut self, token: impl Into<Computed<Option<String>>>) -> Self {
        self.bearer_auth = token.into();
        self
    }

    #[must_use]
    pub fn set_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        let name: String = name.into();
        let value: String = value.into();
        self.headers.insert(name, value);
        self
    }

    #[must_use]
    pub fn body_json(self, body: impl JsJsonSerialize) -> Self {
        let body = body.to_json();
        self.body(RequestBody::Json(body))
    }

    /// A `multipart/form-data` body, with files picked in the browser or slices of them, see
    /// [`FormBody`].
    #[must_use]
    pub fn body_form(self, body: FormBody) -> Self {
        self.body(RequestBody::Form(body))
    }

    /// `progress` hears how much of the body the browser has sent, while it sends it - f. ex.
    /// for a bar going on while a big file goes up. Only in the browser, and only for a request
    /// sent with [`Self::call`]: [`Self::lazy_cache`] and [`Self::lazy_list_cache`] don't tell
    /// it. A request to another origin which tells its progress, the browser checks with the
    /// server first (a CORS preflight), whatever its body.
    ///
    /// ```rust
    /// use vertigo::{BrowserFile, FormBody, RequestBuilder, Value};
    ///
    /// fn upload(file: &BrowserFile, percent: Value<u64>) -> RequestBuilder {
    ///     RequestBuilder::post("/upload")
    ///         .body_form(FormBody::new().file("file", file))
    ///         .on_upload_progress(move |progress| {
    ///             percent.set(100 * progress.sent / progress.total.max(1));
    ///         })
    /// }
    /// ```
    #[must_use]
    pub fn on_upload_progress(mut self, progress: impl Fn(UploadProgress) + 'static) -> Self {
        self.upload_progress = Some(Rc::new(move |value| {
            match from_json::<UploadProgress>(value) {
                Ok(sent) => progress(sent),
                Err(err) => log::error!("upload progress -> decode error = {err}"),
            }
        }));
        self
    }

    /// Gives the request up when nothing moves in it for `timeout`: no byte of its body goes up,
    /// and no byte of the answer comes - the wait for the answer, once the body has gone,
    /// included. It then ends as one cut off on its way, with no status
    /// ([`RequestResponse::status`] is `None`), and its connection is closed.
    ///
    /// The browser alone doesn't give up a request whose connection stopped carrying anything,
    /// f. ex. when the Wi-Fi went silent, and may wait for its answer for many minutes. A long
    /// upload in particular may say so with a timeout counted from its last step, not from its
    /// start. Only in the browser, and only for a request sent with [`Self::call`]. Like
    /// [`Self::on_upload_progress`], it makes the browser check a request to another origin with
    /// the server first (a CORS preflight).
    ///
    /// ```rust
    /// use std::time::Duration;
    /// use vertigo::{BrowserFile, FormBody, RequestBuilder};
    ///
    /// async fn upload(file: &BrowserFile) -> Option<u32> {
    ///     RequestBuilder::post("/upload")
    ///         .body_form(FormBody::new().file("file", file))
    ///         .idle_timeout(Duration::from_secs(30))
    ///         .call()
    ///         .await
    ///         // `None`: cut off, or nothing moved for 30 seconds
    ///         .status()
    /// }
    /// ```
    #[must_use]
    pub fn idle_timeout(mut self, timeout: Duration) -> Self {
        self.idle_timeout = Some(timeout);
        self
    }

    #[must_use]
    pub fn headers(mut self, headers: BTreeMap<String, String>) -> Self {
        self.headers = headers;
        self
    }

    #[must_use]
    pub fn ttl_seconds(mut self, seconds: u64) -> Self {
        self.ttl = Some(Duration::from_secs(seconds));
        self
    }

    #[must_use]
    pub fn ttl_minutes(mut self, minutes: u64) -> Self {
        self.ttl = Some(Duration::from_secs(minutes * 60));
        self
    }

    #[must_use]
    pub fn ttl_hours(mut self, hours: u64) -> Self {
        self.ttl = Some(Duration::from_secs(hours * 60 * 60));
        self
    }

    #[must_use]
    pub fn ttl_days(mut self, days: u64) -> Self {
        self.ttl = Some(Duration::from_secs(days * 24 * 60 * 60));
        self
    }

    #[must_use]
    pub fn get_ttl(&self) -> Option<Duration> {
        self.ttl
    }

    pub fn to_request(self, token: Option<String>) -> SsrFetchRequest {
        self.into_request_and_files(token).0
    }

    /// [`Self::to_request`], and the files of a form, which the browser keeps until the request
    /// is sent.
    fn into_request_and_files(self, token: Option<String>) -> (SsrFetchRequest, Vec<BrowserFile>) {
        let mut headers = self.headers;
        let mut files = Vec::new();

        let body = match self.body {
            None => SsrFetchRequestBody::None,
            Some(RequestBody::Json(data)) => {
                if !headers.contains_key("Content-Type") {
                    headers.insert(
                        "Content-Type".into(),
                        "application/json;charset=UTF-8".into(),
                    );
                }
                SsrFetchRequestBody::Data { data }
            }
            // The browser gives the form its `Content-Type`, with the boundary of the parts
            Some(RequestBody::Form(form)) => {
                let (parts, form_files) = form.into_parts();
                files = form_files;
                SsrFetchRequestBody::Form { parts }
            }
        };

        if let Some(token) = token {
            headers.insert("Authorization".into(), format!("Bearer {token}"));
        }

        let request = SsrFetchRequest {
            method: self.method,
            url: self.url,
            headers,
            body,
        };
        (request, files)
    }

    pub fn to_request_context(self, context: &Context) -> SsrFetchRequest {
        let token = self.bearer_auth.get(context);

        self.to_request(token)
    }

    pub async fn call(self) -> RequestResponse {
        let token = transaction(|context| self.get_bearer_auth().get(context));
        let progress = self.upload_progress.clone();
        let idle_timeout = self
            .idle_timeout
            .map(|timeout| u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX));
        let (request, _files) = self.into_request_and_files(token);

        let result = api_fetch()
            .fetch_with_progress(request.clone(), progress, idle_timeout)
            .await;

        RequestResponse::new(request, result)
    }

    /// Create a `LazyCache` that deserializes `T` from the given URL.
    #[must_use]
    pub fn lazy_cache<T: PartialEq>(
        self,
        map_response: impl Fn(u32, ResponseBody) -> Option<Result<T, String>> + 'static,
    ) -> LazyCache<T> {
        LazyCache::new(self, map_response)
    }

    /// Create a `LazyListCache` that deserializes `Vec<T::Value>` from the given URL.
    #[must_use]
    pub fn lazy_list_cache<T: CollectionKey + PartialEq>(
        self,
        map_response: impl Fn(u32, ResponseBody) -> Option<Result<Vec<T::Value>, String>> + 'static,
    ) -> LazyListCache<T> {
        LazyListCache::new(self, map_response)
    }
}

/// The status and the body of a response, or why there is none.
#[inline(never)]
fn response_body(response: SsrFetchResponse) -> Result<(u32, ResponseBody), String> {
    match response {
        SsrFetchResponse::Ok {
            status,
            response: SsrFetchResponseContent::Json(json),
        } => Ok((status, ResponseBody::Json(json))),
        SsrFetchResponse::Ok {
            status,
            response: SsrFetchResponseContent::Text(text),
        } => Ok((status, ResponseBody::Text(text))),
        SsrFetchResponse::Err { message } => Err(message),
    }
}

#[inline(never)]
fn unhandled_status(status: u32) -> String {
    format!("Unhandled response code {status}")
}

#[inline(never)]
fn log_failure(request: &SsrFetchRequest, err: &str) {
    log::error!(
        "Error fetching {} {}: {}",
        request.method.to_str(),
        request.url,
        err
    );
}

/// Result from request made using [RequestBuilder].
#[derive(Debug)]
pub struct RequestResponse {
    request: SsrFetchRequest,
    response: SsrFetchResponse,
}

impl RequestResponse {
    pub fn new(request: SsrFetchRequest, response: SsrFetchResponse) -> RequestResponse {
        RequestResponse { request, response }
    }

    pub fn status(&self) -> Option<u32> {
        if let SsrFetchResponse::Ok {
            status,
            response: _,
        } = &self.response
        {
            return Some(*status);
        }

        None
    }

    pub fn into<T>(
        self,
        convert: impl Fn(u32, ResponseBody) -> Option<Result<T, String>>,
    ) -> Result<T, String> {
        // Only `convert` depends on `T`. The messages and the log are the same for every type
        // read, so they're in functions of their own instead of in a copy for each.
        let result = match response_body(self.response) {
            Ok((status, body)) => match convert(status, body) {
                Some(result) => result,
                None => Err(unhandled_status(status)),
            },
            Err(message) => Err(message),
        };

        if let Err(err) = &result {
            log_failure(&self.request, err);
        }

        result
    }

    pub fn into_data<T: JsJsonDeserialize>(self) -> Result<T, String> {
        self.into(|_, response_body| Some(response_body.into::<T>()))
    }

    pub fn into_error_message<T>(self) -> Result<T, String> {
        let body = match self.response {
            SsrFetchResponse::Ok { status, response } => {
                format!("API error {status}: {response:#?}")
            }
            SsrFetchResponse::Err { message } => format!("Network error: {message}"),
        };

        Err(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn response(content: SsrFetchResponseContent) -> RequestResponse {
        let request = RequestBuilder::get("https://test.com/notes.md").to_request(None);
        RequestResponse::new(
            request,
            SsrFetchResponse::Ok {
                status: 200,
                response: content,
            },
        )
    }

    fn text(body: ResponseBody) -> Option<Result<String, String>> {
        match body {
            ResponseBody::Text(text) => Some(Ok(text)),
            ResponseBody::Json(_) => None,
        }
    }

    #[test]
    fn a_response_that_isnt_json_is_handed_over_as_text() {
        let notes = response(SsrFetchResponseContent::Text("# Notes".to_string()));
        assert_eq!(notes.into(|_, body| text(body)), Ok("# Notes".to_string()));
    }

    #[test]
    fn a_json_response_is_handed_over_as_json() {
        let notes = response(SsrFetchResponseContent::Json(JsJson::String(
            "notes".to_string(),
        )));
        assert_eq!(notes.into_data::<String>(), Ok("notes".to_string()));
    }

    #[test]
    fn the_data_of_a_text_response_is_an_error() {
        let notes = response(SsrFetchResponseContent::Text("# Notes".to_string()));
        assert_eq!(
            notes.into_data::<String>(),
            Err("Expected JSON response, got text".to_string())
        );
    }
}
