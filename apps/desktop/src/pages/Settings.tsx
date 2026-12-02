import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useEffect, useState } from "react";
import { canSync, type Shared } from "../App";
import type { UpdateReport } from "../types";
import { Card, Status, TopBar } from "../ui";

/** Settings: Slipstra's own version and updates, and the account on this computer. */
export function Settings({ shared }: { shared: Shared }) {
  const a = shared.account;
  return (
    <>
      <TopBar title="Settings" />
      <div className="page">
        <Updates />
        <Card title="Account">
          <table className="t">
            <tbody>
              <tr>
                <td className="muted-cell" style={{ width: 200 }}>
                  Signed in as
                </td>
                <td>{a?.email ?? "Not signed in"}</td>
              </tr>
              <tr>
                <td className="muted-cell">This computer</td>
                <td>
                  {canSync(a) ? (
                    <Status tone="ok">Approved</Status>
                  ) : a?.status === "pending" ? (
                    <Status tone="warn">Waiting for approval</Status>
                  ) : (
                    <Status tone="idle">Not syncing</Status>
                  )}
                </td>
              </tr>
              <tr>
                <td className="muted-cell">Key fingerprint</td>
                <td className="mono">{a?.fingerprint ?? "–"}</td>
              </tr>
              <tr>
                <td className="muted-cell">Encryption</td>
                <td>End to end. Slipstra's servers can't read your setup.</td>
              </tr>
            </tbody>
          </table>
        </Card>
      </div>
    </>
  );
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
    <Card title={`Slipstra ${report.current}`}>
      <div className="card-body">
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
      </div>
    </Card>
  );
}
