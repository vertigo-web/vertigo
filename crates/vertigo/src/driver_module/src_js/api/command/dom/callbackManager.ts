import { ExportType } from "../../../wasm_module";
import { getFiles, readFile, sendFiles, Send } from "./dataTransfer";
import { JsJsonType, parseJson, stringifyJson } from "../../../jsjson";
import { ModuleControllerType } from "../../../wasm_init";
import { MapNodes } from "./map_nodes";
import { CallbackId } from "../../types";

/// One DOM event, turned into at most one call into wasm.
///
/// `send` is bound to the callback id at registration, so a handler never needs to know it.
type Handler = (event: Event, send: Send) => void;

const notify: Handler = (_event, send) => {
    send(undefined);
};

const notifyPreventDefault: Handler = (event, send) => {
    event.preventDefault();
    send(undefined);
};

/// Wasm decides: a truthy reply means the default was not wanted.
const notifyPreventIfTrue: Handler = (event, send) => {
    if (send(undefined)) {
        event.preventDefault();
    }
};

/// What a `PointerEvent` may ask about the capture of its pointer.
type PointerCapture = { capture: () => void, release: () => void };

/// Captures or releases a pointer, which may be up already, f. ex. a finger in `pointerup`: the
/// browser's error goes to the console, and the listener goes on.
const tryCapture = (name: string, action: () => void) => {
    try {
        action();
    } catch (error) {
        console.warn(name, error);
    }
};

/// What the handler in wasm asked of the browser: the flags of a `ClickEvent`, a `WheelEvent` or
/// a `PointerEvent`. Only a `PointerEvent` asks to capture the pointer or to release it, and
/// gives `pointerCapture` for it.
const applyFlags = (event: Event, flags: JsJsonType, pointerCapture?: PointerCapture) => {
    // Check if flags is an object (JsJson Object type)
    if (flags !== null && typeof flags === 'object' && !Array.isArray(flags)) {
        if ('stop_propagation' in flags && flags['stop_propagation'] === true) {
            event.stopPropagation();
        }
        if ('prevent_default' in flags && flags['prevent_default'] === true) {
            event.preventDefault();
        }
        if (pointerCapture && 'capture_pointer' in flags && flags['capture_pointer'] === true) {
            tryCapture('capture_pointer', pointerCapture.capture);
        }
        if (pointerCapture && 'release_pointer' in flags && flags['release_pointer'] === true) {
            tryCapture('release_pointer', pointerCapture.release);
        }
    }
};

/// Wasm gets the modifier keys and where the pointer clicked, and replies with the `ClickEvent`
/// flags. The browser's default action - following a link, submitting a form, toggling a
/// checkbox - goes ahead unless the handler asked to prevent it. A click from the keyboard or from
/// a script comes without a pointer: its `detail`, the count of clicks, is 0. The pointer goes
/// relative to the element with the listener, as for the wheel.
export const click: Handler = (event, send) => {
    const target = event.currentTarget;

    if (!(event instanceof MouseEvent) || !(target instanceof Element)) {
        throw Error('#click');
    }

    let position = null;
    if (event.detail !== 0) {
        const rect = target.getBoundingClientRect();
        position = [event.clientX - rect.left, event.clientY - rect.top, rect.width, rect.height];
    }

    // Payload order MUST match the Rust decoder `ClickEvent::from_driver`.
    applyFlags(event, send([
        event.altKey,
        event.ctrlKey,
        event.shiftKey,
        event.metaKey,
        position,
    ]));
};

