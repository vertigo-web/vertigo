// The click, wheel and pointer handlers: what a `ClickEvent`, `WheelEvent` or `PointerEvent`
// reply does to the browser's own handling of the event, and what the handlers tell wasm. And
// `scroll`, which tells wasm where an element is scrolled to, `hook_scroll`, which tells it
// where the page is scrolled to, `resize`, which tells it how big
// an element is, `change_checked`, which tells it whether a box is checked, `change_file`, which
// sends it the files picked into an input, `media`, which tells it what a video or an audio
// does, `message`, which passes on the messages from the page in a frame, and
// `hook_parent_message`, which passes on the ones from the page holding this one in a frame.

import { CallbackManager, click, hearEarlyMessages, keepEarlyMessage, pointer, scroll, wheel } from "./callbackManager";
import { MapNodes } from "./map_nodes";

const assert = (condition: boolean, message: string) => {
    if (condition) {
        console.log(`PASS: ${message}`);
    } else {
        console.error(`FAIL: ${message}`);
        throw new Error(`Assertion failed: ${message}`);
    }
};

// --- MOCKS ---
class MockEvent {
    defaultPrevented = false;
    propagationStopped = false;
    preventDefault() { this.defaultPrevented = true; }
    stopPropagation() { this.propagationStopped = true; }
}

/// The element with the listener: its top left corner is at (100, 200) and it is 300 x 150.
class MockElement {
    getBoundingClientRect() { return { left: 100, top: 200, width: 300, height: 150 }; }
    setPointerCapture(_pointerId: number) {}
    hasPointerCapture(_pointerId: number) { return false; }
    releasePointerCapture(_pointerId: number) {}
}

/// A click of the mouse with Ctrl held, over (130, 240) of the viewport.
class MockClickEvent extends MockEvent {
    altKey = false;
    ctrlKey = true;
    shiftKey = false;
    metaKey = false;
    clientX = 130;
    clientY = 240;
    detail = 1;
    currentTarget = new MockElement();
}

// What the handlers check the events and their targets against.
(globalThis as any).MouseEvent = MockClickEvent;
(globalThis as any).Element = MockElement;

/// A click whose `on_click` in wasm replied with `reply` - what `ClickEvent` is serialized to.
function clickReplying(reply: unknown): MockClickEvent {
    const event = new MockClickEvent();
    click(event as unknown as Event, () => reply as any);
    return event;
}

// --- TESTS ---

function testDefaultActionIsLeftToTheBrowser() {
    console.log("\n--- Test click 1: the default action happens ---");
    const event = clickReplying({ stop_propagation: false, prevent_default: false });
    assert(!event.defaultPrevented, "a link opens, a form is submitted, a checkbox toggles");
    assert(!event.propagationStopped, "and the click reaches the parents");
}

function testPreventDefault() {
    console.log("\n--- Test click 2: ClickEvent::prevent_default ---");
    const event = clickReplying({ stop_propagation: false, prevent_default: true });
    assert(event.defaultPrevented, "prevents the default action");
    assert(!event.propagationStopped, "without stopping propagation");
}

function testStopPropagation() {
    console.log("\n--- Test click 3: ClickEvent::stop_propagation ---");
    const event = clickReplying({ stop_propagation: true, prevent_default: false });
    assert(event.propagationStopped, "stops propagation");
    assert(!event.defaultPrevented, "without preventing the default action");
}

function testClickPayload() {
    console.log("\n--- Test click 0: what wasm gets ---");
    let sent: unknown;
    click(new MockClickEvent() as unknown as Event, (value) => {
        sent = value;
        return null;
    });
    assert(
        JSON.stringify(sent) === JSON.stringify([false, true, false, false, [30, 40, 300, 150]]),
        `the modifier keys, the pointer from the element's corner and its size: ${JSON.stringify(sent)}`,
    );

    // From the keyboard, or from a script: no clicks counted, and no pointer, whatever the
    // coordinates say.
    const keyboard = Object.assign(new MockClickEvent(), { detail: 0, clientX: 0, clientY: 0 });
    click(keyboard as unknown as Event, (value) => {
        sent = value;
        return null;
    });
    assert(
        JSON.stringify(sent) === JSON.stringify([false, true, false, false, null]),
        `a click without a pointer: ${JSON.stringify(sent)}`,
    );
}

function testReplyWithoutFlags() {
    console.log("\n--- Test click 4: a reply that isn't the flags ---");
    for (const reply of [undefined, null, [true, true], 'prevent_default']) {
        const event = clickReplying(reply);
        assert(
            !event.defaultPrevented && !event.propagationStopped,
            // eslint-disable-next-line @typescript-eslint/no-unnecessary-condition -- `JSON.stringify(undefined)` is `undefined`, whatever its type says
            `${JSON.stringify(reply) ?? 'undefined'} changes nothing`,
        );
    }
}

/// A wheel turned 120 px down, with Ctrl held, over (130, 240) of the viewport, on an element
/// whose top left corner is at (100, 200) and which is 300 x 150.
class MockWheelEvent extends MockEvent {
    deltaX = -2.5;
    deltaY = 120;
    deltaZ = 0;
    deltaMode = 0;
    clientX = 130;
    clientY = 240;
    altKey = false;
    ctrlKey = true;
    shiftKey = false;
    metaKey = false;
    currentTarget = new MockElement();
}

(globalThis as any).WheelEvent = MockWheelEvent;

/// A wheel whose `on_wheel` in wasm replied with `reply`, and what wasm got.
function wheelReplying(reply: unknown): { event: MockWheelEvent, sent: unknown } {
    const event = new MockWheelEvent();
    let sent: unknown;
    wheel(event as unknown as Event, (value) => {
        sent = value;
        return reply as any;
    });
    return { event, sent };
}

function testWheelPayload() {
    console.log("\n--- Test wheel 1: what wasm gets ---");
    const { sent } = wheelReplying(null);
    assert(
        JSON.stringify(sent) === JSON.stringify([-2.5, 120, 0, 0, 30, 40, 300, 150, false, true, false, false]),
        `deltas, mode, pointer from the element's corner, its size, modifiers: ${JSON.stringify(sent)}`,
    );
}

