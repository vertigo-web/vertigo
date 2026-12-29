use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use crate::driver_module::js_value::MapItem;
use crate::driver_module::js_value::js_json_struct::JsJsonNumber;
use crate::driver_module::js_value::js_object::JsObject;

use super::JsJsonContext;
use super::js_json_struct::JsJson;

pub trait JsJsonSerialize {
    fn to_json(self) -> JsJson;
}

/// Adds one field to a `JsJson::Object` under construction. Used by `AutoJsJson`.
///
/// The obvious way to write the derive is `BTreeMap::from([(k, v), ..])`, and the reason not
/// to is that the form is generic over the *length* of the array: the bulk-build path behind
/// it - `bulk_push`, `DedupSortedIter`, the sort - is instantiated once per distinct field
/// count, and every derived type in the program adds to the tally rather than sharing it.
/// Inserting one field at a time is a single instantiation the whole program shares.
///
/// `#[inline(never)]` because sharing is the point: a real application has hundreds of
/// derived fields, and LLVM would otherwise paste the tree descent into every one of them.
///
/// Keys arrive as `&'static str` because the derive only ever passes literals; allocating
/// here rather than at each caller is a little less code at every call site.
///
/// Collecting the fields into a `Vec` first and bulk-building from that was measured too - it
/// is one instantiation as well, but the heap allocation costs more than the bulk build saves,
/// and it was slower than this on every shape tried.
#[doc(hidden)]
#[inline(never)]
pub fn object_insert(object: &mut JsObject, key: &'static str, value: JsJson) {
    object.insert(key.to_string(), value);
}

/// Which variant of an enum `json` is: its place in `simple` - the `simple_len` variants without
/// data, each written as its name alone - or, counted on from there, in `compound`, and the data
/// it carries. Used by `AutoJsJson`.
///
/// Out of line and generic over nothing, for the same reason as [`object_insert`]: each derived
/// enum adds the names of its variants and a match on a number, and not a comparison with each
/// name and an error for each way to get it wrong.
///
/// The names come in one byte string, each after a byte with its length. A slice of `&str` would
/// take another eight bytes for each, its address and its length.
#[doc(hidden)]
#[inline(never)]
pub fn read_variant(
    context: &JsJsonContext,
    json: JsJson,
    simple: &[u8],
    simple_len: usize,
    compound: &[u8],
) -> Result<(usize, JsJson), JsJsonContext> {
    match json {
        JsJson::String(name) => match variant_position(simple, &name) {
            Some(index) => Ok((index, JsJson::Null)),
            None => Err(context.add(["Invalid simple variant ", &name].concat())),
        },
        // One key, unless the data is not of this enum. Of more, the variant declared first.
        JsJson::Object(object) => object
            .into_iter()
            .filter_map(|(name, value)| Some((variant_position(compound, &name)?, value)))
            .min_by_key(|(index, _)| *index)
            .map(|(index, value)| (simple_len + index, value))
            .ok_or_else(|| context.add("Value not matched with any variant")),
        other => {
            let message = [
                "Invalid type ",
                other.typename(),
                " while decoding enum, expected string or object",
            ]
            .concat();
            Err(context.add(message))
        }
    }
}

/// Where `name` is among the `names` of [`read_variant`].
fn variant_position(mut names: &[u8], name: &str) -> Option<usize> {
    std::iter::from_fn(|| {
        let (length, rest) = names.split_first()?;
        let (variant, rest) = rest.split_at_checked(usize::from(*length))?;
        names = rest;
        Some(variant)
    })
    .position(|variant| variant == name.as_bytes())
}

pub trait JsJsonDeserialize
where
    Self: Sized,
{
    fn from_json(context: JsJsonContext, json: JsJson) -> Result<Self, JsJsonContext>;
}

impl JsJsonSerialize for String {
    fn to_json(self) -> JsJson {
        JsJson::String(self)
    }
}

impl JsJsonDeserialize for String {
    fn from_json(context: JsJsonContext, json: JsJson) -> Result<Self, JsJsonContext> {
        match json {
            JsJson::String(value) => Ok(value),
            other => {
                let message = ["string expected, received ", other.typename()].concat();
                Err(context.add(message))
            }
        }
    }
}

