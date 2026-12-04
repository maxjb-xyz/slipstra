// Small building blocks shared by the pages: the logo, app and OS icons, the page top bar,
// cards, stat cells, toggles and status dots. Every interface icon comes from Lucide.
import { invoke } from "@tauri-apps/api/core";
import {
  AppWindow,
  ChevronRight,
  FileText,
  Folder,
  Gamepad2,
  Globe,
  KeyRound,
  type LucideIcon,
  Palette,
  Puzzle,
  Settings2,
  SquareTerminal,
  Type,
  Wifi,
} from "lucide-react";
import { createContext, type ReactNode, useContext, useEffect, useState } from "react";
import type { SimpleIcon } from "simple-icons";
import { BRANDS, NAMED_BRANDS, OS_BRANDS } from "./brands";

/** A Lucide icon at the interface's size and stroke. */
export function Icon({ icon: I, size = 16 }: { icon: LucideIcon; size?: number }) {
  return <I className="icon" size={size} strokeWidth={1.75} aria-hidden="true" />;
}

/** Slipstra's app icon: the mark on its dark tile. */
export function Logo({ size = 22 }: { size?: number }) {
  return (
    <svg
      className="logo"
      width={size}
      height={size}
      viewBox="0 0 880 880"
      role="img"
      aria-label="Slipstra"
    >
      <rect width="880" height="880" rx="196" fill="#000" />
      <rect
        x="0.5"
        y="0.5"
        width="879"
        height="879"
        rx="196"
        fill="none"
        stroke="rgba(255,255,255,0.22)"
        strokeWidth="16"
      />
      <rect x="188" y="258" width="440" height="120" rx="60" fill="#2563eb" />
      <rect x="252" y="502" width="440" height="120" rx="60" fill="#fff" />
    </svg>
  );
}

/** Whether the app runs on macOS, where the window draws the traffic lights over the page. */
export function isMac(): boolean {
  return platform() === "mac";
}

export type Platform = "mac" | "windows" | "linux";

/** The operating system the window belongs to, which decides how its frame is drawn. */
export function platform(): Platform {
  const ua = navigator.userAgent;
  if (/Macintosh|Mac OS X/.test(ua)) return "mac";
  if (/Windows/.test(ua)) return "windows";
  return "linux";
}

/**
 * Marks the page with its OS (`html.mac`, `html.windows`, `html.linux`) and, where the system
 * material is showing behind the window (macOS sidebar, Windows 11 Mica), `html.material`.
 */
export function useWindowFrame() {
  useEffect(() => {
    const root = document.documentElement;
    const os = platform();
    for (const p of ["mac", "windows", "linux"]) root.classList.toggle(p, p === os);
    invoke<boolean>("window_material").then(
      (on) => root.classList.toggle("material", on === true),
      () => root.classList.remove("material"),
    );
  }, []);
}

/**
 * Minimize, maximize and close, drawn the way the OS draws them, for Windows and Linux where
 * the window has no system title bar. macOS keeps its own traffic lights.
 */
export function WindowControls() {
  const os = platform();
  const [maximized, setMaximized] = useState(false);
  useEffect(() => {
    if (os === "mac") return;
    let stop: (() => void) | undefined;
    let live = true;
    import("@tauri-apps/api/window")
      .then(async ({ getCurrentWindow }) => {
        const w = getCurrentWindow();
        const sync = () =>
          w.isMaximized().then(
            (m) => live && setMaximized(m),
            () => {},
          );
        sync();
        const off = await w.onResized(sync);
        if (live) stop = off;
        else off();
      })
      .catch(() => {});
    return () => {
      live = false;
      stop?.();
    };
  }, [os]);
  if (os === "mac") return null;
  const act = (what: "minimize" | "toggleMaximize" | "close") => () => {
    import("@tauri-apps/api/window")
      .then(({ getCurrentWindow }) => getCurrentWindow()[what]())
      .catch(() => {});
  };
  const glyphs = os === "windows" ? WIN_GLYPHS : GTK_GLYPHS;
  return (
    <div className={`window-controls ${os}`}>
      <button type="button" className="wc" aria-label="Minimize" onClick={act("minimize")}>
        {glyphs.minimize}
      </button>
      <button
        type="button"
        className="wc"
        aria-label={maximized ? "Restore" : "Maximize"}
        onClick={act("toggleMaximize")}
      >
        {maximized ? glyphs.restore : glyphs.maximize}
      </button>
      <button type="button" className="wc close" aria-label="Close" onClick={act("close")}>
        {glyphs.close}
      </button>
    </div>
  );
}

