//! `serde_json::Value` and [`JsJson`] both ways, the way the browser reads and writes JSON. So
//! a server with serde and an app with `AutoJsJson` can test that they agree on the same types,
//! and vertigo-cli talks to the API during SSR as the browser does.

use serde_json::{Map, Number, Value};

use super::{JsJson, JsJsonNumber, JsObject};

/// JSON from serde as the app gets it from the browser, which parses it with `JSON.parse`: every
/// number is an `f64`.
///
/// With [`to_json`](crate::to_json) and `serde_json::Value::from(JsJson)` it checks, f. ex. in
/// a test, that a type shared with a server on serde reads and writes the same JSON on both
/// sides:
///
/// ```rust
/// use vertigo::{AutoJsJson, JsJson, from_json, to_json};
///
/// #[derive(AutoJsJson, Debug, PartialEq)]
/// struct Post {
///     id: u64,
///     title: String,
/// }
///
/// // What the server answers, f. ex. `serde_json::to_value(&post)`
/// let answer = serde_json::json!({ "id": 5, "title": "Hello" });
/// let post: Post = from_json(JsJson::from(answer)).unwrap();
/// assert_eq!(post, Post { id: 5, title: "Hello".to_string() });
///
/// // What the server gets when the app sends the post back
/// let body = serde_json::Value::from(to_json(post));
/// assert_eq!(body.to_string(), r#"{"id":5,"title":"Hello"}"#);
/// ```
impl From<Value> for JsJson {
    fn from(value: Value) -> Self {
        match value {
            Value::Null => JsJson::Null,
            Value::Bool(true) => JsJson::True,
            Value::Bool(false) => JsJson::False,
            Value::Number(number) => JsJson::Number(JsJsonNumber(number_to_f64(&number))),
            Value::String(text) => JsJson::String(text),
            Value::Array(items) => JsJson::List(items.into_iter().map(JsJson::from).collect()),
            Value::Object(fields) => {
                let mut object = JsObject::new();
                for (key, value) in fields {
                    object.insert(key, JsJson::from(value));
                }
                JsJson::Object(object)
            }
        }
    }
}

/// A `JsJson` as the browser sends it as a body, with `JSON.stringify`: a whole number without
/// a fraction (`5`, not `5.0`) and above 2^53 in the browser's digits, a field that is
/// `undefined` left out of its object, `undefined` elsewhere and a number that isn't finite as
/// `null`, and bytes as a list of numbers.
///
/// The example is at `From<serde_json::Value> for JsJson`.
impl From<JsJson> for Value {
    fn from(json: JsJson) -> Self {
        match json {
            JsJson::Null | JsJson::Undefined => Value::Null,
            JsJson::True => Value::Bool(true),
            JsJson::False => Value::Bool(false),
            JsJson::Number(JsJsonNumber(number)) => number_from_f64(number),
            JsJson::String(text) => Value::String(text),
            JsJson::List(items) => Value::Array(items.into_iter().map(Value::from).collect()),
            JsJson::Object(object) => Value::Object(
                object
                    .into_iter()
                    .filter(|(_, value)| !matches!(value, JsJson::Undefined))
                    .map(|(key, value)| (key, Value::from(value)))
                    .collect::<Map<_, _>>(),
            ),
            JsJson::Vec(bytes) => Value::Array(bytes.into_iter().map(Value::from).collect()),
        }
    }
}

fn number_to_f64(number: &Number) -> f64 {
    // Only with serde_json's `arbitrary_precision` a number may not fit, f. ex. `1e400`, which
    // `JSON.parse` makes infinite, and so does `parse`
    number
        .as_f64()
        .unwrap_or_else(|| number.to_string().parse().unwrap_or(f64::NAN))
}

fn number_from_f64(number: f64) -> Value {
    if number.fract() == 0.0 {
        // Up to 2^53 every whole number is an `f64` of its own, and the cast is exact
        if number.abs() <= 9_007_199_254_740_992.0 {
            return Value::from(number as i64);
        }

        // Above, `JSON.stringify` writes the shortest digits that read back as the same `f64`,
        // padded with zeros - 2^60 as 1152921504606847000, not as its exact 1152921504606846976
        // - and so does `Display`, below 1e21. Past `u64` only a float holds it.
        let digits = number.to_string();
        if let Ok(whole) = digits.parse::<i64>() {
            return Value::from(whole);
        }
        if let Ok(whole) = digits.parse::<u64>() {
            return Value::from(whole);
        }
    }

    // NaN and the infinities aren't JSON
    Number::from_f64(number).map_or(Value::Null, Value::Number)
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use crate::{JsJson, JsJsonNumber, JsObject};

    fn number(value: f64) -> JsJson {
        JsJson::Number(JsJsonNumber(value))
    }

    fn sent(json: JsJson) -> String {
        Value::from(json).to_string()
    }

    #[test]
    fn serde_json_comes_as_the_browser_parses_it() {
        let json = JsJson::from(json!({ "id": 5, "price": 2.5, "tags": ["a"], "note": null }));

        let mut object = JsObject::new();
        object.insert("id".to_string(), number(5.0));
        object.insert("price".to_string(), number(2.5));
        object.insert(
            "tags".to_string(),
            JsJson::List(vec![JsJson::String("a".to_string())]),
        );
        object.insert("note".to_string(), JsJson::Null);
        assert_eq!(json, JsJson::Object(object));
    }

    #[test]
    fn a_whole_number_goes_without_a_fraction() {
        assert_eq!(sent(number(5.0)), "5");
        assert_eq!(sent(number(-3.0)), "-3");
        assert_eq!(sent(number(-0.0)), "0");
        assert_eq!(sent(number(2.5)), "2.5");
        // Above `i64` still a whole number for a `u64`
        assert_eq!(sent(number(1e19)), "10000000000000000000");
        // Above 2^53 in the digits `JSON.stringify` writes, not the exact value of the `f64`
        assert_eq!(sent(number(2f64.powi(53))), "9007199254740992");
        assert_eq!(sent(number(2f64.powi(60))), "1152921504606847000");
        assert_eq!(sent(number(-(2f64.powi(60)))), "-1152921504606847000");
        assert_eq!(sent(number(2f64.powi(63))), "9223372036854776000");
        assert_eq!(
            serde_json::from_str::<i64>(&sent(number(5.0))).ok(),
            Some(5)
        );
    }

    #[test]
    fn what_isnt_json_goes_as_the_browser_sends_it() {
        assert_eq!(sent(number(f64::NAN)), "null");
        assert_eq!(sent(number(f64::INFINITY)), "null");
        assert_eq!(sent(JsJson::Vec(vec![0, 20, 255])), "[0,20,255]");

        let mut object = JsObject::new();
        object.insert("gone".to_string(), JsJson::Undefined);
        object.insert("kept".to_string(), JsJson::List(vec![JsJson::Undefined]));
        assert_eq!(sent(JsJson::Object(object)), r#"{"kept":[null]}"#);
    }
}
