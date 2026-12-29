import { AppLocation } from "../../location/AppLocation";
import { CommandType } from "./dom";
import { injects } from "./injects";
import { MapNodes } from "./map_nodes";
import { localName } from "./namespaces";

interface VirtualNode {
    id: number;
    name?: string;
    value?: string;
    attributes?: Map<string, string>;
    children: Array<number>;
}

/// What hydration made of the batch it was given. Also parked on
/// `window.__vertigo_hydration`, which is how a browser test can read it: the wasm boots
/// asynchronously, so there is no reliable moment at which a test could install a shim on
/// `console.log` and still catch the line below.
export interface HydrationReport {
    /// False when the batch carried no `<body>` - hydration could not even start.
    rootFound: boolean;
    matched: number;
    /// Vnodes hydration set out to match: the elements and texts under `<head>`/`<body>`.
    hydratable: number;
    /// Marker comments (`render_value` / `render_list` anchors) and empty texts. The server
    /// strips comments from its output and an empty text leaves no trace in HTML, so these have
    /// nothing to match and are not counted against the score.
    skipped: number;
    /// Every distinct id the batch mentioned, matchable or not.
    total: number;
    /// Server-rendered elements that hydration removed, as nothing in the browser's tree took
    /// them: markup the server sent that the browser threw away. `matched` can't show it - it
    /// counts the browser's vnodes, and those can all find a node while the server's markup
    /// under them goes, f. ex. a "Loading…" text matching the container the server filled
    /// with rows. Texts and the top level of `<head>`/`<body>` are left out, as they are by the
    /// "Removing node" warning: those are the server's formatting whitespace, and the script
    /// and styles vertigo-cli adds.
    discarded: number;
}

declare global {
    interface Window {
        __vertigo_hydration?: HydrationReport;
    }
}

const isElement = (node: Node): node is Element => node.nodeType === Node.ELEMENT_NODE;

export interface Hydration {
    report: HydrationReport;
    /// Puts every node of the batch where the batch has it. To be called once the batch has
    /// created its nodes, in place of applying its inserts - see `HydrationEngine::place`.
    place: () => void;
}

export const hydrate = (commands: Array<CommandType>, nodes: MapNodes, appLocation: AppLocation): Hydration => {
    const engine = new HydrationEngine(commands, nodes, appLocation);
    return { report: engine.hydrate(), place: () => engine.place() };
};

const isNonEmptyText = (vNode: VirtualNode): boolean =>
    vNode.value !== undefined && vNode.value !== "";

class HydrationEngine {
    private nodes: MapNodes;
    private appLocation: AppLocation;
    private virtualNodes: Map<number, VirtualNode>;
    private depth: number = -1;
    private matched: number = 0;
    private discarded: number = 0;

    constructor(commands: Array<CommandType>, nodes: MapNodes, appLocation: AppLocation) {
        this.nodes = nodes;
        this.appLocation = appLocation;
        this.virtualNodes = this.createVirtualNodes(commands);
    }

    public hydrate(): HydrationReport {
        // Start hydration from Body (id=3) and Head (id=2) if needed
        // Usually we care about Body.
        const bodyVNode = this.virtualNodes.get(3);
        const headVNode = this.virtualNodes.get(2);

        if (bodyVNode) {
            this.hydrateNode(3, document.body);

            if (headVNode) {
                this.hydrateNode(2, document.head);
            }
        }

        const report: HydrationReport = {
            rootFound: bodyVNode !== undefined,
            matched: this.matched,
            ...this.countHydratable(),
            total: this.virtualNodes.size,
            discarded: this.discarded,
        };

        if (!bodyVNode) {
            // Nothing to walk from. The caller will go on to build the tree from scratch and
            // drop the server-rendered markup, so say why rather than reporting a bare 0 %.
            console.error(
                "Hydration skipped: the first DOM batch carries no <body> (node id 3), so the " +
                "server-rendered markup cannot be matched and will be replaced. The app flushed " +
                "DOM changes before the root element was built - see `mount` in exports.rs.",
                report,
            );
            this.publish(report);
            return report;
        }

        const percent = report.hydratable === 0
            ? "100.00"
            : (report.matched * 100 / report.hydratable).toFixed(2);

        const summary = `Hydration complete: ${report.matched}/${report.hydratable} matched (${percent}%), ` +
            `${report.discarded} server nodes discarded, ${report.skipped} markers skipped, ` +
            `${report.total} vnodes in batch.`;

        if (report.matched < report.hydratable || report.discarded > 0) {
            console.warn(summary);
        } else {
            console.log(summary);
        }

        this.publish(report);
        return report;
    };

