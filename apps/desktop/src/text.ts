/** A step description as a sentence: "install Firefox" reads "Install Firefox". */
export function sentence(s: string): string {
  // A command stays as typed: "npm install -g eslint".
  if (!s || /^(npm|cargo|brew|winget|flatpak|apt|snap) /.test(s)) return s;
  return `${s[0]?.toUpperCase()}${s.slice(1)}`;
}

/** "just now", "5 minutes ago", "yesterday", or the date for older times. */
export function ago(millis: number, now = Date.now()): string {
  const s = Math.max(0, Math.round((now - millis) / 1000));
  if (s < 45) return "Just now";
  const m = Math.round(s / 60);
  if (m < 60) return `${m} minute${m === 1 ? "" : "s"} ago`;
  const h = Math.round(m / 60);
  if (h < 24) return `${h} hour${h === 1 ? "" : "s"} ago`;
  const d = Math.round(h / 24);
  if (d === 1) return "Yesterday";
  if (d < 7) return `${d} days ago`;
  return new Date(millis).toLocaleDateString();
}
