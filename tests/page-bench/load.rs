//! Cold loads of a page on a throttled network and CPU, WASM in a real browser.
//!
//! Requires a WebDriver on localhost:9515. Run with:
//!
//! ```text
//! just load-bench
//! just load-bench-compare target/bench/load/<earlier>.json
//! ```
//!
//! The subject app (`tests/page-bench`) is built for release and served with its brotli files,
//! as in production, and loaded `LOADS` times a row with the browser's cache off, on
//! Lighthouse's mobile profile: round trips of 150 ms, 1.6 Mbit/s down, 750 kbit/s up and a CPU
//! four times slower. A script the suite puts in the page, before the page's own scripts,
//! records the largest paint and when the app runs - the first frame it counts on the page -
//! next to the first paint and the browser's own `DOMContentLoaded` and `load`, all in
//! milliseconds from the start of the load. `requests` counts the scripts and the wasm the page
//! fetched, the same on every load of a build.
//!
//! What vertigo's JavaScript costs a page shows here. What a page downloads before it has
//! loaded takes bandwidth from what it shows first and delays `load`, after which vertigo starts
//! the wasm, and what comes with the wasm delays the app:
//!
//! - `slow-4g` is the bare page, a text.
//! - `slow-4g image` has a picture of 100 KB over the text, its largest paint, which holds
//!   `load` up as a page's first images do.
//! - `slow-4g image preload` serves that page with `--wasm-preload`: the wasm, and the runtime
//!   with it, come while the page loads, at a low priority, rather than once it has loaded.
//!
//! The first two take turns, load by load. The third comes after them, from a server of its own:
//! vertigo-cli keeps one state per mount point in a process, so two servers can't take turns.
//!
//! A reporter, not a perf gate: it asserts only the order of the milestones, which holds on any
//! machine - vertigo starts the wasm once the page has loaded, so the app runs after `load`.

mod common;

use std::time::Duration;

use fantoccini_tests::{Ctx, TestResult};
use serde_json::json;
use vertigo_bench_report::{Artifact, Meta, Metric, Row, Run, Suite, now_unix};
use vertigo_testing::thirtyfour::WebDriver;

/// Must differ from the other suites' ports, and from each other: a server keeps its port until
/// the process ends.
const PORT: u16 = 5564;
const PRELOAD_PORT: u16 = 5565;
/// Must differ from the other suites': `build::run` starts by wiping its dest dir.
const DEST_DIR: &str = "./build-load-bench";

const LOADS: usize = 7;

/// Between the app running and the report: the browser tells of the largest paint a frame or so
/// after it, and with `--wasm-preload` the app runs as soon as the picture is in.
const PAINT_SETTLE: Duration = Duration::from_millis(500);

/// Lighthouse's mobile throttling.
const RTT_MS: f64 = 150.0;
const DOWN_KBIT_S: f64 = 1_600.0;
const UP_KBIT_S: f64 = 750.0;
const CPU_SLOWDOWN: f64 = 4.0;

/// The browser's window, of a phone's size, as Lighthouse's mobile emulation has it.
const VIEWPORT: (u32, u32) = (412, 823);

const SUITE: Suite = Suite {
    kind: "vertigo-load-bench",
    dir: "load",
    title: "cold page loads on a throttled network and CPU, WASM in a browser",
    metrics: &[
        Metric {
            name: "fcp_ms",
            unit: "ms",
            floor: 5.0,
        },
        Metric {
            name: "lcp_ms",
            unit: "ms",
            floor: 5.0,
        },
        Metric {
            name: "dcl_ms",
            unit: "ms",
            floor: 5.0,
        },
        Metric {
            name: "load_ms",
            unit: "ms",
            floor: 5.0,
        },
        Metric {
            name: "ran_ms",
            unit: "ms",
            floor: 5.0,
        },
    ],
    headline: "ran_ms",
    counters: &["requests"],
    // The loads of a run repeat to within a few milliseconds of hundreds, but two runs of one
    // commit can differ by 4%: as wide a band as the other browser suites'.
    noise_band_pct: 5.0,
    instability_ratio: 1.3,
    instability_floor: 30.0,
    baseline_env: "VERTIGO_LOAD_BENCH_BASELINE",
    label_env: "VERTIGO_LOAD_BENCH_LABEL",
};

