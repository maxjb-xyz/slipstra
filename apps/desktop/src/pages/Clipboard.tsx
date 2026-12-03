import { invoke } from "@tauri-apps/api/core";
import { Check, ClipboardList, Copy, Trash2 } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import type { ClipboardState } from "../types";
import { Card, Empty, Icon, Toggle, TopBar, useAgentChange, when } from "../ui";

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
    const id = setInterval(load, 30000);
    return () => clearInterval(id);
  }, [load]);
  useAgentChange(load);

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
            <Icon icon={Trash2} size={14} />
            Clear history
          </button>
        )}
      </TopBar>
      <div className="page">
        {error && <div className="banner danger">{error}</div>}
        <Card>
          <div className="setting-row">
            <div>
              <div className="strong">Share my clipboard between my computers</div>
              <div className="muted">
                Copy on one computer, paste on the others. The last 100 copies from the past 7 days
                are kept, encrypted. Passwords copied from a password manager are never kept.
                {state &&
                  !state.available &&
                  " This computer's clipboard isn't available to Slipstra."}
              </div>
            </div>
            {state && (
              <Toggle
                on={state.enabled}
                label="Share my clipboard between my computers"
                onChange={(on) => run("clipboard_sync", { enabled: on })}
              />
            )}
          </div>
        </Card>
        <Card title="History" count={state?.entries.length}>
          {!state ? (
            <Empty>
              <span className="hint-line center">
                <span className="spinner" />
                Loading…
              </span>
            </Empty>
          ) : state.entries.length === 0 ? (
            <Empty icon={ClipboardList} title="Nothing copied yet">
              {state.enabled
                ? "Copy something on any of your computers and it shows up here."
                : "Turn on clipboard sharing above to keep a history here."}
            </Empty>
          ) : (
            <table className="t">
              <thead>
                <tr>
                  <th>Copied</th>
                  <th>From</th>
                  <th>When</th>
                  <th className="shrink" />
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
                    <td className="muted-cell nowrap">{e.value.fromName}</td>
                    <td className="muted-cell nowrap">{when(e.value.at)}</td>
                    <td className="right">
                      <span className="row nowrap" style={{ justifyContent: "flex-end" }}>
                        <button
                          type="button"
                          className="btn-secondary btn-small"
                          onClick={() => run("clipboard_copy", { id: e.id })}
                        >
                          <Icon icon={copied === e.id ? Check : Copy} size={13} />
                          {copied === e.id ? "Copied" : "Copy"}
                        </button>
                        <button
                          type="button"
                          className="btn-ghost btn-small"
                          aria-label="Delete"
                          title="Delete"
                          onClick={() => run("clipboard_delete", { ids: [e.id] })}
                        >
                          <Icon icon={Trash2} size={14} />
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
