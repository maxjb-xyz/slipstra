import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useState } from "react";
import type { Outcome, TimelineEntry } from "../types";

const KIND_LABEL: Record<TimelineEntry["kind"], string> = {
  applied: "Applied",
  rolled_back: "Rolled back",
  undo: "Undone",
  undo_incomplete: "Partly undone",
};

const SOURCE_LABEL: Record<string, string> = {
  cli: "from the command line",
  desktop: "from this app",
  sync: "from sync",
  move: "moving to this computer",
  update: "updating an app",
  undo: "",
};

function outcomeText(o: Outcome): string {
  switch (o.status) {
    case "done":
      return "Done";
    case "restored":
      return "Restored";
    case "not_run":
      return "Not run";
    case "skipped":
      return `Skipped: ${o.reason}`;
    case "failed":
      return `Failed: ${o.error}`;
    case "restore_failed":
      return `Couldn't restore: ${o.error}`;
  }
}

/** Every change Slipstra made to this computer, with undo for the newest one. */
export function Timeline() {
  const [entries, setEntries] = useState<TimelineEntry[] | null>(null);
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

  if (error) {
    return (
      <section className="panel">
        <p className="error">{error}</p>
      </section>
    );
  }
  if (!entries) {
    return null;
  }
  if (entries.length === 0) {
    return (
      <section className="panel">
        <p className="muted">
          Nothing yet. Every change Slipstra makes to this computer shows up here, and you can undo
          it.
        </p>
      </section>
    );
  }
  return (
    <div className="timeline">
      {entries.map((e) => (
        <section className="panel" key={e.id}>
          <div className="timeline-head">
            <div>
              <strong>{KIND_LABEL[e.kind]}</strong>{" "}
              <span className="muted">
                {new Date(e.atMillis).toLocaleString()} {SOURCE_LABEL[e.source] ?? ""}
              </span>
              {e.undoneBy && <span className="muted"> · undone later</span>}
            </div>
            {e.id === undoable && (
              <button
                type="button"
                className="btn-secondary"
                disabled={busy}
                onClick={() => undo(e.id)}
              >
                Undo
              </button>
            )}
          </div>
          {e.error && <p className="error">{e.error}</p>}
          <ul className="list">
            {e.steps.map((s) => (
              <li key={`${s.item.id}-${s.action}`}>
                {s.description} <span className="muted">· {outcomeText(s.outcome)}</span>
              </li>
            ))}
          </ul>
        </section>
      ))}
    </div>
  );
}
