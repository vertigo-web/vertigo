// The namespace each element of a batch is created in: the one of its parent, as in the HTML
// parser, also when the batch tells the parent only later. The batches go through `DriverDom`
// whole, the way they come from wasm.

import { CommandType, DriverDom } from "./dom";
import { CommandCursor, readNames } from "./dom_wire";
import { MapNodes } from "./map_nodes";
import { Namespaces, byName } from "./namespaces";
import { encodeCommands } from "../../../testing/encode_commands";

const assert = (condition: boolean, message: string) => {
    if (condition) {
        console.log(`PASS: ${message}`);
    } else {
        console.error(`FAIL: ${message}`);
        throw new Error(`Assertion failed: ${message}`);
    }
};

// --- MOCKS ---
const HTML = 'http://www.w3.org/1999/xhtml';
const SVG = 'http://www.w3.org/2000/svg';
const MATHML = 'http://www.w3.org/1998/Math/MathML';

class FakeNode {
    childNodes: Array<FakeNode> = [];
    parentNode: FakeNode | null = null;

    remove() {
        const siblings = this.parentNode?.childNodes ?? [];
        siblings.splice(siblings.indexOf(this), 1);
        this.parentNode = null;
    }

    insertBefore(child: FakeNode, ref: FakeNode | null) {
        if (child.parentNode !== null) {
            child.remove();
        }
        const at = ref === null ? this.childNodes.length : this.childNodes.indexOf(ref);
        this.childNodes.splice(at, 0, child);
        child.parentNode = this;
    }

    appendChild(child: FakeNode) {
        this.insertBefore(child, null);
    }

    get lastChild(): FakeNode | null {
        return this.childNodes[this.childNodes.length - 1] ?? null;
    }
}

class FakeElement extends FakeNode {
    readonly localName: string;
    readonly attributes: Map<string, string> = new Map();
    readonly listeners: Array<string> = [];

    constructor(readonly namespaceURI: string, readonly tagName: string) {
        super();
        this.localName = tagName.replace(/^.*:/, '');
    }

    getAttribute(name: string) { return this.attributes.get(name) ?? null; }
    setAttribute(name: string, value: string) { this.attributes.set(name, value); }
    addEventListener(name: string) { this.listeners.push(name); }
}

class FakeHtmlElement extends FakeElement {}
class FakeSvgElement extends FakeElement {}
/// An element of SVG the browser knows. It has a class for each, one for all of them does here.
class FakeKnownSvgElement extends FakeSvgElement {}
const KNOWN = ['svg', 'g', 'path', 'image', 'pattern', 'foreignObject', 'desc', 'a', 'title', 'style', 'script'];

const body = new FakeHtmlElement(HTML, 'body');

Object.assign(globalThis, {
    Element: FakeElement,
    HTMLElement: FakeHtmlElement,
    HTMLInputElement: class extends FakeHtmlElement {},
    SVGElement: FakeSvgElement,
    document: {
        documentElement: new FakeHtmlElement(HTML, 'html'),
        head: new FakeHtmlElement(HTML, 'head'),
        body,
        createElement: (name: string) => new FakeHtmlElement(HTML, name),
        createElementNS: (namespace: string, name: string) => {
            if (/^xml(ns)?(:|$)/.test(name)) {
                throw new Error(`NamespaceError: ${name}`);
            }
            if (namespace !== SVG) {
                return new FakeElement(namespace, name);
            }
            return KNOWN.includes(name.replace('svg:', ''))
                ? new FakeKnownSvgElement(SVG, name)
                : new FakeSvgElement(SVG, name);
        },
        createTextNode: () => new FakeNode(),
        addEventListener() { },
        querySelector: () => null,
    },
});

/// The element and what's in it, each with its namespace: `svg:g(svg:a html:b)`
const shape = (element: FakeElement): string => {
    const prefix = { [HTML]: 'html', [SVG]: 'svg', [MATHML]: 'math' }[element.namespaceURI] ?? '?';
    const inside = element.childNodes.filter((child) => child instanceof FakeElement).map(shape).join(' ');
    return `${prefix}:${element.tagName}${inside === '' ? '' : `(${inside})`}`;
};

// --- AN APP ---
const BODY = 3;

/// An element as `dom!` has it: its name, then what's in it - elements, texts, and by their ids
/// elements made before it.
type Tree = [name: string, ...children: (Tree | string | number)[]];

