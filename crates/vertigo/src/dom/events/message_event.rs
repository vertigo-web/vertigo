use crate::{JsJson, dev::JsJsonListDecoder};

/// Structure passed as a parameter to callback on on_message event: a message the page in a frame
/// (`<iframe>`) sent to the page with the frame, with `parent.postMessage`. The same comes to
/// [`hook_parent_message`](crate::DomElement::hook_parent_message) the other way: from the page
/// that holds this one in a frame.
///
/// `on_message` gets only the messages from the page in its frame, and `hook_parent_message` only
/// the ones from the parent window - not from other frames, the page itself or a worker. But that
/// may be any page: whichever the frame went to, or whichever holds this one. So check
/// [`MessageEvent::origin`] before trusting what it says.
///
/// ```rust
/// use vertigo::{JsJson, MessageEvent, Value, bind, dom};
///
/// // A player in a frame tells how tall it wants to be
/// let height = Value::new(150);
///
/// let on_message = bind!(height, |message: MessageEvent| {
///     if message.origin != "https://player.example.com" {
///         return;
///     }
///     if let JsJson::Object(data) = &message.data
///         && let Some(JsJson::Number(wanted)) = data.get("height")
///     {
///         height.set(wanted.as_f64() as u32);
///     }
/// });
///
/// let style = height.map(|height| format!("height: {height}px"));
///
/// dom! {
///     <iframe src="https://player.example.com/" {style} {on_message} />
/// };
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct MessageEvent {
    /// Scheme, host and port of the page that sent it, f. ex. `https://widget.example.com`, or
    /// `null` for a page without one, f. ex. from `srcdoc` in a sandboxed frame.
    pub origin: String,
    /// The message, as far as JSON can hold it: a `Date` comes as text, bytes in a `Uint8Array`
    /// as a list of numbers, but an `ArrayBuffer`, a `Map` or a `Set` as an empty object. One
    /// that JSON has no room for (`undefined`, or with a `BigInt` or a cycle anywhere in it) comes
    /// as [`JsJson::Null`] as a whole.
    pub data: JsJson,
}

impl MessageEvent {
    /// The event as the driver sends it. The order MUST match `message` in `callbackManager.ts`.
    pub(crate) fn from_driver(data: JsJson) -> Result<Self, String> {
        data.map_list(|mut params: JsJsonListDecoder| {
            let origin = params.get_string("origin")?;
            let data = params.get_any("data")?;
            params.expect_no_more()?;

            Ok(Self { origin, data })
        })
    }
}

impl std::fmt::Display for MessageEvent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "MessageEvent={}", self.origin)
    }
}
