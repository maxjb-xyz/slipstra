import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useState } from "react";
import type { ClipboardState } from "../types";
import { Card, Empty, Toggle, TopBar, when } from "../ui";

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

  return (
    <>
      <TopBar title="Clipboard">
        {state && state.entries.length > 0 && (
          <button
            type="button"
            className="btn-secondary"
            onClick={() => run("clipboard_delete", { ids: [] })}
          >
            Clear on all computers
          </button>
        )}
      </TopBar>
      <div className="page">
        {error && <div className="banner danger">{error}</div>}
        <Card
          title="Clipboard sync"
          actions={
            state && (
              <Toggle
                on={state.enabled}
                label="Sync my clipboard between my computers"
                onChange={(on) => run("clipboard_sync", { enabled: on })}
              />
            )
          }
        >
          <div className="card-body muted">
            When it's on, text and pictures you copy on one computer can be pasted on the others,
            and the last 100 copies from the past 7 days are kept here, encrypted. Copies a password
            manager marks as private are never kept.
            {state && !state.available && " This computer's clipboard isn't available to Slipstra."}
          </div>
        </Card>
        <Card title="History" count={state?.entries.length}>
          {!state ? (
            <Empty>Loading…</Empty>
          ) : state.entries.length === 0 ? (
            <Empty>Nothing copied yet.</Empty>
          ) : (
            <table className="t">
              <thead>
                <tr>
                  <th>Copied</th>
                  <th>From</th>
                  <th>When</th>
                  <th className="right" />
                </tr>
              </thead>
              <tbody>
                {state.entries.map((e) => (
                  <tr key={e.id}>
                    <td style={{ maxWidth: 420 }}>
                      {e.value.kind === "image" ? (
                        <Picture id={e.id} width={e.value.width} height={e.value.height} />
                      ) : (
                        <span className="clip-text">{e.value.text}</span>
                      )}
                    </td>
                    <td className="muted-cell">{e.value.fromName}</td>
                    <td className="muted-cell">{when(e.value.at)}</td>
                    <td className="right">
                      <span className="row" style={{ justifyContent: "flex-end" }}>
                        <button
                          type="button"
                          className="btn-secondary btn-small"
                          onClick={() => run("clipboard_copy", { id: e.id })}
                        >
                          {copied === e.id ? "Copied" : "Copy"}
                        </button>
                        <button
                          type="button"
                          className="btn-secondary btn-small"
                          onClick={() => run("clipboard_delete", { ids: [e.id] })}
                        >
                          Delete
                        </button>
                      </span>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </Card>
      </div>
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
