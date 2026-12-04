// Plugins are ready-made MCP servers. Installing one writes an ordinary
// entry to mcp.json, tagged with "plugin": "<id>" so the Plugins pane can
// find it again. Everything else (connecting, tools, approvals) is the
// same MCP machinery the MCP servers tab uses.
import { useEffect, useState } from "react";
import type { LucideIcon } from "lucide-react";
import { AtSign, BookOpen, FileText, Github, Globe, Inbox, Layers, Mail, MessageSquare, SquareKanban, Zap } from "lucide-react";
import { api, type McpServer } from "./api";
import { useStore } from "../store";

export type PluginCategory = "Automation" | "Email" | "Chat" | "Developer" | "Docs" | "Web";

/** Where a field's value goes in the server config. */
export type FieldTarget = { env: string } | { header: string; prefix?: string } | { url: true };

export interface PluginField {
  key: string;
  label: string;
  target: FieldTarget;
  placeholder?: string;
  secret?: boolean;
  optional?: boolean;
  /** Where to get the value. */
  help?: { label: string; url: string };
  /** Drop all spaces, e.g. a Gmail app password shown as "abcd efgh ijkl mnop". */
  compact?: boolean;
}

/** How a plugin signs in, so the user only ever clicks "Sign in":
 * - mcp: a remote server with MCP OAuth (Casylum registers itself).
 * - google: Casylum's own Google sign-in writes the server's credential files.
 * - command: the local server's own login command opens the browser. */
export type SignIn =
  | { kind?: "mcp"; server: Record<string, unknown>; note?: string }
  | { kind: "google"; scopes: string[]; note?: string }
  | { kind: "command"; args: string[]; note?: string };

export interface PluginPreset {
  id: string;
  name: string;
  category: PluginCategory;
  icon: LucideIcon;
  /** Tile colour, as a CSS colour. */
  tint: string;
  blurb: string;
  /** What the agent can do with it, shown on the detail page. */
  can: string[];
  /** The base server config, before fields are filled in. With `signIn`,
   * this is the "use a token instead" version. */
  server: Record<string, unknown>;
  /** A remote server that signs in through the browser (MCP OAuth). The
   * fields are then only for the token fallback. */
  signIn?: SignIn;
  fields: PluginField[];
  /** One-time steps outside Casylum, shown before installing. */
  setup?: string[];
  /** What to do after it's on. */
  after?: string;
  docs: string;
  /** The package or service it runs, shown small. */
  source: string;
}