function testWheelScrollsByDefault() {
    console.log("\n--- Test wheel 2: the page scrolls ---");
    const { event } = wheelReplying({ stop_propagation: false, prevent_default: false });
    assert(!event.defaultPrevented, "the page scrolls");
    assert(!event.propagationStopped, "and the parents get the wheel");
}

function testWheelPreventDefault() {
    console.log("\n--- Test wheel 3: WheelEvent::prevent_default ---");
    const { event } = wheelReplying({ stop_propagation: false, prevent_default: true });
    assert(event.defaultPrevented, "the page doesn't scroll");
    assert(!event.propagationStopped, "and the parents still get the wheel");
}

function testWheelStopPropagation() {
    console.log("\n--- Test wheel 4: WheelEvent::stop_propagation ---");
    const { event } = wheelReplying({ stop_propagation: true, prevent_default: false });
    assert(event.propagationStopped, "the parents don't get the wheel");
    assert(!event.defaultPrevented, "and the page scrolls");
}

/// A node that keeps how its listeners were added.
class MockNode {
    added: Array<[string, unknown]> = [];
    listeners: Array<(event: Event) => void> = [];
    removed: string[] = [];
    addEventListener(name: string, listener: (event: Event) => void, options: unknown) {
        this.added.push([name, options]);
        this.listeners.push(listener);
    }
    removeEventListener(name: string, _listener: unknown) {
        this.removed.push(name);
    }
}

function testWheelListenerIsNotPassive() {
    console.log("\n--- Test wheel 5: the listener ---");
    const node = new MockNode();
    const nodes = { get: () => node } as unknown as MapNodes;
    const manager = new CallbackManager(() => ({}) as any);

    manager.add(nodes, 1, 'wheel', 10);
    manager.add(nodes, 1, 'click', 11);

    assert(
        JSON.stringify(node.added[0]) === JSON.stringify(['wheel', { passive: false }]),
        "a wheel listener isn't passive, so prevent_default works even on <body>",
    );
    assert(JSON.stringify(node.added[1]) === JSON.stringify(['click', false]), "the others are added as before");
}

/// A finger touching (130, 240) of the viewport, with Shift held, moved 4 px right and 3 px up
/// since its last event, on an element whose top left corner is at (100, 200) and which is
/// 300 x 150. The element keeps what it was asked to
/// capture. The finger touched a child of it, which the browser made capture the finger, and
/// which keeps what it was asked to release.
class MockPointerEvent extends MockEvent {
    pointerId = 7;
    pointerType = 'touch';
    isPrimary = true;
    button = 0;
    buttons = 1;
    clientX = 130;
    clientY = 240;
    altKey = false;
    ctrlKey = false;
    shiftKey = true;
    metaKey = false;
    movementX = 4;
    movementY = -3;
    captured: Array<number> = [];
    currentTarget = Object.assign(new MockElement(), {
        setPointerCapture: (pointerId: number) => { this.captured.push(pointerId); },
    });
    released: Array<number> = [];
    target = Object.assign(new MockElement(), {
        hasPointerCapture: (pointerId: number): boolean => pointerId === 7,
        releasePointerCapture: (pointerId: number) => { this.released.push(pointerId); },
    });
}

(globalThis as any).PointerEvent = MockPointerEvent;

/// A pointer event whose listener in wasm replied with `reply`, and what wasm got.
function pointerReplying(reply: unknown): { event: MockPointerEvent, sent: unknown } {
    const event = new MockPointerEvent();
    let sent: unknown;
    pointer(event as unknown as Event, (value) => {
        sent = value;
        return reply as any;
    });
    return { event, sent };
}

function testPointerPayload() {
    console.log("\n--- Test pointer 1: what wasm gets ---");
    const { sent } = pointerReplying(null);
    assert(
        JSON.stringify(sent) === JSON.stringify([7, 'touch', true, 0, 1, 30, 40, 300, 150, false, false, true, false, 4, -3]),
        `id, type, primary, buttons, pointer from the element's corner, its size, modifiers, movement: ${JSON.stringify(sent)}`,
    );
}

function testPointerByDefault() {
    console.log("\n--- Test pointer 2: nothing asked ---");
    const { event } = pointerReplying({ stop_propagation: false, prevent_default: false, capture_pointer: false, release_pointer: false });
    assert(!event.defaultPrevented && !event.propagationStopped, "the browser goes on as usual");
    assert(event.captured.length === 0 && event.released.length === 0, "and captures nothing, or releases");
}

function testPointerCapture() {
    console.log("\n--- Test pointer 3: PointerEvent::capture_pointer ---");
    const { event } = pointerReplying({ stop_propagation: false, prevent_default: false, capture_pointer: true, release_pointer: false });
    assert(JSON.stringify(event.captured) === JSON.stringify([7]), "the element with the listener captures the pointer");
    assert(!event.defaultPrevented && !event.propagationStopped, "and that's all");
}

function testPointerCaptureOfAPointerThatIsUp() {
    console.log("\n--- Test pointer 3b: capture_pointer of a pointer that's up ---");
    const event = new MockPointerEvent();
    event.currentTarget.setPointerCapture = () => { throw new Error('NotFoundError'); };
    let threw = false;
    try {
        pointer(event as unknown as Event, () => ({ stop_propagation: true, prevent_default: false, capture_pointer: true, release_pointer: false }));
    } catch {
        threw = true;
    }
    assert(!threw, "the browser's error goes to the console, not out of the listener");
    assert(event.propagationStopped, "and the other flags still apply");
}

function testPointerRelease() {
    console.log("\n--- Test pointer 3c: PointerEvent::release_pointer ---");
    const { event } = pointerReplying({ stop_propagation: false, prevent_default: false, capture_pointer: false, release_pointer: true });
    assert(JSON.stringify(event.released) === JSON.stringify([7]), "the element holding the pointer lets it go");
    assert(event.captured.length === 0, "and the element with the listener doesn't take it");
    assert(!event.defaultPrevented && !event.propagationStopped, "and that's all");
}

function testPointerReleaseOfAPointerNotCaptured() {
    console.log("\n--- Test pointer 3d: release_pointer of a pointer nobody captured ---");
    const event = new MockPointerEvent();
    event.target.hasPointerCapture = () => false;
    event.target.releasePointerCapture = () => { throw new Error('NotFoundError'); };
    let threw = false;
    try {
        pointer(event as unknown as Event, () => ({ stop_propagation: true, prevent_default: false, capture_pointer: false, release_pointer: true }));
    } catch {
        threw = true;
    }
    assert(!threw, "nothing to let go of, and no error");
    assert(event.propagationStopped, "and the other flags still apply");
}

