// Reader for the flat DOM command format.
//
// The format is defined and documented in `crates/vertigo/src/dev/command_wire.rs`, which
// also holds the encoder and the round-trip tests. This file has to agree with it byte for
// byte; `dom_wire.test.ts` checks that against a fixture produced by that encoder.
//
//   blob     := dict commands
//   dict     := count:varint (len:varint utf8*)*
//   commands := (tag:u8 field*)*            -- to the end of the buffer
//
// Element and attribute names live in the dictionary and are referenced by index, so a name
// is decoded once per batch rather than once per command.

import { CommandType } from "./dom";
import { decoder } from "../../../text";

export const Tag = {
    CreateNode: 1,
    CreateText: 2,
    UpdateText: 3,
    SetAttr: 4,
    RemoveAttr: 5,
    RemoveNode: 6,
    RemoveText: 7,
    InsertBefore: 8,
    InsertCss: 9,
    CreateComment: 10,
    RemoveComment: 11,
    CallbackAdd: 12,
    CallbackRemove: 13,
    CanvasDraw: 14,
    WebGl: 15,
    WebGpu: 16,
} as const;


export class CommandCursor {
    constructor(private readonly bytes: Uint8Array, private at: number = 0) {}

    // Another cursor at the same place, to read ahead with.
    public copy(): CommandCursor {
        return new CommandCursor(this.bytes, this.at);
    }

    public isEmpty(): boolean {
        return this.at >= this.bytes.length;
    }

    public where(): string {
        return `offset ${this.at} of ${this.bytes.length}`;
    }

    public byte(): number {
        const value = this.bytes[this.at];

        if (value === undefined) {
            throw new Error("dom command: buffer ended early");
        }

        this.at += 1;
        return value;
    }

    // LEB128. Built with multiplication rather than `<<`, which in JavaScript is a 32-bit
    // operation and would wrap on ids past four billion.
    public varint(): number {
        let value = 0;
        let scale = 1;

        while (true) {
            const byte = this.byte();
            value += (byte & 0x7f) * scale;

            if ((byte & 0x80) === 0) {
                return value;
            }

            scale *= 128;
        }
    }

    public string(): string {
        return decoder.decode(this.bytesView());
    }

    // Bytes with their length in front, as a view into the batch: good only while the batch is.
    public bytesView(): Uint8Array {
        const start = this.skipBytes();
        // `subarray`, not `slice`: whoever keeps them copies them.
        return this.bytes.subarray(start, this.at);
    }

    // Moves past bytes with their length in front, or a string. Returns where they start.
    public skipBytes(): number {
        const length = this.varint();
        const start = this.at;

        if (start + length > this.bytes.length) {
            throw new Error("dom command: bytes run past the end of the buffer");
        }

        this.at = start + length;
        return start;
    }

    public name(names: Array<string>): string {
        const position = this.varint();
        const value = names[position];

        if (value === undefined) {
            throw new Error(`dom command: name index ${position} is not in the dictionary`);
        }

        return value;
    }

    // 0 means "no reference node" - see NO_ID in command_wire.rs.
    public optionalId(): number | null {
        const id = this.varint();
        return id === 0 ? null : id;
    }
}

export const readNames = (cursor: CommandCursor): Array<string> => {
    const count = cursor.varint();
    const names: Array<string> = [];

    for (let index = 0; index < count; index++) {
        names.push(cursor.string());
    }

    return names;
};

// How one field is read off the stream, and how it's passed over unread.
type Field = {
    read: (cursor: CommandCursor, names: Array<string>) => number | string | Uint8Array | null,
    skip: (cursor: CommandCursor) => void,
};

const skipVarint = (cursor: CommandCursor) => cursor.varint();
const skipBytes = (cursor: CommandCursor) => cursor.skipBytes();

