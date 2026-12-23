use std::rc::Rc;

use crate::{
    Computed, Context, RequestResponse, Value,
    dev::SsrFetchResponse,
    driver_module::api::{api_fetch, api_timers},
    fetch::request_builder::RequestBuilder,
    struct_mut::ValueMut,
    transaction,
};

/// Grows with each call, so it also tells which of two things came first.
pub fn get_unique_id() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(1);
    COUNTER.fetch_add(1, Ordering::Relaxed)
}

/// Whom what a cache keeps is for: what the server gives one user isn't for another.
#[derive(Clone, PartialEq)]
enum Whose {
    /// Whoever has this bearer token - with `None`, a guest.
    Token(Option<String>),
    /// Whoever there is once the event is over, see [`CacheValue::set_own`].
    Current,
}

/// What a cache keeps, and whom it is for.
#[derive(Clone)]
struct Kept<T: Clone + PartialEq + 'static> {
    value: Value<(Whose, T)>,
    bearer_auth: Computed<Option<String>>,
    /// What there is once what was for another token is let go of.
    nothing: T,
    /// Lets go of what the cache keeps besides `value`, f. ex. the rows of a list.
    forget: Rc<dyn Fn()>,
}

impl<T: Clone + PartialEq + 'static> Kept<T> {
    /// The value, if it's for the bearer token there is.
    fn get(&self, context: &Context) -> Option<T> {
        let (whose, value) = self.value.get(context);
        // Read also for a value that is anyone's, so that a reader hears of a new token
        let token = self.bearer_auth.get(context);
        match whose {
            Whose::Token(kept_for) if kept_for != token => None,
            _ => Some(value),
        }
    }

    fn set(&self, value: T) {
        if transaction(|context| self.get(context)).is_none() {
            (self.forget)();
        }
        self.value
            .set((Whose::Token(current(&self.bearer_auth)), value));
    }

    /// Lets go of what is for another bearer token than the one there is.
    fn renew(&self) {
        if transaction(|context| self.get(context)).is_none() {
            self.set(self.nothing.clone());
        }
    }
}

/// What a cache keeps, or how far it is with fetching it: good for one bearer token only.
#[derive(Clone)]
pub struct CacheValue<T: Clone + PartialEq + 'static> {
    kept: Kept<T>,
    /// What a computed or a subscription reads, see `get`.
    read: Computed<Option<T>>,
    /// When it was forgotten last, by [`get_unique_id`].
    forgotten: Rc<ValueMut<u64>>,
    /// If it's yet to be renewed after the event, see `renew`.
    renewing: Rc<ValueMut<bool>>,
}

fn current(bearer_auth: &Computed<Option<String>>) -> Option<String> {
    transaction(|context| bearer_auth.get(context))
}

/// How many times at most a cache sends its request, while each time the bearer token changes
/// before the answer comes.
const MOST_SENDS: u32 = 5;

/// Sends the request of a cache and waits for the response - the one to the bearer token there is
/// by then. Tells also when the request for it was sent, by [`get_unique_id`]: what has happened
/// since may not be in the response.
///
/// The token may change while the request is on its way, or only come then, on a page shown before
/// the login. The response is for the token before: a refusal, or the data of another user. So it's
/// dropped, and the request goes again with the new one - [`MOST_SENDS`] times at most, as a token
/// that changes more often than the server answers would have it go forever. Then it's an error.
pub async fn fetch_with_current_token(request: &RequestBuilder) -> (u64, RequestResponse) {
    let bearer_auth = request.get_bearer_auth();

    let mut token = current(&bearer_auth);
    let mut sends = 1;
    loop {
        let sent_at = get_unique_id();
        let sent = request.clone().to_request(token.clone());
        let result = api_fetch().fetch(sent.clone()).await;

        let token_now = current(&bearer_auth);
        if token_now == token {
            return (sent_at, RequestResponse::new(sent, result));
        }
        if sends == MOST_SENDS {
            let message = format!(
                "the bearer token changed while each of {MOST_SENDS} requests was on its way"
            );
            let error = RequestResponse::new(sent, SsrFetchResponse::Err { message });
            return (sent_at, error);
        }
        sends += 1;
        token = token_now;
    }
}