// Windows 11 caption glyphs (Segoe Fluent Icons shapes, 10px, hairline).
const winSvg = (d: ReactNode) => (
  <svg width="10" height="10" viewBox="0 0 10 10" aria-hidden="true">
    <g fill="none" stroke="currentColor" strokeWidth="1" shapeRendering="crispEdges">
      {d}
    </g>
  </svg>
);
const WIN_GLYPHS = {
  minimize: winSvg(<path d="M0 5.5h10" />),
  maximize: winSvg(<rect x="0.5" y="0.5" width="9" height="9" rx="1" />),
  restore: winSvg(
    <>
      <rect x="0.5" y="2.5" width="7" height="7" rx="1" />
      <path d="M2.5 2.5v-1a1 1 0 0 1 1-1h5a1 1 0 0 1 1 1v5a1 1 0 0 1-1 1h-1" />
    </>,
  ),
  close: winSvg(<path d="M0.5 0.5l9 9M9.5 0.5l-9 9" shapeRendering="geometricPrecision" />),
};

// Adwaita / Breeze-style symbolic glyphs, inside round buttons.
const gtkSvg = (d: ReactNode) => (
  <svg width="16" height="16" viewBox="0 0 16 16" aria-hidden="true">
    <g fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round">
      {d}
    </g>
  </svg>
);
const GTK_GLYPHS = {
  minimize: gtkSvg(<path d="M5 10.5h6" />),
  maximize: gtkSvg(<rect x="4.75" y="4.75" width="6.5" height="6.5" rx="1" />),
  restore: gtkSvg(
    <>
      <rect x="4.75" y="6.25" width="5" height="5" rx="1" />
      <path d="M6.75 4.75h3.5a1 1 0 0 1 1 1v3.5" />
    </>,
  ),
  close: gtkSvg(<path d="M5.5 5.5l5 5M10.5 5.5l-5 5" />),
};

// ---- App icons --------------------------------------------------------------------------

/** Icons of apps installed here, read from the system once per launch. */
const IconsContext = createContext<Record<string, string>>({});

export function AppIconsProvider({ children }: { children: ReactNode }) {
  const [icons, setIcons] = useState<Record<string, string>>({});
  useEffect(() => {
    invoke<Record<string, string>>("app_icons").then(
      (i) => setIcons(i ?? {}),
      () => {},
    );
  }, []);
  return <IconsContext.Provider value={icons}>{children}</IconsContext.Provider>;
}

const KIND_ICON: Record<string, LucideIcon> = {
  app: AppWindow,
  extension: Puzzle,
  game: Gamepad2,
  setting: Settings2,
  look: Palette,
  file: FileText,
  font: Type,
  folder: Folder,
  key: KeyRound,
  dev: SquareTerminal,
  wifi: Wifi,
  browser: Globe,
};

function luminance(hex: string): number {
  const n = Number.parseInt(hex, 16);
  const [r, g, b] = [(n >> 16) & 255, (n >> 8) & 255, n & 255];
  return (0.299 * r + 0.587 * g + 0.114 * b) / 255;
}

function Brand({ icon, size }: { icon: SimpleIcon; size: number }) {
  // Near-black brands sit on a dark tile with a white mark, so they don't vanish.
  const dark = luminance(icon.hex) < 0.16;
  const light = luminance(icon.hex) > 0.85;
  return (
    <span
      className="app-icon mark"
      style={{
        width: size,
        height: size,
        background: dark ? "#1f1f1f" : `#${icon.hex}`,
      }}
    >
      <svg viewBox="0 0 24 24" width={size * 0.58} height={size * 0.58} aria-hidden="true">
        <path d={icon.path} fill={light ? "#000" : "#fff"} />
      </svg>
    </span>
  );
}

/**
 * An app's icon: the real one from this computer when it's installed, the catalog's brand
 * mark when it isn't, or a neutral tile with the icon for its kind.
 */
