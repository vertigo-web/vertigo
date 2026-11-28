//! What an animation frame costs a page's main thread, WASM in a real browser.
//!
//! Requires a WebDriver on localhost:9515. Run with:
//!
//! ```text
//! just frame-bench
//! just frame-bench-compare target/bench/frame/<earlier>.json
//! ```
//!
//! The subject app (`tests/page-bench`) asks for every frame with `Driver::on_animation_frame`:
//! on `/` each frame changes one text, on `/idle` nothing. Chrome counts the time its main
//! thread spends in scripts, in tasks and in layout (`Performance.getMetrics`, in the thread's
//! CPU time), and a `requestAnimationFrame` loop the suite puts in the page, before the page's
//! own scripts, counts the frames. A row is the time per frame, window after window: what a
//! frame costs from the browser handing it to wasm to the DOM changed. The probe's loop is in
//! the script time of both rows alike, a few microseconds a frame, and so is the suite reading
//! the frame count, once a window.
//!
//! The page lays out the same whatever vertigo does, so `layout_us` moves with the machine
//! alone - by up to 15% between two runs of one build, with the CPU's clock: the other columns
//! are read against it.
//!
//! A reporter, not a perf gate: it asserts only that the app ran and that frames came.

mod common;

use std::{collections::BTreeMap, time::Duration};

use fantoccini_tests::{Ctx, TestResult};
use serde_json::json;
use vertigo_bench_report::{Artifact, Meta, Metric, Row, Run, Suite, now_unix};
use vertigo_testing::thirtyfour::WebDriver;

/// Must differ from the other suites' ports: cargo may run the test binaries concurrently.
const PORT: u16 = 5563;
/// Must differ too: `build::run` starts by wiping its dest dir.
const DEST_DIR: &str = "./build-frame-bench";

/// Before measuring, as the browser tiers the wasm and the scripts up in the first frames.
const WARMUP: Duration = Duration::from_secs(2);
const WINDOW: Duration = Duration::from_secs(1);
const WINDOWS: usize = 10;

const SUITE: Suite = Suite {
    kind: "vertigo-frame-bench",
    dir: "frame",
    title: "animation frames of a page, WASM in a browser",
    metrics: &[
        Metric {
            name: "script_us",
            unit: "us",
            floor: 2.0,
        },
        Metric {
            name: "task_us",
            unit: "us",
            floor: 5.0,
        },
        Metric {
            name: "layout_us",
            unit: "us",
            floor: 2.0,
        },
    ],
    headline: "script_us",
    counters: &[],
    // Per-frame means over a second each, on a browser main thread with GC and the compositor
    // in the way: as wide as the other browser suites' band.
    noise_band_pct: 5.0,
    instability_ratio: 1.5,
    instability_floor: 10.0,
    baseline_env: "VERTIGO_FRAME_BENCH_BASELINE",
    label_env: "VERTIGO_FRAME_BENCH_LABEL",
};

/// Counts the frames, from before the page's own scripts run.
const PROBE: &str = "window.__benchFrames = 0;
    const benchFrame = () => {
        window.__benchFrames += 1;
        requestAnimationFrame(benchFrame);
    };
    requestAnimationFrame(benchFrame);";

struct Page {
    key: &'static str,
    path: &'static str,
    /// True in the page once the app runs.
    running: &'static str,
}

const PAGES: &[Page] = &[
    Page {
        key: "text",
        path: "/",
        running: "/Frames: [1-9]/.test(document.body.textContent)",
    },
    Page {
        key: "idle",
        path: "/idle",
        running: "document.body.textContent.includes('Idle: running')",
    },
];

/// One page's times per frame, a sample a window.
struct Measured {
    key: &'static str,
    frames: u64,
    script_us: Vec<f64>,
    task_us: Vec<f64>,
    layout_us: Vec<f64>,
}

