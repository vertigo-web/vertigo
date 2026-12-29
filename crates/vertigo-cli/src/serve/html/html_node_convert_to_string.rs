use super::{HtmlNode, html_element::HtmlElement};
use html_escape::{encode_quoted_attribute, encode_safe};
use std::collections::VecDeque;
use std::{borrow::Cow, collections::BTreeMap};

enum ChildMode {
    Child {
        children: Vec<HtmlNode>,
        inline: bool,
    },
    Text(String),
}

pub fn convert_to_string(root: HtmlNode, pretty: bool) -> String {
    let mut result = vec!["<!DOCTYPE html>".to_owned()];

    if pretty {
        result.push("\n".to_string())
    }

    let root_ident = match pretty {
        true => Format::some(),
        false => Format::none(),
    };

    html_node_to_string(&mut result, root_ident, Namespace::Html, root);

    result.concat()
}

fn html_node_to_string(
    result: &mut Vec<String>,
    ident: Format,
    namespace: Namespace,
    node: HtmlNode,
) {
    let mut ident_str = ident.get();

    match node {
        HtmlNode::Element(element) => {
            let is_self_closing = is_self_closing(&element);
            let el_name = encode_safe(&element.name);
            let attrs = attributes_to_string(element.attr);

            let l_chevron_str = ident.l_chevron();
            let l_chevron = l_chevron_str.as_str();

            if is_self_closing {
                let line = [l_chevron, &el_name, &attrs, ident.self_closing()];

                result.push(line.concat());
                return;
            }

            let r_chevron = ident.r_chevron();

            match get_render_child_mode(element.children) {
                ChildMode::Child { children, inline } => {
                    // Treat <pre> and inline (mixed text+element) content as
                    // preformatted: whitespace is significant, so don't inject
                    // indentation/newlines around the children.
                    let preformatted = el_name == "pre" || inline;
                    let inner_ident = if ident.is_some() && !preformatted {
                        ident.add(2)
                    } else {
                        Format::none()
                    };

                    let first_text = match children.first() {
                        Some(HtmlNode::Text(text)) => text.as_str(),
                        _ => "",
                    };

                    // open tag
                    let line = [
                        l_chevron,
                        &el_name,
                        &attrs,
                        inner_ident.r_chevron(),
                        line_break_for_parser(&element.name, first_text),
                    ];
                    result.push(line.concat());

                    // render child
                    let inner_namespace = namespace.inside(&element.name);
                    for child in children {
                        html_node_to_string(result, inner_ident, inner_namespace, child);
                    }

                    // If preformatted then do not ident the close tag
                    if preformatted {
                        ident_str.clear();
                    }

                    // close tag
                    let line = [&ident_str, "</", &el_name, r_chevron];
                    result.push(line.concat());
                }
                ChildMode::Text(text) => {
                    let line_break = line_break_for_parser(&element.name, &text);
                    // In HTML, the parser takes the text of these two as it is. In SVG and
                    // MathML it reads it as any other, `&lt;` as `<`
                    let is_raw = namespace == Namespace::Html
                        && is_one_of(&element.name, &["script", "style"]);
                    let escaped_text = if is_raw {
                        Cow::from(text)
                    } else {
                        encode_safe(&text)
                    };

                    let line = [
                        //open tag - no line break for formatting: it would become part of
                        // the text (`<a>\nLink</a>`)
                        l_chevron,
                        &el_name,
                        &attrs,
                        ">",
                        line_break,
                        // content
                        &escaped_text,
                        //close tag
                        "</",
                        &el_name,
                        r_chevron,
                    ];

                    result.push(line.concat());
                }
            }
        }
        HtmlNode::Text(text) => {
            result.push(format!("{ident_str}{}", encode_safe(&text)));
        }
        HtmlNode::Comment(comment) => {
            result.push(format!("{ident_str}<!--{}-->", encode_safe(&comment)));
        }
    }
}

const SELF_CLOSING_TAGS: [&str; 14] = [
    "area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source",
    "track", "wbr",
];

