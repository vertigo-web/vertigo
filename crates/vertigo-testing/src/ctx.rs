//! What a browser test gets: a Chrome session plus helpers that know how a vertigo app
//! behaves.

use std::{
    ops::Deref,
    path::PathBuf,
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, anyhow, bail, ensure};
use serde_json::Value;
use thirtyfour::{BrowserLogEntry, By, Key, WebDriver, WebElement, prelude::ElementQueryable};

use crate::env::{BOOT_WAIT, Env, POLL, WAIT};

/// Wraps `getContext`, so that WebGL contexts are made with `preserveDrawingBuffer`, once a page,
/// see [`Ctx::preserve_drawing_buffers`].
const PRESERVE_DRAWING_BUFFERS: &str = r#"(() => {
    const prototype = HTMLCanvasElement.prototype;
    const getContext = prototype.getContext;
    if (getContext.preservesDrawingBuffers) {
        return;
    }
    const preserving = function (type, attributes, ...rest) {
        return type === 'webgl' || type === 'webgl2'
            ? getContext.call(this, type, { ...attributes, preserveDrawingBuffer: true }, ...rest)
            : getContext.call(this, type, attributes, ...rest);
    };
    preserving.preservesDrawingBuffers = true;
    prototype.getContext = preserving;
})();"#;

pub struct Ctx<E> {
    pub env: Arc<E>,
    pub driver: WebDriver,
    /// Name of the test, as the runner lists it.
    pub name: String,
    allowed_console: Arc<Mutex<Vec<String>>>,
}

impl<E> Clone for Ctx<E> {
    fn clone(&self) -> Self {
        Self {
            env: self.env.clone(),
            driver: self.driver.clone(),
            name: self.name.clone(),
            allowed_console: self.allowed_console.clone(),
        }
    }
}

impl<E> Deref for Ctx<E> {
    type Target = WebDriver;

    fn deref(&self) -> &WebDriver {
        &self.driver
    }
}

/// What hydration reported about itself (`window.__vertigo_hydration`).
#[derive(Debug, Clone, Copy)]
pub struct HydrationReport {
    pub root_found: bool,
    pub matched: u64,
    pub hydratable: u64,
    pub skipped: u64,
    pub total: u64,
    /// Server-rendered elements hydration removed, as nothing in the browser's tree took them.
    /// `matched == hydratable` can hold while the server's markup goes, so a check of complete
    /// hydration needs this too. `None` from a vertigo that doesn't report it.
    pub discarded: Option<u64>,
}

impl<E: Env> Ctx<E> {
    pub(crate) fn new(env: Arc<E>, driver: WebDriver, name: &str) -> Self {
        Self {
            env,
            driver,
            name: name.to_string(),
            allowed_console: Default::default(),
        }
    }

    pub fn url(&self, path: &str) -> String {
        self.env.url(path)
    }

    /// Loads `path` and waits for the app to take over the server-rendered page.
    pub async fn open(&self, path: &str) -> Result<()> {
        self.driver.goto(self.url(path)).await?;
        self.wait_booted().await
    }

    /// Reloads the page, waits for the new document to replace the old one and for its app to
    /// start.
    pub async fn reload(&self) -> Result<()> {
        self.mark_document().await?;
        self.driver.refresh().await?;
        self.wait_for_new_document().await
    }

    /// Waits for a document other than the one `mark_document` marked to replace it, and for
    /// its app to start.
    pub async fn wait_for_new_document(&self) -> Result<()> {
        self.wait_for("a new document", async || {
            let old = self.js("return window.__e2eDocument === true").await?;
            Ok((old == Value::Bool(false)).then_some(()))
        })
        .await?;
        self.wait_booted().await
    }

    /// Until the WASM app mounts, the server-rendered page doesn't react to clicks or typing
    /// the way the app does, so tests interact with a page only after this. Hydration
    /// publishes its report when the first DOM batch of the app arrives. It waits up to
    /// [`BOOT_WAIT`], as the browser downloads and compiles the wasm first.
    pub async fn wait_booted(&self) -> Result<()> {
        poll_until(
            BOOT_WAIT,
            "the app to start (window.__vertigo_hydration)",
            async || {
                let booted = self.js("return window.__vertigo_hydration != null").await?;
                Ok((booted == Value::Bool(true)).then_some(()))
            },
        )
        .await
    }

