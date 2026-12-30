<!-- markdownlint-configure-file { "no-duplicate-heading": { "siblings_only": true } } -->

<!-- markdownlint-disable-next-line first-line-h1 -->
## Unreleased

### Added

* vertigo-cli: `vertigo new` makes the project also in a directory that has files already, f. ex.
  a repository just cloned, and `vertigo new .` in the current one. It overwrites none of them: if
  one is in the way, it writes nothing and names it. A `.gitignore` gets the lines it lacks. [#595]
* `MountConfig::save_compiled_wasm` saves the app's wasm compiled for SSR in a file, and a server
  with `MountConfigBuilder::compiled_wasm` loads it from there instead of compiling it. Compiled in
  a process of its own, the memory the compiler takes doesn't stay with the server.
  `ServeOptsInner` has a new field for it, `compiled_wasm`.

### Performance

* vertigo-cli: 3-8% less wasm to download: `wasm-opt` no longer puts a function with a single caller
  into that caller, which compresses worse.
* `dom!`, `include_static!` and enums with `AutoJsJson` generate less code: 2% less wasm to download
  in the demo, 3.5% in an app with hundreds of elements and variants.

### Fixed

* **Security:** in the server's page, a `</style>` in a value in `css!`, or in the text of a
  `<style>`, ended the element. What followed it became a part of the page, so a visitor's value
  could add a script. The same went for a `</script>` in the text of a `<script>`, f. ex. in JSON.
* A value in `css!` with a bracket, a quote or a comment that has no pair harmed more than its own
  element. After one like `red }` the app panicked, so the server answered 500, and one like
  `rgb(1, 2` took all the styles after it on the page along. Its declaration is left out now, or the
  rest of its `css!` if it leaves something open, and the log has an error.
* A block right after another one in a value in `css!` or in `Css::str`, with no semicolon between
  them, f. ex. `:hover { ... } :focus { ... }`, was applied to the whole page. It is left out now,
  and the log has an error.
* The server didn't escape the text of a `<style>` or a `<script>` in an `<svg>`, where the browser
  reads it as any other text: `&copy` in it became `©`, and a tag, f. ex. in a comment, an element.
* vertigo-cli: `just` alone in a project made from the fullstack template removed everything built.
  It lists the recipes, each with a description now. [#595]
* vertigo-cli: `vertigo new my_app/`, with the slash a shell adds when it completes a directory's
  name, named the package `my_app/`, which cargo refuses.
* In the browser, `<a>`, `<title>`, `<style>` and `<script>` in an `<svg>` became the ones of HTML,
  so f. ex. a link there wasn't shown, even one the server had sent. An element now belongs to SVG
  when its parent does, as in the server's page, and needs no `svg:` before its name. [#539]
* MathML became plain text in the browser, even a formula the server had sent.
* A click on an `<svg:a>` created in the browser loaded the page anew.
* Two builds of one workspace at the same time, f. ex. of a site and of its admin panel, lost their
  `include_static!` files and tailwind classes or got each other's, mostly without an error. Each
  build collects its own now. It takes both vertigo and vertigo-cli from this version.
* A build started in a subdirectory of the workspace with a relative `--target-dir` lost its
  `include_static!` files.
* A build failed now and then with tailwind classes run together, f. ex. `flexp-4`, as "not found in
  the generated CSS", when two crates with classes were compiled at the same time.
* vertigo-cli: `vertigo watch` ran a build for each file saved during a build, one after another,
  and the page could show the failure of an outdated one. It runs only one more, with the last
  changes.
* vertigo-cli: `vertigo watch --port-watch` told the page another port, but the server stayed on
  5555, so the page didn't reload and a second app couldn't be watched at the same time.
* vertigo-cli: `vertigo watch --help` listed `--precompress` twice, the second time as the option of
  `vertigo build`, which doesn't work there. Only the server's is left.

### Internals

* `vertigo` requires `vertigo-macro` in exactly its own version, as the code from the macros calls
  functions of the `vertigo` they came with.

[#539]: https://github.com/vertigo-web/vertigo/issues/539
[#595]: https://github.com/vertigo-web/vertigo/issues/595

## 0.15.3 - 2026-12-28

### Added

* `hook_parent_message` on elements: the messages the page holding the app in a frame sends to it
  with `postMessage`, as a `MessageEvent`, also the ones from before the app started.

### Changed

* vertigo-cli needs wasmtime 52.0.1 (RUSTSEC-2026-0691, -0692, -0693), actix-web 4.25, awc 3.12
  and actix-http 3.24 (GHSA-5278-v7c3-446q, GHSA-89wv-w357-6wpv).

### Fixed

* With more than one frame on a page, `on_message` got the messages from before the app started
  frame by frame, not in the order they were sent.
* A `LazyCache` whose `bearer_auth` token changed while its request was on its way kept the answer
  to the old one, f. ex. a 401 from before the login. It asks again, five times at most.
* A `LazyCache` could give a page or a `transaction` what it had fetched with the previous token.
* A value given to a `LazyCache` with `optimistically_set` in the event that set a new token,
  f. ex. on login, was dropped.
* A `LazyListCache` with `bearer_auth` kept a 401, or the rows of the previous user, when the token
  changed. It asks again, also with a token refreshed for the same user.
* Leaving a page and forgetting its `LazyListCache` in one transaction, the address first, fetched
  the list again.
* A `WsCollection` whose `AuthTokenProvider` gave no token yet stayed loading until a reconnect.
  The provider is asked again after each transaction, so it should only read the token.
* A `WsCollection` dropped in the event it was made in stayed subscribed on the server.
* A callback of `WsSocket::subscribe` that dropped its own subscription, f. ex. by closing the page
  of a `WsCollection`, was freed while it still ran.
* A `WsSocket` subscribed on a new connection in a random order, not the one the subscriptions were
  made in.
* `LazyListCache::force_update(false)` showed the list as loading. It keeps the rows until the
  answer comes.
* What read an item with `LazyListCache::get_by_key` didn't hear of it being added or removed,
  f. ex. by `fetch_item` or `remove_item`.
* `force_update` of a `LazyCache` or a `LazyListCache` did nothing while an earlier request was on
  its way. It sends one more after the answer to that.
* The answer to a request of a `LazyListCache` took back a row the app had saved, deleted or
  fetched with `fetch_item` since the request was sent.
* The answer to an older request replaced the one to `LazyCache::refresh` when it came later.
* `forget` of a `LazyCache` or a `LazyListCache` kept the answer already on its way, f. ex. still
  with a row just deleted. It drops it, so to poll, use `force_update(false)`.
* `LazyListCache::rollback` of an edit removed the whole row, though `fetch_item` had brought it.
* A `Router` didn't hear of an address set while nothing read its route, f. ex. in a menu next to
  the login form, so the app went on with the page from before.
* Leaving a page with a `Router` of its own, by a link or Back, logged the error
  `callback id not found`.
* A test on the host with a `Router` in a `#[store]` and something subscribed to its route aborted
  all the tests as it ended.
* A row moved in a list, f. ex. one sorted by the field typed into, lost the focus, its scroll
  position and animations. Recent Chrome and Firefox keep them, Safari not yet (see `render_list`).

### Internals

* The JS bundle is built with rollup 5.

## 0.15.2 - 2026-12-10

### Added

* vertigo-testing: `Server::start_with` serves a build together with endpoints of the suite's own.
* `DomElementRef::files`: the files picked into a file input, as `BrowserFile` handles whose
  content stays in the browser.
* `FormBody` and `RequestBuilder::body_form`: a `multipart/form-data` body of text fields and
  files, whole or in slices (`FormBody::file_slice`), put together by the browser.
* `RequestBuilder::on_upload_progress`: how much of the body the browser has sent, as
  `UploadProgress`.
* `RequestBuilder::idle_timeout`: gives a request up when no byte goes up or comes back for so long.
* The demo has the tab "Upload", sending a file in slices to its server.
* `DomElement::script_only` and `no_script_only`: an element shown only with the app running, and
  its stand-in shown only without JavaScript.
* With the feature `serde_json`: `From<serde_json::Value> for JsJson` and back, as the browser
  parses and sends JSON.
* `KeyboardEvent::is_composing`: a key of an input method, f. ex. Enter confirming a word written in
  Japanese.

### Changed

* `RequestBody` has the variant `Form`, so a `match` over it needs an arm for it.
* `KeyboardEvent` has the field `is_composing`, so a struct literal of it needs it, or
  `..KeyboardEvent::default()`.
* vertigo-cli, vertigo-testing and the feature `serde_json` need serde_json 1.0.157
  (RUSTSEC-2026-0649, -0650, -0659).

### Fixed

* vertigo-cli: `--proxy` answered a request whose body was over 256 KB, f. ex. a form with a photo,
  with `413`. It streams the body through, with no time limit.
* vertigo-cli: a JSON body the app sent during SSR had its whole numbers as `5.0` and its
  `undefined` fields as `null`.
* vertigo-cli: a number of 17 digits in a JSON response fetched during SSR could reach the app as
  the `f64` next to it, not as `JSON.parse` reads it.
* docs.rs left out what vertigo's features add, f. ex. the `JsJson` of `chrono` and `rust_decimal`.
* What a visitor typed into an input or clicked on a checkbox before the app started was lost when
  the app set its `value` or `checked` again to what the server had rendered.

## 0.15.1 - 2026-12-06

### Added

* `hook_scroll` on elements: where the page is scrolled to, as a `ScrollEvent`, also right after
  the hook starts.
* `Driver::load_image`: loads an image as `preload_image` does and tells, as `ImageLoad`, when it
  is in or failed.
* `ResponseBody::Text`: a response that isn't JSON reaches the callback of `lazy_cache` and
  `RequestResponse::into` as its text, where it was an error.
* vertigo-cli: a warning in the log, once for each cookie, when the app reads during SSR a cookie
  the request has but `MountConfigBuilder::ssr_cookie` or `--ssr-cookie` doesn't name.

### Changed

* The callback of `RequestBuilder::lazy_cache`, `lazy_list_cache` and `RequestResponse::into`
  gets the body as `ResponseBody`, not `RequestBody`, and so does `FetchResult`.
* vertigo-cli and the fullstack template build actix-web and awc without `cookies` (cookie 0.16,
  RUSTSEC-2026-0594). An app using `actix_web::cookie` turns it on in its own actix-web.
* vertigo-cli: SSR fetches and the proxy use rustls's `aws-lc-rs` provider, with post-quantum key
  exchange, in place of the deprecated `ring`. It builds the AWS-LC library, in C.

### Fixed

* A task started with `spawn` ran a second or more late in a background tab.
* In a background tab a `LazyCache` kept its old response a second or more after its
  `bearer_auth` token changed.
* The driver kept every cleared timer in memory until the page was closed.
* A WebGL or WebGPU texture fetched an image of the page's own origin again, where the one
  loaded for canvases or with `Driver::preload_image` was at hand.
* An image loaded beforehand and then put in a texture stayed in memory till the page was left.
* A request the SSR got no response to, f. ex. a timeout, went into the page's fetch cache, so the
  browser showed the error till the page was reloaded.
* vertigo-cli: a page whose SSR ran out of time went as `200`, which a cache could keep. It goes as
  `503` with `Retry-After` and `Cache-Control: no-store`.
* A nested rule set of `css!` with a character outside ASCII, f. ex. `content: '✓'`, lost its end
  or panicked.
* vertigo-testing: with `E2E_HEADLESS=0` on a scaled-up screen the page was smaller than headless
  and cut off. Chrome gets `--force-device-scale-factor=1`.

### Internals

* The benchmark suites run on vertigo-testing's thirtyfour, and fantoccini is gone.
* The JS bundle is built without rollup-plugin-sourcemaps, unmaintained and vulnerable through
  decode-uri-component. It changed nothing in the bundle.

## 0.15.0 - 2026-11-28

Apps draw with WebGL 2 and WebGPU and play sound from Rust, and get what a game needs of the
browser: keys let go and repeated, the pointer locked, the whole screen. The browser makes
pictures smaller with no decoders in the wasm, and `wasm_run.js` is a bootstrap of 0.6 KB, with
the rest of vertigo's JavaScript coming once the page has loaded.

The [0.15.0 release notes][notes-0150] carry the migration steps, the reasoning behind the
breaking changes and an example of each new feature.

### Breaking

* An app needs vertigo-cli 0.15 to be built and served: an older `vertigo build` leaves out the
  chunks `wasm_run.js` imports, and an older server's SSR lacks an import the wasm needs.
* `KeyDownEvent` is `KeyboardEvent`, the old name kept as an alias, with a new field `repeat`: a
  struct literal of it needs `repeat` or `..Default::default()`.

### Added

* `webgl::WebGl`: WebGL 2 on a `<canvas>` from Rust - buffers, programs, textures (also from
  URLs), instanced drawing - with handles that let go of their objects when dropped.
* `webgpu::WebGpu`: WebGPU on a `<canvas>` from Rust, shaped as wgpu - render and compute
  pipelines, bind groups, textures (also from URLs), multisampling, reads back from the GPU.
* `WebGl` and `WebGpu` tell the canvas's size (`on_resize`), a lost context given back
  (`on_restore`) and none to be had (`on_unavailable`), and draw on fewer pixels (`bitmap_scale`).
* `Driver::on_requested_frame`: a callback run once in the next frame, however often its
  `FrameRequest` asked for it.
* `audio`: `Sound` for short sounds played over each other, `Music` streamed, the volume of all of
  it (`set_volume`, `set_muted`), and whether the browser lets the page make sound (`allowed`).
* `image::resize`: a picture scaled down and encoded by the browser, with no decoders in the wasm.
* `on_key_up` and `hook_key_up`, and `KeyboardEvent::repeat`: a press repeated by a key held down.
* `hook_window_focus` and `hook_visibility` on elements: the window got or lost the focus, and the
  page was shown or hidden.
* Pointer lock: `DomElementRef::request_pointer_lock`, `Driver::exit_pointer_lock` and
  `hook_pointer_lock`, with `PointerEvent::movement_x` and `movement_y`.
* Fullscreen: `DomElementRef::request_fullscreen`, `Driver::exit_fullscreen` and `hook_fullscreen`.
* `hook_pointer_down_outside` on elements: a press anywhere on the page but on the element, f. ex.
  to close a popup.
* `on_focus_in` and `on_focus_out` on elements: the focus came into the element or one inside it,
  or left.
* `Driver::remember_focus`: gives the focus back to the element that has it now when the returned
  `DropResource` drops, f. ex. to the button that opened a dialog.
* `Driver::local_storage_get`, `local_storage_set` and `local_storage_remove`: the browser's
  `localStorage`.
* vertigo-testing: `Ctx::preserve_drawing_buffers`: WebGL contexts keep what was drawn, for a test
  to read it back.

### Changed

* `wasm_run.js` is a bootstrap of 0.6 KB with brotli. The runtime comes with the wasm once the
  page has loaded, and the code of canvases, WebGL, WebGPU, sound and pictures when first used.
* vertigo-cli, vertigo-testing and the fullstack template build actix-web without `http2`, so the
  server speaks HTTP/1.1 only (h2 0.3, RUSTSEC-2026-0258).

### Performance

* An app's wasm has no code of sound, websockets and `js!` when it uses none of them: 5.4 KB less
  (1.4 KB with brotli).
* A frame of `Driver::on_animation_frame` drawing little takes about 40% less script time (80 µs
  on a desktop).
* `draw` on a canvas computes nothing during SSR.

### Fixed

* rust-analyzer showed an error on every `js!`.
* rust-analyzer showed `File does not exist` on every `include_static!`.
* vertigo-cli: A file missing from the build got the app's page instead of a 404, which a cache on
  the way could keep under the file's name.
* vertigo-cli: `vertigo build` left the paths of the machine it ran on, f. ex. its home directory,
  in a release's wasm. They are mapped out with `--remap-path-prefix`.
* vertigo-testing: A test failed with `timed out waiting for the app to start` when the wasm took
  over 10 s to load. `Ctx::open`, `reload` and `wait_booted` wait up to the new `BOOT_WAIT` (30 s).

### Internals

* The tools bundling `wasm_run.js` (rollup's plugins, typescript, tslib, terser) are pinned in
  `package.json`, so every machine builds the same bytes.
* Benchmarks of animation frames and cold page loads (`just frame-bench`, `just load-bench`),
  compared between commits like the other suites.

[notes-0150]: https://github.com/vertigo-web/vertigo/blob/master/docs/releases/0.15.0.md

## 0.14.5 - 2026-11-21

### Added

* `Drawing::draw_image`: a part of an image drawn into a rectangle of the drawing, with a new
  `Rect`. The browser loads each image once.
* `Driver::preload_image`: loads an image in the background for drawings to come.
* `Drawing::fill_pattern` and `stroke_pattern`: an image repeated, lying on the drawing.
* `Drawing::fill_linear_gradient` and `stroke_linear_gradient`, with color stops.
* `Drawing::fill_radial_gradient` and `fill_conic_gradient`, and their `stroke_` ones.
* `Drawing::append`: draws another drawing after this one and leaves the styles as they were.
* `Drawing::fill_path`, `stroke_path` and `clip`, with a new `Path2D` (lines, curves, arcs, SVG
  path data) and `FillRule`.
* `Drawing::save`, `restore`, `translate`, `rotate`, `scale`, `transform` and `reset_transform`.
* Text: `Drawing::font`, `font_px`, `text_align`, `text_baseline`, `fill_text` and `stroke_text`.
* `Drawing::line_dash`, `line_dash_px`, `miter_limit`, `stroke_rect` and `clear_rect`.
* `Drawing::composite`, `shadow`, `filter` and `image_smoothing`.
* `Drawing::draw_pixels`: pixels worked out in Rust, f. ex. a heat map, drawn into a rectangle.
* `ClickEvent::position`: where the pointer clicked, as a new `ClickPosition` (CSS pixels from the
  corner of the element with the `on_click`, and its size). `None` for a click from the keyboard.
* `guides::for_agents`: rules for a coding agent writing an app with vertigo.
* README: what is different coming from Leptos, Yew or Dioxus, and how vertigo helps coding
  agents.
* vertigo-cli: `vertigo build` saves its text files compressed with brotli (`name.ext.br`), which
  `serve --precompress` takes instead of compressing them at start. `--precompress false` skips it.
* vertigo-cli: `is_ssr_fetch`: whether a request is the app's fetch during SSR, for a page handler
  of your own.
* vertigo-cli: `vertigo new` puts an `AGENTS.md` and a `CLAUDE.md` in the new project.
  `--no-agent-files` leaves them out.

### Changed

* `dev::command::DriverDomCommand::CanvasDraw` carries the drawing as an `Arc<Vec<u8>>`, shared
  with the `Drawing` instead of copied.
* `Drawing` is `Send` and `Sync`.
* `ViewBox::new` is a `const fn`.
* vertigo-cli: A build file named by its content (`name.HASH.ext`) is served with
  `Cache-Control: public, max-age=31536000, immutable`.
* vertigo-cli: No longer depends on OpenSSL: `--proxy` doesn't go through `actix-proxy` any more.

### Fixed

* The docs of `Drawing::fill_style` promised gradient keywords, which a canvas doesn't take.
* A `ViewBox` without a width and a height above zero, or with a NaN or an infinity, drew the
  drawing anyway instead of nothing.
* vertigo-cli: `--proxy` passed on only the last value of a repeated response header, f. ex.
  `Set-Cookie`.
* vertigo-cli: The fullstack template (`vertigo new -t fullstack`) didn't set `ssr_fetch_base`, so
  the app's fetches of relative URLs failed during SSR.

## 0.14.4 - 2026-11-16

### Breaking

* `AttrGroupValue` lost its per-event variants (`OnClick`, `Draw`, `HookKeyDown`, …): an event
  handler in an `AttrGroup` is `AttrGroupValue::Binding`, made by `AttrGroupValue::on_click` etc.

### Added

* `on_focus` on elements, the pair of `on_blur`.
* `hook_pointer_move`, `hook_pointer_up` and `hook_pointer_cancel` on elements: the pointer events
  of the whole page, with the position from the element with the hook.
* `PointerEvent::release_pointer`: the pointer's events go again to the element under it.
* `on_resize` on elements, with a `ResizeEvent`: the element's drawn size.
* `Drawing::fill_polygon` and `Drawing::stroke_polygon`.
* `Driver::next_paint`: ends once the browser has drawn the page.
* vertigo-cli: `MountConfigBuilder::ssr_fetch_cookie` and `--ssr-fetch-cookie`: only the named
  cookies go out with the SSR fetches to the server's own origin (default: all).

### Performance

* An app spreading an `AttrGroup` carries the code of only the events it uses: about 4 kB less
  gzipped wasm with a few events.

### Fixed

* A file input with `on_change_file` was emptied once its files were read.
* `AutoJsJson` read an integer out of the type's range or with a fraction without an error.
* `AutoJsJson`'s error for a number of the wrong type said `number($name)` instead of the type.
* `AutoJsJson` didn't read a `Vec<u8>` field from a JSON list of numbers, f. ex. from an API.
* The browser sent a `Vec<u8>` in a fetch body, a websocket text message or a JSON cookie as an
  object keyed by index instead of a list of numbers.
* `on_message` got bytes (`Uint8Array`) from a frame as an object keyed by index instead of a list
  of numbers.
* vertigo-testing: On Linux `ChromeConfig::lang` didn't decide `Accept-Language` and
  `navigator.languages`.
* On nightly, a macro error came with follow-up errors from the code the macro made anyway.
* A `LazyCache` or `LazyListCache` with `bearer_auth` didn't pick up its SSR response: hydration
  dropped the part of the page made from it, and it fetched again.
* A `LazyCache` read in the transaction that had just set it gave the value from before.
* Navigation to a fragment inside a closed `<details>` or a `hidden="until-found"` element didn't
  reveal it, so nothing scrolled.
* Hydration closed a `<details>` the browser had opened.
* vertigo-cli: The bearer token of an SSR fetch was in the page source (`data-fetch-cache`).
* vertigo-cli: Pages rendered with someone's credentials, cookies or languages lacked
  `Cache-Control: private, no-store` or `Vary`, so a shared cache could serve them to others.

### Internals

* The macros report errors and warnings without proc-macro-error (unmaintained,
  RUSTSEC-2024-0370), so an app no longer builds syn 1.

## 0.14.3 - 2026-11-06

### Added

* `on_scroll` on elements, with a `ScrollEvent`: where the content is scrolled to and how big it
  and its visible part are.
* `#[store(all = name)]`: for a store with arguments, a function `name` giving all its values.
* `WsQuery::ge` and `WsQuery::le`: inclusive range filters (`>=`, `<=`).
* `Driver::history_push`: goes to an address with a new entry in the browser's history.
* vertigo-cli: `serve::vary_accept_encoding`, a middleware that adds `Vary: accept-encoding` to
  what a back-end's own `Compress` sends uncompressed.
* vertigo-cli: `MountConfigBuilder::precompress_in_release` precompresses in a release build only.

### Changed

* `Router::set`, `Driver::history_push` and `Driver::history_replace` scroll to the address's
  fragment (`/post#comment-5`) once its element is on the page, as a followed link does.
* `vertigo serve --precompress` logs when it starts compressing, in a debug build as a warning.

### Performance

* Less wasm - the demo's is about a tenth smaller after wasm-opt: `#[store]`, `Value`, `Computed`,
  `LazyCache`, `render_value`, transactions and JSON reading keep less code generic over types.

### Fixed

* `#[store]` dropped the attributes of its function: doc comments, `#[cfg]`, etc.
* `include_static!` files and `tw!`/`tw=` classes of a library crate were left out of the bundle
  when cargo took the crate from its cache.
* `vertigo serve` left `Vary: accept-encoding` out of a compressible response sent uncompressed,
  so a cache on the way (nginx, a CDN) could give every browser the first client's version.

## 0.14.2 - 2026-10-29

### Added

* `on_message` on an `<iframe>`: the messages its page sends with `parent.postMessage`.
* `on_media` on a `<video>` or an `<audio>`: its media events, each with the player's state.
* vertigo-cli: `vertigo_files` installs only the build's static files, for a back-end that serves
  the pages itself.

### Fixed

* An e2e test run rebuilt crates like ring every time, because vertigo-cli and vertigo-testing
  passed the test binary's `CARGO_PKG_*` and `CARGO_MANIFEST_*` on to cargo.

### Internals

* vertigo-cli uses wasmtime 50 and parking_lot 0.13.
* ESLint (`just js-lint`) checks the JS driver.

## 0.14.1 - 2026-10-24

### Breaking

* `form=` in `dom!` is the HTML `form` attribute, no longer a shorthand for `on_submit`.

### Added

* `vertigo serve --precompress` (`MountConfigBuilder::precompress`): the build's text files are
  compressed with brotli once, at startup, about a quarter smaller. `vertigo build` shows the gain.
* `on_change_checked` for checkboxes and radio buttons.
* `ClickEvent` carries the modifier keys: `alt_key`, `ctrl_key`, `shift_key`, `meta_key`.

### Fixed

* `checked` from a `Computed` or a `Value` didn't reach a checkbox the user had clicked.
* `vertigo serve --wasm-preload` made the browser download the wasm twice.

## 0.14.0 - 2026-10-21

Websockets report why they closed, carry binary frames and reconnect after a growing wait.
Elements get pointer and wheel events and `<canvas>` drawing, and a page rendered on the server
can use the user's languages and the cookies the app names.

The [0.14.0 release notes][notes-0140] carry the migration steps, the reasoning behind the
breaking changes and an example of each new feature.

### Breaking

* Every event from the browser runs in one transaction, so what it writes reaches the DOM in one
  batch. Until the handler returns, a watched `Computed` of what it wrote and the DOM keep their
  state from before the event.
* `WebsocketMessage::Close` carries a `WebsocketClose` with the close code and reason, and comes
  also after a failed attempt to connect.
* `WebsocketMessage` has a new variant, `Binary`.

### Added

* Default component props: `#[default = <constant>]` on a `#[component]` param, and `{..}` in its
  tag (nightly).
* `WebsocketClose::stop_reconnecting`, to give up on a websocket.
* `Driver::websocket_with_options` with `WebsocketOptions`: the timeout to connect and the waits
  between attempts.
* Binary websocket frames: `WebsocketMessage::Binary` and `WebsocketConnection::send_binary`.
* `--proxy` of `vertigo serve` and `vertigo watch` carries websockets too.
* `Driver::on_animation_frame`: a callback before every frame the browser draws.
* `on_wheel` on elements, with a `WheelEvent`.
* `on_pointer_down`, `on_pointer_move`, `on_pointer_up` and `on_pointer_cancel` on elements, with
  a `PointerEvent`.
* `Driver::languages`: the languages the user prefers, in the browser and during SSR.
* `MountConfigBuilder::ssr_cookie` and `--ssr-cookie` of `vertigo serve` and `vertigo watch`: a
  cookie the app may read during SSR too.
* `ServerState::request_with_headers` with `RequestHeaders`, and `request_accept_language`: the
  request's cookies and `Accept-Language` for SSR.
* `draw` on a `<canvas>`, with a `Drawing` of 2D context operations.

### Changed

* A websocket reconnects after a growing wait (0.5-1 s, doubled up to 15-30 s) instead of every
  3 s.
* `vertigo-testing` needs thirtyfour 0.38 (was 0.37.8), which uses zip 9 instead of 8
  (RUSTSEC-2026-0367, RUSTSEC-2026-0368, RUSTSEC-2026-0369). It re-exports thirtyfour, so a crate
  that also depends on thirtyfour itself needs 0.38 too.

### Fixed

* A websocket dropped while still connecting connected anyway and stayed open.
* Websockets of a page in the browser's back/forward cache stayed open.
* The driver moved its `<style>` after every batch of DOM changes, so the browser restyled the
  page each time.
* A `when_connect` closure or an `on_after_transaction` callback holding the last handle of
  another node panicked when dropped ("RefCell already borrowed").
* A `render_value` or `render_list` right under `<html>` broke the page after hydration since
  0.13.4.

[notes-0140]: https://github.com/vertigo-web/vertigo/blob/master/docs/releases/0.14.0.md

## 0.13.4 - 2026-10-14

### Changed

* SSR now sends HTML without indentation so hydration performs better.
  `--pretty-html` (`MountConfigBuilder::pretty_html`) brings indentation back.
* SSR fetches and the proxy use rustls 0.23 (was 0.20, RUSTSEC-2024-0336) with the `ring`
  provider, unless the app installed one, and HTTP/1.1 only (h2 0.3, RUSTSEC-2026-0258).

### Fixed

* Hydration moved every node the server sent, so the focus left the field,
  scrolled boxes went back to the top, iframes reloaded.
* The hydration report didn't count server-rendered elements that hydration threw away.
* `LazyListCache` didn't reuse the list fetched during server-side rendering, so the browser
  showed it loading and fetched it again.
* `LazyCache` created after the first render (f. ex. on navigating back to a route) started with
  the value the server fetched for the page, which could be stale by then, instead of fetching it.
* `css!` panicked on an attribute in a pseudo-class argument: `:not([disabled])`.
* `css!` left an expression in the middle of a value unsubstituted: `1px solid {color}`.
* `css!` macro fixes for:

  * pseudo-elements: `::before { ... }`,
  * chained pseudo-classes: `:first-child:hover`,
  * pseudo-classes with arguments: `:not(:last-child)`, `:is(:hover, :focus)`,
  * selector lists: `:hover, :focus`,
  * pseudo-classes after a referenced Css: `[other_css]:hover`,
  * custom properties with digits, uppercase letters or `_`: `--gap-2`,
  * `url(...)` followed by other values: `url('a.png') no-repeat`,
  * keyframe selectors: `from`, `to`, `0%, 100%`, `33.3%`,
  * `@media` without a colon in the query: `@media print`,
  * a semicolon in quotes or parentheses: `content: ';'`, data URI,
  * no semicolon after the last declaration or after a `@media` block.

* A referenced Css block (`[other_css] { ... }`) relied on CSS nesting, now it's a descendant
  selector.
* `vertigo-testing`: with `E2E_HEADLESS=0`, windows of parallel tests took the focus from each
  other, so `Ctx::retype` typed after the old value and drop-downs closed mid-test.

### Performance

* Hydration built its virtual tree in quadratic time - now linear
  (f. ex. ~7k nodes dropped from 130 ms to 27 ms).

## 0.13.3 - 2026-10-10

### Added

* `vertigo-testing` - harness for end-to-end browser tests of vertigo apps.

### Fixed

* Hydration of an empty text no longer claims the following text and removes the element in
  between.
* `vertigo new -t fullstack` names the backend `<project>-be` (kebab-case).

### Internals

* `Justfile` (just 1.46+) replaces `Taskfile.yaml` and `Makefile.toml`.

## 0.13.2 - 2026-10-01

### Added

* SSR can fetch relative URLs (base set by `MountConfigBuilder::ssr_fetch_base`/`--ssr-fetch-base`).
* SSR forwards the browser's cookies to same-origin fetches (`ServerState::request_with_cookie`).
* `LazyCache::refresh()` - refetch without a loading state.
* Links with `rel="external"` are left to the browser.

### Changed

* `on_click` no longer prevents the default action unless `ClickEvent::prevent_default()` is
  called.

### Fixed

* Fetch keeps the HTTP status for non-JSON bodies; bare `text/plain` is recognized as text.
* Links with a fragment scroll to the element instead of to the top.
* Modified clicks (Ctrl/Cmd/Shift/Alt, non-main button), `target` and `download` links are left
  to the browser.
* `mailto:`, `tel:` and `javascript:` links work; same-origin absolute and relative links are
  routed in the app.
* An app with a mount point no longer takes over links outside of it.
* `Driver::route_to_public` and `Driver::public_build_path` give the same path in SSR as in the
  browser.
* SSR HTML preserves text whitespace exactly (incl. `<pre>` and `<textarea>`).
* `Item id not found` when an `autofocus` element was removed before getting focus.

## 0.13.1 - 2026-09-21

### Added

* `vertigo serve` and `vertigo watch` now compress responses (brotli/gzip/zstd, by content
  negotiation). The wasm binary and `wasm_run.js` are then about 3 times smaller.
  Pass `--disable-compression` behind a proxy or CDN that already compresses.
  The fullstack template (`vertigo new -t fullstack`) does the same through
  `App::wrap(Compress::default())`.

### Performance

* Reduced WASM sizes by around 10% by de-genericization.
* Reduces `wasm_run.js` by 9% - dead code removed, and different functions were optimized.
* SSR: Per-request WASM instantiation got about 24% cheaper (see fix below).

### Fixed

* Hydration fail when the app subscribes to a value before the root `dom!` block.
* `--proxy` forwarded the upstream's `Content-Encoding` and `Content-Length` even though `awc`
  had already decoded the body, so proxying to an upstream that compressed produced a response
  no client could decode.
* SSR: WASM instantiation types order problem. Imports are now resolved by name, once at startup.
  Per-request instantiation got about 24% cheaper. A missing or mistyped import is now reported
  at startup, naming the import, instead of per request.

### Internals

* Added tests for the JsJson codec (`jsjson.ts`).

* Added benchmarks:

  * `task ssr-bench` renders a set of pages and reports where the time went,
  * `task hydration-bench` loads a set of server-rendered pages in a real browser and reports
    how long hydration took and how many DOM mutations it performed,
  * `task reactive-bench` runs the reactive-graph benchmark suite,
  * `task dom-bench` runs the end-to-end benchmark suite.

  `task bench` runs all four benchmarks. `task bench-compare` runs all four benchmarks and
  compares them against the baseline.

  See [benchmarks][benchmarks]

* `vertigo-cli` gained an off-by-default `ssr-timings` feature, which is what exposes the
  per-phase breakdown through `ServerState::request_timed`. It compiles to nothing when off

[benchmarks]: https://github.com/vertigo-web/vertigo/blob/master/docs/benchmarks.md

## 0.13.0 - 2026-09-07

The reactive graph was rewritten and keyed list rendering was rebuilt around per-key
`Computed`s. Printing a type into the DOM is now opt-in through `DomDisplay`.

The [0.13.0 release notes][notes-0130] carry the migration steps, the reasoning behind each
breaking change and the mechanism behind the performance numbers. See also the
[reactive graph guide][reactive-graph] and the [collection guide][collections].

### Breaking

* `Computed<T>` requires `T: PartialEq` everywhere, not only for `subscribe`
* a `Computed` recomputes when its dependencies change, not on the next read, and reading
  through `transaction(|ctx| ...)` serves the cached value
* `Value::set` from a compute closure, a `subscribe` callback or a `DropResource` destructor
  is ignored and reported through `log::error!` rather than panicking. Event handlers,
  timers, fetch, `on_after_transaction` and `when_connect` (`create`) are unaffected - see
  the [invariants][invariants]
* `when_connect` and `Value::with_connect` run `create` after the wave that made the node
  watched (and after `on_after_transaction`), and drop the resource after the wave that
  unwatched it, instead of in the middle of a refresh. `create` may write; the destructor
  must only tear down the external handler
* `EmbedDom` is no longer implemented for every `T: ToString`, by value or by reference, and
  `AttrValue` is likewise no longer built from every `T: ToString`. A printable type of your
  own opts in with one line - `impl vertigo::DomDisplay for Route {}` - which covers both
  `<a href={my_route}>` and `<div>{my_route}</div>`. Primitives, the string types and the
  reactive wrappers are unaffected
* `AttrValue` has a new `Static(&'static str)` variant, and `AttrValue::get` returns the new
  `AttrText` instead of `Rc<String>`
* `render_list` takes a `Vec<T>` source, render closure - `&Computed<T>` instead of `&T`
* the render closures of `render_list_memo` and `render_resource_list_memo` receive
  `&Computed<T::Value>`; `Loading` and `Error` render as an empty list
* removed: `Dependencies` - use `transaction` and `on_after_transaction`
* removed: `Computed::subscribe_all` - use `subscribe`
* removed: `ValueSynchronize`, `Value::synchronize`, `LazyCache::synchronize` and
  `CacheValue::synchronize` - use `keyed_computed_list`
* removed: `Collection` and `CollectionModel`, superseded by `keyed_computed_list`

### Added

* A new reactive graph in the `vertigo::reactive` module: transactional, with an equality
  cutoff. See the [guide][reactive-graph]
* `reactive::transaction` and `reactive::on_after_transaction`
* `GraphId` - identity of a `Value` or `Computed`
* `ByRc` - an `Rc` compared by pointer identity, so a handle owning something incomparable
  (a `DropResource`, a callback, a subscription) can still live in a `Computed`
* `RenderValue` - trait form of `render_value` / `render_value_option`, for generic code
* `keyed_computed_list` and `KeyedListItem` - per-key `Computed`s from a reactive list,
  reusing the same `Computed` for a given key across updates (Solid `<For>`-style)
* `MarkerContent` - lets a marker comment report the nodes it keeps in front of itself
* `DomDisplay` - opts a `Display` type of your own into everything vertigo renders. One impl
  covers the value, references to it and its reactive wrappers, in attributes and as text
* `IntoAttrValue` - the attribute-value bound of `DomElement::attr` and the `dom!` macro.
  Blanket over `Into<AttrValue>`, so nothing to implement; it exists for the error message
* `DomElement::attr_static`, emitted by `dom!` when an attribute's name and value are both
  literals - `class="col-md-1"`, `aria-hidden="true"`
* `DomText::new_computed_display`, for `T: ToString`, beside the `T: Into<String>` form

### Changed

* two DOM shape changes, invisible in the browser but visible to a test asserting on
  rendered HTML: every `render_list` row is preceded by an anchor comment node, and
  `<li>{value}</li>` no longer emits a trailing `<!-- v -->` inside the element
* `DomText::new_computed` creates its node with the value already set rather than empty
* `AutoJsJson` encodes a `Vec<u8>` field of an enum variant as `JsJson::Vec` - one
  length-prefixed byte run - which is what it already did for a struct field of that type.
  It previously produced a list with a `JsJson::Number` per byte
* `vertigo new` now writes a `[profile.release]` into the project it generates. The fullstack
  template additionally splits `opt-level` per target through `.cargo/config.toml`, so the
  frontend is built for size and the backend for speed

### Performance

Mechanism and measurement conditions for each of these are in the
[release notes][notes-0130].

* DOM commands travel to the browser in a fast flat binary format
* reordering a keyed list moves only the rows whose order actually changed
* updating one row of a keyed list no longer costs work proportional to list length,
* a reactive value embedded in `dom!` updates its text node in place
* an application that uses no `css!` no longer links the css engine (~13 kB gzipped less)
* the SSR fetch cache decodes on first use rather than at startup, so an application with no
  `LazyCache` drops the decode path entirely (another ~13 kB gzipped less)
* `AutoJsJson` builds an object one field at a time instead of with `BTreeMap::from([..])` -
  1-5% of the wasm, depending on how many types the application derives
* vertigo's own hash maps use FxHash instead of `SipHash-1-3`
* fewer copies in the graph: Value's `new` and `set` skip the deep copy when nothing listens

### Fixed

* a server-rendered `LazyCache` no longer re-requests on hydration
* `render_list` corrupted sibling order when reordering or inserting rows whose root is a
  plain element rather than a `render_value` marker
* moving a row repositions its DOM instead of rebuilding it, so input values, listeners and
  children survive a reorder
* a node is computed at most once per change, whatever the shape of the graph
* a `Vec<u8>` arriving from wasm is copied out of linear memory before use. It was decoded as
  a view onto the memory block, which the caller frees before the decoded value is read, so
  the bytes could be reused or grown away from underneath it
* `vertigo build` no longer fails wasm optimization with *"memory.copy operations require
  bulk memory operations"* - the WASM features enabled by default for
  `wasm32-unknown-unknown` are now passed to `wasm-opt` explicitly
* `keyed_computed_list` no longer reports a read after removal when a row is simply removed
* the bundling macros re-run when they need to, giving faster rebuilds
* `vertigo build` honours a `--target-dir` passed through to cargo

[notes-0130]: https://github.com/vertigo-web/vertigo/blob/master/docs/releases/0.13.0.md
[reactive-graph]: https://docs.rs/vertigo/latest/vertigo/guides/reactive_graph/index.html
[invariants]: https://docs.rs/vertigo/latest/vertigo/reactive/invariants/index.html
[collections]: https://docs.rs/vertigo/latest/vertigo/guides/collection_key_and_list_renderers/index.html

## 0.12.0 - 2026-07-01

### Added

* `LazyListCache` for fetched lists (optimized for CRUD operations)
* `WsCollection` - server-pushed reactive collections over a WebSocket
* `dom!` macro now supports passing children to components
* `on_change_file` attribute for file inputs
* `on_intersect` attribute with `IntersectionEvent`
* `Driver::request_delete`, `Driver::request_patch`, `Driver::request_put` methods

### Fixed

* Partially fixed SVG tags rendering, for full fix trace [#539]
* `TwClass` in dynamic attribute (`dyn:tw={my_tw_class}`)
* `dom!` now correctly handles block of statements with attribute name inferred from variable name in the last statement
* `BTreeMap` deserialization now accepts objects `{...}` as well.
* Treat mixed inline elements as preformatted to preserve whitespace in HTML serialization

## 0.11.4 - 2026-04-18

### Changed

* READMEs fixed.

## 0.11.3 - 2026-04-18

### Added

* `rust_decimal::Decimal` support to `JsJson` (feature `rust_decimal`) [#528]

### Fixed

* Watch script added to non-HTML responses [#532]

### Changed

* websocket: Switch to JsJson for messages

## 0.11.3 - 2026-04-07

### Added

* `#[js_json(skip)]` attribute to skip fields in `AutoJsJson` macro
* `AutoMap::for_each` method for iterating over key-value pairs
* Impl `Add` and `AddAssign` for `Computed<Css>` and `Computed<Tw>`

### Changed

* Allow to pass `AttrGroup` down if one component mounts another inner component [#505]
* Warn if `tw!` macro or `tw=` attribute is used in `#main` macro body [#510]
* In `AutoJsJson` macro the `stringify` attribute now also works for `Option<T>` (where `T` implements `Display` and `FromStr`)

### Fixed

* Allow tailwind classes to be used in component `tw` attribute [#516]
* CSS parse error of comment in animation frames [#522]
* "jsJsonGetSize: Unknown type function" during JS API access [#490]
* `#[store]` macro panics instead of showing a helpful error message

## 0.11.1 - 2026-03-03

### Fixed

* Do not include tailwind output if no `tw` attribute or `tw!` macro is used.

### Changed

* Stabilized `Resource` type (removed nightly `Try` trait) so stable rust can now be used.

### Internals

* Reactored workspace (unified examples and metadata)

## 0.11.0 - 2026-02-27

### Added

* Use `tailwindcss` binary directly (no need for npm)
* Compile-time validation for missing tailwind classes
* Cloneable `TwClass`
* Bearer token as `Computed`
* Fine-grained reactivity when rendering lists
* vertigo-cli: Support compiling on Windows
* vertigo-cli: `--locked` parameter for `build` command

### Changed

* Rust edition 2024
* Allow for external use of DomFragment log (for writing tests)

## 0.10.1 - 2026-01-18

### Added

* Added `stringify` field attribute to `AutoJsJson` to allow stringifying non-`JsJson` types (f. ex. foreign types)
* Added `chrono::NaiveDateTime` support to `JsJson`

### Fixed

* Fixed premature drop in Computed's context

## 0.10.0 - 2026-01-03

### Added

* vertigo-cli: `--threads` parameter for `serve` command, which allows to specify number of threads to use for processing requests
  (defaults to 2 in `watch` mode, and number of CPU cores in `serve` mode)
* vertigo-cli: Added `vertigo_install` function to allow bundling with custom actix-web back-end
* vertigo-cli: Added `--template` parameter for `new` command to allow creating fullstack or frontend project

### Fixed

* Fixed parsing `animation-` rules in `css!` macro.

### Changed

* vertigo-cli: Migrated to actix-web

## 0.9.1 - 2025-12-18

### Fixed

* vertigo-cli: `--mount-point` option fixed (broken by hydration)
* Nested `Computed` recomputations [#472]
* Fixed missing styles in empty `<head/>`

### Internals

* Optimized SSR metadata handling [#471]
* vertigo-cli: No unwraps [#470]

## 0.9.0 - 2025-12-01

### Added

* `#[store]` macro which wraps a function to be used as a store generator
* `AutoJsJson`: Added `rename_all` container attribute, and `rename` field attribute [#406]
* `AutoJsJson`: Support for `JsJson` type for dynamic schema [#393]
* `SsrFetchCache` - Cache passed in HTML so the browser doesn't need to refetch the data already used during SSR [#413] [#414]
* Hydration (no unnecessary DOM nodes re-creation after page load) [#356]

### Fixed

* Fixed `Invalid “SameSite“ value for cookie` error
* vertigo-cli: Parse but ignore router changes and JS expressions during SSR. [#407]

### Changed

* Reimplemented communication between WASM and JS

### Removed

* `vertigo-suspense` (not very usable anyway)
* `JsValue` (replaced with `JsJson`)

### Internals

* Convenient impls of primitives for JsJson [#418]
* `v-component` and `v-css` was breaking tests in release mode [#396]

## 0.8.3 - 2025-09-29

### Fixed

* vertigo-cli: Workaround for WASM instantiation on different rust versions.

## 0.8.2 - 2025-09-10

### Added

* Implemented `Add` and `AddAssign` for `Css` to easy add multiple css'es to element (`<div css={css1 + css2} />`)
* vertigo-cli: `--wasm-preload` parameter for `serve` command, which makes the browser start loading wasm script earlier.

## 0.8.1 - 2025-08-02

### Fixed

* Restored `ToComputed<Resource<Rc<T>>>` implementation for `LazyCache<T>`.

### Changed

* `AttrGroup` now holds Rc's to callbacks so it now implements `Clone`.

## 0.8.0 - 2025-07-15

### Added

* Tailwind support (internal rust-only, and external node-based) [#353]
* `js!` macro which allows to evaluate simple JavaScript expressions. [#372]
* Added `v-css` and `v-component` attributes in rendered DOM to help debugging (added only in debug mode) [#367]

### Changed

* `Value::set` now doesn't trigger graph update if new value is the same as the old one. [#368]

  This means, `T` should now implement `PartialEq`.
  `Value::set_force` was introduced for `T` which doesn't implement `PartialEq`
  but this method always updates graph just as the old `set` method.

* `on_click` attribute now provides `ClickEvent` to allow preventing default or stopping propagation.

### Fixed

* `DomElement::get_ref()` [#375]

### Removed

* `window!` and `document!` macros (replaced by `js!`).

[#353]: https://github.com/vertigo-web/vertigo/issues/353
[#367]: https://github.com/vertigo-web/vertigo/issues/367
[#368]: https://github.com/vertigo-web/vertigo/issues/368
[#372]: https://github.com/vertigo-web/vertigo/issues/372
[#375]: https://github.com/vertigo-web/vertigo/issues/375

## 0.7.2 - 2025-06-10

### Fixed

* Browser warning about missing source map [#361]

### Changed

* vertigo-cli: `watch` command now logs local time, can be changed using `--log-local-time` parameter [#354]

[#361]: https://github.com/vertigo-web/vertigo/issues/361
[#354]: https://github.com/vertigo-web/vertigo/issues/354

## 0.7.1 - 2025-05-29

### Added

* vertigo-cli: `--release-mode` and `--wasm-opt` parameters for `build` and `watch` commands [#358]
* vertigo-cli: `--watch-ignore-lists` parameter to ignore irrelevant files during watch (defaults to .gitignore) [#351]
* vertigo-cli: `--global-ignores` to add custom wildcards to ignore during watch [#351]

### Fixed

* Visibility in `component` macro [#357]

[#358]: https://github.com/vertigo-web/vertigo/issues/358
[#351]: https://github.com/vertigo-web/vertigo/issues/351

## 0.7.0 - 2025-05-03

### Added

* Dynamic/optional attributes, attributes grouping, attributes spreading [#317]
* vertigo-cli: `--mount-point` parameter for `serve` command, which allow to embed app in f. ex. `example.com/mount/point` endpoint [#346]

### Changed

* Moved from `rsx` to `rstml`, `syn` 1.0 to 2.0 [#331]
* Replaced `OrderedMap` with `BtreeMap` [#322]
* Css classes in single `<style>` element [#328]

### Fixed

* `DomDebugFragment::from_cmds()` fails to debug styles when custom classes used [#335]
* vertigo-cli: Prevent reformatting HTML in `<pre>` during SSR [#342]
* vertigo-cli: Keep original order of CSS rules around media-queries

[#317]: https://github.com/vertigo-web/vertigo/issues/317
[#346]: https://github.com/vertigo-web/vertigo/issues/346
[#331]: https://github.com/vertigo-web/vertigo/issues/331
[#322]: https://github.com/vertigo-web/vertigo/issues/322
[#328]: https://github.com/vertigo-web/vertigo/issues/328
[#335]: https://github.com/vertigo-web/vertigo/issues/335
[#342]: https://github.com/vertigo-web/vertigo/issues/342

## 0.6.4 - 2025-03-26

### Fixed

* vertigo-cli: `watch` now keeps watching even if browser lands directly on non-200 page [#329]
* `DomDebugFragment::to_pseudo_html` now renders all deterministically using BtreeMap so it can be used in unit tests

[#329]: https://github.com/vertigo-web/vertigo/issues/329

## 0.6.3 - 2025-03-01

### Fixed

* Invalid lowercase http methods in requests from inside SSR

## 0.6.2 - 2025-02-27

### Added

* `Driver::set_status` method to allow responding with custom HTTP status code during SSR [#316]
* `css` attribute in `dom!` macro now accepts `&Css` (referenced) for convenience
* `on_submit` in `<form>`

### Changed

* vertigo-cli: Increased statics max-age in Cache-Control header to 1 year to match Google's Lighthouse recommendations
* vertigo-cli: Improved error messages when building and watching

### Fixed

* Intercept inserting multiple html/head/body tags in DOM [#297]
* Removed `unreachable!()` and `unwrap()` from `serve` runtime [#321]
* vertigo-cli: Missing `remove_attr` command in server-side rendering

[#297]: https://github.com/vertigo-web/vertigo/issues/297
[#321]: https://github.com/vertigo-web/vertigo/issues/321

## 0.6.1 - 2024-12-18

### Added

* `Driver::utc_now` (Gets current UTC timestamp)
* `Driver::timezone_offset` (Gets browsers time zone offset in seconds)
* `chrono::NaiveDate` support in `AutoJsJson`
* `LazyCache::<T>::new_resource()` helper
* `ToComputed` impls for primitive types

### Changed

* Hush excessive logging when no Content-Type or cookie provided

### Fixed

* Docstrings and other attributes in `component!` macro

## 0.6.0 - 2024-08-02

### Added

* `Reactive` trait that allows generic components to be more flexible with props
* `BTreeMap` and `chrono::DateTime<Utc>` support in `AutoJsJson`
* `#[js_json(default = "None")]` attribute to `AutoJsJson`
* `JsJson` implementation for unit type `()`
* All http methods in `FetchMethod`
* `history_replace` method in `Driver`
* Minification of `wasm_run.js`
* vertigo-cli: `--add-watch-path` to `watch` command
* vertigo-cli: `--wasm-run-source-map` to `build` and `watch` command

### Fixed

* Missing hash part in history router
* vertigo-cli: Missing `Cache-Control` header for statics

## 0.5.0 - 2024-04-05

### Added

* `window!` and `document!` macro to allow invoking simple JavaScript commands
* `Driver::plains` method to allow responding with plaintext pages
* In `css!` macro there is now possibility to reference a class created by another `css!` using `[]` brackets
* Enums nad newtypes support in `AutoJsJson`
* `bind!` macro now accepts namespaced variables, f. ex. `bind!(state.value, || value + 100)`
* Components now accept value without attribute name if the names matches (`color={color}` → `{color}`)
* In `dom!` macro `..` operator now spreads iterable into children (`<ul>{..items}</ul>`)

### Changed

* Hashing of bundled files shortened from SHA256 to CRC64/Base64 to have file names shorter

### Fixed

* Component embedding using non-local name (f. ex. `<my_module::MyComponent />`)
* Raw field name support in AutoJsJson derive macro
* `component!` macro copying attributes to struct (and doc-strings)
* `css!` macro resolving expressions in `url`
* vertigo-cli: Watch script now attached inside body tag

## 0.4.3 - 2024-02-28

### Fixed

* vertigo-cli: Don't html-escape styles embedded during SSR
* vertigo-cli: Don't panic when missing root html element
* vertigo-cli: Allow missing "head" element
* Removed panics/unwraps from `dom!` macro

## 0.4.2 - 2024-02-06

### Fixed

* Lifetimes and generics in `#[component]` macro
* vertigo-cli: Media queries in SSR

## 0.4.1 - 2023-12-02

### Fixed

* Version matching always failed due to `if true` XD

## 0.4.0 - 2023-11-08

### Added

* `LazyCache::forget`
* Check for vertigo/vertigo-cli major.minor versions mismatch. Error is printed on CLI and JavaScript console.

### Fixed

* `LazyCache::force_update` really forces the update even if value not expired
* `JsJson` and `JsValue` list size as u32 - fixes large DOM updates

## 0.3.2 - 2023-07-17

### Added

* `computed_tuple!` macro
* `on_blur`, `on_mouse_down`, `on_mouse_up` event
* `ToComputed` trait

## 0.3.1 - 2023-05-25

### Added

* In `dom!` macro, allow default value for an attribute by passing empty `{}`

### Fixed

* vertigo-cli: Fixed un-captured outputs of commands run during build

## 0.3.0 - 2023-05-01

### Added

* **Breaking:** `dom_element!` macro which returns `DomElement` struct, while `dom!` macro returns `DomNode` now
* Suspense mechanism
* `on_change` event to `<select>`/`<input>`/`<textarea>`
* Env variables passed to application

### Removed

* vertigo-cli: `Cargo` as lib dependency

## 0.2.0 - 2023-03-25

### Added

* `main` macro that wraps a function returning `DomElement` into an app starting entry point

### Changed

* `dom!` macro can now return a list of elements, not only one
* In `dom!` macro, name of attribute can be omitted if variable name is the same (`on_click={on_click}` can be shortened to `{on_click}` )
* vertigo-cli: Error message popup can now be dismissed

### Removed

* `DomFragment`

## 0.2.0-alpha - 2023-03-15

### Added

* `vertigo-cli` packaging tool with commands `new`, `build`, `watch` and `serve`
* Server-side rendering built in `vertigo-cli`
* `JsJson` data structure to communicate with JS world without string serialization,
* `AutoJsJson` macro for creating `JsJson` from structures and structures from `JsJson`
* A warning in JS console if developer tried to get a value already set to be changed during transaction
* `@media` queries support in CSS
* `Driver::cookie_set_json` and `Driver::cookie_get_json` for storing `JsJson`-enabled structures in a cookie
* `Driver::history_back()` method invoking `history.back()` on window
* `html_entities` to ease insertion of uncommon letters and symbols in `dom!` macro
* `on_load` event

### Changed

* Renamed DomCommentCreate to DomFragment
* `start_app` doesn't require state

### Removed

* `css_fn!` and `css_fn_push!` macros (not very useful, problems with error reporting in proper place)
* `serde` dependency

## 0.1.1 - 2022-11-10

### Added

* `bind!`, `bind_rc!`, `bind_spawn!` macros
* `driver.get_random()`
* `impl From<Value> for Computed`

### Removed

* BREAKING: Removed `bind`, `bind2`, ... functions

## 0.1.0 - 2022-10-20

### Changed

* Refactored websocket mechanism (internal)

## 0.1.0-beta.5 - 2022-10-18

### Added

* Components with "props"!
* `DomElement::from_parts` for unit-testing purposes

### Changed

* Improved refresh algorithm (internal)
* Simplified context system (internal)
* Refactored callbacks mechanism (internal)

### Removed

* `RefCell`

## 0.1.0-beta.4 - 2022-10-02

### Added

* `hook_keydown` and `on_dropfile` events
* `bind`, `bind2`... functions for creating event handlers

### Changed

* `Driver` object is now global, so there's no need to pass it as parameter in all functions
* `get_value` and `set_value` methods are now `get` and `set`
* `start_app` initialization function now takes an `FnOnce` instead of ready `VDomComponent`
* Dropped `PartialEq` constraint from `Value`, `Computed` and other implementations
* Refactored subsystem for exchanging values between rust and js

### Removed

* Removed virtual dom intermediate in favour of real dom operations
* `vertigo-browserdriver` package - it is now integrated into `vertigo` as the default and only driver
* Callback from `HashRouter` - it can be now treated similarly to `Value`
* `EqBox`

## 0.1.0-beta.3 - 2022-01-22

### Added

* Cookies support in JS Driver

### Changed

* Improved initiation of spawn executor
* Improvements in Graph
* RC-structures, BoxRefCell removed

### Removed

* Removed wasm-bindgen

## 0.1.0-beta.2 - 2021-12-21

### Added

* `start_browser_app` function with optional wasm-logger configuration
* Examples directory
* More docstrings
* Demo: Speed setting in game of life

### Changed

* `wasm-bindgen` is now re-exported in `vertigo-browserdriver` so it is easier to use its proper version

### Removed

* We-alloc usage as it caused memory problems on wasm-js border

## 0.1.0-beta.1 - 2021-12-10

### Added

* Re-exports for AutoMap, Computed, Value, DropResource
* Tutorial
* Some docstrings with examples

### Changed

* LazyCache::force_update - Added parameter with_loading
* Simplified computed refresh function

## 0.1.0-alpha.3 - 2021-11-29

### Added

* Installation and usage notes
* JS Driver - Replacement for `web-sys`
* Instant - Replacement for `std::time::Instant` in browser driver
* LazyCache - A wrapper on Value that make it cache for defined amount of time and is lazily loaded using provided loader function
* SerdeRequest derive macro - allows a structure to be automatically loaded from response or passed in body request using serde library

### Changed

* Reorganized project structure
* Simplified application start
* Performance improvements in browser driver

### Removed

* `wasm-run` and `web-sys` dependency

## 0.1.0-alpha.2 - 2021-05-28

### Added

* FetchBuilder - Allows to configure request before sending
* CSS pseudoselectors support
* Support for MouseEnter, MouseLeave, KeyDown events

### Fixed

* SVG rendering

## 0.1.0-alpha.1 - 2021-01-07

### Added

* HTML/CSS macros - Allows to construct Virtual DOM nodes using HTML and CSS
* Fetch - Allows to fetch data from the internet
* HashRouter - Allows to hook on changes in hash location in url
* Demo: Game of Life - presents possibility of making changes in app state in one transaction

### Fixed

* Leaking subscriptions

## 0.1.0-alpha.0 - 2020-12-23

Initial release

* Virtual DOM - Lightweight representation of JavaScript DOM that can be used to optimally update real DOM
* Reactive dependencies - A graph of values and clients that can automatically compute what to refresh after one value change
* Browser driver - Methods for interacting with real DOM and the browser itself
* AutoMap - HashMap that automatically creates value using passed constructor
* Demo app - example app that tries to use every feature of vertigo