    private publish(report: HydrationReport) {
        try {
            window.__vertigo_hydration = report;
        } catch (_) {
            // Not worth failing a mount over a diagnostic.
        }
    }

    /// Counts what hydration will actually try to match, so the score has a reachable 100 %.
    private countHydratable(): { hydratable: number, skipped: number } {
        let hydratable = 0;
        let skipped = 0;
        const seen = new Set<number>();

        const walk = (id: number, isRoot: boolean) => {
            if (seen.has(id)) {
                return;
            }
            seen.add(id);

            const vNode = this.virtualNodes.get(id);

            // The roots are where the walk starts, not candidates to match.
            if (!isRoot) {
                if (vNode !== undefined && (vNode.name !== undefined || isNonEmptyText(vNode))) {
                    hydratable++;
                } else {
                    // A marker comment: `InsertBefore` records the child id on its parent, but
                    // only `CreateNode` / `CreateText` give a vnode something to match on, and
                    // the server strips comments from its output anyway. Or an empty text,
                    // which the server's HTML has no way to carry. `hydrateNode` skips both,
                    // so they must not count against the score either.
                    skipped++;
                }
            }

            if (!vNode) {
                return;
            }

            for (const childId of vNode.children) {
                walk(childId, false);
            }
        };

        walk(3, true);
        walk(2, true);

        return { hydratable, skipped };
    }

    // Traverse and Match
    private hydrateNode(vNodeId: number, realNode: Node) {
        const vNode = this.virtualNodes.get(vNodeId);
        if (!vNode) return;

        // console.log(`Hydration ${this.depth + 1}: Hydrate node`, vNode, realNode);

        // Match children
        const realChildren = Array.from(realNode.childNodes);
        let realIndex = 0;
        this.depth++;
        let skipTextVNodes = false;

        for (const childVId of vNode.children) {
            const childVNode = this.virtualNodes.get(childVId);
            if (!childVNode) continue;

            // An empty text (`{label}` with `label == ""`) is not in the server's HTML at all.
            // Looking for it would claim - and empty - the next text node instead, deleting
            // every element on the way. Left unclaimed, it is created by the command replay,
            // like a marker comment. It does not end a group of texts either: the server
            // merged the texts around it into one node.
            if (childVNode.value === "") continue;

            // If we are in group of text vnodes, skip them until we find a non-text vnode.
            if (skipTextVNodes && childVNode.value !== undefined) {
                // Deliberately skipped vNodes should be counted as matched
                this.matched++;
                continue;
            } else {
                skipTextVNodes = false;
            }

            // Find a matching real node starting from realIndex
            for (let i = realIndex; i < realChildren.length; i++) {
                const candidate = realChildren[i];
                if (!candidate) continue;

                let isMatch = false;
                if (childVNode.name) {
                    // Element
                    isMatch = this.checkElementMatch(candidate, childVNode);
                } else if (childVNode.value !== undefined) {
                    // Text
                    if (candidate.nodeType === Node.TEXT_NODE) {
                        this.checkTextMatch(candidate, childVNode);
                        isMatch = true;
                        // Start skipping eventual group of text vnodes
                        // as they were probably merged into one on SSR side.
                        skipTextVNodes = true;
                    } else {
                        console.error(`Hydration ${this.depth}: Text node mismatch`, childVNode, candidate);
                    }
                }

                if (isMatch) {
                    this.removeSkippedNodes(realChildren, realIndex, i);
                    this.claimNode(candidate, childVId);
                    this.matched++;

                    // Recurse if element
                    if (childVNode.name) {
                        this.hydrateNode(childVId, candidate);
                    }

                    // Advance realIndex to i + 1 (consume this node)
                    realIndex = i + 1;
                    break;
                }
            }
        }

        // Remove remaining real nodes
        this.removeSkippedNodes(realChildren, realIndex, realChildren.length);
        this.depth--;
    };

