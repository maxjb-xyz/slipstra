import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useState } from "react";
import type { AppUpdate, TimelineEntry } from "../types";

/** Updates for the person's apps. Each one checks the app still opens and goes back if not. */
export function Updates() {
  const [updates, setUpdates] = useState<AppUpdate[] | null>(null);
  const [working, setWorking] = useState<string | null>(null);
  const [results, setResults] = useState<Record<string, string>>({});
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(() => {
    setError(null);
    invoke<AppUpdate[]>("app_updates").then(setUpdates, (e) => setError(String(e)));
  }, []);
  useEffect(load, [load]);

  async function update(list: AppUpdate[]) {
    for (const u of list) {
      setWorking(u.app);
      try {
        const entry = await invoke<TimelineEntry & { error?: string }>("update_app", {
          app: u.app,
        });
        setResults((r) => ({
          ...r,
          [u.app]:
            entry.kind === "applied"
              ? "Updated"
              : `Put back to the version it had: ${entry.error ?? "the update failed"}`,
        }));
      } catch (e) {
        setResults((r) => ({ ...r, [u.app]: String(e) }));
      }
    }
    setWorking(null);
    load();
  }

  if (error) {
    return (
      <section className="panel">
        <p className="error">{error}</p>
      </section>
    );
  }
  if (!updates) {
    return (
      <section className="panel">
        <p className="muted">Asking your package managers…</p>
      </section>
    );
  }
  const done = Object.entries(results);
  return (
    <section className="panel">
      <p className="muted">
        Before each update Slipstra notes the version you have. After it, the app is opened to check
        it still works, and if it doesn't, it goes back. The Timeline can undo any update.
      </p>
      {updates.length === 0 && <p>Your apps are up to date.</p>}
      {updates.length > 0 && (
        <>
          <ul className="list share">
            {updates.map((u) => (
              <li key={u.app}>
                <div>
                  {u.name}{" "}
                  <span className="muted">
                    {u.current ?? "?"} to {u.latest ?? "?"}
                    {u.canRollBack ? "" : " (Homebrew can't go back)"}
                  </span>
                </div>
                <button
                  type="button"
                  className="btn-secondary"
                  disabled={working !== null}
                  onClick={() => update([u])}
                >
                  {working === u.app ? "Updating…" : "Update"}
                </button>
              </li>
            ))}
          </ul>
          <button
            type="button"
            className="btn-primary"
            disabled={working !== null}
            onClick={() => update(updates)}
          >
            Update all
          </button>
        </>
      )}
      {done.length > 0 && (
        <ul className="list">
          {done.map(([app, text]) => (
            <li key={app}>
              {app}: {text}
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}