/// Records, from before the page's own scripts, its largest paint so far and when the app runs:
/// the first frame it counts.
const PROBE: &str = "window.__benchLoad = {};
    new PerformanceObserver((list) => {
        for (const entry of list.getEntries()) {
            window.__benchLoad.lcp = entry.startTime;
        }
    }).observe({ type: 'largest-contentful-paint', buffered: true });
    const benchObserver = new MutationObserver(() => {
        if (/Frames: [1-9]/.test(document.body ? document.body.textContent : '')) {
            window.__benchLoad.ran = performance.now();
            benchObserver.disconnect();
        }
    });
    benchObserver.observe(document, { subtree: true, childList: true, characterData: true });";

const RAN: &str = "window.__benchLoad !== undefined && window.__benchLoad.ran !== undefined";

/// The milestones of the load just made, and what it fetched.
const REPORT: &str = "const navigation = performance.getEntriesByType('navigation')[0];
    const paint = performance.getEntriesByName('first-contentful-paint')[0];
    const requests = performance.getEntriesByType('resource')
        .filter((entry) => /\\.(js|wasm)$/.test(new URL(entry.name).pathname))
        .length;
    return {
        fcp: paint ? paint.startTime : null,
        lcp: window.__benchLoad.lcp,
        dcl: navigation.domContentLoadedEventEnd,
        load: navigation.loadEventEnd,
        ran: window.__benchLoad.ran,
        requests,
    };";

/// The loads of one row.
struct Measured {
    key: &'static str,
    url: String,
    fcp_ms: Vec<f64>,
    lcp_ms: Vec<f64>,
    dcl_ms: Vec<f64>,
    load_ms: Vec<f64>,
    ran_ms: Vec<f64>,
    requests: Option<i64>,
}

#[tokio::test]
#[ignore]
async fn load_bench() -> TestResult {
    // Go to project root
    let _ = std::env::set_current_dir("..");

    println!("Building {}", common::PACKAGE);
    common::build_app(DEST_DIR, true)?;

    let driver = common::browser(VIEWPORT.0, VIEWPORT.1).await?;
    let measured = measure(&driver).await;
    let user_agent = common::user_agent(&driver).await.unwrap_or_default();
    driver.quit().await.ctx("closing the browser")?;
    let rows = measured?;

    // --- the report ---------------------------------------------------------

    let mut meta = Meta::collect();
    meta.user_agent = user_agent;
    let label = meta.label_for(&SUITE, meta.label_sha());

    let run = Run::new(&SUITE, meta, label)
        .artifacts(Artifact::scan("load-bench", DEST_DIR)?)
        .header_line(format!(
            "network   : {RTT_MS} ms round trips, {DOWN_KBIT_S} kbit/s down, {UP_KBIT_S} kbit/s up, \
             CPU {CPU_SLOWDOWN}x slower, cache off, {LOADS} loads a row"
        ))
        .harness("loads", LOADS)
        .harness("rtt_ms", RTT_MS)
        .harness("down_kbit_s", DOWN_KBIT_S)
        .harness("up_kbit_s", UP_KBIT_S)
        .harness("cpu_slowdown", CPU_SLOWDOWN)
        .harness("viewport", format!("{}x{}", VIEWPORT.0, VIEWPORT.1))
        .rows(rows.iter().map(Measured::to_row).collect());

    run.print();

    let path = run.write_and_compare(now_unix())?;

    // Last, and only on the way out: `latest.json` is what the next `-compare` subtracts
    // against by default. The order of the milestones was checked load by load.
    run.promote_to_latest(&path)?;

    Ok(())
}

