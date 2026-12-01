import { invoke } from "@tauri-apps/api/core";
import { useState } from "react";

const NAV = [
  "Home",
  "My Setup",
  "Devices",
  "Timeline",
  "Updates",
  "Discover",
  "Developer",
  "Settings",
] as const;
type Page = (typeof NAV)[number];

interface FoundApp {
  name: string;
  version: string | null;
  source: string;
}
interface ScanReport {
  os: string;
  apps: FoundApp[];
}

export function App() {
  const [page, setPage] = useState<Page>("Home");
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
      </nav>
      <main className="content">
        <h1>{page}</h1>
        {page === "Home" ? <FirstScan /> : <p className="muted">Coming in a later phase.</p>}
      </main>
    </div>
  );
}

function FirstScan() {
  const [report, setReport] = useState<ScanReport | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const run = async () => {
    setBusy(true);
    setError(null);
    try {
      setReport(await invoke<ScanReport>("scan"));
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className="panel">
      <p>Scan this computer to see the apps Slipstra can keep in sync.</p>
      <button type="button" className="btn-primary" onClick={run} disabled={busy}>
        {busy ? "Scanning…" : "Scan this computer"}
      </button>
      {error && <p className="error">{error}</p>}
      {report && (
        <>
          <p className="muted">
            {report.apps.length} apps on {report.os}
          </p>
          <ul className="list">
            {report.apps.map((a) => (
              <li key={a.source}>
                {a.name}
                {a.version && <span className="muted"> {a.version}</span>}
              </li>
            ))}
          </ul>
        </>
      )}
    </section>
  );
}