    private checkElementMatch(candidate: Node, childVNode: VirtualNode) {
        let isMatch = false;
        // In any case, as `tagName` is in capitals for HTML and as written for SVG and MathML. The
        // namespace needs no look: the parser took it from the parent too, see `namespaces.ts`.
        const wanted = localName(childVNode.name ?? '').toLowerCase();
        if (isElement(candidate) && candidate.tagName.toLowerCase() === wanted) {
            isMatch = true;

            const element = candidate;
            const attributes = childVNode.attributes;

            // Adopting a node means taking on its attributes too, in both directions. The
            // server can have rendered attributes this tree does not have - it renders from
            // the same command stream, but a component is free to draw something different
            // under `is_browser()`, and then a leftover `href` or `disabled` would survive on
            // a node that is otherwise the browser's.
            for (const name of element.getAttributeNames()) {
                // Except `open` of a `<details>`: the browser opens one itself - on a click on its
                // summary, for a fragment, for find-in-page - also before the app takes it over,
                // so it's the reader's, like what they typed into a field
                if ((!attributes || !attributes.has(name))
                    && !(name === 'open' && element.tagName === 'DETAILS')) {
                    element.removeAttribute(name);
                }
            }

            if (attributes) {
                for (const [name, value] of attributes) {
                    if (element.getAttribute(name) !== value) {
                        // console.info(`Hydration ${depth}: Reseting attribute`, element.getAttribute(name), " !== ", value);
                        element.setAttribute(name, value);
                    }
                }
            }
        }
        return isMatch;
    };

    private checkTextMatch(candidate: Node, childVNode: VirtualNode) {
        // For text nodes, we might want to be lenient or exact.
        // Let's assume exact match or at least non-empty.
        // Often text nodes might have whitespace differences.
        // For now, let's just check if it's a text node.
        // Checking content might be safer.
        if (candidate.textContent?.replace('\n', ' ').trim() !== childVNode.value?.replace('\n', ' ').trim()) {
            // console.debug(`Hydration ${depth}: Joint text`, childVNode, candidate);
            candidate.textContent = childVNode.value || "";
        }
    };

    // Claim node and run injects
    private claimNode(candidate: Node, childVId: number) {
        if (candidate instanceof Element || candidate instanceof Comment || candidate instanceof Text) {
            this.nodes.claimNode(childVId, candidate);

            // Run injects
            if (candidate instanceof Element) {
                injects(candidate, this.appLocation);
            }
        }
    }

    /// Puts every node of the batch where the batch has it, once the batch has created them,
    /// and moves a node only when it isn't there already.
    ///
    /// Applying the batch's inserts one by one would move every adopted node - an insert takes a
    /// node out of the document and puts it back even when it goes right where it was, and a
    /// node that leaves the document loses its focus, its scroll position, its iframe's page.
    /// They would move even in a page that matched perfectly: the server leaves out the marker
    /// comments, so a marker appended to its parent lands behind the nodes after it, and the
    /// inserts that follow move them around it.
    ///
    /// Here the nodes the server sent are where hydration found them, in the order of the
    /// batch, and nothing else is left in a parent hydration went through - so the nodes it
    /// adopted are passed over, and only the new ones, markers and whatever didn't match, are
    /// inserted.
    public place() {
        // Children before their parents - the batch creates a parent before its children - so
        // a subtree the browser builds is put together before it goes into the document, once.
        for (const vNode of [...this.virtualNodes.values()].reverse()) {
            const parent = this.nodes.getAnyOption(vNode.id);
            if (!parent) {
                continue;
            }

            // Hydration doesn't go into `<html>`, so it still has the server's whitespace between
            // `<head>` and `<body>`, and `<body>` would be moved past it. There a child that is in
            // place already stays, and only the ones that aren't, like the marker of a
            // `render_value` that renders `<body>`, go in after the child before them.
            const keepInPlace = vNode.id === 1;

            let next = parent.firstChild;
            for (const childId of vNode.children) {
                // A node that is missing failed to be created, which the batch reported already.
                const child = this.nodes.getAnyOption(childId);
                if (!child) {
                    continue;
                }
                if (child === next || (keepInPlace && child.parentNode === parent)) {
                    next = child.nextSibling;
                } else {
                    parent.insertBefore(child, next);
                }
            }
        }
    }