function testPointerFlags() {
    console.log("\n--- Test pointer 4: prevent_default and stop_propagation ---");
    const { event } = pointerReplying({ stop_propagation: true, prevent_default: true, capture_pointer: false, release_pointer: false });
    assert(event.defaultPrevented && event.propagationStopped, "both, as for a click");
    assert(event.captured.length === 0, "without capturing");
}

function testPointerListeners() {
    console.log("\n--- Test pointer 5: the listeners ---");
    const node = new MockNode();
    const nodes = { get: () => node } as unknown as MapNodes;
    const manager = new CallbackManager(() => ({}) as any);
    const names = ['pointerdown', 'pointermove', 'pointerup', 'pointercancel'];

    names.forEach((name, index) => manager.add(nodes, 1, name, 20 + index));

    assert(
        JSON.stringify(node.added) === JSON.stringify(names.map((name) => [name, false])),
        "each goes on the DOM event of its name",
    );
}

function testFocusListeners() {
    console.log("\n--- Test focus: the listeners ---");
    const node = new MockNode();
    const nodes = { get: () => node } as unknown as MapNodes;
    const manager = new CallbackManager(() => ({}) as any);
    const names = ['focus', 'blur', 'focusin', 'focusout'];

    names.forEach((name, index) => manager.add(nodes, 1, name, 40 + index));

    assert(
        JSON.stringify(node.added) === JSON.stringify(names.map((name) => [name, false])),
        "each goes on the DOM event of its name",
    );
}

/// The hooks listen on the document, for an element whose top left corner is at (10, 20) and
/// which is 50 x 60. The finger of `MockPointerEvent` touches (130, 240) of the viewport,
/// somewhere else on the page.
function testPointerHooks() {
    console.log("\n--- Test pointer 6: the hooks ---");
    const doc = new MockNode();
    (globalThis as any).document = doc;
    const captured: Array<number> = [];
    const element = Object.assign(new MockElement(), {
        getBoundingClientRect: () => ({ left: 10, top: 20, width: 50, height: 60 }),
        setPointerCapture: (pointerId: number) => { captured.push(pointerId); },
    });
    const nodes = { getNode: () => element } as unknown as MapNodes;
    const sent: unknown[] = [];
    const reply = { stop_propagation: false, prevent_default: false, capture_pointer: true, release_pointer: false };
    const wasm = { wasmCommand: (command: any) => { sent.push(command.CallbackCall.value); return reply; } };
    const manager = new CallbackManager(() => wasm as any);
    const hooks = ['hook_pointermove', 'hook_pointerup', 'hook_pointercancel'];

    hooks.forEach((name, index) => manager.add(nodes, 1, name, 30 + index));

    const names = ['pointermove', 'pointerup', 'pointercancel'];
    assert(
        JSON.stringify(doc.added) === JSON.stringify(names.map((name) => [name, false])),
        "each goes on the DOM event of its name, on the document",
    );

    doc.listeners[0]?.(new MockPointerEvent() as unknown as Event);
    assert(
        JSON.stringify(sent) === JSON.stringify([[7, 'touch', true, 0, 1, 120, 220, 50, 60, false, false, true, false, 4, -3]]),
        `the pointer goes from the corner of the element with the hook, with its size: ${JSON.stringify(sent)}`,
    );
    assert(JSON.stringify(captured) === JSON.stringify([7]), "which captures the pointer when asked");

    hooks.forEach((name, index) => manager.remove(nodes, 1, name, 30 + index));
    assert(JSON.stringify(doc.removed) === JSON.stringify(names), "and they come off the document");

    delete (globalThis as any).document;
}

console.log("\n--- Test: a press outside an element, anywhere else on the page ---");
{
    const doc = new MockNode();
    (globalThis as any).document = doc;
    // Every object a node, for the elements here
    (globalThis as any).Node = Object;
    const inner = {};
    const element = Object.assign(new MockElement(), {
        getBoundingClientRect: () => ({ left: 10, top: 20, width: 50, height: 60 }),
        contains: (node: unknown) => node === element || node === inner,
    });
    const nodes = { getNode: () => element } as unknown as MapNodes;
    const sent: unknown[] = [];
    const reply = { stop_propagation: false, prevent_default: false, capture_pointer: false, release_pointer: false };
    const wasm = { wasmCommand: (command: any) => { sent.push(command.CallbackCall.value); return reply; } };
    const manager = new CallbackManager(() => wasm as any);
    manager.add(nodes, 1, 'hook_pointerdown_outside', 40);
    assert(
        JSON.stringify(doc.added) === JSON.stringify([['pointerdown', false]]),
        "it listens to the presses on the document",
    );

    const press = (target: unknown) => Object.assign(new MockPointerEvent(), { target }) as unknown as Event;
    doc.listeners[0]?.(press(inner));
    doc.listeners[0]?.(press(element));
    assert(sent.length === 0, "not to those on the element or in it");
    doc.listeners[0]?.(press({}));
    assert(
        JSON.stringify(sent) === JSON.stringify([[7, 'touch', true, 0, 1, 120, 220, 50, 60, false, false, true, false, 4, -3]]),
        `but to those elsewhere, from the corner of the element: ${JSON.stringify(sent)}`,
    );

    manager.remove(nodes, 1, 'hook_pointerdown_outside', 40);
    assert(JSON.stringify(doc.removed) === JSON.stringify(['pointerdown']), "and it comes off the document");

    delete (globalThis as any).document;
    delete (globalThis as any).Node;
}

/// The key A held down with Shift, its press repeated.
class MockKeyboardEvent extends MockEvent {
    key = 'A';
    code = 'KeyA';
    altKey = false;
    ctrlKey = false;
    shiftKey = true;
    metaKey = false;
    repeat = true;
    isComposing = false;
    keyCode = 65;
}

(globalThis as any).KeyboardEvent = MockKeyboardEvent;