/// The error of a JSON value that is not a number where the number type `name` was wanted -
/// out of line and generic over nothing, so that all the number types share it.
#[inline(never)]
fn number_expected(context: &JsJsonContext, name: &str, other: &JsJson) -> JsJsonContext {
    context.add(["number(", name, ") expected, received ", other.typename()].concat())
}

/// The error of a number that the integer type `name` cannot hold.
///
/// The number is printed through `i64` because `f64::to_string` here would link the float
/// formatter into every program that reads an integer: 25 KB of wasm for one error message.
#[inline(never)]
fn integer_expected(context: &JsJsonContext, name: &str, value: f64) -> JsJsonContext {
    let whole = value as i64;
    let received = if whole as f64 == value {
        whole.to_string()
    } else {
        "a fraction or a value beyond i64".to_string()
    };
    context.add(["integer(", name, ") expected, received ", &received].concat())
}

macro_rules! impl_serialize_number {
    ($($name:ty),+) => {
        $(
            impl JsJsonSerialize for $name {
                fn to_json(self) -> JsJson {
                    JsJson::Number(JsJsonNumber(self as f64))
                }
            }
        )+
    };
}

macro_rules! impl_deserialize_integer {
    ($($name:ty),+) => {
        $(
            /// A whole number within the range of the type; anything else is an error rather than
            /// a number clamped or cut to fit. JSON numbers are `f64`, so above 2^53 a value was
            /// already rounded on its way here.
            impl JsJsonDeserialize for $name {
                fn from_json(context: JsJsonContext, json: JsJson) -> Result<Self, JsJsonContext> {
                    match json {
                        JsJson::Number(JsJsonNumber(value)) => {
                            // `MAX` of the 64-bit types rounds up to 2^64 or 2^63. That is what
                            // `to_json` sends for it, and the cast below brings it back to `MAX`.
                            let in_range =
                                value >= <$name>::MIN as f64 && value <= <$name>::MAX as f64;
                            if value.fract() == 0.0 && in_range {
                                Ok(value as Self)
                            } else {
                                Err(integer_expected(&context, stringify!($name), value))
                            }
                        }
                        other => Err(number_expected(&context, stringify!($name), &other)),
                    }
                }
            }
        )+
    };
}

macro_rules! impl_deserialize_float {
    ($($name:ty),+) => {
        $(
            impl JsJsonDeserialize for $name {
                fn from_json(context: JsJsonContext, json: JsJson) -> Result<Self, JsJsonContext> {
                    match json {
                        JsJson::Number(JsJsonNumber(value)) => Ok(value as Self),
                        other => Err(number_expected(&context, stringify!($name), &other)),
                    }
                }
            }
        )+
    };
}

impl_serialize_number!(i8, i16, i32, i64, isize, u8, u16, u32, u64, usize, f32, f64);
impl_deserialize_integer!(i8, i16, i32, i64, isize, u8, u16, u32, u64, usize);
impl_deserialize_float!(f32, f64);

impl JsJsonSerialize for bool {
    fn to_json(self) -> JsJson {
        match self {
            false => JsJson::False,
            true => JsJson::True,
        }
    }
}

impl JsJsonDeserialize for bool {
    fn from_json(context: JsJsonContext, json: JsJson) -> Result<Self, JsJsonContext> {
        match json {
            JsJson::False => Ok(false),
            JsJson::True => Ok(true),
            other => {
                let message = ["bool expected, received ", other.typename()].concat();
                Err(context.add(message))
            }
        }
    }
}

impl JsJsonSerialize for () {
    fn to_json(self) -> JsJson {
        JsJson::Object(JsObject::default())
    }
}

impl JsJsonDeserialize for () {
    fn from_json(context: JsJsonContext, json: JsJson) -> Result<Self, JsJsonContext> {
        let map = json.get_hashmap(&context)?;

        if !map.is_empty() {
            let message = "Empty {} expected, inner content received".to_string();
            return Err(context.add(message));
        }

        Ok(())
    }
}

