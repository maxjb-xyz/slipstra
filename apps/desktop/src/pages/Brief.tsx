import { invoke } from "@tauri-apps/api/core";
import { Check, CircleAlert, ExternalLink, Globe, LogOut, Undo2 } from "lucide-react";
import { useCallback, useEffect, useState } from "react";
import type { Brief, BriefTask } from "../types";
import { AppIcon, Card, Icon, useAgentChange } from "../ui";

/** What's left to do here after a Move, refreshed whenever the agent reports a change. */
export function useBrief() {
  const [brief, setBrief] = useState<Brief | null>(null);
  const load = useCallback(() => {
    invoke<Brief>("move_brief").then(setBrief, () => setBrief(null));
  }, []);
  useEffect(load, [load]);
  useAgentChange(load);
  return { brief, reload: load };
}

const KIND_ICONS = {
  default_browser: Globe,
  failed: CircleAlert,
  sign_out: LogOut,
  sign_in: Globe,
} as const;

/**
 * "Finish setting up": apps to sign in to with a button that opens each, the default
 * browser to confirm, and anything that didn't come over. Sign-ins never travel, so this
 * is where the person picks them up.
 */
export function FinishUp({ title = "Finish setting up" }: { title?: string }) {
  const { brief, reload } = useBrief();
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  if (!brief || brief.tasks.length === 0) return null;
  const open = brief.tasks.filter((t) => !t.done);
  const done = brief.tasks.length - open.length;
  if (open.length === 0) return null;

  async function run(cmd: string, args: Record<string, unknown>, id: string | null) {
    setBusy(id ?? "all");
    setError(null);
    try {
      await invoke(cmd, args);
      reload();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(null);
    }
  }

  return (
    <Card
      title={title}
      count={open.length}
      className="brief"
      actions={
        <button
          type="button"
          className="btn-link"
          disabled={busy !== null}
          onClick={() => run("brief_mark", { id: null, done: true }, null)}
        >
          Close list
        </button>
      }
    >
      {error && <div className="banner danger">{error}</div>}
      {open.map((t) => (
        <TaskRow
          key={t.id}
          task={t}
          busy={busy === t.id}
          onAct={() => run("brief_act", { id: t.id }, t.id)}
          onDone={() => run("brief_mark", { id: t.id, done: true }, t.id)}
        />
      ))}
      <div className="card-foot">
        Sign-ins never leave a computer, so each app asks once here.
        {done > 0 && ` ${done} done.`}
      </div>
    </Card>
  );
}

function TaskRow({
  task,
  busy,
  onAct,
  onDone,
}: {
  task: BriefTask;
  busy: boolean;
  onAct: () => void;
  onDone: () => void;
}) {
  return (
    <div className="phase task">
      {task.itemId?.startsWith("app:") && task.kind !== "failed" ? (
        <AppIcon id={task.itemId} name={task.title} size={28} />
      ) : (
        <span className="task-icon">
          <Icon icon={KIND_ICONS[task.kind] ?? Undo2} size={16} />
        </span>
      )}
      <div className="task-text">
        <span className="name">{task.title}</span>
        <span className="muted">{task.detail}</span>
      </div>
      <div className="task-actions">
        {task.action && (
          <button type="button" className="btn-secondary btn-small" disabled={busy} onClick={onAct}>
            {task.action}
            <Icon icon={ExternalLink} size={13} />
          </button>
        )}
        <button
          type="button"
          className="btn-ghost btn-small"
          disabled={busy}
          onClick={onDone}
          aria-label={`Mark "${task.title}" done`}
          title="Mark done"
        >
          <Icon icon={Check} size={14} />
          Done
        </button>
      </div>
    </div>
  );
}