console.log("\n--- Test: the keys pressed and let go, on the element and on the document ---");
{
    const node = new MockNode();
    const doc = new MockNode();
    (globalThis as any).document = doc;
    const nodes = { get: () => node, getNode: () => node } as unknown as MapNodes;
    const sent: unknown[] = [];
    let reply = true;
    const wasm = { wasmCommand: (command: any) => { sent.push(command.CallbackCall.value); return reply; } };
    const manager = new CallbackManager(() => wasm as any);

    manager.add(nodes, 1, 'keydown', 50);
    manager.add(nodes, 1, 'keyup', 51);
    manager.add(nodes, 1, 'hook_keydown', 52);
    manager.add(nodes, 1, 'hook_keyup', 53);
    assert(
        JSON.stringify(node.added) === JSON.stringify([['keydown', false], ['keyup', false]]),
        "on_key_down and on_key_up listen on the element",
    );
    assert(
        JSON.stringify(doc.added) === JSON.stringify([['keydown', false], ['keyup', false]]),
        "the hooks on the document",
    );

    const handled = new MockKeyboardEvent();
    node.listeners[1]?.(handled as unknown as Event);
    assert(
        JSON.stringify(sent) === JSON.stringify([['A', 'KeyA', false, false, true, false, true, false]]),
        `wasm gets the key, its code, the modifiers, whether it repeats and whether an input method composes: ${JSON.stringify(sent)}`,
    );
    assert(handled.defaultPrevented && handled.propagationStopped, "a key handled goes no further");

    reply = false;
    const left = new MockKeyboardEvent();
    doc.listeners[1]?.(left as unknown as Event);
    assert(!left.defaultPrevented && !left.propagationStopped, "one not handled does what it would");

    sent.length = 0;
    const composing = Object.assign(new MockKeyboardEvent(), { key: 'Enter', isComposing: true });
    const confirming = Object.assign(new MockKeyboardEvent(), { key: 'Enter', keyCode: 229 });
    node.listeners[0]?.(composing as unknown as Event);
    node.listeners[0]?.(confirming as unknown as Event);
    assert(
        JSON.stringify(sent.map((value) => (value as unknown[])[7])) === JSON.stringify([true, true]),
        `a key of an input method, also the one confirming it after the composition ended, as Safari gives it: ${JSON.stringify(sent)}`,
    );

    manager.remove(nodes, 1, 'hook_keyup', 53);
    assert(JSON.stringify(doc.removed) === JSON.stringify(['keyup']), "and a hook comes off the document");

    delete (globalThis as any).document;
}

console.log("\n--- Test: the window's focus and the page's visibility ---");
{
    const win = new MockNode();
    const doc = Object.assign(new MockNode(), { visibilityState: 'visible' });
    (globalThis as any).window = win;
    (globalThis as any).document = doc;
    const element = new MockElement();
    const nodes = { getNode: () => element } as unknown as MapNodes;
    const sent: unknown[] = [];
    const wasm = { wasmCommand: (command: any) => { sent.push(command.CallbackCall.value); return null; } };
    const manager = new CallbackManager(() => wasm as any);

    manager.add(nodes, 1, 'hook_window_focus', 60);
    assert(
        JSON.stringify(win.added) === JSON.stringify([['focus', false], ['blur', false]]),
        "the focus listens to the window's focus and blur",
    );
    const ofWindow = (type: string, target: unknown) => ({ type, target }) as unknown as Event;
    win.listeners[1]?.(ofWindow('blur', win));
    win.listeners[0]?.(ofWindow('focus', element));
    win.listeners[0]?.(ofWindow('focus', win));
    assert(
        JSON.stringify(sent) === JSON.stringify([false, true]),
        `wasm is told the window lost the focus and got it, not of an element's focus: ${JSON.stringify(sent)}`,
    );
    manager.remove(nodes, 1, 'hook_window_focus', 60);
    assert(JSON.stringify(win.removed) === JSON.stringify(['focus', 'blur']), "and both come off the window");

    sent.length = 0;
    manager.add(nodes, 1, 'hook_visibility', 61);
    assert(
        JSON.stringify(doc.added) === JSON.stringify([['visibilitychange', false]]),
        "the visibility listens on the document",
    );
    doc.visibilityState = 'hidden';
    doc.listeners[0]?.({} as Event);
    doc.visibilityState = 'visible';
    doc.listeners[0]?.({} as Event);
    assert(JSON.stringify(sent) === JSON.stringify([false, true]), "wasm is told the page hid and showed again");
    manager.remove(nodes, 1, 'hook_visibility', 61);
    assert(JSON.stringify(doc.removed) === JSON.stringify(['visibilitychange']), "and it comes off the document");

    delete (globalThis as any).window;
    delete (globalThis as any).document;
}

console.log("\n--- Test: the pointer locked to an element and let go ---");
{
    const doc = Object.assign(new MockNode(), { pointerLockElement: null as MockElement | null });
    (globalThis as any).document = doc;
    const element = new MockElement();
    const nodes = { getNode: () => element } as unknown as MapNodes;
    const sent: unknown[] = [];
    const wasm = { wasmCommand: (command: any) => { sent.push(command.CallbackCall.value); return null; } };
    const manager = new CallbackManager(() => wasm as any);

    manager.add(nodes, 1, 'hook_pointerlock', 70);
    assert(
        JSON.stringify(doc.added) === JSON.stringify([['pointerlockchange', false]]),
        "it listens to the changes of the lock on the document",
    );
    const change = () => doc.listeners[0]?.({} as Event);
    doc.pointerLockElement = element;
    change();
    doc.pointerLockElement = new MockElement();
    change();
    doc.pointerLockElement = null;
    change();
    assert(
        JSON.stringify(sent) === JSON.stringify([true, false]),
        `wasm is told the element got the lock and lost it, once, not of the other element's: ${JSON.stringify(sent)}`,
    );
    manager.remove(nodes, 1, 'hook_pointerlock', 70);
    assert(JSON.stringify(doc.removed) === JSON.stringify(['pointerlockchange']), "and it comes off the document");

    delete (globalThis as any).document;
}