impl JsJsonSerialize for &str {
    fn to_json(self) -> JsJson {
        JsJson::String(self.into())
    }
}

impl<T: JsJsonSerialize> JsJsonSerialize for Vec<T> {
    fn to_json(self) -> JsJson {
        let mut list = Vec::new();

        for item in self {
            list.push(item.to_json());
        }

        JsJson::List(list)
    }
}

/// Bytes shared with what made them, f. ex. a drawing, travel as those of a `Vec<u8>` field do.
impl JsJsonSerialize for Arc<Vec<u8>> {
    fn to_json(self) -> JsJson {
        JsJson::Vec(Arc::unwrap_or_clone(self))
    }
}

impl JsJsonDeserialize for Arc<Vec<u8>> {
    fn from_json(context: JsJsonContext, json: JsJson) -> Result<Self, JsJsonContext> {
        json.into_bytes(&context).map(Arc::new)
    }
}

impl<T: JsJsonDeserialize> JsJsonDeserialize for Vec<T> {
    fn from_json(context: JsJsonContext, json: JsJson) -> Result<Self, JsJsonContext> {
        let items = list_items(&context, json)?;
        let mut list = Vec::new();

        for (index, item) in items.into_iter().enumerate() {
            list.push(T::from_json(context.add(index), item)?);
        }

        Ok(list)
    }
}

/// The items of a list, for [`Vec::from_json`] - out of line and generic over nothing, so
/// that each type read as a list adds only its own loop.
#[inline(never)]
fn list_items(context: &JsJsonContext, json: JsJson) -> Result<Vec<JsJson>, JsJsonContext> {
    match json {
        JsJson::List(items) => Ok(items),
        other => {
            let message = ["List expected, received ", other.typename()].concat();
            Err(context.add(message))
        }
    }
}

impl<T: JsJsonSerialize> JsJsonSerialize for Option<T> {
    fn to_json(self) -> JsJson {
        match self {
            Some(value) => value.to_json(),
            None => JsJson::Null,
        }
    }
}

impl<T: JsJsonDeserialize> JsJsonDeserialize for Option<T> {
    fn from_json(context: JsJsonContext, json: JsJson) -> Result<Self, JsJsonContext> {
        if let JsJson::Null = json {
            return Ok(None);
        }

        Ok(Some(T::from_json(context, json)?))
    }
}

impl<T: JsJsonSerialize> JsJsonSerialize for HashMap<String, T> {
    fn to_json(self) -> JsJson {
        let mut result = JsObject::new();

        for (key, item) in self {
            result.insert(key, item.to_json());
        }

        JsJson::Object(result)
    }
}

impl<T: JsJsonDeserialize> JsJsonDeserialize for HashMap<String, T> {
    fn from_json(context: JsJsonContext, json: JsJson) -> Result<Self, JsJsonContext> {
        let map = json.get_hashmap(&context)?;

        let mut result = HashMap::new();

        for (key, item) in map {
            let context = context.add(["field: '", key.as_str(), "'"].concat());
            let value = T::from_json(context, item)?;
            result.insert(key, value);
        }

        Ok(result)
    }
}

impl<K: JsJsonSerialize + JsJsonDeserialize, T: JsJsonSerialize + JsJsonDeserialize> JsJsonSerialize
    for BTreeMap<K, T>
{
    fn to_json(self) -> JsJson {
        let mut result = Vec::<JsJson>::new();

        for (key, item) in self {
            result.push(MapItem { key, value: item }.to_json());
        }

        JsJson::List(result)
    }
}

