import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useState } from "react";
import { sentence } from "../text";
import type { MoveOverview } from "../types";

/**
 * Move: a new computer shows everything that would come over from the person's others and
 * changes nothing until they start it.
 */
export function Move({ overview, onChange }: { overview: MoveOverview; onChange: () => void }) {
  const [off, setOff] = useState<Set<string>>(new Set());
  const [chosen, setChosen] = useState<Record<string, string>>({});
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const { stage, progress, steps, choices } = overview;

  async function start() {
    setBusy(true);
    setError(null);
    try {
      await invoke("move_start", {
        skip: [...off],
        choose: Object.entries(chosen).filter(([, app]) => app),
      });
      onChange();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  if (progress.running) {
    const pct = progress.total ? Math.round((progress.done / progress.total) * 100) : 0;
    return (
      <section className="panel">
        <h2>Setting up this computer</h2>
        <progress className="move-progress" value={progress.done} max={progress.total || 1} />
        <p className="muted">
          {progress.done} of {progress.total} done ({pct}%). {progress.current}
        </p>
      </section>
    );
  }

  if (stage !== "review") {
    return (
      <section className="panel">
        {progress.entryId ? (
          <p>This computer is set up. The Timeline shows each step, and one click undoes it.</p>
        ) : (
          <p className="muted">
            This computer is already set up. To move to a new computer, install Slipstra there and
            sign in. It shows everything that would come over before it changes anything.
          </p>
        )}
      </section>
    );
  }

  const ready = steps.filter((s) => !s.skip);
  const cant = steps.filter((s) => s.skip);
  return (
    <section className="panel">
      <h2>Bring your setup to this computer</h2>
      <p className="muted">
        This is what comes over from your other computers. Nothing changes until you start, and
        every step can be undone from the Timeline. Untick anything you don't want here.
      </p>
      <ul className="list share">
        {ready.map((s) => (
          <li key={s.itemId}>
            <label>
              <input
                type="checkbox"
                checked={!off.has(s.itemId)}
                onChange={(e) => {
                  const next = new Set(off);
                  if (e.target.checked) next.delete(s.itemId);
                  else next.add(s.itemId);
                  setOff(next);
                }}
              />
              {sentence(s.description)}
            </label>
          </li>
        ))}
      </ul>
      {cant.length > 0 && (
        <>
          <h3>Not on this computer</h3>
          <ul className="list share">
            {cant.map((s) => (
              <li key={s.itemId}>
                <div>
                  {sentence(s.description)}
                  <div className="muted">{s.skip}</div>
                </div>
                {s.canChoose && (
                  <select
                    aria-label={`Pick an app instead of ${sentence(s.description)}`}
                    value={chosen[s.itemId] ?? ""}
                    onChange={(e) => setChosen({ ...chosen, [s.itemId]: e.target.value })}
                  >
                    <option value="">Pick an app instead…</option>
                    {choices.map((c) => (
                      <option key={c.id} value={c.id}>
                        {c.name}
                      </option>
                    ))}
                  </select>
                )}
              </li>
            ))}
          </ul>
        </>
      )}
      {error && <p className="error">{error}</p>}
      <button type="button" className="btn-primary" onClick={start} disabled={busy}>
        {busy
          ? "Starting…"
          : `Start (${ready.length - off.size + Object.values(chosen).filter(Boolean).length} changes)`}
      </button>
    </section>
  );
}

/** The Move's state, polled while it runs. */
export function useMove() {
  const [overview, setOverview] = useState<MoveOverview | null>(null);
  const load = useCallback(() => {
    invoke<MoveOverview>("move_overview").then(setOverview, () => setOverview(null));
  }, []);
  useEffect(() => {
    load();
    const id = setInterval(load, overview?.progress.running ? 1000 : 15000);
    return () => clearInterval(id);
  }, [load, overview?.progress.running]);
  return { overview, reload: load };
}
