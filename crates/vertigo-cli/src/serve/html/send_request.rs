use actix_web::http::Method;
use serde_json::Value;
use std::collections::BTreeMap;
use vertigo::{
    JsJson,
    dev::{SsrFetchRequest, SsrFetchRequestBody, SsrFetchResponse, SsrFetchResponseContent},
};

use super::fetch_url::{FetchTarget, SSR_FETCH_HEADER};
use crate::serve::http_client::http_client;

/// `cookie` is the `Cookie` header of the browser request being rendered, if it had one.
pub async fn send_request(
    request_params: SsrFetchRequest,
    target: FetchTarget,
    cookie: Option<String>,
) -> SsrFetchResponse {
    // The files of a form are in the browser, and on the server no file is picked
    if let SsrFetchRequestBody::Form { .. } = request_params.body {
        return SsrFetchResponse::Err {
            message: "A form body (FormBody) is sent only by the browser".to_string(),
        };
    }

    send_request_inner(request_params, target, cookie).await
}

enum BodyToSend {
    None,
    String(String),
}

fn get_headers_and_body(
    mut headers: BTreeMap<String, String>,
    body: &SsrFetchRequestBody,
) -> (BTreeMap<String, String>, BodyToSend) {
    match body.clone() {
        // A form doesn't get this far, see `send_request`
        SsrFetchRequestBody::None | SsrFetchRequestBody::Form { .. } => (headers, BodyToSend::None),
        SsrFetchRequestBody::Data { data } => {
            if !headers.contains_key("content-type") {
                headers.insert(
                    "content-type".into(),
                    "application/json; charset=utf-8".into(),
                );
            }

            // As the browser sends it: `5`, not `5.0`, which a server reading an integer refuses
            let value = Value::from(data);
            let json_str = serde_json::to_string(&value)
                .inspect_err(|err| log::error!("Error serializing body: {err}"))
                .unwrap_or_default();

            (headers, BodyToSend::String(json_str))
        }
    }
}

fn clear_headers(headers: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    headers
        .iter()
        .map(|(key, value)| {
            let key = key.to_lowercase().trim().to_string();
            (key, value.to_string())
        })
        .collect::<BTreeMap<_, _>>()
}

/// The app's headers, plus the browser's cookies when the fetch goes to the server's own origin.
///
/// That is what the browser does with a same-origin `fetch`: the API sees the same session
/// during SSR as after hydration, so the rendered page matches what the browser will show.
/// Other origins never get the cookies. The browser also ignores a `Cookie` header set by
/// the app (a forbidden header name) and sends its own, so ours takes precedence.
fn request_headers(
    app_headers: &BTreeMap<String, String>,
    target: &FetchTarget,
    cookie: Option<&str>,
) -> BTreeMap<String, String> {
    let mut headers = clear_headers(app_headers);

    if let (FetchTarget::Local(_), Some(cookie)) = (target, cookie) {
        headers.insert("cookie".into(), cookie.into());
    }

    headers
}

async fn send_request_inner(
    request_params: SsrFetchRequest,
    target: FetchTarget,
    cookie: Option<String>,
) -> SsrFetchResponse {
    let client = http_client();

    let mut request = {
        let method = request_params.method.to_str().trim().to_uppercase();
        let Ok(method) = Method::from_bytes(method.as_bytes()) else {
            return SsrFetchResponse::Err {
                message: "send_request_inner - InvalidMethod".into(),
            };
        };

        client.request(method, target.url())
    };

    if let FetchTarget::Local(_) = target {
        request = request.append_header((SSR_FETCH_HEADER, "1"));
    }

    let headers = request_headers(&request_params.headers, &target, cookie.as_deref());
    let (headers, body) = get_headers_and_body(headers, &request_params.body);

    for (key, value) in headers {
        request = request.append_header((key, value));
    }

    let response = match body {
        BodyToSend::None => request.send(),
        BodyToSend::String(body) => request.send_body(body),
    };

    let mut response = match response.await {
        Ok(response) => response,
        Err(error) => {
            return SsrFetchResponse::Err {
                message: format!("Error send: {error}"),
            };
        }
    };

    let status = response.status().as_u16() as u32;

    let content_type = response
        .headers()
        .get("Content-Type")
        .cloned()
        .and_then(|v| v.to_str().ok().map(ToString::to_string));

    let buffer = match response.body().await {
        Ok(response) => response.to_vec(),
        Err(error) => {
            return SsrFetchResponse::Err {
                message: format!("data fetching error: {error}"),
            };
        }
    };

    SsrFetchResponse::Ok {
        status,
        response: decode_body(content_type.as_deref(), &buffer),
    }
}