/// Wasm replies with the `WheelEvent` flags: the page scrolls, or zooms, unless the handler
/// asked to prevent it. The pointer goes relative to the element with the listener, the one
/// whose size comes along, rather than to the child under the pointer as `offsetX` would.
export const wheel: Handler = (event, send) => {
    const target = event.currentTarget;

    if (!(event instanceof WheelEvent) || !(target instanceof Element)) {
        throw Error('#wheel');
    }

    const rect = target.getBoundingClientRect();

    // Payload order MUST match the Rust decoder `WheelEvent::from_driver`.
    applyFlags(event, send([
        event.deltaX,
        event.deltaY,
        event.deltaZ,
        event.deltaMode,
        event.clientX - rect.left,
        event.clientY - rect.top,
        rect.width,
        rect.height,
        event.altKey,
        event.ctrlKey,
        event.shiftKey,
        event.metaKey,
    ]));
};

/// The pointer events of `target`: the element with the listener, or with a hook, which listens
/// on the document. Wasm replies with the `PointerEvent` flags, and with `capture_pointer` the
/// events of this pointer go to `target` until it's released. With `release_pointer` they go again
/// to the element under the pointer. The capture is held by the target of the event: a captured
/// pointer's events go to the element holding it, and a browser captures a touching finger by
/// itself for the element it touched. The pointer goes relative to `target`, as for the wheel.
export const pointerOf = (target: EventTarget | null): Handler => (event, send) => {
    if (!(event instanceof PointerEvent) || !(target instanceof Element)) {
        throw Error('#pointer');
    }

    const rect = target.getBoundingClientRect();

    // Payload order MUST match the Rust decoder `PointerEvent::from_driver`.
    applyFlags(event, send([
        event.pointerId,
        event.pointerType,
        event.isPrimary,
        event.button,
        event.buttons,
        event.clientX - rect.left,
        event.clientY - rect.top,
        rect.width,
        rect.height,
        event.altKey,
        event.ctrlKey,
        event.shiftKey,
        event.metaKey,
        event.movementX,
        event.movementY,
    ]), {
        capture: () => {
            target.setPointerCapture(event.pointerId);
        },
        release: () => {
            const holder = event.target;
            if (holder instanceof Element && holder.hasPointerCapture(event.pointerId)) {
                holder.releasePointerCapture(event.pointerId);
            }
        },
    });
};

/// The pointer events, all four of them, of the element with the listener.
export const pointer: Handler = (event, send) => {
    pointerOf(event.currentTarget)(event, send);
};

/// Where the content of the element is scrolled to, and how big it and its visible part are.
/// A scroll has happened already, so wasm has nothing to reply.
const scrollOf = (target: Element, send: Send) => {
    // Payload order MUST match the Rust decoder `ScrollEvent::from_driver`.
    send([
        target.scrollTop,
        target.scrollLeft,
        target.scrollWidth,
        target.scrollHeight,
        target.clientWidth,
        target.clientHeight,
    ]);
};

/// The scroll of the element, read after it.
export const scroll: Handler = (event, send) => {
    const target = event.currentTarget;

    if (!(target instanceof Element)) {
        throw Error('#scroll');
    }

    scrollOf(target, send);
};

/// `input` and `change` differ only in whether a `<select>` counts as a value source. They
/// also share a warning, which stays one literal rather than two identical copies.
const readValue = (allowSelect: boolean): Handler => (event, send) => {
    const target = event.target;

    if (target instanceof HTMLInputElement
        || target instanceof HTMLTextAreaElement
        || (allowSelect && target instanceof HTMLSelectElement)) {
        send(target.value);
        return;
    }

    console.warn('event input ignore', target);
};

/// `change` of a checkbox or a radio button, with whether it is checked now - its `value` is
/// the same either way.
const changeChecked: Handler = (event, send) => {
    const target = event.target;

    if (target instanceof HTMLInputElement) {
        send(target.checked);
        return;
    }

    console.warn('changeChecked: not an input', target);
};

