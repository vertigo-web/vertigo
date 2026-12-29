//! In what order `dom!` evaluates what is in it and tells the browser about it.
//!
//! An app sees both: an expression can have side effects, and a handler that is there before the
//! children hears of what they do.

use std::cell::RefCell;

use crate as vertigo;
use crate::dev::{command::DriverDomCommand, inspect::log_start, inspect::log_take};
use crate::{DomNode, Value, css, dom, dom_element};

/// What each command does, without the ids, which depend on what else has run
fn told(commands: &[DriverDomCommand]) -> Vec<String> {
    commands
        .iter()
        .map(|command| match command {
            DriverDomCommand::CreateNode { name, .. } => format!("create <{name}>"),
            DriverDomCommand::CreateText { value, .. } => format!("create '{value}'"),
            DriverDomCommand::SetAttr { name, value, .. } => format!("set {name}={value}"),
            DriverDomCommand::InsertBefore { .. } => "insert".to_string(),
            DriverDomCommand::InsertCss { .. } => "css".to_string(),
            DriverDomCommand::CallbackAdd { event_name, .. } => format!("listen to {event_name}"),
            other => format!("{other:?}"),
        })
        .collect()
}

#[test]
fn an_element_is_made_in_the_order_it_is_written() {
    let red = css! {"color: red;"};
    let title = Value::new("new".to_string());
    let rows = ["one", "two"];

    log_start();

    let _root = dom! {
        <form id="edit" on_submit={|| ()} css={red} title={title}>
            "Name: "
            <input name="name" on_input={|_| ()} />
            {..rows}
            {5}
        </form>
    };

    let mut commands = told(&log_take());
    // The class and the css behind it have the number of the css among those of the other tests
    commands.retain(|command| command != "css" && !command.starts_with("set class="));

    assert_eq!(
        commands,
        [
            "create <form>",
            "set id=edit",
            "listen to submit",
            "set v-css=red",
            "set title=new",
            "create 'Name: '",
            "insert",
            "create <input>",
            "set name=name",
            "listen to input",
            "insert",
            // The spread is evaluated whole before any of it goes in
            "create 'one'",
            "create 'two'",
            "insert",
            "insert",
            "create '5'",
            "insert",
        ]
    );
}

#[test]
fn expressions_are_evaluated_in_the_order_they_are_written() {
    let seen = RefCell::new(Vec::new());
    let see = |what: &'static str| -> &'static str {
        seen.borrow_mut().push(what);
        what
    };

    let _root: DomNode = dom! {
        <div id={see("first")} title={see("second")}>
            {see("third")}
            <p id={see("fourth")}>{see("fifth")}</p>
            {..vec![see("sixth")]}
            {see("last")}
        </div>
    };

    assert_eq!(
        *seen.borrow(),
        [
            "first", "second", "third", "fourth", "fifth", "sixth", "last"
        ]
    );
}

/// The macro has a variable of its own for each element. One of the app with the same name is
/// another variable.
#[test]
fn a_variable_of_the_app_never_meets_the_one_of_the_macro() {
    let __element = "mine";
    let attrs = [("lang", __element)];

    log_start();

    let _element = dom_element! {
        <div id={__element} on_click={move |_| { let _ = __element; }} {..attrs}>
            <p title={__element}>{__element}</p>
            {..[__element]}
        </div>
    };

    assert_eq!(
        told(&log_take())
            .into_iter()
            .filter(|command| command.contains("mine"))
            .collect::<Vec<_>>(),
        [
            "set id=mine",
            "set lang=mine",
            "set title=mine",
            "create 'mine'",
            "create 'mine'",
        ]
    );
}

/// An early return from an expression in the element leaves nothing of it in the page
#[test]
fn an_element_abandoned_halfway_is_removed() {
    fn row(label: Option<&str>) -> Option<DomNode> {
        Some(dom! {
            <tr id="row">
                <td>"Name"</td>
                <td>{label?}</td>
            </tr>
        })
    }

    log_start();
    assert!(row(None).is_none());
    let commands = log_take();

    let count = |wanted: fn(&DriverDomCommand) -> bool| {
        commands.iter().filter(|command| wanted(command)).count()
    };
    assert_eq!(
        count(|command| matches!(command, DriverDomCommand::CreateNode { .. })),
        count(|command| matches!(command, DriverDomCommand::RemoveNode { .. })),
        "{commands:?}"
    );
    assert_eq!(
        count(|command| matches!(command, DriverDomCommand::CreateText { .. })),
        count(|command| matches!(command, DriverDomCommand::RemoveText { .. })),
        "{commands:?}"
    );
}
