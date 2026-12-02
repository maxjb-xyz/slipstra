import { invoke } from "@tauri-apps/api/core";
import { useCallback, useEffect, useState } from "react";
import { canSync, type Page, type Shared, syncedIds } from "../App";
import { sentence } from "../text";
import type { TimelineEntry } from "../types";
import { Card, Empty, Icon, Stat, Status, Tag, TopBar, when } from "../ui";
import { Conflicts, DeviceTable } from "./Devices";
import { entryTitle, SOURCE_LABEL } from "./Timeline";

/** Where things stand: sync, computers, recent changes, and anything that needs the person. */
export function Home({
  go,
  shared,
  moving,
}: {
  go: (p: Page) => void;
  shared: Shared;
  moving: boolean;
}) {
  const [entries, setEntries] = useState<TimelineEntry[]>([]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const load = useCallback(() => {
    invoke<TimelineEntry[]>("timeline").then(setEntries, () => {});
  }, []);
  useEffect(() => {
    load();
    const id = setInterval(load, 5000);
    return () => clearInterval(id);
  }, [load]);

  const undoable = entries.find((e) => e.kind === "applied" && !e.undoneBy);
  async function undo() {
    if (!undoable) return;
    setBusy(true);
    setError(null);
    try {
      await invoke("undo", { entryId: undoable.id });
      load();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  const signedIn = canSync(shared.account);
  const status = shared.sync?.status;
  const approved = shared.devices.filter((d) => d.status === "approved").length;
  const waiting = shared.devices.filter((d) => d.status === "pending").length;
  const synced = syncedIds(shared.sync);
  const kinds = new Set(
    (shared.sync?.items ?? []).filter((i) => synced.has(i.id)).map((i) => i.category),
  );
  const latest = entries.find((e) => e.kind === "applied");

  const syncValue = !signedIn
    ? "Not signed in"
    : !status
      ? "Connecting"
      : status.lastError
        ? "Offline"
        : status.pending
          ? "Syncing"
          : "Up to date";
  const syncTone = !signedIn || status?.lastError ? "off" : status?.pending ? "warn" : "ok";

  return (
    <>
      <TopBar title="Overview">
        <button
          type="button"
          className="btn-secondary"
          disabled={!undoable || busy}
          onClick={undo}
          title={undoable ? entryTitle(undoable) : "Nothing to undo"}
        >
          <Icon name="undo" size={14} />
          Undo last change
        </button>
        {signedIn ? (
          <button type="button" className="btn-primary" onClick={() => go("My Setup")}>
            <Icon name="plus" size={14} />
            Add to sync
          </button>
        ) : (
          <button type="button" className="btn-primary" onClick={() => go("Devices")}>
            Sign in
          </button>
        )}
      </TopBar>
      <div className="page">
        {moving && (
          <div className="banner">
            <span>Your setup from your other computers is ready to come over to this one.</span>
            <button type="button" className="btn-primary" onClick={() => go("Move")}>
              Review and start
            </button>
          </div>
        )}
        {waiting > 0 && (
          <div className="banner">
            <span>
              {waiting === 1 ? "A computer is" : `${waiting} computers are`} waiting for you to
              approve {waiting === 1 ? "it" : "them"}.
            </span>
            <button type="button" className="btn-secondary" onClick={() => go("Devices")}>
              Review
            </button>
          </div>
        )}
        {error && <div className="banner danger">{error}</div>}
        <div className="stats">
          <Stat
            label="Sync status"
            dot={syncTone}
            value={syncValue}
            sub={
              signedIn
                ? `${approved} of ${shared.devices.length} computers`
                : "Sign in to keep computers in sync"
            }
          />
          <Stat
            label="Last change"
            value={latest ? when(latest.atMillis) : "None yet"}
            sub={latest ? entryTitle(latest) : "Changes Slipstra makes show here"}
          />
          <Stat
            label="Items synced"
            value={signedIn ? synced.size : "–"}
            sub={signedIn ? kindSummary(kinds) : "Apps, settings, extensions, look"}
          />
          <Stat
            label="Updates available"
            value={shared.updates === null ? "…" : shared.updates.length}
            sub="Version noted before each install"
          />
        </div>
        {signedIn && (
          <Card
            title="Devices"
            count={shared.devices.length}
            actions={
              <button
                type="button"
                className="btn-secondary btn-small"
                onClick={() => go("Devices")}
              >
                <Icon name="plus" size={13} />
                Add device
              </button>
            }
          >
            <DeviceTable devices={shared.devices} shared={shared} />
          </Card>
        )}
        {signedIn && <Conflicts />}
        <Card
          title="Recent activity"
          actions={
            <button type="button" className="btn-link" onClick={() => go("Timeline")}>
              View timeline
            </button>
          }
        >
          {entries.length === 0 ? (
            <Empty>
              Nothing yet. Every change Slipstra makes here shows up, and can be undone.
            </Empty>
          ) : (
            <table className="t">
              <thead>
                <tr>
                  <th style={{ width: "20%" }}>Time</th>
                  <th style={{ width: "22%" }}>Event</th>
                  <th>Details</th>
                  <th className="right">Source</th>
                </tr>
              </thead>
              <tbody>
                {entries.slice(0, 7).map((e) => (
                  <tr key={e.id}>
                    <td className="muted-cell">{when(e.atMillis)}</td>
                    <td className="strong">{entryTitle(e)}</td>
                    <td>
                      {details(e)}
                      {e.undoneBy && (
                        <>
                          {" "}
                          <Tag>Undone</Tag>
                        </>
                      )}
                    </td>
                    <td className="right">
                      {e.kind === "rolled_back" ? (
                        <Status tone="off">Put back</Status>
                      ) : (
                        sentence(SOURCE_LABEL[e.source] ?? e.source)
                      )}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </Card>
      </div>
    </>
  );
}

const KIND_NAMES: Record<string, string> = {
  app: "apps",
  setting: "settings",
  extension: "extensions",
  look: "look",
  app_config: "app settings",
  dev: "dev tools",
  file: "files",
  font: "fonts",
  game_save: "saves",
};

function kindSummary(kinds: Set<string>): string {
  const names = [...kinds].map((k) => KIND_NAMES[k]).filter(Boolean);
  if (!names.length) return "Nothing yet";
  const s = names.slice(0, 4).join(", ");
  return `${s[0]?.toUpperCase()}${s.slice(1)}`;
}

/** The steps that did something, in a line. */
function details(e: TimelineEntry): string {
  const done = e.steps.filter((s) => s.outcome.status !== "skipped");
  if (e.error) return e.error;
  if (!done.length) return "Nothing could happen on this computer";
  const first = sentence(done[0]?.description ?? "");
  return done.length === 1 ? first : `${first} and ${done.length - 1} more`;
}