    // Remove nodes skipped during matching
    private removeSkippedNodes(realChildren: ChildNode[], realIndex: number, i: number) {
        for (let j = realIndex; j < i; j++) {
            const nodeToRemove = realChildren[j];
            if (nodeToRemove) {
                if (this.depth !== 0 && nodeToRemove.nodeType !== Node.TEXT_NODE) {
                    console.warn(`Hydration ${this.depth}: Removing node`, nodeToRemove);
                    this.discarded++;
                }
                nodeToRemove.remove();
            }
        }
    }

    private createVirtualNodes(commands: Array<CommandType>): Map<number, VirtualNode> {
        const virtualNodes = new Map<number, VirtualNode>();

        // Helper to get or create a virtual node
        const getVNode = (id: number): VirtualNode => {
            let node = virtualNodes.get(id);
            if (!node) {
                node = { id, children: [] };
                virtualNodes.set(id, node);
            }
            return node;
        };

        // The node each child is in. Without it, finding a child meant searching every node's
        // children, on every insert - quadratic in the size of the page.
        const parentOf = new Map<number, VirtualNode>();

        // Unlink a child from where it currently sits. The server does the same when it replays
        // the stream (`AllElements::insert_before` calls `remove_from_parent`); without it a
        // node that moves between parents shows up under both, and the matcher trips over the
        // copy that is not there.
        const unlink = (childId: number) => {
            const parent = parentOf.get(childId);
            if (parent) {
                parent.children.splice(parent.children.indexOf(childId), 1);
                parentOf.delete(childId);
            }
        };

        const remove = (id: number) => {
            unlink(id);
            virtualNodes.delete(id);
        };

        // Build Virtual Tree from Commands
        for (const command of commands) {
            if ('CreateNode' in command) {
                const node = getVNode(command.CreateNode.id);
                node.name = command.CreateNode.name;
            } else if ('CreateText' in command) {
                const node = getVNode(command.CreateText.id);
                node.value = command.CreateText.value;
            } else if ('UpdateText' in command) {
                // The text a node ends the batch with is what the server rendered, and so what
                // `checkTextMatch` has to compare against. `CreateText` can carry a stale value:
                // a `Computed` read while a transaction is open returns its cached value, so
                // `DomText::patched` can bake in the old string and correct it right after.
                const node = getVNode(command.UpdateText.id);
                node.value = command.UpdateText.value;
            } else if ('InsertBefore' in command) {
                const parent = getVNode(command.InsertBefore.parent);
                const children = parent.children;
                const childId = command.InsertBefore.child;
                const refId = command.InsertBefore.ref_id;

                unlink(childId);
                parentOf.set(childId, parent);

                if (refId === null) {
                    children.push(childId);
                } else {
                    // `render_value` puts its content in front of its marker as soon as the marker
                    // is appended, so the ref is most often the last child: look there before
                    // searching, or a list of them is searched from the front for every row.
                    const last = children.length - 1;
                    const index = children[last] === refId ? last : children.indexOf(refId);
                    if (index !== -1) {
                        children.splice(index, 0, childId);
                    } else {
                        console.warn(`Hydration: ref_id ${refId} not found in parent ${command.InsertBefore.parent}`);
                        children.push(childId);
                    }
                }
            } else if ('SetAttr' in command) {
                const node = getVNode(command.SetAttr.id);
                if (!node.attributes) {
                    node.attributes = new Map();
                }
                node.attributes.set(command.SetAttr.name, command.SetAttr.value);
            } else if ('RemoveAttr' in command) {
                virtualNodes.get(command.RemoveAttr.id)?.attributes?.delete(command.RemoveAttr.name);
            } else if ('RemoveNode' in command) {
                remove(command.RemoveNode.id);
            } else if ('RemoveText' in command) {
                remove(command.RemoveText.id);
            } else if ('RemoveComment' in command) {
                remove(command.RemoveComment.id);
            }
        }

        return virtualNodes;
    };
}