impl<K: JsJsonSerialize + JsJsonDeserialize + Ord, T: JsJsonSerialize + JsJsonDeserialize>
    JsJsonDeserialize for BTreeMap<K, T>
{
    fn from_json(context: JsJsonContext, json: JsJson) -> Result<Self, JsJsonContext> {
        let mut result = BTreeMap::new();

        match json {
            // Native vertigo form: a list of `{k, v}` items.
            JsJson::List(list) => {
                for (index, item) in list.into_iter().enumerate() {
                    let item = from_json::<MapItem<K, T>>(item)
                        .map_err(|err| context.add(format!("index={index} error={err}")))?;

                    if result.insert(item.key, item.value).is_some() {
                        return Err(context.add("Duplicate key"));
                    }
                }
            }
            // Interop form (e.g. produced by serde): a plain object `{"key": value}`.
            // Synthesize a `{k, v}` MapItem per entry and delegate. Non-String keys
            // surface a graceful error because the key arrives as a JsJson::String.
            JsJson::Object(obj) => {
                for (key, value) in obj {
                    let synthetic = JsJson::Object(JsObject::from([
                        ("k".to_string(), JsJson::String(key.clone())),
                        ("v".to_string(), value),
                    ]));

                    let item = from_json::<MapItem<K, T>>(synthetic)
                        .map_err(|err| context.add(format!("key='{key}' error={err}")))?;

                    if result.insert(item.key, item.value).is_some() {
                        return Err(context.add("Duplicate key"));
                    }
                }
            }
            other => {
                let message = ["list or object expected, received ", other.typename()].concat();
                return Err(context.add(message));
            }
        }

        Ok(result)
    }
}

/// Deserialize from JsJson to T
pub fn from_json<T: JsJsonDeserialize>(json: JsJson) -> Result<T, String> {
    let context = JsJsonContext::new("root");
    let result = T::from_json(context, json);
    result.map_err(|context| context.convert_to_string())
}

/// Serialize T to JsJson
pub fn to_json<T: JsJsonSerialize>(value: T) -> JsJson {
    value.to_json()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::JsObject;

    #[derive(Debug, PartialEq, Clone)]
    struct Post {
        name: String,
        age: u64,
    }

    impl JsJsonSerialize for Post {
        fn to_json(self) -> JsJson {
            JsJson::Object(JsObject::from([
                ("name".to_string(), self.name.to_json()),
                ("age".to_string(), self.age.to_json()),
            ]))
        }
    }

    impl JsJsonDeserialize for Post {
        fn from_json(context: JsJsonContext, mut json: JsJson) -> Result<Self, JsJsonContext> {
            Ok(Self {
                name: json.get_property(&context, "name")?,
                age: json.get_property(&context, "age")?,
            })
        }
    }

    #[test]
    fn aaaa() {
        let aaa = JsJson::String("aaa".into());
        let aaa_post = from_json::<Post>(aaa);
        assert_eq!(
            aaa_post,
            Err(String::from("root -> object expected, received string"))
        );

        let bbb = Post {
            name: "dsada".into(),
            age: 33,
        };

        let ccc = bbb.clone().to_json();
        let Ok(ddd) = from_json::<Post>(ccc) else {
            unreachable!();
        };
        assert_eq!(bbb, ddd);
    }

    #[test]
    fn test_vec() {
        let aaa = Post {
            name: "aaa".into(),
            age: 11,
        };

        let bbb = Post {
            name: "bbb".into(),
            age: 22,
        };

        let ccc = vec![aaa, bbb];

        let ddd = ccc.clone().to_json();

        let Ok(eee) = from_json::<Vec<Post>>(ddd) else {
            unreachable!();
        };

        assert_eq!(ccc, eee);
    }

    #[test]
    fn test_unit() {
        let unit = JsJson::Object(JsObject::default());

        let Ok(()) = from_json::<()>(unit.clone()) else {
            unreachable!();
        };

        let unit2 = to_json(());

        assert_eq!(unit2, unit)
    }

    #[test]
    fn test_serialize_to_string() {
        let data: Vec<u8> = b"Hello, world!".to_vec();

        let encoded = data
            .iter()
            .map(|b| format!("{:02x}", b))
            .collect::<String>();

        let decoded = (0..encoded.len())
            .step_by(2)
            .filter_map(|i| {
                let decoded_i = u8::from_str_radix(&encoded[i..i + 2], 16);
                assert!(decoded_i.is_ok());
                decoded_i.ok()
            })
            .collect::<Vec<u8>>();

        println!("Original: {}", String::from_utf8_lossy(&decoded));
    }
}