fn is_self_closing(element: &HtmlElement) -> bool {
    SELF_CLOSING_TAGS.contains(&element.name.as_str())
}

/// To the parser, the name of an element is the same in any letter case.
fn is_one_of(name: &str, tags: &[&str]) -> bool {
    tags.iter().any(|tag| name.eq_ignore_ascii_case(tag))
}

/// The parser drops a line break right after the open tag of `<pre>`, `<textarea>` and
/// `<listing>` - content starting with one needs another in front, or loses it.
fn line_break_for_parser(name: &str, content: &str) -> &'static str {
    let drops_it = is_one_of(name, &["pre", "textarea", "listing"]);

    if drops_it && content.starts_with('\n') {
        "\n"
    } else {
        ""
    }
}

fn attributes_to_string(attr: BTreeMap<String, String>) -> String {
    let mut line = Vec::new();
    for (name, value) in attr.iter() {
        line.push(format!(
            " {}=\"{}\"",
            encode_safe(&name),
            encode_quoted_attribute(&value)
        ));
    }
    line.concat()
}

fn get_render_child_mode(element: VecDeque<HtmlNode>) -> ChildMode {
    let mut result: Vec<HtmlNode> = Vec::new();
    let mut last_text: Option<Vec<String>> = None;

    for child in element {
        match child {
            HtmlNode::Text(child_text) => {
                last_text_add(&mut last_text, child_text);
            }
            HtmlNode::Comment(_) => {}
            element => {
                if let Some(text) = last_text_get(&mut last_text) {
                    result.push(HtmlNode::Text(text));
                }

                result.push(element);
            }
        };
    }

    if let Some(text) = last_text_get(&mut last_text) {
        result.push(HtmlNode::Text(text));
    }

    let last = result.pop();

    // Nothing inside is written the same as empty text - `<textarea></textarea>`, not a line
    // break and indentation: the parser drops the line break, but the indentation would be
    // the textarea's value
    let Some(last) = last else {
        return ChildMode::Text(String::new());
    };

    if result.is_empty()
        && let HtmlNode::Text(last) = last
    {
        return ChildMode::Text(last);
    }

    result.push(last);

    // Mixed content (a text node interleaved with other children) is an inline
    // formatting context where whitespace is significant.
    let inline = result.iter().any(|n| matches!(n, HtmlNode::Text(_)));

    ChildMode::Child {
        children: result,
        inline,
    }
}

fn last_text_add(last_text: &mut Option<Vec<String>>, text: String) {
    if let Some(last_text) = last_text {
        last_text.push(text);
        return;
    }

    *last_text = Some(vec![text]);
}

fn last_text_get(last_text: &mut Option<Vec<String>>) -> Option<String> {
    let prev = std::mem::take(last_text);
    prev.map(|inner| inner.concat())
}

/// What the parser takes the content of an element for, which tells how it reads the text there.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Namespace {
    Html,
    Svg,
    MathMl,
}

impl Namespace {
    /// The one inside `element`, when `element` itself is in this one.
    fn inside(self, element: &str) -> Self {
        match self {
            Self::Html if is_one_of(element, &["svg"]) => Self::Svg,
            Self::Html if is_one_of(element, &["math"]) => Self::MathMl,
            // The elements of SVG and MathML that have HTML in them
            Self::Svg if is_one_of(element, &["foreignObject", "desc", "title"]) => Self::Html,
            Self::MathMl if is_one_of(element, &["mi", "mo", "mn", "ms", "mtext"]) => Self::Html,
            same => same,
        }
    }
}

#[derive(Clone, Copy)]
struct Format {
    ident: Option<usize>,
}

impl Format {
    fn some() -> Format {
        Format { ident: Some(0) }
    }

    fn none() -> Format {
        Format { ident: None }
    }

    fn get(&self) -> String {
        match self.ident {
            Some(ident) => " ".repeat(ident),
            None => String::new(),
        }
    }

    fn add(&self, up_value: usize) -> Self {
        Self {
            ident: self.ident.map(|value| value + up_value),
        }
    }