console.log("\n--- Test: an element on the whole screen and no longer ---");
{
    const doc = Object.assign(new MockNode(), { fullscreenElement: null as MockElement | null });
    (globalThis as any).document = doc;
    const element = new MockElement();
    const nodes = { getNode: () => element } as unknown as MapNodes;
    const sent: unknown[] = [];
    const wasm = { wasmCommand: (command: any) => { sent.push(command.CallbackCall.value); return null; } };
    const manager = new CallbackManager(() => wasm as any);

    manager.add(nodes, 1, 'hook_fullscreen', 80);
    assert(
        JSON.stringify(doc.added) === JSON.stringify([['fullscreenchange', false]]),
        "it listens to the changes of the whole screen on the document",
    );
    const change = () => doc.listeners[0]?.({} as Event);
    doc.fullscreenElement = element;
    change();
    change();
    doc.fullscreenElement = null;
    change();
    assert(JSON.stringify(sent) === JSON.stringify([true, false]), `wasm is told each change once: ${JSON.stringify(sent)}`);
    manager.remove(nodes, 1, 'hook_fullscreen', 80);
    assert(JSON.stringify(doc.removed) === JSON.stringify(['fullscreenchange']), "and it comes off the document");

    delete (globalThis as any).document;
}

/// An element whose content is scrolled 120.5 px down, on a zoomed page: 900 px tall, of which
/// 300 px show.
class MockScrollEvent extends MockEvent {
    currentTarget = Object.assign(new MockElement(), {
        scrollTop: 120.5,
        scrollLeft: 0,
        scrollWidth: 400,
        scrollHeight: 900,
        clientWidth: 385,
        clientHeight: 300,
    });
}

function testScrollPayload() {
    console.log("\n--- Test scroll 1: what wasm gets ---");
    const event = new MockScrollEvent();
    let sent: unknown;
    scroll(event as unknown as Event, (value) => {
        sent = value;
        return null;
    });
    assert(
        JSON.stringify(sent) === JSON.stringify([120.5, 0, 400, 900, 385, 300]),
        `where it's scrolled to, the size of the content and of its visible part: ${JSON.stringify(sent)}`,
    );
    assert(!event.defaultPrevented && !event.propagationStopped, "and the browser goes on as usual");
}

function testScrollListener() {
    console.log("\n--- Test scroll 2: the listener ---");
    const node = new MockNode();
    const nodes = { get: () => node, hasInitNodes: () => false } as unknown as MapNodes;
    const manager = new CallbackManager(() => ({}) as any);

    manager.add(nodes, 1, 'scroll', 30);
    manager.remove(nodes, 1, 'scroll', 30);

    assert(JSON.stringify(node.added) === JSON.stringify([['scroll', false]]), "goes on the scroll of the element");
    assert(JSON.stringify(node.removed) === JSON.stringify(['scroll']), "and comes off it");
}

/// An element of the page, `scrollTop` px down and `scrollLeft` px from the start of its lines.
const scrolledElement = (scrollTop: number, scrollLeft: number) => Object.assign(new MockElement(), {
    scrollTop,
    scrollLeft,
    scrollWidth: 400,
    scrollHeight: 900,
    clientWidth: 385,
    clientHeight: 300,
    addEventListener() {},
});

async function testScrollFromTheServer() {
    console.log("\n--- Test scroll 3: scrolled before the app was there ---");
    const sent: unknown[] = [];
    const wasm = {
        wasmCommand: (command: any) => sent.push([command.CallbackCall.callback_id, command.CallbackCall.value]),
    };
    const manager = new CallbackManager(() => wasm as any);
    const batch = (node: unknown, first: boolean) => ({ get: () => node, hasInitNodes: () => first }) as unknown as MapNodes;

    manager.add(batch(scrolledElement(120.5, 0), true), 1, 'scroll', 31);
    manager.add(batch(scrolledElement(0, -250), true), 2, 'scroll', 32);
    manager.add(batch(scrolledElement(0, 0), true), 3, 'scroll', 33);
    manager.add(batch(scrolledElement(50, 0), false), 4, 'scroll', 34);
    assert(sent.length === 0, "not in the middle of the batch");
    await Promise.resolve();
    assert(
        JSON.stringify(sent) === JSON.stringify([
            [31, [120.5, 0, 400, 900, 385, 300]],
            [32, [0, -250, 400, 900, 385, 300]],
        ]),
        `but right after the first one, where the scrolled ones are - and none of a later batch: ${JSON.stringify(sent)}`,
    );
}

async function testPageScroll() {
    console.log("\n--- Test scroll 4: hook_scroll, the scroll of the page ---");
    const doc = Object.assign(new MockNode(), { scrollingElement: scrolledElement(0, 0) });
    (globalThis as any).document = doc;
    const element = new MockElement();
    const nodes = { getNode: () => element } as unknown as MapNodes;
    const sent: unknown[] = [];
    const wasm = {
        wasmCommand: (command: any) => sent.push([command.CallbackCall.callback_id, command.CallbackCall.value]),
    };
    const manager = new CallbackManager(() => wasm as any);

    manager.add(nodes, 1, 'hook_scroll', 90);
    assert(
        JSON.stringify(doc.added) === JSON.stringify([['scroll', false]]),
        "it listens to the scroll of the page on the document",
    );
    await Promise.resolve();
    assert(sent.length === 0, "a page at the top has nothing to tell when the hook starts");

    doc.scrollingElement = scrolledElement(120.5, 0);
    doc.listeners[0]?.({} as Event);
    assert(
        JSON.stringify(sent) === JSON.stringify([[90, [120.5, 0, 400, 900, 385, 300]]]),
        `wasm is told where the page is scrolled to, how big it is and how much the window shows: ${JSON.stringify(sent)}`,
    );
    manager.remove(nodes, 1, 'hook_scroll', 90);
    assert(JSON.stringify(doc.removed) === JSON.stringify(['scroll']), "and it comes off the document");

    sent.length = 0;
    manager.add(nodes, 1, 'hook_scroll', 91);
    manager.add(nodes, 2, 'hook_scroll', 92);
    manager.remove(nodes, 2, 'hook_scroll', 92);
    assert(sent.length === 0, "a scrolled page is not told in the middle of the batch");
    await Promise.resolve();
    assert(
        JSON.stringify(sent) === JSON.stringify([[91, [120.5, 0, 400, 900, 385, 300]]]),
        `but right after it - and not to a hook gone by then: ${JSON.stringify(sent)}`,
    );
    manager.remove(nodes, 1, 'hook_scroll', 91);

    delete (globalThis as any).document;
}

