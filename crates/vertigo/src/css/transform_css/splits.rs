/// Finds the first `wanted` outside of brackets, and tells whether everything before it, or in the
/// whole text if there is none, has its pair: brackets, quotes and comments.
///
/// It reads the text as a browser does, so it passes over the marks that mean nothing: those in
/// strings, in comments and in the address of an `url(...)` without quotes, and escaped ones.
fn find_mark(css: &str, wanted: u8) -> (Option<usize>, bool) {
    // All marks are ASCII, and no byte of a longer character is
    let css = css.as_bytes();
    // What closes the brackets opened so far
    let mut closing = Vec::new();
    let mut unpaired = false;
    let mut name_start = 0;
    let mut next = 0;

    while let Some(&byte) = css.get(next) {
        let index = next;
        next += 1;
        let after = &css[next..];

        if byte == wanted && closing.is_empty() {
            return (Some(index), !unpaired);
        }

        match byte {
            // Of a name, as an escaped character is
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'#' | b'@' | 0x80.. => {
                continue;
            }
            b'\\' => {
                unpaired |= after.is_empty();
                next += 1;
                continue;
            }
            b'"' | b'\'' => match find_unescaped(after, byte, b"\n\r\x0C") {
                Some(end) => next += end + 1,
                // An apostrophe, most likely, so what follows it still counts
                None => unpaired = true,
            },
            b'/' if after.starts_with(b"*") => {
                match after[1..].windows(2).position(|pair| pair == b"*/") {
                    Some(end) => next += end + 3,
                    None => return (None, false),
                }
            }
            b'(' => {
                closing.push(b')');

                // Without quotes, an address goes on to the closing bracket, whatever is in it
                if css[name_start..index].eq_ignore_ascii_case(b"url")
                    && !matches!(after.trim_ascii_start(), [b'"' | b'\'', ..])
                {
                    next += find_unescaped(after, b')', b"").unwrap_or(after.len());
                }
            }
            b'[' => closing.push(b']'),
            b'{' => closing.push(b'}'),
            b')' | b']' | b'}' => {
                if closing.last() == Some(&byte) {
                    closing.pop();
                } else {
                    unpaired = true;
                }
            }
            _ => {}
        }

        name_start = next;
    }

    (None, closing.is_empty() && !unpaired)
}

/// Offset of the first `wanted` that isn't escaped, unless one of `stops` comes before it
fn find_unescaped(css: &[u8], wanted: u8, stops: &[u8]) -> Option<usize> {
    let mut bytes = css.iter().enumerate();

    while let Some((index, byte)) = bytes.next() {
        if *byte == b'\\' {
            bytes.next();
        } else if *byte == wanted {
            return Some(index);
        } else if stops.contains(byte) {
            return None;
        }
    }

    None
}

// Splits rules into Vec
//
// "rule1; rule2;" -> ["rule1", "rule2"]
//
// "rule1 { subrule1; subrule2; }; rule2 { subrules3; subrule4; }" -> ["rule1 { subrule1; subrule2; }", "rule2 { ... }"]
//
// "rule { subrule1 { sub-subrule1; sub-subrule2 } }" -> ["rule { subrule1 { sub-subrule1; sub-subrule2 } }"]
//
// A rule with a bracket, a quote or a comment that has no pair is left out. All rules of a page are
// in one stylesheet, so an opening one would take the rules after it along, and a closing one would
// end the block of its class, with the rest of a value outside:
//
// "color: red } body { display: none }; width: 1px" -> ["width: 1px"]
//
pub fn css_split_rows(css: &str) -> Vec<&str> {
    let mut rows = Vec::new();
    let mut rest = css;

    while !rest.is_empty() {
        let (end, complete) = find_mark(rest, b';');
        let (row, after) = rest.split_at(end.unwrap_or(rest.len()));
        let row = row.trim();

        if !complete {
            log::error!("CSS left out, a bracket, quote or comment in it has no pair: {row}");
        } else if !row.is_empty() {
            rows.push(row);
        }

        rest = after.strip_prefix(';').unwrap_or_default();
    }

    rows
}