impl<T: Clone + PartialEq + 'static> CacheValue<T> {
    /// `nothing` is what it holds once what was for another bearer token is let go of, when also
    /// `forget` is called, for what the cache keeps besides the value.
    pub fn new(
        init_value: T,
        nothing: T,
        forget: impl Fn() + 'static,
        bearer_auth: Computed<Option<String>>,
    ) -> Self {
        // For the token there is at the start. With it the server fetched what came with the page,
        // which a cache starts with, so that hydration doesn't fetch it again.
        let kept = Kept {
            value: Value::new((Whose::Token(current(&bearer_auth)), init_value)),
            bearer_auth,
            nothing,
            forget: Rc::new(forget),
        };

        let for_token_now = Computed::from({
            let kept = kept.clone();
            move |context| kept.get(context)
        });

        // Once a reader sees there is nothing for the token, what is for another one goes, and
        // the reader hears of that, and asks the server. Not at once, as the reader may be on a
        // page left in the same transaction - f. ex. on logout - and gone by then.
        let read = for_token_now.when_connect({
            let for_token_now = for_token_now.clone();
            let kept = kept.clone();
            move || {
                let kept = kept.clone();
                for_token_now.clone().subscribe(move |value| {
                    if value.is_none() {
                        let kept = kept.clone();
                        // An immediate, as a background tab runs a timeout a second or more late
                        api_timers().set_immediate_and_detach(move || kept.renew());
                    }
                })
            }
        });

        CacheValue {
            kept,
            read,
            forgotten: Rc::new(ValueMut::new(0)),
            renewing: Rc::new(ValueMut::new(false)),
        }
    }

    /// The value, if it is for the bearer token there is, `None` when it's for another one.
    ///
    /// A read in a transaction gives what the cell holds now, as with a [`Value`] - also when the
    /// transaction has just set it. A computed or a subscription gets it as from a [`Computed`],
    /// brought up to date by the wave. Given `None`, it gets the value again once what is for
    /// another token is let go of, if it's still there then, so it shouldn't fetch before that.
    pub fn get(&self, context: &Context) -> Option<T> {
        if context.is_tracking() {
            // Through `read`: reading it keeps the token watched, and puts the reader two
            // computeds below the value, as deep as a `Router`'s render. The wave reaches nodes
            // level by level, so a write made first in a transaction - the address, when
            // leaving the page - then reaches that render before the readers of this cache
            // (see `crate::transaction`). Giving the cell's value here instead would make the
            // reader depend on a node the graph doesn't list as its parent.
            self.read.get(context)
        } else {
            // Straight from the cell: `read` read in an open transaction still has the value
            // from before its writes. A read outside of the graph's callbacks records no
            // parent, so nothing depends on it.
            self.kept.get(context)
        }
    }

    /// Sets a value for the bearer token there is, f. ex. what the server answered to it, see
    /// [`fetch_with_current_token`]. What the cache keeps for another one goes first.
    pub fn set(&self, value: T) {
        self.kept.set(value);
    }

    /// Sets what the app has itself, for whoever there is once this event is over: a bearer token
    /// set just before, f. ex. on login, can't be read until then.
    pub fn set_own(&self, value: T) {
        self.kept.value.set((Whose::Current, value));

        let kept = self.kept.clone();
        api_timers().set_immediate_and_detach(move || {
            let (whose, value) = transaction(|context| kept.value.get(context));
            if whose == Whose::Current {
                kept.set(value);
            }
        });
    }

    /// Sets another version of what [`Self::get`] gave, for the same user. In the event of a login
    /// that's the one before still, and it goes with what is theirs, see [`Self::renew`].
    pub fn replace(&self, value: T) {
        self.kept.value.change(|kept| kept.1 = value);
        self.renew();
    }

    /// Lets go of what is for another bearer token than the one there is, before something for
    /// this one is put next to it. Does so once more after the event: a token set in it, f. ex. on
    /// login, can't be read until then, and what was put is among what is for the one before.
    pub fn renew(&self) {
        self.kept.renew();

        // Once an event, however many rows the app changes in it
        if self.renewing.get() {
            return;
        }
        self.renewing.set(true);

        let kept = self.kept.clone();
        let renewing = self.renewing.clone();
        api_timers().set_immediate_and_detach(move || {
            renewing.set(false);
            kept.renew();
        });
    }

    /// Lets go of the value, and has [`Self::forgotten_since`] tell which answers go with it.
    pub fn forget(&self) {
        self.forgotten.set(get_unique_id());
        self.kept.set(self.kept.nothing.clone());
    }

    /// Whether it was forgotten after a request was `sent`. The answer may be from before that, so
    /// it isn't to be taken in.
    pub fn forgotten_since(&self, sent: u64) -> bool {
        self.forgotten.get() > sent
    }

    /// Whether a computed or a subscription waits for a value: it reads this one, and there is
    /// nothing, as after [`Self::forget`].
    pub fn is_wanted(&self) -> bool {
        self.read.is_watched()
            && transaction(|context| self.get(context)).as_ref() == Some(&self.kept.nothing)
    }
}
