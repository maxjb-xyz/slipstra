import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useRef, useState } from "react";
import { sentence } from "../text";
import type { MoveOverview } from "../types";
import { Card, Icon, Status } from "../ui";

type Step = MoveOverview["steps"][number];

const PHASES: [string, (id: string) => boolean][] = [
  ["Look", (id) => id.startsWith("look:")],
  ["Settings", (id) => id.startsWith("setting:")],
  ["Extensions", (id) => id.startsWith("extension:")],
  ["Apps", (id) => id.startsWith("app:") || id.startsWith("steam:")],
  ["Developer tools", (id) => id.startsWith("tool:") || id.startsWith("ssh_key:")],
  ["Game saves", (id) => id.startsWith("game_save:")],
  ["Files and app settings", () => true],
];

function phaseOf(id: string): string {
  return PHASES.find(([, test]) => test(id))?.[0] ?? "Files and app settings";
}

/**
 * Move: a new computer shows everything that would come over from the person's others and
 * changes nothing until they start it, then shows the transfer as it happens.
 */
export function Move({
  overview,
  onChange,
  onClose,
}: {
  overview: MoveOverview;
  onChange: () => void;
  onClose: () => void;
}) {
  const [off, setOff] = useState<Set<string>>(new Set());
  const [chosen, setChosen] = useState<Record<string, string>>({});
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  // The reviewed plan, kept to show progress phase by phase once the Move runs.
  const plan = useRef<Step[]>([]);
  const { stage, progress, steps, choices } = overview;
  if (steps.length) plan.current = steps;

  const running = progress.running;
  const finished = !running && stage !== "review";
  const stepNo = finished ? 3 : running ? 2 : 1;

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

  const ready = steps.filter((s) => !s.skip);
  const cant = steps.filter((s) => s.skip);
  const swaps = cant.filter((s) => s.canChoose);
  const picked = Object.values(chosen).filter(Boolean).length;
  const count = ready.filter((s) => !off.has(s.itemId)).length + picked;

  return (
    <div className="move-screen">
      <header className="topbar">
        <div className="row" style={{ gap: 14 }}>
          <span className="brand" style={{ padding: 0 }}>
            <span className="brand-mark" aria-hidden="true" />
            Slipstra
          </span>
          <span className="faint">/</span>
          <span style={{ fontWeight: 500 }}>Move setup</span>
        </div>
        <div className="steps">
          {["Review", "Transfer", "Finish"].map((name, i) => (
            <span key={name} className="row" style={{ gap: 8 }}>
              {i > 0 && <Icon name="right" size={12} />}
              <span className={i + 1 === stepNo ? "on" : i + 1 < stepNo ? "done" : ""}>
                {i + 1} {name}
              </span>
            </span>
          ))}
        </div>
        <div className="topbar-actions">
          {stepNo === 1 && (
            <>
              <button type="button" className="btn-secondary" onClick={onClose}>
                Later
              </button>
              <button
                type="button"
                className="btn-primary"
                onClick={start}
                disabled={busy || count === 0}
              >
                {busy ? "Starting…" : `Start move (${count})`}
              </button>
            </>
          )}
          {stepNo !== 1 && (
            <button type="button" className="btn-secondary" onClick={onClose}>
              {finished ? "Done" : "Hide"}
            </button>
          )}
        </div>
      </header>
      <div className="page narrow">
        {error && <div className="banner danger">{error}</div>}
        {stepNo === 1 && (
          <>
            <Card
              title="Bring your setup to this computer"
              count={`${ready.length} changes`}
              actions={<span className="muted">Nothing changes until you start</span>}
            >
              {PHASES.map(([name]) => {
                const rows = ready.filter((s) => phaseOf(s.itemId) === name);
                if (!rows.length) return null;
                return <ReviewPhase key={name} name={name} rows={rows} off={off} setOff={setOff} />;
              })}
            </Card>
            {(swaps.length > 0 || cant.length > 0) && (
              <div className="grid-2">
                <Card title="App replacements" count={`${swaps.length} with no match here`}>
                  {swaps.length === 0 ? (
                    <div className="card-body muted">Every app has a match on this computer.</div>
                  ) : (
                    <table className="t">
                      <thead>
                        <tr>
                          <th>From your other computers</th>
                          <th>On this computer</th>
                          <th className="right">Status</th>
                        </tr>
                      </thead>
                      <tbody>
                        {swaps.map((s) => (
                          <tr key={s.itemId}>
                            <td className="strong">{appName(s)}</td>
                            <td>
                              <select
                                aria-label={`Pick an app instead of ${appName(s)}`}
                                value={chosen[s.itemId] ?? ""}
                                onChange={(e) =>
                                  setChosen({ ...chosen, [s.itemId]: e.target.value })
                                }
                              >
                                <option value="">Skip it</option>
                                {choices.map((c) => (
                                  <option key={c.id} value={c.id}>
                                    {c.name}
                                  </option>
                                ))}
                              </select>
                            </td>
                            <td className="right">
                              {chosen[s.itemId] ? (
                                <Status tone="ok">Matched</Status>
                              ) : (
                                <Status tone="warn">Choose replacement</Status>
                              )}
                            </td>
                          </tr>
                        ))}
                      </tbody>
                    </table>
                  )}
                </Card>
                <Card title="Can't come over" count={cant.length - swaps.length}>
                  {cant
                    .filter((s) => !s.canChoose)
                    .map((s) => (
                      <div className="phase" key={s.itemId}>
                        <span className="name">{sentence(s.description)}</span>
                        <span className="detail">{sentence(s.skip ?? "")}</span>
                      </div>
                    ))}
                  {cant.length === swaps.length && (
                    <div className="card-body muted">Everything else can come over.</div>
                  )}
                </Card>
              </div>
            )}
          </>
        )}
        {stepNo !== 1 && <Transfer progress={progress} plan={plan.current} finished={finished} />}
      </div>
    </div>
  );
}

