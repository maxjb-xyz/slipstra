import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { KeyRound, Lock, LogOut, RefreshCw, RotateCw } from "lucide-react";
import { useEffect, useState } from "react";
import { canSync, type Shared } from "../App";
import type { UpdateReport } from "../types";
import { Card, Icon, Logo, Status, TopBar } from "../ui";

/** Settings: Slipstra's own version and updates, and the account on this computer. */
export function Settings({ shared }: { shared: Shared }) {
  const a = shared.account;
  const [confirm, setConfirm] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function signOut() {
    setError(null);
    try {
      await invoke("sign_out");
      setConfirm(false);
      shared.reload();
    } catch (e) {
      setError(String(e));
    }
  }

  return (
    <>
      <TopBar title="Settings" />
      <div className="page narrow-col">
        <Updates />
        <Card title="Account">
          <div className="setting-row">
            <span className="avatar large">{(a?.email[0] ?? "?").toUpperCase()}</span>
            <div style={{ flex: 1, minWidth: 0 }}>
              <div className="strong">{a?.email ?? "Not signed in"}</div>
              <div className="muted">
                {canSync(a) ? (
                  <Status tone="ok">This computer is approved and syncing</Status>
                ) : a?.status === "pending" ? (
                  <Status tone="warn">Waiting for approval</Status>
                ) : (
                  <Status tone="idle">Not syncing</Status>
                )}
              </div>
            </div>
            {canSync(a) && !confirm && (
              <button type="button" className="btn-secondary" onClick={() => setConfirm(true)}>
                <Icon icon={LogOut} size={14} />
                Sign out
              </button>
            )}
            {confirm && (
              <span className="row nowrap">
                <span className="muted">Stop syncing this computer?</span>
                <button type="button" className="btn-danger" onClick={signOut}>
                  Sign out
                </button>
                <button type="button" className="btn-secondary" onClick={() => setConfirm(false)}>
                  Cancel
                </button>
              </span>
            )}
          </div>
          {confirm && (
            <div className="card-note">
              Signing out leaves everything on this computer as it is. Your other computers keep
              syncing.
            </div>
          )}
          <div className="setting-row">
            <span className="setting-icon">
              <Icon icon={KeyRound} size={16} />
            </span>
            <div style={{ flex: 1 }}>
              <div className="strong">Security code</div>
              <div className="muted">Other computers show this when you approve this one.</div>
            </div>
            <span className="mono-inline large">{a?.fingerprint ?? "–"}</span>
          </div>
          <div className="setting-row">
            <span className="setting-icon">
              <Icon icon={Lock} size={16} />
            </span>
            <div style={{ flex: 1 }}>
              <div className="strong">End-to-end encrypted</div>
              <div className="muted">
                Your setup is encrypted on your computers. Slipstra's servers can't read it.
              </div>
            </div>
          </div>
          {error && <div className="card-foot error">{error}</div>}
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
    <Card title="About">
      <div className="setting-row">
        <Logo size={40} />
        <div style={{ flex: 1 }}>
          <div className="strong">Slipstra {report.current}</div>
          <div className={report.state === "failed" ? "error" : "muted"}>{describe(report)}</div>
        </div>
        {report.state === "ready" && (
          <button type="button" className="btn-primary" onClick={restart}>
            <Icon icon={RotateCw} size={14} />
            Restart to update
          </button>
        )}
        {report.state !== "disabled" && report.state !== "ready" && (
          <button
            type="button"
            className="btn-secondary"
            onClick={checkNow}
            disabled={busy || report.state === "checking" || report.state === "downloading"}
          >
            <Icon icon={RefreshCw} size={14} />
            Check for updates
          </button>
        )}
      </div>
      {report.state === "ready" && (
        <div className="card-note">
          Restarting takes a few seconds. Anything syncing finishes first, and nothing on this
          computer changes.
        </div>
      )}
      {error && <div className="card-foot error">{error}</div>}
    </Card>
  );
}
