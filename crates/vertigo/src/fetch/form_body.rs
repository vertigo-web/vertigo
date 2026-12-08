use std::{fmt, ops::Range, rc::Rc};

use vertigo_macro::AutoJsJson;

use crate::{
    JsJson, JsJsonSerialize, dev::command::browser_response::FileInfo,
    driver_module::api::api_browser_command,
};

/// A file picked in the browser, f. ex. into `<input type="file">`, see
/// [`DomElementRef::files`](crate::DomElementRef::files).
///
/// Its content stays in the browser, not in the wasm: a request sends it, whole or a slice of
/// it, as a part of a [`FormBody`]. So a file of gigabytes can be sent too, f. ex. in slices
/// small enough for a proxy that takes only so much in one request.
///
/// The browser keeps the file as long as a clone of this is alive.
///
/// ```rust
/// use vertigo::{DomElementRef, dom_element};
///
/// /// What the visitor picked, f. ex. to show before it goes up
/// fn picked(input: &DomElementRef) -> Vec<String> {
///     input
///         .files()
///         .iter()
///         .map(|file| format!("{} ({}, {} bytes)", file.name(), file.mime(), file.size()))
///         .collect()
/// }
///
/// // Off the browser no file is picked
/// let input = dom_element! { <input type="file" /> };
/// assert!(picked(&input.get_ref()).is_empty());
/// ```
#[derive(Clone)]
pub struct BrowserFile {
    inner: Rc<Kept>,
}

/// The file kept by the browser, which it may forget once this is dropped.
struct Kept(FileInfo);

impl Drop for Kept {
    fn drop(&mut self) {
        api_browser_command().file_release(self.0.id);
    }
}

impl BrowserFile {
    pub(crate) fn new(info: FileInfo) -> Self {
        Self {
            inner: Rc::new(Kept(info)),
        }
    }

    fn id(&self) -> u64 {
        self.inner.0.id
    }

    /// The name of the file, without its directory.
    pub fn name(&self) -> &str {
        &self.inner.0.name
    }

    /// How many bytes the file has.
    pub fn size(&self) -> u64 {
        self.inner.0.size
    }

    /// The MIME type the browser gives the file, f. ex. `image/png`; empty when it doesn't know.
    pub fn mime(&self) -> &str {
        &self.inner.0.mime
    }
}

impl fmt::Debug for BrowserFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BrowserFile")
            .field("name", &self.name())
            .field("size", &self.size())
            .field("mime", &self.mime())
            .finish()
    }
}

impl PartialEq for BrowserFile {
    fn eq(&self, other: &Self) -> bool {
        self.id() == other.id()
    }
}

/// A `multipart/form-data` body, as a `<form enctype="multipart/form-data">` sends it: text
/// fields and files, or slices of files, see [`RequestBuilder::body_form`](crate::RequestBuilder::body_form).
///
/// The browser puts it together, so the files don't go through the wasm. Only the browser sends
/// it: a request with it, made while the page is rendered on the server, fails.
///
/// ```rust
/// use vertigo::{BrowserFile, FormBody, RequestBuilder};
///
/// // The second megabyte of the file, with the fields telling the server where it goes
/// fn part(file: &BrowserFile) -> RequestBuilder {
///     let form = FormBody::new()
///         .text("offset", "1048576")
///         .text("total", file.size().to_string())
///         .file_slice("file", file, 1_048_576..2_097_152);
///     RequestBuilder::post("/upload").body_form(form)
/// }
/// ```
#[derive(Clone, Debug, Default)]
pub struct FormBody {
    /// The parts as the browser reads them - written as they are added, so that an app sending
    /// no form doesn't carry the code writing them.
    parts: Vec<JsJson>,
    /// The files of the parts, which the browser keeps until the request is sent.
    files: Vec<BrowserFile>,
}

/// A part as the browser reads it.
#[derive(AutoJsJson)]
enum PartJson {
    Text {
        name: String,
        value: String,
    },
    File {
        name: String,
        file: u64,
        start: Option<u64>,
        end: Option<u64>,
    },
}

impl FormBody {
    /// A body with no parts yet, see [`Self::text`], [`Self::file`] and [`Self::file_slice`].
    pub fn new() -> Self {
        Self::default()
    }

    /// A text field.
    #[must_use]
    pub fn text(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        let part = PartJson::Text {
            name: name.into(),
            value: value.into(),
        };
        self.parts.push(part.to_json());
        self
    }

    /// The whole `file`, under its name.
    #[must_use]
    pub fn file(self, name: impl Into<String>, file: &BrowserFile) -> Self {
        self.with_file(name.into(), file, None)
    }

    /// The bytes `range` of `file`, under the name of the file. A range past its end stops at
    /// the end.
    #[must_use]
    pub fn file_slice(
        self,
        name: impl Into<String>,
        file: &BrowserFile,
        range: Range<u64>,
    ) -> Self {
        self.with_file(name.into(), file, Some(range))
    }

