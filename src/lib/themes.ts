// Colour themes. Each theme has a dark and a light variant; the appearance
// setting (or the sun/moon button) picks which one shows. Casylum's own colours
// live in styles.css, so the default theme needs no inline overrides; every
// other theme writes its tokens onto <html> as CSS variables.

export type Mode = "dark" | "light";
export type Appearance = Mode | "system";

/** Token order: surfaces, lines, text, accents, status colours, syntax. */
const KEYS = [
  "canvas", "bg", "bg-2", "surface", "raised", "hover", "line", "line-2",
  "text", "text-2", "muted", "accent", "accent-2", "accent-ink",
  "mint", "rose", "sky", "amber",
  "syn-keyword", "syn-string", "syn-number", "syn-fn", "syn-type", "syn-prop",
] as const;
type Key = (typeof KEYS)[number];
type Tokens = Record<Key, string>;

/** Optional extras a theme can set; without them the CSS falls back to the accent. */
const EXTRA_KEYS = ["link", "bubble", "bubble-ink", "accent-soft", "accent-soft-strong"] as const;
type Extra = Partial<Record<(typeof EXTRA_KEYS)[number], string>>;

export interface Theme {
  id: string;
  name: string;
  /** Names of the variants, shown in Settings. */
  variants: [dark: string, light: string];
  dark: Tokens;
  light: Tokens;
  /** Link colour, your own message bubble, and the soft hover/selection tint, per variant. */
  extra?: { dark: Extra; light: Extra };
}

const t = (...v: string[]): Tokens => Object.fromEntries(KEYS.map((k, i) => [k, v[i]])) as Tokens;

