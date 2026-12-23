#[cfg(all(not(test), target_arch = "wasm32", target_os = "unknown"))]
mod inner {
    #[link(wasm_import_module = "mod")]
    unsafe extern "C" {
        pub fn panic_message(long_ptr: u64);
        pub fn dom_access(long_ptr: u64) -> u64;
        pub fn dom_bulk_update(long_ptr: u64);
    }
}

#[cfg(all(not(test), target_arch = "wasm32", target_os = "unknown"))]
pub mod safe_wrappers {
    use crate::dev::LongPtr;

    use super::inner::*;

    pub fn safe_panic_message(long_ptr: LongPtr) {
        let long_ptr = long_ptr.get_long_ptr();
        unsafe { panic_message(long_ptr) }
    }

    pub fn safe_dom_access(long_ptr: LongPtr) -> LongPtr {
        let long_ptr = long_ptr.get_long_ptr();
        let result = unsafe { dom_access(long_ptr) };
        LongPtr::from(result)
    }

    /// A batch of DOM commands, read where it is while the call lasts.
    pub fn safe_dom_bulk_update(commands: &[u8]) {
        let long_ptr = LongPtr::new(commands.as_ptr() as u32, commands.len() as u32);
        unsafe { dom_bulk_update(long_ptr.get_long_ptr()) }
    }
}

#[cfg(any(test, not(target_arch = "wasm32"), not(target_os = "unknown")))]
pub mod safe_wrappers {
    use std::rc::Rc;
    use vertigo_macro::store;

    use crate::{
        JsJson, JsJsonSerialize,
        dev::{
            LongPtr,
            command::{CommandForBrowser, LocationTarget, browser_response, decode_json},
        },
        driver_module::api::api_arguments,
        struct_mut::HashMapMut,
    };

    #[cfg(test)]
    use crate::struct_mut::{ValueMut, VecMut};

    pub fn safe_panic_message(_long_ptr: LongPtr) {}

    #[cfg(test)]
    pub fn safe_dom_bulk_update(commands: &[u8]) {
        test_dom_batches().push(commands.to_vec());
    }

    #[cfg(not(test))]
    pub fn safe_dom_bulk_update(_commands: &[u8]) {}

    /// The DOM batches the browser got, in order. A test reads them with
    /// `tests::browser::dom_batches_during`.
    #[cfg(test)]
    #[store]
    pub fn test_dom_batches() -> Rc<VecMut<Vec<u8>>> {
        Rc::default()
    }

    /// Env the tests pretend the server passed to the app (`Driver::env`).
    #[cfg(test)]
    #[store]
    pub fn test_env() -> Rc<HashMapMut<String, String>> {
        Rc::default()
    }

    /// Responses the tests pretend the server fetched while rendering the page
    /// (`data-fetch-cache`, an encoded `SsrFetchCache`).
    #[cfg(test)]
    #[store]
    pub fn test_fetch_cache() -> Rc<ValueMut<Option<String>>> {
        Rc::default()
    }

    /// Whether the tests pretend to run in the browser (`Driver::is_browser`), not on the
    /// server as by default.
    #[cfg(test)]
    #[store]
    pub fn test_browser() -> Rc<ValueMut<bool>> {
        Rc::default()
    }

    /// The calls of `vertigo::audio` the browser got, in order.
    #[cfg(test)]
    #[store]
    pub fn test_audio() -> Rc<VecMut<crate::dev::command::AudioOp>> {
        Rc::default()
    }

    /// The files the tests pretend were picked into a file input (`DomElementRef::files`).
    #[cfg(test)]
    #[store]
    pub fn test_files() -> Rc<ValueMut<Vec<browser_response::FileInfo>>> {
        Rc::default()
    }

    /// The files the browser was told it may forget (`BrowserFile`), in order.
    #[cfg(test)]
    #[store]
    pub fn test_released_files() -> Rc<VecMut<u64>> {
        Rc::default()
    }

    /// What the app asked of the browser and has no answer to yet - requests, timers, websockets
    /// and what it sent over them, to hear of a new address - in order. A test answers it with
    /// `tests::browser`.
    #[cfg(test)]
    #[store]
    pub fn test_asked() -> Rc<VecMut<CommandForBrowser>> {
        Rc::default()
    }

    /// `localStorage` off the browser, f. ex. in an app's tests on the host: a map of the
    /// thread, so a test reads back what it stored, and tests in threads of their own don't
    /// see each other's.
    #[store]
    fn local_storage() -> Rc<HashMapMut<String, String>> {
        Rc::default()
    }

    #[cfg(test)]
    fn is_browser() -> bool {
        test_browser().get()
    }

    #[cfg(not(test))]
    fn is_browser() -> bool {
        false
    }

    #[cfg(test)]
    fn audio(op: crate::dev::command::AudioOp) {
        test_audio().push(op);
    }

    #[cfg(not(test))]
    fn audio(_op: crate::dev::command::AudioOp) {}

    #[cfg(test)]
    fn files() -> Vec<browser_response::FileInfo> {
        test_files().get()
    }

    #[cfg(not(test))]
    fn files() -> Vec<browser_response::FileInfo> {
        Vec::new()
    }

    #[cfg(test)]
    fn file_released(id: u64) {
        test_released_files().push(id);
    }

    #[cfg(not(test))]
    fn file_released(_id: u64) {}

