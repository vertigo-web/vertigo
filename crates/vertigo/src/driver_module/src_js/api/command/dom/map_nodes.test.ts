// A node on the page that goes to another place is moved, so that it keeps what the browser knows
// of it, and one that isn't there yet is put in.

import { MapNodes } from "./map_nodes";

const assert = (condition: boolean, message: string) => {
    if (condition) {
        console.log(`PASS: ${message}`);
    } else {
        console.error(`FAIL: ${message}`);
        throw new Error(`Assertion failed: ${message}`);
    }
};

/// What the last `insertBefore` or `moveBefore` was asked for
type Call = { how: string, parent: object, child: object, ref: object | null };
let last: Call | null = null;

/// An element of a browser without `moveBefore`
class OldElement {
    constructor(public isConnected: boolean) {}

    insertBefore(child: object, ref: object | null) {
        last = { how: 'insertBefore', parent: this, child, ref };
    }
}

class NewElement extends OldElement {
    moveBefore(child: OldElement, ref: object | null) {
        // As the browser does: it moves a node within the page, or within a tree beside it
        if (this.isConnected !== child.isConnected) {
            throw new Error('HierarchyRequestError');
        }
        last = { how: 'moveBefore', parent: this, child, ref };
    }
}

(globalThis as any).document = {
    head: { childNodes: [] },
    body: { childNodes: [] },
    createElement: () => new NewElement(false),
};

const PARENT = 10;
const CHILD = 11;
const REF = 12;

/// How `MapNodes` puts `child` in `parent`, before `ref` when there is one
const insert = (parent: OldElement, child: OldElement, ref?: OldElement): string => {
    const nodes = new MapNodes();
    nodes.set(PARENT, parent as any);
    nodes.set(CHILD, child as any);
    if (ref !== undefined) {
        nodes.set(REF, ref as any);
    }

    last = null;
    nodes.insertBefore(PARENT, CHILD, ref === undefined ? null : REF);

    const call = last as Call | null;
    assert(
        call !== null && call.parent === parent && call.child === child && call.ref === (ref ?? null),
        'the child goes into its parent, before the node it was to go before'
    );
    return call?.how ?? '';
};

const onPage = () => new NewElement(true);
const offPage = () => new NewElement(false);

assert(insert(onPage(), onPage(), onPage()) === 'moveBefore', 'a node on the page is moved');
assert(insert(onPage(), onPage()) === 'moveBefore', 'a node on the page is moved to the end');
assert(insert(onPage(), offPage(), onPage()) === 'insertBefore', 'a new node is put in');
assert(insert(offPage(), offPage()) === 'insertBefore', 'a new node is put into a tree not on the page yet');
assert(insert(offPage(), onPage()) === 'insertBefore', 'a node leaves the page with the tree it goes into');
assert(
    insert(new OldElement(true), new OldElement(true), new OldElement(true)) === 'insertBefore',
    'a browser without moveBefore takes the node off the page and puts it back'
);
