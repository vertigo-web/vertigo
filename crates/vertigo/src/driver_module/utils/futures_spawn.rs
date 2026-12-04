use std::{
    future::Future,
    mem::ManuallyDrop,
    pin::Pin,
    rc::Rc,
    task::{Context, RawWaker, RawWakerVTable, Waker},
};

use crate::{driver_module::api::api_timers, struct_mut::ValueMut};

#[inline]
pub fn spawn_local<F>(future: F)
where
    F: Future<Output = ()> + 'static,
{
    Task::spawn(Box::pin(future));
}

struct Inner {
    future: Pin<Box<dyn Future<Output = ()>>>,
    waker: Waker,
}

pub(crate) struct Task {
    inner: ValueMut<Option<Inner>>,
}

impl Task {
    pub(crate) fn spawn(future: Pin<Box<dyn Future<Output = ()>>>) {
        let this = Rc::new(Self {
            inner: ValueMut::new(None),
        });

        let waker = unsafe { Waker::from_raw(Task::into_raw_waker(Rc::clone(&this))) };

        this.inner.set(Some(Inner { future, waker }));

        Task::wake_by_ref(&this);
    }

    fn wake_by_ref(this: &Rc<Self>) {
        let this_clone = this.clone();

        // Once the browser is done with what woke it - an event, with its default action, and
        // the DOM changes made there - and each time in a task of its own, so a task that wakes
        // itself lets the page take input and draw in between. As a timeout of 0 would, but a
        // background tab runs that one a second or more late, and the task would wait with it.
        api_timers().set_immediate_and_detach(move || {
            this_clone.run();
        });
    }

    fn into_raw_waker(this: Rc<Self>) -> RawWaker {
        fn raw_clone(ptr: *const ()) -> RawWaker {
            let ptr = ManuallyDrop::new(unsafe { Rc::from_raw(ptr as *const Task) });
            Task::into_raw_waker((*ptr).clone())
        }

        fn raw_wake(ptr: *const ()) {
            let ptr = unsafe { Rc::from_raw(ptr as *const Task) };
            Task::wake_by_ref(&ptr);
        }

        fn raw_wake_by_ref(ptr: *const ()) {
            let ptr = ManuallyDrop::new(unsafe { Rc::from_raw(ptr as *const Task) });
            Task::wake_by_ref(&ptr);
        }

        fn raw_drop(ptr: *const ()) {
            drop(unsafe { Rc::from_raw(ptr as *const Task) });
        }

        const VTABLE: RawWakerVTable =
            RawWakerVTable::new(raw_clone, raw_wake, raw_wake_by_ref, raw_drop);

        RawWaker::new(Rc::into_raw(this) as *const (), &VTABLE)
    }

    fn run(&self) {
        self.inner.change(|borrow| {
            let inner = match borrow.as_mut() {
                Some(inner) => inner,
                None => return,
            };

            let poll = {
                let mut cx = Context::from_waker(&inner.waker);
                inner.future.as_mut().poll(&mut cx)
            };

            if poll.is_ready() {
                *borrow = None;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use crate::{
        dev::{CallbackId, FutureBox, command::TimerKind},
        driver_module::api::api_timers,
        struct_mut::ValueMut,
    };

    #[test]
    fn spawn_runs_a_task_and_again_when_woken_as_an_immediate() {
        let set: Rc<ValueMut<Vec<(u32, CallbackId, TimerKind)>>> = Rc::default();
        api_timers().set_mock_handler({
            let set = set.clone();
            move |duration, callback, kind| set.change(|set| set.push((duration, callback, kind)))
        });

        // Not a timeout of 0, which a background tab runs a second or more late
        let next = || match set.change(std::mem::take).as_slice() {
            [(0, callback, TimerKind::Immediate)] => *callback,
            other => panic!("expected one immediate, got {other:?}"),
        };

        let (wake, woken) = FutureBox::new();
        let done = Rc::new(ValueMut::new(false));

        crate::spawn({
            let done = done.clone();
            async move {
                woken.await;
                done.set(true);
            }
        });

        api_timers().callback_timeout(next());
        assert!(!done.get());

        wake.publish(());
        api_timers().callback_timeout(next());
        assert!(done.get());
    }
}