/// What an app sends, with the ids it gives.
class App {
    private readonly driver = new DriverDom(
        { getEnabledHydration: () => false } as any,
        {} as any,
        () => { throw new Error('nothing here calls wasm'); },
    );
    private commands: Array<CommandType> = [];
    private lastId = BODY;

    /// Makes an element the way `dom!` does: the element, its first child, the insert of that
    /// child, the next child...
    make([name, ...children]: Tree): number {
        const id = ++this.lastId;
        this.commands.push({ CreateNode: { id, name } });
        for (const child of children) {
            if (typeof child === 'string') {
                this.commands.push({ CreateText: { id: ++this.lastId, value: child } });
                this.put(this.lastId, id);
            } else {
                this.put(typeof child === 'number' ? child : this.make(child), id);
            }
        }
        return id;
    }

    /// What hydration does with an element of the server's page, before the batch is applied.
    adopt(id: number, element: FakeElement) {
        this.driver.nodes.set(id, element as any);
    }

    put(child: number, parent: number) {
        this.commands.push({ InsertBefore: { parent, child, ref_id: null } });
    }

    send(...commands: Array<CommandType>) {
        this.commands.push(...commands);
    }

    /// The end of an event: what it did goes to the browser in one batch.
    flush() {
        const errors: Array<string> = [];
        const original = console.error;
        console.error = (...args: Array<unknown>) => { errors.push(args.join(' ')); };
        this.driver.update(encodeCommands(this.commands));
        console.error = original;
        this.commands = [];
        assert(errors.length === 0, `the batch is applied without errors${errors.map((error) => `: ${error}`).join('')}`);
    }

    element(id: number): FakeElement {
        return this.driver.nodes.getAny('test', id) as unknown as FakeElement;
    }

    check(id: number, expected: string, message: string) {
        const got = shape(this.element(id));
        assert(got === expected, `${message}: ${expected}${got === expected ? '' : `, got ${got}`}`);
    }
}

/// Makes the elements in one event, and checks what they are.
const check = (tree: Tree, expected: string, message: string) => {
    const app = new App();
    const id = app.make(tree);
    app.put(id, BODY);
    app.flush();
    app.check(id, expected, message);
};

// --- TESTS ---
console.log("\n--- Test namespaces 1: as in the HTML parser ---");

check(
    ['div', ['a', 'HTML'], ['svg', ['a', ['title', 'SVG'], ['path']], ['style', 'SVG']], ['a', 'HTML']],
    'html:div(html:a svg:svg(svg:a(svg:title svg:path) svg:style) html:a)',
    "what's in an `<svg>` is of SVG, also with a name HTML has"
);
check(
    ['svg', ['foreignObject', ['div', ['a']], ['svg', ['a']]], ['title', ['b']], ['desc', ['p']], ['a']],
    'svg:svg(svg:foreignObject(html:div(html:a) svg:svg(svg:a)) svg:title(html:b) svg:desc(html:p) svg:a)',
    "some elements of SVG have HTML in them"
);
check(
    ['p', ['math', ['mfrac', ['mi', ['b']], ['mn', '2']], ['mtext', ['a'], ['svg', ['a']]]]],
    'html:p(math:math(math:mfrac(math:mi(html:b) math:mn) math:mtext(html:a svg:svg(svg:a))))',
    "and so it is with MathML"
);
check(
    ['p', ['math', ['svg', ['a']]], ['svg', ['math', ['a']], ['svg', ['a']]]],
    'html:p(math:math(math:svg(math:a)) svg:svg(svg:math(svg:a) svg:svg(svg:a)))',
    "`<svg>` and `<math>` start their namespaces in HTML only"
);
check(
    ['p', ['text', ['g']]],
    'html:p(html:text(html:g))',
    "in HTML, an element of SVG is one HTML doesn't know"
);
check(
    ['div', ['svg:svg', ['svg:a', ['svg:title', ['b']]]], ['svg:a']],
    'html:div(svg:svg(svg:a(svg:title(html:b))) html:a)',
    "`svg:` changes nothing where there's a parent, the server leaves it out too"
);

check(
    ['svg', ['div', ['a'], ['svg', ['a']]], ['g', ['button', ['title']]]],
    'svg:svg(html:div(html:a svg:svg(svg:a)) svg:g(html:button(html:title)))',
    "an element SVG doesn't have is of HTML in an `<svg>` too, and so is what's in it"
);
check(
    ['svg', ['my-element', ['a']], ['font']],
    'svg:svg(svg:my-element(svg:a) svg:font)',
    "but not a custom element, nor one SVG had once"
);
check(
    ['div', ['math', ['div', ['a']], ['mrow', ['button']]], ['td']],
    'html:div(math:math(math:div(math:a) math:mrow(math:button)) html:td)',
    "in a `<math>` it's of MathML, whatever its name"
);