export function AppIcon({
  id,
  name,
  kind = "app",
  size = 24,
}: {
  /** Catalog id, like "vscode" (an item id "app:vscode" works too). */
  id?: string;
  name: string;
  kind?: keyof typeof KIND_ICON;
  size?: number;
}) {
  const icons = useContext(IconsContext);
  const key = id?.replace(/^app:/, "");
  const real = key ? icons[key] : undefined;
  if (real) {
    return (
      <img
        className="app-icon real"
        src={real}
        width={size}
        height={size}
        alt=""
        draggable={false}
      />
    );
  }
  const brand = (key && BRANDS[key]) || NAMED_BRANDS[name.toLowerCase()];
  if (brand) return <Brand icon={brand} size={size} />;
  const I = KIND_ICON[kind] ?? AppWindow;
  return (
    <span className="app-icon neutral" style={{ width: size, height: size }}>
      <I size={Math.round(size * 0.6)} strokeWidth={1.75} aria-hidden="true" />
    </span>
  );
}

/** The operating system's mark. Windows' four panes are drawn here; it isn't in Simple Icons. */
export function OsLogo({ os, size = 15 }: { os: string; size?: number }) {
  const brand = OS_BRANDS[os as keyof typeof OS_BRANDS];
  return (
    <svg className="os-logo" viewBox="0 0 24 24" width={size} height={size} aria-hidden="true">
      {brand ? (
        <path d={brand.path} fill="currentColor" />
      ) : (
        <path
          fill="currentColor"
          d="M1.5 3.6 10 2.4v8.8H1.5zm9.6-1.4L22.5.6v10.6H11.1zM1.5 12.3H10v8.8l-8.5-1.2zm9.6 0h11.4v10.6l-11.4-1.6z"
        />
      )}
    </svg>
  );
}

export function osName(os: string): string {
  return { macos: "macOS", windows: "Windows", linux: "Linux" }[os] ?? os;
}

// ---- Layout -----------------------------------------------------------------------------

/**
 * The bar at the top of a page: a title or breadcrumb on the left, actions on the right. It
 * also drags the window, since the window has no title bar of its own on macOS.
 */
export function TopBar({ title, children }: { title: ReactNode; children?: ReactNode }) {
  return (
    <header className="topbar" data-tauri-drag-region>
      <div className="topbar-title" data-tauri-drag-region>
        {title}
      </div>
      <div className="topbar-actions">{children}</div>
    </header>
  );
}