// Splits selector list by commas, which are not inside parentheses, brackets or strings
//
// ":hover, :is(:focus, :active)" -> [":hover", ":is(:focus, :active)"]
//
pub fn split_selector_list(selector: &str) -> Vec<&str> {
    let mut out: Vec<&str> = Vec::new();
    let mut rest = selector;

    while let (Some(end), _) = find_mark(rest, b',') {
        out.push(rest[..end].trim());
        rest = &rest[end + 1..];
    }

    out.push(rest.trim());

    out
}

// Split rule into key and value
pub fn css_row_split_to_pair(row: &str) -> Option<(&str, String)> {
    let chunks: Vec<&str> = row.split(':').collect();

    if chunks.len() < 2 {
        return None;
    }

    let key = chunks[0].trim();
    let attr: String = chunks[1..].join(":").trim().into();

    Some((key, attr))
}

// Splits a line at its first opening bracket and the one closing it
//
// ":hover { color: red; } x" -> (":hover", "color: red;", "x")
//
pub fn find_brackets(line: &str) -> Option<(&str, &str, &str)> {
    let (Some(start), true) = find_mark(line, b'{') else {
        return None;
    };
    let (start_word, block) = (&line[..start], &line[start + 1..]);

    let end = find_mark(block, b'}').0?;
    let (central_word, end_word) = (&block[..end], &block[end + 1..]);

    Some((start_word.trim(), central_word.trim(), end_word.trim()))
}

#[cfg(test)]
mod tests {
    use super::{css_row_split_to_pair, css_split_rows, find_brackets};

