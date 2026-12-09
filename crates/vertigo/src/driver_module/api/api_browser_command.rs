use std::rc::Rc;
use vertigo_macro::store;

use crate::{
    DropResource, InstantType, JsJson, JsJsonSerialize,
    dev::{
        CallbackId, FutureBox, SsrFetchCache, SsrFetchRequest,
        command::{
            AudioOp, CommandForBrowser, ConsoleLogLevel, DriverDomCommand, ImageOp,
            ImagePreloadAnswer, LocationCallbackMode, LocationSetMode, LocationTarget, TimerKind,
            browser_response, decode_json,
        },
        command_wire::encode_dom_commands,
    },
    external_api::safe_wrappers,
    struct_mut::ValueMut,
    webgl::{ImageLoad, Size},
};

use super::{api_arguments, api_callbacks};

#[store]
pub fn api_browser_command() -> Rc<CommandForBrowserApi> {
    Rc::new(CommandForBrowserApi {})
}

pub(crate) fn exec_command(command: CommandForBrowser) -> JsJson {
    let arg_ptr = command.to_json().to_ptr_long();
    let response = safe_wrappers::safe_dom_access(arg_ptr);
    api_arguments().get_by_long_ptr(response)
}

pub struct CommandForBrowserApi {}

impl CommandForBrowserApi {
    pub fn fetch_cache_get(&self) -> SsrFetchCache {
        let command_result = exec_command(CommandForBrowser::FetchCacheGet);

        // Deserialize from WASM-JS bridge
        decode_json::<browser_response::FetchCacheGet>(command_result)
            .inspect_err(|err| {
                log::error!("fetch_cache_get -> decode error = {err}");
            })
            .ok()
            // Response maybe empty
            .and_then(|response| response.data)
            // Decode response from string
            .and_then(|data| {
                JsJson::from_string(&data)
                    .inspect_err(|message| {
                        log::error!("fetch_cache_get -> error = {message}");
                    })
                    .ok()
            })
            // Deserialize the response itself
            .and_then(|json| {
                decode_json::<SsrFetchCache>(json)
                    .inspect_err(|err| {
                        log::error!("fetch_cache_get -> decode error = {err}");
                    })
                    .ok()
            })
            .unwrap_or_else(SsrFetchCache::empty)
    }

    pub fn fetch_exec(
        &self,
        request: SsrFetchRequest,
        callback: CallbackId,
        progress: Option<CallbackId>,
        idle_timeout: Option<u32>,
    ) {
        exec_command(CommandForBrowser::FetchExec {
            request,
            callback,
            progress,
            idle_timeout,
        });
    }

    /// See [`crate::DomElementRef::files`].
    pub fn files_of(&self, dom_id: u64) -> Vec<browser_response::FileInfo> {
        let response = exec_command(CommandForBrowser::FilesOf { dom_id });

        match decode_json::<browser_response::FilesOf>(response) {
            Ok(response) => response.value,
            Err(err) => {
                log::error!("files_of -> decode error = {err}");
                Vec::new()
            }
        }
    }

    pub fn file_release(&self, id: u64) {
        exec_command(CommandForBrowser::FileRelease { id });
    }

    pub fn set_status(&self, status: u16) {
        exec_command(CommandForBrowser::SetStatus { status });
    }

    pub fn is_browser(&self) -> bool {
        let response = exec_command(CommandForBrowser::IsBrowser);
        let response = decode_json::<browser_response::IsBrowser>(response);
        match response {
            Ok(response) => response.value,
            Err(err) => {
                log::error!("is_browser -> decode error = {err}");
                false
            }
        }
    }

    pub fn get_date_now(&self) -> InstantType {
        let response = exec_command(CommandForBrowser::GetDateNow);
        let response = decode_json::<browser_response::GetDateNow>(response);
        match response {
            Ok(response) => response.value,
            Err(err) => {
                log::error!("get_date_now -> decode error = {err}");
                InstantType::default()
            }
        }
    }

    pub fn websocket_register_callback(
        &self,
        host: &str,
        callback: CallbackId,
        connect_timeout: u32,
    ) {
        exec_command(CommandForBrowser::WebsocketRegister {
            host: host.to_string(),
            callback,
            connect_timeout,
        });
    }

    pub fn websocket_unregister_callback(&self, callback: CallbackId) {
        exec_command(CommandForBrowser::WebsocketUnregister { callback });
    }

    pub fn websocket_send_message(&self, callback: CallbackId, message: JsJson) {
        exec_command(CommandForBrowser::WebsocketSendMessage { callback, message });
    }

