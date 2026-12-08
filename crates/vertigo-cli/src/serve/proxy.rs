//! `--proxy`: requests under a path go on to another server, websockets included.

use actix_web::{
    App, HttpRequest, HttpResponse,
    body::{BodyStream, MessageBody, SizedStream},
    dev::{Decompress, Payload, RequestHead, ServiceFactory, ServiceRequest},
    guard,
    http::header::{self, HeaderName},
    web::{self, Bytes, BytesMut},
};
use awc::ClientResponse;
use futures::StreamExt;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::serve::http_client::{http_client, http_client_without_timeout};

pub fn install_proxy<T>(app: App<T>, path: String, target: String) -> App<T>
where
    T: ServiceFactory<ServiceRequest, Config = (), Error = actix_web::Error, InitError = ()>,
{
    let websocket = {
        let path = path.clone();
        let target = target.clone();
        move |req: HttpRequest, payload: web::Payload| {
            let target_url = target_url(&path, &target, &req);
            tunnel_websocket(req, payload, target_url)
        }
    };

    app.service(
        web::scope(&path)
            .service(
                web::resource("/{tail:.*}")
                    .guard(guard::fn_guard(|ctx| is_websocket_handshake(ctx.head())))
                    .to(websocket),
            )
            .default_service(web::to({
                move |req: HttpRequest, payload: web::Payload| {
                    let path = path.clone();
                    let target = target.clone();
                    async move {
                        let method = req.method();
                        let target_url = target_url(&path, &target, &req);

                        log::info!("proxy {method} {} -> {target_url}", req.uri().path());

                        // A body goes on as it comes, so the request lasts as long as the
                        // browser takes to send it - with a big file longer than the timeout.
                        let body = body_of(req.head());
                        let client = match body {
                            Body::Empty => http_client(),
                            Body::Sized(_) | Body::Chunked => http_client_without_timeout(),
                        };
                        let mut request = client.request_from(&target_url, req.head());
                        // This server has told the browser to go on already, if it asked: awc
                        // would ask the target again, and wait for its answer.
                        request.headers_mut().remove(header::EXPECT);

                        let response = match body {
                            Body::Empty => request.send(),
                            Body::Sized(length) => {
                                request.send_body(SizedStream::new(length, payload))
                            }
                            Body::Chunked => request.send_stream(payload),
                        };

                        match response.await {
                            Ok(response) => forward_response(response),
                            Err(error) => {
                                let message =
                                    format!("Error fetching from url={target_url} error={error}");
                                HttpResponse::InternalServerError().body(message)
                            }
                        }
                    }
                }
            })),
    )
}

/// The target's response as this server's own: its status, its headers (a repeated one, like
/// `Set-Cookie`, with every value) and its body streamed through. awc has already decompressed
/// the body, so `Content-Encoding`, and the `Content-Length` of the compressed body, stay behind.
fn forward_response(response: ClientResponse<Decompress<Payload>>) -> HttpResponse {
    let compressed = response.headers().contains_key(header::CONTENT_ENCODING);
    let mut forwarded = HttpResponse::build(response.status());
    for (name, value) in response.headers() {
        let stale =
            *name == header::CONTENT_ENCODING || (compressed && *name == header::CONTENT_LENGTH);
        if !stale {
            forwarded.append_header((name.clone(), value.clone()));
        }
    }
    forwarded.streaming(response)
}

/// How the body of a request comes, which over HTTP/1.1, all this server speaks, its headers
/// tell.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Body {
    Empty,
    /// `Content-Length` bytes, which the target is told too.
    Sized(u64),
    /// `Transfer-Encoding: chunked`, of a length nobody knows up front.
    Chunked,
}

fn body_of(head: &RequestHead) -> Body {
    let chunked = head
        .headers
        .get(header::TRANSFER_ENCODING)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.to_ascii_lowercase().contains("chunked"));
    if chunked {
        return Body::Chunked;
    }

    let length = head
        .headers
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<u64>().ok());
    match length {
        None | Some(0) => Body::Empty,
        Some(length) => Body::Sized(length),
    }
}

/// Where a request under `path` goes: the rest of its path, and its query, after `target`.
fn target_url(path: &str, target: &str, req: &HttpRequest) -> String {
    let uri = req.uri();
    let current_path = uri.path();
    let tail = current_path.strip_prefix(path).unwrap_or(current_path);
    let query = uri.query().map(|q| format!("?{q}")).unwrap_or_default();
    format!("{target}{tail}{query}")
}