function appName(s: Step): string {
  const m = s.description.match(/^install (.+?)( with | instead|$)/);
  return m?.[1] ?? s.itemId.replace(/^app:/, "");
}

function ReviewPhase({
  name,
  rows,
  off,
  setOff,
}: {
  name: string;
  rows: Step[];
  off: Set<string>;
  setOff: (s: Set<string>) => void;
}) {
  const [open, setOpen] = useState(false);
  const on = rows.filter((s) => !off.has(s.itemId)).length;
  const toggleAll = () => {
    const next = new Set(off);
    for (const s of rows) {
      if (on === rows.length) next.add(s.itemId);
      else next.delete(s.itemId);
    }
    setOff(next);
  };
  return (
    <>
      <div className="phase">
        <input
          type="checkbox"
          aria-label={`Bring over ${name}`}
          checked={on > 0}
          ref={(el) => {
            if (el) el.indeterminate = on > 0 && on < rows.length;
          }}
          onChange={toggleAll}
        />
        <button
          type="button"
          className="btn-link"
          style={{ color: "var(--sl-text)" }}
          onClick={() => setOpen(!open)}
        >
          {name}
        </button>
        <span className="detail">
          {on} of {rows.length}
        </span>
        <button
          type="button"
          className="btn-link"
          onClick={() => setOpen(!open)}
          aria-label="Show items"
        >
          <Icon name={open ? "chevron" : "right"} size={14} />
        </button>
      </div>
      {open &&
        rows.map((s) => (
          <div className="phase sub" key={s.itemId}>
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
            <span>{sentence(s.description)}</span>
          </div>
        ))}
    </>
  );
}

function Transfer({
  progress,
  plan,
  finished,
}: {
  progress: MoveOverview["progress"];
  plan: Step[];
  finished: boolean;
}) {
  const total = progress.total || 1;
  const done = finished ? total : progress.done;
  const pct = Math.round((done / total) * 100);
  // The engine works through the plan in order, so the first `done` steps are finished.
  const order = plan.filter((s) => !s.skip);
  const phases = PHASES.map(([name]) => {
    const idx = order.map((s, i) => (phaseOf(s.itemId) === name ? i : -1)).filter((i) => i >= 0);
    const n = idx.filter((i) => finished || i < done).length;
    return { name, total: idx.length, done: n, active: !finished && idx.includes(done) };
  }).filter((p) => p.total > 0);

  return (
    <Card>
      <div className="transfer-head">
        <div>
          <div className="transfer-title">
            {finished ? "This computer is set up" : "Bringing over your setup"}
          </div>
          <div className="muted">
            {finished
              ? "Every step is in the Timeline and can be undone. Anything that failed is tried again on the next sync."
              : sentence(progress.current || "Getting ready")}
          </div>
        </div>
        <div>
          <div className="pct">{pct}%</div>
          <div className="muted" style={{ fontSize: 12.5 }}>
            {done} of {progress.total} steps
          </div>
        </div>
      </div>
      <div className="bar">
        <span style={{ width: `${pct}%` }} />
      </div>
      <div className="bar-meta">
        <span>{finished ? "Finished" : "Keep Slipstra open until it finishes"}</span>
        <span />
      </div>
      {phases.map((p) => (
        <div key={p.name} className={p.done === 0 && !p.active ? "phase waiting" : "phase"}>
          <span className={p.done === p.total ? "ring done" : p.active ? "ring active" : "ring"}>
            {p.done === p.total && <Icon name="check" size={11} />}
          </span>
          <span className="name">{p.name}</span>
          <span className="detail">
            {p.done === p.total
              ? `${p.total} of ${p.total}`
              : p.active
                ? `${p.done} of ${p.total} · ${sentence(progress.current)}`
                : "Waiting"}
          </span>
        </div>
      ))}
    </Card>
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
