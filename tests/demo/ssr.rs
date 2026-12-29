//! The checks in this run that need a real request to the server.
//!
//! Everything in `tabs` navigates by clicking, which is client-side routing: the server is
//! never asked for a route, so nothing there touches SSR, the plain-text handler, or the
//! status a route sets. Each check below starts with a real page load for that reason.

use vertigo_testing::{prelude::*, thirtyfour::WebElement};

use crate::{
    Ctx,
    helpers::{check_eq, click_by_text},
    tabs::row_button,
};

/// Load the Driver tab for real, and check what hydration left behind.
///
/// `SsrTest` renders one tree on the server and a deliberately different one in the browser -
/// different depth, different order, different number of children. Hydration has to end up at
/// the browser's tree, and this is the only place in the run that can say whether it did: by
/// the time `tabs::driver` runs the panel a second time, it has been built in the browser
/// from scratch and no server tree was ever in the document to reconcile.
pub async fn hydration(ctx: &Ctx) -> Result<()> {
    println!("  -> SSR hydration");

    ctx.driver
        .goto(ctx.url("/driver"))
        .await
        .context("goto /driver failed")?;

    // First, because it only appears once the wasm has taken over. Everything after it is a
    // statement about the finished document rather than about one caught mid-hydration - and
    // an assertion about text being *absent* would otherwise pass on a page that had not
    // rendered yet.
    ctx.wait_for_text("Rendered by: browser").await?;

    // The server's tree is gone: its marker, its extra anchor, and the `<hr/>` with it.
    ctx.wait_for_no_text("Rendered by: server").await?;
    ctx.wait_for_no_text("Only the server draws this link")
        .await?;

    // ...and the browser's is what stands, including depth the server never sent.
    ctx.wait_for_text("Only the browser draws this, three levels down")
        .await?;

    // The two fields carry the same values the server sent, in the order the *browser* asks
    // for. Hydration that paired nodes up by position and stopped there would leave these the
    // way they arrived, which is the other way round. They're the fields beside the marker: the
    // page has fields of `HydrationKeepsState` too.
    let fields = ctx
        .find_all(By::XPath("//div[div='Rendered by: browser']/input"))
        .await
        .context("looking for the fields of SsrTest failed")?;
    check_eq(
        read_values(&fields).await?,
        ["field two", "field one"],
        "hydration should have left the fields in the browser's order, not the server's",
    )?;

    // The browser renders these two anchors without an href. A server node adopted as-is would
    // still be carrying one.
    for text in ["Shared link one", "Shared link two"] {
        check_eq(
            anchor_href(ctx, text).await?,
            None,
            format!(
                "the browser's {text:?} carries no href, so hydration should have removed the \
                 server's"
            ),
        )?;
    }

    Ok(())
}

/// Every server-rendered node on a route should be adopted, not rebuilt.
///
/// This is the check that says hydration *happened*. The one above asserts the tree it ends up
/// with, which a full client-side rebuild satisfies just as well - so it passed throughout the
/// period when the first DOM batch reached the browser without `<body>` in it, hydration
/// matched nothing, and the server's markup was thrown away wholesale.
pub async fn hydration_is_complete(ctx: &Ctx) -> Result<()> {
    println!("  -> SSR hydration coverage");

    // `/svg` is in here deliberately: SVG elements keep their own casing in `tagName`, so
    // matching them against an uppercased name never succeeded and the whole subtree was
    // deleted and rebuilt. Links and titles in it still were with a list of SVG's own tags,
    // as HTML has elements of these names too.
    //
    // So is `/lazy-list`: its list is fetched, and a browser that doesn't start with the list the
    // server fetched renders "Loading…" where the server rendered the rows. That text finds a
    // node to match, so every vnode still matches - it's the rows that are thrown away, which
    // only `discarded` shows.
    //
    // And `/paint`: the server sends its canvases empty, and their drawings come with the batch
    // that hydrates them. With `/webgl` and `/webgpu`, the calls of WebGL and WebGPU do too.
    for route in ["/", "/svg", "/lazy-list", "/paint", "/webgl", "/webgpu"] {
        // Waits for the report itself. Waiting for a text instead, "Game Of Life" say, races
        // the boot: the menu is in the server-rendered HTML already, so the text is there
        // before the wasm is, and the report sometimes is not yet.
        ctx.open(route)
            .await
            .with_context(|| format!("loading {route} failed"))?;

        let report = ctx.hydration_report().await?;

        ensure!(
            report.root_found,
            "{route}: hydration never found <body> in the first DOM batch, so the \
             server-rendered markup was replaced instead of adopted - {report:?}"
        );

        ensure!(
            report.hydratable > 0,
            "{route}: nothing to hydrate, which means this check proves nothing - {report:?}"
        );

        check_eq(
            report.matched,
            report.hydratable,
            format!(
                "{route}: hydration left {} of {} vnodes unmatched, so that much of the \
                 server-rendered page was rebuilt - {report:?}",
                report.hydratable.saturating_sub(report.matched),
                report.hydratable,
            ),
        )?;

        check_eq(
            report.discarded,
            Some(0),
            format!(
                "{route}: hydration removed server-rendered elements nothing in the browser's \
                 tree took, so that much of the server-rendered page was thrown away - {report:?}"
            ),
        )?;

        println!(
            "     {route}: {}/{} matched, {} discarded, {} markers skipped, {} vnodes in batch",
            report.matched,
            report.hydratable,
            report.discarded.unwrap_or_default(),
            report.skipped,
            report.total
        );
    }

    Ok(())
}