    /// Polls `check` until it returns a value. Errors count as "not yet" (an element vertigo
    /// replaced in the meantime is stale) until the time limit [`WAIT`] passes.
    pub async fn wait_for<T>(
        &self,
        what: &str,
        check: impl AsyncFnMut() -> Result<Option<T>>,
    ) -> Result<T> {
        poll_until(WAIT, what, check).await
    }

    pub async fn js(&self, script: &str) -> Result<Value> {
        self.js_with(script, vec![]).await
    }

    pub async fn js_with(&self, script: &str, args: Vec<Value>) -> Result<Value> {
        let ret = self
            .driver
            .execute(script, args)
            .await
            .with_context(|| format!("script failed: {script}"))?;
        Ok(ret.json().clone())
    }

    /// Has every WebGL context made from now on, in this page and in those loaded after it,
    /// keep what was drawn after the browser shows it (`preserveDrawingBuffer`), whatever the app
    /// asked for. The test can then read the picture back whenever it looks (`drawImage`,
    /// `toDataURL`, `readPixels`), without the app keeping it for tests only. Drawing gets a little
    /// slower. A context made before keeps its attributes: call this before the canvas gets one.
    ///
    /// WebGPU canvases have nothing of the kind: they are read from screenshots.
    pub async fn preserve_drawing_buffers(&self) -> Result<()> {
        self.driver
            .cdp()
            .send_raw(
                "Page.addScriptToEvaluateOnNewDocument",
                serde_json::json!({ "source": PRESERVE_DRAWING_BUFFERS }),
            )
            .await
            .context("can't have the pages loaded later preserve their drawing buffers")?;
        self.js(PRESERVE_DRAWING_BUFFERS).await?;
        Ok(())
    }

    /// Visible text of the page, with whitespace normalized.
    pub async fn page_text(&self) -> Result<String> {
        let text = self.js("return document.body.innerText").await?;
        Ok(normalize(text.as_str().unwrap_or_default()))
    }

    pub async fn wait_for_text(&self, text: &str) -> Result<()> {
        let text = normalize(text);
        self.wait_for(&format!("text {text:?}"), async || {
            Ok(self.page_text().await?.contains(&text).then_some(()))
        })
        .await
    }

    pub async fn wait_for_no_text(&self, text: &str) -> Result<()> {
        let text = normalize(text);
        self.wait_for(&format!("text {text:?} to disappear"), async || {
            Ok((!self.page_text().await?.contains(&text)).then_some(()))
        })
        .await
    }

    /// First match; waits for it to appear.
    pub async fn find(&self, by: By) -> Result<WebElement> {
        Ok(self.driver.query(by).first().await?)
    }

    /// All matches at the moment, without waiting.
    pub async fn find_all(&self, by: By) -> Result<Vec<WebElement>> {
        Ok(self.driver.find_all(by).await?)
    }

    pub async fn wait_for_none(&self, by: By) -> Result<()> {
        self.wait_for(&format!("no {by}"), async || {
            Ok(self.find_all(by.clone()).await?.is_empty().then_some(()))
        })
        .await
    }

    pub async fn testid(&self, id: &str) -> Result<WebElement> {
        self.find(By::Testid(id)).await
    }

    /// First `tag` whose whole text is `text`. The client splits adjacent texts into separate
    /// nodes while SSR merges them, so this compares the element's normalized text, not its
    /// text nodes.
    pub async fn by_text(&self, tag: &str, text: &str) -> Result<WebElement> {
        self.find(By::XPath(format!(
            "//{tag}[normalize-space(.)={}]",
            xpath_literal(text)
        )))
        .await
    }

    pub async fn click_link(&self, text: &str) -> Result<()> {
        self.by_text("a", text).await?.click().await?;
        Ok(())
    }

    /// Normalized text of the first match.
    pub async fn text_of(&self, by: By) -> Result<String> {
        Ok(normalize(&self.find(by).await?.text().await?))
    }

    /// Waits until the first match has exactly the `expected` text.
    pub async fn wait_for_text_of(&self, by: By, expected: &str) -> Result<()> {
        let expected = normalize(expected);
        let mut last = None;
        self.wait_for(&format!("{by} with text {expected:?}"), async || {
            let text = self.text_of(by.clone()).await?;
            let matches = text == expected;
            last = Some(text);
            Ok(matches.then_some(()))
        })
        .await
        .with_context(|| format!("last text: {last:?}"))
    }

