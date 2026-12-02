import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useState } from "react";
import type { ClipboardState } from "../types";

/** Clipboard history shared between the person's computers. */
export function Clipboard() {
  const [state, setState] = useState<ClipboardState | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [copied, setCopied] = useState<string | null>(null);

  const load = useCallback(() => {
    invoke<ClipboardState>("clipboard").then(
      (s) => {
        setState(s);
        setError(null);
      },
      (e) => setError(String(e)),
    );
  }, []);

  useEffect(() => {
    load();
    const id = setInterval(load, 3000);
    return () => clearInterval(id);
  }, [load]);

  async function run(cmd: string, args: Record<string, unknown>) {
    setError(null);
    try {
      await invoke(cmd, args);
      if (cmd === "clipboard_copy") setCopied(args.id as string);
      load();
    } catch (e) {
      setError(String(e));
    }
  }

  if (!state) {
    return (
      <section className="panel">
        <p className="muted">{error ?? "Loading…"}</p>
      </section>
    );
  }

  return (
    <>
      <section className="panel">
        <h2>Clipboard sync</h2>
        <p className="muted">
          When it's on, text you copy on one computer can be pasted on the others, and the last 100
          copies from the past 7 days are kept here, encrypted. Copies a password manager marks as
          private are never kept.
        </p>
        <label className="toggle">
          <input
            type="checkbox"
            checked={state.enabled}
            onChange={(e) => run("clipboard_sync", { enabled: e.target.checked })}
          />{" "}
          Sync my clipboard between my computers
        </label>
        {!state.available && (
          <p className="muted">This computer's clipboard isn't available to Slipstra.</p>
        )}
        {error && <p className="error">{error}</p>}
      </section>
      <section className="panel">
        <h2>History</h2>
        {state.entries.length === 0 && <p className="muted">Nothing copied yet.</p>}
        <ul className="list devices">
          {state.entries.map((e) => (
            <li key={e.id}>
              <div className="clip">
                {e.value.kind === "image" ? (
                  <Picture id={e.id} width={e.value.width} height={e.value.height} />
                ) : (
                  <span className="clip-text">{e.value.text}</span>
                )}
                <span className="muted">
                  {e.value.fromName} · {new Date(e.value.at).toLocaleString()}
                </span>
              </div>
              <div className="row">
                <button
                  type="button"
                  className="btn-secondary"
                  onClick={() => run("clipboard_copy", { id: e.id })}
                >
                  {copied === e.id ? "Copied" : "Copy"}
                </button>
                <button
                  type="button"
                  className="btn-secondary"
                  onClick={() => run("clipboard_delete", { ids: [e.id] })}
                >
                  Delete
                </button>
              </div>
            </li>
          ))}
        </ul>
        {state.entries.length > 0 && (
          <button
            type="button"
            className="btn-secondary"
            onClick={() => run("clipboard_delete", { ids: [] })}
          >
            Clear history on all computers
          </button>
        )}
      </section>
    </>
  );
}

/** An image entry, loaded when shown. */
function Picture({ id, width, height }: { id: string; width?: number; height?: number }) {
  const [src, setSrc] = useState<string | null>(null);
  const [failed, setFailed] = useState(false);

  useEffect(() => {
    invoke<string>("clipboard_image", { id }).then(setSrc, () => setFailed(true));
  }, [id]);

  const size = width && height ? `${width}×${height}` : "Image";
  if (failed) return <span className="muted">{size} (couldn't load)</span>;
  if (!src) return <span className="muted">{size}…</span>;
  return <img className="clip-image" src={src} alt={`Copied image, ${size}`} />;
}
