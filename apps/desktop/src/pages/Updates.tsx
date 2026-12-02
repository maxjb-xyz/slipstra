import { invoke } from "@tauri-apps/api/core";
import { CircleCheck, Download, RefreshCw, ShieldCheck } from "lucide-react";
import { useState } from "react";
import type { Shared } from "../App";
import type { AppUpdate, TimelineEntry } from "../types";
import { AppIcon, Card, Empty, Icon, Status, TopBar } from "../ui";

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
          <Icon icon={RefreshCw} size={14} />
          Check again
        </button>
        <button
          type="button"
          className="btn-primary"
          disabled={working !== null || pending.length === 0}
          onClick={() => update(pending)}
        >
          <Icon icon={Download} size={14} />
          {pending.length ? `Update all ${pending.length}` : "Update all"}
        </button>
      </TopBar>
      <div className="page">
        <Card title="App updates" count={updates?.length}>
          {updates === null ? (
            <Empty>
              <span className="hint-line center">
                <span className="spinner" />
                Asking your package managers…
              </span>
            </Empty>
          ) : updates.length === 0 && Object.keys(results).length === 0 ? (
            <Empty icon={CircleCheck} title="Your apps are up to date">
              Slipstra checks Homebrew, winget and your other package managers for you.
            </Empty>
          ) : (
            <table className="t">
              <thead>
                <tr>
                  <th>Name</th>
                  <th>Version</th>
                  <th>From</th>
                  <th>Safety net</th>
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
                          <AppIcon id={u.app} name={u.name} />
                          {u.name}
                        </span>
                      </td>
                      <td className="mono nowrap">
                        {u.current ?? "?"} <span className="faint">→</span>{" "}
                        <span className="new-version">{u.latest ?? "?"}</span>
                      </td>
                      <td className="muted-cell">{u.manager}</td>
                      <td className="muted-cell nowrap">
                        {u.canRollBack ? "Rolls back if it breaks" : "Can't roll back"}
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
            <span className="hint-line">
              <Icon icon={ShieldCheck} size={14} />
              Before each update Slipstra notes the version you have, then opens the app to check it
              still works. If it doesn't, the old version goes back. The Timeline can undo any
              update.
            </span>
          </div>
        </Card>
      </div>
    </>
  );
}