    pub fn timer_set(&self, callback: CallbackId, duration: u32, kind: TimerKind) {
        exec_command(CommandForBrowser::TimerSet {
            callback,
            duration,
            kind,
        });
    }

    pub fn timer_clear(&self, callback: CallbackId) {
        exec_command(CommandForBrowser::TimerClear { callback });
    }

    pub fn location_callback(
        &self,
        target: LocationTarget,
        mode: LocationCallbackMode,
        callback: CallbackId,
    ) {
        exec_command(CommandForBrowser::LocationCallback {
            target,
            mode,
            callback,
        });
    }

    pub fn location_set(&self, target: LocationTarget, mode: LocationSetMode, value: String) {
        exec_command(CommandForBrowser::LocationSet {
            target,
            mode,
            value,
        });
    }

    pub fn location_get(&self, target: LocationTarget) -> String {
        let response = exec_command(CommandForBrowser::LocationGet { target });

        let response = decode_json::<browser_response::LocationGet>(response);
        match response {
            Ok(response) => response.value,
            Err(err) => {
                log::error!("location_get -> decode error = {err}");
                "".into()
            }
        }
    }

    pub fn cookie_set(&self, name: String, value: String, expires_in: u64) {
        exec_command(CommandForBrowser::CookieSet {
            name,
            value,
            expires_in,
        });
    }

    pub fn cookie_json_set(&self, name: String, value: JsJson, expires_in: u64) {
        exec_command(CommandForBrowser::CookieJsonSet {
            name,
            value,
            expires_in,
        });
    }

    /// A call of its own (`dom_bulk_update`), not a command: a batch comes with every frame and
    /// every event, and it is the biggest thing crossing, so it goes as the bytes it is encoded
    /// to, where they are, with no copy and nothing to answer.
    pub fn dom_bulk_update(&self, list: Vec<DriverDomCommand>) {
        safe_wrappers::safe_dom_bulk_update(&encode_dom_commands(&list));
    }

    pub fn cookie_get(&self, name: String) -> String {
        let response = exec_command(CommandForBrowser::CookieGet { name });

        let response = decode_json::<browser_response::CookieGet>(response);
        match response {
            Ok(response) => response.value,
            Err(err) => {
                log::error!("cookie_get -> decode error = {err}");
                "".into()
            }
        }
    }

    pub fn cookie_json_get(&self, name: String) -> JsJson {
        let response = exec_command(CommandForBrowser::CookieJsonGet { name });

        let response = decode_json::<browser_response::CookieJsonGet>(response);
        match response {
            Ok(response) => response.value,
            Err(err) => {
                log::error!("cookie_get -> decode error = {err}");
                JsJson::Null
            }
        }
    }

    pub fn local_storage_get(&self, name: String) -> Option<String> {
        let response = exec_command(CommandForBrowser::LocalStorageGet { name });

        let response = decode_json::<browser_response::LocalStorageGet>(response);
        match response {
            Ok(response) => response.value,
            Err(err) => {
                log::error!("local_storage_get -> decode error = {err}");
                None
            }
        }
    }

    pub fn local_storage_set(&self, name: String, value: String) {
        exec_command(CommandForBrowser::LocalStorageSet { name, value });
    }

    pub fn local_storage_remove(&self, name: String) {
        exec_command(CommandForBrowser::LocalStorageRemove { name });
    }

    pub fn get_env(&self, name: impl Into<String>) -> Option<String> {
        let response = exec_command(CommandForBrowser::GetEnv { name: name.into() });

        let response = decode_json::<browser_response::GetEnv>(response);
        match response {
            Ok(response) => response.value,
            Err(err) => {
                log::error!("get_env -> decode error = {err}");
                None
            }
        }
    }

    pub fn console_log(
        &self,
        kind: ConsoleLogLevel,
        message: impl Into<String>,
        arg2: impl Into<String>,
        arg3: impl Into<String>,
        arg4: impl Into<String>,
    ) {
        exec_command(CommandForBrowser::Log {
            kind,
            message: message.into(),
            arg2: arg2.into(),
            arg3: arg3.into(),
            arg4: arg4.into(),
        });
    }

    pub fn timezone_offset(&self) -> i32 {
        let response = exec_command(CommandForBrowser::TimezoneOffset);

        let response = decode_json::<browser_response::TimezoneOffset>(response);
        match response {
            Ok(response) => {
                // Return in seconds to be compatible with chrono
                // Opposite as JS returns the offset backwards
                response.value * -60
            }
            Err(err) => {
                log::error!("api.timezone_offset -> incorrect result = {err}");

                0
            }
        }
    }