export const PLUGINS: PluginPreset[] = [
  {
    id: "zapier",
    name: "Zapier",
    category: "Automation",
    icon: Zap,
    tint: "#ff6a3d",
    blurb: "Send email, post to Slack, add calendar events and run actions in 8,000+ apps through your Zapier account.",
    can: ["Send and draft email through Gmail or Outlook", "Create calendar events, sheets rows, tasks and more", "Only the actions you enable on mcp.zapier.com"],
    signIn: { server: { type: "http", url: "https://mcp.zapier.com/api/v1/connect" }, note: "Your browser opens Zapier. Sign in and allow Casylum, then choose the apps and actions it may use on mcp.zapier.com." },
    server: { type: "http", url: "" },
    fields: [
      {
        key: "url",
        label: "Server URL",
        target: { url: true },
        secret: true,
        placeholder: "https://mcp.zapier.com/api/mcp/s/…/mcp",
        help: { label: "Get it on mcp.zapier.com", url: "https://mcp.zapier.com/" },
      },
    ],
    setup: ["Open mcp.zapier.com and create a new MCP server (any client works).", "Add the actions you want, for example Gmail: Send Email.", "Copy the server URL and paste it below. It works like a password, so keep it private."],
    docs: "https://zapier.com/mcp",
    source: "mcp.zapier.com",
  },
  {
    id: "gmail",
    name: "Gmail",
    category: "Email",
    icon: Mail,
    tint: "#ea4335",
    blurb: "Read, search, label and send Gmail messages from the chat.",
    can: ["Search and read email", "Send email and drafts, with attachments", "Manage labels and filters"],
    signIn: {
      kind: "google",
      scopes: ["https://www.googleapis.com/auth/gmail.modify", "https://www.googleapis.com/auth/gmail.settings.basic"],
      note: "Your browser opens Google. Pick your account and allow Casylum to use Gmail.",
    },
    server: {
      command: "npx",
      args: ["-y", "@gongrzhe/server-gmail-autoauth-mcp"],
      env: {
        GMAIL_OAUTH_PATH: "${CASYLUM_DATA}/plugins/gmail/gcp-oauth.keys.json",
        GMAIL_CREDENTIALS_PATH: "${CASYLUM_DATA}/plugins/gmail/credentials.json",
      },
    },
    fields: [],
    after: "Needs Node.js.",
    docs: "https://github.com/GongRzhe/Gmail-MCP-Server",
    source: "@gongrzhe/server-gmail-autoauth-mcp",
  },
  {
    id: "email",
    name: "Gmail (app password)",
    category: "Email",
    icon: AtSign,
    tint: "#d93025",
    blurb: "Send and read Gmail with an app password, PDFs and other attachments included. Also works with iCloud, Yahoo and most other mailboxes.",
    can: ["Send email with files from your computer attached, like PDFs", "Search, read, reply and forward", "Move, flag and organize messages"],
    server: { command: "npx", args: ["-y", "@gnidreve/classic-imap-smtp-mcp"] },
    fields: [
      { key: "user", label: "Email address", target: { env: "CLASSIC_USERNAME" }, placeholder: "you@gmail.com" },
      {
        key: "pass",
        label: "App password",
        target: { env: "CLASSIC_PASSWORD" },
        placeholder: "abcd efgh ijkl mnop",
        secret: true,
        compact: true,
        help: { label: "Create a Gmail app password", url: "https://myaccount.google.com/apppasswords" },
      },
    ],
    setup: [
      "Gmail needs 2-Step Verification turned on in your Google account.",
      "Open myaccount.google.com/apppasswords, make an app password named Casylum, and paste the 16 letters below.",
    ],
    after: "Needs Node.js. Ask the agent to attach a file by its path on your computer.",
    docs: "https://github.com/Gnidreve/classic-imap-smtp-mcp",
    source: "@gnidreve/classic-imap-smtp-mcp",
  },
  {
    id: "outlook",
    name: "Outlook",
    category: "Email",
    icon: Inbox,
    tint: "#0f78d4",
    blurb: "Read and send Outlook and Microsoft 365 email with your Microsoft account.",
    can: ["Search and read mail", "Send mail and manage folders", "Works with personal and work accounts"],
    signIn: { kind: "command", args: ["--login", "--auth-browser"], note: "Your browser opens Microsoft. Sign in with your Outlook, Hotmail or work account." },
    server: { command: "npx", args: ["-y", "@softeria/ms-365-mcp-server", "--preset", "mail"] },
    fields: [],
    after: "Needs Node.js. The first sign-in can take a minute while it downloads.",
    docs: "https://github.com/Softeria/ms-365-mcp-server",
    source: "@softeria/ms-365-mcp-server",
  },
  {
    id: "slack",
    name: "Slack",
    category: "Chat",
    icon: MessageSquare,
    tint: "#c065c9",
    blurb: "Read channels and threads, post messages and react in your Slack workspace.",
    can: ["List channels and read history", "Post messages and thread replies", "Add reactions, look up people"],
    server: { command: "npx", args: ["-y", "@zencoderai/slack-mcp-server"] },
    fields: [
      {
        key: "token",
        label: "Bot token",
        target: { env: "SLACK_BOT_TOKEN" },
        secret: true,
        placeholder: "xoxb-…",
        help: { label: "Create a Slack app", url: "https://api.slack.com/apps" },
      },
      { key: "team", label: "Workspace ID", target: { env: "SLACK_TEAM_ID" }, placeholder: "T01234567" },
    ],
    setup: ["Create a Slack app, add bot scopes such as channels:history, channels:read, chat:write, reactions:write and users:read.", "Install it to your workspace and copy the Bot User OAuth Token."],
    after: "Needs Node.js. Invite the bot to a channel before asking about it.",
    docs: "https://github.com/zencoderai/slack-mcp-server",
    source: "@zencoderai/slack-mcp-server",
  },
  {
    id: "github",
    name: "GitHub",
    category: "Developer",
    icon: Github,
    tint: "#6e7681",
    blurb: "Search code, read and open issues and pull requests, check Actions runs.",
    can: ["Search repositories, code and issues", "Open issues and pull requests, leave reviews", "Look at workflow runs and logs"],
    server: { type: "http", url: "https://api.githubcopilot.com/mcp/" },
    fields: [
      {
        key: "token",
        label: "Personal access token",
        target: { header: "Authorization", prefix: "Bearer " },
        secret: true,
        placeholder: "github_pat_…",
        help: { label: "Create a token", url: "https://github.com/settings/personal-access-tokens/new" },
      },
    ],
    docs: "https://github.com/github/github-mcp-server",
    source: "api.githubcopilot.com/mcp",
  },
  {
    id: "notion",
    name: "Notion",
    category: "Docs",
    icon: FileText,
    tint: "#787774",
    blurb: "Search, read and edit the Notion pages and databases you share with it.",
    can: ["Search pages and databases", "Read and write page content", "Add database rows and comments"],
    signIn: { server: { type: "http", url: "https://mcp.notion.com/mcp" }, note: "Your browser opens Notion. Sign in and pick the pages Casylum may use." },
    server: { command: "npx", args: ["-y", "@notionhq/notion-mcp-server"] },
    fields: [
      {
        key: "token",
        label: "Integration token",
        target: { env: "NOTION_TOKEN" },
        secret: true,
        placeholder: "ntn_…",
        help: { label: "Create an integration", url: "https://www.notion.so/profile/integrations" },
      },
    ],
    after: "With a token: needs Node.js, and share each page with the integration (••• › Connections) so it can see it.",
    docs: "https://github.com/makenotion/notion-mcp-server",
    source: "@notionhq/notion-mcp-server",
  },
  {
    id: "linear",
    name: "Linear",
    category: "Developer",
    icon: SquareKanban,
    tint: "#7b83eb",
    blurb: "Find, create and update Linear issues, projects and comments.",
    can: ["Search and read issues and projects", "Create and update issues", "Add comments"],
    signIn: { server: { type: "http", url: "https://mcp.linear.app/mcp" }, note: "Your browser opens Linear. Sign in and allow Casylum." },
    server: { type: "http", url: "https://mcp.linear.app/mcp" },
    fields: [],
    docs: "https://linear.app/docs/mcp",
    source: "mcp.linear.app",
  },
  {
    id: "atlassian",
    name: "Jira & Confluence",
    category: "Developer",
    icon: Layers,
    tint: "#2684ff",
    blurb: "Search and update Jira issues and Confluence pages in your Atlassian site.",
    can: ["Search Jira and Confluence", "Create and update issues", "Read and write pages"],
    signIn: { server: { type: "sse", url: "https://mcp.atlassian.com/v1/sse" }, note: "Your browser opens Atlassian. Sign in and pick the site Casylum may use." },
    server: { type: "sse", url: "https://mcp.atlassian.com/v1/sse" },
    fields: [],
    docs: "https://support.atlassian.com/rovo/docs/getting-started-with-the-atlassian-remote-mcp-server/",
    source: "mcp.atlassian.com",
  },
  {
    id: "browser",
    name: "Browser",
    category: "Web",
    icon: Globe,
    tint: "#2ead6b",
    blurb: "Let the agent open web pages, click, fill forms and take screenshots in a real browser.",
    can: ["Navigate and read pages", "Click, type and fill forms", "Take screenshots"],
    server: { command: "npx", args: ["-y", "@playwright/mcp@latest"] },
    fields: [],
    after: "Needs Node.js. The first start downloads a browser, which can take a minute.",
    docs: "https://github.com/microsoft/playwright-mcp",
    source: "@playwright/mcp",
  },
  {
    id: "context7",
    name: "Context7",
    category: "Docs",
    icon: BookOpen,
    tint: "#3b82f6",
    blurb: "Up-to-date library documentation and code examples, so answers match the version you use.",
    can: ["Look up docs for thousands of libraries", "Fetch examples for a specific version"],
    server: { type: "http", url: "https://mcp.context7.com/mcp" },
    fields: [
      {
        key: "key",
        label: "API key",
        target: { header: "Authorization", prefix: "Bearer " },
        secret: true,
        optional: true,
        placeholder: "Optional, for higher limits",
        help: { label: "Get a key", url: "https://context7.com" },
      },
    ],
    docs: "https://github.com/upstash/context7",
    source: "mcp.context7.com",
  },
];

