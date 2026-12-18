use crate as vertigo;
use crate::dev::inspect::{DomDebugFragment, log_start};
use crate::{DropFileEvent, MessageEvent, dom};

#[test]
fn button_on_click() {
    let handler = |_| ();

    log_start();

    let _el = dom! {
        <button on_click={handler} />
    };

    let html = DomDebugFragment::from_log().to_pseudo_html();
    assert_eq!(html, "<button click=1 />");
}

#[test]
fn form_on_submit() {
    let handler = || ();

    log_start();

    let _el = dom! {
        <form on_submit={handler} />
    };

    let html = DomDebugFragment::from_log().to_pseudo_html();
    assert_eq!(html, "<form submit=1 />");
}

#[test]
fn button_form_outside_of_it() {
    let form_id = "edit".to_string();

    log_start();

    let _el = dom! {
        <div>
            <form id="edit" on_submit={|| ()} />
            <button type="submit" form={form_id}>"Save"</button>
        </div>
    };

    let html = DomDebugFragment::from_log().to_pseudo_html();
    assert_eq!(
        html,
        "<div><form id='edit' submit=1 /><button form='edit' type='submit'>Save</button></div>"
    );
}

#[test]
fn no_keys() {
    let src = "cat.png";
    let alt = "Not dog";

    log_start();

    let _el = dom! {
        <img {src} {alt} />
    };

    let html = DomDebugFragment::from_log().to_pseudo_html();
    assert_eq!(html, "<img alt='Not dog' src='cat.png' />");
}

#[test]
fn default_values() {
    log_start();

    let _el = dom! {
        <img
            src={Default::default()}
            alt={}
        />
    };

    let html = DomDebugFragment::from_log().to_pseudo_html();
    assert_eq!(html, "<img alt='' src='' />");
}

#[test]
fn input_on_change_file() {
    let handler = |_: DropFileEvent| ();

    log_start();

    let _el = dom! {
        <input type="file" on_change_file={handler} />
    };

    let html = DomDebugFragment::from_log().to_pseudo_html();
    assert_eq!(html, "<input type='file' change_file=1 />");
}

#[test]
fn input_on_change_checked() {
    let handler = |_: bool| ();

    log_start();

    let _el = dom! {
        <input type="checkbox" on_change_checked={handler} />
    };

    let html = DomDebugFragment::from_log().to_pseudo_html();
    assert_eq!(html, "<input type='checkbox' change_checked=1 />");
}

#[test]
fn iframe_on_message() {
    let handler = |_: MessageEvent| ();

    log_start();

    let _el = dom! {
        <iframe src="https://player.example.com/" on_message={handler} />
    };

    let html = DomDebugFragment::from_log().to_pseudo_html();
    assert_eq!(
        html,
        "<iframe src='https://player.example.com/' message=1 />"
    );
}

#[test]
fn any_element_hook_parent_message() {
    let handler = |_: MessageEvent| ();

    log_start();

    let _el = dom! {
        <div hook_parent_message={handler}>"Signed in"</div>
    };

    let html = DomDebugFragment::from_log().to_pseudo_html();
    assert_eq!(html, "<div hook_parent_message=1>Signed in</div>");
}

#[test]
fn input_on_change_file_accept() {
    let handler = |_: DropFileEvent| ();
    let accept = "image/*";

    log_start();

    let _el = dom! {
        <input type="file" {accept} on_change_file={handler} />
    };

    let html = DomDebugFragment::from_log().to_pseudo_html();
    assert_eq!(html, "<input accept='image/*' type='file' change_file=1 />");
}

#[test]
fn references() {
    let src = "cat.png";
    let alt = "Not dog";

    log_start();

    let _el = dom! {
        <img src={&src} {&alt} />
    };

    let html = DomDebugFragment::from_log().to_pseudo_html();
    assert_eq!(html, "<img alt='Not dog' src='cat.png' />");
}