/// The browser's `ResizeObserver`, which tells of the elements it observes when told to.
class MockResizeObserver {
    static all: MockResizeObserver[] = [];
    observed: Array<[unknown, unknown]> = [];
    disconnected = false;
    constructor(private readonly callback: () => void) {
        MockResizeObserver.all.push(this);
    }
    observe(target: unknown, options: unknown) { this.observed.push([target, options]); }
    disconnect() { this.disconnected = true; }
    tell() { this.callback(); }
}

function testResize() {
    console.log("\n--- Test resize: on_resize ---");
    (globalThis as any).ResizeObserver = MockResizeObserver;
    const node = new MockElement();
    const sent: unknown[] = [];
    const wasm = {
        wasmCommand: (command: any) => sent.push([command.CallbackCall.callback_id, command.CallbackCall.value]),
    };
    const manager = new CallbackManager(() => wasm as any);
    const nodes = { getNode: () => node } as unknown as MapNodes;

    manager.add(nodes, 1, 'resize', 40);
    const observer = MockResizeObserver.all[0];
    assert(observer !== undefined, "an observer watches the element");
    assert(
        JSON.stringify(observer?.observed) === JSON.stringify([[{}, { box: 'border-box' }]]),
        "with its border, as drawn",
    );
    observer?.tell();
    assert(
        JSON.stringify(sent) === JSON.stringify([[40, [300, 150]]]),
        `wasm gets the size of the box as drawn, as a pointer event does: ${JSON.stringify(sent)}`,
    );

    manager.remove(nodes, 1, 'resize', 40);
    assert(observer?.disconnected === true, "and it stops watching with the element gone");

    delete (globalThis as any).ResizeObserver;
}

function testChangeChecked() {
    console.log("\n--- Test change_checked: on_change_checked ---");
    // The browser's class - here it only has to be there for `instanceof`
    class MockInput {
        checked = true;
        value = 'on';
    }
    (globalThis as any).HTMLInputElement = MockInput;

    const node = new MockNode();
    const nodes = { get: () => node } as unknown as MapNodes;
    const sent: unknown[] = [];
    const wasm = { wasmCommand: (command: any) => sent.push(command.CallbackCall.value) };
    const manager = new CallbackManager(() => wasm as any);

    manager.add(nodes, 1, 'change_checked', 30);
    assert(
        JSON.stringify(node.added) === JSON.stringify([['change', false]]),
        "listens to the DOM change event",
    );

    const input = new MockInput();
    node.listeners[0]!({ target: input } as unknown as Event);
    input.checked = false;
    node.listeners[0]!({ target: input } as unknown as Event);
    assert(
        JSON.stringify(sent) === JSON.stringify([true, false]),
        "and tells wasm whether the box is checked, not its value",
    );

    manager.remove(nodes, 1, 'change_checked', 30);
    assert(JSON.stringify(node.removed) === JSON.stringify(['change']), "which it stops listening to");

    delete (globalThis as any).HTMLInputElement;
}

async function testChangeFile() {
    console.log("\n--- Test change_file: on_change_file ---");
    // The browser's class - here it only has to be there for `instanceof`
    class MockInput {
        value = 'C:\\fakepath\\tab.pdf';
        files = [{ name: 'tab.pdf', arrayBuffer: () => Promise.resolve(new Uint8Array([37, 80, 68, 70]).buffer) }];
    }
    (globalThis as any).HTMLInputElement = MockInput;

    const node = new MockNode();
    const nodes = { get: () => node } as unknown as MapNodes;
    const sent: unknown[] = [];
    const wasm = { wasmCommand: (command: any) => sent.push(command.CallbackCall.value) };
    const manager = new CallbackManager(() => wasm as any);

    manager.add(nodes, 1, 'change_file', 35);
    assert(
        JSON.stringify(node.added) === JSON.stringify([['change', false]]),
        "listens to the DOM change event",
    );

    const input = new MockInput();
    node.listeners[0]!({ target: input } as unknown as Event);
    // The files are read before they go
    await new Promise((resolve) => setTimeout(resolve, 0));
    assert(
        JSON.stringify(sent) === JSON.stringify([[[['tab.pdf', [37, 80, 68, 70]]]]]),
        `and sends wasm each file's name and bytes: ${JSON.stringify(sent)}`,
    );
    assert(input.value === 'C:\\fakepath\\tab.pdf', "leaving the input showing the file picked into it");

    delete (globalThis as any).HTMLInputElement;
}

/// The browser's classes - here they only have to be there for `instanceof`. Node has
/// a `MessageEvent` of its own, but it takes only a `MessagePort` for the source.
class MockFrame {
    contentWindow: object;
    constructor(contentWindow: object) {
        this.contentWindow = contentWindow;
    }
}

class MockMessageEvent {
    source: object | null;
    origin = 'https://example.com';
    data: unknown;
    constructor(source: object | null, data: unknown) {
        this.source = source;
        this.data = data;
    }
}

const nodeMessageEvent = globalThis.MessageEvent;

/// The window of the page, which keeps its listeners, and the classes of the browser.
function mockBrowser(): MockNode {
    const page = new MockNode();
    (globalThis as any).window = page;
    (globalThis as any).HTMLIFrameElement = MockFrame;
    (globalThis as any).MessageEvent = MockMessageEvent;
    return page;
}

function restoreNode() {
    delete (globalThis as any).window;
    delete (globalThis as any).HTMLIFrameElement;
    (globalThis as any).MessageEvent = nodeMessageEvent;
}

function testMessage() {
    console.log("\n--- Test message: on_message ---");
    // The window of the page and the one of the page in the frame
    const page = mockBrowser();
    const inFrame = {};

    const frame = new MockFrame(inFrame);
    const nodes = { get: () => frame } as unknown as MapNodes;
    const sent: unknown[] = [];
    const wasm = { wasmCommand: (command: any) => sent.push(command.CallbackCall.value) };
    const manager = new CallbackManager(() => wasm as any);

    manager.add(nodes, 1, 'message', 40);
    assert(
        JSON.stringify(page.added) === JSON.stringify([['message', false]]),
        "listens to the messages to the window",
    );

    const post = (source: object | null, data: unknown) =>
        page.listeners[0]!(new MockMessageEvent(source, data) as unknown as Event);
    post(inFrame, { height: 338, when: new Date(0) });
    post({}, 'from another frame');
    post(null, 'from a worker');
    post(inFrame, 10n);
    post(inFrame, { tile: new Uint8Array([0, 20, 255]) });
    assert(
        JSON.stringify(sent) === JSON.stringify([
            ['https://example.com', { height: 338, when: '1970-01-01T00:00:00.000Z' }],
            ['https://example.com', null],
            ['https://example.com', { tile: [0, 20, 255] }],
        ]),
        `only from the page in the frame, as JSON can hold it: ${JSON.stringify(sent)}`,
    );

    manager.remove(nodes, 1, 'message', 40);
    assert(JSON.stringify(page.removed) === JSON.stringify(['message']), "which it stops listening to");

    let threw = false;
    try {
        manager.add({ get: () => new MockNode() } as unknown as MapNodes, 2, 'message', 41);
    } catch {
        threw = true;
    }
    assert(threw && page.added.length === 1, "and on anything but a frame it throws, listening to nothing");

    restoreNode();
}

