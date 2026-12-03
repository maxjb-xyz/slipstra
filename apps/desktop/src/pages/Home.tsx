import { invoke } from "@tauri-apps/api/core";
import { ArrowRight, ArrowRightLeft, History, Plus } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import { type Page, type Shared, syncedIds } from "../App";
import type { TimelineEntry } from "../types";
import { Card, dayLabel, Empty, Icon, Stat, Tag, TopBar, useAgentChange, when } from "../ui";
import { FinishUp } from "./Brief";
import { Conflicts, DeviceTable, PendingApprovals } from "./Devices";
import { entryDetails, entryTitle, Source } from "./Timeline";

/** Where things stand: sync, computers, recent changes, and anything that needs the person. */
export function Home({
  go,
  shared,
  moveHere,
}: {
  go: (p: Page) => void;
  shared: Shared;
  moveHere: boolean;
}) {
  const [entries, setEntries] = useState<TimelineEntry[]>([]);

  const load = useCallback(() => {
    invoke<TimelineEntry[]>("timeline").then(setEntries, () => {});
  }, []);
  useEffect(() => {
    load();
    const id = setInterval(load, 30000);
    return () => clearInterval(id);
  }, [load]);
  useAgentChange(load);

  const status = shared.sync?.status;
  const approved = shared.devices.filter((d) => d.status === "approved");
  const synced = syncedIds(shared.sync);
  const kinds = new Set(
    (shared.sync?.items ?? []).filter((i) => synced.has(i.id)).map((i) => i.category),
  );
  const latest = entries.find((e) => e.kind === "applied");

  const syncValue = !status
    ? "Connecting"
    : status.lastError
      ? "Offline"
      : status.pending
        ? "Syncing"
        : "Up to date";
  const syncTone = !status || status.lastError ? "off" : status.pending ? "warn" : "ok";
  const updates = shared.updates;

  return (
    <>
      <TopBar title="Overview">
        <button type="button" className="btn-primary" onClick={() => go("Move")}>
          <Icon icon={ArrowRightLeft} size={14} />
          Move to new computer
        </button>
      </TopBar>
      <div className="page">
        {moveHere && (
          <div className="banner">
            <span className="banner-icon">
              <Icon icon={ArrowRightLeft} size={16} />
            </span>
            <div className="banner-text">
              <div className="strong">Your setup is ready to come over</div>
              <div className="muted">
                Review what your other computers bring to this one. Nothing changes until you start.
              </div>
            </div>
            <button type="button" className="btn-primary" onClick={() => go("Move")}>
              Review and start
              <Icon icon={ArrowRight} size={14} />
            </button>
          </div>
        )}
        <PendingApprovals shared={shared} />
        <FinishUp />
        <div className="stats">
          <Stat
            label="Sync status"
            dot={syncTone}
            value={syncValue}
            sub={
              status?.lastError
                ? "Changes are kept and sent when you're back online"
                : `${approved.length} ${approved.length === 1 ? "device" : "devices"} in sync`
            }
            onClick={() => go("Devices")}
          />
          <Stat
            label="Last change"
            value={latest ? shortWhen(latest.atMillis) : "None yet"}
            sub={latest ? lastChangeSub(latest) : "Changes Slipstra makes show here"}
            onClick={() => go("Timeline")}
          />
          <Stat
            label="Items synced"
            value={synced.size}
            sub={kindSummary(kinds)}
            onClick={() => go("My Setup")}
          />
          <Stat
            label="Updates available"
            value={updates === null ? "…" : updates.length}
            sub={
              updates?.length
                ? updates
                    .slice(0, 3)
                    .map((u) => u.name)
                    .join(", ")
                : "Your apps are up to date"
            }
            onClick={() => go("Updates")}
          />
        </div>
        <Card
          title="Devices"
          count={approved.length}
          actions={
            <button type="button" className="btn-secondary btn-small" onClick={() => go("Move")}>
              <Icon icon={Plus} size={13} />
              Add device
            </button>
          }
        >
          <DeviceTable devices={approved} shared={shared} />
        </Card>
        <Conflicts />
        <Card
          title="Recent activity"
          actions={
            <button type="button" className="btn-link" onClick={() => go("Timeline")}>
              View timeline
              <Icon icon={ArrowRight} size={13} />
            </button>
          }
        >
          {entries.length === 0 ? (
            <Empty icon={History} title="Nothing yet">
              Every change Slipstra makes here shows up, and can be undone.
            </Empty>
          ) : (
            <table className="t fixed">
              <colgroup>
                <col style={{ width: 170 }} />
                <col style={{ width: 200 }} />
                <col />
                <col style={{ width: 140 }} />
              </colgroup>
              <thead>
                <tr>
                  <th>Time</th>
                  <th>Event</th>
                  <th>Details</th>
                  <th className="right">From</th>
                </tr>
              </thead>
              <tbody>
                {entries.slice(0, 6).map((e) => (
                  <tr key={e.id}>
                    <td className="muted-cell nowrap">{when(e.atMillis)}</td>
                    <td className="strong ellipsis">{entryTitle(e)}</td>
                    <td className="ellipsis">
                      {entryDetails(e)}
                      {e.undoneBy && (
                        <>
                          {" "}
                          <Tag>Undone</Tag>
                        </>
                      )}
                    </td>
                    <td className="right">
                      <Source source={e.source} />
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
  if (!names.length) return "Nothing yet. Pick what to sync in My Setup";
  const s = names.slice(0, 4).join(", ");
  return `${s[0]?.toUpperCase()}${s.slice(1)}`;
}

/** A time short enough for a stat: "6:05 AM" today, else "Yesterday" or "Nov 29". */
function shortWhen(millis: number, now = new Date()): string {
  const day = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
  if (millis >= day) return when(millis, now);
  if (millis >= day - 86_400_000) return dayLabel(millis, now);
  return new Date(millis).toLocaleDateString([], { month: "short", day: "numeric" });
}

/** The change itself, after its time when the stat shows only the day. */
function lastChangeSub(e: TimelineEntry, now = new Date()): string {
  const today = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
  if (e.atMillis >= today) return entryDetails(e);
  const time = new Date(e.atMillis).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
  return `${time} · ${entryDetails(e)}`;
}