const VARINT: Field = { read: (cursor) => cursor.varint(), skip: skipVarint };
const STRING: Field = { read: (cursor) => cursor.string(), skip: skipBytes };
const NAME: Field = { read: (cursor, names) => cursor.name(names), skip: skipVarint };
const OPTIONAL_ID: Field = { read: (cursor) => cursor.optionalId(), skip: skipVarint };
const SELECTOR: Field = {
    read: (cursor) => cursor.byte() === 0 ? null : cursor.string(),
    skip: (cursor) => cursor.byte() === 0 ? null : cursor.skipBytes(),
};
const BYTES: Field = { read: (cursor) => cursor.bytesView().slice(), skip: skipBytes };

type Spec = readonly [string, ReadonlyArray<readonly [string, Field]>];

// The variant key and ordered fields for each tag.
//
// Field order is load-bearing twice over: it is the order the bytes arrive in, and it is the
// order the keys are written in. `dom_wire.test.ts` compares decoded commands with
// `JSON.stringify`, which is key-order sensitive, so a reordering here fails there.
//
// Only `skipFields` and the object-form builder below read this. The hot applier in `dom.ts`
// keeps its own switch over the same tags and never allocates a command object.
const SPEC: Record<number, Spec> = {
    [Tag.CreateNode]: ['CreateNode', [['id', VARINT], ['name', NAME]]],
    [Tag.CreateText]: ['CreateText', [['id', VARINT], ['value', STRING]]],
    [Tag.UpdateText]: ['UpdateText', [['id', VARINT], ['value', STRING]]],
    [Tag.SetAttr]: ['SetAttr', [['id', VARINT], ['name', NAME], ['value', STRING]]],
    [Tag.RemoveAttr]: ['RemoveAttr', [['id', VARINT], ['name', NAME]]],
    [Tag.RemoveNode]: ['RemoveNode', [['id', VARINT]]],
    [Tag.RemoveText]: ['RemoveText', [['id', VARINT]]],
    [Tag.InsertBefore]: ['InsertBefore', [['parent', VARINT], ['child', VARINT], ['ref_id', OPTIONAL_ID]]],
    [Tag.InsertCss]: ['InsertCss', [['selector', SELECTOR], ['value', STRING]]],
    [Tag.CreateComment]: ['CreateComment', [['id', VARINT], ['value', STRING]]],
    [Tag.RemoveComment]: ['RemoveComment', [['id', VARINT]]],
    [Tag.CallbackAdd]: ['CallbackAdd', [['id', VARINT], ['event_name', STRING], ['callback_id', VARINT]]],
    [Tag.CallbackRemove]: ['CallbackRemove', [['id', VARINT], ['event_name', STRING], ['callback_id', VARINT]]],
    [Tag.CanvasDraw]: ['CanvasDraw', [['id', VARINT], ['drawing', BYTES]]],
    [Tag.WebGl]: ['WebGl', [['id', VARINT], ['commands', BYTES]]],
    [Tag.WebGpu]: ['WebGpu', [['id', VARINT], ['commands', BYTES]]],
};

const specOf = (tag: number): Spec => {
    const spec = SPEC[tag];

    if (spec === undefined) {
        throw new Error(`dom command: unknown tag ${tag}`);
    }

    return spec;
};

// Moves past the fields of a command, for a reader that looks for a few commands only.
export const skipFields = (cursor: CommandCursor, tag: number) => {
    for (const [, field] of specOf(tag)[1]) {
        field.skip(cursor);
    }
};

// Object form of the stream, for hydration - which runs on the first flush only and wants to
// look at the commands before they are applied. The hot path in `dom.ts` never builds these.
export const decodeCommands = (bytes: Uint8Array): Array<CommandType> => {
    const cursor = new CommandCursor(bytes);
    const names = readNames(cursor);
    const commands: Array<CommandType> = [];

    while (!cursor.isEmpty()) {
        const [key, fields] = specOf(cursor.byte());
        const body: Record<string, unknown> = {};

        for (const [name, field] of fields) {
            body[name] = field.read(cursor, names);
        }

        // The fields `SPEC` reads for `key` are the ones its command has, which the types can't follow.
        // eslint-disable-next-line @typescript-eslint/consistent-type-assertions -- see above
        commands.push({ [key]: body } as CommandType);
    }

    return commands;
};
