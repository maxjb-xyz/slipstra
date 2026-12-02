import { invoke } from "@tauri-apps/api/core";
import { Fragment, useCallback, useEffect, useState } from "react";
import { sentence } from "../text";
import type { Outcome, TimelineEntry } from "../types";
import { Card, Empty, Icon, Status, Tag, TopBar, when } from "../ui";

export const SOURCE_LABEL: Record<string, string> = {
  cli: "command line",
  desktop: "this app",
  sync: "sync",
  move: "move",
  update: "app update",
  setup: "shared setup",
  undo: "undo",
};

const NOUN: Record<string, [string, string]> = {
  app: ["App", "Apps"],
  setting: ["Setting", "Settings"],
  extension: ["Extension", "Extensions"],
  look: ["Look", "Look"],
  app_config: ["App setting", "App settings"],
  dev: ["Dev tool", "Dev tools"],
  file: ["File", "Files"],
  font: ["Font", "Fonts"],
  game_save: ["Game save", "Game saves"],
};

/** A short name for what an entry did, like "Settings synced" or "App updated". */
export function entryTitle(e: TimelineEntry): string {
  if (e.kind === "undo" || e.kind === "undo_incomplete") return "Change undone";
  if (e.kind === "rolled_back") return "Change put back";
  if (e.source === "update") return "App updated";
  if (e.source === "move") return "Moved to this computer";
  if (e.source === "setup") return "Shared setup tried";
  const done = e.steps.filter((s) => s.outcome.status !== "skipped");
  const cats = new Set(done.map((s) => s.item.category));
  const verb = e.source === "sync" ? "synced" : "changed";
  if (cats.size === 1) {
    const [one, many] = NOUN[[...cats][0] ?? ""] ?? ["Item", "Items"];
    return `${done.length === 1 ? one : many} ${verb}`;
  }
  return e.source === "sync" ? "Synced" : "Changed here";
}

function outcomeText(o: Outcome): string {
  switch (o.status) {
    case "done":
      return "Done";
    case "restored":
      return "Put back";
    case "not_run":
      return "Not run";
    case "skipped":
      return o.reason;
    case "failed":
      return o.error;
    case "restore_failed":
      return `Couldn't put back: ${o.error}`;
  }
}

const TONE: Record<Outcome["status"], "ok" | "warn" | "off" | "idle"> = {
  done: "ok",
  restored: "idle",
  not_run: "idle",
  skipped: "idle",
  failed: "off",
  restore_failed: "off",
};

/** Every change Slipstra made to this computer, with undo for the newest one. */
export function Timeline() {
  const [entries, setEntries] = useState<TimelineEntry[] | null>(null);
  const [open, setOpen] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const load = useCallback(() => {
    invoke<TimelineEntry[]>("timeline").then(
      (e) => {
        setEntries(e);
        setError(null);
      },
      (e) => setError(String(e)),
    );
  }, []);
  useEffect(load, [load]);

  // Only the newest applied change that hasn't been undone can be undone.
  const undoable = entries?.find((e) => e.kind === "applied" && !e.undoneBy)?.id;

  async function undo(id: string) {
    setBusy(true);
    try {
      await invoke("undo", { entryId: id });
      load();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <>
      <TopBar title="Timeline">
        <button
          type="button"
          className="btn-secondary"
          disabled={!undoable || busy}
          onClick={() => undoable && undo(undoable)}
        >
          <Icon name="undo" size={14} />
          Undo last change
        </button>
      </TopBar>
      <div className="page">
        {error && <div className="banner danger">{error}</div>}
        <Card title="Changes on this computer" count={entries?.length}>
          {entries && entries.length === 0 && (
            <Empty>
              Nothing yet. Every change Slipstra makes here shows up, and can be undone.
            </Empty>
          )}
          {entries && entries.length > 0 && (
            <table className="t">
              <thead>
                <tr>
                  <th style={{ width: "19%" }}>Time</th>
                  <th style={{ width: "22%" }}>Event</th>
                  <th>Steps</th>
                  <th>Source</th>
                  <th className="right">Status</th>
                </tr>
              </thead>
              <tbody>
                {entries.map((e) => {
                  const done = e.steps.filter((s) => s.outcome.status === "done").length;
                  const skipped = e.steps.filter((s) => s.outcome.status === "skipped").length;
                  const failed = e.steps.filter((s) => s.outcome.status === "failed").length;
                  const expanded = open === e.id;
                  return (
                    <Fragment key={e.id}>
                      <tr
                        onClick={() => setOpen(expanded ? null : e.id)}
                        style={{ cursor: "pointer" }}
                      >
                        <td className="muted-cell">{when(e.atMillis)}</td>
                        <td className="strong">{entryTitle(e)}</td>
                        <td>
                          {done === 0 && failed === 0 && skipped > 0 ? (
                            <span className="muted">Nothing to do here</span>
                          ) : (
                            <>
                              {done} done
                              {failed > 0 && <span className="error"> · {failed} failed</span>}
                              {skipped > 0 && <span className="muted"> · {skipped} not here</span>}
                            </>
                          )}
                        </td>
                        <td className="muted-cell">
                          {sentence(SOURCE_LABEL[e.source] ?? e.source)}
                        </td>
                        <td className="right">
                          {e.id === undoable ? (
                            <button
                              type="button"
                              className="btn-secondary btn-small"
                              disabled={busy}
                              onClick={(ev) => {
                                ev.stopPropagation();
                                undo(e.id);
                              }}
                            >
                              Undo
                            </button>
                          ) : e.undoneBy ? (
                            <Tag>Undone</Tag>
                          ) : e.kind === "rolled_back" ? (
                            <Status tone="off">Put back</Status>
                          ) : (
                            <Status tone="ok">Applied</Status>
                          )}
                        </td>
                      </tr>
                      {expanded &&
                        e.steps.map((s) => (
                          <tr key={`${e.id}-${s.item.id}-${s.action}`} className="sub-row">
                            <td />
                            <td colSpan={3}>
                              <span className="status">
                                <span className={`sdot ${TONE[s.outcome.status]}`} />
                                {sentence(s.description)}
                              </span>
                            </td>
                            <td className="right muted-cell">{outcomeText(s.outcome)}</td>
                          </tr>
                        ))}
                    </Fragment>
                  );
                })}
              </tbody>
            </table>
          )}
        </Card>
      </div>
    </>
  );
}
