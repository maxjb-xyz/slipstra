import { invoke } from "@tauri-apps/api/core";
import {
  ArrowRight,
  Check,
  ChevronDown,
  ChevronRight,
  Download,
  LogIn,
  MonitorCheck,
  MousePointerClick,
  X,
} from "lucide-react";
import { useCallback, useEffect, useRef, useState } from "react";
import { type Page, type Shared, syncedIds } from "../App";
import { sentence } from "../text";
import type { MoveOverview } from "../types";
import { AppIcon, Card, Icon, Logo, OsLogo, Status, useAgentChange } from "../ui";
import { FinishUp } from "./Brief";
import { ApprovalCodeInput, isApprovalCode } from "./Devices";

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
  const [custom, setCustom] = useState(false);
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
  const checks = steps.filter((s) => s.skip && s.check);
  const cant = steps.filter((s) => s.skip && !s.check);
  const swaps = cant.filter((s) => s.canChoose);
  const picked = Object.values(chosen).filter(Boolean).length;
  const appSteps = ready.filter((st) => st.itemId.startsWith("app:"));
  const count = ready.filter((s) => !off.has(s.itemId)).length + picked;

  return (
    <div className="move-screen">
      <header className="topbar move-bar" data-tauri-drag-region>
        <div className="row nowrap" style={{ gap: 12 }} data-tauri-drag-region>
          <Logo size={22} />
          <span className="strong">Slipstra</span>
          <span className="faint">/</span>
          <span>Move setup</span>
        </div>
        <ol className="steps" data-tauri-drag-region>
          {["Review", "Transfer", "Finish"].map((name, i) => (
            <li key={name} className={i + 1 === stepNo ? "on" : i + 1 < stepNo ? "done" : ""}>
              {i > 0 && <Icon icon={ChevronRight} size={13} />}
              <span className="step-no">{i + 1 < stepNo ? <Check size={11} /> : i + 1}</span>
              {name}
            </li>
          ))}
        </ol>
        <div className="topbar-actions">
          {stepNo === 1 && (
            <>
              <button type="button" className="btn-secondary" onClick={onClose}>
                Not now
              </button>
              {custom && (
                <button
                  type="button"
                  className="btn-primary"
                  onClick={start}
                  disabled={busy || count === 0}
                >
                  {busy ? "Starting…" : `Start move · ${count}`}
                  {!busy && <Icon icon={ArrowRight} size={14} />}
                </button>
              )}
            </>
          )}
          {stepNo !== 1 && (
            <button type="button" className="btn-secondary" onClick={onClose}>
              {finished ? "Done" : "Hide"}
              {!finished && <Icon icon={X} size={14} />}
            </button>
          )}
        </div>
      </header>
      <div className="page narrow">
        {error && <div className="banner danger">{error}</div>}
        {stepNo === 1 && (
          <>
            <section className="move-hero">
              <div className="app-strip center">
                {appSteps.slice(0, 7).map((st) => (
                  <AppIcon key={st.itemId} id={st.itemId} name={appName(st)} size={40} />
                ))}
                {appSteps.length > 7 && <span className="more">+{appSteps.length - 7}</span>}
              </div>
              <h1>Bring your setup to this computer</h1>
              <p className="muted">{summary(ready)}</p>
              <button
                type="button"
                className="btn-primary btn-hero"
                onClick={start}
                disabled={busy || count === 0}
              >
                {busy ? "Starting…" : "Move everything"}
                {!busy && <Icon icon={ArrowRight} size={16} />}
              </button>
              <p className="fine">
                Nothing changes until you start. Every step can be undone from the Timeline.
                {swaps.length > 0 &&
                  ` ${swaps.length} ${swaps.length === 1 ? "app has" : "apps have"} no version here and will be skipped unless you pick a replacement.`}
                {checks.length > 0 &&
                  ` ${checks.length} ${checks.length === 1 ? "app needs" : "apps need"} you to check the match first.`}
              </p>
              {checks.length > 0 && <CheckMatches steps={checks} onChange={onChange} />}
              <button type="button" className="btn-link" onClick={() => setCustom(!custom)}>
                {custom ? "Hide details" : "Choose what comes over"}
                <Icon icon={custom ? ChevronDown : ChevronRight} size={13} />
              </button>
            </section>
            {custom && (
              <>
                <Card title="Coming over" count={`${count} of ${ready.length + swaps.length}`}>
                  {PHASES.map(([name]) => {
                    const rows = ready.filter((s) => phaseOf(s.itemId) === name);
                    if (!rows.length) return null;
                    return (
                      <ReviewPhase key={name} name={name} rows={rows} off={off} setOff={setOff} />
                    );
                  })}
                </Card>
                {(swaps.length > 0 || cant.length > 0) && (
                  <div className="grid-2">
                    <Card title="Apps with no version here" count={swaps.length}>
                      {swaps.length === 0 ? (
                        <div className="card-body muted">
                          Every app has a match on this computer.
                        </div>
                      ) : (
                        <table className="t">
                          <thead>
                            <tr>
                              <th>Your app</th>
                              <th>Use here instead</th>
                              <th className="right">Status</th>
                            </tr>
                          </thead>
                          <tbody>
                            {swaps.map((s) => (
                              <tr key={s.itemId}>
                                <td>
                                  <span className="name-cell">
                                    <AppIcon id={s.itemId} name={appName(s)} size={20} />
                                    {appName(s)}
                                  </span>
                                </td>
                                <td>
                                  <select
                                    className="select"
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
                                    <Status tone="idle">Skipped</Status>
                                  )}
                                </td>
                              </tr>
                            ))}
                          </tbody>
                        </table>
                      )}
                    </Card>
                    <Card title="Can't come over yet" count={cant.length - swaps.length}>
                      {cant
                        .filter((s) => !s.canChoose)
                        .map((s) => (
                          <div className="phase stacked" key={s.itemId}>
                            <span className="name">{sentence(s.description)}</span>
                            <span className="muted">{sentence(s.skip ?? "")}</span>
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
          </>
        )}
        {stepNo !== 1 && <Transfer progress={progress} plan={plan.current} finished={finished} />}
        {finished && <FinishUp title="Before you start" />}
      </div>
    </div>
  );
}

/**
 * Apps the catalog matched across systems without being sure: the person says whether the
 * package is the right app before it installs. Each answer is kept on this computer.
 */
function CheckMatches({ steps, onChange }: { steps: Step[]; onChange: () => void }) {
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  async function confirm(c: NonNullable<Step["check"]>) {
    setBusy(c.package);
    setError(null);
    try {
      await invoke("confirm_match", { app: c.app, manager: c.manager, package: c.package });
      onChange();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(null);
    }
  }

  return (
    <Card title="Check these matches" count={steps.length}>
      {error && <div className="banner danger">{error}</div>}
      <table className="t" style={{ textAlign: "left" }}>
        <thead>
          <tr>
            <th>Your app</th>
            <th>Would install here</th>
            <th className="right" />
          </tr>
        </thead>
        <tbody>
          {steps.map((s) => {
            const c = s.check;
            if (!c) return null;
            return (
              <tr key={s.itemId}>
                <td>
                  <span className="name-cell">
                    <AppIcon id={s.itemId} name={c.name} size={20} />
                    {c.name}
                  </span>
                </td>
                <td>
                  <span className="mono-inline">{c.package}</span>{" "}
                  <span className="muted">from {c.managerLabel}</span>
                  {c.homepage && <div className="faint">{c.homepage}</div>}
                </td>
                <td className="right">
                  <button
                    type="button"
                    className="btn-secondary"
                    disabled={busy !== null}
                    onClick={() => confirm(c)}
                  >
                    <Icon icon={Check} size={14} />
                    {busy === c.package ? "Saving…" : "It's the right app"}
                  </button>
                </td>
              </tr>
            );
          })}
        </tbody>
      </table>
      <div className="card-body muted" style={{ textAlign: "left" }}>
        Slipstra matched these across systems but isn't certain, so it doesn't install them until
        you say they're the right apps. Anything you leave is skipped.
      </div>
    </Card>
  );
}

/**
 * The one action on this side: approve the new computer, which sends it the setup. Until a
 * new computer signs in, it says how to get one there.
 */
function MoveHero({
  shared,
  total,
  apps,
}: {
  shared: Shared;
  total: number;
  apps: { id: string; value: Record<string, unknown> }[];
}) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [code, setCode] = useState("");
  const pending = shared.devices.find((d) => d.status === "pending");

  async function run(cmd: string, deviceId: string) {
    setBusy(true);
    setError(null);
    try {
      await invoke(cmd, cmd === "approve_device" ? { deviceId, code } : { deviceId });
      shared.reload();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="move-hero">
      <div className="app-strip center">
        {apps.slice(0, 7).map((a) => (
          <AppIcon key={a.id} id={a.id} name={String(a.value.name ?? a.id)} size={40} />
        ))}
        {apps.length > 7 && <span className="more">+{apps.length - 7}</span>}
      </div>
      {pending ? (
        <>
          <h1>
            <OsLogo os={pending.os} size={20} /> {pending.name} is ready for your setup
          </h1>
          <p className="muted">
            Type the code it shows, then send it everything: {total} items. It asks once more on
            that screen before anything changes there.
          </p>
          <div className="row" style={{ justifyContent: "center" }}>
            <ApprovalCodeInput name={pending.name} value={code} onChange={setCode} large />
          </div>
          <div className="row" style={{ justifyContent: "center" }}>
            <button
              type="button"
              className="btn-secondary btn-hero"
              disabled={busy}
              onClick={() => run("revoke_device", pending.id)}
            >
              Not mine
            </button>
            <button
              type="button"
              className="btn-primary btn-hero"
              disabled={busy || !isApprovalCode(code)}
              onClick={() => run("approve_device", pending.id)}
            >
              <Icon icon={Check} size={16} />
              Approve and move
            </button>
          </div>
        </>
      ) : (
        <>
          <h1>Move to a new computer</h1>
          <p className="muted">
            Install Slipstra on the new computer and sign in as {shared.account?.email}. Your whole
            setup, {total} items, comes over in one click.
          </p>
          <p className="hint-line center">
            <span className="spinner" />
            Waiting for your new computer to sign in…
          </p>
        </>
      )}
      {error && <p className="error">{error}</p>}
    </section>
  );
}

/** Moving to a new computer, seen from one that already has the setup: how to start. */
export function MoveGuide({ shared, go }: { shared: Shared; go: (p: Page) => void }) {
  const synced = syncedIds(shared.sync);
  const items = (shared.sync?.items ?? []).filter((i) => synced.has(i.id) && !i.deleted);
  const count = (cats: string[]) => items.filter((i) => cats.includes(i.category)).length;
  const apps = items.filter((i) => i.category === "app");
  const groups: [string, number][] = [
    ["Apps", apps.length],
    ["Settings and look", count(["setting", "look"])],
    ["Extensions", count(["extension"])],
    ["Files and app settings", count(["file", "app_config", "font"])],
    ["Developer tools", count(["dev"])],
    ["Game saves", count(["game_save"])],
  ];
  const email = shared.account?.email;

  const STEPS = [
    {
      icon: Download,
      title: "Install Slipstra on the new computer",
      text: "Mac, Windows or Linux. It can be brand new or freshly reinstalled.",
    },
    {
      icon: LogIn,
      title: `Sign in as ${email}`,
      text: "The new computer shows an 8-character approval code.",
    },
    {
      icon: MonitorCheck,
      title: "Approve it here",
      text: "It shows up at the top of this page. Type its code, then approve.",
    },
    {
      icon: MousePointerClick,
      title: "Click Move everything on the new computer",
      text: "Or choose what comes over and replacements for apps that don't exist there.",
    },
  ];

  return (
    <>
      <header className="topbar" data-tauri-drag-region>
        <div className="topbar-title" data-tauri-drag-region>
          Move to a new computer
        </div>
      </header>
      <div className="page">
        <MoveHero shared={shared} total={synced.size} apps={apps} />
        <div className="move-guide">
          <Card title="How it works">
            <ol className="guide-steps">
              {STEPS.map((s, i) => (
                <li key={s.title}>
                  <span className="guide-no">{i + 1}</span>
                  <div>
                    <div className="strong">{s.title}</div>
                    <div className="muted">{s.text}</div>
                  </div>
                  <Icon icon={s.icon} size={18} />
                </li>
              ))}
            </ol>
          </Card>
          <Card
            title="What comes along"
            count={synced.size}
            actions={
              <button type="button" className="btn-link" onClick={() => go("My Setup")}>
                Choose
                <Icon icon={ArrowRight} size={13} />
              </button>
            }
          >
            <div className="app-strip">
              {apps.slice(0, 8).map((a) => (
                <AppIcon key={a.id} id={a.id} name={String(a.value.name ?? a.id)} size={30} />
              ))}
              {apps.length > 8 && <span className="more">+{apps.length - 8}</span>}
            </div>
            {groups
              .filter(([, n]) => n > 0)
              .map(([name, n]) => (
                <div className="phase" key={name}>
                  <span className="name">{name}</span>
                  <span className="detail">{n}</span>
                </div>
              ))}
            <div className="card-foot">
              Whatever you sync comes along. Anything new you turn on in My Setup does too.
            </div>
          </Card>
        </div>
      </div>
    </>
  );
}

const NOUNS: Record<string, [string, string]> = {
  Settings: ["setting", "settings"],
  Extensions: ["extension", "extensions"],
  Apps: ["app", "apps"],
  "Developer tools": ["developer tool", "developer tools"],
  "Game saves": ["game save", "game saves"],
  "Files and app settings": ["file", "files"],
};

/** "6 apps, 2 settings, your look, 1 extension and 2 files", from the plan. */
function summary(steps: Step[]): string {
  const counts = PHASES.map(
    ([name]) => [name, steps.filter((s) => phaseOf(s.itemId) === name).length] as const,
  )
    .filter(([, n]) => n > 0)
    .map(([name, n]) => {
      if (name === "Look") return "your look";
      const [one, many] = NOUNS[name] ?? [name, name];
      return `${n} ${n === 1 ? one : many}`;
    });
  if (!counts.length) return "Nothing to bring over.";
  const last = counts.pop();
  const text = `${counts.length ? `${counts.join(", ")} and ${last}` : last}, from your other computers.`;
  return `${text[0]?.toUpperCase()}${text.slice(1)}`;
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
        <button type="button" className="phase-toggle" onClick={() => setOpen(!open)}>
          <span className="name">{name}</span>
          <span className="detail">
            {on === rows.length ? rows.length : `${on} of ${rows.length}`}
          </span>
          <Icon icon={open ? ChevronDown : ChevronRight} size={15} />
        </button>
      </div>
      {open &&
        rows.map((s) => (
          <label className="phase sub" key={s.itemId}>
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
            {s.itemId.startsWith("app:") && <AppIcon id={s.itemId} name={appName(s)} size={18} />}
            <span>{sentence(s.description)}</span>
          </label>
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
            {p.done === p.total && <Check size={11} strokeWidth={2.5} />}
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

/** The Move's state, refreshed whenever the agent reports a change. */
export function useMove() {
  const [overview, setOverview] = useState<MoveOverview | null>(null);
  const load = useCallback(() => {
    invoke<MoveOverview>("move_overview").then(setOverview, () => setOverview(null));
  }, []);
  useEffect(() => {
    load();
    const id = setInterval(load, overview?.progress.running ? 5000 : 30000);
    return () => clearInterval(id);
  }, [load, overview?.progress.running]);
  useAgentChange(load);
  return { overview, reload: load };
}