function testParentMessage() {
    console.log("\n--- Test message 3: hook_parent_message ---");
    // The window of the page, in a frame of another page
    const page = mockBrowser();
    const parent = {};
    (page as any).parent = parent;

    // A hook takes any element
    const nodes = { get: () => new MockNode(), getNode: () => new MockNode() } as unknown as MapNodes;
    const sent: unknown[] = [];
    const wasm = { wasmCommand: (command: any) => sent.push(command.CallbackCall.value) };
    const manager = new CallbackManager(() => wasm as any);

    manager.add(nodes, 1, 'hook_parent_message', 50);
    assert(
        JSON.stringify(page.added) === JSON.stringify([['message', false]]),
        "listens to the messages to the window",
    );

    const post = (source: object | null, data: unknown) =>
        page.listeners[0]!(new MockMessageEvent(source, data) as unknown as Event);
    post(parent, { token: 'abc', when: new Date(0) });
    post({}, 'from a frame of the page');
    post(page, 'from the page itself');
    post(null, 'from a worker');
    assert(
        JSON.stringify(sent) === JSON.stringify([
            ['https://example.com', { token: 'abc', when: '1970-01-01T00:00:00.000Z' }],
        ]),
        `only from the parent, as JSON can hold it: ${JSON.stringify(sent)}`,
    );

    manager.remove(nodes, 1, 'hook_parent_message', 50);
    assert(JSON.stringify(page.removed) === JSON.stringify(['message']), "which it stops listening to");

    // A page that isn't in a frame is its own parent
    (page as any).parent = page;
    manager.add(nodes, 2, 'hook_parent_message', 51);
    page.listeners[1]!(new MockMessageEvent(page, 'to itself') as unknown as Event);
    assert(sent.length === 1, "and a page that isn't in a frame hears nothing, not even itself");

    restoreNode();
}

async function testEarlyMessages() {
    console.log("\n--- Test message 2: before the app was there ---");
    const page = mockBrowser();
    const inFrame = {};
    // The page is in a frame too
    const parent = {};
    (page as any).parent = parent;

    // A frame of a page from the server spoke before this code came, which the bootstrap heard,
    // and so did the page holding this one, and another frame before the wasm started
    let stopped = 0;
    hearEarlyMessages({
        messages: [
            new MockMessageEvent(inFrame, 'early') as unknown as MessageEvent,
            new MockMessageEvent(parent, 'from the parent') as unknown as MessageEvent,
        ],
        stop: () => { stopped += 1; },
    });
    assert(
        stopped === 1 && page.added.length === 1 && page.listeners[0] === keepEarlyMessage,
        "what the bootstrap heard is taken over, and the window listened to from then on",
    );
    page.listeners[0]!(new MockMessageEvent({}, 'another frame') as unknown as Event);

    const frame = new MockFrame(inFrame);
    const nodes = { get: () => frame } as unknown as MapNodes;
    const sent: unknown[] = [];
    const wasm = {
        wasmCommand: ({ CallbackCall: { callback_id, value } }: any) => sent.push([callback_id, ...value]),
    };
    const manager = new CallbackManager(() => wasm as any);

    manager.add(nodes, 1, 'message', 41);
    manager.add(nodes, 3, 'hook_parent_message', 43);
    manager.deliverEarlyMessages();
    assert(sent.length === 0, "not while wasm is still sending what the page shows");
    await Promise.resolve();
    assert(
        JSON.stringify(sent) === JSON.stringify([
            [41, 'https://example.com', 'early'],
            [43, 'https://example.com', 'from the parent'],
        ]),
        `but right after: on_message gets what its frame said, and hook_parent_message what the parent did: ${JSON.stringify(sent)}`,
    );
    assert(JSON.stringify(page.removed) === JSON.stringify(['message']), "and then no more are kept");

    keepEarlyMessage(new MockMessageEvent(inFrame, 'late') as unknown as MessageEvent);
    manager.add(nodes, 2, 'message', 42);
    manager.deliverEarlyMessages();
    await Promise.resolve();
    assert(sent.length === 2, "so a frame added later gets only what comes after");

    restoreNode();
}

/// The app in a frame, with a frame of its own, spoken to before it was there by the page around
/// (`parent`) and by the page in its frame (`frame`). `got` is what came to its callbacks so far,
/// and `handle` what the app does with a message one of them got.
function appSpokenToEarly(
    messages: Array<['parent' | 'frame', string]>,
    handle: (message: string, callback_id: number) => void = () => undefined,
) {
    const page = mockBrowser();
    const windows = { parent: {}, frame: {} };
    (page as any).parent = windows.parent;

    hearEarlyMessages({
        messages: messages.map(([from, data]) => new MockMessageEvent(windows[from], data) as unknown as MessageEvent),
        stop: () => undefined,
    });

    const frame = new MockFrame(windows.frame);
    const nodes = { get: () => frame } as unknown as MapNodes;
    const got: string[] = [];
    const wasm = {
        wasmCommand: ({ CallbackCall: { callback_id, value: [, data] } }: any) => {
            got.push(`${data} -> ${callback_id}`);
            handle(data, callback_id);
        },
    };
    const manager = new CallbackManager(() => wasm as any);

    return {
        got,
        onMessage: (id: number) => manager.add(nodes, id, 'message', id),
        hook: (id: number) => manager.add(nodes, id, 'hook_parent_message', id),
        unhook: (id: number) => manager.remove(nodes, id, 'hook_parent_message', id),
        endOfBatch: () => manager.deliverEarlyMessages(),
    };
}