export const pluginById = (id: string) => PLUGINS.find((p) => p.id === id);

export type FieldValues = Record<string, string>;

/** Build the mcp.json entry for a preset: the sign-in version, or the one
 * that takes the user's token. */
export function buildServer(p: PluginPreset, values: FieldValues, useToken = !p.signIn): Record<string, unknown> {
  if (p.signIn && !useToken) {
    const base = p.signIn.kind === "google" || p.signIn.kind === "command" ? p.server : p.signIn.server;
    return { ...structuredClone(base), plugin: p.id };
  }
  const out = applyValues(p, structuredClone(p.server), values);
  if (p.signIn) out.pluginAuth = "token";
  return out;
}

/** Whether an installed plugin uses its token fields (not browser sign-in). */
export const usesToken = (p: PluginPreset, raw: Record<string, any>) => !p.signIn || raw.pluginAuth === "token";

/** Run a plugin's sign-in, whatever kind it is. Opens the browser and
 * resolves once the user has signed in. */
export async function signInPlugin(p: PluginPreset, name: string) {
  const s = p.signIn;
  if (!s) return;
  if (s.kind === "google") await api.googleSignIn(name, p.id, s.scopes);
  else if (s.kind === "command") await api.mcpRunLogin(name, s.args);
  else await api.mcpSignIn(name);
}

