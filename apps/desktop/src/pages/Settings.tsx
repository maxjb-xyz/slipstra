import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useEffect, useState } from "react";
import type { UpdateReport } from "../types";

/** Settings. For now: Slipstra's own version and updates. */
export function Settings() {
  return <Updates />;
}

function describe(r: UpdateReport): string {
  switch (r.state) {
    case "disabled":
      return "This build doesn't update itself.";
    case "idle":
      return "Checks for updates automatically.";
    case "checking":
      return "Checking for updates…";
    case "upToDate":
      return "Up to date.";
    case "downloading":
      return `Downloading version ${r.version}…`;
    case "ready":
      return `Version ${r.version} is ready.`;
    case "failed":
      return `Couldn't update: ${r.message}`;
  }
}

function Updates() {
  const [report, setReport] = useState<UpdateReport | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    invoke<UpdateReport>("update_status").then(setReport, (e) => setError(String(e)));
    const off = listen<UpdateReport>("update-status", (e) => setReport(e.payload));
    return () => {
      off.then((f) => f());
    };
  }, []);

  async function checkNow() {
    setBusy(true);
    setError(null);
    try {
      setReport(await invoke<UpdateReport>("check_for_update"));
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  async function restart() {
    setError(null);
    try {
      await invoke("restart_to_update");
    } catch (e) {
      setError(String(e));
    }
  }

  if (!report) return null;
  return (
    <section className="panel">
      <h2>Slipstra {report.current}</h2>
      <p className="muted">{describe(report)}</p>
      {report.state === "ready" && (
        <>
          <p className="muted">
            Restarting takes a few seconds. Anything syncing finishes first, and nothing on this
            computer changes.
          </p>
          <button type="button" className="btn-primary" onClick={restart}>
            Restart to update
          </button>
        </>
      )}
      {report.state !== "disabled" && report.state !== "ready" && (
        <button
          type="button"
          className="btn-secondary"
          onClick={checkNow}
          disabled={busy || report.state === "checking" || report.state === "downloading"}
        >
          Check now
        </button>
      )}
      {error && <p className="error">{error}</p>}
    </section>
  );
}