    /// Texts of all current matches.
    pub async fn texts(&self, by: By) -> Result<Vec<String>> {
        let mut texts = Vec::new();
        for element in self.find_all(by).await? {
            texts.push(normalize(&element.text().await?));
        }
        Ok(texts)
    }

    /// For each current match of `xpath`, the texts of its child elements. Read by one script,
    /// so vertigo can't replace a node halfway through.
    pub async fn children_texts(&self, xpath: &str) -> Result<Vec<Vec<String>>> {
        let value = self
            .js_with(
                "const found = document.evaluate(arguments[0], document, null,
                     XPathResult.ORDERED_NODE_SNAPSHOT_TYPE, null);
                 const texts = [];
                 for (let i = 0; i < found.snapshotLength; i++) {
                     texts.push(Array.from(found.snapshotItem(i).children, child => child.innerText));
                 }
                 return texts;",
                vec![Value::String(xpath.to_string())],
            )
            .await?;
        let texts: Vec<Vec<String>> = serde_json::from_value(value)?;
        Ok(texts
            .into_iter()
            .map(|texts| texts.iter().map(|text| normalize(text)).collect())
            .collect())
    }

    /// Hrefs of all current matches, as written in the markup.
    pub async fn hrefs(&self, css: &str) -> Result<Vec<String>> {
        let hrefs = self
            .js_with(
                "return [...document.querySelectorAll(arguments[0])].map(a => a.getAttribute('href'))",
                vec![css.into()],
            )
            .await?;
        Ok(serde_json::from_value(hrefs)?)
    }

    /// Replaces the value of a field the way a user does. WebDriver's `clear()` doesn't send an
    /// `input` event, so vertigo would keep the old value.
    ///
    /// Selects all with the keyboard, in the same `send_keys` as the rest: chromedriver moves the
    /// caret to the end before typing into a field it takes for unfocused, which a field of a
    /// window without the system focus is (with `E2E_HEADLESS=0`, the windows of parallel tests
    /// take it from each other). A selection made earlier would be gone.
    pub async fn retype(&self, element: &WebElement, text: &str) -> Result<()> {
        let select_all = if cfg!(target_os = "macos") {
            Key::Command
        } else {
            Key::Control
        };
        element.click().await?;
        element
            .send_keys(select_all + "a" + Key::Null + Key::Backspace + text)
            .await?;
        Ok(())
    }

    pub async fn value(&self, element: &WebElement) -> Result<String> {
        Ok(element.prop("value").await?.unwrap_or_default())
    }

    /// Waits until the first match is a field with the `expected` value.
    pub async fn wait_for_value(&self, by: By, expected: &str) -> Result<()> {
        let mut last = None;
        self.wait_for(&format!("{by} with value {expected:?}"), async || {
            let value = self.value(&self.find(by.clone()).await?).await?;
            let matches = value == expected;
            last = Some(value);
            Ok(matches.then_some(()))
        })
        .await
        .with_context(|| format!("last value: {last:?}"))
    }

    /// Waits until the first match is shown or hidden (`display`, `visibility`, size).
    pub async fn wait_for_displayed(&self, by: By, displayed: bool) -> Result<()> {
        let state = if displayed { "shown" } else { "hidden" };
        self.wait_for(&format!("{by} to be {state}"), async || {
            let element = self.find(by.clone()).await?;
            Ok((element.is_displayed().await? == displayed).then_some(()))
        })
        .await
    }

    /// Computed style `property` (in CSS spelling, f. ex. `font-weight`) of `element`.
    pub async fn style(&self, element: &WebElement, property: &str) -> Result<String> {
        let value = self
            .js_with(
                "return getComputedStyle(arguments[0]).getPropertyValue(arguments[1])",
                vec![element.to_json()?, Value::String(property.to_string())],
            )
            .await?;
        value
            .as_str()
            .map(str::to_string)
            .with_context(|| format!("no style {property}: {value}"))
    }

    /// Path and query of the current URL.
    pub async fn path(&self) -> Result<String> {
        let url = self.driver.current_url().await?;
        Ok(match url.query() {
            Some(query) => format!("{}?{query}", url.path()),
            None => url.path().to_string(),
        })
    }

    pub async fn wait_for_path(&self, expected: &str) -> Result<()> {
        self.wait_for(&format!("the URL to become {expected}"), async || {
            Ok((self.path().await? == expected).then_some(()))
        })
        .await
    }

    pub async fn wait_for_title(&self, expected: &str) -> Result<()> {
        self.wait_for(&format!("the title to become {expected:?}"), async || {
            Ok((self.driver.title().await? == expected).then_some(()))
        })
        .await
    }

    /// Marks the current document; `assert_same_document` then tells navigation inside the
    /// app from a full page load.
    pub async fn mark_document(&self) -> Result<()> {
        self.js("window.__e2eDocument = true").await?;
        Ok(())
    }

    pub async fn assert_same_document(&self) -> Result<()> {
        let same = self.js("return window.__e2eDocument === true").await?;
        ensure!(
            same == Value::Bool(true),
            "the browser loaded a new document instead of navigating in the app"
        );
        Ok(())
    }

    pub async fn scroll_y(&self) -> Result<f64> {
        let y = self.js("return window.scrollY").await?;
        y.as_f64().context("scrollY is not a number")
    }

    pub async fn hydration_report(&self) -> Result<HydrationReport> {
        let raw = self.js("return window.__vertigo_hydration ?? null").await?;
        ensure!(!raw.is_null(), "the page published no hydration report");

        let number = |name: &str| {
            raw.get(name)
                .and_then(Value::as_u64)
                .with_context(|| format!("no numeric {name:?} in {raw}"))
        };
        Ok(HydrationReport {
            root_found: raw.get("rootFound").and_then(Value::as_bool) == Some(true),
            matched: number("matched")?,
            hydratable: number("hydratable")?,
            skipped: number("skipped")?,
            total: number("total")?,
            discarded: raw.get("discarded").and_then(Value::as_u64),
        })
    }

    /// Waits for a `window.confirm`/`alert`, checks its text and answers it.
    pub async fn answer_dialog(&self, expected: &str, accept: bool) -> Result<()> {
        let text = self
            .wait_for("a dialog", async || {
                Ok(self.driver.get_alert_text().await.ok())
            })
            .await?;
        ensure!(
            text == expected,
            "dialog says {text:?}, expected {expected:?}"
        );
        if accept {
            self.driver.accept_alert().await?;
        } else {
            self.driver.dismiss_alert().await?;
        }
        Ok(())
    }

    /// Console errors (SEVERE entries) containing `pattern` don't fail the test.
    pub fn allow_console(&self, pattern: &str) {
        self.allowed_console
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(pattern.to_string());
    }

    /// Runs after the test body: fails the test on console errors or a dialog left open and,
    /// on any failure, saves a screenshot, the page source and the console log.
    pub(crate) async fn finish(&self, result: Result<()>) -> Result<()> {
        let dialog = self.driver.get_alert_text().await.ok();
        if dialog.is_some() {
            let _ = self.driver.dismiss_alert().await;
        }
        let logs = self.driver.browser_log().await.unwrap_or_default();

        let result = result.and_then(|()| {
            if let Some(text) = dialog {
                bail!("the test left a dialog open: {text:?}");
            }
            self.check_console(&logs)
        });

        match result {
            Ok(()) => Ok(()),
            Err(err) => {
                let dir = self.save_artifacts(&err, &logs).await;
                Err(anyhow!(
                    "{err:?}\n\nscreenshot, page and console log: {}",
                    dir.display()
                ))
            }
        }
    }

    fn check_console(&self, logs: &[BrowserLogEntry]) -> Result<()> {
        let allowed = self
            .allowed_console
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let errors: Vec<&str> = logs
            .iter()
            .filter(|entry| entry.level == "SEVERE")
            .map(|entry| entry.message.as_str())
            .filter(|message| !allowed.iter().any(|pattern| message.contains(pattern)))
            .collect();

        ensure!(
            errors.is_empty(),
            "the browser console reported {} error(s):\n  {}",
            errors.len(),
            errors.join("\n  ")
        );
        Ok(())
    }

    async fn save_artifacts(&self, err: &anyhow::Error, logs: &[BrowserLogEntry]) -> PathBuf {
        let dir = self
            .env
            .work_dir
            .join("artifacts")
            .join(self.name.replace("::", "__"));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);

        if let Ok(png) = self.driver.screenshot_as_png().await {
            let _ = std::fs::write(dir.join("screenshot.png"), png);
        }
        if let Ok(source) = self.driver.source().await {
            let _ = std::fs::write(dir.join("page.html"), source);
        }
        let url = match self.driver.current_url().await {
            Ok(url) => url.to_string(),
            Err(err) => format!("(unknown: {err})"),
        };
        let _ = std::fs::write(dir.join("error.txt"), format!("{url}\n\n{err:?}\n"));
        let console: String = logs
            .iter()
            .map(|entry| format!("{} {}\n", entry.level, entry.message))
            .collect();
        let _ = std::fs::write(dir.join("console.log"), console);

        dir
    }
}