export function Crumbs({ parts }: { parts: string[] }) {
  return (
    <span className="crumbs" data-tauri-drag-region>
      {parts.map((p, i) => (
        <span key={p} className={i === parts.length - 1 ? "crumb current" : "crumb"}>
          {i > 0 && <Icon icon={ChevronRight} size={13} />}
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
  onClick,
}: {
  label: string;
  value: ReactNode;
  sub?: ReactNode;
  dot?: "ok" | "warn" | "off";
  onClick?: () => void;
}) {
  const body = (
    <>
      <div className="stat-label">{label}</div>
      <div className="stat-value">
        {dot && <Dot tone={dot} />}
        <span className="stat-text" title={typeof value === "string" ? value : undefined}>
          {value}
        </span>
      </div>
      {sub && (
        <div className="stat-sub" title={typeof sub === "string" ? sub : undefined}>
          {sub}
        </div>
      )}
    </>
  );
  return onClick ? (
    <button type="button" className="stat clickable" onClick={onClick}>
      {body}
    </button>
  ) : (
    <div className="stat">{body}</div>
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

/** A small keyboard shortcut hint. */
export function Kbd({ children }: { children: ReactNode }) {
  return <kbd>{children}</kbd>;
}

export function Tag({ children, tone }: { children: ReactNode; tone?: "accent" }) {
  return <span className={tone ? `tag ${tone}` : "tag"}>{children}</span>;
}

export function Empty({
  icon,
  title,
  children,
}: {
  icon?: LucideIcon;
  title?: string;
  children?: ReactNode;
}) {
  return (
    <div className="empty">
      {icon && (
        <span className="empty-icon">
          <Icon icon={icon} size={18} />
        </span>
      )}
      {title && <div className="empty-title">{title}</div>}
      {children && <div className="empty-text">{children}</div>}
    </div>
  );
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

/** "Today", "Yesterday" or "Nov 29", for grouping lists by day. */
export function dayLabel(millis: number, now = new Date()): string {
  const day = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
  if (millis >= day) return "Today";
  if (millis >= day - 86_400_000) return "Yesterday";
  return new Date(millis).toLocaleDateString([], {
    weekday: "long",
    month: "short",
    day: "numeric",
  });
}

export function timeOnly(millis: number): string {
  return new Date(millis).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
}

/* The agent tells the app when something changed, so pages update right away instead of
   waiting for their next poll. One long-poll is shared by every page. */
const changeListeners = new Set<() => void>();
let watching = false;

let pendingNotify: ReturnType<typeof setTimeout> | undefined;

/** Tell the pages, at most once per burst: a Move or a sync can report many changes in a
 * row, and each page reload asks the agent for its data again. */
function notifyChange() {
  if (pendingNotify) return;
  pendingNotify = setTimeout(() => {
    pendingNotify = undefined;
    for (const fn of changeListeners) fn();
  }, 250);
}

async function watchAgent() {
  let since = 0;
  while (changeListeners.size > 0) {
    try {
      const started = Date.now();
      const seq = await invoke<number>("wait_for_change", { since });
      if (typeof seq === "number" && seq !== since) {
        since = seq;
        notifyChange();
      } else if (Date.now() - started < 1000) {
        // An answer that came back at once with nothing new: don't spin.
        await new Promise((r) => setTimeout(r, 5000));
      }
    } catch {
      // The agent is restarting or too old to answer; the pages' slow polls cover it.
      await new Promise((r) => setTimeout(r, 5000));
    }
  }
  watching = false;
}

/** Call `fn` whenever the agent reports a change (a login approved, a sync, a Move step). */
export function useAgentChange(fn: () => void) {
  useEffect(() => {
    changeListeners.add(fn);
    if (!watching) {
      watching = true;
      void watchAgent();
    }
    return () => {
      changeListeners.delete(fn);
    };
  }, [fn]);
}

// ---- Loading ------------------------------------------------------------------------------

/** Placeholder rows shaped like the list that's coming, instead of a spinner. */
export function SkeletonRows({ rows = 6, icon = true }: { rows?: number; icon?: boolean }) {
  return (
    <div className="skeleton-rows" role="status" aria-busy="true" aria-label="Loading">
      {Array.from({ length: rows }, (_, i) => (
        // biome-ignore lint/suspicious/noArrayIndexKey: placeholders have no identity
        <div className="skeleton-row" key={i} style={{ animationDelay: `${i * 60}ms` }}>
          {icon && <span className="skel skel-icon" />}
          <span className="skel" style={{ width: `${28 + ((i * 37) % 30)}%` }} />
          <span className="skel skel-short" />
          <span className="skel skel-pill" />
        </div>
      ))}
    </div>
  );
}

/** Where an app can go: each OS's mark, dimmed where it can't, ringed where another app
 * stands in for it. */
export function RunsOn({ runsOn }: { runsOn: { os: string; instead?: string }[] }) {
  return (
    <span className="runs-on">
      {(["macos", "windows", "linux"] as const).map((os) => {
        const r = runsOn.find((x) => x.os === os);
        const title = !r
          ? `Not on ${osName(os)}`
          : r.instead
            ? `${r.instead} on ${osName(os)}`
            : `Installs on ${osName(os)}`;
        return (
          <span
            key={os}
            className={!r ? "os-chip off" : r.instead ? "os-chip alt" : "os-chip"}
            title={title}
            role="img"
            aria-label={title}
          >
            <OsLogo os={os} size={13} />
          </span>
        );
      })}
    </span>
  );
}

/** Accent colors by name, as Slipstra carries them between computers. */
export const ACCENT_COLORS: Record<string, string> = {
  blue: "#007aff",
  teal: "#2190a4",
  green: "#62ba46",
  yellow: "#ffc600",
  orange: "#f7821b",
  red: "#e0383e",
  pink: "#f74f9e",
  purple: "#a550a7",
  graphite: "#8c8c8c",
};