    fn is_some(&self) -> bool {
        self.ident.is_some()
    }

    fn l_chevron(&self) -> String {
        if self.is_some() {
            [&self.get(), "<"].concat()
        } else {
            "<".to_string()
        }
    }

    fn r_chevron(&self) -> &'static str {
        if self.is_some() { ">\n" } else { ">" }
    }

    fn self_closing(&self) -> &'static str {
        if self.is_some() { " />\n" } else { " />" }
    }
}

#[cfg(test)]
mod tests {
    use crate::serve::html::{HtmlNode, html_element::HtmlElement};

    use super::convert_to_string;

    #[test]
    fn html_pre_formatting() {
        let div: HtmlNode = HtmlElement::new("div")
            .child(
                HtmlElement::new("pre")
                    .child(
                        HtmlElement::new("span")
                            .child(HtmlNode::Text("    ".into()))
                            .into(),
                    )
                    .child(
                        HtmlElement::new("span")
                            .child(HtmlNode::Text("let".into()))
                            .into(),
                    )
                    .child(
                        HtmlElement::new("span")
                            .child(HtmlNode::Text(" ".into()))
                            .into(),
                    )
                    .child(
                        HtmlElement::new("span")
                            .child(HtmlNode::Text("x".into()))
                            .into(),
                    )
                    .child(
                        HtmlElement::new("span")
                            .child(HtmlNode::Text(" ".into()))
                            .into(),
                    )
                    .child(
                        HtmlElement::new("span")
                            .child(HtmlNode::Text(";".into()))
                            .into(),
                    )
                    .child(
                        HtmlElement::new("span")
                            .child(HtmlNode::Text("\n".into()))
                            .into(),
                    )
                    .into(),
            )
            .child(HtmlElement::new("img").into())
            .into();

        let output = convert_to_string(div.clone(), true);

        assert_eq!(
            output,
            "<!DOCTYPE html>
<div>
  <pre><span>    </span><span>let</span><span> </span><span>x</span><span> </span><span>;</span><span>\n</span></pre>
  <img />
</div>
"
        );

        let output = convert_to_string(div, false);

        assert_eq!(
            output,
            "<!DOCTYPE html><div><pre><span>    </span><span>let</span><span> </span><span>x</span><span> </span><span>;</span><span>\n</span></pre><img /></div>"
        );
    }

    #[test]
    fn html_text_and_empty_elements_get_no_extra_whitespace() {
        // The text of an element, and the lack of it, are the content - formatting may only
        // add whitespace between elements
        let div: HtmlNode = HtmlElement::new("div")
            .child(
                HtmlElement::new("h1")
                    .child(HtmlNode::Text("Title".into()))
                    .into(),
            )
            .child(
                HtmlElement::new("a")
                    .attr("href", "/panel/")
                    .child(HtmlNode::Text("Panel".into()))
                    .into(),
            )
            .child(HtmlElement::new("textarea").attr("name", "text").into())
            .child(HtmlElement::new("div").into())
            .into();

        assert_eq!(
            convert_to_string(div.clone(), true),
            "<!DOCTYPE html>
<div>
  <h1>Title</h1>
  <a href=\"/panel/\">Panel</a>
  <textarea name=\"text\"></textarea>
  <div></div>
</div>
"
        );

        assert_eq!(
            convert_to_string(div, false),
            "<!DOCTYPE html><div><h1>Title</h1><a href=\"/panel/\">Panel</a><textarea name=\"text\"></textarea><div></div></div>"
        );
    }