/// The files picked into a file input, read and sent to wasm. The input keeps them, as a file
/// input does, so a form shows the file it is about to send. A second pick of the same file is no
/// change to the browser: an app taking files one pick after another puts a new input in place
/// of the used one.
const changeFile: Handler = (event, send) => {
    const target = event.target;

    if (target instanceof HTMLInputElement && target.files !== null && target.files.length > 0) {
        const promises = [];

        for (let i = 0; i < target.files.length; i++) {
            const file = target.files[i];
            if (file !== undefined) {
                promises.push(readFile(file));
            }
        }

        if (promises.length > 0) {
            sendFiles(promises, send, 'changeFile ->');
        }

        return;
    }

    console.warn('changeFile: not a file input or no files', target);
};

const drop: Handler = (event, send) => {
    event.preventDefault();

    if (event instanceof DragEvent) {
        if (event.dataTransfer === null) {
            console.error('dom -> drop -> dataTransfer null');
        } else {
            const files = getFiles(event.dataTransfer.items);

            if (files.length) {
                sendFiles(files, send, 'callback_drop -> promise.all -> ');
            } else {
                console.error('No files to send');
            }
        }
    } else {
        console.warn('event drop ignore', event);
    }
};

/// A key pressed or let go. A truthy reply means the key was handled: the browser doesn't do what
/// it would, and the event goes no further.
const keyboard: Handler = (event, send) => {
    if (event instanceof KeyboardEvent) {
        // Payload order MUST match the Rust decoder `get_keyboard_event`.
        const result = send([
            event.key,
            event.code,
            event.altKey,
            event.ctrlKey,
            event.shiftKey,
            event.metaKey,
            event.repeat,
            // Safari ends a composition before the key confirming it, which it gives as 229
            // eslint-disable-next-line @typescript-eslint/no-deprecated -- in Safari nothing else tells it
            event.isComposing || event.keyCode === 229,
        ]);

        if (result === true) {
            event.preventDefault();
            event.stopPropagation();
        }

        return;
    }

    console.warn('keyboard ignore', event);
};

/// The events of a `<video>` or an `<audio>` behind one `on_media`. The list MUST match
/// `MediaEventKind::ALL` in `media_event.rs`.
const MEDIA_EVENTS = [
    'loadedmetadata', 'durationchange', 'timeupdate', 'progress', 'play', 'playing', 'pause',
    'waiting', 'seeked', 'ended', 'volumechange', 'error',
];

/// Up to where the media is in the browser from the current position on.
const bufferedAhead = (media: HTMLMediaElement): number => {
    const { buffered, currentTime } = media;

    for (let i = 0; i < buffered.length; i++) {
        if (buffered.start(i) <= currentTime && currentTime <= buffered.end(i)) {
            return buffered.end(i);
        }
    }

    return currentTime;
};

/// What happened to a `<video>` or an `<audio>`, with its whole state after - the length is
/// `null` while unknown (`NaN`) and for a stream with no end (`Infinity`).
const media = (element: HTMLMediaElement, type: string, send: Send) => {
    // Payload order MUST match the Rust decoder `MediaEvent::from_driver`.
    send([
        type,
        element.currentTime,
        Number.isFinite(element.duration) ? element.duration : null,
        element.paused,
        element.ended,
        element.muted,
        element.volume,
        bufferedAhead(element),
    ]);
};

/// A message from the page in a frame, or from the page holding this one in a frame: where it
/// came from and what it said, as far as JSON can hold it - a `Date` becomes text, bytes
/// (a `Uint8Array`) a list of numbers as a `Vec<u8>` reads them. One that JSON has no room for
/// (`undefined`, or with a `BigInt` or a cycle anywhere in it) is `null` as a whole. Which window
/// sent it, `CallbackManager.messagesFrom` checks.
const message = (event: MessageEvent, send: Send) => {
    let data: JsJsonType;

    try {
        // eslint-disable-next-line @typescript-eslint/no-unnecessary-condition -- `JSON.stringify` gives `undefined` for `undefined` or a function, whatever its type says
        data = parseJson(stringifyJson(event.data) ?? 'null');
    } catch {
        data = null;
    }

    // Payload order MUST match the Rust decoder `MessageEvent::from_driver`.
    send([event.origin, data]);
};