    pub fn languages(&self) -> Vec<String> {
        let response = exec_command(CommandForBrowser::Languages);

        match decode_json::<browser_response::Languages>(response) {
            Ok(response) => response.value,
            Err(err) => {
                log::error!("api.languages -> incorrect result = {err}");
                Vec::new()
            }
        }
    }

    pub fn history_back(&self) {
        exec_command(CommandForBrowser::HistoryBack);
    }

    pub fn image_preload(&self, url: String) {
        exec_command(CommandForBrowser::ImagePreload {
            url,
            callback: None,
        });
    }

    /// See [`crate::Driver::load_image`]. On the server the future never ends, as nothing
    /// loads there.
    pub fn image_load(&self, url: String) -> FutureBox<ImageLoad> {
        let (sender, future) = FutureBox::new();
        if !self.is_browser() {
            return future;
        }

        // Let go of once the answer came
        let kept: Rc<ValueMut<Option<DropResource>>> = Rc::new(ValueMut::new(None));
        let (callback, drop) = api_callbacks().register({
            let (kept, url) = (kept.clone(), url.clone());
            move |answer| {
                sender.publish(image_load(url.clone(), answer));
                kept.set(None);
                JsJson::Null
            }
        });
        kept.set(Some(drop));

        exec_command(CommandForBrowser::ImagePreload {
            url,
            callback: Some(callback),
        });
        future
    }

    pub fn pointer_lock(&self, dom_id: Option<u64>) {
        exec_command(CommandForBrowser::PointerLock { dom_id });
    }

    pub fn fullscreen(&self, dom_id: Option<u64>) {
        exec_command(CommandForBrowser::Fullscreen { dom_id });
    }

    /// See [`crate::Driver::remember_focus`]. The number the browser keeps the element under
    /// comes from the counter of callbacks, as each of them is of its own.
    pub fn remember_focus(&self) -> DropResource {
        let id = CallbackId::new().as_u64();
        exec_command(CommandForBrowser::FocusRemember { id });
        DropResource::new(move || {
            exec_command(CommandForBrowser::FocusReturn { id });
        })
    }

    pub fn image(&self, op: ImageOp) {
        exec_command(CommandForBrowser::Image { op: op.to_json() });
    }

    pub fn audio(&self, op: AudioOp) {
        exec_command(CommandForBrowser::Audio { op: op.to_json() });
    }

    pub fn get_random(&self, min: u32, max: u32) -> u32 {
        let response = exec_command(CommandForBrowser::GetRandom { min, max });

        let response = decode_json::<browser_response::GetRandom>(response);
        match response {
            Ok(response) => {
                // Return in seconds to be compatible with chrono
                // Opposite as JS returns the offset backwards
                response.value
            }
            Err(err) => {
                log::error!("get_random -> incorrect result = {err}");

                min
            }
        }
    }
}

