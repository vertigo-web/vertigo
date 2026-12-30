//! What the two page suites share: building the subject app as it ships, serving it, and a
//! headless Chrome driven through the WebDriver on localhost:9515, with the DevTools protocol
//! for what WebDriver can't do - Chrome's own counters, a throttled network and CPU, and a
//! script that runs before the page's own.

use std::time::{Duration, Instant};

use fantoccini_tests::{Ctx, TestResult};
use serde_json::{Value, json};
use vertigo_cli::{BuildOpts, CommonOpts, ServeOpts, build, serve};
use vertigo_testing::thirtyfour::{ChromiumLikeCapabilities, DesiredCapabilities, WebDriver};

pub const PACKAGE: &str = "vertigo-test-page-bench";

/// How long the app gets to start once its page has loaded: the browser downloads and compiles
/// the wasm first, ten times slower on a throttled network.
pub const BOOT_LIMIT: Duration = Duration::from_secs(60);

/// Builds the subject app for release, with wasm-opt: what the suites measure is the artifact
/// that ships. `precompress` saves its text files with brotli too, for a server that takes them.
pub fn build_app(dest_dir: &str, precompress: bool) -> TestResult {
    let opts = BuildOpts {
        common: CommonOpts {
            dest_dir: dest_dir.to_string(),
            log_local_time: None,
        },
        inner: build::BuildOptsInner {
            package_name: Some(PACKAGE.to_string()),
            public_path: None,
            wasm_opt: Some(true),
            release_mode: Some(true),
            precompress: Some(precompress),
            wasm_run_source_map: false,
            cargo_opts: vec![],
        },
    };

    build::run(opts).map_err(|err| format!("build of {PACKAGE} failed: {err:?}").into())
}

/// `vertigo serve` of the build in `dest_dir`, on a thread of its own, stopped when dropped.
pub struct Server {
    stop: Option<tokio::sync::oneshot::Sender<()>>,
}

impl Server {
    /// `compressed` serves the build's brotli files, as a production server does; otherwise
    /// nothing is compressed, as in the other suites. Returns once the server answers.
    pub async fn start(
        dest_dir: &str,
        port: u16,
        compressed: bool,
        wasm_preload: bool,
    ) -> TestResult<Server> {
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let handle = tokio::runtime::Handle::current();
        let dest_dir = dest_dir.to_string();

        std::thread::spawn(move || {
            let opts = ServeOpts {
                common: CommonOpts {
                    dest_dir,
                    log_local_time: None,
                },
                inner: serve::ServeOptsInner {
                    host: "127.0.0.1".into(),
                    port,
                    mount_point: "/".to_string(),
                    proxy: vec![],
                    env: vec![],
                    wasm_preload,
                    disable_hydration: false,
                    ssr_fetch_base: None,
                    ssr_cookie: vec![],
                    ssr_fetch_cookie: vec![],
                    pretty_html: false,
                    disable_compression: !compressed,
                    precompress: compressed,
                    compiled_wasm: None,
                    threads: None,
                },
            };

            handle.block_on(async {
                tokio::select! {
                    result = serve::run(opts, None) => {
                        if let Err(err) = result {
                            println!("vertigo serve on port {port} failed: {err:?}");
                        }
                    }
                    _ = stopped => {}
                }
            });
        });

        let server = Server { stop: Some(stop) };
        let started = Instant::now();
        while tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .is_err()
        {
            if started.elapsed() > Duration::from_secs(60) {
                return Err(format!("vertigo serve didn't answer on port {port}").into());
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        Ok(server)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
    }
}

/// Headless Chrome, so the device pixel ratio is 1 and no window takes the focus, in a window of
/// a fixed size, so that runs are comparable.
pub async fn browser(width: u32, height: u32) -> TestResult<WebDriver> {
    let mut caps = DesiredCapabilities::chrome();
    caps.set_headless().ctx("headless Chrome")?;
    caps.add_arg(&format!("--window-size={width},{height}"))
        .ctx("window size")?;

    WebDriver::new("http://localhost:9515", caps)
        .await
        .ctx("failed to connect to WebDriver - is chromedriver running on :9515?")
}

/// A command of the DevTools protocol, sent to the page through chromedriver.
pub async fn cdp(driver: &WebDriver, method: &str, params: Value) -> TestResult<Value> {
    driver
        .cdp()
        .send_raw(method, params)
        .await
        .ctx(format!("DevTools {method}"))
}

/// What `script` returns in the page.
pub async fn js(driver: &WebDriver, script: &str) -> TestResult<Value> {
    let returned = driver
        .execute(script, Vec::<Value>::new())
        .await
        .ctx(format!("script {script:?}"))?;
    Ok(returned.json().clone())
}

/// Polls the page until `expression` is true, for `limit` at most.
pub async fn wait_until(driver: &WebDriver, expression: &str, limit: Duration) -> TestResult {
    let script = format!("return Boolean({expression});");
    let started = Instant::now();
    while js(driver, &script).await? != json!(true) {
        if started.elapsed() > limit {
            return Err(format!("timed out after {limit:?} waiting for {expression}").into());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Ok(())
}

/// `navigator.userAgent`, recorded with the run: which browser ran the page is part of the machine.
pub async fn user_agent(driver: &WebDriver) -> TestResult<String> {
    Ok(js(driver, "return navigator.userAgent;")
        .await?
        .as_str()
        .unwrap_or_default()
        .to_string())
}
