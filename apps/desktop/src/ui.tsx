// Small building blocks shared by the pages: icons, the page top bar, tables, stat cells,
// toggles, status dots and app tiles.
import type { ReactNode } from "react";

const PATHS: Record<string, ReactNode> = {
  home: (
    <>
      <path d="M3 10.5 12 3l9 7.5" />
      <path d="M5 9.5V20h5v-6h4v6h5V9.5" />
    </>
  ),
  setup: (
    <>
      <rect x="3" y="4" width="18" height="12" rx="2" />
      <path d="M8 20h8M12 16v4" />
    </>
  ),
  devices: (
    <>
      <rect x="2" y="5" width="14" height="10" rx="1.5" />
      <rect x="17" y="8" width="5" height="11" rx="1" />
      <path d="M5 19h9" />
    </>
  ),
  clock: (
    <>
      <circle cx="12" cy="12" r="9" />
      <path d="M12 7v5l3 2" />
    </>
  ),
  download: (
    <>
      <path d="M12 4v11M7 10l5 5 5-5" />
      <path d="M4 20h16" />
    </>
  ),
  compass: (
    <>
      <circle cx="12" cy="12" r="9" />
      <path d="m15.5 8.5-2 5-5 2 2-5z" />
    </>
  ),
  clipboard: (
    <>
      <rect x="5" y="4" width="14" height="17" rx="2" />
      <path d="M9 4h6v3H9z" />
    </>
  ),
  move: (
    <>
      <path d="M4 12h13M13 7l5 5-5 5" />
      <path d="M20 5v14" />
    </>
  ),
  settings: (
    <>
      <circle cx="12" cy="12" r="3" />
      <path d="M12 2v3M12 19v3M4.9 4.9 7 7M17 17l2.1 2.1M2 12h3M19 12h3M4.9 19.1 7 17M17 7l2.1-2.1" />
    </>
  ),
  undo: (
    <>
      <path d="M9 14 4 9l5-5" />
      <path d="M4 9h10a6 6 0 0 1 0 12h-3" />
    </>
  ),
  plus: <path d="M12 5v14M5 12h14" />,
  search: (
    <>
      <circle cx="11" cy="11" r="7" />
      <path d="m20 20-4-4" />
    </>
  ),
  chevron: <path d="m6 9 6 6 6-6" />,
  right: <path d="m9 6 6 6-6 6" />,
  check: <path d="m5 12 5 5 9-10" />,
  folder: (
    <path d="M3 6.5A1.5 1.5 0 0 1 4.5 5H9l2 2h8.5A1.5 1.5 0 0 1 21 8.5v9a1.5 1.5 0 0 1-1.5 1.5h-15A1.5 1.5 0 0 1 3 17.5z" />
  ),
  terminal: (
    <>
      <rect x="3" y="4" width="18" height="16" rx="2" />
      <path d="m7 9 3 3-3 3M12 15h5" />
    </>
  ),
  game: (
    <>
      <rect x="2" y="7" width="20" height="11" rx="4" />
      <path d="M7 11v4M5 13h4M16 12h.01M18 14h.01" />
    </>
  ),
  font: <path d="M5 20 12 4l7 16M8 14h8" />,
  key: (
    <>
      <circle cx="8" cy="15" r="4" />
      <path d="m11 12 9-9M17 6l3 3" />
    </>
  ),
  apple: (
    <>
      <path d="M12 7c1-2 3-3 4-3 0 2-1 3-4 3z" />
      <path d="M12 8c-2-1-6-1-7 3s1 9 4 9c1 0 2-1 3-1s2 1 3 1c2 0 4-3 5-6-2-1-3-3-2-5-1-1-3-2-6-1z" />
    </>
  ),
  windows: (
    <>
      <path d="M3 5.5 10.5 4.5v7H3zM12 4.3 21 3v8.5h-9zM3 12.5h7.5v7L3 18.5zM12 12.5h9V21l-9-1.3z" />
    </>
  ),
  linux: (
    <>
      <rect x="3" y="4" width="18" height="16" rx="2" />
      <path d="m7 9 3 3-3 3M12 15h5" />
    </>
  ),
  globe: (
    <>
      <circle cx="12" cy="12" r="9" />
      <path d="M3 12h18M12 3c3 3 3 15 0 18M12 3c-3 3-3 15 0 18" />
    </>
  ),
};