console.log("\n--- Test namespaces 2: elements made before their parent ---");
{
    const app = new App();
    const title = app.make(['title', 'Made first']);
    const link = app.make(['a', 'Text', ['path']]);
    const svg = app.make(['svg', title, ['g', link]]);
    app.put(svg, BODY);
    app.flush();
    app.check(svg, 'svg:svg(svg:title svg:g(svg:a(svg:path)))', "they go by the parent they get");

    // The first render of an app that makes a part of its page before the page. html, head and
    // body have the lowest ids, whenever they are made. With a `<math>` they are read ahead too.
    for (const [last, expected] of [['p', 'html:p'], ['math', 'math:math']] as const) {
        const page = new App();
        const icon = page.make(['svg', ['a']]);
        page.send({ CreateNode: { id: 1, name: 'html' } }, { CreateNode: { id: BODY, name: 'body' } });
        page.put(BODY, 1);
        const bar = page.make(['div', ['a'], icon, [last]]);
        page.put(bar, BODY);
        page.flush();
        page.check(bar, `html:div(html:a svg:svg(svg:a) ${expected})`, "a part made before the whole page");
    }
}

console.log("\n--- Test namespaces 3: into elements on the page already ---");
{
    const app = new App();
    const bars = app.make(['g']);
    const inner = app.make(['foreignObject']);
    const svg = app.make(['svg', bars, inner]);
    const div = app.make(['div', svg]);
    app.put(div, BODY);
    app.flush();

    // No name in these batches tells that it's SVG
    app.put(app.make(['a', ['title', 'New']]), bars);
    app.flush();
    app.check(bars, 'svg:g(svg:a(svg:title))', "a link put into an `<svg>`");

    app.put(app.make(['a']), inner);
    app.flush();
    app.check(inner, 'svg:foreignObject(html:a)', "a link put into its HTML");

    app.put(app.make(['a']), div);
    app.flush();
    app.check(div, 'html:div(svg:svg(svg:g(svg:a(svg:title)) svg:foreignObject(html:a)) html:a)', "a link put next to it");

    // The link is the first one here whose name doesn't tell, after what the batch has made already
    const row = app.make(['p', ['b']]);
    app.put(app.make(['a', ['b']]), row);
    app.put(row, inner);
    app.put(app.make(['a', ['path']]), bars);
    app.flush();
    app.check(
        svg, 'svg:svg(svg:g(svg:a(svg:title) svg:a(svg:path)) svg:foreignObject(html:a html:p(html:b html:a(html:b))))',
        "links put into both by one batch, after elements of HTML"
    );

    // F. ex. a list sorted as it gets a row
    app.put(bars, svg);
    const link = app.make(['a']);
    app.put(link, div);
    app.put(link, bars);
    app.flush();
    app.check(
        svg, 'svg:svg(svg:foreignObject(html:a html:p(html:b html:a(html:b))) svg:g(svg:a(svg:title) svg:a(svg:path) svg:a))',
        "after a move of what was there, and into the last parent of two"
    );
}
{
    const app = new App();
    const svg = app.make(['svg']);
    app.adopt(svg, new FakeKnownSvgElement(SVG, 'svg'));
    app.flush();
    app.put(app.make(['a']), svg);
    app.flush();
    app.check(svg, 'svg:svg(svg:a)', "a link put into an `<svg>` of the server's page");
}

console.log("\n--- Test namespaces 4: kept for a later event ---");
{
    const app = new App();
    const names = ['g', 'image', 'a', 'svg:a', 'title', 'svg:title', 'svg:style', 'div', 'math', 'svg'];
    const kept = names.map((name) => app.make([name, ['path']]));
    app.flush();
    kept.forEach((id, index) => {
        const name = names[index]!;
        const local = name.replace('svg:', '');
        // A `<title>` of SVG has HTML in it
        const inside = local === 'title' ? 'html' : '';
        const of = name === 'math' ? 'math' : ['a', 'title', 'div'].includes(name) ? 'html' : 'svg';
        app.check(id, `${of}:${local}(${inside || of}:path)`, `\`<${name}>\` with no parent yet`);
    });

    const [group] = kept;
    const svg = app.make(['svg', group!]);
    app.put(svg, BODY);
    app.flush();
    app.check(svg, 'svg:svg(svg:g(svg:path))', "it's there when it gets its parent");
}