/// Decodes a response body the same way the browser does (`decodeBody` in `fetchExec.ts`).
///
/// A body that isn't JSON falls back to text rather than failing.
fn decode_body(content_type: Option<&str>, buffer: &[u8]) -> SsrFetchResponseContent {
    let is_text_plain = content_type
        .and_then(|v| v.split(';').next())
        .is_some_and(|mime| mime.trim().eq_ignore_ascii_case("text/plain"));

    if is_text_plain {
        return SsrFetchResponseContent::Text(String::from_utf8_lossy(buffer).into());
    }

    if buffer.is_empty() {
        return SsrFetchResponseContent::Json(JsJson::Null);
    }

    match serde_json::from_slice::<Value>(buffer) {
        Ok(json) => SsrFetchResponseContent::Json(JsJson::from(json)),
        Err(_) => SsrFetchResponseContent::Text(String::from_utf8_lossy(buffer).into()),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use vertigo::{JsJson, JsJsonNumber, JsObject, dev::SsrFetchResponseContent};

    use super::decode_body;
    use super::{BodyToSend, FetchTarget, get_headers_and_body, request_headers, send_request};
    use vertigo::{
        FetchMethod,
        dev::{SsrFetchRequest, SsrFetchRequestBody, SsrFetchResponse},
    };

    const COOKIE: &str = "session=abc; theme=dark";

    fn text(content: SsrFetchResponseContent) -> String {
        match content {
            SsrFetchResponseContent::Text(text) => text,
            SsrFetchResponseContent::Json(json) => panic!("expected text, got json: {json:?}"),
        }
    }

    fn json(content: SsrFetchResponseContent) -> JsJson {
        match content {
            SsrFetchResponseContent::Json(json) => json,
            SsrFetchResponseContent::Text(text) => panic!("expected json, got text: {text:?}"),
        }
    }

    /// A server reading an integer refuses `5.0`, and the browser sends `5`.
    #[test]
    fn a_body_goes_as_the_browser_sends_it() {
        let mut object = JsObject::new();
        object.insert("id".to_string(), JsJson::Number(JsJsonNumber(5.0)));
        object.insert("note".to_string(), JsJson::Undefined);
        let body = SsrFetchRequestBody::Data {
            data: JsJson::Object(object),
        };

        let (headers, body) = get_headers_and_body(BTreeMap::new(), &body);

        let BodyToSend::String(body) = body else {
            panic!("expected a body");
        };
        assert_eq!(body, r#"{"id":5}"#);
        assert_eq!(
            headers.get("content-type").map(String::as_str),
            Some("application/json; charset=utf-8")
        );
    }

    /// Nothing is sent: the request would go to an address that nothing listens on.
    #[actix_web::test]
    async fn a_form_is_sent_only_by_the_browser() {
        let request = SsrFetchRequest {
            method: FetchMethod::POST,
            url: "http://127.0.0.1:9/upload".to_string(),
            headers: BTreeMap::new(),
            body: SsrFetchRequestBody::Form {
                parts: JsJson::List(Vec::new()),
            },
        };

        let response = send_request(
            request,
            FetchTarget::External("http://127.0.0.1:9/upload".to_string()),
            None,
        )
        .await;

        match response {
            SsrFetchResponse::Err { message } => assert!(message.contains("browser"), "{message}"),
            SsrFetchResponse::Ok { status, .. } => panic!("sent, with status {status}"),
        }
    }

    /// A number reads as `JSON.parse` reads it, and as rustc reads a literal. Without serde_json's
    /// `float_roundtrip` this one came out as `380.268`, the `f64` next to it.
    #[test]
    fn a_number_is_read_as_the_browser_reads_it() {
        assert_eq!(
            json(decode_body(Some("application/json"), b"380.26800000000003")),
            JsJson::Number(JsJsonNumber(380.268_000_000_000_03))
        );
    }

    #[test]
    fn json_body_is_parsed() {
        let mut expected = vertigo::JsObject::new();
        expected.insert("key".to_string(), JsJson::String("value".to_string()));
        assert_eq!(
            json(decode_body(Some("application/json"), br#"{"key":"value"}"#)),
            JsJson::Object(expected)
        );
        assert_eq!(json(decode_body(None, b"true")), JsJson::True);
    }

    #[test]
    fn non_json_body_without_content_type_falls_back_to_text() {
        assert_eq!(text(decode_body(None, b"OK")), "OK");
        assert_eq!(
            text(decode_body(Some("text/html"), b"<html>Bad Gateway</html>")),
            "<html>Bad Gateway</html>"
        );
    }

    #[test]
    fn text_plain_is_never_parsed_as_json() {
        assert_eq!(text(decode_body(Some("text/plain"), b"true")), "true");
        assert_eq!(
            text(decode_body(Some("text/plain; charset=utf-8"), b"123")),
            "123"
        );
        assert_eq!(text(decode_body(Some("Text/Plain;charset=utf-8"), b"")), "");
    }

    #[test]
    fn empty_body_is_null() {
        assert_eq!(json(decode_body(None, b"")), JsJson::Null);
        assert_eq!(
            json(decode_body(Some("application/json"), b"")),
            JsJson::Null
        );
    }

    fn app_headers() -> BTreeMap<String, String> {
        BTreeMap::from([("Accept".to_string(), "application/json".to_string())])
    }

    #[test]
    fn own_origin_gets_browser_cookies() {
        let target = FetchTarget::Local("http://127.0.0.1:8080/api/me".to_string());

        let headers = request_headers(&app_headers(), &target, Some(COOKIE));

        assert_eq!(headers.get("cookie").map(String::as_str), Some(COOKIE));
        assert_eq!(
            headers.get("accept").map(String::as_str),
            Some("application/json")
        );
    }

    #[test]
    fn other_origin_never_gets_them() {
        let target = FetchTarget::External("https://api.example.com/me".to_string());

        let headers = request_headers(&app_headers(), &target, Some(COOKIE));

        assert_eq!(headers.get("cookie"), None);
    }

    #[test]
    fn browser_cookies_replace_the_apps_own() {
        let target = FetchTarget::Local("http://127.0.0.1:8080/api/me".to_string());
        let mut app = app_headers();
        app.insert("Cookie".to_string(), "forged=1".to_string());

        let headers = request_headers(&app, &target, Some(COOKIE));

        assert_eq!(headers.get("cookie").map(String::as_str), Some(COOKIE));
    }

    #[test]
    fn without_cookies_app_headers_stay_as_they_were() {
        let target = FetchTarget::Local("http://127.0.0.1:8080/api/posts".to_string());

        assert_eq!(
            request_headers(&app_headers(), &target, None),
            BTreeMap::from([("accept".to_string(), "application/json".to_string())])
        );
    }
}
