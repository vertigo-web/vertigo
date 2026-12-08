//! The Upload tab: a file in slices, each a `multipart/form-data` form with the offset of the
//! slice. Nothing is stored - the answer tells what came, so the tab, and the browser test,
//! can check that each slice arrived whole.

use actix_multipart::Multipart;
use actix_web::{Error, HttpResponse, error::ErrorBadRequest};
use futures::TryStreamExt;
use serde_json::json;

pub async fn upload(mut form: Multipart) -> Result<HttpResponse, Error> {
    let mut offset: u64 = 0;
    let mut bytes: u64 = 0;
    let mut sum: u32 = 0;

    while let Some(mut field) = form.try_next().await? {
        match field.name() {
            Some("offset") => {
                let mut text = Vec::new();
                while let Some(chunk) = field.try_next().await? {
                    text.extend_from_slice(&chunk);
                }
                offset = String::from_utf8_lossy(&text)
                    .parse()
                    .map_err(ErrorBadRequest)?;
            }
            Some("file") => {
                while let Some(chunk) = field.try_next().await? {
                    bytes += chunk.len() as u64;
                    sum = chunk
                        .iter()
                        .fold(sum, |sum, byte| sum.wrapping_add(u32::from(*byte)));
                }
            }
            _ => {}
        }
    }

    Ok(HttpResponse::Ok().json(json!({ "offset": offset, "bytes": bytes, "sum": sum })))
}
