import { invoke } from "@tauri-apps/api/core";
import { useEffect, useState } from "react";
import { Clipboard } from "./pages/Clipboard";
import { Developer } from "./pages/Developer";
import { Devices } from "./pages/Devices";
import { Discover } from "./pages/Discover";
import { Move, useMove } from "./pages/Move";
import { MySetup } from "./pages/MySetup";
import { Settings } from "./pages/Settings";
import { Timeline } from "./pages/Timeline";
import { Updates } from "./pages/Updates";
import type { ScanReport } from "./types";

const NAV = [
  "Home",
  "Move",
  "My Setup",
  "Devices",
  "Timeline",
  "Clipboard",
  "Updates",
  "Discover",
  "Developer",
  "Settings",
] as const;
type Page = (typeof NAV)[number];

export function App() {
  const [page, setPage] = useState<Page>("Home");
  const [report, setReport] = useState<ScanReport | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [agent, setAgent] = useState("Checking agent…");
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const move = useMove();
  const moving = move.overview?.stage === "review" || move.overview?.progress.running;

  useEffect(() => {
    const tick = () => invoke<string>("agent_status").then(setAgent, () => {});
    tick();
    const id = setInterval(tick, 5000);
    return () => clearInterval(id);
  }, []);

  const runScan = async () => {
    setBusy(true);
    setError(null);
    try {
      const r = await invoke<ScanReport>("scan");
      setReport(r);
      // Starter set: everything found is selected; people untick what they don't want.
      setSelected(
        new Set([
          ...(r.steam?.games.map((g) => `steam:${g.appId}`) ?? []),
          ...r.browsers.flatMap((p) =>
            p.extensions.map((e) => `ext:${p.browser}:${p.dir}:${e.id}`),
          ),
        ]),
      );
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  const needsScan = page === "My Setup" || page === "Developer";

  return (
    <div className="shell">
      <nav className="sidebar" aria-label="Main">
        <div className="brand">Slipstra</div>
        {NAV.map((item) => (
          <button
            key={item}
            type="button"
            className={item === page ? "nav-item active" : "nav-item"}
            onClick={() => setPage(item)}
          >
            {item}
          </button>
        ))}
        <div className="agent-status muted">{agent}</div>
      </nav>
      <main className="content">
        <h1>{page}</h1>
        {page === "Home" && moving && (
          <section className="panel note">
            <p>Your setup from your other computers is ready to come over.</p>
            <button type="button" className="btn-primary" onClick={() => setPage("Move")}>
              Review and start
            </button>
          </section>
        )}
        {page === "Move" && move.overview && (
          <Move overview={move.overview} onChange={move.reload} />
        )}
        {page === "Home" && (
          <section className="panel">
            <p>Scan this computer to see what Slipstra can keep in sync.</p>
            <button type="button" className="btn-primary" onClick={runScan} disabled={busy}>
              {busy ? "Scanning…" : report ? "Scan again" : "Scan this computer"}
            </button>
            {error && <p className="error">{error}</p>}
            {report && <Summary report={report} onOpen={() => setPage("My Setup")} />}
          </section>
        )}
        {needsScan && !report && (
          <section className="panel">
            <p className="muted">Run a scan from Home first.</p>
          </section>
        )}
        {page === "My Setup" && report && (
          <MySetup report={report} selected={selected} onSelect={setSelected} />
        )}
        {page === "Developer" && report && <Developer report={report} />}
        {page === "Timeline" && <Timeline />}
        {page === "Updates" && <Updates />}
        {page === "Devices" && <Devices />}
        {page === "Clipboard" && <Clipboard />}
        {page === "Settings" && <Settings />}
        {page === "Discover" && <Discover />}
        {!needsScan &&
          ![
            "Home",
            "Move",
            "Timeline",
            "Updates",
            "Devices",
            "Clipboard",
            "Settings",
            "Discover",
          ].includes(page) && (
            <section className="panel">
              <p className="muted">Coming with live sync.</p>
            </section>
          )}
      </main>
    </div>
  );
}

function Summary({ report, onOpen }: { report: ScanReport; onOpen: () => void }) {
  const extensions = report.browsers.reduce((n, p) => n + p.extensions.length, 0);
  const rows: [string, number][] = [
    ["Apps", report.apps.length],
    ["Browser profiles", report.browsers.length],
    ["Extensions", extensions],
    ["Steam games", report.steam?.games.length ?? 0],
    ["Game saves", report.saves.length],
    ["Fonts", report.fonts.length],
    ["Settings", report.settings.length],
    ["Dotfiles", report.dev.dotfiles.length],
  ];
  return (
    <>
      <dl className="facts summary">
        {rows.map(([k, v]) => (
          <div key={k}>
            <dt>{k}</dt>
            <dd>{v}</dd>
          </div>
        ))}
      </dl>
      <button type="button" className="btn-secondary" onClick={onOpen}>
        Review in My Setup
      </button>
    </>
  );
}