/// What a visitor did with the page before the app started has to be there once it has.
///
/// Hydration adopts the nodes the server rendered rather than building new ones, which is what
/// keeps the state the browser gave them. Taking an adopted node out of the document and putting
/// it back, even right where it was, drops that state: the field loses its focus, the frame
/// loads again. So does setting an iframe's `srcdoc` to the value it already has, and the
/// `value` or `checked` of a field to what the server rendered.
///
/// The visitor is a script that runs in every new document before the page's own: once the
/// document is parsed it types into a field and clicks two checkboxes, and then into the
/// textarea. The app can't have started by then: its wasm is only requested by the page's
/// script, and arrives in a later task.
pub async fn hydration_keeps_state(ctx: &Ctx) -> Result<()> {
    println!("  -> SSR hydration keeps what the visitor did");

    let added = ctx
        .driver
        .cdp()
        .send_raw(
            "Page.addScriptToEvaluateOnNewDocument",
            json!({ "source": VISITOR }),
        )
        .await
        .context("adding the visitor's script failed")?;

    let checked = check_state_kept(ctx).await;

    // For this page load only: the checks after this one load pages of their own.
    ctx.driver
        .cdp()
        .send_raw(
            "Page.removeScriptToEvaluateOnNewDocument",
            json!({ "identifier": added["identifier"] }),
        )
        .await
        .context("removing the visitor's script failed")?;

    checked
}

/// Types into the field with the `value` from the server, unchecks the checkbox the server
/// checked and checks the other one, then clicks into the textarea, once the page is parsed, and
/// notes whether the app had started by then.
///
/// It also notes how far the frame is from the field: the page shouldn't move when the app
/// starts.
const VISITOR: &str = r#"
    if (window === top) {
        window.fieldToFrame = () => {
            const field = document.querySelector('textarea[placeholder="Click here before the app starts"]');
            return field.nextElementSibling.getBoundingClientRect().left - field.getBoundingClientRect().right;
        };
        document.addEventListener('DOMContentLoaded', () => {
            const field = (name) => document.querySelector(`input[name="${name}"]`);
            field('text-from-server').value = 'Typed before the app started';
            field('checked-by-server').checked = false;
            field('unchecked-by-server').checked = true;
            document.querySelector('textarea[placeholder="Click here before the app starts"]').focus();
            window.visitorWasFirst = window.__vertigo_hydration === undefined
                && document.activeElement.tagName === 'TEXTAREA';
            window.fieldToFrameBefore = fieldToFrame();
        });
    }
"#;

/// What the fields the visitor changed show: the text of one, whether the others are checked.
const FIELDS: &str = r#"
    const field = (name) => document.querySelector(`input[name="${name}"]`);
    return {
        "text-from-server": field('text-from-server').value,
        "checked-by-server": field('checked-by-server').checked,
        "unchecked-by-server": field('unchecked-by-server').checked,
    };
"#;

