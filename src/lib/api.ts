// Typed bridge to the Rust core. API keys never come back through here:
// the UI only ever sees whether a key exists and a masked hint.
import { invoke } from "@tauri-apps/api/core";
import type { ModelList } from "./models";
import type { TextSize } from "./themes";

export type Role = "user" | "assistant";

export type Block =
  | { type: "text"; text: string }
  | { type: "thinking"; thinking: string; signature?: string }
  | { type: "redacted_thinking"; data: string }
  | { type: "tool_use"; id: string; name: string; input: any; provider_meta?: any }
  | { type: "tool_result"; tool_use_id: string; content: string; is_error: boolean; meta?: any }
  | { type: "image"; name: string; media_type: string; data: string }
  | { type: "file"; name: string; text: string }
  /** Server-written summary of the turns before it (Claude compaction). */
  | { type: "compaction"; content: string }
  /** Where a run was stopped or failed mid-reply. The core tells the model about it. */
  | { type: "interrupted"; by_user: boolean; tool?: string }
  /** After a reply that hit the model's output limit. `continued`: the core had the model go on by itself. */
  | { type: "output_limit"; continued: boolean };

/** Something the user attached to a message: an image or a text file. */
export type Attachment = Extract<Block, { type: "image" | "file" }>;

export const isAttachment = (b: Block): b is Attachment => b.type === "image" || b.type === "file";

export interface Message {
  role: Role;
  content: Block[];
}

export type PermissionMode = "ask" | "auto_edit" | "full_auto";
export type ThinkingLevel = "off" | "low" | "medium" | "high" | "xhigh" | "max";

export interface Settings {
  provider: string;
  model: string;
  permission_mode: PermissionMode;
  /** Light or dark variant of the colour theme, or follow the OS. */
  theme: "dark" | "light" | "system";
  /** Colour theme id, see lib/themes.ts. */
  palette: string;
  /** How hard the model thinks; each provider maps it to its own API. */
  thinking: ThinkingLevel;
  ollama_base_url: string;
  custom_base_url: string;
  lmstudio_base_url: string;
  /** Addresses set for other providers whose address can change, by provider id. */
  provider_urls?: Record<string, string>;
  recent_projects: string[];
  disabled_skills: string[];
  auto_update: boolean;
  /** Models hidden from the model picker, as "<provider>:<model>". */
  disabled_models: string[];
  /** OpenAI-compatible endpoints the user added and named. */
  custom_providers: CustomProvider[];
  /** Token saving (Claude models): cache the whole conversation. */
  prompt_cache: boolean;
  /** Minutes to keep a chat's cache warm after a reply; 0 is off. */
  cache_keepalive_min: number;
  /** What to do when a chat grows long. */
  long_context: LongContextMode;
  /** Input tokens at which `long_context` kicks in. */
  long_context_at: number;
  /** Chat text size: "small", "default", "large" or "larger". */
  chat_text?: TextSize;
  /** Have the model go on by itself when a reply hits its output limit. */
  auto_continue: boolean;
}

export type LongContextMode = "off" | "clear_tools" | "compact";

/** A provider the user added. Its key is in the keychain under `id`. */
export interface CustomProvider {
  id: string;
  name: string;
  base_url: string;
  /** Model ids to offer when the endpoint can't list its models. */
  models: string[];
}

export interface Provider {
  id: string;
  name: string;
  needs_key: boolean;
  models: string[];
  key_url: string;
  /** Default API address for OpenAI-compatible providers. */
  base_url: string;
  /** Settings field with a user-set address, for local servers and custom endpoints. */
  url_setting: "ollama_base_url" | "lmstudio_base_url" | "custom_base_url" | "provider_urls" | null;
  /** Runs on this computer; works without a key. */
  local: boolean;
  /** Supports tool calling. Without it the model can chat but not edit files or run commands. */
  tools: boolean;
  /** Added by the user in Settings. */
  custom: boolean;
  has_key: boolean;
  key_hint: string | null;
  /** Masked hints for every saved key, in the order they are tried. */
  key_hints: string[];
}