/// Messages that came to the window before the app was there to hear them. The wasm starts
/// after the page's `load`, which waits for the frames, so on a page rendered on the server
/// a frame has often said what it had to - f. ex. a widget how tall it wants to be - before its
/// `on_message` was added. And the page holding this one in a frame may hand over what it has -
/// f. ex. an access token - as soon as the frame has loaded, before `hook_parent_message` was
/// added. They wait here until the first batch is in place, see
/// `CallbackManager.deliverEarlyMessages`. `null` when none are kept.
let earlyMessages: Array<MessageEvent> | null = null;

export const keepEarlyMessage = (event: MessageEvent) => {
    earlyMessages?.push(event);
};

/// The ones the bootstrap heard, and how it stops hearing. This code comes with the wasm, after
/// the page's `load` too, so the bootstrap hears them from the start, see `boot.ts`.
export interface EarlyMessages {
    messages: Array<MessageEvent>,
    stop: () => void,
}

/// Takes them over from the bootstrap and hears the ones still to come. In one go, so that none
/// is missed or kept twice.
export const hearEarlyMessages = (heard: EarlyMessages) => {
    heard.stop();
    earlyMessages = heard.messages;
    window.addEventListener('message', keepEarlyMessage);
};

/// The event names are wire strings from Rust (`dom/dom_element.rs`), so each is spelled out
/// exactly once here. `change_file` and `change_checked` are vertigo-internal names, remapped to
/// real DOM events where the listener is attached. `intersect`, `resize`, `media`, `message` and
/// `hook_parent_message` aren't one DOM event of the element, and the hooks listen on the page
/// (`HOOKS`), so `CallbackManager.add` takes them on its own.
const HANDLERS: Record<string, Handler> = {
    click,
    submit: notifyPreventDefault,
    input: readValue(false),
    change: readValue(true),
    blur: notify,
    focus: notify,
    focusin: notify,
    focusout: notify,
    mousedown: notifyPreventIfTrue,
    mouseup: notifyPreventIfTrue,
    mouseenter: notify,
    mouseleave: notify,
    keydown: keyboard,
    keyup: keyboard,
    drop,
    load: notifyPreventDefault,
    change_file: changeFile,
    change_checked: changeChecked,
    wheel,
    scroll,
    pointerdown: pointer,
    pointermove: pointer,
    pointerup: pointer,
    pointercancel: pointer,
};

/// A pointer pressed anywhere but on `element` and what is in it, wherever that lies.
const outside = (element: Element): Handler => (event, send) => {
    const target = event.target;
    if (typeof Node !== 'undefined' && target instanceof Node && element.contains(target)) {
        return;
    }
    pointerOf(element)(event, send);
};

/// The window got the focus or lost it: its own `focus` and `blur`, not those of the elements in
/// it, which don't bubble up to it.
const windowFocus: Handler = (event, send) => {
    if (event.target === window) {
        send(event.type === 'focus');
    }
};

/// The page shown or hidden.
const visibility: Handler = (_event, send) => {
    send(document.visibilityState === 'visible');
};

/// What scrolls the page: `<html>`, or `<body>` of a page in quirks mode.
const pageScroller = (): Element => document.scrollingElement ?? document.documentElement;

/// The page scrolled: where it is scrolled to, how big it is and how much of it the window shows.
const pageScroll: Handler = (_event, send) => {
    scrollOf(pageScroller(), send);
};

/// Whether the element holds what the document gives one element at a time - the locked pointer,
/// the whole screen - told when that changes for it.
const holding = (holder: () => Element | null) => (element: Element): Handler => {
    let holds = holder() === element;
    return (_event, send) => {
        if ((holder() === element) !== holds) {
            holds = !holds;
            send(holds);
        }
    };
};