async fn check_state_kept(ctx: &Ctx) -> Result<()> {
    ctx.open("/driver")
        .await
        .context("loading /driver failed")?;

    // Without this, the check below would pass on a field that was never focused, or was only
    // focused once the app had started.
    check_eq(
        ctx.js("return window.visitorWasFirst ?? null").await?,
        json!(true),
        "the visitor should have clicked into the field before the app started",
    )?;

    check_eq(
        ctx.js("return document.activeElement.tagName").await?,
        json!("TEXTAREA"),
        "hydration took the focus away from the field the visitor had clicked into",
    )?;

    // The app gives the fields the `value` and `checked` the server rendered, and what the
    // visitor typed and clicked stays
    check_eq(
        ctx.js(FIELDS).await?,
        json!({
            "text-from-server": "Typed before the app started",
            "checked-by-server": false,
            "unchecked-by-server": true,
        }),
        "hydration put back over what the visitor did with the fields what the server rendered",
    )?;

    // Whitespace between them in the server's HTML is a space on the page until hydration
    // takes it out, as the browser's tree has none.
    check_eq(
        ctx.js("return fieldToFrame()").await?,
        ctx.js("return window.fieldToFrameBefore").await?,
        "the frame moved when the app started - left: the gap to the field after, right: before",
    )?;

    ctx.wait_for("the frame to load", async || {
        let loads = ctx.js("return window.frameLoads ?? 0").await?;
        Ok((loads.as_u64() >= Some(1)).then_some(()))
    })
    .await?;

    // A reload that hydration started lands a moment later, as a navigation of its own - so the
    // count has to stay at one for a while, not just be one now.
    for _ in 0..10 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        let loads = ctx.js("return window.frameLoads").await?;
        ensure!(
            loads == json!(1),
            "hydration reloaded the frame: it has loaded {loads} times"
        );
    }

    Ok(())
}

/// A file the visitor picked before the app started is there for the app once it has:
/// hydration adopts the file input the server rendered, with what was picked into it, and
/// `DomElementRef::files` reads it from there.
///
/// The visitor is a script that runs in every new document before the page's own, as in
/// [`hydration_keeps_state`]. Once the document is parsed it picks a file by handing the input
/// the files of a `DataTransfer`, made in the page - a script can't fill the file dialog.
pub async fn hydration_keeps_picked_files(ctx: &Ctx) -> Result<()> {
    println!("  -> SSR hydration keeps the files picked before the app started");

    let added = ctx
        .driver
        .cdp()
        .send_raw(
            "Page.addScriptToEvaluateOnNewDocument",
            json!({ "source": PICKER }),
        )
        .await
        .context("adding the visitor's script failed")?;

    let checked = check_files_kept(ctx).await;

    // For this page load only, as above.
    ctx.driver
        .cdp()
        .send_raw(
            "Page.removeScriptToEvaluateOnNewDocument",
            json!({ "identifier": added["identifier"] }),
        )
        .await
        .context("removing the visitor's script failed")?;

    checked
}

/// Picks a file into the input once the page is parsed, and notes whether the app had started by
/// then.
const PICKER: &str = r#"
    if (window === top) {
        document.addEventListener('DOMContentLoaded', () => {
            const input = document.querySelector('input[type=file]');
            const picked = new DataTransfer();
            picked.items.add(new File(['Ala ma kota'], 'vertigo-demo-early.txt', { type: 'text/plain' }));
            input.files = picked.files;
            window.pickerWasFirst = window.__vertigo_hydration === undefined
                && input.files.length === 1;
        });
    }
"#;

async fn check_files_kept(ctx: &Ctx) -> Result<()> {
    ctx.open("/upload")
        .await
        .context("loading /upload failed")?;

    // Without this, the check below would pass on a file picked once the app had started.
    check_eq(
        ctx.js("return window.pickerWasFirst ?? null").await?,
        json!(true),
        "the visitor should have picked the file before the app started",
    )?;

    click_by_text(ctx, "button", "Send in slices").await?;

    // The content of the file `PICKER` makes
    let sum: u32 = "Ala ma kota".bytes().map(u32::from).sum();
    ctx.wait_for_text(&format!(
        "Sent vertigo-demo-early.txt: 11 bytes in 1 slices, sum {sum}"
    ))
    .await
}

async fn read_values(fields: &[WebElement]) -> Result<Vec<String>> {
    let mut values = Vec::new();

    for field in fields {
        values.push(
            field
                .prop("value")
                .await
                .context("reading a field failed")?
                .unwrap_or_default(),
        );
    }

    Ok(values)
}