export const THEMES: Theme[] = [
  {
    id: "casylum",
    name: "Casylum",
    variants: ["Dark", "Light"],
    // Mirrors styles.css; used for the previews in Settings.
    dark: t("#17181d", "#1c1d23", "#191a1f", "#23242b", "#292a32", "#2f3039", "#2d2e37", "#3a3c48",
      "#dcdee6", "#bcbfcb", "#9a9dab", "#a7acf2", "#8fd3dc", "#15172e",
      "#86d4ae", "#f0a0a0", "#8cbaf2", "#e3c17f",
      "#b4b8f5", "#a3d6b2", "#e6c27a", "#8cc4f2", "#d9aef0", "#c8ccd8"),
    light: t("#e9eaef", "#f4f4f7", "#eeeff3", "#fbfbfc", "#ebecf0", "#e3e4ea", "#dddee5", "#cccfd8",
      "#25272f", "#43464f", "#5c5f6c", "#5257c0", "#2a8f9c", "#ffffff",
      "#1f6f49", "#b33b3b", "#2e6bc4", "#8a6207",
      "#5a60c8", "#2f7a4c", "#93600a", "#2763b0", "#8d3aa8", "#434a5e"),
  },
  {
    id: "claude",
    name: "Claude",
    variants: ["Dark", "Light"],
    // Plain, colourless greys. Terracotta appears only as an accent (your own
    // messages, the send button, the selected item, focus); links are blue and
    // hover and selection tints are grey, not orange.
    dark: t("#1f1f1f", "#1a1a1a", "#1d1d1d", "#2b2b2b", "#303030", "#383838", "#2e2e2e", "#3f3f3f",
      "#e6e6e6", "#c4c4c4", "#a8a8a8", "#e68b64", "#8c8c8c", "#1a1a1a",
      "#8fc79a", "#eb9d92", "#82b4ea", "#e2b76e",
      "#b8acec", "#a8c98c", "#e2b76e", "#82b4ea", "#dba9cf", "#d0d0d0"),
    light: t("#f0f0f0", "#fafafa", "#f4f4f4", "#fdfdfd", "#efefef", "#e7e7e7", "#e4e4e4", "#d4d4d4",
      "#242424", "#474747", "#666666", "#a64828", "#8a8a8a", "#ffffff",
      "#33683d", "#a53731", "#2f62a8", "#785609",
      "#6a4bb0", "#41683a", "#7c520e", "#2f62a8", "#8a3f7a", "#474747"),
    extra: {
      dark: {
        link: "#82b4ea",
        bubble: "#5a2816",
        "bubble-ink": "#f2f2f2",
        "accent-soft": "rgba(255, 255, 255, 0.06)",
        "accent-soft-strong": "rgba(255, 255, 255, 0.14)",
      },
      light: {
        link: "#2f62a8",
        bubble: "#f3dfd5",
        "bubble-ink": "#2e1b12",
        "accent-soft": "rgba(0, 0, 0, 0.045)",
        "accent-soft-strong": "rgba(0, 0, 0, 0.11)",
      },
    },
  },
  {
    id: "claude-blue",
    name: "Claude Blue",
    variants: ["Dark", "Light"],
    // The Claude theme with Casylum's periwinkle wherever Claude uses terracotta.
    dark: t("#1f1f1f", "#1a1a1a", "#1d1d1d", "#2b2b2b", "#303030", "#383838", "#2e2e2e", "#3f3f3f",
      "#e6e6e6", "#c4c4c4", "#a8a8a8", "#a7acf2", "#8c8c8c", "#15172e",
      "#8fc79a", "#eb9d92", "#82b4ea", "#e2b76e",
      "#b8acec", "#a8c98c", "#e2b76e", "#82b4ea", "#dba9cf", "#d0d0d0"),
    light: t("#f0f0f0", "#fafafa", "#f4f4f4", "#fdfdfd", "#efefef", "#e7e7e7", "#e4e4e4", "#d4d4d4",
      "#242424", "#474747", "#666666", "#5257c0", "#8a8a8a", "#ffffff",
      "#33683d", "#a53731", "#2f62a8", "#785609",
      "#6a4bb0", "#41683a", "#7c520e", "#2f62a8", "#8a3f7a", "#474747"),
    extra: {
      dark: {
        link: "#82b4ea",
        bubble: "#2e3163",
        "bubble-ink": "#eceefa",
        "accent-soft": "rgba(255, 255, 255, 0.06)",
        "accent-soft-strong": "rgba(255, 255, 255, 0.14)",
      },
      light: {
        link: "#2f62a8",
        bubble: "#e2e3f6",
        "bubble-ink": "#1c1e3a",
        "accent-soft": "rgba(0, 0, 0, 0.045)",
        "accent-soft-strong": "rgba(0, 0, 0, 0.11)",
      },
    },
  },
  {
    id: "catppuccin",
    name: "Catppuccin",
    variants: ["Mocha", "Latte"],
    dark: t("#181825", "#1e1e2e", "#1b1b29", "#232335", "#2a2b3d", "#313244", "#2c2d40", "#45475a",
      "#cdd6f4", "#bac2de", "#9399b2", "#cba6f7", "#94e2d5", "#1e1e2e",
      "#a6e3a1", "#f38ba8", "#89b4fa", "#f9e2af",
      "#cba6f7", "#a6e3a1", "#fab387", "#89b4fa", "#f9e2af", "#b4befe"),
    light: t("#e6e9ef", "#eff1f5", "#e9ecf1", "#f8f9fb", "#e6e9ef", "#dce0e8", "#dce0e8", "#ccd0da",
      "#4c4f69", "#5c5f77", "#62657c", "#8839ef", "#179299", "#ffffff",
      "#2e8a1d", "#d20f39", "#1e66f5", "#a8660b",
      "#8839ef", "#2d7a1f", "#c4520a", "#1e66f5", "#a8660b", "#5c5f77"),
  },
  {
    id: "gruvbox",
    name: "Gruvbox",
    variants: ["Dark", "Light"],
    dark: t("#1d2021", "#282828", "#242424", "#2e2c2b", "#32302f", "#3c3836", "#3a3735", "#504945",
      "#ebdbb2", "#d5c4a1", "#a89984", "#fabd2f", "#8ec07c", "#282828",
      "#b8bb26", "#fb4934", "#83a598", "#fe8019",
      "#fb4934", "#b8bb26", "#d3869b", "#8ec07c", "#fabd2f", "#83a598"),
    light: t("#f2e5bc", "#fbf1c7", "#f5eac0", "#f9f5d7", "#efe3b9", "#ebdbb2", "#e5d5ad", "#d5c4a1",
      "#3c3836", "#504945", "#6b6058", "#af3a03", "#427b58", "#fbf1c7",
      "#6f6a0c", "#9d0006", "#076678", "#a06612",
      "#9d0006", "#6f6a0c", "#8f3f71", "#427b58", "#a06612", "#076678"),
  },
  {
    id: "nord",
    name: "Nord",
    variants: ["Polar Night", "Snow Storm"],
    dark: t("#2a2f3a", "#2e3440", "#2b313c", "#343b48", "#3b4252", "#434c5e", "#3b4252", "#4c566a",
      "#eceff4", "#d8dee9", "#9aa5b8", "#88c0d0", "#8fbcbb", "#2e3440",
      "#a3be8c", "#d0737c", "#81a1c1", "#ebcb8b",
      "#81a1c1", "#a3be8c", "#b48ead", "#88c0d0", "#8fbcbb", "#d8dee9"),
    light: t("#e5e9f0", "#eceff4", "#e7ebf1", "#f5f7fa", "#e5e9f0", "#d8dee9", "#d8dee9", "#c5cdd9",
      "#2e3440", "#3b4252", "#5a6577", "#4a6c99", "#3e7f7e", "#ffffff",
      "#527036", "#ad404a", "#4c6f9c", "#8a6212",
      "#4a6c99", "#527036", "#8a5c87", "#3f7f8f", "#3e7f7e", "#4c566a"),
  },
  {
    id: "solarized",
    name: "Solarized",
    variants: ["Dark", "Light"],
    dark: t("#00232c", "#002b36", "#00262f", "#03313c", "#073642", "#0a4250", "#0b3a46", "#1a4f5c",
      "#c9d3d3", "#93a1a1", "#839496", "#3a9ae0", "#2aa198", "#002b36",
      "#859900", "#ef5350", "#268bd2", "#b58900",
      "#859900", "#2aa198", "#d33682", "#3a9ae0", "#b58900", "#93a1a1"),
    light: t("#eee8d5", "#fdf6e3", "#f7f0dc", "#fffbef", "#f3ecd8", "#eae3cf", "#e6dfca", "#d6cfb9",
      "#073642", "#4d6168", "#526770", "#2176b8", "#16756e", "#ffffff",
      "#5c6a00", "#cf2c29", "#2176b8", "#946f00",
      "#5c6a00", "#16756e", "#c02a72", "#2176b8", "#946f00", "#4d6168"),
  },
  {
    id: "tokyo-night",
    name: "Tokyo Night",
    variants: ["Night", "Day"],
    dark: t("#16161e", "#1a1b26", "#171821", "#1f2030", "#24283b", "#292e42", "#232433", "#3b4261",
      "#c0caf5", "#a9b1d6", "#7c84ad", "#7aa2f7", "#7dcfff", "#1a1b26",
      "#9ece6a", "#f7768e", "#7dcfff", "#e0af68",
      "#bb9af7", "#9ece6a", "#ff9e64", "#7aa2f7", "#2ac3de", "#73daca"),
    light: t("#dcdde3", "#e9e9ed", "#e3e4e9", "#f2f2f5", "#e1e2e7", "#d6d8df", "#d4d6de", "#c1c4d0",
      "#343b58", "#4c5374", "#545b7a", "#2e6fd6", "#00708f", "#ffffff",
      "#4f6b31", "#c51e50", "#2e6fd6", "#80612f",
      "#7a36d6", "#4f6b31", "#a35500", "#2e6fd6", "#00708f", "#0f7d68"),
  },
  {
    id: "rose-pine",
    name: "Rosé Pine",
    variants: ["Main", "Dawn"],
    dark: t("#16141f", "#191724", "#17151f", "#1f1d2e", "#26233a", "#2a273f", "#26233a", "#403d52",
      "#e0def4", "#c5c2dc", "#908caa", "#ebbcba", "#9ccfd8", "#191724",
      "#9ccfd8", "#eb6f92", "#c4a7e7", "#f6c177",
      "#3e8fb0", "#f6c177", "#eb6f92", "#ebbcba", "#9ccfd8", "#c4a7e7"),
    light: t("#f2e9e1", "#faf4ed", "#f4ede8", "#fffaf3", "#f2e9e1", "#ebe2da", "#e9e1d9", "#dfdad9",
      "#4a456b", "#6e6a8a", "#625d80", "#a8564f", "#3f8590", "#ffffff",
      "#3a7a85", "#b4637a", "#286983", "#94590f",
      "#286983", "#94590f", "#b4637a", "#a8564f", "#3f8590", "#7f6a9a"),
  },
  {
    id: "one",
    name: "One",
    variants: ["One Dark", "One Light"],
    dark: t("#21252b", "#282c34", "#252930", "#2c313a", "#31363f", "#383e4a", "#313640", "#3e4451",
      "#d7dae0", "#abb2bf", "#8e95a3", "#61afef", "#56b6c2", "#1e2227",
      "#98c379", "#e06c75", "#61afef", "#e5c07b",
      "#c678dd", "#98c379", "#d19a66", "#61afef", "#e5c07b", "#e06c75"),
    light: t("#eaeaeb", "#fafafa", "#f3f3f4", "#ffffff", "#f0f0f1", "#e5e5e6", "#e5e5e6", "#d4d4d6",
      "#383a42", "#4f525e", "#62656f", "#3a6fe0", "#0180b5", "#ffffff",
      "#327832", "#ca3c30", "#3a6fe0", "#8c6000",
      "#a626a4", "#327832", "#8c6000", "#3a6fe0", "#a87300", "#ca3c30"),
  },
  {
    id: "github",
    name: "GitHub",
    variants: ["Dark", "Light"],
    dark: t("#010409", "#0d1117", "#0a0e14", "#151b23", "#161b22", "#21262d", "#21262d", "#30363d",
      "#e6edf3", "#c9d1d9", "#8b949e", "#4493f8", "#39c5cf", "#0d1117",
      "#3fb950", "#f85149", "#58a6ff", "#d29922",
      "#ff7b72", "#a5d6ff", "#79c0ff", "#d2a8ff", "#ffa657", "#79c0ff"),
    light: t("#f6f8fa", "#ffffff", "#f6f8fa", "#ffffff", "#f6f8fa", "#eef1f4", "#d8dee4", "#d0d7de",
      "#1f2328", "#3d444d", "#59636e", "#0969da", "#1b7c83", "#ffffff",
      "#1a7f37", "#cf222e", "#0969da", "#9a6700",
      "#cf222e", "#0a3069", "#0550ae", "#8250df", "#953800", "#0550ae"),
  },
  {
    id: "everforest",
    name: "Everforest",
    variants: ["Dark", "Light"],
    dark: t("#232a2e", "#2d353b", "#293136", "#313b40", "#343f44", "#3d484d", "#374145", "#475258",
      "#d3c6aa", "#c2b99f", "#9da9a0", "#a7c080", "#83c092", "#2d353b",
      "#a7c080", "#e67e80", "#7fbbb3", "#dbbc7f",
      "#e67e80", "#a7c080", "#d699b6", "#83c092", "#dbbc7f", "#7fbbb3"),
    light: t("#efebd4", "#fdf6e3", "#f4f0d9", "#fffbef", "#f4f0d9", "#e6e2cc", "#e6e2cc", "#d8d3ba",
      "#4a555b", "#5c6a72", "#5c685f", "#55700c", "#2f8f6b", "#ffffff",
      "#55700c", "#c43532", "#2f7fae", "#a87800",
      "#c43532", "#55700c", "#c25aa2", "#2f8f6b", "#a87800", "#2f7fae"),
  },
  {
    id: "dracula",
    name: "Dracula",
    variants: ["Dracula", "Alucard"],
    dark: t("#21222c", "#282a36", "#242530", "#2d2f3d", "#343746", "#3c3f51", "#343746", "#44475a",
      "#f8f8f2", "#d6d6d0", "#95a0c8", "#bd93f9", "#ff79c6", "#282a36",
      "#50fa7b", "#ff5555", "#8be9fd", "#ffb86c",
      "#ff79c6", "#f1fa8c", "#bd93f9", "#50fa7b", "#8be9fd", "#ffb86c"),
    light: t("#f4efd9", "#fffbeb", "#faf5e2", "#fffdf5", "#f4efd9", "#ece6cd", "#ebe5cc", "#dcd5b8",
      "#1f1f1f", "#3d3a2e", "#635d44", "#644ac9", "#a3144d", "#ffffff",
      "#14710a", "#cb3a2a", "#036a96", "#a34d14",
      "#a3144d", "#7a6512", "#644ac9", "#14710a", "#036a96", "#a34d14"),
  },
];