    #[cfg(test)]
    fn asked(command: CommandForBrowser) {
        test_asked().push(command);
    }

    #[cfg(not(test))]
    fn asked(_command: CommandForBrowser) {}

    /// As the browser does: whoever listens hears of the address before the call setting it
    /// returns.
    #[cfg(test)]
    fn location_set(target: LocationTarget, address: &str) {
        crate::tests::browser::go_to(target, address);
    }

    #[cfg(not(test))]
    fn location_set(_target: LocationTarget, _address: &str) {}

    #[cfg(test)]
    fn env(name: &str) -> Option<String> {
        test_env().get(&name.to_string())
    }

    #[cfg(not(test))]
    fn env(_name: &str) -> Option<String> {
        None
    }

    #[cfg(test)]
    fn fetch_cache() -> Option<String> {
        test_fetch_cache().get()
    }

    #[cfg(not(test))]
    fn fetch_cache() -> Option<String> {
        None
    }

    pub fn safe_dom_access(long_ptr: LongPtr) -> LongPtr {
        let json = api_arguments().get_by_long_ptr(long_ptr);

        let command_res = decode_json::<CommandForBrowser>(json);

        match command_res {
            Ok(command) => {
                let response = match command {
                    CommandForBrowser::FetchCacheGet => browser_response::FetchCacheGet {
                        data: fetch_cache(),
                    }
                    .to_json(),
                    CommandForBrowser::IsBrowser => {
                        let response = browser_response::IsBrowser {
                            value: is_browser(),
                        };
                        response.to_json()
                    }
                    CommandForBrowser::GetDateNow => {
                        let response = browser_response::GetDateNow { value: 0 };
                        response.to_json()
                    }
                    CommandForBrowser::LocationGet { target: _ } => {
                        browser_response::LocationGet { value: "".into() }.to_json()
                    }
                    CommandForBrowser::CookieGet { name: _ } => {
                        browser_response::CookieGet { value: "".into() }.to_json()
                    }
                    CommandForBrowser::CookieJsonGet { name: _ } => {
                        browser_response::CookieJsonGet {
                            value: JsJson::Null,
                        }
                        .to_json()
                    }
                    CommandForBrowser::LocalStorageGet { name } => {
                        browser_response::LocalStorageGet {
                            value: local_storage().get(&name),
                        }
                        .to_json()
                    }
                    CommandForBrowser::LocalStorageSet { name, value } => {
                        local_storage().insert(name, value);
                        JsJson::Null
                    }
                    CommandForBrowser::LocalStorageRemove { name } => {
                        local_storage().remove(&name);
                        JsJson::Null
                    }
                    CommandForBrowser::GetEnv { name } => {
                        browser_response::GetEnv { value: env(&name) }.to_json()
                    }
                    CommandForBrowser::TimezoneOffset => {
                        browser_response::TimezoneOffset { value: 0 }.to_json()
                    }
                    CommandForBrowser::Languages => {
                        browser_response::Languages { value: Vec::new() }.to_json()
                    }
                    CommandForBrowser::GetRandom { min, max: _ } => {
                        browser_response::GetRandom { value: min }.to_json()
                    }
                    CommandForBrowser::Audio { op } => {
                        match crate::dev::command::decode_json(op) {
                            Ok(op) => audio(op),
                            Err(err) => log::error!("audio -> decode error = {err}"),
                        }
                        JsJson::Null
                    }
                    CommandForBrowser::FilesOf { dom_id: _ } => {
                        browser_response::FilesOf { value: files() }.to_json()
                    }
                    CommandForBrowser::FileRelease { id } => {
                        file_released(id);
                        JsJson::Null
                    }
                    CommandForBrowser::LocationSet { target, value, .. } => {
                        location_set(target, &value);
                        JsJson::Null
                    }
                    command @ (CommandForBrowser::FetchExec { .. }
                    | CommandForBrowser::WebsocketRegister { .. }
                    | CommandForBrowser::WebsocketSendMessage { .. }
                    | CommandForBrowser::TimerSet { .. }
                    | CommandForBrowser::LocationCallback { .. }) => {
                        asked(command);
                        JsJson::Null
                    }
                    CommandForBrowser::SetStatus { .. }
                    | CommandForBrowser::WebsocketUnregister { .. }
                    | CommandForBrowser::TimerClear { .. }
                    | CommandForBrowser::AnimationFrameStart
                    | CommandForBrowser::AnimationFrameStop
                    | CommandForBrowser::CookieSet { .. }
                    | CommandForBrowser::CookieJsonSet { .. }
                    | CommandForBrowser::Log { .. }
                    | CommandForBrowser::HistoryBack
                    | CommandForBrowser::ImagePreload { .. }
                    | CommandForBrowser::PointerLock { .. }
                    | CommandForBrowser::Fullscreen { .. }
                    | CommandForBrowser::FocusRemember { .. }
                    | CommandForBrowser::FocusReturn { .. }
                    | CommandForBrowser::JsApiCall { .. }
                    | CommandForBrowser::Image { .. }
                    | CommandForBrowser::DomBulkUpdate { .. } => JsJson::Null,
                };

                return response.to_ptr_long();
            }
            Err(err) => {
                log::error!("safe_dom_access -> decode error = {err}");
            }
        }

        LongPtr::from(0)
    }
}
