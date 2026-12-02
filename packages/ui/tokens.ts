/** The same tokens as tokens.css, for code that needs values (charts, canvas). */
const shared = { radiusPanel: 12, radiusControl: 8 } as const;

export const tokens = {
  light: {
    ...shared,
    bg: "#f6f5f2",
    surface: "#ffffff",
    sidebar: "#efeee9",
    hairline: "rgba(28, 25, 20, 0.09)",
    text: "#1f1d1a",
    textSecondary: "#6f6a62",
    accent: "#2f6bed",
    ok: "#1f9d63",
    warn: "#b7791f",
    danger: "#d14343",
  },
  dark: {
    ...shared,
    bg: "#131211",
    surface: "#1c1b19",
    sidebar: "#171614",
    hairline: "rgba(255, 250, 240, 0.09)",
    text: "#f2f0ec",
    textSecondary: "#a29d95",
    accent: "#5b8cff",
    ok: "#3ecf8e",
    warn: "#f0b44c",
    danger: "#f27a7a",
  },
} as const;
