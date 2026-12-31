//! Support shared by the browser test binaries.

use std::error::Error;
use std::fmt::Display;

use vertigo_testing::{
    Settings,
    thirtyfour::{ChromeCapabilities, WebDriver, manager::BrowserKind},
};

pub type TestResult<T = ()> = Result<T, Box<dyn Error>>;

/// Attaches a description of the step to a failure.
///
/// These tests used to say what went wrong through `expect` messages. Propagating with `?`
/// instead would leave only the bare driver error - `no such element`, with no hint which of a
/// thousand lines produced it - so the message is kept and prefixed onto the error.
pub trait Ctx<T> {
    fn ctx(self, what: impl Display) -> TestResult<T>;
}

impl<T, E: Display> Ctx<T> for Result<T, E> {
    fn ctx(self, what: impl Display) -> TestResult<T> {
        self.map_err(|err| format!("{what}: {err}").into())
    }
}

impl<T> Ctx<T> for Option<T> {
    fn ctx(self, what: impl Display) -> TestResult<T> {
        self.ok_or_else(|| what.to_string().into())
    }
}

/// What `work` returns in a Chrome opened for a benchmark. The browser is closed whatever happens
/// in `work`, a panic included. It is set up by `caps` alone: the settings the harness gives the
/// sessions of the `basic` and `demo` suites could change what is measured.
///
/// The chromedriver is found as in those suites. One matching the installed Chrome is started for
/// the session, on a free port, and stopped with it; it is downloaded the first time.
/// `E2E_CHROMEDRIVER=<path>` has another one started, `E2E_WEBDRIVER=<url>` uses a running one.
pub async fn with_chrome<T>(
    caps: ChromeCapabilities,
    work: impl AsyncFnOnce(&WebDriver) -> TestResult<T>,
) -> TestResult<T> {
    let settings = Settings::from_env(env!("CARGO_MANIFEST_DIR"))?;

    let driver = match settings.webdriver {
        Some(url) => WebDriver::new(url.as_str(), caps)
            .await
            .ctx(format!("can't start Chrome through the WebDriver at {url}"))?,
        None => {
            let mut session = WebDriver::managed(caps);
            if let Some(chromedriver) = settings.chromedriver {
                session = session.driver_binary(BrowserKind::Chrome, chromedriver);
            }
            session
                .await
                .ctx("can't start Chrome through chromedriver")?
        }
    };

    // Not left to `Drop`: it blocks the thread until its request is answered, and in the suites'
    // one-thread runtime nothing can send that. It gives up after two minutes and leaves Chrome open.
    Ok(driver
        .run_and_quit(async |driver| work(&driver).await)
        .await?)
}