/// The `href` of the anchor whose text is `text`, if it still has one.
async fn anchor_href(ctx: &Ctx, text: &str) -> Result<Option<String>> {
    for anchor in ctx
        .find_all(By::Css("a"))
        .await
        .context("looking for anchors failed")?
    {
        if anchor.text().await.unwrap_or_default().trim() == text {
            return anchor.attr("href").await.context("reading href failed");
        }
    }

    bail!("no anchor reading {text:?}")
}

/// Load `/js-api-access` for real, scroll it down and reload it: the browser puts the page back
/// where it was, maybe before the app has started, when no scroll will tell of it any more -
/// `hook_scroll` has to say where the page is right after it starts.
pub async fn page_scroll_after_reload(ctx: &Ctx) -> Result<()> {
    println!("  -> hook_scroll after a reload");

    ctx.open("/js-api-access")
        .await
        .context("loading /js-api-access failed")?;
    ctx.wait_for_text("Page scrolled: 0 px").await?;
    ctx.js("window.scrollTo(0, 1500)").await?;
    ctx.wait_for_text("Page scrolled: 1500 px").await?;

    ctx.reload().await?;
    ctx.wait_for(
        "the browser to put the page back where it was",
        async || Ok((ctx.scroll_y().await? == 1500.0).then_some(())),
    )
    .await?;
    ctx.wait_for_text("Page scrolled: 1500 px").await
}

/// Load `/fetch` as a real page load and require that the browser did not re-fetch.
///
/// `/fetch` is the right route for this: it fetches during SSR against an absolute URL, so the
/// server's `awc` reaches the stub the same way the browser would.
pub async fn fetch_cache(ctx: &Ctx) -> Result<()> {
    println!("  -> SSR fetch cache");

    // Until the wasm has started, nothing in the browser could have fetched anything, and the
    // check below would pass for nothing. The posts alone don't tell: they are in the
    // server-rendered HTML.
    ctx.open("/fetch").await.context("loading /fetch failed")?;

    // Rendered at all - so the server prefetched, embedded, and the browser decoded. A cache
    // that arrived as `Resource::Error` would leave the list empty and fail here instead.
    ctx.wait_for_text("post = stub post 1").await?;
    ctx.wait_for_text("post = stub post 5").await?;

    // ...and rendered without asking for them again. The request carries `ttl_minutes(10)`, so
    // a hit cannot expire mid-run: any request here means the cache was missed, not refreshed.
    let requests = requested_resources(ctx)
        .await?
        .into_iter()
        .filter(|name| name.contains("/fetch/posts"))
        .collect::<Vec<_>>();

    ensure!(
        requests.is_empty(),
        "the browser re-fetched what the server had already put in `data-fetch-cache`: {requests:?}\n\
         The posts still rendered, so this is not a visible break - it is the SSR fetch cache \
         no longer being consumed, and every visitor paying a round-trip for it."
    );

    Ok(())
}

/// Load `/lazy-list` as a real page load and require that the browser did not re-fetch the list.
///
/// The same as [`fetch_cache`], but for `LazyListCache`: the list comes from a relative
/// `/api/items`, which the server fetches during SSR through its own proxy.
pub async fn lazy_list_fetch_cache(ctx: &Ctx) -> Result<()> {
    println!("  -> SSR fetch cache of LazyListCache");

    ctx.open("/lazy-list")
        .await
        .context("loading /lazy-list failed")?;

    // A cache that was missed shows "Loading ..." from the start of the app until its own
    // request returns, so once the items are there, such a request has completed and shows up
    // in resource timing below.
    for seeded in ["Apples", "Bread", "Coffee"] {
        ctx.wait_for_text(seeded).await?;
    }

    // `/api/items/{id}` would be a request for a single item, not for the list.
    let requests = requested_resources(ctx)
        .await?
        .into_iter()
        .filter(|name| name.ends_with("/api/items"))
        .collect::<Vec<_>>();

    ensure!(
        requests.is_empty(),
        "the browser re-fetched the list the server had already put in `data-fetch-cache`: \
         {requests:?}"
    );

    Ok(())
}

