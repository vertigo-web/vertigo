//! Brackets, quotes and comments without a pair, as a value embedded in `css!` can have them

use crate::css::next_id::NextId;

use super::super::transform_css;

/// What a class gets with `value` as a color, in the middle of its rules
fn with_color(value: &str) -> Vec<(String, String)> {
    let css = format!("font-size: 20px;\ncolor: {value};\nwidth: 100px;");
    transform_css(&css, &NextId::new()).1
}

fn class(rules: &str) -> (String, String) {
    (".autocss_1".into(), rules.into())
}

#[test]
fn test_unpaired_closing_bracket() {
    for value in [
        "red }",
        "} red",
        "red)",
        "red ]",
        "rgb(1, 2, 3))",
        "red } x",
    ] {
        assert_eq!(
            with_color(value),
            vec![class("font-size: 20px; width: 100px")],
            "{value}"
        );
    }
}

#[test]
fn test_unpaired_opening_bracket_goes_on_to_the_end() {
    for value in [
        "red {",
        "rgb(1, 2",
        "red [",
        "red } x {",
        "rgb[1)",
        "red /* why",
        "url(a'b.png",
    ] {
        assert_eq!(with_color(value), vec![class("font-size: 20px")], "{value}");
    }
}

#[test]
fn test_unpaired_quote() {
    for value in ["O'Neil", "\"red", "'red\"", "'a' 'b"] {
        assert_eq!(
            with_color(value),
            vec![class("font-size: 20px; width: 100px")],
            "{value}"
        );
    }
}

#[test]
fn test_value_with_a_rule_for_the_page() {
    // Closing the block of the class
    assert_eq!(
        with_color("red; } body { display: none"),
        vec![class("font-size: 20px; color: red")]
    );

    // After a block that has its pair
    assert_eq!(
        with_color("red; :hover { color: blue } body { display: none }"),
        vec![
            (".autocss_1:hover".into(), "color: blue".into()),
            class("font-size: 20px; color: red; width: 100px")
        ]
    );
    assert_eq!(
        with_color("red; @media print { color: blue } body { display: none }"),
        vec![
            class("font-size: 20px; color: red"),
            ("@media print".into(), ".autocss_1 { color: blue }".into()),
            class("width: 100px")
        ]
    );
}

#[test]
fn test_unpaired_opening_bracket_after_a_closing_one_in_quotes() {
    assert_eq!(
        with_color("red; :hover[title=\"}\"] {"),
        vec![class("font-size: 20px; color: red")]
    );
}

#[test]
fn test_brackets_and_quotes_that_mean_nothing() {
    for value in [
        "'}'",
        "\"it's {\"",
        r#""\"}""#,
        r"\}",
        "url(a{b'c.png)",
        "URL( a;b(.png )",
        "url(\"a)b\")",
        "red /* } ' */",
    ] {
        assert_eq!(
            with_color(value),
            vec![class(&format!(
                "font-size: 20px; color: {value}; width: 100px"
            ))],
            "{value}"
        );
    }
}
