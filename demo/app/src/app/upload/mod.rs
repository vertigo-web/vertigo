use vertigo::{
    AutoJsJson, BrowserFile, Css, DomNode, FormBody, RequestBuilder, Value, bind, css, dom,
    dom_element, get_driver,
};

/// How big a slice is: small, so that a file of a few hundred KB already goes up in several, as
/// a big one would through a proxy that takes only so much in one request.
const SLICE: u64 = 128 * 1024;

/// What the demo server got of a slice: where it starts, how many bytes it has and their sum.
#[derive(AutoJsJson, Clone, Debug, PartialEq)]
struct SliceReceived {
    offset: u64,
    bytes: u64,
    sum: u32,
}

pub struct Upload {}

impl Upload {
    pub fn into_component(self) -> Self {
        self
    }

    pub fn mount(&self) -> DomNode {
        let status = Value::new("Pick a file, then send it.".to_string());
        let progress_events = Value::new(0u32);

        // Read only when sending: the browser keeps the picked file, the wasm gets a handle
        let input = dom_element! { <input type="file" /> };
        let input_ref = input.get_ref();

        let on_send = bind!(status, progress_events, |_| {
            match input_ref.files().into_iter().next() {
                Some(file) => {
                    progress_events.set(0);
                    get_driver().spawn(upload(file, status.clone(), progress_events.clone()));
                }
                None => status.set("No file picked.".to_string()),
            }
        });

        dom! {
            <div>
                <p>
                    "The file goes to the demo server in slices of 128 KB, each a form with the "
                    "offset of the slice. Its content stays in the browser: the wasm has only a "
                    "handle to it, so it may be big."
                </p>
                <div css={css_controls()}>
                    {input}
                    <button on_click={on_send}>"Send in slices"</button>
                </div>
                <p>{status}</p>
                <p>"Progress events: " {progress_events}</p>
            </div>
        }
    }
}

async fn upload(file: BrowserFile, status: Value<String>, progress_events: Value<u32>) {
    let size = file.size();
    let mut offset = 0;
    let mut slices = 0;
    let mut sum: u32 = 0;

    while offset < size || slices == 0 {
        let end = (offset + SLICE).min(size);
        let form = FormBody::new()
            .text("offset", offset.to_string())
            .file_slice("file", &file, offset..end);
        let response = RequestBuilder::post("/api/upload")
            .body_form(form)
            .on_upload_progress(bind!(progress_events, |_| {
                progress_events.change(|events| *events += 1)
            }))
            .call()
            .await;

        match response.into_data::<SliceReceived>() {
            Ok(received) if received.offset == offset && received.bytes == end - offset => {
                offset = end;
                slices += 1;
                sum = sum.wrapping_add(received.sum);
                status.set(format!("Sent {offset} of {size} bytes"));
            }
            Ok(received) => {
                status.set(format!(
                    "The server got {received:?} of bytes {offset}..{end}"
                ));
                return;
            }
            Err(error) => {
                status.set(format!("Not sent: {error}"));
                return;
            }
        }
    }

    let name = file.name();
    status.set(format!(
        "Sent {name}: {size} bytes in {slices} slices, sum {sum}"
    ));
}

fn css_controls() -> Css {
    css! {"
        display: flex;
        gap: 10px;
        align-items: center;
        margin: 2px;
    "}
}