/// A hook: the DOM events it listens to, on the document or on the window, wherever on the page
/// they happen, and its handler for the element with the hook - a pointer goes relative to that
/// element.
type Hook = {
    target: 'document' | 'window',
    events: Array<string>,
    handlerOf: (element: Element) => Handler,
};

const onDocument = (event: string, handlerOf: (element: Element) => Handler): Hook =>
    ({ target: 'document', events: [event], handlerOf });

/// The hooks, by their wire names.
const HOOKS: Record<string, Hook> = {
    hook_keydown: onDocument('keydown', () => keyboard),
    hook_keyup: onDocument('keyup', () => keyboard),
    hook_pointermove: onDocument('pointermove', pointerOf),
    hook_pointerup: onDocument('pointerup', pointerOf),
    hook_pointercancel: onDocument('pointercancel', pointerOf),
    hook_pointerdown_outside: onDocument('pointerdown', outside),
    hook_window_focus: { target: 'window', events: ['focus', 'blur'], handlerOf: () => windowFocus },
    hook_visibility: onDocument('visibilitychange', () => visibility),
    hook_scroll: onDocument('scroll', () => pageScroll),
    hook_pointerlock: onDocument('pointerlockchange', holding(() => document.pointerLockElement)),
    hook_fullscreen: onDocument('fullscreenchange', holding(() => document.fullscreenElement)),
};

const hookTarget = (hook: Hook): EventTarget => hook.target === 'window' ? window : document;

/// The DOM event behind a wire name: `change_file` and `change_checked` are the `change` event
/// with a payload of their own.
const domEventName = (event_name: string): string =>
    event_name === 'change_file' || event_name === 'change_checked' ? 'change' : event_name;

export class CallbackManager {
    private readonly getWasm: () => ModuleControllerType<ExportType>;
    private callbacks: Map<CallbackId, (data: Event) => void>;
    // IntersectionObserver and ResizeObserver do not use addEventListener, so their observers
    // are tracked separately (keyed by callback_id) for disconnect on remove.
    private observers: Map<CallbackId, IntersectionObserver | ResizeObserver>;
    // The listeners of `on_message` and `hook_parent_message`, in the order they were added, for
    // `deliverEarlyMessages`.
    private readonly messageListeners: Set<(event: Event) => void>;

    public constructor(getWasm: () => ModuleControllerType<ExportType>) {
        this.getWasm = getWasm;
        this.callbacks = new Map();
        this.observers = new Map();
        this.messageListeners = new Set();
    }

