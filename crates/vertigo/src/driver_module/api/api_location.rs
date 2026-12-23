use std::rc::Rc;
use vertigo_macro::store;

use crate::{
    DropResource,
    dev::{
        CallbackId,
        command::{LocationCallbackMode, LocationSetMode, LocationTarget},
    },
};

use super::{CallbackStore, api_browser_command};

thread_local! {
    /// There as long as the browser can be told that a listener is gone, see `on_change`.
    static ALIVE: Rc<()> = Rc::new(());
}

#[store]
pub fn api_location() -> Rc<ApiLocation> {
    ApiLocation::new()
}

pub struct ApiLocation {
    callback: CallbackStore<String, ()>,
}

impl ApiLocation {
    fn new() -> Rc<ApiLocation> {
        Rc::new(ApiLocation {
            callback: CallbackStore::new(),
        })
    }

    pub fn callback(&self, callback: CallbackId, value: String) {
        self.callback.call(callback, value);
    }

    pub fn get_location(&self, target: LocationTarget) -> String {
        api_browser_command().location_get(target) //LocationTarget::Hash)
    }

    pub fn on_change(
        &self,
        target: LocationTarget,
        callback: impl Fn(String) + 'static,
    ) -> DropResource {
        let (callback, drop) = self.callback.register(callback);

        api_browser_command().location_callback(target, LocationCallbackMode::Add, callback);

        // After the call, which has made the thread-locals the one below goes through: a thread
        // that ends takes the last one made down first, so this one before any of them
        ALIVE.with(|_| ());

        DropResource::new(move || {
            // Not when the thread ends with a router in a `#[store]`, as one of an app's tests may:
            // the call would panic, which aborts the process there
            if ALIVE.try_with(|_| ()).is_ok() {
                api_browser_command().location_callback(
                    target,
                    LocationCallbackMode::Remove,
                    callback,
                );
            }
            drop.off();
        })
    }

    pub fn push_location(&self, target: LocationTarget, mode: LocationSetMode, new_location: &str) {
        api_browser_command().location_set(target, mode, new_location.to_string());
    }
}