/// Load `/lazy-list`, change the list, and open the tab again: the cache the tab creates as it
/// opens has to fetch the list, not start with the one the server fetched for the page load.
///
/// What the server fetched is for the first render, which builds the page the server rendered
/// once more. After that it may be stale - here it is, an item is added in between - and a cache
/// created later would show the list as it was at the page load, without ever fetching it. The
/// store can't show that, as it is created once, in the first render. The line the tab renders
/// from a cache of its own can.
pub async fn fetch_cache_is_for_first_render(ctx: &Ctx) -> Result<()> {
    println!("  -> SSR fetch cache only for the first render");

    let when_opened = By::XPath(
        "//p[starts-with(normalize-space(.), 'When the tab opened, the server had:')]/span",
    );

    ctx.open("/lazy-list")
        .await
        .context("loading /lazy-list failed")?;
    ctx.wait_for_text_of(when_opened.clone(), "Apples, Bread, Coffee")
        .await?;

    // The row of a new item shows the placeholder id until the server has saved it.
    let name_field = ctx
        .find(By::Css("input"))
        .await
        .context("the new-item field")?;
    ctx.retype(&name_field, "Eggs").await?;
    click_by_text(ctx, "button", "Add").await?;
    ctx.wait_for_text("Eggs").await?;
    ctx.wait_for_no_text("#0").await?;

    // Away and back without a page load, which creates the tab and its cache anew.
    click_by_text(ctx, "a", "Home").await?;
    ctx.wait_for_text("A reactive Real-DOM library").await?;
    click_by_text(ctx, "a", "Lazy List").await?;
    ctx.wait_for_text_of(when_opened, "Apples, Bread, Coffee, Eggs")
        .await?;

    // Leave the list as the other checks expect it. The row reads "(pending)" until the server
    // has deleted the item, and a request still running when the next check loads a page would
    // end with an error in the console.
    row_button(ctx, "Eggs", "Delete").await?;
    ctx.wait_for_no_text("(pending)").await
}

/// Names (URLs) of the resources the page requested, from resource timing.
async fn requested_resources(ctx: &Ctx) -> Result<Vec<String>> {
    let timings = ctx
        .js("return performance.getEntriesByType('resource').map((entry) => entry.name);")
        .await
        .context("reading resource timings failed")?;

    let names = timings
        .as_array()
        .context("resource timings should be an array")?
        .iter()
        .filter_map(|name| name.as_str().map(str::to_string))
        .collect::<Vec<_>>();

    // Resource timing has to be recording something, or a filter over it is vacuous and a check
    // would pass however broken the cache was. The page loads a `.wasm` at minimum.
    ensure!(
        names.iter().any(|name| name.ends_with(".wasm")),
        "resource timing recorded no wasm request, so it is not recording fetches either \
         and this check proves nothing. Recorded: {names:?}"
    );

    Ok(names)
}

/// The plain-text handler: `get_driver().plains(..)` in `demo/app/src/lib.rs`.
///
/// Nothing about it involves the app's DOM - it answers before any route is rendered - so
/// clicking around could never reach it. Read through the browser rather than with an HTTP
/// client so that what is checked is what a crawler would actually be served.
pub async fn robots_txt(ctx: &Ctx) -> Result<()> {
    println!("  -> robots.txt");

    ctx.driver
        .goto(ctx.url("/robots.txt"))
        .await
        .context("goto /robots.txt failed")?;

    let body = ctx.page_text().await.context("reading robots.txt failed")?;

    ensure!(
        body.contains("User-Agent: *") && body.contains("Disallow: /search"),
        "robots.txt should be the app's plain-text answer, got {body:?}"
    );

    Ok(())
}

/// The address [`not_found`] asks for. Its 404s in the console are that check's own doing.
pub const NOT_FOUND_PATH: &str = "/no-such-page";

/// An unknown address: the app renders Not Found, and the server answers 404.
///
/// The status is the half that has never been covered. `set_status` does nothing unless
/// `is_server()`, so it only takes effect on a real request - and it leaves no trace in the
/// DOM, which means the page rendering correctly says nothing about it. Asked for with a
/// `fetch` from a page already on the origin, because WebDriver will not report the status of
/// a navigation.
pub async fn not_found(ctx: &Ctx) -> Result<()> {
    println!("  -> 404");

    let url = ctx.url(NOT_FOUND_PATH);
    ctx.driver
        .goto(&url)
        .await
        .context("goto an unknown page failed")?;

    ctx.wait_for_text("Page Not Found").await?;

    const SCRIPT: &str = r#"
        const [url, done] = arguments;
        fetch(url).then((response) => done(response.status)).catch(() => done(-1));
    "#;

    let status = ctx
        .driver
        .execute_async(SCRIPT, vec![json!(url)])
        .await
        .context("fetching the unknown page failed")?
        .json()
        .clone();

    check_eq(
        status.as_i64(),
        Some(404),
        format!("an unknown route should answer 404, not {status}"),
    )
}