    public add(nodes: MapNodes, id: number, event_name: string, callback_id: CallbackId) {
        if (event_name === 'intersect') {
            this.intersectAdd(nodes, id, callback_id);
            return;
        }

        if (event_name === 'resize') {
            this.resizeAdd(nodes, id, callback_id);
            return;
        }

        const send: Send = (value) => this.wasmCallback(callback_id, value);

        const callback = (event: Event) => {
            // Looked up per fire rather than once at registration, which keeps the previous
            // behaviour for an unsupported name: the listener is still attached and the
            // complaint is logged each time the event arrives.
            const handler = HANDLERS[event_name];

            if (handler === undefined) {
                console.error(`No support for the event ${event_name}`);
                return;
            }

            handler(event, send);
        };

        if (this.callbacks.has(callback_id)) {
            console.error(`There was already a callback added with the callback_id=${callback_id}`);
            return;
        }

        if (event_name === 'media') {
            const element = nodes.get('callback_add', id);

            // `dom!` doesn't let it through, but `DomElement::on_media` and an `AttrGroup` don't
            // know the element's name.
            if (!(element instanceof HTMLMediaElement)) {
                throw Error(`on_media: expected id=${id} as HTMLMediaElement`);
            }

            const listener = (event: Event) => media(element, event.type, send);
            this.callbacks.set(callback_id, listener);
            MEDIA_EVENTS.forEach((name) => element.addEventListener(name, listener, false));

            // On a page rendered on the server the media loads before the wasm starts, so what
            // it said by then comes after the batch, which wasm is still in the middle of sending.
            // 1 is `HAVE_METADATA`.
            if (element.error !== null) {
                queueMicrotask(() => media(element, 'error', send));
            } else if (element.readyState >= 1) {
                queueMicrotask(() => media(element, 'loadedmetadata', send));
            }
            return;
        }

        if (event_name === 'message') {
            // A message comes to the window, from any frame or window that has a reference to
            // it - only the ones from the page in this frame go on.
            const frame = nodes.get('callback_add', id);

            // Nothing else has a page of its own to hear from. `dom!` doesn't let it through, but
            // `DomElement::on_message` and an `AttrGroup` don't know the element's name.
            if (!(frame instanceof HTMLIFrameElement)) {
                throw Error(`on_message: expected id=${id} as HTMLIFrameElement`);
            }

            this.messagesFrom(callback_id, () => frame.contentWindow, send);
            return;
        }

        if (event_name === 'hook_parent_message') {
            // Only the ones from the page holding this one in a frame go on. A page that isn't in
            // a frame is its own parent, and what it sends itself isn't from a parent.
            this.messagesFrom(callback_id, () => window.parent === window ? null : window.parent, send);
            return;
        }

        const hook = HOOKS[event_name];

        if (hook !== undefined) {
            const handler = hook.handlerOf(nodes.getNode('callback_add', id));
            const listener = (event: Event) => { handler(event, send); };
            this.callbacks.set(callback_id, listener);
            const target = hookTarget(hook);
            hook.events.forEach((name) => target.addEventListener(name, listener, false));

            // The page may be scrolled when the hook starts - back where it was after a reload,
            // or by the visitor before the app started - and no scroll will tell of it. That goes
            // after the batch, which wasm is still in the middle of sending, unless the hook is
            // gone by then.
            if (event_name === 'hook_scroll') {
                queueMicrotask(() => {
                    const page = pageScroller();
                    if (this.callbacks.get(callback_id) === listener && (page.scrollTop !== 0 || page.scrollLeft !== 0)) {
                        scrollOf(page, send);
                    }
                });
            }
            return;
        }

        this.callbacks.set(callback_id, callback);

        const node = nodes.get('callback_add', id);
        // A wheel listener isn't passive, so that `WheelEvent::prevent_default` can keep the
        // page from scrolling: browsers make one on `<body>` passive unless told.
        node.addEventListener(domEventName(event_name), callback, event_name === 'wheel' ? { passive: false } : false);

        // An element hydration adopted keeps where it was scrolled to before the wasm started
        // - by the visitor, or by the caret in a `<textarea>` - and no scroll will tell of it.
        // That goes after the batch, which wasm is still in the middle of sending. Only the
        // first batch adopts, and a new element is at the start, so later ones don't look -
        // a read of the scroll lays the page out.
        if (event_name === 'scroll' && nodes.hasInitNodes()) {
            queueMicrotask(() => {
                if (node instanceof Element && (node.scrollTop !== 0 || node.scrollLeft !== 0)) {
                    scrollOf(node, send);
                }
            });
        }
    }

    public remove(nodes: MapNodes, id: number, event_name: string, callback_id: CallbackId) {
        if (event_name === 'intersect' || event_name === 'resize') {
            this.observerRemove(callback_id);
            return;
        }

        const callback = this.callbacks.get(callback_id);
        this.callbacks.delete(callback_id);

        if (callback === undefined) {
            console.error(`The callback is missing with the id=${callback_id}`);
            return;
        }

        const hook = HOOKS[event_name];

        if (event_name === 'media') {
            const element = nodes.get('callback_remove', id);
            MEDIA_EVENTS.forEach((name) => element.removeEventListener(name, callback));
        } else if (event_name === 'message' || event_name === 'hook_parent_message') {
            window.removeEventListener('message', callback);
            this.messageListeners.delete(callback);
        } else if (hook !== undefined) {
            const target = hookTarget(hook);
            hook.events.forEach((name) => target.removeEventListener(name, callback));
        } else {
            const node = nodes.get('callback_remove', id);
            node.removeEventListener(domEventName(event_name), callback);
        }
    }

