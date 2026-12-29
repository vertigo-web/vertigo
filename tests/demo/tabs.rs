//! One function per demo tab: assert its landmarks, work its controls, assert what changed.
//!
//! # Selecting things
//!
//! The demo carries no test attributes on purpose - it doubles as documentation of idiomatic
//! vertigo. Everything here is therefore found by visible text or by structure, and every
//! selector is spelled once so a renamed label is a one-line fix.
//!
//! # Navigating
//!
//! Always by clicking the menu, never with `goto`. `hydrateLink` intercepts clicks on
//! same-origin `<a href>` and pushes history client-side; a `goto` is a full page load, which
//! runs SSR for that route.
//!
//! By the same token, links that leave the site must not be clicked: `hydrateLink` ignores
//! `http://` and `https://`, so the YouTube link on Game Of Life and the first link inside the
//! SVG would navigate the browser away from the app.

use std::path::PathBuf;

use vertigo_testing::{prelude::*, thirtyfour::WebElement};

use crate::{
    Ctx,
    helpers::{check_eq, click_by_text, count, find_all, find_by_text, wait_for_count},
};

/// Menu labels, in `Route::label()` order. Also the list the test walks.
pub const TABS: &[&str] = &[
    "Home",
    "Counters",
    "Styling",
    "Sudoku",
    "Input",
    "Game Input",
    "Audio",
    "Image",
    "Github Explorer",
    "Game Of Life",
    "Chat",
    "Fetch",
    "Drop File",
    "Upload",
    "Driver",
    "JS Api Access",
    "List",
    "Lazy List",
    "WS Collection",
    "Svg",
    "Paint",
    "WebGL",
    "WebGPU",
];

/// Click a menu entry and wait for the tab to show something of its own.
pub async fn open(ctx: &Ctx, tab: &str, landmark: &str) -> Result<()> {
    println!("  -> {tab}");
    click_by_text(ctx, "a", tab).await?;
    ctx.wait_for_text(landmark).await
}

/// How many elements matching `selector` read exactly `text`.
///
/// Done in one script rather than a round-trip per element: the Sudoku grid alone puts seven
/// hundred candidate divs on the page, and asking about each individually takes minutes.
async fn count_by_text(ctx: &Ctx, selector: &str, text: &str) -> usize {
    let script = format!(
        "return Array.from(document.querySelectorAll({selector:?}))\
         .filter((node) => node.textContent.trim() === {text:?}).length;"
    );

    ctx.js(&script)
        .await
        .ok()
        .and_then(|value| value.as_u64())
        .unwrap_or(0) as usize
}

/// Every button reading `label` - for the tabs that have more than one of the same name.
async fn buttons_labelled(ctx: &Ctx, label: &str) -> Result<Vec<WebElement>> {
    let mut matching = Vec::new();

    for button in find_all(ctx, "button").await? {
        if button.text().await.unwrap_or_default().trim() == label {
            matching.push(button);
        }
    }

    Ok(matching)
}

/// Click every `<button>` on the page except those whose text is listed.
///
/// This is the "click everything clickable" sweep. It cannot be fully generic: vertigo
/// attaches click handlers with `addEventListener` and leaves no attribute behind, so the many
/// `<div on_click=..>` controls are invisible to any selector. Those are named explicitly by
/// each tab below.
async fn click_all_buttons_except(ctx: &Ctx, skip: &[&str]) -> Result<()> {
    for button in find_all(ctx, "button").await? {
        let label = button.text().await.unwrap_or_default().trim().to_string();

        if skip.iter().any(|skipped| *skipped == label) {
            continue;
        }

        // The DOM is being rebuilt under us as these fire, so a button found a moment ago can
        // be stale by now. That is not a failure - what matters is asserted afterwards.
        let _ = button.click().await;
    }

    Ok(())
}

/// Click something that opens a modal dialog, then answer it.
///
/// The harness creates sessions with `unhandledPromptBehavior: "ignore"`, so the dialog stands
/// until it is dealt with - and the click itself comes back as an error, because a command
/// cannot complete while a dialog is open. Both are expected.
async fn click_and_accept_dialog(ctx: &Ctx, label: &str, answer: Option<&str>) -> Result<String> {
    let button = find_by_text(ctx, "button", label).await?;
    let _ = button.click().await;

    let text = ctx
        .driver
        .get_alert_text()
        .await
        .with_context(|| format!("{label:?} should have opened a dialog"))?;

    if let Some(answer) = answer {
        ctx.driver
            .send_alert_text(answer)
            .await
            .context("answering the prompt failed")?;
    }

    ctx.driver
        .accept_alert()
        .await
        .context("accepting the dialog failed")?;

    Ok(text)
}

// -----------------------------------------------------------------------------------------

/// The landing page: what vertigo is, and an index of everything else.
///
/// The index is generated from `Route::ALL`, the same list the menu is built from, so the
/// assertion worth making is that the two agree - a tab reachable from the menu but missing
/// from the index would be a tab nobody is told about.
pub async fn home(ctx: &Ctx) -> Result<()> {
    open(ctx, "Home", "A reactive Real-DOM library").await?;

    // Every tab but this one has an entry, and each entry says something about it.
    for tab in TABS {
        if *tab == "Home" {
            continue;
        }

        let about = index_entry(ctx, tab)
            .await?
            .text()
            .await
            .unwrap_or_default();

        ensure!(
            about.trim().len() > tab.len() + 20,
            "the index entry for {tab:?} should say what the tab demonstrates, got {about:?}"
        );
    }

    // And the entries are links, not decoration. Reached through the entry rather than by
    // text: the menu carries an anchor for every tab too, and it comes first in the document.
    index_entry(ctx, "Svg")
        .await?
        .find(By::Css("a"))
        .await
        .context("the index entry's own link")?
        .click()
        .await
        .context("clicking the index link failed")?;

    ctx.wait_for_path("/svg")
        .await
        .context("the index link to reach /svg")?;

    click_by_text(ctx, "a", "Home").await?;
    ctx.wait_for_path("/")
        .await
        .context("and back to the index")?;

    Ok(())
}

/// The landing page's row for one tab: its link and the line describing it.
///
/// The `span` in the predicate is what separates this from the menu, which is also a `div`
/// full of anchors - one of them with the same text - and which comes first in the document.
async fn index_entry(ctx: &Ctx, tab: &str) -> Result<WebElement> {
    let xpath = format!("//div[span][a[normalize-space(text())={tab:?}]]");

    ctx.find(By::XPath(xpath))
        .await
        .with_context(|| format!("no index entry for {tab:?}"))
}

/// Four counters, their sum, and its double - one `Value` reaching three places, which is the
/// smallest end-to-end check that the reactive graph is alive.
///
/// Also the closing liveness check for the whole run, which is why it is deliberately the
/// least entangled tab there is: nothing here fetches, connects or navigates.
pub async fn counters(ctx: &Ctx) -> Result<()> {
    open(ctx, "Counters", "counter1 value").await?;

    for (n, value) in [(1, 1), (2, 2), (3, 3), (4, 4)] {
        ctx.wait_for_text(&format!("counter{n} value = {value}"))
            .await?;
    }
    ctx.wait_for_text("sum = 10").await?;

    // One write, three readers: the counter, the sum, and the sum's double - the last through
    // a `Computed` nested inside another, which is its own path through the graph.
    counter_button(ctx, 2, "up").await?;
    ctx.wait_for_text("counter2 value = 3").await?;
    ctx.wait_for_text("sum = 11").await?;
    find_by_text(ctx, "div", "22").await?;

    counter_button(ctx, 2, "down").await?;
    ctx.wait_for_text("counter2 value = 2").await?;
    ctx.wait_for_text("sum = 10").await?;

    // A handler on the outer div and one on the button inside it, the inner one calling
    // `stop_propagation`. Neither changes what is rendered, so what this asserts is that the
    // app is still standing afterwards - the console gate covers the rest.
    click_by_text(ctx, "div", "outer click").await?;
    click_by_text(ctx, "button", "Inner click").await?;

    Ok(())
}