export function Icon({ name, size = 16 }: { name: string; size?: number }) {
  return (
    <svg
      className="icon"
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.7"
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      {PATHS[name] ?? null}
    </svg>
  );
}

export function osIcon(os: string): string {
  return os === "macos" ? "apple" : os === "windows" ? "windows" : "linux";
}

export function osName(os: string): string {
  return { macos: "macOS", windows: "Windows", linux: "Linux" }[os] ?? os;
}

/** The bar at the top of a page: a title or breadcrumb on the left, actions on the right. */
export function TopBar({ title, children }: { title: ReactNode; children?: ReactNode }) {
  return (
    <header className="topbar">
      <div className="topbar-title">{title}</div>
      <div className="topbar-actions">{children}</div>
    </header>
  );
}

export function Crumbs({ parts }: { parts: string[] }) {
  return (
    <span className="crumbs">
      {parts.map((p, i) => (
        <span key={p} className={i === parts.length - 1 ? "crumb current" : "crumb"}>
          {i > 0 && <Icon name="right" size={12} />}
          {p}
        </span>
      ))}
    </span>
  );
}

/** A bordered card with a header row (title, count, actions) above a table or rows. */
export function Card({
  title,
  count,
  actions,
  children,
  className,
}: {
  title?: ReactNode;
  count?: ReactNode;
  actions?: ReactNode;
  children: ReactNode;
  className?: string;
}) {
  return (
    <section className={className ? `card ${className}` : "card"}>
      {(title || actions) && (
        <div className="card-head">
          <div className="card-title">
            {title}
            {count !== undefined && <span className="count">{count}</span>}
          </div>
          {actions && <div className="card-actions">{actions}</div>}
        </div>
      )}
      {children}
    </section>
  );
}

export function Stat({
  label,
  value,
  sub,
  dot,
}: {
  label: string;
  value: ReactNode;
  sub?: ReactNode;
  dot?: "ok" | "warn" | "off";
}) {
  return (
    <div className="stat">
      <div className="stat-label">{label}</div>
      <div className="stat-value">
        {dot && <Dot tone={dot} />}
        {value}
      </div>
      {sub && <div className="stat-sub">{sub}</div>}
    </div>
  );
}

export function Dot({ tone }: { tone: "ok" | "warn" | "off" | "idle" }) {
  return <span className={`sdot ${tone}`} />;
}

export function Status({
  tone,
  children,
}: {
  tone: "ok" | "warn" | "off" | "idle";
  children: ReactNode;
}) {
  return (
    <span className="status">
      <Dot tone={tone} />
      {children}
    </span>
  );
}

export function Toggle({
  on,
  onChange,
  label,
  disabled,
}: {
  on: boolean;
  onChange: (on: boolean) => void;
  label: string;
  disabled?: boolean;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={on}
      aria-label={label}
      disabled={disabled}
      className={on ? "switch on" : "switch"}
      onClick={() => onChange(!on)}
    >
      <span />
    </button>
  );
}

const TILE_COLORS = [
  "#7c3aed",
  "#e5484d",
  "#2f80ed",
  "#1db954",
  "#6e56cf",
  "#2563eb",
  "#e5484d",
  "#4a154b",
  "#1d63ed",
  "#f97316",
  "#3a3a3a",
  "#0f766e",
];

/** A letter tile standing in for an app's icon. */
export function Tile({ name, icon }: { name: string; icon?: string }) {
  let h = 0;
  for (const c of name) h = (h * 31 + c.charCodeAt(0)) >>> 0;
  const letter = name.replace(/^[^A-Za-z0-9]+/, "")[0]?.toUpperCase() ?? "?";
  return (
    <span className="tile" style={{ background: TILE_COLORS[h % TILE_COLORS.length] }}>
      {icon ? <Icon name={icon} size={13} /> : letter}
    </span>
  );
}

export function Tag({ children }: { children: ReactNode }) {
  return <span className="tag">{children}</span>;
}

export function Empty({ children }: { children: ReactNode }) {
  return <div className="empty">{children}</div>;
}

/** "3:38 AM", "Yesterday, 11:05 PM" or "Nov 29, 6:12 PM". */
export function when(millis: number, now = new Date()): string {
  const d = new Date(millis);
  const time = d.toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
  const day = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
  if (millis >= day) return time;
  if (millis >= day - 86_400_000) return `Yesterday, ${time}`;
  return `${d.toLocaleDateString([], { month: "short", day: "numeric" })}, ${time}`;
}