console.log("\n--- Test namespaces 5: attributes aren't elements ---");
{
    // No element can be named `xmlns`, and `pattern` is one of SVG too
    const attributes = (id: number): Array<CommandType> => ['xmlns', 'xml:lang', 'xlink:href', 'aria-label', 'pattern']
        .map((name) => ({ SetAttr: { id, name, value: '' } }));

    const app = new App();
    const input = app.make(['input']);
    app.send(...attributes(input));
    app.put(input, BODY);
    app.flush();
    app.check(input, 'html:input', "in an app without SVG");

    const svg = app.make(['svg']);
    app.send(...attributes(svg));
    app.put(svg, BODY);
    app.flush();
    app.send(...attributes(svg));
    app.flush();
    app.check(svg, 'svg:svg', "on an `<svg>`, new and on the page");
}

console.log("\n--- Test namespaces 6: links ---");
{
    const app = new App();
    const links = ['a', 'svg:a', 'g'].map((name) => app.make([name]));
    const svg = app.make(['svg', ...links]);
    const link = app.make(['a']);
    app.put(svg, BODY);
    app.put(link, BODY);
    app.flush();
    const followed = [...links, link].map((id) => app.element(id).listeners.join());
    assert(
        JSON.stringify(followed) === JSON.stringify(['click', 'click', '', 'click']),
        `the app follows the links of SVG as those of HTML: ${JSON.stringify(followed)}`
    );
}

console.log("\n--- Test namespaces 7: reading ahead ---");
{
    const nodes = new MapNodes();
    const namespaces = new Namespaces(nodes);

    /// What `read` returns for the batch, and whether it went through it. Asked as `DriverDom` does:
    /// right after the command that creates an element, here the first one.
    const read = (...commands: Array<CommandType>) => {
        const cursor = new CommandCursor(encodeCommands(commands));
        const names = readNames(cursor);
        cursor.byte();
        const namespaceOf = namespaces.read(
            cursor, names, names.map((name) => byName(name) === ''), cursor.varint(), cursor.varint(),
        );
        return { namespaceOf, readAhead: cursor.isEmpty() };
    };
    const row = (id: number): Array<CommandType> => [
        { CreateNode: { id, name: 'a' } },
        { InsertBefore: { parent: BODY, child: id, ref_id: null } },
    ];

    const html = read(...row(10));
    assert(html.namespaceOf(10) === '' && !html.readAhead, "an app without SVG doesn't pay for it");

    const svg = read(...row(20), { CreateNode: { id: 21, name: 'svg' } }, { CreateNode: { id: 22, name: 'a' } },
        { InsertBefore: { parent: 21, child: 22, ref_id: null } });
    assert(
        svg.namespaceOf(20) === '' && svg.namespaceOf(21) === SVG && svg.namespaceOf(22) === SVG,
        "a batch with an `<svg>` tells of each element"
    );

    const later = read(...row(30));
    assert(later.namespaceOf(30) === '' && later.readAhead, "after that, a batch of HTML alone is looked at, and is HTML");
}
{
    // In an app: how many times a second cursor went ahead of the one applying the batch
    const cursors = CommandCursor.prototype as any;
    const { copy } = cursors;
    let ahead = 0;
    cursors.copy = function (this: CommandCursor) {
        ahead += 1;
        return copy.call(this);
    };

    const app = new App();
    const add = (tree: Tree) => {
        ahead = 0;
        app.put(app.make(tree), BODY);
        app.flush();
        return ahead;
    };
    assert(add(['div', ['svg', ['path']], ['svg']]) === 1, "a batch is read ahead once, however many elements need it");
    assert(add(['div', ['p', 'Text', ['b']], ['button'], ['td']]) === 0, "one of elements SVG doesn't have isn't, though the page has an SVG");
    assert(add(['div', ['p'], ['a']]) === 1, "one with a link is, as the link may be of SVG");

    // An earlier batch made the `<math>`, and this one puts into it
    const math = app.make(['math']);
    app.put(math, BODY);
    app.flush();
    const div = app.make(['div']);
    app.put(div, math);
    ahead = 0;
    app.flush();
    app.check(math, 'math:math(math:div)', "an element put into a `<math>` later");
    assert(ahead === 1, "on a page with one, any element has its batch read ahead");

    cursors.copy = copy;
}