async function testEarlyMessagesAsLive() {
    console.log("\n--- Test message 4: what came before the app comes to it as it would live ---");
    const order = appSpokenToEarly([['parent', 'logout'], ['frame', 'height'], ['parent', 'token']]);
    order.hook(1);
    order.onMessage(2);
    order.hook(3);
    order.endOfBatch();
    await Promise.resolve();
    assert(
        order.got.join() === 'logout -> 1,logout -> 3,height -> 2,token -> 1,token -> 3',
        `in the order it was sent, each message to every listener: ${order.got.join()}`,
    );

    // Once it has the token, the app shows another element in place of the two with hooks
    const rerender = appSpokenToEarly([['parent', 'token'], ['parent', 'theme'], ['parent', 'lang']], (message) => {
        if (message === 'token') {
            rerender.unhook(1);
            rerender.unhook(2);
            rerender.hook(3);
        }
    });
    rerender.hook(1);
    rerender.hook(2);
    rerender.endOfBatch();
    await Promise.resolve();
    assert(
        rerender.got.join() === 'token -> 1,theme -> 3,lang -> 3',
        `to the listeners there are when its turn comes: ${rerender.got.join()}`,
    );

    const batches = appSpokenToEarly([['parent', 'token']]);
    batches.endOfBatch();
    // The mount goes on: what `Value::with_connect` set meanwhile comes as a batch of its own
    batches.hook(1);
    batches.endOfBatch();
    await Promise.resolve();
    assert(batches.got.join() === 'token -> 1', `to those of a later batch of the mount too: ${batches.got.join()}`);

    batches.hook(2);
    batches.endOfBatch();
    await Promise.resolve();
    assert(batches.got.length === 1, "and once, so a hook added after the mount hears only what comes after");

    restoreNode();
}

/// A video 12.5 s in, with its length unknown yet, and two pieces of it in the browser: from 0
/// to 20 s and from 30 to 40 s. The browser's class - here it only has to be there for
/// `instanceof`.
class MockMedia extends MockNode {
    currentTime = 12.5;
    duration = NaN;
    paused = true;
    ended = false;
    muted = false;
    volume = 0.8;
    error: object | null = null;
    readyState = 0;
    buffered = {
        length: 2,
        start: (index: number) => [0, 30][index]!,
        end: (index: number) => [20, 40][index]!,
    };
}

function testMedia() {
    console.log("\n--- Test media: on_media ---");
    (globalThis as any).HTMLMediaElement = MockMedia;

    const element = new MockMedia();
    const nodes = { get: () => element } as unknown as MapNodes;
    const sent: unknown[] = [];
    const wasm = { wasmCommand: (command: any) => sent.push(command.CallbackCall.value) };
    const manager = new CallbackManager(() => wasm as any);

    manager.add(nodes, 1, 'media', 50);
    assert(
        JSON.stringify(element.added.map(([name]) => name)) === JSON.stringify([
            'loadedmetadata', 'durationchange', 'timeupdate', 'progress', 'play', 'playing', 'pause',
            'waiting', 'seeked', 'ended', 'volumechange', 'error',
        ]),
        "listens to the events of the media",
    );

    const fire = (type: string) => element.listeners[0]!({ type } as Event);
    fire('loadedmetadata');
    element.duration = 60;
    element.paused = false;
    fire('play');
    element.duration = Infinity;
    element.currentTime = 35;
    fire('timeupdate');
    assert(
        JSON.stringify(sent) === JSON.stringify([
            ['loadedmetadata', 12.5, null, true, false, false, 0.8, 20],
            ['play', 12.5, 60, false, false, false, 0.8, 20],
            ['timeupdate', 35, null, false, false, false, 0.8, 40],
        ]),
        `with the state after, the length null while unknown and for a stream: ${JSON.stringify(sent)}`,
    );

    manager.remove(nodes, 1, 'media', 50);
    assert(element.removed.length === 12, "which it stops listening to");

    let threw = false;
    try {
        manager.add({ get: () => new MockNode() } as unknown as MapNodes, 2, 'media', 51);
    } catch {
        threw = true;
    }
    assert(threw, "and on anything but a video or an audio it throws");

    delete (globalThis as any).HTMLMediaElement;
}

async function testMediaFromTheServer() {
    console.log("\n--- Test media 2: loaded before the app was there ---");
    (globalThis as any).HTMLMediaElement = MockMedia;

    const loaded = new MockMedia();
    loaded.readyState = 1;
    const broken = new MockMedia();
    broken.error = { code: 4 };
    const sent: unknown[] = [];
    const wasm = { wasmCommand: (command: any) => sent.push(command.CallbackCall.value) };
    const manager = new CallbackManager(() => wasm as any);

    manager.add({ get: () => loaded } as unknown as MapNodes, 1, 'media', 52);
    manager.add({ get: () => broken } as unknown as MapNodes, 2, 'media', 53);
    manager.add({ get: () => new MockMedia() } as unknown as MapNodes, 3, 'media', 54);
    assert(sent.length === 0, "not in the middle of the batch");
    await Promise.resolve();
    assert(
        JSON.stringify(sent.map((value) => (value as unknown[])[0])) === JSON.stringify(['loadedmetadata', 'error']),
        `but right after it, what the media said by then: ${JSON.stringify(sent)}`,
    );

    delete (globalThis as any).HTMLMediaElement;
}

testClickPayload();
testDefaultActionIsLeftToTheBrowser();
testPreventDefault();
testStopPropagation();
testReplyWithoutFlags();
testWheelPayload();
testWheelScrollsByDefault();
testWheelPreventDefault();
testWheelStopPropagation();
testWheelListenerIsNotPassive();
testPointerPayload();
testPointerByDefault();
testPointerCapture();
testPointerCaptureOfAPointerThatIsUp();
testPointerRelease();
testPointerReleaseOfAPointerNotCaptured();
testPointerFlags();
testPointerListeners();
testFocusListeners();
testPointerHooks();
testScrollPayload();
testScrollListener();
void testScrollFromTheServer();
void testPageScroll();
testResize();
testChangeChecked();
void testChangeFile();
testMessage();
testParentMessage();
void testEarlyMessages().then(testEarlyMessagesAsLive);
testMedia();
void testMediaFromTheServer();
