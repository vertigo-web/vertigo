use proc_macro2::{Span, TokenStream as TokenStream2};
use quote::{ToTokens, TokenStreamExt, quote};
use rstml::node::{KeyedAttribute, Node, NodeAttribute, NodeBlock};
use syn::{Ident, Lit, spanned::Spanned};

use crate::trace_tailwind::add_to_tailwind;

use super::commons::{
    extract_spread_block, generate_debug_class_name, is_component_name, is_default_block,
    parse_block_of_statements, take_block_or_literal_expr, unwrap_block_if_single,
};
use super::component::convert_to_component;

/// The local that `dom!` builds an element in, a statement for each attribute and child.
///
/// In place, because a chain of methods that take the element and give it back moves it at each
/// step, and the moves are more code than the calls. A name with the span of the macro is not in
/// scope in the code of the app, whatever that calls its own variables.
fn element_ident() -> Ident {
    Ident::new("__element", Span::mixed_site())
}

const HTML_ATTR_FORMAT_ERROR: &str =
    "in html node. Expected key=\"value\", key={value}, key={}, {value} or {..value} attribute.";

pub(super) fn convert_node(node: &Node, convert_to_dom_node: bool) -> TokenStream2 {
    let parent_span = node.span();

    let element = match node {
        Node::Fragment(_) => {
            emit_error!(parent_span, "Fragments not supported");
            return TokenStream2::new();
        }
        Node::Element(element) => element,
        _ => {
            emit_error!(parent_span, "Expected Element");
            return TokenStream2::new();
        }
    };

    let node_name = element.name().to_string();

    if is_component_name(&node_name) {
        return convert_to_component(node);
    }

    let el = element_ident();
    let mut out_attr = Vec::new();
    let mut out_spread_attrs = Vec::new();
    let mut out_child = Vec::new();
    let mut class_values = Vec::new();

    let mut push_attr = |name: String, value, is_str_literal, span| {
        check_element_has(&node_name, &name, span);
        push_attribute(
            name,
            value,
            is_str_literal,
            &mut out_attr,
            &mut class_values,
        )
    };

    for attr_item in element.attributes() {
        let span = attr_item.span();
        match attr_item {
            // Key-value attribute
            NodeAttribute::Attribute(KeyedAttribute {
                key,
                possible_value,
            }) => {
                let matches = take_block_or_literal_expr(possible_value, HTML_ATTR_FORMAT_ERROR);
                match matches {
                    (Some(value), None) => {
                        let outcome = if is_default_block(&value.block) {
                            quote! { vertigo::AttrValue::Static("") }
                        } else {
                            unwrap_block_if_single(&value.block)
                        };
                        push_attr(key.to_string(), outcome, false, span)
                    }
                    (None, Some(lit)) => push_attr(
                        key.to_string(),
                        lit.to_token_stream(),
                        matches!(lit.lit, Lit::Str(_)),
                        span,
                    ),
                    _ => (),
                }
            }
            // Try to use attribute value as key if no key provided
            NodeAttribute::Block(block) => {
                if let NodeBlock::ValidBlock(block) = block {
                    match block.stmts.len() {
                        0 => emit_error!(span, "Empty block {}", HTML_ATTR_FORMAT_ERROR),
                        _ => {
                            if let Some(new_block) =
                                extract_spread_block(block, |inmost_value| quote! { #inmost_value })
                            {
                                out_spread_attrs.push(quote! {
                                    let #el = #el.add_attr_group({
                                        #new_block
                                    });
                                });
                                continue;
                            }

                            let (key, value, _) = parse_block_of_statements(block);
                            push_attr(key.to_string(), quote! { #value }, false, span)
                        }
                    }
                } else {
                    emit_error!(span, "Invalid block {}", HTML_ATTR_FORMAT_ERROR);
                    continue;
                }
            }
        }
    }

    // Generate code glueing class= values with tw= values
    if !class_values.is_empty() {
        if let [(class_value, is_str_literal)] = class_values.as_slice() {
            out_attr.push(if *is_str_literal {
                quote! { #el.add_attr_static("class", #class_value); }
            } else {
                quote! { #el.add_attr("class", #class_value); }
            });
        } else {
            let mut output = quote! {};
            for (class_value, is_str_literal) in class_values {
                let class_value = as_static_attr_value(class_value, is_str_literal);
                output
                    .append_all(quote! { vertigo::IntoAttrValue::into_attr_value(#class_value), });
            }
            out_attr.push(quote! {
                #el.add_attr("class", vertigo::AttrValue::combine(vec![#output]));
            });
        }
    }

    if let Some(children) = node.children() {
        for child in children {
            child_to_tokens(child, &mut out_child);
        }
    }

    let dom_element = if out_attr.is_empty() && out_spread_attrs.is_empty() && out_child.is_empty()
    {
        quote! { vertigo::DomElement::new(#node_name) }
    } else {
        quote! {{
            let #el = vertigo::DomElement::new(#node_name);
            #(#out_attr)*
            #(#out_spread_attrs)*
            #(#out_child)*
            #el
        }}
    };

    if convert_to_dom_node {
        quote! {
            vertigo::DomNode::from(
                #dom_element
            )
        }
    } else {
        dom_element
    }
}

/// An attribute that only one element has. The element's name is known here and nowhere later:
/// `DomElement` and an `AttrGroup` take any name.
fn check_element_has(node_name: &str, attr_name: &str, span: Span) {
    // The messages come to the window, and the driver passes on the ones from the page in this
    // frame - anything else has no page of its own to hear from.
    if attr_name == "on_message" && node_name != "iframe" {
        emit_error!(
            span,
            "on_message works only on <iframe>: it gets the messages from the page in the frame"
        );
    }
    if attr_name == "on_media" && !matches!(node_name, "video" | "audio") {
        emit_error!(
            span,
            "on_media works only on <video> and <audio>: nothing else plays"
        );
    }
}

/// A string literal in the source is a `&'static str`, and saying so spares the runtime two
/// heap allocations per attribute - `AttrValue::from(&str)` cannot tell a literal from a
/// borrow of a local, so it has to copy into an `Rc<String>`. Only the macro knows.
fn as_static_attr_value(value: TokenStream2, is_str_literal: bool) -> TokenStream2 {
    if is_str_literal {
        quote! { vertigo::AttrValue::Static(#value) }
    } else {
        value
    }
}

fn push_attribute(
    name: String,
    value: TokenStream2,
    is_str_literal: bool,
    out_attr: &mut Vec<TokenStream2>,
    class_values: &mut Vec<(TokenStream2, bool)>,
) {
    // Store used class name for tailwind bundler
    if name.as_str() == "tw" {
        let span = value.span();
        let output = match add_to_tailwind(value) {
            Ok(output) => output,
            Err(err) => {
                emit_error!(span, err);
                return;
            }
        };
        class_values.push((output, is_str_literal));
        return;
    }

    if name.as_str() == "class" {
        class_values.push((value, is_str_literal));
        return;
    }

    let el = element_ident();

    let method_str = match name.as_str() {
        "draw"
        | "hook_key_down"
        | "hook_key_up"
        | "hook_window_focus"
        | "hook_visibility"
        | "hook_scroll"
        | "hook_pointer_lock"
        | "hook_fullscreen"
        | "hook_pointer_move"
        | "hook_pointer_up"
        | "hook_pointer_cancel"
        | "hook_pointer_down_outside"
        | "hook_parent_message"
        | "on_blur"
        | "on_focus"
        | "on_focus_in"
        | "on_focus_out"
        | "on_change"
        | "on_change_file"
        | "on_change_checked"
        | "on_click"
        | "on_dropfile"
        | "on_input"
        | "on_intersect"
        | "on_key_down"
        | "on_key_up"
        | "on_load"
        | "on_media"
        | "on_message"
        | "on_mouse_down"
        | "on_mouse_enter"
        | "on_mouse_leave"
        | "on_mouse_up"
        | "on_pointer_down"
        | "on_pointer_move"
        | "on_pointer_up"
        | "on_pointer_cancel"
        | "on_resize"
        | "on_scroll"
        | "on_submit"
        | "on_wheel" => &name,

        "css" => {
            let class_name = generate_debug_class_name(&value);
            out_attr.push(quote! { #el.add_css(#value, #class_name); });
            return;
        }

        _ => {
            // A literal has a `&'static str` value and a name known here, so it can skip
            // `AttrValue` entirely - see `DomElement::attr_static`.
            out_attr.push(if is_str_literal {
                quote! { #el.add_attr_static(#name, #value); }
            } else {
                quote! { #el.add_attr(#name, #value); }
            });
            return;
        }
    };

    let method = Ident::new(method_str, value.span());

    out_attr.push(quote! {
        let #el = #el.#method(#value);
    });
}

fn child_to_tokens(child: &Node, out_child: &mut Vec<TokenStream2>) {
    let el = element_ident();

    match child {
        Node::Text(txt) => {
            out_child.push(quote! { #el.add_child_text(#txt); });
        }
        Node::Element(element) => {
            let tag_name = element.name().to_string();
            let node_ready = if is_component_name(&tag_name) {
                convert_to_component(child)
            } else {
                convert_node(child, false)
            };
            out_child.push(quote! { #el.add_child(#node_ready); });
        }
        Node::Block(block) => {
            if let NodeBlock::ValidBlock(block) = block {
                if block.stmts.is_empty() {
                    emit_warning!(block.span(), "Missing expression");
                } else {
                    let spread_block = extract_spread_block(block, |value| {
                        quote! {
                            #value
                                .into_iter()
                                .map(|item| vertigo::EmbedDom::embed(item))
                                .collect::<Vec<_>>()
                        }
                    });

                    let new_block = if let Some(new_block) = spread_block {
                        quote! { #el.add_children({ #new_block }); }
                    } else {
                        let value = unwrap_block_if_single(block);
                        quote! { #el.add_embedded(#value); }
                    };

                    out_child.push(new_block)
                }
            } else {
                emit_error!(block.span(), "Invalid block");
            }
        }
        node => {
            emit_error!(
                node.span(),
                "Unsupported node type {} as a child",
                node.r#type()
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use quote::quote;

    fn run_push_attribute(
        name: &str,
        value: TokenStream2,
    ) -> (Vec<TokenStream2>, Vec<(TokenStream2, bool)>) {
        run_push_attribute_lit(name, value, false)
    }

    fn run_push_attribute_lit(
        name: &str,
        value: TokenStream2,
        is_str_literal: bool,
    ) -> (Vec<TokenStream2>, Vec<(TokenStream2, bool)>) {
        let mut out_attr = Vec::new();
        let mut class_values = Vec::new();
        push_attribute(
            name.to_string(),
            value,
            is_str_literal,
            &mut out_attr,
            &mut class_values,
        );
        (out_attr, class_values)
    }

    fn without_whitespace(tokens: &TokenStream2) -> String {
        tokens
            .to_string()
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect()
    }

    /// A literal in the source has a `&'static str` value, and only the macro knows that -
    /// `AttrValue::from(&str)` cannot tell a literal from a borrow of a local.
    ///
    /// It routes to `attr_static`, which skips `AttrValue` altogether. That matters for more
    /// than the two allocations it saves: the enum has four reactive variants, and reaching
    /// them from a shared non-generic function keeps `Computed`, `Value` and their drop glue
    /// linked into applications that use no reactive attributes at all. Measured on the
    /// js-framework-benchmark entry, going through `AttrValue` here cost 12kB of wasm.
    #[test]
    fn test_string_literal_takes_the_static_path() {
        let (out_attr, _) = run_push_attribute_lit("id", quote! { "main" }, true);
        let emitted = without_whitespace(&out_attr[0]);
        assert!(
            emitted.contains(".add_attr_static(\"id\",\"main\")"),
            "expected the static path, got: {emitted}"
        );
    }

    /// A class is held back until the end - `tw=` and `class=` are glued together first - so
    /// the literal flag has to travel with it.
    #[test]
    fn test_string_literal_class_keeps_its_literal_flag() {
        let (out_attr, class_values) = run_push_attribute_lit("class", quote! { "row" }, true);
        assert!(out_attr.is_empty());
        let (value, is_str_literal) = &class_values[0];
        assert!(is_str_literal, "a literal class must be marked as one");
        assert_eq!(without_whitespace(value), "\"row\"");
    }

    /// Anything that is not a literal has to keep going through `Into<AttrValue>`, because
    /// its lifetime is unknown here.
    #[test]
    fn test_non_literal_is_left_alone() {
        let (out_attr, _) = run_push_attribute("id", quote! { some_variable });
        let emitted = without_whitespace(&out_attr[0]);
        assert!(
            !emitted.contains("attr_static") && !emitted.contains("AttrValue::Static"),
            "a non-literal must not be claimed as static: {emitted}"
        );
    }

    #[test]
    fn test_push_attribute_plain_attr() {
        let (out_attr, class_values) = run_push_attribute("id", quote! { "main" });
        assert_eq!(out_attr.len(), 1);
        // Token streams have spaces, e.g. `. attr (` - compare without whitespace
        let s: String = out_attr[0]
            .to_string()
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        assert!(
            s.contains(".add_attr("),
            "Expected .add_attr call, got: {s}"
        );
        assert!(s.contains("\"id\""), "Expected attribute name, got: {s}");
        assert!(class_values.is_empty());
    }

    #[test]
    fn test_push_attribute_event_handlers() {
        let event_attrs = [
            "on_click",
            "on_change",
            "on_input",
            "on_intersect",
            "on_blur",
            "on_focus",
            "on_focus_in",
            "on_focus_out",
            "on_submit",
            "on_key_down",
            "on_key_up",
            "on_load",
            "on_media",
            "on_message",
            "on_mouse_down",
            "on_mouse_enter",
            "on_mouse_leave",
            "on_mouse_up",
            "on_dropfile",
            "on_wheel",
            "on_pointer_down",
            "on_pointer_move",
            "on_pointer_up",
            "on_pointer_cancel",
            "on_resize",
            "on_scroll",
            "hook_key_down",
            "hook_key_up",
            "hook_window_focus",
            "hook_visibility",
            "hook_scroll",
            "hook_pointer_lock",
            "hook_fullscreen",
            "hook_pointer_move",
            "hook_pointer_up",
            "hook_pointer_cancel",
            "hook_pointer_down_outside",
            "hook_parent_message",
        ];
        for attr in event_attrs {
            let (out_attr, class_values) = run_push_attribute(attr, quote! { my_handler });
            assert_eq!(out_attr.len(), 1, "Expected 1 attr entry for {attr}");
            let s = out_attr[0].to_string();
            assert!(s.contains(attr), "Expected method name {attr} in: {s}");
            assert!(
                class_values.is_empty(),
                "Unexpected class_values for {attr}"
            );
        }
    }

    /// `form` is the HTML attribute that ties a button or a field to a form elsewhere on the
    /// page (`<button form="edit">`), not a shorthand for `on_submit`.
    #[test]
    fn test_push_attribute_form_is_an_attribute() {
        let (out_attr, _) = run_push_attribute("form", quote! { form_id });
        assert_eq!(out_attr.len(), 1);
        let s = without_whitespace(&out_attr[0]);
        assert!(
            s.contains(".add_attr(\"form\",form_id)"),
            "Expected the form attribute, got: {s}"
        );

        let (out_attr, _) = run_push_attribute_lit("form", quote! { "edit" }, true);
        let s = without_whitespace(&out_attr[0]);
        assert!(
            s.contains(".add_attr_static(\"form\",\"edit\")"),
            "Expected the form attribute, got: {s}"
        );
    }

    #[test]
    fn test_push_attribute_class() {
        // "class" values go into class_values, not out_attr
        let (out_attr, class_values) = run_push_attribute("class", quote! { "my-class" });
        assert!(
            out_attr.is_empty(),
            "class should not go to out_attr directly"
        );
        assert_eq!(class_values.len(), 1);
    }

    #[test]
    fn test_push_attribute_css() {
        // "css" emits .add_css and does NOT populate class_values
        let (out_attr, class_values) = run_push_attribute("css", quote! { my_css_value });
        assert_eq!(out_attr.len(), 1);
        let s = out_attr[0].to_string();
        assert!(s.contains("add_css"), "Expected add_css, got: {s}");
        assert!(class_values.is_empty());
    }

    #[test]
    fn test_push_attribute_multiple_classes_accumulated() {
        let mut out_attr = Vec::new();
        let mut class_values = Vec::new();
        push_attribute(
            "class".to_string(),
            quote! { "foo" },
            true,
            &mut out_attr,
            &mut class_values,
        );
        push_attribute(
            "class".to_string(),
            quote! { "bar" },
            true,
            &mut out_attr,
            &mut class_values,
        );
        // Both should accumulate in class_values
        assert_eq!(class_values.len(), 2);
        assert!(out_attr.is_empty());
    }
}