/** Put the user's values into an existing entry, keeping everything else in it. */
export function applyValues(p: PluginPreset, base: Record<string, any>, values: FieldValues): Record<string, unknown> {
  const out: Record<string, any> = { ...base, plugin: p.id };
  if (out.env) out.env = { ...out.env };
  if (out.headers) out.headers = { ...out.headers };
  for (const f of p.fields) {
    const raw = values[f.key] ?? "";
    const v = f.compact ? raw.replace(/\s+/g, "") : raw.trim();
    const t = f.target;
    if ("env" in t) {
      if (v) out.env = { ...(out.env ?? {}), [t.env]: v };
      else if (out.env) delete out.env[t.env];
    } else if ("header" in t) {
      if (v) out.headers = { ...(out.headers ?? {}), [t.header]: (t.prefix ?? "") + v };
      else if (out.headers) delete out.headers[t.header];
    } else out.url = v;
  }
  for (const k of ["env", "headers"]) if (out[k] && !Object.keys(out[k]).length) delete out[k];
  return out;
}

/** Read the user's values back out of an mcp.json entry. */
export function readValues(p: PluginPreset, raw: Record<string, any>): FieldValues {
  const out: FieldValues = {};
  for (const f of p.fields) {
    const t = f.target;
    let v = "";
    if ("env" in t) v = raw.env?.[t.env] ?? "";
    else if ("header" in t) {
      v = raw.headers?.[t.header] ?? "";
      if (t.prefix && v.startsWith(t.prefix)) v = v.slice(t.prefix.length);
    } else v = raw.url ?? "";
    out[f.key] = String(v);
  }
  return out;
}

export const missingFields = (p: PluginPreset, values: FieldValues) => p.fields.filter((f) => !f.optional && !(values[f.key] ?? "").trim());

export interface InstalledPlugin {
  preset: PluginPreset;
  /** The server's name in mcp.json. */
  name: string;
  raw: Record<string, any>;
  server?: McpServer;
}

async function rawServers(): Promise<Record<string, any>> {
  try {
    const v = JSON.parse((await api.mcpConfig()).text);
    return v.mcpServers ?? v.servers ?? {};
  } catch {
    return {};
  }
}

/** Plugins in mcp.json, kept fresh as MCP servers change. */
export function useInstalledPlugins() {
  const servers = useStore((s) => s.mcpServers);
  const [raw, setRaw] = useState<Record<string, any> | null>(null);
  const reload = async () => setRaw(await rawServers());
  useEffect(() => void reload(), [servers]);
  const installed: InstalledPlugin[] = [];
  for (const [name, cfg] of Object.entries(raw ?? {})) {
    const preset = cfg && typeof cfg === "object" ? pluginById(String(cfg.plugin ?? "")) : undefined;
    if (preset) installed.push({ preset, name, raw: cfg, server: servers.find((s) => s.name === name) });
  }
  return { installed, raw, loaded: raw !== null, reload };
}

/** A free name for a new plugin: its id, unless a hand-made server already uses it. */
export function serverNameFor(p: PluginPreset, raw: Record<string, any>) {
  if (!raw[p.id] || raw[p.id]?.plugin === p.id) return p.id;
  for (let i = 2; ; i++) if (!raw[`${p.id}-${i}`]) return `${p.id}-${i}`;
}