    #[test]
    fn html_leading_line_break_survives_the_parser() {
        // The parser drops a line break right after `<textarea>` and `<pre>`, so the one their
        // content starts with needs another in front - any other element keeps it as it is
        let div: HtmlNode = HtmlElement::new("div")
            .child(
                HtmlElement::new("textarea")
                    .child(HtmlNode::Text("\nsecond line".into()))
                    .into(),
            )
            .child(
                HtmlElement::new("pre")
                    .child(HtmlNode::Text("\nfn ".into()))
                    .child(
                        HtmlElement::new("b")
                            .child(HtmlNode::Text("main".into()))
                            .into(),
                    )
                    .into(),
            )
            .child(
                HtmlElement::new("div")
                    .child(HtmlNode::Text("\nkept".into()))
                    .into(),
            )
            .into();

        assert_eq!(
            convert_to_string(div.clone(), true),
            concat!(
                "<!DOCTYPE html>\n",
                "<div>\n",
                "  <textarea>\n\nsecond line</textarea>\n",
                "  <pre>\n\nfn <b>main</b></pre>\n",
                "  <div>\nkept</div>\n",
                "</div>\n",
            )
        );

        assert_eq!(
            convert_to_string(div, false),
            "<!DOCTYPE html><div><textarea>\n\nsecond line</textarea><pre>\n\nfn <b>main</b></pre><div>\nkept</div></div>"
        );
    }

    #[test]
    fn html_style_and_script_are_escaped_where_the_parser_unescapes_them() {
        let text = "a > b { background: url(/?a=1&copy=2) } /* <b> */";
        let escaped =
            "a &gt; b { background: url(&#x2F;?a=1&amp;copy=2) } &#x2F;* &lt;b&gt; *&#x2F;";

        // The elements around it, and how its text is written there
        let cases: [(&[&str], &str); 13] = [
            (&["div"], text),
            (&["svg"], escaped),
            (&["SVG", "g"], escaped),
            (&["svg", "foreignObject"], text),
            (&["svg", "foreignobject", "div"], text),
            (&["svg", "foreignObject", "svg"], escaped),
            (&["svg", "title"], text),
            (&["svg", "desc"], text),
            (&["math"], escaped),
            (&["math", "mtext"], text),
            (&["math", "mi", "svg", "a"], escaped),
            // An `<svg>` in a `<math>` is of MathML too
            (&["math", "svg", "foreignObject"], escaped),
            (&["foreignObject", "mi"], text),
        ];

        for (parents, expected) in cases {
            for name in ["style", "script", "STYLE"] {
                let element = HtmlElement::new(name).child(HtmlNode::Text(text.into()));
                let root = parents.iter().rev().fold(element, |child, parent| {
                    HtmlElement::new(*parent).child(child.into())
                });
                // What comes after them is in HTML again
                let after = HtmlElement::new(name).child(HtmlNode::Text(text.into()));
                let body = HtmlElement::new("body")
                    .child(root.into())
                    .child(after.into());

                let html = convert_to_string(body.into(), false);

                let written: Vec<&str> = html
                    .split(&format!("<{name}>"))
                    .skip(1)
                    .filter_map(|rest| rest.split_once(&format!("</{name}>")))
                    .map(|(written, _)| written)
                    .collect();
                assert_eq!(written, [expected, text], "<{name}> in {parents:?}");
            }
        }
    }

    #[test]
    fn html_inline_mixed_content_no_extra_whitespace() {
        // A paragraph mixing text with inline elements must not have whitespace
        // injected around the inline elements, otherwise the server-rendered
        // output differs from the dynamic (hydrated) DOM and the page flickers.
        let div: HtmlNode = HtmlElement::new("div")
            .child(
                HtmlElement::new("p")
                    .child(HtmlNode::Text("a [".into()))
                    .child(
                        HtmlElement::new("a")
                            .attr("href", "https://example.com")
                            .child(HtmlNode::Text("x".into()))
                            .into(),
                    )
                    .child(HtmlNode::Text("] b".into()))
                    .into(),
            )
            .into();

        let pretty = convert_to_string(div.clone(), true);

        assert_eq!(
            pretty,
            "<!DOCTYPE html>
<div>
  <p>a [<a href=\"https://example.com\">x</a>] b</p>
</div>
"
        );

        // The inline content of the <p> is byte-identical to the unformatted
        // render, which is what the dynamic DOM produces.
        let plain = convert_to_string(div, false);

        assert_eq!(
            plain,
            "<!DOCTYPE html><div><p>a [<a href=\"https://example.com\">x</a>] b</p></div>"
        );
    }
}
