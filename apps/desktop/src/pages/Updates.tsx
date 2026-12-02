import { invoke } from "@tauri-apps/api/core";
import { useState } from "react";
import type { Shared } from "../App";
import type { AppUpdate, TimelineEntry } from "../types";
import { Card, Empty, Icon, Status, Tile, TopBar } from "../ui";

/** Updates for the person's apps. Each one checks the app still opens and goes back if not. */
export function Updates({ shared }: { shared: Shared }) {
  const [working, setWorking] = useState<string | null>(null);
  const [results, setResults] = useState<Record<string, { ok: boolean; text: string }>>({});
  const updates = shared.updates;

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
              ? { ok: true, text: "Updated" }
              : { ok: false, text: `Put back: ${entry.error ?? "the update failed"}` },
        }));
      } catch (e) {
        setResults((r) => ({ ...r, [u.app]: { ok: false, text: String(e) } }));
      }
    }
    setWorking(null);
    shared.reloadUpdates();
  }

  const pending = (updates ?? []).filter((u) => !results[u.app]?.ok);
  return (
    <>
      <TopBar title="Updates">
        <button
          type="button"
          className="btn-secondary"
          onClick={shared.reloadUpdates}
          disabled={working !== null}
        >
          Check again
        </button>
        <button
          type="button"
          className="btn-primary"
          disabled={working !== null || pending.length === 0}
          onClick={() => update(pending)}
        >
          <Icon name="download" size={14} />
          Update all
        </button>
      </TopBar>
      <div className="page">
        <Card title="App updates" count={updates?.length}>
          {updates === null ? (
            <Empty>Asking your package managers…</Empty>
          ) : updates.length === 0 && Object.keys(results).length === 0 ? (
            <Empty>Your apps are up to date.</Empty>
          ) : (
            <table className="t">
              <thead>
                <tr>
                  <th>Name</th>
                  <th>Installed</th>
                  <th>Available</th>
                  <th>From</th>
                  <th>If it won't open</th>
                  <th className="right">Status</th>
                </tr>
              </thead>
              <tbody>
                {updates.map((u) => {
                  const r = results[u.app];
                  return (
                    <tr key={u.app}>
                      <td>
                        <span className="name-cell">
                          <Tile name={u.name} />
                          {u.name}
                        </span>
                      </td>
                      <td className="mono">{u.current ?? "?"}</td>
                      <td className="mono">{u.latest ?? "?"}</td>
                      <td className="muted-cell">{u.manager}</td>
                      <td className="muted-cell">
                        {u.canRollBack ? "Goes back" : "Can't go back"}
                      </td>
                      <td className="right">
                        {working === u.app ? (
                          <Status tone="warn">Updating…</Status>
                        ) : r ? (
                          <Status tone={r.ok ? "ok" : "off"}>{r.text}</Status>
                        ) : (
                          <button
                            type="button"
                            className="btn-secondary btn-small"
                            disabled={working !== null}
                            onClick={() => update([u])}
                          >
                            Update
                          </button>
                        )}
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          )}
          <div className="card-foot">
            Before each update Slipstra notes the version you have, then opens the app to check it
            still works. If it doesn't, the old version goes back. The Timeline can undo any update.
          </div>
        </Card>
      </div>
    </>
  );
}
