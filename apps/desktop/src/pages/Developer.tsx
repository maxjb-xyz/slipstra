import type { ScanReport } from "../types";

export function Developer({ report }: { report: ScanReport }) {
  const d = report.dev;
  return (
    <section className="panel">
      <dl className="facts">
        <dt>Shell</dt>
        <dd>{d.shell ?? "Unknown"}</dd>
        <dt>Git identity</dt>
        <dd>
          {d.gitName || d.gitEmail
            ? `${d.gitName ?? ""} ${d.gitEmail ? `<${d.gitEmail}>` : ""}`
            : "Not set"}
        </dd>
        <dt>Dotfiles</dt>
        <dd>{d.dotfiles.length ? d.dotfiles.join(", ") : "None found"}</dd>
        <dt>Tools</dt>
        <dd>{d.tools.length ? d.tools.join(", ") : "None found"}</dd>
      </dl>
      <p className="muted note">SSH keys are never synced unless you turn them on one by one.</p>
    </section>
  );
}
