//! `script_only` and `no_script_only`: which of the two is `hidden` on the server and which in
//! the browser.

use crate::{self as vertigo, dom, dom_element};
use crate::{
    dev::inspect::{DomDebugFragment, log_start},
    external_api::safe_wrappers::test_browser,
};

fn render() -> String {
    log_start();
    let more = dom_element! { <button>"More"</button> }.script_only();
    let next = dom_element! { <a href="?shown=20">"More"</a> }.no_script_only();
    let _footer = dom! {
        <nav>
            {more}
            {next}
        </nav>
    };
    DomDebugFragment::from_log().to_pseudo_html()
}

#[test]
fn the_server_hides_what_needs_the_script() {
    test_browser().set(false);

    assert_eq!(
        render(),
        "<nav><button hidden='hidden'>More</button><a href='?shown=20'>More</a></nav>"
    );
}

#[test]
fn the_browser_hides_the_stand_in() {
    test_browser().set(true);

    assert_eq!(
        render(),
        "<nav><button>More</button><a hidden='hidden' href='?shown=20'>More</a></nav>"
    );
}