async fn measure(driver: &WebDriver) -> TestResult<Vec<Measured>> {
    common::cdp(driver, "Network.enable", json!({})).await?;
    common::cdp(
        driver,
        "Network.setCacheDisabled",
        json!({ "cacheDisabled": true }),
    )
    .await?;
    common::cdp(
        driver,
        "Network.emulateNetworkConditions",
        json!({
            "offline": false,
            "latency": RTT_MS,
            "downloadThroughput": DOWN_KBIT_S * 1000.0 / 8.0,
            "uploadThroughput": UP_KBIT_S * 1000.0 / 8.0,
        }),
    )
    .await?;
    common::cdp(
        driver,
        "Emulation.setCPUThrottlingRate",
        json!({ "rate": CPU_SLOWDOWN }),
    )
    .await?;
    common::cdp(
        driver,
        "Page.addScriptToEvaluateOnNewDocument",
        json!({ "source": PROBE }),
    )
    .await?;

    println!("Spawning vertigo serve on port {PORT}");
    let server = common::Server::start(DEST_DIR, PORT, true, false).await?;
    let mut bare = Measured::new("slow-4g", format!("http://127.0.0.1:{PORT}/"));
    let mut image = Measured::new("slow-4g image", format!("http://127.0.0.1:{PORT}/image"));
    println!("Loading {} and {} {LOADS} times each", bare.url, image.url);
    for _ in 0..LOADS {
        bare.load(driver).await?;
        image.load(driver).await?;
    }
    drop(server);

    println!("Spawning vertigo serve --wasm-preload on port {PRELOAD_PORT}");
    let _server = common::Server::start(DEST_DIR, PRELOAD_PORT, true, true).await?;
    let mut preload = Measured::new(
        "slow-4g image preload",
        format!("http://127.0.0.1:{PRELOAD_PORT}/image"),
    );
    println!("Loading {} {LOADS} times", preload.url);
    for _ in 0..LOADS {
        preload.load(driver).await?;
    }

    Ok(vec![bare, image, preload])
}

impl Measured {
    fn new(key: &'static str, url: String) -> Measured {
        Measured {
            key,
            url,
            fcp_ms: Vec::new(),
            lcp_ms: Vec::new(),
            dcl_ms: Vec::new(),
            load_ms: Vec::new(),
            ran_ms: Vec::new(),
            requests: None,
        }
    }

    /// One cold load, from a blank page, checking the order of its milestones.
    async fn load(&mut self, driver: &WebDriver) -> TestResult {
        driver.goto("about:blank").await.ctx("a blank page")?;
        driver
            .goto(self.url.as_str())
            .await
            .ctx(format!("loading {}", self.url))?;
        common::wait_until(driver, RAN, common::BOOT_LIMIT).await?;
        tokio::time::sleep(PAINT_SETTLE).await;
        let report = common::js(driver, REPORT).await?;

        let key = self.key;
        let number = |name: &str| {
            report[name]
                .as_f64()
                .ctx(format!("{key}: no {name} in {report}"))
        };
        let (fcp, lcp, dcl, load, ran) = (
            number("fcp")?,
            number("lcp")?,
            number("dcl")?,
            number("load")?,
            number("ran")?,
        );
        let requests = report["requests"]
            .as_i64()
            .ctx(format!("{key}: no requests in {report}"))?;

        assert!(fcp > 0.0, "{key}: the page didn't paint: {report}");
        assert!(
            lcp >= fcp,
            "{key}: the largest paint before the first: {report}"
        );
        assert!(
            load >= dcl,
            "{key}: `load` before `DOMContentLoaded`: {report}"
        );
        assert!(
            ran > load,
            "{key}: the app ran before the page loaded: {report}"
        );
        match self.requests {
            Some(earlier) => assert_eq!(
                earlier, requests,
                "{key}: two loads of one build fetched different numbers of scripts and wasm"
            ),
            None => self.requests = Some(requests),
        }

        self.fcp_ms.push(fcp);
        self.lcp_ms.push(lcp);
        self.dcl_ms.push(dcl);
        self.load_ms.push(load);
        self.ran_ms.push(ran);
        Ok(())
    }

    fn to_row(&self) -> Row {
        Row::new(self.key)
            .samples(self.ran_ms.len())
            .metric("fcp_ms", self.fcp_ms.clone())
            .metric("lcp_ms", self.lcp_ms.clone())
            .metric("dcl_ms", self.dcl_ms.clone())
            .metric("load_ms", self.load_ms.clone())
            .metric("ran_ms", self.ran_ms.clone())
            .counter("requests", self.requests.unwrap_or_default())
    }
}