/// What became of the image at `url`, as `canvas.ts` told it.
fn image_load(url: String, answer: JsJson) -> ImageLoad {
    match decode_json::<ImagePreloadAnswer>(answer) {
        Ok(ImagePreloadAnswer::Loaded { width, height }) => ImageLoad::Loaded {
            url,
            size: Size { width, height },
        },
        Ok(ImagePreloadAnswer::Failed) => ImageLoad::Failed { url },
        Err(err) => {
            log::error!("image_load -> decode error = {err}");
            ImageLoad::Failed { url }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::image_load;
    use crate::{
        JsJson, JsJsonNumber, JsJsonSerialize,
        dev::{CallbackId, command::CommandForBrowser},
        webgl::{ImageLoad, Size},
    };

    /// `api.ts` reads it as `{ ImagePreload: { url, callback } }`, the callback `null` for an
    /// image only preloaded.
    #[test]
    fn an_image_preload_is_the_command_the_driver_reads() {
        let preload = |callback: Option<CallbackId>| {
            CommandForBrowser::ImagePreload {
                url: "atlas.webp".to_string(),
                callback,
            }
            .to_json()
        };
        let command = |callback: JsJson| {
            let url = ("url".to_string(), JsJson::String("atlas.webp".to_string()));
            let callback = ("callback".to_string(), callback);
            let preload = (
                "ImagePreload".to_string(),
                JsJson::Object([url, callback].into()),
            );
            JsJson::Object([preload].into())
        };

        assert_eq!(preload(None), command(JsJson::Null));
        assert_eq!(
            preload(Some(CallbackId::from_u64(7))),
            command(JsJson::Number(JsJsonNumber(7.0)))
        );
    }

    /// `canvas.ts` tells `{ Loaded: { width, height } }`, or `"Failed"`.
    #[test]
    fn an_image_loaded_is_told_with_its_size_or_as_failed() {
        let number = |value: f64| JsJson::Number(JsJsonNumber(value));
        let size = [
            ("width".to_string(), number(640.0)),
            ("height".to_string(), number(480.0)),
        ];
        let loaded = JsJson::Object([("Loaded".to_string(), JsJson::Object(size.into()))].into());

        assert_eq!(
            image_load("a.webp".to_string(), loaded),
            ImageLoad::Loaded {
                url: "a.webp".to_string(),
                size: Size {
                    width: 640,
                    height: 480
                }
            }
        );
        assert_eq!(
            image_load("b.webp".to_string(), JsJson::String("Failed".to_string())),
            ImageLoad::Failed {
                url: "b.webp".to_string()
            }
        );
        assert_eq!(
            image_load("c.webp".to_string(), JsJson::Null),
            ImageLoad::Failed {
                url: "c.webp".to_string()
            },
            "an answer that doesn't read is a failure"
        );
    }

    /// `api.ts` reads them as `{ FocusRemember: { id } }` and `{ FocusReturn: { id } }`.
    #[test]
    fn remembering_the_focus_is_the_commands_the_driver_reads() {
        let command = |name: &str| {
            let id = ("id".to_string(), JsJson::Number(crate::JsJsonNumber(3.0)));
            JsJson::Object([(name.to_string(), JsJson::Object([id].into()))].into())
        };

        assert_eq!(
            CommandForBrowser::FocusRemember { id: 3 }.to_json(),
            command("FocusRemember")
        );
        assert_eq!(
            CommandForBrowser::FocusReturn { id: 3 }.to_json(),
            command("FocusReturn")
        );
    }

    /// `api.ts` reads it as `{ PointerLock: { dom_id } }`, `null` to let the pointer go.
    #[test]
    fn a_pointer_lock_is_the_command_the_driver_reads() {
        let lock = |dom_id: JsJson| {
            let dom_id = ("dom_id".to_string(), dom_id);
            JsJson::Object([("PointerLock".to_string(), JsJson::Object([dom_id].into()))].into())
        };

        assert_eq!(
            CommandForBrowser::PointerLock { dom_id: Some(7) }.to_json(),
            lock(JsJson::Number(crate::JsJsonNumber(7.0)))
        );
        assert_eq!(
            CommandForBrowser::PointerLock { dom_id: None }.to_json(),
            lock(JsJson::Null)
        );
    }

    /// `api.ts` reads it as `{ Fullscreen: { dom_id } }`, `null` to leave the whole screen.
    #[test]
    fn a_fullscreen_is_the_command_the_driver_reads() {
        let fullscreen = |dom_id: JsJson| {
            let dom_id = ("dom_id".to_string(), dom_id);
            JsJson::Object([("Fullscreen".to_string(), JsJson::Object([dom_id].into()))].into())
        };

        assert_eq!(
            CommandForBrowser::Fullscreen { dom_id: Some(7) }.to_json(),
            fullscreen(JsJson::Number(crate::JsJsonNumber(7.0)))
        );
        assert_eq!(
            CommandForBrowser::Fullscreen { dom_id: None }.to_json(),
            fullscreen(JsJson::Null)
        );
    }

    /// `api.ts` reads it as `{ Audio: { op: { PlaySound: { id, volume } } } }`, and `audio.ts`
    /// the op.
    #[test]
    fn an_audio_call_is_the_command_the_driver_reads() {
        use crate::{JsJsonNumber, dev::command::AudioOp};

        let object = |entries: Vec<(&str, JsJson)>| {
            JsJson::Object(
                entries
                    .into_iter()
                    .map(|(key, value)| (key.to_string(), value))
                    .collect(),
            )
        };
        let play = object(vec![
            ("id", JsJson::Number(JsJsonNumber(1.0))),
            ("volume", JsJson::Number(JsJsonNumber(0.5))),
        ]);

        assert_eq!(
            CommandForBrowser::Audio {
                op: AudioOp::PlaySound { id: 1, volume: 0.5 }.to_json()
            }
            .to_json(),
            object(vec![(
                "Audio",
                object(vec![("op", object(vec![("PlaySound", play)]))])
            )])
        );
    }
}
