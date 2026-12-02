import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useState } from "react";
import { ago } from "../text";
import type { DeviceSummary, SyncedItems, TimelineEntry } from "../types";
import { Conflicts, canSync, useAccount } from "./Devices";

type Go = (page: "What to sync" | "Computers" | "Timeline" | "Discover") => void;

/** Where things stand: sync, computers, the last change, and anything that needs the person. */
export function Home({ go }: { go: Go }) {
  const { account } = useAccount();
  if (account === undefined) return null;
  if (!canSync(account)) {
    const waiting = account?.status === "pending" || account?.status === "approved";
    return (
      <section className="panel hero">
        <h2>Keep your computers set up the same</h2>
        <p className="muted">
          Slipstra brings your apps, settings, files and game saves to every computer you use, even
          across Windows, macOS and Linux. Everything is encrypted before it leaves this computer.
        </p>
        <div className="row">
          <button type="button" className="btn-primary" onClick={() => go("Computers")}>
            {waiting ? "Finish signing in" : "Sign in"}
          </button>
          <button type="button" className="btn-secondary" onClick={() => go("Discover")}>
            Try a setup someone shared
          </button>
        </div>
      </section>
    );
  }
  return (
    <>
      <Status go={go} />
      <Conflicts />
    </>
  );
}

function Status({ go }: { go: Go }) {
  const [sync, setSync] = useState<SyncedItems | null>(null);
  const [devices, setDevices] = useState<DeviceSummary[]>([]);
  const [last, setLast] = useState<TimelineEntry | null>(null);

  const load = useCallback(() => {
    invoke<SyncedItems>("synced_items").then(setSync, () => {});
    invoke<DeviceSummary[]>("devices").then(setDevices, () => {});
    invoke<TimelineEntry[]>("timeline").then(
      (t) => setLast(t[0] ?? null),
      () => {},
    );
  }, []);
  useEffect(() => {
    load();
    const id = setInterval(load, 5000);
    return () => clearInterval(id);
  }, [load]);

  const status = sync?.status;
  const headline = !status
    ? "Connecting…"
    : status.lastError
      ? "Offline. Changes wait here until you're back."
      : status.pending > 0
        ? `Syncing ${status.pending} change${status.pending === 1 ? "" : "s"}…`
        : "Everything is in sync";
  const synced = new Set(
    (sync?.items ?? [])
      .filter(
        (i) =>
          !i.deleted &&
          i.scope.layer !== "device" &&
          i.category !== "conflict" &&
          i.category !== "clipboard",
      )
      .map((i) => i.id),
  ).size;
  const approved = devices.filter((d) => d.status === "approved").length;
  const pending = devices.filter((d) => d.status === "pending").length;
  const done = last?.steps.filter((s) => s.outcome.status === "done").length ?? 0;

  return (
    <section className="panel">
      <h2 className={status && !status.lastError && !status.pending ? "ok" : undefined}>
        {headline}
      </h2>
      <div className="tiles">
        <button type="button" className="tile" onClick={() => go("Computers")}>
          <span className="muted">Computers</span>
          <strong>{approved || "…"}</strong>
          {pending > 0 && <span className="badge">{pending} waiting for you</span>}
        </button>
        <button type="button" className="tile" onClick={() => go("What to sync")}>
          <span className="muted">Things synced</span>
          <strong>{sync ? synced : "…"}</strong>
        </button>
        <button type="button" className="tile" onClick={() => go("Timeline")}>
          <span className="muted">Last change here</span>
          <strong className="small">{last ? ago(last.atMillis) : "None yet"}</strong>
          {last && done > 0 && (
            <span className="muted">
              {done} step{done === 1 ? "" : "s"}, can be undone
            </span>
          )}
        </button>
      </div>
    </section>
  );
}
