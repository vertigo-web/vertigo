type NodeType = Element | Comment | Text;
export class MapNodes {
    private data: Map<number, NodeType>;
    private initNodes: Array<ChildNode> | null;
    private style: HTMLStyleElement;
    /// The `<ol>`s with a row moved by `moveBefore` in this batch, see `renumber`
    private readonly moved: Set<Element> = new Set();

    constructor() {
        this.data = new Map();

        this.initNodes = [
            ...this.getRootHead().childNodes,
            ...this.getRootBody().childNodes,
        ];

        this.style = document.createElement('style');
    }

    private getRootHtml(): Element {
        return document.documentElement;
    }

    private getRootHead(): Element {
        return document.head;
    }

    private getRootBody(): Element {
        return document.body;
    }

    public set(id: number, value: NodeType) {
        if (id === 1 || id === 2 || id === 3) {
            //ignore
        } else {
            this.data.set(id, value);
        }
    }

    public getAnyOption(id: number): NodeType | undefined {
        if (id === 1) {
            return this.getRootHtml();
        }

        if (id === 2) {
            return this.getRootHead();
        }

        if (id === 3) {
            return this.getRootBody();
        }

        return this.data.get(id);
    }

    public getAny(label: string, id: number): NodeType {
        const item = this.getAnyOption(id);

        if (item === undefined) {
            throw Error(`${label} -> item not found=${id}`);
        }

        return item;
    }

    public get(label: string, id: number): NodeType {
        const item = this.getAnyOption(id);

        if (item === undefined) {
            throw new Error(`${label}->get: Item id not found = ${id}`);
        }
        return item;
    }

    // `expected` is passed rather than read off `kind.name` so the thrown text stays
    // greppable from source.
    //
    // `getNode` runs once per SetAttr and per RemoveAttr, so the `instanceof` against a
    // variable here is on a hot path. Checked on dom-bench, three interleaved rounds against
    // the three-literal-methods version: no cost - if anything slightly faster, and well
    // inside the noise.
    private expect<T>(label: string, id: number, kind: new () => T, expected: string): T {
        const node = this.get(label, id);
        if (node instanceof kind) {
            return node;
        } else {
            throw Error(`Expected id=${id} as ${expected}`);
        }
    }

    public getNode(label: string, id: number): Element {
        return this.expect(label, id, Element, "Element");
    }

    public getText(label: string, id: number): Text {
        return this.expect(label, id, Text, "Text");
    }

    public delete(label: string, id: number): NodeType {
        const item = this.getAnyOption(id);
        this.data.delete(id);

        if (item === undefined) {
            throw new Error(`${label}->delete: Item id not found = ${id}`);
        }

        return item;
    }

    public insertCss(selector: string | null, value: string) {
        if (selector !== null) {
            // Add autocss styles
            const content = document.createTextNode(`\n${selector} { ${value} }`);
            this.style.appendChild(content);
        } else {
            // Add bundle (i.e. a tailwind bundle)
            const content = document.createTextNode(`\n${value}`);
            this.style.appendChild(content);
        }
    }

    public removeInitNodes() {
        const initNodes = this.initNodes;
        this.initNodes = null;

        if (initNodes === null) {
            return;
        }

        for (const node of initNodes) {
            node.remove();
        }
    }

    public insertBefore(parent: number, child: number, ref_id: number | null | undefined) {
        const parentNode = this.get("insert_before", parent);
        const childNode = this.getAny("insert_before child", child);
        const refNode = ref_id === null || ref_id === undefined
            ? null
            : this.getAny('insert_before ref', ref_id);

        // A node on the page already is moved, f. ex. with its row of a sorted list. `insertBefore`
        // takes it off the page and puts it back, so it loses the focus, its scroll position and
        // its running animations, and an iframe loads again. `moveBefore` keeps them, but for the
        // caret in Chrome before 147 and the scroll position in Firefox before 158. It's not in
        // every browser, and it refuses a node that enters the page or leaves it.
        if (childNode.isConnected && parentNode.isConnected && 'moveBefore' in parentNode) {
            parentNode.moveBefore(childNode, refNode);
            if (parentNode.nodeName === 'OL') {
                this.moved.add(parentNode);
            }
        } else {
            parentNode.insertBefore(childNode, refNode);
        }
    }

    /// Has the browser number the rows of the lists in `moved` anew, once for all the moves of a
    /// batch.
    ///
    /// After `moveBefore`, Chrome before 161 does so only from the new place of the row on, and the
    /// rows it has passed on its way down keep the numbers they had. A change of `reversed` makes
    /// it number the whole list.
    public renumber() {
        for (const list of this.moved) {
            list.toggleAttribute('reversed');
            list.toggleAttribute('reversed');
        }
        this.moved.clear();
    }

    public addStyles() {
        const head = this.getRootHead();

        // `appendChild` moves a node that is already in place too, and taking the styles out and
        // putting them back made the browser restyle the page after every batch.
        if (head.lastChild !== this.style) {
            head.appendChild(this.style);
        }
    }

    public hasInitNodes(): boolean {
        return this.initNodes !== null;
    }

    public claimNode(id: number, node: NodeType) {
        this.data.set(id, node);

        if (this.initNodes) {
            const index = this.initNodes.indexOf(node);
            if (index > -1) {
                this.initNodes.splice(index, 1);
            }
        }
    }

    public has(id: number): boolean {
        // Root nodes always exist in real DOM
        if (id === 1 || id === 2 || id === 3) {
            return true;
        }

        return this.data.has(id);
    }
}