    fn with_file(mut self, name: String, file: &BrowserFile, range: Option<Range<u64>>) -> Self {
        let part = PartJson::File {
            name,
            file: file.id(),
            start: range.as_ref().map(|range| range.start),
            end: range.as_ref().map(|range| range.end),
        };
        self.parts.push(part.to_json());
        self.files.push(file.clone());
        self
    }

    /// The parts, for the browser, and the files, which it has to keep until the request is
    /// sent.
    pub(crate) fn into_parts(self) -> (JsJson, Vec<BrowserFile>) {
        (JsJson::List(self.parts), self.files)
    }
}

/// How much of a request's body the browser has sent, see
/// [`RequestBuilder::on_upload_progress`](crate::RequestBuilder::on_upload_progress).
///
/// ```rust
/// use vertigo::UploadProgress;
///
/// fn percent(progress: UploadProgress) -> u64 {
///     100 * progress.sent / progress.total.max(1)
/// }
///
/// assert_eq!(percent(UploadProgress { sent: 512, total: 2048 }), 25);
/// ```
#[derive(AutoJsJson, Clone, Copy, Debug, PartialEq, Eq)]
pub struct UploadProgress {
    /// Bytes sent so far.
    pub sent: u64,
    /// Bytes of the whole body, with the boundaries and the headers of a form's parts.
    pub total: u64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        RequestBuilder,
        dev::{SsrFetchRequestBody, SsrFetchResponse, SsrFetchResponseContent},
        dom_element,
        driver_module::api::api_fetch,
        external_api::safe_wrappers::{TEST_FILES, TEST_RELEASED_FILES},
    };

    fn file(id: u64) -> BrowserFile {
        BrowserFile::new(FileInfo {
            id,
            name: "notes.txt".to_string(),
            size: 10,
            mime: "text/plain".to_string(),
        })
    }

    #[test]
    fn parts_go_to_the_browser_in_order() {
        let notes = file(7);
        let form = FormBody::new()
            .text("title", "Ala ma kota")
            .file("whole", &notes)
            .file_slice("slice", &notes, 2..5);

        let (json, files) = form.into_parts();
        let expected = JsJson::List(vec![
            PartJson::Text {
                name: "title".to_string(),
                value: "Ala ma kota".to_string(),
            }
            .to_json(),
            PartJson::File {
                name: "whole".to_string(),
                file: 7,
                start: None,
                end: None,
            }
            .to_json(),
            PartJson::File {
                name: "slice".to_string(),
                file: 7,
                start: Some(2),
                end: Some(5),
            }
            .to_json(),
        ]);
        assert_eq!(json, expected);
        assert_eq!(files, [notes.clone(), notes]);
    }

    #[test]
    fn the_browser_forgets_a_file_with_its_last_clone() {
        let notes = file(42);
        let clone = notes.clone();
        let form = FormBody::new().file("file", &notes);

        drop(notes);
        drop(clone);
        assert!(!TEST_RELEASED_FILES.with(|ids| ids.borrow().contains(&42)));

        drop(form);
        assert!(TEST_RELEASED_FILES.with(|ids| ids.borrow().contains(&42)));
    }

    #[test]
    fn files_of_an_input_are_the_ones_picked() {
        TEST_FILES.with(|files| {
            *files.borrow_mut() = vec![FileInfo {
                id: 3,
                name: "Zażółć gęślą jaźń.pdf".to_string(),
                size: 1_500_000_000,
                mime: "application/pdf".to_string(),
            }]
        });

        let input = dom_element! { <input type="file" /> };
        let files = input.get_ref().files();

        assert_eq!(files.len(), 1);
        assert_eq!(files[0].name(), "Zażółć gęślą jaźń.pdf");
        assert_eq!(files[0].size(), 1_500_000_000);
        assert_eq!(files[0].mime(), "application/pdf");
    }

    #[test]
    fn the_browser_gives_a_form_its_content_type() {
        let form = FormBody::new().text("title", "Ala ma kota");
        let request = RequestBuilder::post("/notes")
            .body_form(form.clone())
            .to_request(None);

        assert!(!request.headers.contains_key("Content-Type"));
        assert_eq!(
            request.body,
            SsrFetchRequestBody::Form {
                parts: form.into_parts().0
            }
        );
    }

    #[tokio::test]
    async fn the_browser_keeps_the_files_until_the_response() {
        api_fetch().set_mock_handler(|_| {
            let kept = TEST_RELEASED_FILES.with(|ids| !ids.borrow().contains(&11));
            SsrFetchResponse::Ok {
                status: 200,
                response: SsrFetchResponseContent::Json(JsJson::from(kept)),
            }
        });

        let request =
            RequestBuilder::post("/upload").body_form(FormBody::new().file("file", &file(11)));
        let response = request.call().await;

        assert_eq!(
            response.into_data::<bool>(),
            Ok(true),
            "forgotten before the response"
        );
        assert!(TEST_RELEASED_FILES.with(|ids| ids.borrow().contains(&11)));
    }
}
