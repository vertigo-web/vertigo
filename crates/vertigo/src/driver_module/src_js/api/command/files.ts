// Files picked in the page, kept here for wasm under numbers of their own: their content never
// goes to wasm, a form sends it, whole or in slices (`FormBody` in Rust, `upload.ts`). A file
// stays until wasm drops the last handle to it (`BrowserFile`).

export type FileInfo = {
    id: number,
    name: string,
    size: number,
    mime: string,
};

export type FormPart = {
    Text: {
        name: string,
        value: string,
    }
} | {
    File: {
        name: string,
        file: number,
        start: number | null,
        end: number | null,
    }
};

export class BrowserFiles {
    private readonly files: Map<number, File> = new Map();
    private nextId: number = 1;

    /// The files picked into `node`, a file input, kept for wasm. None of anything else.
    public of(node: unknown): Array<FileInfo> {
        if (!(node instanceof HTMLInputElement) || node.files === null) {
            return [];
        }

        return Array.from(node.files, (file) => this.keep(file));
    }

    public keep(file: File): FileInfo {
        const id = this.nextId;
        this.nextId += 1;
        this.files.set(id, file);
        return { id, name: file.name, size: file.size, mime: file.type };
    }

    public release(id: number): void {
        this.files.delete(id);
    }

    public get(id: number): File | undefined {
        return this.files.get(id);
    }
}