fn is_websocket_handshake(head: &RequestHead) -> bool {
    head.headers
        .get(header::UPGRADE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.eq_ignore_ascii_case("websocket"))
}

/// Headers the browser's handshake doesn't pass on: awc makes a handshake of its own, and `Host`
/// has to name the target, not this server. Without the extensions both ends speak plain frames,
/// which a tunnel that doesn't look into them needs.
fn is_handshake_header(name: &HeaderName) -> bool {
    [
        header::HOST,
        header::CONNECTION,
        header::UPGRADE,
        header::SEC_WEBSOCKET_KEY,
        header::SEC_WEBSOCKET_VERSION,
        header::SEC_WEBSOCKET_EXTENSIONS,
        header::CONTENT_LENGTH,
        header::TRANSFER_ENCODING,
    ]
    .contains(name)
}

/// Tunnels a websocket to `target_url`: awc makes the handshake with the target, and then the
/// bytes of the frames go through as they are, both ways - text, binary, pings, close codes.
async fn tunnel_websocket(
    req: HttpRequest,
    payload: web::Payload,
    target_url: String,
) -> HttpResponse {
    log::info!("proxy websocket {} -> {target_url}", req.uri().path());

    // The browser's side of the handshake, checked before the target is bothered.
    let mut response = match actix_http::ws::handshake(req.head()) {
        Ok(response) => response,
        Err(error) => return HttpResponse::from_error(error),
    };

    let mut request = http_client().ws(&target_url);
    for (name, value) in req.headers() {
        if !is_handshake_header(name) {
            request = request.header(name.clone(), value.clone());
        }
    }

    let (target_response, framed) = match request.connect().await {
        Ok(connected) => connected,
        Err(error) => {
            let message = format!("Error connecting websocket to url={target_url} error={error}");
            log::error!("{message}");
            return HttpResponse::BadGateway().body(message);
        }
    };

    if let Some(protocol) = target_response
        .headers()
        .get(header::SEC_WEBSOCKET_PROTOCOL)
    {
        response.insert_header((header::SEC_WEBSOCKET_PROTOCOL, protocol.clone()));
    }

    // What the target sent right after its handshake already sits in the read buffer.
    let parts = framed.into_parts();
    let early = parts.read_buf.freeze();
    let (from_target, mut to_target) = tokio::io::split(parts.io);

    actix_web::rt::spawn(async move {
        let mut payload = payload;
        while let Some(Ok(chunk)) = payload.next().await {
            if to_target.write_all(&chunk).await.is_err() {
                return;
            }
        }
        // The browser is gone, so the target gets the end of the stream as well.
        let _ = to_target.shutdown().await;
    });

    let early =
        futures::stream::iter((!early.is_empty()).then_some(Ok::<Bytes, std::io::Error>(early)));
    let rest = futures::stream::unfold(from_target, |mut from_target| async move {
        let mut chunk = BytesMut::with_capacity(16 * 1024);
        match from_target.read_buf(&mut chunk).await {
            Ok(0) | Err(_) => None,
            Ok(_) => Some((Ok(chunk.freeze()), from_target)),
        }
    });

    match response.message_body(BodyStream::new(early.chain(rest)).boxed()) {
        Ok(response) => response.into(),
        Err(error) => HttpResponse::from_error(error),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use actix_web::{
        App, HttpRequest, HttpResponse, HttpServer, dev::ServerHandle, http::header, middleware,
        web,
    };
    use awc::ws::{CloseCode, CloseReason, Frame, Message};
    use futures::{SinkExt, StreamExt};

    use super::{http_client, http_client_without_timeout, install_proxy};

    /// More than the 256 KB that actix-web reads into memory at most: f. ex. a form with a photo.
    const BIG: usize = 1024 * 1024;

    /// A backend's upload: how much of a body came, and the headers telling how it came.
    async fn body(req: HttpRequest, mut body: web::Payload) -> actix_web::Result<String> {
        let mut length = 0;
        while let Some(chunk) = body.next().await {
            length += chunk?.len();
        }
        let seen = |name: header::HeaderName| {
            req.headers()
                .get(name)
                .and_then(|value| value.to_str().ok())
                .unwrap_or("-")
                .to_string()
        };
        Ok(format!(
            "{length} bytes, content-length {}, transfer-encoding {}, expect {}",
            seen(header::CONTENT_LENGTH),
            seen(header::TRANSFER_ENCODING),
            seen(header::EXPECT),
        ))
    }

    /// A backend's websocket: says what path and query it got, then echoes text and binary
    /// messages, and answers a close with the same reason.
    async fn echo(req: HttpRequest, body: web::Payload) -> actix_web::Result<HttpResponse> {
        let (response, mut session, mut stream) = actix_ws::handle(&req, body)?;
        let uri = req.uri().to_string();

        actix_web::rt::spawn(async move {
            let _ = session.text(uri).await;
            while let Some(Ok(message)) = stream.next().await {
                match message {
                    actix_ws::Message::Text(text) => {
                        let _ = session.text(text).await;
                    }
                    actix_ws::Message::Binary(bytes) => {
                        let _ = session.binary(bytes).await;
                    }
                    actix_ws::Message::Close(reason) => {
                        let _ = session.close(reason).await;
                        return;
                    }
                    _ => {}
                }
            }
        });

        Ok(response)
    }

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    /// Serves `app` on a free port, and gives its address with a handle to stop it.
    fn serve<F, A>(app: F) -> std::io::Result<(String, ServerHandle)>
    where
        F: Fn() -> App<A> + Send + Clone + 'static,
        A: actix_web::dev::ServiceFactory<
                actix_web::dev::ServiceRequest,
                Config = (),
                Response = actix_web::dev::ServiceResponse,
                Error = actix_web::Error,
                InitError = (),
            > + 'static,
    {
        let server = HttpServer::new(app).workers(1).bind(("127.0.0.1", 0))?;
        let address = server.addrs()[0].to_string();
        let server = server.run();
        let handle = server.handle();
        actix_web::rt::spawn(server);
        Ok((address, handle))
    }

    /// The proxy at `/api` in front of a backend with a websocket at `/api/ws`.
    fn proxy_to_backend() -> std::io::Result<(String, [ServerHandle; 2])> {
        let (backend, backend_handle) = serve(|| {
            App::new()
                .route("/api/ws", web::get().to(echo))
                .route("/api/hello", web::get().to(|| async { "hi" }))
                .route("/api/body", web::post().to(body))
                .service(
                    web::resource("/api/cookies")
                        .wrap(middleware::Compress::default())
                        .get(|| async {
                            HttpResponse::Created()
                                .append_header((header::SET_COOKIE, "a=1"))
                                .append_header((header::SET_COOKIE, "b=2"))
                                .body("cookie ".repeat(1000))
                        }),
                )
        })?;
        let target = format!("http://{backend}/api");
        let (proxy, proxy_handle) =
            serve(move || install_proxy(App::new(), "/api".to_string(), target.clone()))?;
        Ok((proxy, [proxy_handle, backend_handle]))
    }

    async fn stop(servers: [ServerHandle; 2]) {
        for server in servers {
            server.stop(false).await;
        }
    }

    async fn next<S>(socket: &mut S) -> Frame
    where
        S: futures::Stream<Item = Result<Frame, awc::error::WsProtocolError>> + Unpin,
    {
        match tokio::time::timeout(Duration::from_secs(5), socket.next()).await {
            Ok(Some(Ok(frame))) => frame,
            other => panic!("expected a frame, got {other:?}"),
        }
    }

    #[actix_web::test]
    async fn a_websocket_goes_through_to_the_target() -> TestResult {
        let (proxy, servers) = proxy_to_backend()?;

        let (_, mut socket) = http_client()
            .ws(format!("http://{proxy}/api/ws?world=1"))
            .connect()
            .await?;

        assert_eq!(
            next(&mut socket).await,
            Frame::Text("/api/ws?world=1".into())
        );

        socket.send(Message::Text("hello".into())).await?;
        assert_eq!(next(&mut socket).await, Frame::Text("hello".into()));

        socket.send(Message::Binary(vec![1, 2, 255].into())).await?;
        assert_eq!(
            next(&mut socket).await,
            Frame::Binary(vec![1, 2, 255].into())
        );

        let reason = CloseReason {
            code: CloseCode::Away,
            description: Some("bye".to_string()),
        };
        socket.send(Message::Close(Some(reason.clone()))).await?;
        assert_eq!(next(&mut socket).await, Frame::Close(Some(reason)));

        stop(servers).await;
        Ok(())
    }

    #[actix_web::test]
    async fn plain_requests_still_go_through() -> TestResult {
        let (proxy, servers) = proxy_to_backend()?;

        let mut response = http_client()
            .get(format!("http://{proxy}/api/hello"))
            .send()
            .await?;

        assert_eq!(response.body().await?, "hi");

        stop(servers).await;
        Ok(())
    }

    /// Sent as curl sends one, with `Expect: 100-continue`, which this server answers itself.
    #[actix_web::test]
    async fn a_big_body_goes_through_with_its_length() -> TestResult {
        let (proxy, servers) = proxy_to_backend()?;

        let mut response = http_client()
            .post(format!("http://{proxy}/api/body"))
            .insert_header((header::EXPECT, "100-continue"))
            .send_body(vec![7u8; BIG])
            .await?;

        assert_eq!(response.status(), 200);
        assert_eq!(
            response.body().await?,
            format!("{BIG} bytes, content-length {BIG}, transfer-encoding -, expect -")
        );

        stop(servers).await;
        Ok(())
    }

    #[actix_web::test]
    async fn a_body_of_unknown_length_goes_through_in_chunks() -> TestResult {
        let (proxy, servers) = proxy_to_backend()?;

        let chunks = futures::stream::iter(
            (0..4).map(|_| Ok::<_, std::io::Error>(web::Bytes::from(vec![7u8; BIG / 4]))),
        );
        let mut response = http_client()
            .post(format!("http://{proxy}/api/body"))
            .send_stream(chunks)
            .await?;

        assert_eq!(response.status(), 200);
        assert_eq!(
            response.body().await?,
            format!("{BIG} bytes, content-length -, transfer-encoding chunked, expect -")
        );

        stop(servers).await;
        Ok(())
    }

    /// A body the browser takes longer to send than the 5 s awc gives a whole request, f. ex. a
    /// big file over a slow connection.
    #[actix_web::test]
    async fn a_slow_body_is_not_cut_off() -> TestResult {
        // Over the 8 KB awc gathers before it sends anything, the head of the request too: a
        // smaller first chunk would keep the head back, and the server would time it out
        const CHUNK: usize = 16 * 1024;

        let (proxy, servers) = proxy_to_backend()?;

        let chunks = futures::stream::unfold(0, |sent| async move {
            match sent {
                0 => {}
                1 => tokio::time::sleep(Duration::from_millis(5500)).await,
                _ => return None,
            }
            Some((
                Ok::<_, std::io::Error>(web::Bytes::from(vec![7u8; CHUNK])),
                sent + 1,
            ))
        });
        let mut response = http_client_without_timeout()
            .post(format!("http://{proxy}/api/body"))
            .send_stream(chunks)
            .await?;

        assert_eq!(response.status(), 200);
        assert_eq!(
            response.body().await?,
            format!(
                "{} bytes, content-length -, transfer-encoding chunked, expect -",
                2 * CHUNK
            )
        );

        stop(servers).await;
        Ok(())
    }

    #[actix_web::test]
    async fn a_response_keeps_its_status_and_every_header_value_but_not_the_compression()
    -> TestResult {
        let (proxy, servers) = proxy_to_backend()?;

        let mut response = http_client()
            .get(format!("http://{proxy}/api/cookies"))
            .insert_header((header::ACCEPT_ENCODING, "gzip"))
            .send()
            .await?;

        assert_eq!(response.status(), 201);
        let cookies: Vec<_> = response.headers().get_all(header::SET_COOKIE).collect();
        assert_eq!(cookies, ["a=1", "b=2"]);
        assert!(!response.headers().contains_key(header::CONTENT_ENCODING));
        assert_eq!(response.body().await?, "cookie ".repeat(1000));

        stop(servers).await;
        Ok(())
    }

    #[actix_web::test]
    async fn a_target_without_the_websocket_is_a_bad_gateway() -> TestResult {
        let (proxy, servers) = proxy_to_backend()?;

        let result = http_client()
            .ws(format!("http://{proxy}/api/nowhere"))
            .connect()
            .await;

        let Err(awc::error::WsClientError::InvalidResponseStatus(status)) = result else {
            panic!("the handshake should fail");
        };
        assert_eq!(status, 502);

        stop(servers).await;
        Ok(())
    }
}
