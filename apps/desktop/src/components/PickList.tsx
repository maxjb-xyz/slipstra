import { useState } from "react";
import { formatBytes } from "../types";

export interface PickItem {
  id: string;
  label: string;
  sizeBytes?: number;
}

interface Props {
  title: string;
  subtitle?: string;
  items: PickItem[];
  selected: Set<string>;
  onChange: (next: Set<string>) => void;
  defaultOpen?: boolean;
}

/**
 * An expandable row for apps that hold their own collections (Steam games, browser profiles):
 * a header with a tri-state checkbox and a count, and a checklist of its items.
 */
export function PickList({ title, subtitle, items, selected, onChange, defaultOpen }: Props) {
  const [open, setOpen] = useState(defaultOpen ?? false);
  const picked = items.filter((i) => selected.has(i.id));
  const all = items.length > 0 && picked.length === items.length;
  const some = picked.length > 0 && !all;
  const total = picked.reduce((sum, i) => sum + (i.sizeBytes ?? 0), 0);

  const toggleAll = () => {
    const next = new Set(selected);
    for (const i of items) {
      if (all) next.delete(i.id);
      else next.add(i.id);
    }
    onChange(next);
  };
  const toggle = (id: string) => {
    const next = new Set(selected);
    if (next.has(id)) next.delete(id);
    else next.add(id);
    onChange(next);
  };

  return (
    <div className="picklist">
      <div className="picklist-head">
        <input
          type="checkbox"
          aria-label={`Select all in ${title}`}
          checked={all}
          ref={(el) => {
            if (el) el.indeterminate = some;
          }}
          onChange={toggleAll}
        />
        <button
          type="button"
          className="picklist-title"
          aria-expanded={open}
          onClick={() => setOpen(!open)}
        >
          <span className="chevron">{open ? "▾" : "▸"}</span>
          <span>{title}</span>
          {subtitle && <span className="muted"> · {subtitle}</span>}
        </button>
        <span className="muted count">
          {picked.length} of {items.length}
          {total > 0 && ` · ${formatBytes(total)}`}
        </span>
      </div>
      {open && (
        <ul className="picklist-items">
          {items.length === 0 && <li className="muted">Nothing here.</li>}
          {items.map((i) => (
            <li key={i.id}>
              <label>
                <input type="checkbox" checked={selected.has(i.id)} onChange={() => toggle(i.id)} />
                <span>{i.label}</span>
                {i.sizeBytes ? (
                  <span className="muted size">{formatBytes(i.sizeBytes)}</span>
                ) : null}
              </label>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}