#[tokio::test]
#[ignore]
async fn frame_bench() -> TestResult {
    // Go to project root
    let _ = std::env::set_current_dir("..");

    println!("Building {}", common::PACKAGE);
    common::build_app(DEST_DIR, false)?;

    println!("Spawning vertigo serve on port {PORT}");
    let server = common::Server::start(DEST_DIR, PORT, false, false).await?;

    let driver = common::browser(1280, 800).await?;
    let measured = measure(&driver).await;
    let user_agent = common::user_agent(&driver).await.unwrap_or_default();
    driver.quit().await.ctx("closing the browser")?;
    drop(server);
    let pages = measured?;

    // --- the report ---------------------------------------------------------

    let mut meta = Meta::collect();
    meta.user_agent = user_agent;
    let label = meta.label_for(&SUITE, meta.label_sha());
    let frames: u64 = pages.iter().map(|page| page.frames).sum();

    let run = Run::new(&SUITE, meta, label)
        .artifacts(Artifact::scan("frame-bench", DEST_DIR)?)
        .header_line(format!(
            "frames    : {frames} counted, {WINDOWS} windows of {} ms a page",
            WINDOW.as_millis()
        ))
        .harness("windows", WINDOWS)
        .harness("window_ms", WINDOW.as_millis() as u64)
        .harness("warmup_ms", WARMUP.as_millis() as u64)
        .harness("viewport", "1280x800")
        .rows(pages.iter().map(Measured::to_row).collect());

    run.print();

    let path = run.write_and_compare(now_unix())?;

    // --- assertions: only what is machine-independent -----------------------

    for page in &pages {
        for script_us in &page.script_us {
            assert!(
                script_us.is_finite() && *script_us > 0.0,
                "{}: implausible script time {script_us}us a frame",
                page.key
            );
        }
    }

    // Last, and only on the way out: `latest.json` is what the next `-compare` subtracts
    // against by default, so a run that failed the gates above must not become one.
    run.promote_to_latest(&path)?;

    Ok(())
}

async fn measure(driver: &WebDriver) -> TestResult<Vec<Measured>> {
    common::cdp(
        driver,
        "Page.addScriptToEvaluateOnNewDocument",
        json!({ "source": PROBE }),
    )
    .await?;

    let mut pages = Vec::new();
    for page in PAGES {
        let url = format!("http://127.0.0.1:{PORT}{}", page.path);
        println!("Measuring {url}");
        driver
            .goto(url.as_str())
            .await
            .ctx(format!("opening {url}"))?;
        common::wait_until(driver, page.running, common::BOOT_LIMIT).await?;
        tokio::time::sleep(WARMUP).await;

        common::cdp(
            driver,
            "Performance.enable",
            json!({ "timeDomain": "threadTicks" }),
        )
        .await?;
        let measured = windows(driver, page.key).await;
        common::cdp(driver, "Performance.disable", json!({})).await?;
        pages.push(measured?);
    }
    Ok(pages)
}

async fn windows(driver: &WebDriver, key: &'static str) -> TestResult<Measured> {
    let mut measured = Measured {
        key,
        frames: 0,
        script_us: Vec::new(),
        task_us: Vec::new(),
        layout_us: Vec::new(),
    };

    let (mut frames_before, mut metrics_before) = (frames(driver).await?, metrics(driver).await?);
    for _ in 0..WINDOWS {
        tokio::time::sleep(WINDOW).await;
        let (frames_after, metrics_after) = (frames(driver).await?, metrics(driver).await?);

        let counted = frames_after.saturating_sub(frames_before);
        if counted == 0 {
            return Err(format!("{key}: no frame came in {WINDOW:?}").into());
        }
        let per_frame = |name: &str| -> TestResult<f64> {
            let before = metrics_before
                .get(name)
                .ctx(format!("no {name} in the metrics"))?;
            let after = metrics_after
                .get(name)
                .ctx(format!("no {name} in the metrics"))?;
            Ok((after - before) * 1_000_000.0 / counted as f64)
        };

        measured.script_us.push(per_frame("ScriptDuration")?);
        measured.task_us.push(per_frame("TaskDuration")?);
        measured.layout_us.push(per_frame("LayoutDuration")?);
        measured.frames += counted;

        frames_before = frames_after;
        metrics_before = metrics_after;
    }
    Ok(measured)
}

async fn frames(driver: &WebDriver) -> TestResult<u64> {
    common::js(driver, "return window.__benchFrames;")
        .await?
        .as_u64()
        .ctx("the frame count of the probe")
}

/// Chrome's counters of the page, the durations in seconds.
async fn metrics(driver: &WebDriver) -> TestResult<BTreeMap<String, f64>> {
    let value = common::cdp(driver, "Performance.getMetrics", json!({})).await?;
    let list = value["metrics"]
        .as_array()
        .ctx("Performance.getMetrics gave no metrics")?;

    Ok(list
        .iter()
        .filter_map(|metric| {
            Some((
                metric["name"].as_str()?.to_string(),
                metric["value"].as_f64()?,
            ))
        })
        .collect())
}

impl Measured {
    fn to_row(&self) -> Row {
        Row::new(self.key)
            .samples(self.script_us.len())
            .metric("script_us", self.script_us.clone())
            .metric("task_us", self.task_us.clone())
            .metric("layout_us", self.layout_us.clone())
    }
}
