// The namespace an element is created in: HTML, SVG or MathML. It can't change later.
//
// It's the one of its parent, as in the HTML parser, so an element made in the browser is the same
// as in the server's page. But `dom!` creates an element before it puts it into its parent, so
// a batch is read ahead for what goes where.

import { CommandCursor, Tag, skipFields } from "./dom_wire";
import { MapNodes } from "./map_nodes";

const SVG = "http://www.w3.org/2000/svg";
const MATHML = "http://www.w3.org/1998/Math/MathML";
/// Needs no address: `document.createElement` makes its elements.
const HTML = "";

/// The elements that start a namespace in HTML.
const ROOT = /^((svg:)?svg|math)$/;

/// The elements of SVG and MathML with HTML in them. `annotation-xml` of MathML, which has it only
/// with some values of `encoding`, is left out.
const HTML_INSIDE = /^(svg:)?(foreignObject|desc|title|m[inos]|mtext)$/;

/// The names SVG and HTML both have.
const SHARED = /^(a|script|style|title)$/;

/// The name an element is created with. `svg:` only tells which `<a>` it is where no parent does,
/// see `alone`.
export const localName = (name: string): string => name.replace("svg:", "");

/// What `alone` found, by name.
const known = new Map<string, string>();

/// The namespace of an element that its batch puts in no parent, f. ex. a part of an SVG kept for
/// a later event. Only its name can tell: it's SVG with `svg:`, or when HTML has no such element.
const alone = (name: string): string => {
    let namespace = known.get(name);
    if (namespace === undefined) {
        namespace = name === "math" ? MATHML : HTML;
        try {
            // The browser knows the elements of SVG: each has a class of its own
            if (!SHARED.test(name) && document.createElementNS(SVG, name).constructor !== SVGElement) {
                namespace = SVG;
            }
        } catch {
            // An attribute that no element can have the name of, f. ex. `xmlns`
        }
        known.set(name, namespace);
    }
    return namespace;
};

/// An element a batch creates, with the last parent the batch puts it in.
type Made = { name: string, parent: number | undefined, namespace: string | undefined };

export class Namespaces {
    /// Whether the app has made anything of SVG or MathML yet. Until then all of it is HTML, and
    /// no batch is read ahead.
    private foreign = false;

    constructor(private readonly nodes: MapNodes) {}

    /// Reads a batch ahead, with the cursor at its first command. Returns what tells the namespace
    /// of an element it creates, by the id: `""` for HTML. Or `null` when all of them are HTML.
    public read(cursor: CommandCursor, names: Array<string>): ((id: number) => string) | null {
        // Attributes are among the names. One like `pattern`, also an element of SVG, only has the
        // batch read ahead for nothing.
        let found = names.some((name) => alone(name) !== HTML);
        this.foreign ||= found;
        if (!this.foreign) {
            return null;
        }

        // By the id less the first one: ids only grow, so those of a batch follow one another.
        const made: Array<Made | undefined> = [];
        let first = 0;

        const namespaceOf = (element: Made): string =>
            element.namespace ??= element.parent === undefined
                ? alone(element.name)
                : inside(element.parent) || (ROOT.test(element.name) ? alone(element.name) : HTML);

        /// The namespace of what goes into the element.
        const inside = (id: number): string => {
            const element = made[id - first];
            if (element !== undefined) {
                return HTML_INSIDE.test(element.name) ? HTML : namespaceOf(element);
            }
            // Made by an earlier batch
            const node = this.nodes.getAnyOption(id);
            return !(node instanceof Element) || node instanceof HTMLElement || HTML_INSIDE.test(node.localName)
                ? HTML
                : node.namespaceURI ?? HTML;
        };

        while (!cursor.isEmpty()) {
            const tag = cursor.byte();
            if (tag === Tag.CreateNode) {
                const id = cursor.varint();
                const name = names[cursor.varint()] ?? "";
                // Not html, head and body, which are on the page already
                if (id > 3) {
                    first ||= id;
                    made[id - first] = { name, parent: undefined, namespace: undefined };
                }
            } else if (tag === Tag.InsertBefore) {
                const parent = cursor.varint();
                const child = made[cursor.varint() - first];
                cursor.varint();
                if (child !== undefined) {
                    child.parent = parent;
                    // F. ex. a new `<a>` in an `<svg>` of an earlier batch: no name here tells it's SVG
                    found ||= made[parent - first] === undefined && inside(parent) !== HTML;
                }
            } else {
                skipFields(cursor, tag);
            }
        }

        return found
            ? (id) => {
                const element = made[id - first];
                return element === undefined ? HTML : namespaceOf(element);
            }
            : null;
    }
}
