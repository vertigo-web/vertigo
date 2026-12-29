use crate::{
    self as vertigo, AutoJsJson, JsJson, JsJsonSerialize, JsObject, driver_module::js_value,
};

#[derive(AutoJsJson, Clone, Debug, PartialEq)]
#[js_json(rename_all = "snake_case")]
enum Shape {
    Empty,
    #[js_json(rename = "line")]
    Segment,
    Circle(u32),
    Rect {
        width: u32,
        height: u32,
    },
    Triangle(u32, u32, u32),
    /// A variant that holds the same enum again
    Group(Vec<Shape>),
}

fn read(json: JsJson) -> Result<Shape, String> {
    js_value::from_json(json)
}

fn object(key: &str, value: JsJson) -> JsJson {
    JsJson::Object(JsObject::from([(key.to_string(), value)]))
}

fn error(message: &str) -> Result<Shape, String> {
    Err(message.to_string())
}

#[test]
fn every_kind_of_variant_reads_back_what_it_wrote() {
    let shape = Shape::Group(vec![
        Shape::Empty,
        Shape::Segment,
        Shape::Circle(3),
        Shape::Rect {
            width: 4,
            height: 5,
        },
        Shape::Triangle(6, 7, 8),
        Shape::Group(vec![Shape::Group(vec![]), Shape::Circle(9)]),
    ]);

    assert_eq!(read(shape.clone().to_json()), Ok(shape));
}

#[test]
fn a_variant_goes_by_its_renamed_name() {
    assert_eq!(read(JsJson::str("line")), Ok(Shape::Segment));
    assert_eq!(
        read(JsJson::str("Segment")),
        error("root -> Invalid simple variant Segment")
    );
}

#[test]
fn an_unknown_variant_is_an_error() {
    assert_eq!(
        read(JsJson::str("hexagon")),
        error("root -> Invalid simple variant hexagon")
    );
    assert_eq!(
        read(object("hexagon", 6_u32.to_json())),
        error("root -> Value not matched with any variant")
    );
    assert_eq!(
        read(JsJson::Object(JsObject::new())),
        error("root -> Value not matched with any variant")
    );
}

/// Such an object is not what `to_json` writes, but it may come from another server.
#[test]
fn of_more_than_one_key_the_variant_declared_first_is_read() {
    let object = JsJson::Object(JsObject::from([
        ("a_key_of_no_variant".to_string(), JsJson::Null),
        ("group".to_string(), JsJson::List(vec![])),
        ("circle".to_string(), 3_u32.to_json()),
    ]));
    assert_eq!(read(object), Ok(Shape::Circle(3)));

    let object = JsJson::Object(JsObject::from([
        ("circle".to_string(), JsJson::str("wide")),
        ("group".to_string(), JsJson::List(vec![])),
    ]));
    assert_eq!(
        read(object),
        error("root -> number(u32) expected, received string")
    );
}

/// A name alone is a variant without data and an object one with data, so neither is taken for
/// the other.
#[test]
fn a_variant_in_the_form_of_the_other_kind_is_an_error() {
    assert_eq!(
        read(JsJson::str("circle")),
        error("root -> Invalid simple variant circle")
    );
    assert_eq!(
        read(object("empty", JsJson::Null)),
        error("root -> Value not matched with any variant")
    );
}

#[test]
fn neither_a_name_nor_an_object_is_an_error() {
    assert_eq!(
        read(5_u32.to_json()),
        error("root -> Invalid type number while decoding enum, expected string or object")
    );
}

#[test]
fn an_error_in_what_a_variant_carries_says_where_it_is() {
    assert_eq!(
        read(object("circle", JsJson::str("wide"))),
        error("root -> number(u32) expected, received string")
    );
    assert_eq!(
        read(object("rect", object("width", 4_u32.to_json()))),
        error("root -> field: 'height' -> missing field")
    );
    assert_eq!(
        read(object("rect", 4_u32.to_json())),
        error("root -> object expected, received number")
    );
    assert_eq!(
        read(object(
            "group",
            vec![Shape::Empty.to_json(), JsJson::str("hexagon")].to_json()
        )),
        error("root -> 1 -> Invalid simple variant hexagon")
    );
}

#[test]
fn a_tuple_of_another_length_is_an_error() {
    assert_eq!(
        read(object("triangle", vec![1_u32, 2].to_json())),
        error("root -> Wrong number of fields in tuple for variant Triangle. Expected 3, got 2")
    );
    assert_eq!(
        read(object("triangle", 1_u32.to_json())),
        error("root -> Invalid type number while decoding enum tuple, expected list")
    );
}

/// Only variants of one kind: the other kind's names are an empty list.
#[test]
fn an_enum_with_one_kind_of_variants_reads() {
    #[derive(AutoJsJson, Clone, Debug, PartialEq)]
    enum Side {
        Left,
        Right,
    }

    #[derive(AutoJsJson, Clone, Debug, PartialEq)]
    enum Length {
        Meters(u32),
        Feet { feet: u32, inches: u32 },
    }

    assert_eq!(js_value::from_json(Side::Right.to_json()), Ok(Side::Right));
    assert_eq!(
        js_value::from_json::<Side>(object("Left", JsJson::Null)),
        Err("root -> Value not matched with any variant".to_string())
    );
    // An empty name is no variant, also where the list of names is empty
    assert_eq!(
        js_value::from_json::<Length>(JsJson::str("")),
        Err("root -> Invalid simple variant ".to_string())
    );

    let feet = Length::Feet { feet: 5, inches: 7 };
    assert_eq!(js_value::from_json(feet.clone().to_json()), Ok(feet));
    let meters = Length::Meters(2);
    assert_eq!(js_value::from_json(meters.clone().to_json()), Ok(meters));
}
