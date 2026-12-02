import { invoke } from "@tauri-apps/api/core";
import {
  ArrowRightLeft,
  ChevronDown,
  ChevronRight,
  Download,
  History,
  type LucideIcon,
  RefreshCw,
  SquareTerminal,
  Undo2,
  User,
} from "lucide-react";
import { Fragment, useCallback, useEffect, useState } from "react";
import { sentence } from "../text";
import type { Outcome, TimelineEntry } from "../types";
import { Card, dayLabel, Empty, Icon, Status, Tag, TopBar, timeOnly } from "../ui";

/** Where a change came from, in a word, with its icon. */
export const SOURCES: Record<string, [string, LucideIcon]> = {
  cli: ["Command line", SquareTerminal],
  desktop: ["You", User],
  sync: ["Sync", RefreshCw],
  move: ["Move", ArrowRightLeft],
  update: ["App update", Download],
  undo: ["Undo", Undo2],
};

export function Source({ source }: { source: string }) {
  const [label, icon] = SOURCES[source] ?? [sentence(source), RefreshCw];
  return (
    <span className="source">
      <Icon icon={icon} size={13} />
      {label}
    </span>
  );
}

const NOUN: Record<string, [string, string]> = {
  app: ["App", "Apps"],
  setting: ["Setting", "Settings"],
  extension: ["Extension", "Extensions"],
  look: ["Look", "Look"],
  app_config: ["App setting", "App settings"],
  dev: ["Developer tool", "Developer tools"],
  file: ["File", "Files"],
  font: ["Font", "Fonts"],
  game_save: ["Game save", "Game saves"],
};

/** The steps that did something here, or all of them when none did. */
function meaningful(e: TimelineEntry) {
  const did = e.steps.filter((s) => s.outcome.status !== "skipped");
  return did.length ? did : e.steps;
}

/** A short name for what an entry did, like "Settings synced" or "App updated". */
export function entryTitle(e: TimelineEntry): string {
  if (e.kind === "undo" || e.kind === "undo_incomplete") return "Change undone";
  if (e.kind === "rolled_back") return "Change put back";
  if (e.source === "update") return "App updated";
  if (e.source === "move") return "Moved to this computer";
  const steps = meaningful(e);
  const cats = new Set(steps.map((s) => s.item.category));
  const verb = e.source === "sync" ? "synced" : "changed";
  if (cats.size === 1) {
    const [one, many] = NOUN[[...cats][0] ?? ""] ?? ["Item", "Items"];
    return `${steps.length === 1 ? one : many} ${verb}`;
  }
  return e.source === "sync" ? "Synced" : "Changed here";
}

/** The steps that did something, in a line. */
export function entryDetails(e: TimelineEntry): string {
  if (e.error) return e.error;
  const steps = meaningful(e);
  if (!steps.length) return "Nothing to do";
  const first = sentence(steps[0]?.description ?? "");
  return steps.length === 1 ? first : `${first} and ${steps.length - 1} more`;
}

function outcomeText(o: Outcome): string {
  switch (o.status) {
    case "done":
      return "Done";
    case "restored":
      return "Put back";
    case "not_run":
      return "Not run";
    case "skipped":
      return sentence(o.reason);
    case "failed":
      return sentence(o.error);
    case "restore_failed":
      return `Couldn't put back: ${o.error}`;
  }
}

const TONE: Record<Outcome["status"], "ok" | "warn" | "off" | "idle"> = {
  done: "ok",
  restored: "ok",
  not_run: "idle",
  skipped: "idle",
  failed: "off",
  restore_failed: "off",
};

function Result({ e }: { e: TimelineEntry }) {
  const n = (st: Outcome["status"]) => e.steps.filter((s) => s.outcome.status === st).length;
  const done = n("done") + n("restored");
  const failed = n("failed") + n("restore_failed");
  const skipped = n("skipped");
  if (!done && !failed) return <span className="muted">Nothing to do here</span>;
  return (
    <span className="nowrap">
      {done} done
      {failed > 0 && <span className="error"> · {failed} failed</span>}
      {skipped > 0 && <span className="muted"> · {skipped} skipped</span>}
    </span>
  );
}