    #[test]
    fn test_css_split_rows_simple() {
        let css = "border-right: 3px solid #666;
            border-bottom: 4px solid #444;";

        let rows = css_split_rows(css);

        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0], "border-right: 3px solid #666");
        assert_eq!(rows[1], "border-bottom: 4px solid #444");
    }

    #[test]
    fn test_css_split_rows_hover() {
        let css = "transition: all .2s ease-in-out;

        :hover {
            transform: scale(1.2);
            box-shadow: 54px 54px 14px rgba(0, 0, 0, 0.3), 58px 58px 14px rgba(0, 0, 0, 0.2), 62px 62px 14px rgba(0, 0, 0, 0.1);
        };
        ";

        let rows = css_split_rows(css);

        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0], "transition: all .2s ease-in-out");

        assert_eq!(rows[1], ":hover {
            transform: scale(1.2);
            box-shadow: 54px 54px 14px rgba(0, 0, 0, 0.3), 58px 58px 14px rgba(0, 0, 0, 0.2), 62px 62px 14px rgba(0, 0, 0, 0.1);
        }");
    }

    #[test]
    fn test_css_split_rows_media_query_1() {
        let css = ":hover {
            transform: scale(1.2);
        };

        @media screen and (min-width: 600px) {
            :hover {
                transform: scale(1.5);
            }
        };
        ";

        let rows = css_split_rows(css);

        assert_eq!(rows.len(), 2);

        assert_eq!(
            rows[0],
            ":hover {
            transform: scale(1.2);
        }"
        );

        assert_eq!(
            rows[1],
            "@media screen and (min-width: 600px) {
            :hover {
                transform: scale(1.5);
            }
        }"
        );
    }

    #[test]
    fn test_css_split_rows_media_query_2() {
        let css = "color: black;

        :hover {
            color: white;
        };

        @media screen and (min-width: 600px) {
            color: red;

            :hover {
                green: green;
            }
        };

        @media screen and (min-width: 1200px) {
            color: blue;

            :hover {
                green: cyan;
            }
        };
        ";

        let rows = css_split_rows(css);

        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0], "color: black");

        assert_eq!(
            rows[1],
            ":hover {
            color: white;
        }"
        );

        assert_eq!(
            rows[2],
            "@media screen and (min-width: 600px) {
            color: red;

            :hover {
                green: green;
            }
        }"
        );

        assert_eq!(
            rows[3],
            "@media screen and (min-width: 1200px) {
            color: blue;

            :hover {
                green: cyan;
            }
        }"
        );
    }

    fn css_split_rows_pair(css: &str) -> Vec<(&str, String)> {
        let mut out = Vec::new();

        for row in css_split_rows(css) {
            let pair = css_row_split_to_pair(row);

            if let Some(pair) = pair {
                out.push(pair);
            } else {
                log::error!("Problem with parsing this css line: {row}");
            }
        }

        out
    }

    #[test]
    fn test_css_split_rows1() {
        let css = "cursor: pointer;";

        assert_eq!(css_split_rows(css), vec!("cursor: pointer"));

        let rows_pairs = css_split_rows_pair(css);

        assert_eq!(rows_pairs, vec!(("cursor", "pointer".into()),));
    }

    #[test]
    fn test_css_split_rows2() {
        let css = "border: 1px solid black; padding: 10px; background-color: #e0e0e0; margin-bottom: 10px ; ";

        assert_eq!(
            css_split_rows(css),
            vec!(
                "border: 1px solid black",
                "padding: 10px",
                "background-color: #e0e0e0",
                "margin-bottom: 10px"
            )
        );

        let rows_pairs = css_split_rows_pair(css);
        assert_eq!(
            rows_pairs,
            vec!(
                ("border", "1px solid black".into()),
                ("padding", "10px".into()),
                ("background-color", "#e0e0e0".into()),
                ("margin-bottom", "10px".into())
            )
        )
    }

    #[test]
    fn test_css_split_rows3() {
        let css = "border: 1px solid black; padding: 10px; background-color: #e0e0e0; margin-bottom: 10px   ";

        let rows = css_split_rows(css);
        assert_eq!(
            &rows,
            &vec!(
                "border: 1px solid black",
                "padding: 10px",
                "background-color: #e0e0e0",
                "margin-bottom: 10px"
            )
        );

        let rows_pairs = css_split_rows_pair(css);
        assert_eq!(
            rows_pairs,
            vec!(
                ("border", "1px solid black".into()),
                ("padding", "10px".into()),
                ("background-color", "#e0e0e0".into()),
                ("margin-bottom", "10px".into())
            )
        )
    }

    #[test]
    fn test_find_brackets() {
        let css = "";
        assert_eq!(find_brackets(css), None);
        let css = "1.0s infinite ease-in-out";
        assert_eq!(find_brackets(css), None);
        let css = "1.0s infinite ease-in-out { dsd }";
        assert_eq!(
            find_brackets(css),
            Some(("1.0s infinite ease-in-out", "dsd", ""))
        );
        let css = "1.0s infinite ease-in-out { dsd } fff";
        assert_eq!(
            find_brackets(css),
            Some(("1.0s infinite ease-in-out", "dsd", "fff"))
        );

        let css = "@media screen { color: white }";
        assert_eq!(
            find_brackets(css),
            Some(("@media screen", "color: white", ""))
        );
    }

    #[test]
    fn test_find_brackets_takes_the_one_closing_the_first() {
        assert_eq!(
            find_brackets(":hover { color: red; } :focus { color: blue; }"),
            Some((":hover", "color: red;", ":focus { color: blue; }"))
        );
        assert_eq!(
            find_brackets("@media print { :hover { color: red; }; }"),
            Some(("@media print", ":hover { color: red; };", ""))
        );
        assert_eq!(
            find_brackets("::after { content: '}'; }"),
            Some(("::after", "content: '}';", ""))
        );

        assert_eq!(find_brackets("} x {"), None);
        assert_eq!(find_brackets(":hover { color: red;"), None);
    }

    #[test]
    fn test_find_brackets_after_characters_outside_ascii() {
        // Inside the brackets, before the closing one
        let css = "::after { content: '✓'; }";
        assert_eq!(find_brackets(css), Some(("::after", "content: '✓';", "")));

        // Before the opening one, where cutting by the number of a character fell inside one
        let css = "[title='żółć'] { color: red; } x";
        assert_eq!(
            find_brackets(css),
            Some(("[title='żółć']", "color: red;", "x"))
        );
    }

    #[test]
    fn test_square_brackets() {
        let css1 = ".autocss_1 { color: white; }";
        assert_eq!(css_split_rows(css1), vec![".autocss_1 { color: white; }",]);

        let css2 = ":hover .autocss_2 { visibility: visible; }";
        assert_eq!(
            css_split_rows(css2),
            vec![":hover .autocss_2 { visibility: visible; }",]
        );

        let css3 = "color: red;
            .autocss_3 { color: white; }
        ";

        assert_eq!(
            css_split_rows(css3),
            vec!["color: red", ".autocss_3 { color: white; }",]
        );
    }
}