export interface Usage {
  input_tokens: number;
  output_tokens: number;
  /** Part of input_tokens read from the prompt cache. */
  cached_tokens?: number;
  cache_write_tokens?: number;
  /** Estimated cost in USD (Claude models only). */
  cost_usd?: number;
  /** Chat totals: tokens the model reads next, and its context window (0 = unknown). */
  context_tokens?: number;
  context_window?: number;
  /** Chat totals per model. */
  by_model?: Record<string, { input_tokens: number; output_tokens: number; cached_tokens: number; cost_usd: number; unpriced?: boolean }>;
  /** Some requests had no known price; cost_usd leaves them out. */
  unpriced?: boolean;
  /** Requests billed with a time-of-day surcharge (peak hours). */
  peak_turns?: number;
}

export interface SessionSummary {
  id: string;
  project: string;
  title: string;
  updated_at: number;
  model: string;
  /** The project this chat belongs to. */
  project_id?: string | null;
}

/** A group of chats with an optional folder and instructions. */
export interface Project {
  id: string;
  name: string;
  folder: string;
  instructions: string;
  created_at: number;
}

export interface ImportedSkill {
  name: string;
  dir: string;
  replaced: boolean;
}

export interface SkillImportReport {
  imported: ImportedSkill[];
  errors: string[];
}

export interface McpTool {
  name: string;
  description: string;
  read_only: boolean;
}

export type McpState = "disabled" | "connecting" | "connected" | "error";

export interface McpServer {
  name: string;
  transport: "stdio" | "http" | "sse";
  target: string;
  status: McpState;
  error: string | null;
  tools: McpTool[];
  server_name: string | null;
  server_version: string | null;
  auto_approve_all: boolean;
  /** A remote server refused access and offers sign-in. */
  needs_auth?: boolean;
  /** Casylum holds a sign-in token for it. */
  signed_in?: boolean;
  /** The installed plugin that ships this server. */
  plugin?: string | null;
  prompts?: Array<{ name: string; description: string; args: string[] }>;
  resources?: boolean;
}

export interface RunInfo {
  id: string;
  files: string[];
  reverted: boolean;
}

export interface Session extends SessionSummary {
  created_at: number;
  provider: string;
  messages: Message[];
  runs: RunInfo[];
  usage: Usage;
}

export interface Skill {
  name: string;
  description: string;
  scope: "global" | "project" | "plugin";
  dir: string;
  enabled: boolean;
  /** "casylum", "claude", "agents", "codex", "gemini" or a plugin's name. */
  source: string;
  editable: boolean;
}

export interface PluginContents {
  skills: Array<{ name: string; description: string }>;
  commands: Array<{ name: string; description: string }>;
  agents: Array<{ name: string; description: string }>;
  servers: Array<{ name: string; target: string }>;
  hooks: Array<{ event: string; matcher: string; command: string }>;
  context: string[];
  unsupported: string[];
}

export interface PluginField {
  key: string;
  title: string;
  description: string;
  sensitive: boolean;
  required: boolean;
  default: string;
}

export interface PluginInfo {
  name: string;
  display_name: string;
  version: string;
  description: string;
  format: string;
  source: string;
  marketplace: string | null;
  enabled: boolean;
  config: Record<string, string>;
  dir: string;
  contents: PluginContents;
  fields: PluginField[];
}

/** A fetched plugin, waiting for the user to say yes. */
export interface PluginPreview {
  staging_id: string;
  name: string;
  display_name: string;
  version: string;
  description: string;
  format: string;
  source: string;
  contents: PluginContents;
  fields: PluginField[];
  config: Record<string, string>;
  /** The installed version this would replace. */
  replaces: string | null;
}

export interface Marketplace {
  name: string;
  description: string;
  source: string;
  entries: Array<{ name: string; description: string; category: string; installed: boolean }>;
}

export type Inspection = { kind: "plugin"; preview: PluginPreview } | { kind: "marketplace"; catalog: Marketplace };

export interface SlashCommand {
  name: string;
  description: string;
  hint: string;
  kind: "command" | "skill" | "prompt";
  source: string;
}

export interface FsEntry {
  name: string;
  path: string;
  is_dir: boolean;
}

export type Decision = "allow" | "allow_always" | "deny";

