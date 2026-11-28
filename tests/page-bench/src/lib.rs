//! The subject of the page benchmarks, `tests/page-bench/frame.rs` and `load.rs`: as little of
//! an app as there can be, so that what they measure is vertigo, run as WASM in a real browser.
//!
//! - `/` counts its animation frames in a text: each frame changes one text node, a frame
//!   drawing little. The load suite takes the first frame counted for the app running.
//! - `/idle` asks for every frame too, and changes nothing after the first: what a frame costs
//!   before anything is drawn.
//! - `/image` is `/` with a picture over the text, as the first thing a page shows: 100 KB that
//!   hold the page's `load` up, which the browser downloads next to whatever vertigo asks for
//!   while the page loads. `picture.png` is a gradient with seeded noise, 220 x 165 pixels shown
//!   at twice the size, which compresses about as badly as a photo does.
//!
//! Only what vertigo had in 0.14 is used, so that the suites can be copied into the tree of an
//! older commit to compare with it.

use std::{cell::Cell, rc::Rc};

use vertigo::{DomNode, Value, dom, dom_element, get_driver, include_static, main, router::Router};

#[derive(Clone, Debug, PartialEq)]
enum Route {
    Text,
    Idle,
    Image,
}

impl From<String> for Route {
    fn from(path: String) -> Self {
        match path.as_str() {
            "/idle" => Route::Idle,
            "/image" => Route::Image,
            _ => Route::Text,
        }
    }
}

impl std::fmt::Display for Route {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let path = match self {
            Route::Text => "/",
            Route::Idle => "/idle",
            Route::Image => "/image",
        };
        f.write_str(&get_driver().route_to_public(path))
    }
}

/// One text changed per frame. During SSR, where no frame comes, it reads `Frames: 0`.
fn text() -> DomNode {
    let frames = Value::with_connect(0_u64, |frames| {
        let frames = frames.clone();
        get_driver().on_animation_frame(move |_time| frames.change(|count| *count += 1))
    });

    dom! { <p>"Frames: " {frames}</p> }
}

/// The text under a picture.
fn image() -> DomNode {
    let picture = include_static!("./picture.png");

    dom! {
        <div>
            <img src={picture} width="440" height="330" alt="" />
            {text()}
        </div>
    }
}

/// Frames that change nothing, but the first, which shows the harness that the app runs.
fn idle() -> DomNode {
    let running = Value::new(false);
    let frames = Rc::new(Cell::new(0_u64));

    let callback = get_driver().on_animation_frame({
        let running = running.clone();
        move |_time| {
            frames.set(frames.get() + 1);
            if frames.get() == 1 {
                running.set(true);
            }
        }
    });

    let status = running.map(|running| match running {
        true => "Idle: running".to_string(),
        false => "Idle".to_string(),
    });
    let page = dom_element! { <p>{status}</p> };
    page.append_drop_resource(callback);
    page.into()
}

#[main]
fn render() -> DomNode {
    let router = Router::<Route>::new_history_router();
    let page = router.route.render_value(|route| match route {
        Route::Text => text(),
        Route::Idle => idle(),
        Route::Image => image(),
    });

    dom! {
        <html>
            <head />
            <body>{page}</body>
        </html>
    }
}
