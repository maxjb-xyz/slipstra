/**
 * Streaming readers for the package indexes. A Worker has 128 MB of memory and some indexes
 * are tens of megabytes once unpacked (Homebrew's formula list, the AUR's package list,
 * Flathub's AppStream), so nothing here holds a whole index: each reader yields one record
 * at a time and keeps only the record it is reading.
 */

export type Chunks = AsyncIterable<string>;

/** Text from a byte stream, gunzipped first when `gzip` is set. */
export async function* text(body: ReadableStream<Uint8Array>, gzip = false): Chunks {
  const stream = gzip ? body.pipeThrough(new DecompressionStream("gzip")) : body;
  const reader = stream.pipeThrough(new TextDecoderStream()).getReader();
  for (;;) {
    const { done, value } = await reader.read();
    if (done) return;
    if (value) yield value;
  }
}

/** Bytes from a byte stream, gunzipped first when `gzip` is set. */
export async function* bytes(
  body: ReadableStream<Uint8Array>,
  gzip = false,
): AsyncIterable<Uint8Array> {
  const stream = gzip ? body.pipeThrough(new DecompressionStream("gzip")) : body;
  const reader = stream.getReader();
  for (;;) {
    const { done, value } = await reader.read();
    if (done) return;
    if (value) yield value;
  }
}

/**
 * Each object in a JSON document's top-level array, parsed one at a time. Strings may hold
 * braces and escaped quotes; both are handled. Anything that isn't an object at the top
 * level of the array is skipped.
 */
export async function* jsonArrayObjects(chunks: Chunks): AsyncIterable<Record<string, unknown>> {
  let depth = 0;
  let inString = false;
  let escaped = false;
  let started = false;
  let ended = false;
  let current = "";
  for await (const chunk of chunks) {
    let from = -1;
    for (let i = 0; i < chunk.length; i++) {
      const c = chunk[i];
      if (inString) {
        if (escaped) escaped = false;
        else if (c === "\\") escaped = true;
        else if (c === '"') inString = false;
        continue;
      }
      if (c === '"') {
        inString = true;
      } else if (c === "[" || c === "{") {
        if (!started) {
          if (c !== "[") throw new Error("expected a JSON array");
          started = true;
          continue;
        }
        if (depth === 0 && c === "{") from = i;
        depth++;
      } else if (c === "]" || c === "}") {
        if (depth === 0) {
          ended = started;
          continue;
        }
        depth--;
        if (depth === 0 && c === "}") {
          current += chunk.slice(from === -1 ? 0 : from, i + 1);
          from = -1;
          yield JSON.parse(current) as Record<string, unknown>;
          current = "";
        }
      }
    }
    if (depth > 0) current += chunk.slice(from === -1 ? 0 : from);
  }
  if (!ended || depth !== 0 || inString) throw new Error("the JSON array ended early");
}

/**
 * The text of each `<tag …>…</tag>` element, in order, from an XML document. Meant for flat
 * lists of records such as AppStream's `<component>`s, which don't nest in each other.
 */
export async function* xmlElements(chunks: Chunks, tag: string): AsyncIterable<string> {
  const open = new RegExp(`<${tag}[\\s>]`);
  const close = `</${tag}>`;
  let buf = "";
  for await (const chunk of chunks) {
    buf += chunk;
    for (;;) {
      const start = buf.search(open);
      if (start === -1) {
        // Keep a tail in case an opening tag is split across chunks.
        buf = buf.slice(-(tag.length + 2));
        break;
      }
      const end = buf.indexOf(close, start);
      if (end === -1) {
        buf = buf.slice(start);
        break;
      }
      yield buf.slice(start, end + close.length);
      buf = buf.slice(end + close.length);
    }
  }
}

/** One file in a tar archive. */
export interface TarFile {
  name: string;
  data: Uint8Array;
}

const BLOCK = 512;

function tarString(block: Uint8Array, from: number, len: number): string {
  let end = from;
  while (end < from + len && block[end] !== 0) end++;
  return new TextDecoder().decode(block.subarray(from, end));
}

/**
 * The regular files in a tar archive, read block by block. Handles the ustar name prefix
 * and GNU long names (`././@LongLink`), which pacman's databases don't use but other tars do.
 */
export async function* tarFiles(chunks: AsyncIterable<Uint8Array>): AsyncIterable<TarFile> {
  let buf = new Uint8Array(0);
  let longName: string | null = null;
  const take = (n: number): Uint8Array => {
    const out = buf.subarray(0, n);
    buf = buf.subarray(n);
    return out;
  };
  let pending: { name: string; size: number; type: string } | null = null;
  for await (const chunk of chunks) {
    const merged = new Uint8Array(buf.length + chunk.length);
    merged.set(buf);
    merged.set(chunk, buf.length);
    buf = merged;
    for (;;) {
      if (!pending) {
        if (buf.length < BLOCK) break;
        const header = take(BLOCK);
        if (header.every((b) => b === 0)) continue;
        const size = Number.parseInt(tarString(header, 124, 12).trim() || "0", 8);
        const type = String.fromCharCode(header[156] ?? 0);
        const prefix = tarString(header, 345, 155);
        const base = tarString(header, 0, 100);
        const name: string = longName ?? (prefix ? `${prefix}/${base}` : base);
        longName = null;
        pending = { name, size, type };
      }
      const padded: number = Math.ceil(pending.size / BLOCK) * BLOCK;
      if (buf.length < padded) break;
      const body: Uint8Array = take(padded).slice(0, pending.size);
      const p = pending;
      pending = null;
      if (p.type === "L") {
        longName = new TextDecoder().decode(body).replace(/\0.*$/s, "");
      } else if (p.type === "0" || p.type === "\0") {
        yield { name: p.name, data: body };
      }
    }
  }
  if (pending) throw new Error("the tar archive ended early");
}