export type AgentEvent =
  | { kind: "started"; session_id: string; run_id: string }
  | { kind: "text_delta"; session_id: string; text: string }
  | { kind: "thinking_delta"; session_id: string; text: string }
  | { kind: "tool_started"; session_id: string; name: string }
  | { kind: "message"; session_id: string; message: Message }
  | { kind: "tool_running"; session_id: string; tool_use_id: string }
  | { kind: "tool_result"; session_id: string; block: Extract<Block, { type: "tool_result" }> }
  | { kind: "approval"; session_id: string; request_id: string; tool_use_id: string; name: string; input: any }
  | { kind: "usage"; session_id: string; turn: Usage; total: Usage }
  | { kind: "done"; session_id: string; run_id: string; files_changed: number; stopped: boolean }
  | { kind: "error"; session_id: string; message: string }
  | { kind: "notice"; session_id: string; message: string };

export const api = {
  getSettings: () => invoke<Settings>("get_settings"),
  saveSettings: (settings: Settings) => invoke<void>("save_settings", { settings }),
  listProviders: () => invoke<Provider[]>("list_providers"),
  setApiKey: (provider: string, key: string) => invoke<void>("set_api_key", { provider, key }),
  /** Add a fallback key, tried after the ones already saved. */
  addApiKey: (provider: string, key: string) => invoke<void>("add_api_key", { provider, key }),
  /** Remove one key by its place in the list, or every key when `index` is left out. */
  deleteApiKey: (provider: string, index?: number) => invoke<void>("delete_api_key", { provider, index: index ?? null }),
  moveApiKey: (provider: string, from: number, to: number) => invoke<void>("move_api_key", { provider, from, to }),
  listModels: (provider: string, refresh = false) => invoke<ModelList>("list_models", { provider, refresh }),

  addRecentProject: (path: string) => invoke<Settings>("add_recent_project", { path }),
  removeRecentProject: (path: string) => invoke<Settings>("remove_recent_project", { path }),

  listSessions: (project?: string) => invoke<SessionSummary[]>("list_sessions", { project }),
  createSession: (project: string, provider: string, model: string, projectId?: string | null) =>
    invoke<Session>("create_session", { project, provider, model, projectId: projectId ?? null }),
  setSessionGroup: (id: string, projectId: string | null) => invoke<Session>("set_session_group", { id, projectId }),

  projectsList: () => invoke<Project[]>("projects_list"),
  projectCreate: (name: string, folder: string, instructions: string) => invoke<Project>("project_create", { name, folder, instructions }),
  projectUpdate: (id: string, name: string, folder: string, instructions: string) =>
    invoke<Project>("project_update", { id, name, folder, instructions }),
  projectDelete: (id: string) => invoke<void>("project_delete", { id }),
  loadSession: (id: string) => invoke<Session>("load_session", { id }),
  deleteSession: (id: string) => invoke<void>("delete_session", { id }),
  setSessionProject: (id: string, project: string) => invoke<void>("set_session_project", { id, project }),
  renameSession: (id: string, title: string) => invoke<void>("rename_session", { id, title }),

  setMessages: (id: string, messages: Message[]) => invoke<void>("set_messages", { id, messages }),
  readAttachment: (path: string) => invoke<Attachment>("read_attachment", { path }),

  send: (sessionId: string, text: string, attachments: Attachment[], provider: string, model: string) =>
    invoke<void>("agent_send", { sessionId, text, attachments, provider, model }),
  stop: (sessionId: string) => invoke<void>("agent_stop", { sessionId }),
  running: () => invoke<string[]>("agent_running"),
  decide: (requestId: string, decision: Decision) => invoke<void>("agent_decide", { requestId, decision }),
  revertRun: (sessionId: string, runId: string) => invoke<string[]>("revert_run", { sessionId, runId }),

  fsList: (root: string, rel?: string) => invoke<FsEntry[]>("fs_list", { root, rel }),
  fsRead: (root: string, rel: string) => invoke<string>("fs_read", { root, rel }),

  skillsList: (project?: string) => invoke<Skill[]>("skills_list", { project }),
  skillRead: (dir: string) => invoke<string>("skill_read", { dir }),
  skillSave: (scope: string, project: string | undefined, name: string, content: string) =>
    invoke<string>("skill_save", { scope, project, name, content }),
  skillDelete: (dir: string) => invoke<void>("skill_delete", { dir }),
  skillToggle: (scope: string, name: string, enabled: boolean) => invoke<void>("skill_toggle", { scope, name, enabled }),
  /** Switch several skills on or off at once. */
  skillsToggle: (skills: Array<Pick<Skill, "scope" | "name">>, enabled: boolean) => invoke<void>("skills_toggle", { skills, enabled }),
  /** Delete several skills; the ones that fail are listed in `errors`. */
  skillsDelete: (dirs: string[]) => invoke<{ deleted: string[]; errors: string[] }>("skills_delete", { dirs }),
  skillImportZip: (path: string, scope: "global" | "project", project?: string) =>
    invoke<ImportedSkill[]>("skill_import_zip", { path, scope, project }),
  /** Install skills from .md, .zip or .skill files. */
  skillImportFiles: (paths: string[], scope: "global" | "project", project?: string) =>
    invoke<SkillImportReport>("skill_import_files", { paths, scope, project }),

  mcpStatus: () => invoke<McpServer[]>("mcp_status"),
  mcpConfig: () => invoke<{ path: string; text: string }>("mcp_config"),
  mcpSaveConfig: (text: string) => invoke<void>("mcp_save_config", { text }),
  mcpPutServer: (name: string, server: Record<string, unknown>, previous?: string) => invoke<void>("mcp_put_server", { name, server, previous: previous ?? null }),
  mcpRemoveServer: (name: string) => invoke<void>("mcp_remove_server", { name }),
  mcpSetEnabled: (name: string, enabled: boolean) => invoke<void>("mcp_set_enabled", { name, enabled }),
  mcpImportApps: (project?: string) => invoke<{ added: string[]; skipped: string[]; sources: string[] }>("mcp_import_apps", { project }),
  pluginList: () => invoke<PluginInfo[]>("plugin_list"),
  pluginInspect: (source: string) => invoke<Inspection>("plugin_inspect", { source }),
  pluginInspectEntry: (marketplace: string, plugin: string) => invoke<PluginPreview>("plugin_inspect_entry", { marketplace, plugin }),
  pluginInspectUpdate: (name: string) => invoke<Inspection>("plugin_inspect_update", { name }),
  pluginInstall: (stagingId: string, config: Record<string, string>) => invoke<string>("plugin_install", { stagingId, config }),
  pluginDiscard: (stagingId: string) => invoke<void>("plugin_discard", { stagingId }),
  pluginRemove: (name: string) => invoke<void>("plugin_remove", { name }),
  pluginSetEnabled: (name: string, enabled: boolean) => invoke<void>("plugin_set_enabled", { name, enabled }),
  pluginSetConfig: (name: string, config: Record<string, string>) => invoke<void>("plugin_set_config", { name, config }),
  marketplaceList: () => invoke<Marketplace[]>("marketplace_list"),
  marketplaceRefresh: (name: string) => invoke<Marketplace>("marketplace_refresh", { name }),
  marketplaceRemove: (name: string) => invoke<void>("marketplace_remove", { name }),
  commandsList: (project?: string) => invoke<SlashCommand[]>("commands_list", { project }),
  mcpRestart: (name: string) => invoke<void>("mcp_restart", { name }),
  mcpSignIn: (name: string) => invoke<void>("mcp_sign_in", { name }),
  mcpSignOut: (name: string) => invoke<void>("mcp_sign_out", { name }),
  mcpRunLogin: (name: string, args: string[]) => invoke<void>("mcp_run_login", { name, args }),
  googleStatus: (plugin: string) => invoke<{ available: boolean; signed_in: boolean }>("google_status", { plugin }),
  googleSignIn: (name: string, plugin: string, scopes: string[]) => invoke<void>("google_sign_in", { name, plugin, scopes }),
  googleSignOut: (name: string, plugin: string) => invoke<void>("google_sign_out", { name, plugin }),
  mcpLogs: (name: string) => invoke<string[]>("mcp_logs", { name }),
  skillsPaths: (project?: string) => invoke<{ global: string; project: string | null }>("skills_paths", { project }),

  ptySpawn: (cwd: string, cols: number, rows: number) => invoke<string>("pty_spawn", { cwd, cols, rows }),
  ptyWrite: (id: string, data: string) => invoke<void>("pty_write", { id, data }),
  ptyResize: (id: string, cols: number, rows: number) => invoke<void>("pty_resize", { id, cols, rows }),
  ptyKill: (id: string) => invoke<void>("pty_kill", { id }),
};

export function basename(p: string) {
  const parts = p.replace(/\\/g, "/").replace(/\/$/, "").split("/");
  return parts[parts.length - 1] || p;
}
