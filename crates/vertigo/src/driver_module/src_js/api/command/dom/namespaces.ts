// The namespace an element is created in: HTML, SVG or MathML. It can't change later.
//
// It's the one of its parent, as in the HTML parser, so an element made in the browser is the same
// as in the server's page. But `dom!` creates an element before it puts it into its parent, so
// a batch is read ahead for what goes where. Not for an element SVG doesn't have, as most are: there
// the name tells enough, see `byName`.

import { CommandCursor, Tag, skipFields } from "./dom_wire";
import { MapNodes } from "./map_nodes";

const SVG = "http://www.w3.org/2000/svg";
const MATHML = "http://www.w3.org/1998/Math/MathML";
/// Needs no address: `document.createElement` makes its elements.
export const HTML = "";

/// The elements that start a namespace in HTML.
const ROOT = /^((svg:)?svg|math)$/;

/// The elements of SVG and MathML with HTML in them. `annotation-xml` of MathML, which has it only
/// with some values of `encoding`, is left out.
const HTML_INSIDE = /^(svg:)?(foreignObject|desc|title|m[inos]|mtext)$/;

/// The names that tell nothing without the parent: SVG and HTML both have them. A dash is for custom
/// elements, and one in an `<svg>` is of SVG, so that its code doesn't run.
const SHARED = /^(a|font|script|style|title)$|-/;

/// The name an element is created with. `svg:` only tells which `<a>` it is where no parent does,
/// see `alone`.
export const localName = (name: string): string => name.replace("svg:", "");

/// What `byName` found.
const known = new Map<string, string | null>();

/// The namespace the name of an element tells, or `null` when it's up to the parent. What SVG
/// doesn't have is HTML, also in an `<svg>`, which shows nothing of it either way. Only the names
/// of MathML aren't told from those of HTML, see `hasMathml`.
export const byName = (name: string): string | null => {
    let namespace = known.get(name);
    if (namespace === undefined) {
        namespace = name === "math" ? MATHML : HTML;
        try {
            if (SHARED.test(name)) {
                namespace = null;
            } else if (document.createElementNS(SVG, name).constructor !== SVGElement) {
                // The browser knows the elements of SVG: each has a class of its own
                namespace = SVG;
            }
        } catch {
            // An attribute that no element can have the name of, f. ex. `xmlns`
        }
        known.set(name, namespace);
    }
    return namespace;
};

/// The namespace of an element that its batch puts in no parent, f. ex. a part of an SVG kept for
/// a later event. Only its name can tell: it's SVG with `svg:`, or when HTML has no such element.
const alone = (name: string): string => byName(name) ?? HTML;

/// An element a batch creates, with the last parent the batch puts it in.
type Made = { name: string, parent: number | undefined, namespace: string | undefined };

export class Namespaces {
    /// Whether the app has made anything of SVG or MathML yet. Until then all of it is HTML, and
    /// no batch is read ahead.
    private foreign = false;
    private mathml = false;

    constructor(private readonly nodes: MapNodes) {}

    /// Whether the app has made a `<math>`, with this batch or before. From then on the parent tells
    /// of every element, as `byName` takes an `<mi>` for one of HTML.
    public hasMathml(names: Array<string>): boolean {
        this.mathml ||= names.includes("math");
        return this.mathml;
    }

    /// Reads the rest of a batch ahead, from the first element whose name doesn't tell that it's
    /// HTML, as `htmlNames` has it for each of `names`. The cursor is right after the command
    /// creating it, with the id `first` and the name `firstName`. Returns what tells the namespace
    /// of this element and of the later ones, by the id: `""` for HTML.
    public read(
        cursor: CommandCursor,
        names: Array<string>,
        htmlNames: Array<boolean>,
        first: number,
        firstName: number,
    ): (id: number) => string {
        // Attributes are among the names. One like `pattern`, also an element of SVG, only has the
        // batch read ahead for nothing.
        let found = names.some((name) => alone(name) !== HTML);
        this.foreign ||= found;
        if (!this.foreign) {
            return () => HTML;
        }

        // By the id less the first one: ids only grow, so those of a batch follow one another.
        const made: Array<Made | undefined> = [];
        const make = (id: number, name: number) => {
            made[id - first] = { name: names[name] ?? "", parent: undefined, namespace: undefined };
        };
        make(first, firstName);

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
            // Made by an earlier batch, or HTML by its name
            const node = this.nodes.getAnyOption(id);
            return !(node instanceof Element) || node instanceof HTMLElement || HTML_INSIDE.test(node.localName)
                ? HTML
                : node.namespaceURI ?? HTML;
        };

        while (!cursor.isEmpty()) {
            const tag = cursor.byte();
            if (tag === Tag.CreateNode) {
                const id = cursor.varint();
                const name = cursor.varint();
                if (!htmlNames[name]) {
                    make(id, name);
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

        return (id) => {
            const element = found ? made[id - first] : undefined;
            return element === undefined ? HTML : namespaceOf(element);
        };
    }
}