/// Collapses whitespace, non-breaking spaces included.
pub fn normalize(text: &str) -> String {
    text.split(|c: char| c.is_whitespace())
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Quotes `text` as an XPath string literal.
pub fn xpath_literal(text: &str) -> String {
    if !text.contains('\'') {
        format!("'{text}'")
    } else if !text.contains('"') {
        format!("\"{text}\"")
    } else {
        let parts: Vec<String> = text.split('\'').map(|part| format!("'{part}'")).collect();
        format!("concat({})", parts.join(", \"'\", "))
    }
}

/// Polls `check` every [`POLL`] until it returns a value, for `limit` at most. Errors count as
/// "not yet" until then, and the last one is kept in the error of the time out.
async fn poll_until<T>(
    limit: Duration,
    what: &str,
    mut check: impl AsyncFnMut() -> Result<Option<T>>,
) -> Result<T> {
    let deadline = Instant::now() + limit;
    loop {
        let result = check().await;
        let timed_out = Instant::now() > deadline;
        match result {
            Ok(Some(value)) => return Ok(value),
            Ok(None) if timed_out => bail!("timed out waiting for {what}"),
            Err(err) if timed_out => {
                return Err(err.context(format!("timed out waiting for {what}")));
            }
            _ => tokio::time::sleep(POLL).await,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use anyhow::{Result, anyhow, bail};

    use super::{normalize, poll_until, xpath_literal};
    use crate::env::{BOOT_WAIT, WAIT};

    fn block_on<T>(future: impl Future<Output = T>) -> Result<T> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()?;
        Ok(runtime.block_on(future))
    }

    #[test]
    fn the_app_has_longer_to_start_than_an_element_to_show() {
        assert!(BOOT_WAIT > WAIT);
    }

    #[test]
    fn polling_gives_the_value_once_it_is_there() -> Result<()> {
        let mut checks = 0;
        let value = block_on(poll_until(
            Duration::from_secs(5),
            "the third check",
            async || {
                checks += 1;
                Ok((checks == 3).then_some("there"))
            },
        ))??;
        assert_eq!(value, "there");
        assert_eq!(checks, 3);
        Ok(())
    }

    #[test]
    fn polling_gives_up_after_its_own_limit() -> Result<()> {
        let limit = Duration::from_millis(300);
        let started = Instant::now();
        let Err(error) = block_on(poll_until(limit, "nothing", async || Ok(None::<()>)))? else {
            bail!("nothing ever comes, yet polling gave a value");
        };
        assert_eq!(error.to_string(), "timed out waiting for nothing");
        assert!(started.elapsed() >= limit);
        assert!(started.elapsed() < WAIT);
        Ok(())
    }

    #[test]
    fn polling_keeps_the_last_error_when_it_gives_up() -> Result<()> {
        let Err(error) = block_on(poll_until(
            Duration::from_millis(200),
            "a fresh element",
            async || Err::<Option<()>, _>(anyhow!("stale element")),
        ))?
        else {
            bail!("the element stays stale, yet polling gave a value");
        };
        assert_eq!(error.to_string(), "timed out waiting for a fresh element");
        assert_eq!(error.root_cause().to_string(), "stale element");
        Ok(())
    }

    #[test]
    fn normalize_collapses_whitespace() {
        assert_eq!(normalize("  a \n\t b\u{a0}c  "), "a b c");
        assert_eq!(normalize(""), "");
    }

    #[test]
    fn xpath_literal_quotes() {
        assert_eq!(xpath_literal("plain"), "'plain'");
        assert_eq!(xpath_literal("it's"), "\"it's\"");
        assert_eq!(
            xpath_literal("it's \"x\""),
            "concat('it', \"'\", 's \"x\"')"
        );
    }
}