    /// A message comes to the window, from any frame or window that has a reference to it - only
    /// the ones `sender` sent go on, `sender` being read when one comes.
    private messagesFrom(callback_id: CallbackId, sender: () => unknown, send: Send) {
        const fromSender = (event: Event) => {
            if (event instanceof MessageEvent && event.source !== null && event.source === sender()) {
                message(event, send);
            }
        };

        this.callbacks.set(callback_id, fromSender);
        this.messageListeners.add(fromSender);
        window.addEventListener('message', fromSender, false);
    }

    /// The first batch is in place: the frames of the page have their `on_message` already, and
    /// the app its `hook_parent_message`. So what came before goes to them, and no more is kept.
    ///
    /// The messages go the way the browser gives new ones: in the order they came, each to every
    /// listener there is when its turn comes. The handler of one may change what the page shows,
    /// f. ex. once it has the token, and then the rest goes to the listeners of the new elements.
    ///
    /// They go once wasm, which is in the middle of the mount, is done with it, so the elements
    /// of its later batches hear them too. Each goes on its own: a handler that fails doesn't
    /// take the rest with it.
    public deliverEarlyMessages() {
        if (earlyMessages === null) {
            return;
        }

        window.removeEventListener('message', keepEarlyMessage);
        const early = earlyMessages;
        earlyMessages = null;

        const listeners = this.messageListeners;
        early.forEach((event) => queueMicrotask(() => {
            [...listeners].forEach((listener) => {
                if (listeners.has(listener)) {
                    listener(event);
                }
            });
        }));
    }

    private wasmCallback(callback_id: CallbackId, value: JsJsonType): JsJsonType {
        return this.getWasm().wasmCommand({
            CallbackCall: {
                callback_id,
                value: value
            }
        });
    }

    private intersectAdd(nodes: MapNodes, id: number, callback_id: CallbackId) {
        if (this.observers.has(callback_id)) {
            console.error(`There was already an intersect observer added with the callback_id=${callback_id}`);
            return;
        }

        const node = nodes.getNode('callback_add', id);

        const observer = new IntersectionObserver((entries) => {
            for (const entry of entries) {
                // Payload order MUST match the Rust decoder get_intersection_event.
                this.wasmCallback(callback_id, [
                    entry.isIntersecting,
                    entry.intersectionRatio,
                    entry.boundingClientRect.top,
                    entry.boundingClientRect.bottom,
                    entry.boundingClientRect.height,
                ]);
            }
        });

        observer.observe(node);
        this.observers.set(callback_id, observer);
    }

    /// The size of the element as drawn, as a `PointerEvent` gives it: once it's observed, which
    /// the browser tells right after the batch, and after each change.
    private resizeAdd(nodes: MapNodes, id: number, callback_id: CallbackId) {
        if (this.observers.has(callback_id)) {
            console.error(`There was already a resize observer added with the callback_id=${callback_id}`);
            return;
        }

        const node = nodes.getNode('callback_add', id);

        const observer = new ResizeObserver(() => {
            const rect = node.getBoundingClientRect();
            // Payload order MUST match the Rust decoder `ResizeEvent::from_driver`.
            this.wasmCallback(callback_id, [rect.width, rect.height]);
        });

        observer.observe(node, { box: 'border-box' });
        this.observers.set(callback_id, observer);
    }

    private observerRemove(callback_id: CallbackId) {
        const observer = this.observers.get(callback_id);
        this.observers.delete(callback_id);

        if (observer === undefined) {
            console.error(`The observer is missing with the id=${callback_id}`);
            return;
        }

        observer.disconnect();
    }
}