export const themeById = (id: string | undefined) => THEMES.find((x) => x.id === id) ?? THEMES[0];

const media = typeof window !== "undefined" ? window.matchMedia?.("(prefers-color-scheme: light)") : undefined;

export function resolveMode(appearance: string | undefined): Mode {
  if (appearance === "light" || appearance === "dark") return appearance;
  return media?.matches ? "light" : "dark";
}

let applied: { theme: string; appearance: string } = { theme: "casylum", appearance: "dark" };

/** Writes the theme onto <html>. Components that can't read CSS variables live (the terminal) listen for `casylum-theme`. */
export function applyTheme(themeId: string | undefined, appearance: string | undefined) {
  const theme = themeById(themeId);
  const mode = resolveMode(appearance);
  const root = document.documentElement;
  root.dataset.theme = mode;
  root.dataset.palette = theme.id;
  for (const k of KEYS) {
    if (theme.id === "casylum") root.style.removeProperty(`--${k}`);
    else root.style.setProperty(`--${k}`, theme[mode][k]);
  }
  for (const k of EXTRA_KEYS) {
    const v = theme.extra?.[mode][k];
    if (v) root.style.setProperty(`--${k}`, v);
    else root.style.removeProperty(`--${k}`);
  }
  applied = { theme: theme.id, appearance: appearance ?? "dark" };
  try {
    // Lets the next launch paint the right colours before settings load.
    localStorage.setItem("theme", JSON.stringify(applied));
  } catch {
    /* storage unavailable */
  }
  window.dispatchEvent(new Event("casylum-theme"));
}

export type TextSize = "small" | "default" | "large" | "larger";

/** Sets how large chat text is (messages, the composer, thinking). */
export function applyTextSize(size: string | undefined) {
  const s = size === "small" || size === "large" || size === "larger" ? size : "default";
  if (s === "default") delete document.documentElement.dataset.text;
  else document.documentElement.dataset.text = s;
  try {
    localStorage.setItem("text-size", s);
  } catch {
    /* storage unavailable */
  }
}

/** Applies the theme and text size from the last session, before settings arrive. */
export function applyCachedTheme() {
  try {
    const c = JSON.parse(localStorage.getItem("theme") ?? "null");
    if (c) applyTheme(c.theme, c.appearance);
    applyTextSize(localStorage.getItem("text-size") ?? undefined);
  } catch {
    /* first launch */
  }
}

// "System" follows the OS live.
media?.addEventListener?.("change", () => {
  if (applied.appearance === "system") applyTheme(applied.theme, "system");
});
