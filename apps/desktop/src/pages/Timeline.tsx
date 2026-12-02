import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useState } from "react";
import { ago, sentence } from "../text";
import type { Outcome, TimelineEntry, TimelineStep } from "../types";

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
  setup: "trying a shared setup",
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
  // A sync where nothing could happen here changed nothing; it isn't worth a card.
  const shown = entries.filter(
    (e) => e.id === undoable || e.error || e.steps.some((s) => s.outcome.status !== "skipped"),
  );
  return (
    <div className="timeline">
      {shown.map((e) => (
        <section className="panel" key={e.id}>
          <div className="timeline-head">
            <div>
              <strong>{KIND_LABEL[e.kind]}</strong>{" "}
              <span className="muted">
                <span title={new Date(e.atMillis).toLocaleString()}>{ago(e.atMillis)}</span>{" "}
                {SOURCE_LABEL[e.source] ?? ""}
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
          <Steps steps={e.steps} />
        </section>
      ))}
    </div>
  );
}

/** The steps that changed something, with the ones that couldn't happen here folded away. */
function Steps({ steps }: { steps: TimelineStep[] }) {
  const shown = steps.filter((s) => s.outcome.status !== "skipped");
  const skipped = steps.filter((s) => s.outcome.status === "skipped");
  return (
    <>
      {shown.length > 0 && (
        <ul className="list steps">
          {shown.map((s) => (
            <li key={`${s.item.id}-${s.action}`} className={`step ${s.outcome.status}`}>
              {sentence(s.description)} <span className="muted">· {outcomeText(s.outcome)}</span>
            </li>
          ))}
        </ul>
      )}
      {skipped.length > 0 && (
        <details className="skipped">
          <summary className="muted">{skipped.length} couldn't happen on this computer</summary>
          <ul className="list steps">
            {skipped.map((s) => (
              <li key={`${s.item.id}-${s.action}`}>
                {sentence(s.description)} <span className="muted">· {outcomeText(s.outcome)}</span>
              </li>
            ))}
          </ul>
        </details>
      )}
    </>
  );
}