/// What the app can ask of the environment around it.
///
/// These controls used to be loose on the Counters tab. Each now reports what it got, so the
/// assertions are about values rather than about nothing having caught fire.
pub async fn driver(ctx: &Ctx) -> Result<()> {
    open(ctx, "Driver", "Last result:").await?;

    // Round trip through the browser's cookie jar.
    click_by_text(ctx, "div", "Set cookie").await?;
    ctx.wait_for_text("set the cookie").await?;
    click_by_text(ctx, "div", "Get cookie").await?;
    ctx.wait_for_text(r#"cookie "test" = "test value""#).await?;

    // ...and through `JsJson`, which is the more interesting one: it goes out as a list and
    // has to come back as one.
    click_by_text(ctx, "div", "Set json cookie").await?;
    ctx.wait_for_text("set the json cookie").await?;
    click_by_text(ctx, "div", "Get json cookie").await?;
    for value in ["value1", "value2", "value3"] {
        ctx.wait_for_text(value).await?;
    }

    // The browser's local storage, which a reload keeps, read back and forgotten
    click_by_text(ctx, "div", "Get local storage").await?;
    ctx.wait_for_text(r#""test-stored" in local storage = None"#)
        .await?;
    click_by_text(ctx, "div", "Set local storage").await?;
    ctx.wait_for_text(r#"stored "test-stored""#).await?;
    ensure!(
        ctx.js("return localStorage.getItem('test-stored');")
            .await?
            == "kept value",
        "the browser's localStorage doesn't have the value"
    );
    click_by_text(ctx, "div", "Get local storage").await?;
    ctx.wait_for_text(r#""test-stored" in local storage = Some("kept value")"#)
        .await?;
    click_by_text(ctx, "div", "Remove local storage").await?;
    ctx.wait_for_text(r#"forgot "test-stored""#).await?;
    click_by_text(ctx, "div", "Get local storage").await?;
    ctx.wait_for_text(r#""test-stored" in local storage = None"#)
        .await?;

    click_by_text(ctx, "div", "Get timezone_offset").await?;
    ctx.wait_for_text("timezone offset = ").await?;

    click_by_text(ctx, "div", "Get random").await?;
    ctx.wait_for("a random number in the range asked for", async || {
        Ok(driver_result(ctx)
            .await
            .rsplit(" = ")
            .next()
            .and_then(|value| value.parse::<u32>().ok())
            .is_some_and(|value| (34..=100).contains(&value))
            .then_some(()))
    })
    .await?;

    // A box gives the focus back to the button that opened it once it's closed by the keyboard
    let close = open_for_focus(ctx, "Open a box", "Close the box").await?;
    close.send_keys(Key::Enter).await?;
    ctx.wait_for_none(By::XPath("//*[@aria-label='A box']"))
        .await?;
    wait_for_focus(ctx, "Open a box").await?;

    // A popup too, closed with Escape
    let in_popup = open_for_focus(ctx, "Open a popup", "In the popup").await?;
    in_popup.send_keys(Key::Escape).await?;
    ctx.wait_for_none(By::XPath("//*[@aria-label='A popup']"))
        .await?;
    wait_for_focus(ctx, "Open a popup").await?;

    // Closed by Tab, in its `on_blur`, it leaves the focus where Tab took it - on the box's
    // button after it - rather than taking it back to its own
    let in_popup = open_for_focus(ctx, "Open a popup", "In the popup").await?;
    in_popup.send_keys(Key::Tab).await?;
    ctx.wait_for_none(By::XPath("//*[@aria-label='A popup']"))
        .await?;
    wait_for_focus(ctx, "Open a box").await?;

    // The hydration panel lives here too, because `is_browser()` is driver API as much as the
    // rest of it. What hydration actually did is asserted in `ssr::hydration`.
    ctx.wait_for_text("Rendered by: browser").await?;

    // Left until last, because both leave the tab.
    click_by_text(ctx, "div", "Go to Sudoku").await?;
    ctx.wait_for_path("/sudoku").await?;

    click_by_text(ctx, "a", "Driver").await?;
    ctx.wait_for_text("Last result:").await?;

    click_by_text(ctx, "div", "History back").await?;
    ctx.wait_for_path("/sudoku")
        .await
        .context("history_back to return to /sudoku")?;

    Ok(())
}

/// Clicks the button `opener`, and waits for the focus on the button `inside` what it opened.
async fn open_for_focus(ctx: &Ctx, opener: &str, inside: &str) -> Result<WebElement> {
    ctx.find(By::XPath(format!("//button[.={opener:?}]")))
        .await?
        .click()
        .await?;
    let element = ctx
        .find(By::XPath(format!("//button[.={inside:?}]")))
        .await?;
    wait_for_focus(ctx, inside).await?;
    Ok(element)
}

/// Waits for the focus on the element with `text`.
async fn wait_for_focus(ctx: &Ctx, text: &str) -> Result<()> {
    ctx.wait_for(&format!("the focus on {text:?}"), async || {
        Ok((focused_text(ctx).await? == text).then_some(()))
    })
    .await
}

/// The text of the element with the focus.
async fn focused_text(ctx: &Ctx) -> Result<String> {
    let text = ctx
        .js("return document.activeElement.textContent.trim();")
        .await?;
    Ok(text.as_str().unwrap_or_default().to_string())
}

/// The Driver tab's "Last result" line.
async fn driver_result(ctx: &Ctx) -> String {
    const SCRIPT: &str = r#"
        const node = Array.from(document.querySelectorAll('div'))
            .find((candidate) => candidate.textContent.trim().startsWith('Last result: '));
        return node === undefined ? '' : node.textContent.trim();
    "#;

    ctx.js(SCRIPT)
        .await
        .ok()
        .and_then(|value| value.as_str().map(str::to_string))
        .unwrap_or_default()
}

/// The `up`/`down` button belonging to one counter.
///
/// Anchored on the label rather than counted, so reordering the demo does not silently point
/// this at a different counter. The label div's following sibling is the button row.
async fn counter_button(ctx: &Ctx, counter: u32, label: &str) -> Result<()> {
    let xpath = format!(
        "//div[starts-with(normalize-space(.), 'counter{counter} value')]\
         /following-sibling::div/button[normalize-space(text())='{label}']"
    );

    ctx.find(By::XPath(xpath))
        .await
        .with_context(|| format!("counter{counter}'s {label:?} button"))?
        .click()
        .await
        .with_context(|| format!("clicking counter{counter}'s {label:?}"))
}

/// Animations, the tooltip, and the tailwind classes.
///
/// The tailwind toggle earns its place beyond smoke value: `<div class="some-external-class"
/// tw={..}>` is a static class and a reactive one on the same element, which is exactly the
/// `Plain -> Merged` promotion the lazy class merger introduced. If that promotion ever drops
/// the value already written, the static class disappears here.
pub async fn styling(ctx: &Ctx) -> Result<()> {
    open(ctx, "Styling", "Label with tooltip").await?;

    let (label_left, label_width, popup_left) = tooltip_geometry(ctx).await?;
    ensure!(
        popup_left >= label_left + label_width,
        "the tooltip popup should sit past the right edge of its label; \
         label starts at {label_left} and is {label_width} wide, popup starts at {popup_left}"
    );

    ctx.wait_for_text("Spinner:").await?;
    ctx.wait_for_text("Some tailwind-styled elements").await?;
    ctx.wait_for_text("Tailwind CSS 4 test").await?;
    ctx.wait_for_text("Component Taking Tw").await?;

    let before = tw_class(ctx).await?;
    ensure!(
        before.contains("some-external-class") && before.contains("bg-green-900"),
        "the tailwind div should carry both its static class and its reactive one, got {before:?}"
    );

    click_by_text(ctx, "button", "Switch background dd").await?;

    ctx.wait_for("the tailwind background class to toggle", async || {
        Ok(tw_class(ctx).await?.contains("bg-green-500").then_some(()))
    })
    .await?;

    let after = tw_class(ctx).await?;
    ensure!(
        after.contains("some-external-class"),
        "the static class must survive a reactive class change, got {after:?}"
    );

    // The progress bar: a `bind_spawn` that ticks a `Value` up and back down, rendering one
    // span per step. Asserted as a round trip rather than on a count at any instant.
    let dots = async || count(ctx, "button span span").await;

    // The label sits in a span inside the button - the button itself owns no text - so the
    // click goes to the span and bubbles.
    click_by_text(ctx, "span", "start the progress bar").await?;
    ctx.wait_for("the progress bar to advance", async || {
        Ok((dots().await > 5).then_some(()))
    })
    .await?;
    ctx.wait_for("the progress bar to run back down", async || {
        Ok((dots().await == 0).then_some(()))
    })
    .await?;

    Ok(())
}

/// The class of the tailwind-styled div.
async fn tw_class(ctx: &Ctx) -> Result<String> {
    Ok(ctx
        .find(By::Css("div.some-external-class"))
        .await
        .context("the tailwind div kept its static class")?
        .attr("class")
        .await
        .context("reading class failed")?
        .unwrap_or_default())
}

/// Where the tooltip's label and popup are: `(label left, label width, popup left)`.
///
/// The popup is `visibility: hidden` until hovered, which still reserves its box - so its
/// position is readable without having to drive a hover.
async fn tooltip_geometry(ctx: &Ctx) -> Result<(f64, f64, f64)> {
    const SCRIPT: &str = r#"
        const popup = Array.from(document.querySelectorAll('span'))
            .find((node) => node.textContent.trim() === 'This is content of the tooltip');
        if (!popup) { return null; }
        const label = popup.parentElement.getBoundingClientRect();
        return [label.left, label.width, popup.getBoundingClientRect().left];
    "#;

    let values = ctx
        .js(SCRIPT)
        .await?
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|value| value.as_f64())
        .collect::<Vec<_>>();

    match values.as_slice() {
        [label_left, label_width, popup_left] => Ok((*label_left, *label_width, *popup_left)),
        _ => bail!("could not measure the tooltip; got {values:?}"),
    }
}

/// An empty 9x9 board, with and without the solver's hints.
///
/// The two modes are different enough to be worth walking separately. With hints on, setting a
/// cell propagates through the solver and withdraws that candidate from the cell's peers - a
/// fan-out no other tab produces, one write and dozens of re-renders. With them off the cells
/// offer every digit and say nothing, which is the only way to enter something illegal.
pub async fn sudoku(ctx: &Ctx) -> Result<()> {
    open(ctx, "Sudoku", "Easy").await?;

    let fives = async || count_by_text(ctx, "div", "5").await;

    // Hints start off.
    ctx.wait_for_text("Hints: off").await?;
    ctx.wait_for_text("Empty board").await?;
    check_eq(filled_cells(ctx).await?, 0, "the board starts empty")?;
    check_eq(
        fives().await,
        81,
        "with the hints off every cell should offer a 5, possible or not",
    )?;

    // Nothing the solver knows is on show, so a digit it would rule out can still be entered.
    // That is the only route to a conflict: with hints on, the only digits a cell offers are
    // the ones that are still legal in it.
    let board_at = board_left(ctx).await?;

    click_digit(ctx, "5", 0).await?;
    ctx.wait_for_text("1 of 81 filled").await?;

    // The next cell still offering a 5 is the one beside it, in the same 3x3 block.
    click_digit(ctx, "5", 0).await?;
    ctx.wait_for_text("Conflict: a digit repeats").await?;

    // That message is much wider than the counts it replaces, and it sits in the panel beside
    // the board. The panel is a fixed width so the board cannot be pushed sideways by it.
    check_eq(
        board_left(ctx).await?,
        board_at,
        "the board should stay put while the status message is a wide one",
    )?;

    click_by_text(ctx, "button", "Clear").await?;
    ctx.wait_for_text("Empty board").await?;
    check_eq(
        board_left(ctx).await?,
        board_at,
        "...and be back where it started once the message goes",
    )?;

    // Hints on, and now the solver drives what an empty cell shows.
    click_by_text(ctx, "div", "Hints: off").await?;
    ctx.wait_for_text("Hints: on").await?;

    let before = fives().await;
    check_eq(
        before,
        81,
        "an empty board should offer the candidate 5 in all 81 cells",
    )?;

    click_digit(ctx, "5", 0).await?;

    ctx.wait_for(
        "the solver to withdraw 5 from that cell's peers",
        async || Ok((fives().await < before).then_some(())),
    )
    .await?;

    // The status line is a second `Computed` over the same 81 cells, so it agreeing with what
    // was rendered is two independent readings of one write.
    ctx.wait_for_text("1 of 81 filled").await?;

    // A value the player entered can be taken back off, and carries the "X" that does it.
    check_eq(
        count_by_text(ctx, "div", "X").await,
        1,
        "an entered value should offer its delete control",
    )?;

    click_by_text(ctx, "button", "Clear").await?;
    ctx.wait_for("Clear to restore every candidate", async || {
        Ok((fives().await == before).then_some(()))
    })
    .await?;
    ctx.wait_for_text("Empty board").await?;

    // The three example boards. Each used to be a `log::info!` and nothing else.
    //
    // Every one of them writes all 81 cells, blanks included, so the count after a load is
    // that board's own given count and never anything left over from the board before it -
    // which is why these run back to back with no Clear in between.
    for (label, givens) in [("Easy", 36), ("Medium", 30), ("Hard", 23)] {
        click_by_text(ctx, "button", label).await?;

        ctx.wait_for(
            &format!("{label} to put {givens} givens on the board"),
            async || Ok((filled_cells(ctx).await? == givens).then_some(())),
        )
        .await?;

        // ...and that the solver saw them. A board with givens on it cannot still be
        // offering every candidate in every cell.
        ensure!(
            fives().await < before,
            "{label} should have withdrawn candidates from the givens' peers"
        );

        ctx.wait_for_text(&format!("{givens} of 81 filled")).await?;

        // Givens belong to the puzzle, so none of them offers the delete control that an
        // entered value does.
        check_eq(
            count_by_text(ctx, "div", "X").await,
            0,
            format!("{label}'s givens should not be deletable"),
        )?;
    }

    // Hard is on the board now, so walk back to the first one and read it off the screen.
    //
    // The counts above say the right number of cells were filled; they say nothing about
    // *where*. A board loaded along the wrong axis is still 36 givens, still consistent, and
    // still uniquely solvable - a sudoku transposes to a sudoku - so it would pass everything
    // above while rendering the puzzle mirrored along its diagonal.
    click_by_text(ctx, "button", "Easy").await?;
    ctx.wait_for("Easy to come back", async || {
        Ok((filled_cells(ctx).await? == 36).then_some(()))
    })
    .await?;

    check_eq(
        read_board(ctx).await?,
        [
            "...26.7.1",
            "68..7..9.",
            "19...45..",
            "82.1...4.",
            "..46.29..",
            ".5...3.28",
            "..93...74",
            ".4..5..36",
            "7.3.18...",
        ],
        "Easy should render the board the way `examples::EASY` is written",
    )?;

    click_by_text(ctx, "button", "Clear").await?;
    ctx.wait_for("Clear to take the last board off again", async || {
        Ok((filled_cells(ctx).await? == 0 && fives().await == before).then_some(()))
    })
    .await?;

    Ok(())
}

/// The x position of the Sudoku board.
///
/// Found by shape rather than by any marker on it: the board is the one element holding nine
/// children that each hold nine of their own. A group div has nine children too, but each of
/// those holds one, so only the board matches.
async fn board_left(ctx: &Ctx) -> Result<i64> {
    const SCRIPT: &str = r#"
        const board = Array.from(document.querySelectorAll('div')).find((node) => {
            const groups = Array.from(node.children);
            return groups.length === 9
                && groups.every((group) => group.children.length === 9);
        });
        return board === undefined ? null : Math.round(board.getBoundingClientRect().left);
    "#;

    ctx.js(SCRIPT)
        .await?
        .as_i64()
        .context("could not find the Sudoku board")
}

/// Click `digit` in the nth empty Sudoku cell that is offering it.
///
/// A cell offering a digit sets it at the inherited size, whether that is one of the solver's
/// candidates or one of the plain choices shown when the hints are off. A cell that already
/// *holds* that digit sets it at 30px - so the size is what keeps this pointed at somewhere
/// still to fill rather than at what was just entered.
async fn click_digit(ctx: &Ctx, digit: &str, nth: usize) -> Result<()> {
    const SCRIPT: &str = r#"
        const [digit, nth] = arguments;
        const own = (node) => Array.from(node.childNodes)
            .filter((child) => child.nodeType === Node.TEXT_NODE)
            .map((child) => child.textContent)
            .join('')
            .trim();

        const offered = Array.from(document.querySelectorAll('div')).filter((node) =>
            own(node) === digit && getComputedStyle(node).fontSize !== '30px');

        if (offered.length <= nth) { return offered.length; }
        offered[nth].click();
        return null;
    "#;

    let available = ctx
        .js_with(SCRIPT, vec![json!(digit), json!(nth)])
        .await
        .context("looking for a cell offering that digit failed")?;

    ensure!(
        available.is_null(),
        "wanted the cell at index {nth} offering {digit:?}, but only {available} cells offer it"
    );

    Ok(())
}

/// How many cells on the Sudoku board hold a value.
///
/// Own text will not separate a filled cell from a candidate cell - both own just their digit -
/// and neither will the delete "X", which only entered values carry now that givens are
/// protected. What does separate them is how they are drawn: a filled cell is set in 30px on
/// the cell's own background, while the candidates that share that size (the one-remaining and
/// last-possible hints) sit on green.
async fn filled_cells(ctx: &Ctx) -> Result<usize> {
    const SCRIPT: &str = r#"
        return Array.from(document.querySelectorAll('div')).filter((node) => {
            const own = Array.from(node.childNodes)
                .filter((child) => child.nodeType === Node.TEXT_NODE)
                .map((child) => child.textContent)
                .join('')
                .trim();
            if (!/^[1-9]$/.test(own)) { return false; }
            const style = getComputedStyle(node);
            return style.fontSize === '30px' && style.backgroundColor === 'rgba(0, 0, 0, 0)';
        }).length;
    "#;

    Ok(ctx
        .js(SCRIPT)
        .await?
        .as_u64()
        .context("could not count the filled Sudoku cells")? as usize)
}

/// The Sudoku board as it is laid out on screen: nine rows of nine, `.` for a blank.
///
/// Read from geometry rather than from the DOM tree, because the tree does not have rows in
/// it - the board is nine 3x3 blocks, each its own grid - so reconstructing a row by walking
/// parents would just re-derive the same index arithmetic the app used, and agree with it
/// whether or not that arithmetic is right.
///
/// Filled cells are picked out the same way [`filled_cells`] picks them out.
///
/// Rows and columns come from ranking the distinct top and left offsets, so uneven block
/// borders cannot shift a cell into the wrong slot. It does assume every row and column of the
/// board being read holds at least one given - true of `examples::EASY`, which is the only
/// board this is used on.
async fn read_board(ctx: &Ctx) -> Result<Vec<String>> {
    const SCRIPT: &str = r#"
        const ownText = (node) => Array.from(node.childNodes)
            .filter((child) => child.nodeType === Node.TEXT_NODE)
            .map((child) => child.textContent)
            .join('')
            .trim();

        const cells = Array.from(document.querySelectorAll('div'))
            .filter((node) => {
                if (!/^[1-9]$/.test(ownText(node))) { return false; }
                const style = getComputedStyle(node);
                return style.fontSize === '30px'
                    && style.backgroundColor === 'rgba(0, 0, 0, 0)';
            })
            .map((node) => {
                const box = node.getBoundingClientRect();
                return {
                    top: Math.round(box.top),
                    left: Math.round(box.left),
                    value: ownText(node),
                };
            });

        const ranks = (values) => [...new Set(values)].sort((a, b) => a - b);
        const tops = ranks(cells.map((cell) => cell.top));
        const lefts = ranks(cells.map((cell) => cell.left));

        const board = Array.from({ length: 9 }, () => Array(9).fill('.'));
        for (const cell of cells) {
            board[tops.indexOf(cell.top)][lefts.indexOf(cell.left)] = cell.value;
        }
        return board.map((row) => row.join(''));
    "#;

    Ok(ctx
        .js(SCRIPT)
        .await?
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|value| value.as_str().map(str::to_string))
        .collect())
}

/// Text in, text out: one `Value<String>` behind an input, a textarea and a derived length.
pub async fn input(ctx: &Ctx) -> Result<()> {
    open(ctx, "Input", "This is input").await?;

    ctx.wait_for_text("count = 0").await?;

    let field = ctx
        .find(By::Css("input"))
        .await
        .context("the input field")?;
    ctx.retype(&field, "hello").await?;
    ctx.wait_for_text("count = 5").await?;

    // Two buttons writing the same `Value` the input reads.
    click_by_text(ctx, "button", "set 1").await?;
    ctx.wait_for_text("count = 5").await?;
    ctx.wait_for("the input to show the value the button set", async || {
        Ok((field.prop("value").await? == Some("set 1".to_string())).then_some(()))
    })
    .await?;

    click_by_text(ctx, "button", "set 2").await?;
    ctx.wait_for("the second button to win", async || {
        Ok((field.prop("value").await? == Some("set 2".to_string())).then_some(()))
    })
    .await?;

    let textarea = ctx
        .find(By::Css("textarea"))
        .await
        .context("the textarea")?;
    ctx.retype(&textarea, "abc").await?;
    ctx.wait_for_text("count = 3").await?;

    // Characters, not bytes. The count used to be `String::len()`, which reads seven here.
    ctx.retype(&textarea, "żółw").await?;
    ctx.wait_for_text("count = 4").await?;

    // The click reaches the `Value` through `on_change_checked` - `on_change` would get the
    // `value` attribute, which a click doesn't change.
    let checkbox = ctx
        .find(By::Css("input[type=checkbox]"))
        .await
        .context("the checkbox")?;
    checkbox.click().await?;
    ctx.wait_for_text("checked = true").await?;

    // A box the user has clicked no longer follows its `checked` attribute in the browser, so
    // taking the attribute off used to leave it ticked.
    click_by_text(ctx, "button", "uncheck").await?;
    ctx.wait_for("the button to untick the clicked box", async || {
        Ok((checkbox.prop("checked").await? == Some("false".to_string())).then_some(()))
    })
    .await?;
    ctx.wait_for_text("checked = false").await?;

    click_by_text(ctx, "button", "check").await?;
    ctx.wait_for("the button to tick it again", async || {
        Ok((checkbox.prop("checked").await? == Some("true".to_string())).then_some(()))
    })
    .await?;

    checkbox.click().await?;
    ctx.wait_for_text("checked = false").await?;

    Ok(())
}

/// A fetch, rendered. Points at the local stub rather than api.github.com - see
/// `demo/server/src/stub_api.rs`.
pub async fn github_explorer(ctx: &Ctx) -> Result<()> {
    open(ctx, "Github Explorer", "Enter author/repo tuple").await?;

    // Nothing has been asked for yet, and the tab says so rather than showing an empty box.
    ctx.wait_for_text("Nothing fetched yet").await?;

    let field = ctx.find(By::Css("input")).await.context("the repo field")?;
    ctx.retype(&field, "vertigo-web/vertigo").await?;

    click_by_text(ctx, "button", "Fetch").await?;

    // The tab echoes back which repo it is showing. This used to be `<text computed={..} />`,
    // which rendered nothing at all, and the assertion here had to read the value off an
    // attribute instead: `computed` is not special to `dom!` so it became a plain attribute
    // rather than the element's content.
    ctx.wait_for_text("Showing: vertigo-web/vertigo").await?;

    // All four fields the response carries. `Branch` nests three deep -
    // `commit.commit.author.name` - so between them these say that `AutoJsJson` decoded the
    // whole tree. The stub gives the author and the committer different names and addresses,
    // so rendering one of them in both places would fail here rather than pass twice.
    ctx.wait_for_text("Branch: master").await?;
    ctx.wait_for_text("Commit: 0000000000000000000000000000000000000001")
        .await?;
    ctx.wait_for_text("Author: Stub Author <author@example.com>")
        .await?;
    ctx.wait_for_text("Committer: Stub Committer <committer@example.com>")
        .await?;

    Ok(())
}

/// A timer driving a grid of `Value<bool>`, plus the controls around it.
///
/// Start and Stop are asserted as a pair: an unstopped timer keeps re-rendering across every
/// later tab, which would make the rest of the run mean less than it appears to.
pub async fn game_of_life(ctx: &Ctx) -> Result<()> {
    open(ctx, "Game Of Life", "Game of life").await?;

    // The board counts generations from one, and starts at the delay the state was built with.
    ctx.wait_for_text("Year = 1").await?;
    wait_for_delay(ctx, 50).await?;

    // Population is a `Computed` over all 8400 cells - the widest fan-in on this tab, and the
    // handle everything below uses to say what the board is doing.
    click_by_text(ctx, "button", "Clear").await?;
    check_eq(
        life_population(ctx).await?,
        0,
        "Clear should empty the board",
    )?;

    // A spaceship: the same five cells for as long as it runs, wherever they have got to.
    // A load that dropped or duplicated a cell, or a generation that mis-stepped, would not
    // hold this.
    load_pattern(ctx, "Glider", 5).await?;
    let start = live_cells(ctx).await?;

    for year in 2..=5 {
        click_by_text(ctx, "button", "Step").await?;
        ctx.wait_for(&format!("Step to reach year {year}"), async || {
            Ok((life_year(ctx).await? == year).then_some(()))
        })
        .await?;

        check_eq(
            life_population(ctx).await?,
            5,
            format!("a glider keeps its five cells through year {year}"),
        )?;
    }

    // ...and after its period of four it is those same five cells, one row down and one column
    // across. The count alone would not say that: a five-cell still life holds the count too,
    // and would sit there passing while nothing moved.
    let (start_shape, start_at) = normalise(&start);
    let (moved_shape, moved_at) = normalise(&live_cells(ctx).await?);

    check_eq(
        start_shape,
        moved_shape,
        "a glider should keep its shape across a full period",
    )?;
    check_eq(
        (moved_at.0 - start_at.0, moved_at.1 - start_at.1),
        (1, 1),
        "and should have travelled one cell diagonally",
    )?;

    // A lightweight spaceship breathes between 9 and 12 cells as it travels, so the population
    // label changes width every generation. The counters reserve room for their widest value
    // precisely so that does not re-flow the header: without it, Start, Step and the delay
    // field slide left and right on every frame while the board runs.
    load_pattern(ctx, "Spaceship", 9).await?;
    let anchored = element_left(ctx, "button", "Step").await?;

    for expected in [12, 9, 12] {
        click_by_text(ctx, "button", "Step").await?;
        ctx.wait_for(
            &format!("the spaceship to reach {expected} cells"),
            async || Ok((life_population(ctx).await? == expected).then_some(())),
        )
        .await?;

        check_eq(
            element_left(ctx, "button", "Step").await?,
            anchored,
            "the controls should stay put as the population label changes width",
        )?;
    }

    // An oscillator with a period of three: 48 -> 56 -> 72 -> 48. Asserted through a whole
    // cycle, so it is the shape coming back rather than a count that happens to match.
    load_pattern(ctx, "Pulsar", 48).await?;

    for expected in [56, 72, 48] {
        click_by_text(ctx, "button", "Step").await?;
        ctx.wait_for(
            &format!("the pulsar to reach a population of {expected}"),
            async || Ok((life_population(ctx).await? == expected).then_some(())),
        )
        .await?;
    }

    // Seven cells that vanish completely, and only at generation 130. Stepped rather than
    // timed, so this is the rule being applied 129 times and not a race with a timer.
    load_pattern(ctx, "Diehard", 7).await?;

    // The board counts the pattern as it was loaded as year 1, so its year N is generation
    // N - 1. Both sides of the transition are asserted, which is what makes this "at 130" and
    // not merely "eventually".
    step_times(ctx, 129).await?;
    check_eq(
        (life_year(ctx).await?, life_population(ctx).await?),
        (130, 2),
        "diehard should still have two cells one generation short of the end",
    )?;

    step_times(ctx, 1).await?;
    check_eq(
        (life_year(ctx).await?, life_population(ctx).await?),
        (131, 0),
        "diehard should be gone at generation 130 - the board's year 131",
    )?;

    // A board of still lifes and oscillators, none of them close enough to disturb another.
    // Every period in it divides 30, so after thirty generations the whole thing is back
    // exactly where it started - which a single stray interaction would destroy.
    load_pattern(ctx, "Menagerie", 103).await?;

    step_times(ctx, 30).await?;

    check_eq(
        (life_year(ctx).await?, life_population(ctx).await?),
        (31, 103),
        "the menagerie should come back to its own population after 30 generations",
    )?;

    // A gun grows without bound, which no still life or oscillator does.
    load_pattern(ctx, "Glider gun", 36).await?;

    click_by_text(ctx, "button", "Start").await?;
    ctx.wait_for_text("Stop").await?;
    ctx.wait_for(
        "the glider gun to grow past its initial 36 cells",
        async || Ok((life_population(ctx).await? > 60).then_some(())),
    )
    .await?;

    click_by_text(ctx, "button", "Stop").await?;
    ctx.wait_for_text("Start").await?;

    // Random fills roughly 35% of 8400, so about 2940 cells. It used to fill by
    // `(y * 2 + (x + 4)) % 2 == 0`, which reduces to `x % 2 == 0` - every other column, filled
    // top to bottom. That is exactly 4200 cells, and a still life besides.
    click_by_text(ctx, "button", "Random").await?;
    let live = life_population(ctx).await?;
    ensure!(
        (2500..3400).contains(&live),
        "Random should fill about 35% of the 8400 cells, got {live}"
    );

    click_by_text(ctx, "button", "Start").await?;
    ctx.wait_for_text("Stop").await?;
    ctx.wait_for_text("Year = 2").await?;

    // ...and the generation it ran changed something. A still life would leave this equal.
    ctx.wait_for("the population to move between generations", async || {
        Ok((life_population(ctx).await? != live).then_some(()))
    })
    .await?;

    click_by_text(ctx, "button", "Stop").await?;
    ctx.wait_for_text("Start").await?;

    let delay = ctx
        .find(By::Css("input"))
        .await
        .context("the delay field")?;

    // A non-numeric delay used to parse as `unwrap_or_default()` - zero - on every keystroke,
    // and the Set button then handed that zero to `set_interval` without anyone asking for it.
    // Refused now, and said so.
    ctx.retype(&delay, "abc").await?;
    click_by_text(ctx, "button", "Set").await?;
    ctx.wait_for_text("Delay not set").await?;
    wait_for_delay(ctx, 50).await?;

    // Zero is a legitimate answer, not a typo: being a number is the whole of the check, and
    // the very short delays are the ones worth watching.
    ctx.retype(&delay, "0").await?;
    click_by_text(ctx, "button", "Set").await?;
    wait_for_delay(ctx, 0).await?;
    ctx.wait_for_no_text("Delay not set").await?;

    // ...and the board is still drivable at that end of the range. This is the assertion that
    // matters for the small delays: a generation over 8400 cells takes longer than the
    // interval, so the timer is re-entered as fast as the browser will schedule it, and the
    // question is whether the Stop button still gets a turn.
    ctx.retype(&delay, "5").await?;
    click_by_text(ctx, "button", "Set").await?;
    wait_for_delay(ctx, 5).await?;

    let before = life_year(ctx).await?;
    click_by_text(ctx, "button", "Start").await?;
    ctx.wait_for(
        "the board to run several generations at a 5 ms delay",
        async || Ok((life_year(ctx).await? > before + 2).then_some(())),
    )
    .await?;

    click_by_text(ctx, "button", "Stop").await?;
    ctx.wait_for_text("Start").await?;

    // Left somewhere unremarkable: an unstopped fast timer would make every later tab slower
    // and noisier than it should be, and the run has eight more to go.
    ctx.retype(&delay, "500").await?;
    click_by_text(ctx, "button", "Set").await?;
    wait_for_delay(ctx, 500).await?;

    Ok(())
}

/// Wait for the board to report the delay it is running at.
///
/// Exact, unlike `wait_for_text`, which asks whether the page *contains* a string: now that
/// the default is 50, "delay = 5" is a substring of "delay = 50" and "delay = 500" - so
/// waiting on the short one by text would pass while a longer one was still on screen.
async fn wait_for_delay(ctx: &Ctx, expected: u32) -> Result<()> {
    const SCRIPT: &str = r#"
        const node = Array.from(document.querySelectorAll('div'))
            .find((candidate) => /^delay = \d+$/.test(candidate.textContent.trim()));
        return node === undefined ? null : parseInt(node.textContent.trim().slice(8), 10);
    "#;

    ctx.wait_for(&format!("the delay to become {expected}"), async || {
        let shown = ctx.js(SCRIPT).await?.as_u64();
        Ok((shown == Some(u64::from(expected))).then_some(()))
    })
    .await
}

/// The generation counter the Game Of Life board is showing.
///
/// Matched on the whole label rather than with `wait_for_text`, which asks whether the page
/// *contains* a string: "Year = 1" is a substring of "Year = 10", so waiting on one of those
/// by text starts answering the wrong question as soon as the board passes its ninth
/// generation - which at a five millisecond delay is immediately.
async fn life_year(ctx: &Ctx) -> Result<u32> {
    const SCRIPT: &str = r#"
        const node = Array.from(document.querySelectorAll('div'))
            .find((candidate) => /^Year = \d+$/.test(candidate.textContent.trim()));
        return node === undefined ? null : parseInt(node.textContent.trim().slice(7), 10);
    "#;

    Ok(ctx
        .js(SCRIPT)
        .await?
        .as_u64()
        .context("could not read the Game Of Life generation counter")? as u32)
}

/// Press a preset button and wait for its cells to land.
///
/// Loading also resets the generation counter, so this is where a preset run starts.
async fn load_pattern(ctx: &Ctx, name: &str, population: usize) -> Result<()> {
    click_by_text(ctx, "button", name).await?;

    ctx.wait_for(
        &format!("{name} to put {population} cells on the board"),
        async || {
            Ok(
                (life_population(ctx).await? == population && life_year(ctx).await? == 1)
                    .then_some(()),
            )
        },
    )
    .await
}

/// Press Step `times` times.
///
/// Driven from one script rather than one WebDriver click each. It is the same button and the
/// same handler, but a round trip per press turns the hundred and thirty generations Diehard
/// needs into several seconds of the run. The click is a real one - vertigo attaches its
/// handlers with `addEventListener`, so nothing here bypasses the app.
async fn step_times(ctx: &Ctx, times: usize) -> Result<()> {
    let script = format!(
        "const step = Array.from(document.querySelectorAll('button'))\
           .find((node) => node.textContent.trim() === 'Step');\
         if (!step) {{ return 'no Step button'; }}\
         for (let n = 0; n < {times}; n += 1) {{ step.click(); }}\
         return null;"
    );

    let complaint = ctx.js(&script).await.context("stepping the board failed")?;

    ensure!(
        complaint.is_null(),
        "could not press Step {times} times: {complaint}"
    );

    Ok(())
}

/// The x position of the element matching `selector` whose own text is `text`.
///
/// Rounded, because a sub-pixel difference is not the kind of movement worth failing over.
async fn element_left(ctx: &Ctx, selector: &str, text: &str) -> Result<i64> {
    let rect = find_by_text(ctx, selector, text)
        .await?
        .rect()
        .await
        .with_context(|| format!("reading the position of the {selector} {text:?}"))?;

    Ok(rect.x.round() as i64)
}

/// Where the live cells of the Game Of Life board are, as `(row, column)`.
///
/// The board is rows of cells, each cell a leaf `<div>` whose class comes from
/// `cell.map(css_cell)` - so the cells fall into two generated classes and the live one is
/// whichever is in the minority. That holds for the handful of cells a preset puts down; it
/// would not for a board Random had filled, which is why nothing calls this after one.
async fn live_cells(ctx: &Ctx) -> Result<Vec<(i64, i64)>> {
    const SCRIPT: &str = r#"
        const rows = Array.from(document.querySelectorAll('div')).filter((node) => {
            const cells = Array.from(node.children);
            return cells.length > 50 && cells.every((cell) => cell.children.length === 0);
        });

        const counts = new Map();
        for (const row of rows) {
            for (const cell of row.children) {
                counts.set(cell.className, (counts.get(cell.className) || 0) + 1);
            }
        }
        if (counts.size < 2) { return []; }

        const live = [...counts.entries()].sort((a, b) => a[1] - b[1])[0][0];

        const found = [];
        rows.forEach((row, y) => Array.from(row.children).forEach((cell, x) => {
            if (cell.className === live) { found.push([y, x]); }
        }));
        return found;
    "#;

    let cells = ctx
        .js(SCRIPT)
        .await?
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|pair| {
            let pair = pair.as_array()?;
            Some((pair.first()?.as_i64()?, pair.get(1)?.as_i64()?))
        })
        .collect::<Vec<_>>();

    ensure!(
        !cells.is_empty(),
        "could not read the live cells off the Game Of Life board"
    );

    Ok(cells)
}

/// A shape with its top-left corner moved to the origin, and where that corner was.
fn normalise(cells: &[(i64, i64)]) -> (Vec<(i64, i64)>, (i64, i64)) {
    let top = cells.iter().map(|(row, _)| *row).min().unwrap_or(0);
    let left = cells.iter().map(|(_, col)| *col).min().unwrap_or(0);

    let mut shape = cells
        .iter()
        .map(|(row, col)| (row - top, col - left))
        .collect::<Vec<_>>();
    shape.sort_unstable();

    (shape, (top, left))
}

/// How many cells the Game Of Life board says are alive.
async fn life_population(ctx: &Ctx) -> Result<usize> {
    const SCRIPT: &str = r#"
        const node = Array.from(document.querySelectorAll('div'))
            .find((candidate) => /^Population = \d+$/.test(candidate.textContent.trim()));
        return node === undefined ? null : parseInt(node.textContent.trim().slice(13), 10);
    "#;

    Ok(ctx
        .js(SCRIPT)
        .await?
        .as_u64()
        .context("could not read the Game Of Life population")? as usize)
}

/// The websocket chat, against the demo's own server.
pub async fn chat(ctx: &Ctx) -> Result<()> {
    open(ctx, "Chat", "Send").await?;

    // Not "turned off": the environment passes `ws_chat`, so a missing connection here is a
    // real failure rather than a configuration one.
    ctx.wait_for_text("Connection active").await?;

    let message = "hello from the browser test";

    let field = ctx
        .find(By::Css("input[type=text]"))
        .await
        .context("the chat input")?;
    ctx.retype(&field, message).await?;

    click_by_text(ctx, "button", "Send").await?;

    // Round trip: the server echoes to every connection, including this one.
    ctx.wait_for_text(message).await
}

/// Two fetches and three views, against the local stand-in for jsonplaceholder.
pub async fn fetch(ctx: &Ctx) -> Result<()> {
    open(ctx, "Fetch", "post = stub post 1").await?;

    ctx.wait_for_text("post = stub post 5").await?;

    click_by_text(ctx, "div", "post = stub post 1").await?;
    ctx.wait_for_text("post_id = 1").await?;
    ctx.wait_for_text("Comments:").await?;
    ctx.wait_for_text("comment 1 on post 1").await?;

    // The author `<select>`, whose options come from the fetched comments.
    let select = ctx
        .find(By::Css("select"))
        .await
        .context("the author select")?;
    SelectElement::new(&select)
        .await?
        .select_by_value("commenter2@example.com")
        .await
        .context("selecting an author failed")?;
    ctx.wait_for_text("Selected author: commenter2@example.com")
        .await?;

    // Clicking an author's name is a third view.
    click_by_text(ctx, "span", "commenter1@example.com").await?;
    ctx.wait_for_text("user = commenter1@example.com").await?;

    click_by_text(ctx, "div", "go to post list").await?;
    ctx.wait_for_text("post = stub post 1").await
}

/// What a game reads of the keyboard and the mouse: the keys held, a press repeated, the keys let
/// go when the window loses the focus, the page hidden, the pointer moved and locked, and a box on
/// the whole screen. WebDriver doesn't repeat a key, so its repeat, the window's focus and the
/// page's visibility are sent as the browser would send them.
pub async fn game_input(ctx: &Ctx) -> Result<()> {
    open(ctx, "Game Input", "Press keys anywhere").await?;
    ctx.wait_for_text("Keys held: none").await?;

    ctx.driver
        .action_chain()
        .key_down('w')
        .perform()
        .await
        .context("holding W failed")?;
    ctx.wait_for_text("Keys held: KeyW").await?;
    ctx.wait_for_text("Presses: 1, repeated: 0").await?;
    ctx.js("document.dispatchEvent(new KeyboardEvent('keydown', \
            { key: 'w', code: 'KeyW', repeat: true, bubbles: true }));")
        .await?;
    ctx.wait_for_text("Presses: 1, repeated: 1").await?;

    // W comes up while the window has no focus, elsewhere
    ctx.js("window.dispatchEvent(new Event('blur'));").await?;
    ctx.wait_for_text("Window focused: false").await?;
    ctx.wait_for_text("Keys held: none").await?;
    ctx.driver
        .action_chain()
        .key_up('w')
        .perform()
        .await
        .context("letting W go failed")?;
    ctx.js("window.dispatchEvent(new Event('focus'));").await?;
    ctx.wait_for_text("Window focused: true").await?;

    ctx.js(
        "Object.defineProperty(document, 'visibilityState', { value: 'hidden', configurable: true });\
         document.dispatchEvent(new Event('visibilitychange'));",
    )
    .await?;
    ctx.wait_for_text("Page visible: false").await?;
    ctx.js("delete document.visibilityState;\
         document.dispatchEvent(new Event('visibilitychange'));")
        .await?;
    ctx.wait_for_text("Page visible: true").await?;

    // The mouse into the box, which tells the jump from where it was, then right and down
    let area = find_by_text(ctx, "div", "Click to look around, L or Esc to stop").await?;
    ctx.driver
        .action_chain()
        .move_to_element_with_offset(&area, -100, -40)
        .perform()
        .await
        .context("moving the mouse into the box failed")?;
    let into = moved(ctx).await?;
    ctx.driver
        .action_chain()
        .move_by_offset(60, 20)
        .move_by_offset(60, 20)
        .perform()
        .await
        .context("moving the mouse over the box failed")?;
    ctx.wait_for("the moves added up", async || {
        let (x, y) = moved(ctx).await?;
        Ok((x - into.0 == 120.0 && y - into.1 == 40.0).then_some(()))
    })
    .await?;

    // Chrome locks the pointer only for a window with the system focus, and the emulated one
    // isn't it: with E2E_HEADLESS=0 the window may have opened behind another, and the lock
    // fails with `WrongDocumentError`. Headless, the window always has it.
    ctx.driver
        .cdp()
        .send_raw("Page.bringToFront", json!({}))
        .await
        .context("bringing the window to the front failed")?;
    area.click().await.context("clicking the box failed")?;
    ctx.wait_for_text("Pointer locked: true").await?;
    ctx.driver
        .action_chain()
        .send_keys("l")
        .perform()
        .await
        .context("pressing L failed")?;
    ctx.wait_for_text("Pointer locked: false").await?;

    click_by_text(ctx, "button", "Whole screen").await?;
    ctx.wait_for_text("Whole screen: true").await?;
    click_by_text(ctx, "button", "Whole screen").await?;
    ctx.wait_for_text("Whole screen: false").await
}

/// Sound, in a browser which lets the page make sound, as it was clicked before: a beep played
/// over itself, and a tune played to its end, which comes back to the app, then looped, when it
/// doesn't end, and stopped.
pub async fn audio(ctx: &Ctx) -> Result<()> {
    open(ctx, "Audio", "Sound allowed").await?;

    click_by_text(ctx, "button", "Beep").await?;
    ctx.wait_for_text("Sound allowed: true").await?;
    click_by_text(ctx, "button", "Beep").await?;
    click_by_text(ctx, "button", "Quiet beep").await?;

    click_by_text(ctx, "button", "Play tune").await?;
    ctx.wait_for_text("Tune ended: 1 times").await?;

    ctx.find(By::Css("input[type=checkbox]"))
        .await
        .context("the checkbox of looping")?
        .click()
        .await
        .context("looping the tune failed")?;
    click_by_text(ctx, "button", "Play tune").await?;
    // The tune is half a second long
    tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
    ctx.wait_for_text("Tune ended: 1 times").await?;
    click_by_text(ctx, "button", "Stop tune").await
}

/// A picture scaled down by the browser, one that fits kept, and a file that is none refused.
pub async fn image(ctx: &Ctx) -> Result<()> {
    open(ctx, "Image", "Nothing resized yet").await?;

    click_by_text(ctx, "button", "Make it fit 64x64").await?;
    // the proportions kept, and a JPEG whatever the picture was
    ctx.wait_for_text("200x100 made 64x32, a JPEG of").await?;

    click_by_text(ctx, "button", "Fit 400x400, keeping one that fits").await?;
    ctx.wait_for_text("200x100 kept as it is").await?;

    click_by_text(ctx, "button", "Resize what is no picture").await?;
    ctx.wait_for_text("Not resized: ").await
}

/// How far the mouse moved over the box of the Game Input tab, as it says.
async fn moved(ctx: &Ctx) -> Result<(f64, f64)> {
    let text = ctx
        .js("return [...document.querySelectorAll('div')]\
            .map((div) => div.textContent).find((text) => text.startsWith('Moved: '));")
        .await?;
    text.as_str()
        .and_then(|text| text.strip_prefix("Moved: "))
        .and_then(|moved| moved.split_once(", "))
        .and_then(|(x, y)| Some((x.parse().ok()?, y.parse().ok()?)))
        .with_context(|| format!("no moves on the page: {text}"))
}

/// Left and right step through the menu.
///
/// Not part of any one tab: the handler is a `hook_key_down` on the frame around them, which
/// is registered on the document and so sees every keystroke on the page. That is what makes
/// the last part of this - a field keeping its own arrows - the half worth having.
pub async fn arrow_keys(ctx: &Ctx) -> Result<()> {
    println!("  -> arrow keys");

    // Start at the far end of the menu, so the first press has to wrap.
    click_by_text(ctx, "a", "WebGPU").await?;
    ctx.wait_for_path("/webgpu").await?;

    press_key(ctx, Key::Right).await?;
    ctx.wait_for_path("/").await?;

    press_key(ctx, Key::Left).await?;
    ctx.wait_for_path("/webgpu").await?;

    press_key(ctx, Key::Left).await?;
    ctx.wait_for_path("/webgl").await?;

    // ...and a field being typed in keeps its arrows. Without the guard the caret would stay
    // put and the tab would change underneath it.
    click_by_text(ctx, "a", "Input").await?;
    ctx.wait_for_path("/input").await?;

    let field = ctx
        .find(By::Css("input"))
        .await
        .context("the input field")?;
    ctx.retype(&field, "abc").await?;

    field
        .send_keys(Key::Left)
        .await
        .context("sending an arrow to the field failed")?;

    // The route is unchanged, and the caret moved rather than the page.
    check_eq(
        ctx.path().await?,
        "/input",
        "an arrow key inside a text field should stay in the field",
    )?;
    check_eq(
        field.prop("value").await.context("reading the field")?,
        Some("abc".to_string()),
        "and should not have disturbed what was typed",
    )
}

/// Send a key to the page rather than to any particular field.
///
/// Through whatever holds focus - a menu link, after the click that got here. The handler is
/// on the document, so anything that lets the event bubble will do.
async fn press_key(ctx: &Ctx, key: Key) -> Result<()> {
    ctx.driver
        .active_element()
        .await
        .context("no active element to send a key to")?
        .send_keys(key)
        .await
        .context("sending the key failed")?;

    Ok(())
}

/// Files in, files out.
///
/// **Gap, narrowed but not closed:** WebDriver still cannot synthesise a drag-and-drop of a
/// file, so the green zone's own `on_dropfile` is not what runs here. The file input beside it
/// is, and the two meet immediately: both hand a `DropFileEvent` to the same
/// `DropFilesState::add`. What is left untested is the browser's drop plumbing, not the app's.
///
/// `send_keys` on a file input is how WebDriver uploads - the path goes to the element rather
/// than to the keyboard - and several paths can be sent at once by separating them with
/// newlines.
pub async fn drop_file(ctx: &Ctx) -> Result<()> {
    open(ctx, "Drop File", "drop file").await?;

    ctx.wait_for_text("No files yet").await?;

    // Deliberately different lengths, so the byte counts below say which row is which - and
    // deliberately not the same content, so a row cannot match by accident.
    let dir = ctx.env.work_dir.join("files");
    let first = Fixture::write(&dir, "vertigo-demo-one.txt", "one\n")?;
    let second = Fixture::write(&dir, "vertigo-demo-two.txt", "two, and a little more\n")?;

    let input = ctx
        .find(By::Css("input[type=file]"))
        .await
        .context("the file input")?;

    input
        .send_keys(format!(
            "{}\n{}",
            first.path.display(),
            second.path.display()
        ))
        .await
        .context("uploading the fixtures failed")?;

    // The name proves the file arrived; the byte count proves its *contents* did, which is the
    // part a plain "the row appeared" assertion would miss.
    ctx.wait_for_text(&first.row()).await?;
    ctx.wait_for_text(&second.row()).await?;
    ctx.wait_for_text("2 files").await?;

    // Each row removes itself and leaves the other alone - which is what the per-file id is
    // for, and what a list keyed on the file name could not do.
    row_button(ctx, &first.row(), "Remove").await?;
    ctx.wait_for_no_text(&first.row()).await?;
    ctx.wait_for_text(&second.row()).await?;
    ctx.wait_for_text("1 file").await?;

    // The input that took them has made way for a new, empty one, so a file can be picked again:
    // into an input holding it already, it would be no change to the browser.
    let held = ctx
        .js("return document.querySelector('input[type=file]').files.length")
        .await?;
    ensure!(held == json!(0), "the file input still holds {held} files");
    ctx.find(By::Css("input[type=file]"))
        .await
        .context("the new file input")?
        .send_keys(first.path.display().to_string())
        .await
        .context("picking the first fixture again failed")?;
    ctx.wait_for_text(&first.row()).await?;
    ctx.wait_for_text("2 files").await?;

    click_by_text(ctx, "button", "Clear all").await?;
    ctx.wait_for_no_text(&first.row()).await?;
    ctx.wait_for_no_text(&second.row()).await?;
    ctx.wait_for_text("No files yet").await
}

/// A file sent in slices, as forms: its content stays in the browser, the wasm reads only its
/// name and size, and each slice reaches the demo server whole - the sum of its bytes says so.
/// The browser tells how the slices go up.
pub async fn upload(ctx: &Ctx) -> Result<()> {
    open(ctx, "Upload", "Pick a file, then send it.").await?;

    // Over two slices of 128 KB, so the last one is shorter
    let bytes: Vec<u8> = (0..300_000u32).map(|i| (i * 7 % 251) as u8).collect();
    let sum = bytes
        .iter()
        .fold(0u32, |sum, byte| sum.wrapping_add(u32::from(*byte)));
    let file = Fixture::write(
        &ctx.env.work_dir.join("files"),
        "vertigo-demo-upload.bin",
        &bytes,
    )?;

    ctx.find(By::Css("input[type=file]"))
        .await
        .context("the file input")?
        .send_keys(file.path.display().to_string())
        .await
        .context("picking the file failed")?;
    click_by_text(ctx, "button", "Send in slices").await?;

    ctx.wait_for_text(&format!(
        "Sent vertigo-demo-upload.bin: 300000 bytes in 3 slices, sum {sum}"
    ))
    .await?;

    let events = ctx
        .js("return [...document.querySelectorAll('p')].find(p => p.textContent.startsWith('Progress events:'))?.textContent")
        .await?;
    ensure!(
        events.as_str() != Some("Progress events: 0"),
        "no progress of the upload was told: {events}"
    );
    Ok(())
}

/// A file on disk for the upload to pick up, removed when the test is done with it.
struct Fixture {
    name: String,
    path: PathBuf,
    size: usize,
}

impl Fixture {
    fn write(dir: &std::path::Path, name: &str, contents: impl AsRef<[u8]>) -> Result<Fixture> {
        let contents = contents.as_ref();
        std::fs::create_dir_all(dir)
            .with_context(|| format!("could not create {}", dir.display()))?;
        let path = dir.join(name);
        std::fs::write(&path, contents)
            .with_context(|| format!("could not write the fixture {}", path.display()))?;

        Ok(Fixture {
            name: name.to_string(),
            path,
            size: contents.len(),
        })
    }

    /// How the demo renders this file - see `describe` in `demo/app/src/app/dropfiles`.
    fn row(&self) -> String {
        format!("{} - {} bytes", self.name, self.size)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Direct JS access, including the three tabs' worth of modal dialogs.
pub async fn js_api_access(ctx: &Ctx) -> Result<()> {
    open(ctx, "JS Api Access", "Text to copy:").await?;

    ctx.wait_for_text("Input with ref:").await?;
    wait_for_count(ctx, "ol li", 200).await?;

    // `hook_scroll` tells where the page is scrolled to - the 200 items make it long enough
    ctx.wait_for_text("Page scrolled: 0 px").await?;
    ctx.js("window.scrollTo(0, 1500)").await?;
    ctx.wait_for_text("Page scrolled: 1500 px").await?;
    ctx.js("window.scrollTo(0, 0)").await?;
    ctx.wait_for_text("Page scrolled: 0 px").await?;

    // The two "Focus" buttons - one reaching an element by id, one through a `NodeRef` - are
    // done one at a time and checked immediately. They cannot go in the sweep: clicking a
    // button focuses the button, so whatever the sweep pressed last would be the answer.
    let focus_buttons = buttons_labelled(ctx, "Focus").await?;
    check_eq(focus_buttons.len(), 2, "both Focus buttons")?;

    for button in focus_buttons {
        button.click().await.context("clicking Focus failed")?;

        ctx.wait_for("Focus to move the caret into an input", async || {
            let tag = ctx
                .js("return document.activeElement ? document.activeElement.tagName : '';")
                .await?;
            Ok((tag.as_str() == Some("INPUT")).then_some(()))
        })
        .await?;
    }

    // `on_message` of the frame gets what the page in it sends - the button is in that page,
    // which a `srcdoc` frame shares the origin with, so the test can reach it.
    ctx.wait_for("the button in the frame", async || {
        let clicked = ctx
            .js("const button = document.querySelector('iframe')?.contentDocument?.querySelector('button');
                 button?.click();
                 return !!button;")
            .await?;
        Ok((clicked.as_bool() == Some(true)).then_some(()))
    })
    .await?;
    ctx.wait_for_text("Message from the frame: Hello from the frame")
        .await?;

    // And not what the page sends itself, though it comes to the same window. The promise waits
    // for the message, and by then the listener of the frame, added earlier, has had it too.
    ctx.js("return new Promise((done) => {
                addEventListener('message', () => done(true), { once: true });
                postMessage({ text: 'Not from the frame' }, '*');
            });")
        .await?;
    ensure!(
        !ctx.page_text().await?.contains("Not from the frame"),
        "on_message of the frame got a message the page sent itself"
    );

    click_all_buttons_except(
        ctx,
        // Dialogs are answered separately, below - a sweep would leave them standing and
        // every command after would fail with "unexpected alert open". Focus is done above.
        &["URL", "Referrer", "Ask", "Focus"],
    )
    .await?;

    let url = click_and_accept_dialog(ctx, "URL", None).await?;
    ensure!(
        url.contains("127.0.0.1"),
        "the URL alert should show the page's own address, got {url:?}"
    );

    click_and_accept_dialog(ctx, "Referrer", None).await?;

    click_and_accept_dialog(ctx, "Ask", Some("very well")).await?;
    ctx.wait_for_text("Answer: very well").await
}

/// One `Value` per row, rendered twice - editable on the left, derived on the right.
///
/// The two panels are built by different machinery (a hand-built `dom_element!` loop and
/// `render_list`), so they diverging is exactly the kind of reconciler bug worth catching.
pub async fn list(ctx: &Ctx) -> Result<()> {
    // The fields of the left panel. Those of the sorted list below take numbers.
    const FIELDS: &str = "input:not([inputmode])";

    open(ctx, "List", "Left Panel").await?;

    ctx.wait_for_text("Right Panel").await?;
    wait_for_count(ctx, FIELDS, 3).await?;
    check_eq(
        count_computed(ctx).await,
        3,
        "the right panel should mirror the left",
    )?;

    click_by_text(ctx, "button", "Add Item").await?;
    wait_for_count(ctx, FIELDS, 4).await?;
    ctx.wait_for("the right panel to follow the left", async || {
        Ok((count_computed(ctx).await == 4).then_some(()))
    })
    .await?;

    // A write on the left has to reach the derived text on the right.
    let inputs = find_all(ctx, FIELDS).await?;
    let first = inputs.first().context("no input on the left")?;
    ctx.retype(first, "renamed").await?;
    ctx.wait_for_text("Computed: renamed").await?;

    click_by_text(ctx, "button", "Remove").await?;
    wait_for_count(ctx, FIELDS, 3).await?;
    ctx.wait_for_no_text("Computed: renamed").await?;

    list_sorted_as_typed(ctx).await
}

/// A row that moves while it is being typed into keeps what the browser knows of it: the focus and
/// the caret, how far its box is scrolled, and its running animation. The rows it has passed get
/// the numbers of their new places.
async fn list_sorted_as_typed(ctx: &Ctx) -> Result<()> {
    // `row` is the one with Eve in it, wherever the list has it now
    const ROW: &str = "const row = [...document.querySelectorAll('ol > li > div')]
        .find((row) => row.querySelector('label').textContent.includes('Eve'));";
    let names = async || -> Result<Vec<String>> { ctx.texts(By::Css("ol > li label")).await };

    check_eq(names().await?, ["Ann", "Bob", "Eve"], "the list by score")?;
    ctx.js(&format!(
        "{ROW}
         row.lastElementChild.scrollTop = 30;
         window.eveBlinks = row.firstElementChild.getAnimations()[0];"
    ))
    .await?;

    let eve = find_all(ctx, "ol > li input").await?.remove(2);
    ctx.retype(&eve, "99").await?;
    ctx.wait_for("Eve to come first", async || {
        Ok((names().await? == ["Eve", "Ann", "Bob"]).then_some(()))
    })
    .await?;

    let focused = ctx
        .js(&format!(
            "{ROW} return row.contains(document.activeElement);"
        ))
        .await?;
    check_eq(
        focused,
        json!(true),
        "the row that has moved should keep the focus",
    )?;

    // To whatever has the focus, as a key pressed by the visitor. The arrow on no field would
    // go to another tab.
    ctx.driver
        .action_chain()
        .key_down(Key::Left)
        .key_up(Key::Left)
        .send_keys("5")
        .perform()
        .await?;
    ctx.wait_for_value(By::Css("ol > li:first-child input"), "959")
        .await
        .context("the typing should go on in the row that has moved")?;

    let state = ctx
        .js(&format!(
            "{ROW}
             return [
                 row.lastElementChild.scrollTop,
                 row.firstElementChild.getAnimations()[0] === window.eveBlinks,
             ];"
        ))
        .await?;
    check_eq(
        state,
        json!([30, true]),
        "the row that has moved should stay scrolled, and its animation run on",
    )?;

    // Down past both of the others. Chrome before 161 leaves them the numbers they had, unless the
    // driver has it number the whole list.
    let eve = find_all(ctx, "ol > li input").await?.remove(0);
    ctx.retype(&eve, "1").await?;
    ctx.wait_for("Eve to come last", async || {
        Ok((names().await? == ["Ann", "Bob", "Eve"]).then_some(()))
    })
    .await?;
    check_eq(
        list_numbers(ctx).await?,
        ["1.", "2.", "3."],
        "the rows should have the numbers of their new places",
    )
}

/// The numbers the browser shows before the rows of an `<ol>`. Nothing on the elements tells them,
/// but a screen reader gets them.
async fn list_numbers(ctx: &Ctx) -> Result<Vec<String>> {
    let tree = ctx
        .driver
        .cdp()
        .send_raw("Accessibility.getFullAXTree", json!({}))
        .await
        .context("reading the accessibility tree failed")?;
    let nodes = tree["nodes"]
        .as_array()
        .context("the accessibility tree has no nodes")?;

    Ok(nodes
        .iter()
        .filter(|node| node["role"]["value"] == "ListMarker")
        .filter_map(|node| node["name"]["value"].as_str())
        .map(|number| number.trim().to_string())
        .collect())
}

/// How many rows the right-hand panel is showing.
async fn count_computed(ctx: &Ctx) -> usize {
    ctx.page_text()
        .await
        .unwrap_or_default()
        .matches("Computed: ")
        .count()
}

/// Optimistic create, update and delete against `/api/items`, proxied to the demo's server.
pub async fn lazy_list(ctx: &Ctx) -> Result<()> {
    open(ctx, "Lazy List", "LazyListCache CRUD demo").await?;

    for seeded in ["Apples", "Bread", "Coffee"] {
        ctx.wait_for_text(seeded).await?;
    }

    let name_field = ctx
        .find(By::Css("input"))
        .await
        .context("the new-item field")?;
    ctx.retype(&name_field, "Dates").await?;
    click_by_text(ctx, "button", "Add").await?;

    // The row appears optimistically under the placeholder id, then the server's id replaces
    // it. Waiting for the id is what distinguishes "the round trip completed" from "the
    // optimistic row is still sitting there".
    ctx.wait_for_text("Dates").await?;
    ctx.wait_for_text("#4").await?;

    click_by_text(ctx, "button", "Refresh").await?;
    ctx.wait_for_text("Dates").await?;

    // Edit the row just created, so the seeded rows stay put for a re-run.
    edit_row(ctx, "Dates", "Dates (edited)").await?;
    ctx.wait_for_text("Dates (edited)").await?;

    // The edit shows at once, before the server has it. A Delete clicked meanwhile can overtake
    // the PUT, which then finds no row and answers 404 - so wait for the server to save it.
    const SAVED_NAME: &str = "return fetch('/api/items/4')
        .then((response) => response.ok ? response.json() : null)
        .then((item) => item && item.name);";
    ctx.wait_for("the server to save the edit", async || {
        let name = ctx.js(SAVED_NAME).await?;
        Ok((name.as_str() == Some("Dates (edited)")).then_some(()))
    })
    .await?;

    row_button(ctx, "Dates (edited)", "Delete").await?;
    ctx.wait_for_no_text("Dates (edited)").await
}

/// Press "Edit" on the row showing `name`, retype it, and save.
///
/// The row being edited is the only one with a "Save" button, which is what identifies its
/// input - there is another input on this tab, the one that adds new items.
async fn edit_row(ctx: &Ctx, name: &str, new_name: &str) -> Result<()> {
    row_button(ctx, name, "Edit").await?;

    let field = ctx
        .find(By::XPath(
            "//div[button[normalize-space(text())='Save']]/input",
        ))
        .await
        .context("the row's edit field")?;
    ctx.retype(&field, new_name).await?;

    click_by_text(ctx, "button", "Save").await
}

/// The button in the row whose name cell reads `name`.
pub async fn row_button(ctx: &Ctx, name: &str, label: &str) -> Result<()> {
    let xpath = format!(
        "//div[span[normalize-space(text())={name:?}]]\
         /button[normalize-space(text())={label:?}]"
    );

    ctx.find(By::XPath(xpath))
        .await
        .with_context(|| format!("the {label:?} button on row {name:?}"))?
        .click()
        .await
        .with_context(|| format!("clicking {label:?} on row {name:?}"))
}

/// A server-pushed collection: rows arrive over a websocket and the query narrows them.
///
/// Nothing here asserts an exact row count. The server mutates the catalogue on a timer of its
/// own - the stock column ticks and rows come and go - so "the same number as a moment ago" is
/// not a property this tab has. What is asserted is the shape: a query narrows, clearing it
/// widens, and a query that matches nothing says so.
pub async fn ws_collection(ctx: &Ctx) -> Result<()> {
    open(ctx, "WS Collection", "Name search:").await?;

    let rows = async || count(ctx, "tbody tr").await;

    ctx.wait_for("the collection to arrive over the websocket", async || {
        Ok((rows().await > 0).then_some(()))
    })
    .await?;

    let all = rows().await;

    // Narrowing is done by the server: the client re-subscribes with a new query rather than
    // filtering what it already has.
    let select = ctx
        .find(By::Css("select"))
        .await
        .context("the kind select")?;
    SelectElement::new(&select)
        .await?
        .select_by_value("Soprano")
        .await
        .context("selecting a kind failed")?;

    ctx.wait_for("the kind filter to narrow the collection", async || {
        let narrowed = rows().await;
        Ok((narrowed > 0 && narrowed < all).then_some(()))
    })
    .await?;

    let narrowed = rows().await;

    SelectElement::new(&select)
        .await?
        .select_by_value("")
        .await
        .context("clearing the kind failed")?;
    ctx.wait_for("clearing the kind filter to widen it again", async || {
        Ok((rows().await > narrowed).then_some(()))
    })
    .await?;

    let search = ctx
        .find(By::Css("input[type=text]"))
        .await
        .context("the name search")?;
    ctx.retype(&search, "zzzzz").await?;
    ctx.wait_for_text("No ukuleles match the current query.")
        .await?;

    ctx.retype(&search, "").await?;
    ctx.wait_for("clearing the search to bring the rows back", async || {
        Ok((rows().await > 0).then_some(()))
    })
    .await
}

/// Elements of SVG and MathML, where a click on them was, and a link among them.
pub async fn svg(ctx: &Ctx) -> Result<()> {
    open(ctx, "Svg", "Link in SVG").await?;

    check_eq(count(ctx, "svg circle").await, 1, "the svg circle")?;
    check_eq(count(ctx, "svg path").await, 3, "the svg paths")?;
    check_eq(count(ctx, "svg a > title").await, 2, "the titles of links")?;
    check_eq(count(ctx, "math msup").await, 1, "the formula")?;

    // A selector finds `<a>` and `<title>` of HTML just as well, but in an SVG a browser shows
    // nothing of them. The name alone doesn't tell which one is meant, the parent does.
    for (root, namespace) in [
        ("svg", "http://www.w3.org/2000/svg"),
        ("math", "http://www.w3.org/1998/Math/MathML"),
    ] {
        let others = ctx
            .js_with(
                "const [root, namespace] = arguments;\
                 return Array.from(document.querySelectorAll(`${root}, ${root} *`))\
                     .filter((element) => element.namespaceURI !== namespace)\
                     .map((element) => element.localName).join();",
                vec![json!(root), json!(namespace)],
            )
            .await?;
        check_eq(
            others,
            json!(""),
            format!("the elements of another namespace in the <{root}>"),
        )?;
    }

    // The middle of the circle, at 50, 50 of the picture 100 by 200: 50 px above its middle.
    let picture = ctx.find(By::Css("svg")).await?;
    ctx.driver
        .action_chain()
        .move_to_element_with_offset(&picture, 0, -50)
        .click()
        .perform()
        .await
        .context("clicking the circle failed")?;
    // The browser puts the pointer on a whole pixel, and the picture may not be on one.
    ctx.wait_for_text("of 100 × 200").await?;
    let text = ctx.page_text().await?;
    let at: Vec<f64> = text
        .split_once("Clicked at ")
        .and_then(|(_, rest)| rest.split_once(" of"))
        .map(|(at, _)| {
            at.split(", ")
                .filter_map(|part| part.parse().ok())
                .collect()
        })
        .unwrap_or_default();
    ensure!(
        matches!(at[..], [x, y] if (x - 50.0).abs() <= 1.0 && (y - 50.0).abs() <= 1.0),
        "a click in the middle of the circle, at 50, 50, told as {at:?}"
    );

    // A click from a script has no pointer.
    ctx.js(
        "document.querySelector('svg').dispatchEvent(new MouseEvent('click', { bubbles: true }));",
    )
    .await?;
    ctx.wait_for_text("Clicked without a pointer").await?;

    // The app follows the link to its own page, as it does those of HTML. The browser would load
    // the page anew, with a new `window`.
    ctx.js("window.sameWindow = true;").await?;
    ctx.find(By::Css("svg a[href='/paint'] text"))
        .await
        .context("the link to the Paint tab")?
        .click()
        .await
        .context("clicking the link in the SVG failed")?;
    ctx.wait_for_path("/paint").await?;
    check_eq(
        ctx.js("return window.sameWindow === true;").await?,
        json!(true),
        "the link in the SVG opened the tab without loading the page",
    )
}

/// Canvases drawn from a `Computed<Drawing>`, a brush on pointer events, and stamps cut out of
/// an image.
///
/// What a canvas shows is read back from its bitmap. The marks done are on the lower of the
/// two canvases, so a stroke the mouse drew has to leave its color there - in the middle of the
/// paper, which the strokes below cross, and where a stamp is let go.
pub async fn paint(ctx: &Ctx) -> Result<()> {
    open(ctx, "Paint", "Draw with a mouse").await?;

    wait_for_paint(ctx, BLANK, "a blank paper").await?;

    ctx.find(By::Css("button[title='Red']"))
        .await
        .context("the red paint")?
        .click()
        .await
        .context("picking red failed")?;
    ctx.find(By::Css("button[title='Brush 14']"))
        .await
        .context("a brush")?
        .click()
        .await
        .context("picking a brush failed")?;

    stroke_across_the_middle(ctx).await?;
    wait_for_paint(ctx, RED, "the stroke, in red").await?;

    click_by_text(ctx, "button", "Undo").await?;
    wait_for_paint(ctx, BLANK, "Undo to take the stroke off").await?;

    // The picture belongs to the visit, not to the tab: it is drawn again on the canvases the
    // tab makes when it comes back.
    stroke_across_the_middle(ctx).await?;
    wait_for_paint(ctx, RED, "the stroke drawn again").await?;
    click_by_text(ctx, "a", "Svg").await?;
    ctx.wait_for_path("/svg").await?;
    click_by_text(ctx, "a", "Paint").await?;
    ctx.wait_for_path("/paint").await?;
    wait_for_paint(ctx, RED, "the picture to be there after another tab").await?;

    click_by_text(ctx, "button", "Clear").await?;
    wait_for_paint(ctx, BLANK, "Clear to take everything off").await?;

    // The star's button shows its own cell of the atlas: drawn whole, the atlas has nothing in
    // the middle, where its four cells meet.
    const STAR: &str = "button[title='Star'] canvas";
    wait_for_pixel(ctx, STAR, YELLOW, "the star on its button").await?;
    ctx.find(By::Css(STAR))
        .await
        .context("the star")?
        .click()
        .await
        .context("picking the star failed")?;

    let paper = find_paper(ctx).await?;
    ctx.driver
        .action_chain()
        .move_to_element_center(&paper)
        .click()
        .perform()
        .await
        .context("pasting the star failed")?;
    wait_for_paint(ctx, YELLOW, "the star pasted in the middle").await?;

    click_by_text(ctx, "button", "Undo").await?;
    wait_for_paint(ctx, BLANK, "Undo to take the star off").await
}

/// The pixel in the middle of the canvas, and whether its bitmap is as sharp as the screen, as a
/// sixth number, 1 if so.
///
/// Through a copy: asking the canvas for its WebGL context would make one, without the
/// attributes the demo asks for, if the demo hasn't made it yet. Made in a frame, after the
/// demo drew it: headless Chrome keeps the picture of a WebGPU canvas only until it shows it.
///
/// Sharp is the content box times `devicePixelRatio`, as the runtime fits the bitmap, the box
/// measured by a `ResizeObserver` too. Not `clientWidth`: it is rounded to a whole CSS pixel,
/// and at a ratio such as 1.5 the box is fractional, the canvas's border snapped to a device
/// pixel, 0.67 CSS pixels.
async fn middle_of_canvas(ctx: &Ctx) -> Result<Vec<u64>> {
    const SCRIPT: &str = r#"
        return new Promise((resolve) => requestAnimationFrame(() => {
            const canvas = document.querySelector('canvas');
            const [width, height] = [canvas.width, canvas.height];
            const copy = document.createElement('canvas');
            copy.width = width;
            copy.height = height;
            const context = copy.getContext('2d');
            context.drawImage(canvas, 0, 0);
            const pixel = context.getImageData(
                Math.floor(width / 2), Math.floor(height / 2), 1, 1,
            ).data;
            const observer = new ResizeObserver(([entry]) => {
                observer.disconnect();
                const ratio = window.devicePixelRatio || 1;
                const sharp = width === Math.round(entry.contentRect.width * ratio)
                    && height === Math.round(entry.contentRect.height * ratio);
                resolve([...pixel, sharp ? 1 : 0]);
            });
            observer.observe(canvas);
        }));
    "#;

    Ok(ctx
        .js(SCRIPT)
        .await?
        .as_array()
        .context("the pixel is not an array")?
        .iter()
        .filter_map(Value::as_u64)
        .collect())
}

/// The color the cube's canvas is cleared with, which a face is not.
const CUBE_BACKGROUND: [u64; 5] = [242, 242, 247, 255, 1];

/// Opaque, not the background, and on a bitmap as sharp as the screen.
fn is_face(pixel: &[u64]) -> bool {
    pixel.len() == 5 && pixel != CUBE_BACKGROUND && pixel[3] == 255 && pixel[4] == 1
}

/// The cube of the WebGL and WebGPU tabs: a face in the middle and, as it turns, another, the
/// frames counted, and the cube still in the middle of a narrower canvas.
async fn cube_turns(ctx: &Ctx) -> Result<()> {
    let mut first = Vec::new();
    ctx.wait_for(
        "a face of the cube in the middle, on a sharp bitmap",
        async || {
            first = middle_of_canvas(ctx).await?;
            Ok(is_face(&first).then_some(()))
        },
    )
    .await?;

    ctx.wait_for("another face as the cube turns", async || {
        let now = middle_of_canvas(ctx).await?;
        Ok((is_face(&now) && now != first).then_some(()))
    })
    .await?;

    // Counted over a second, so it shows once one has gone.
    ctx.wait_for("the frames of a second counted in the corner", async || {
        let label = ctx
            .js("return [...document.querySelectorAll('span')]\
                 .map((span) => span.textContent).find((text) => text.endsWith(' FPS')) ?? '';")
            .await?;
        let count = label
            .as_str()
            .and_then(|label| label.strip_suffix(" FPS"))
            .and_then(|count| count.parse::<u32>().ok());
        Ok(count.filter(|count| *count > 0).map(|_| ()))
    })
    .await?;

    // Narrower: a bitmap of the new size, the cube still in the middle of it. A face is on a
    // sharp bitmap, see `is_face`.
    ctx.js("document.querySelector('canvas').style.width = '240px';")
        .await?;
    ctx.wait_for("a sharp bitmap of the canvas's new size", async || {
        let narrower = ctx
            .js("return document.querySelector('canvas').clientWidth < 240;")
            .await?;
        Ok(
            (narrower.as_bool() == Some(true) && is_face(&middle_of_canvas(ctx).await?))
                .then_some(()),
        )
    })
    .await
}

/// A cube turning, drawn with WebGL.
///
/// The pixel in the middle of the canvas is read back, the browser keeping what was drawn for
/// that: one of the cube's faces is there, and as the cube turns, another.
pub async fn webgl(ctx: &Ctx) -> Result<()> {
    ctx.preserve_drawing_buffers().await?;
    open(ctx, "WebGL", "A cube drawn with WebGL 2").await?;
    cube_turns(ctx).await?;

    // Lost, as when the GPU resets: the picture goes, and comes back with the context, the cube's
    // objects made again.
    ctx.js(
        "const gl = document.querySelector('canvas').getContext('webgl2');\
            window.__lose = gl.getExtension('WEBGL_lose_context');\
            window.__lose.loseContext();",
    )
    .await?;
    ctx.wait_for("the picture to go with the context", async || {
        Ok((!is_face(&middle_of_canvas(ctx).await?)).then_some(()))
    })
    .await?;
    ctx.js("window.__lose.restoreContext();").await?;
    ctx.wait_for("the cube again once the context is back", async || {
        Ok(is_face(&middle_of_canvas(ctx).await?).then_some(()))
    })
    .await
}

/// The cube of the WebGL tab, drawn with WebGPU, read back the same way, a picture from a file
/// read back by WebGPU, and numbers doubled by a compute pass.
pub async fn webgpu(ctx: &Ctx) -> Result<()> {
    open(ctx, "WebGPU", "drawn with WebGPU, its turn").await?;
    cube_turns(ctx).await?;

    // Read back once drawn, on half the device pixels each way of its canvas, the second: at a
    // ratio of 1, 99 x 103 of the 198 x 206 CSS pixels inside its border. At 1.5 the border is
    // snapped to a device pixel, and the box is 298 x 310 device pixels, so measured as the
    // runtime measures it.
    ctx.wait_for_text("Doubled on the GPU: 2, 4, 6, 8").await?;
    let size = ctx
        .js(r#"
            return new Promise((resolve) => {
                const observer = new ResizeObserver(([entry]) => {
                    observer.disconnect();
                    const ratio = window.devicePixelRatio || 1;
                    const half = (css) => Math.max(1, Math.round(Math.round(css * ratio) * 0.5));
                    const { width, height } = entry.contentRect;
                    resolve(`of ${half(width)} x ${half(height)} pixels`);
                });
                observer.observe(document.querySelectorAll('canvas')[1]);
            });
        "#)
        .await?;
    ctx.wait_for_text(
        size.as_str()
            .context("the picture's size is not a string")?,
    )
    .await?;
    let middle = ctx.page_text().await?;
    ensure!(
        !middle.contains("The middle of the picture: rgb(255, 255, 255)"),
        "the picture is blank: {middle}"
    );

    // Its device lost, as when the GPU resets: the canvas gets another, on which the cube's
    // objects are made again, and it goes on turning.
    ctx.js(
        "window.__device = document.querySelector('canvas').getContext('webgpu')\
            .getConfiguration().device;\
            window.__device.destroy();",
    )
    .await?;
    ctx.wait_for("another device for the canvas", async || {
        let other = ctx
            .js(
                "const configuration = document.querySelector('canvas').getContext('webgpu')\
                    .getConfiguration();\
                 return configuration !== null && configuration.device !== window.__device;",
            )
            .await?;
        Ok((other.as_bool() == Some(true)).then_some(()))
    })
    .await?;
    let first = middle_of_canvas(ctx).await?;
    ctx.wait_for("the cube turning on it", async || {
        let now = middle_of_canvas(ctx).await?;
        Ok((is_face(&now) && now != first).then_some(()))
    })
    .await
}

/// `#e53935`, the red of the palette, `#fdd835`, the middle of the star stamp, and a pixel
/// nothing was drawn on.
const RED: [u64; 4] = [229, 57, 53, 255];
const YELLOW: [u64; 4] = [253, 216, 53, 255];
const BLANK: [u64; 4] = [0, 0, 0, 0];

/// The element with the paper's two canvases, which the pointer events go to.
async fn find_paper(ctx: &Ctx) -> Result<WebElement> {
    ctx.find(By::XPath("//div[canvas]"))
        .await
        .context("the paper")
}

/// A drag of the mouse across the middle of the paper, from left to right.
async fn stroke_across_the_middle(ctx: &Ctx) -> Result<()> {
    let paper = find_paper(ctx).await?;

    // From 40 px left of the middle to 40 px right of it.
    ctx.driver
        .action_chain()
        .move_to_element_with_offset(&paper, -40, 0)
        .click_and_hold()
        .move_by_offset(40, 0)
        .move_by_offset(40, 0)
        .release()
        .perform()
        .await
        .context("drawing a stroke failed")
}

/// Waits for the pixel in the middle of the paper's lower canvas to be `expected`, as RGBA.
async fn wait_for_paint(ctx: &Ctx, expected: [u64; 4], what: &str) -> Result<()> {
    // The stamps' canvases sit in their buttons.
    wait_for_pixel(ctx, "div > canvas", expected, what).await
}

/// Waits for the pixel in the middle of the first canvas `selector` finds to be `expected`, as
/// RGBA.
async fn wait_for_pixel(ctx: &Ctx, selector: &str, expected: [u64; 4], what: &str) -> Result<()> {
    const SCRIPT: &str = r#"
        const canvas = document.querySelector(arguments[0]);
        const data = canvas.getContext('2d').getImageData(
            Math.floor(canvas.width / 2), Math.floor(canvas.height / 2), 1, 1,
        ).data;
        return Array.from(data);
    "#;

    ctx.wait_for(what, async || {
        let pixel: Vec<u64> = ctx
            .js_with(SCRIPT, vec![Value::from(selector)])
            .await?
            .as_array()
            .context("the pixel is not an array")?
            .iter()
            .filter_map(Value::as_u64)
            .collect();
        Ok((pixel == expected).then_some(()))
    })
    .await
}