/** Every change Slipstra made to this computer, with undo for the newest one. */
export function Timeline() {
  const [entries, setEntries] = useState<TimelineEntry[] | null>(null);
  const [open, setOpen] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const load = useCallback(() => {
    invoke<TimelineEntry[]>("timeline").then(
      (e) => {
        setEntries(e);
        setError(null);
      },
      (e) => setError(String(e)),
    );
  }, []);
  useEffect(load, [load]);

  // Only the newest applied change that hasn't been undone can be undone.
  const undoable = entries?.find((e) => e.kind === "applied" && !e.undoneBy)?.id;

  async function undo(id: string) {
    setBusy(true);
    try {
      await invoke("undo", { entryId: id });
      load();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  let lastDay = "";
  return (
    <>
      <TopBar title="Timeline">
        <button
          type="button"
          className="btn-secondary"
          disabled={!undoable || busy}
          onClick={() => undoable && undo(undoable)}
        >
          <Icon icon={Undo2} size={14} />
          Undo last change
        </button>
      </TopBar>
      <div className="page">
        {error && <div className="banner danger">{error}</div>}
        <Card title="Changes on this computer" count={entries?.length}>
          {entries && entries.length === 0 && (
            <Empty icon={History} title="Nothing yet">
              Every change Slipstra makes on this computer shows up here, and the newest can be
              undone.
            </Empty>
          )}
          {entries && entries.length > 0 && (
            <table className="t timeline">
              <colgroup>
                <col style={{ width: 92 }} />
                <col />
                <col style={{ width: 150 }} />
                <col style={{ width: 190 }} />
                <col style={{ width: 110 }} />
              </colgroup>
              <thead>
                <tr>
                  <th>Time</th>
                  <th>Change</th>
                  <th>From</th>
                  <th>Result</th>
                  <th className="right">Status</th>
                </tr>
              </thead>
              <tbody>
                {entries.map((e) => {
                  const expanded = open === e.id;
                  const day = dayLabel(e.atMillis);
                  const header = day !== lastDay;
                  lastDay = day;
                  return (
                    <Fragment key={e.id}>
                      {header && (
                        <tr className="day-row">
                          <td colSpan={5}>{day}</td>
                        </tr>
                      )}
                      <tr
                        className={expanded ? "clickable open" : "clickable"}
                        onClick={() => setOpen(expanded ? null : e.id)}
                      >
                        <td className="muted-cell nowrap">{timeOnly(e.atMillis)}</td>
                        <td className="change-cell">
                          <span className="chev">
                            <Icon icon={expanded ? ChevronDown : ChevronRight} size={14} />
                          </span>
                          <span className="two-line">
                            <span className="strong">{entryTitle(e)}</span>
                            <span className="muted ellipsis">{entryDetails(e)}</span>
                          </span>
                        </td>
                        <td>
                          <Source source={e.source} />
                        </td>
                        <td>
                          <Result e={e} />
                        </td>
                        <td className="right">
                          {e.id === undoable ? (
                            <button
                              type="button"
                              className="btn-secondary btn-small"
                              disabled={busy}
                              onClick={(ev) => {
                                ev.stopPropagation();
                                undo(e.id);
                              }}
                            >
                              <Icon icon={Undo2} size={13} />
                              Undo
                            </button>
                          ) : e.undoneBy ? (
                            <Tag>Undone</Tag>
                          ) : e.kind === "undo" || e.kind === "undo_incomplete" ? (
                            <Status tone={e.kind === "undo" ? "ok" : "warn"}>Undone</Status>
                          ) : e.kind === "rolled_back" ? (
                            <Status tone="off">Put back</Status>
                          ) : e.steps.some((s) => s.outcome.status === "failed") ? (
                            <Status tone="warn">Partly</Status>
                          ) : (
                            <Status tone="ok">Applied</Status>
                          )}
                        </td>
                      </tr>
                      {expanded && (
                        <tr className="steps-row">
                          <td />
                          <td colSpan={4}>
                            <ul className="steps-list">
                              {e.steps.map((s) => (
                                <li key={`${s.item.id}-${s.action}`}>
                                  <span className={`sdot ${TONE[s.outcome.status]}`} />
                                  <span className="ellipsis">{sentence(s.description)}</span>
                                  <span
                                    className={
                                      s.outcome.status === "failed" ? "error outcome" : "outcome"
                                    }
                                    title={outcomeText(s.outcome)}
                                  >
                                    {outcomeText(s.outcome)}
                                  </span>
                                </li>
                              ))}
                            </ul>
                          </td>
                        </tr>
                      )}
                    </Fragment>
                  );
                })}
              </tbody>
            </table>
          )}
        </Card>
      </div>
    </>
  );
}
