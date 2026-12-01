import { useState } from "react";
import { PickList } from "../components/PickList";
import { formatBytes, type ScanReport } from "../types";

const TABS = ["Apps", "Settings", "Extensions", "Look", "Files"] as const;
type Tab = (typeof TABS)[number];

interface Props {
  report: ScanReport;
  selected: Set<string>;
  onSelect: (next: Set<string>) => void;
}

export function MySetup({ report, selected, onSelect }: Props) {
  const [tab, setTab] = useState<Tab>("Apps");
  return (
    <>
      <div className="tabs" role="tablist">
        {TABS.map((t) => (
          <button
            key={t}
            type="button"
            role="tab"
            aria-selected={t === tab}
            className={t === tab ? "tab active" : "tab"}
            onClick={() => setTab(t)}
          >
            {t}
          </button>
        ))}
      </div>
      <section className="panel">
        {tab === "Apps" && <Apps report={report} selected={selected} onSelect={onSelect} />}
        {tab === "Settings" && (
          <p className="muted">
            Settings and keyboard shortcuts are opt-in and arrive with cross-OS sync.
          </p>
        )}
        {tab === "Extensions" && (
          <Extensions report={report} selected={selected} onSelect={onSelect} />
        )}
        {tab === "Look" && <Look report={report} />}
        {tab === "Files" && <Files report={report} selected={selected} onSelect={onSelect} />}
      </section>
    </>
  );
}

function Apps({ report, selected, onSelect }: Props) {
  return (
    <>
      {report.steam && (
        <PickList
          title="Steam"
          subtitle="games to install on your other computers"
          items={report.steam.games.map((g) => ({
            id: `steam:${g.appId}`,
            label: g.name,
            sizeBytes: g.sizeBytes,
          }))}
          selected={selected}
          onChange={onSelect}
        />
      )}
      <p className="muted">{report.apps.length} apps</p>
      <ul className="list">
        {report.apps.map((a) => (
          <li key={a.source}>
            {a.name}
            {a.version && <span className="muted"> {a.version}</span>}
          </li>
        ))}
      </ul>
    </>
  );
}

function Extensions({ report, selected, onSelect }: Props) {
  if (report.browsers.length === 0) return <p className="muted">No browser profiles found.</p>;
  return (
    <>
      {report.browsers.map((p) => (
        <PickList
          key={`${p.browser}/${p.dir}`}
          title={`${p.browser}: ${p.name}`}
          subtitle={p.bookmarks != null ? `${p.bookmarks} bookmarks` : undefined}
          items={p.extensions.map((e) => ({
            id: `ext:${p.browser}:${p.dir}:${e.id}`,
            label: e.name,
          }))}
          selected={selected}
          onChange={onSelect}
          defaultOpen={report.browsers.length === 1}
        />
      ))}
      <p className="muted note">
        Passwords and signed-in sessions stay in your browser and its own sync.
      </p>
    </>
  );
}

function Look({ report }: { report: ScanReport }) {
  const { darkMode, wallpaper } = report.look;
  return (
    <dl className="facts">
      <dt>Appearance</dt>
      <dd>{darkMode == null ? "Unknown" : darkMode ? "Dark" : "Light"}</dd>
      <dt>Wallpaper</dt>
      <dd>{wallpaper ?? "Not detected"}</dd>
    </dl>
  );
}

function Files({ report, selected, onSelect }: Props) {
  const total = report.fonts.reduce((s, f) => s + f.sizeBytes, 0);
  return (
    <PickList
      title="Fonts"
      subtitle={`installed by you · ${formatBytes(total) || "0 B"}`}
      items={report.fonts.map((f) => ({
        id: `font:${f.file}`,
        label: f.file,
        sizeBytes: f.sizeBytes,
      }))}
      selected={selected}
      onChange={onSelect}
      defaultOpen
    />
  );
}
