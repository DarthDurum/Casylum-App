import { create } from "zustand";
import {
  api,
  type AgentEvent,
  type Attachment,
  type McpServer,
  type Message,
  type Project,
  type Provider,
  type RunInfo,
  type SessionSummary,
  type Settings,
  type Usage,
} from "./lib/api";
import type { ModelList } from "./lib/models";
import { applyTextSize, applyTheme, resolveMode } from "./lib/themes";
import { before, turns, withoutReply, withoutTurn, promptParts, type Turn } from "./lib/turns";

export interface Approval {
  requestId: string;
  name: string;
  input: any;
}

export interface Draft {
  text: string;
  thinking: string;
  pendingTool: string | null;
}

export interface ChatState {
  messages: Message[];
  draft: Draft | null;
  running: boolean;
  approvals: Record<string, Approval>; // by tool_use_id
  activeTool: string | null; // tool_use_id currently executing
  liveResults: Record<string, Extract<Message["content"][number], { type: "tool_result" }>>; // results not yet committed
  usage: Usage;
  runs: RunInfo[];
  error: string | null;
  /** What the last run wants the user to know (cut-off reply, step limit, key switch). Cleared when a run starts. */
  notices: string[];
  lastRun: { id: string; files: number } | null;
}

export type PanelTab = "plan" | "changes" | "files" | "terminal";
export type Modal = null | "settings" | "palette" | "project" | "catalog";
export type SettingsTab = "providers" | "general" | "appearance" | "skills" | "mcp" | "plugins" | "tokens";

const emptyChat = (): ChatState => ({
  messages: [],
  draft: null,
  running: false,
  approvals: {},
  activeTool: null,
  liveResults: {},
  usage: { input_tokens: 0, output_tokens: 0 },
  runs: [],
  error: null,
  notices: [],
  lastRun: null,
});

interface Store {
  ready: boolean;
  settings: Settings | null;
  providers: Provider[];
  /** Live model lists by provider id. */
  models: Record<string, ModelList>;
  modelsLoading: Record<string, boolean>;
  /** The current chat's folder (or the folder a new chat will start in). null means no folder. */
  project: string | null;
  sessions: SessionSummary[];
  sessionId: string | null;
  chats: Record<string, ChatState>;
  panel: PanelTab;
  panelOpen: boolean;
  modal: Modal;
  settingsTab: SettingsTab;
  /** A plugin fetched elsewhere (an update), for the catalog to confirm. */
  pendingPlugin: import("./lib/api").PluginPreview | null;
  /** The project being edited in the project dialog; null creates one. */
  editingProject: string | null;
  projects: Project[];
  mcpServers: McpServer[];
  focusFile: string | null;
  toast: string | null;

  init(): Promise<void>;
  refreshProviders(): Promise<void>;
  loadModels(provider: string, refresh?: boolean): Promise<ModelList | null>;
  /** Clear the current chat's folder. */
  leaveProject(): Promise<void>;
  /** Saves at once. Resolves false (after telling the user) when the save failed. */
  updateSettings(patch: Partial<Settings>): Promise<boolean>;
  /** Set the current chat's folder. Other chats keep theirs. */
  openProject(path: string): Promise<void>;
  closeProject(path: string): Promise<void>;
  refreshSessions(): Promise<void>;
  /** Start a chat, inside a project when one is given. */
  newChat(projectId?: string | null): Promise<string | null>;
  refreshProjects(): Promise<void>;
  /** Open the project dialog: an id edits that project, null creates one. */
  editProject(id: string | null): void;
  /** Move a chat into a project, or out with null. */
  moveToProject(sessionId: string, projectId: string | null): Promise<void>;
  openSettings(tab: SettingsTab): void;
  /** Switches the current theme between its dark and light variants. */
  toggleTheme(): void;
  refreshMcp(): Promise<void>;
  selectSession(id: string): Promise<void>;
  deleteSession(id: string): Promise<void>;
  renameSession(id: string, title: string): Promise<void>;
  /** Re-read settings the core changed on its own (skill switches, recent folders). */
  reloadSettings(): Promise<void>;
  send(text: string, attachments?: Attachment[]): Promise<void>;
  /** Remove a turn: the message the user sent and its reply. */
  deleteTurn(start: number): Promise<void>;
  /** Remove only the reply to a turn, keeping what the user sent. */
  deleteReply(start: number): Promise<void>;
  /** Drop the turn's reply and everything after it, then send its prompt again. */
  retry(start: number): Promise<void>;
  /** Replace the turn's prompt (dropping everything after it) and send it. */
  editAndSend(start: number, text: string, attachments: Attachment[]): Promise<void>;
  stop(): Promise<void>;
  decide(toolUseId: string, decision: "allow" | "allow_always" | "deny"): Promise<void>;
  revert(runId: string): Promise<void>;
  setPanel(tab: PanelTab): void;
  togglePanel(): void;
  setModal(m: Modal): void;
  showFile(path: string): void;
  notify(msg: string): void;
  handleEvent(ev: AgentEvent): void;
}

let toastTimer: number | undefined;

/** Fetch model lists for every provider the user can use (cached in Rust). */
function loadUsableModels() {
  const st = useStore.getState();
  for (const p of st.providers) {
    if ((p.has_key || !p.needs_key) && !st.models[p.id]) void st.loadModels(p.id);
  }
}

export const useStore = create<Store>((set, get) => {
  const patchChat = (sid: string, fn: (c: ChatState) => Partial<ChatState>) =>
    set((s) => {
      const cur = s.chats[sid] ?? emptyChat();
      return { chats: { ...s.chats, [sid]: { ...cur, ...fn(cur) } } };
    });

  // Streamed text and thinking arrive many times per frame. Collect them and
  // apply once per animation frame, so the chat re-renders at most 60 times a
  // second instead of on every token (which made the live view flicker).
  const pendingDeltas = new Map<string, { text: string; thinking: string }>();
  let deltaFrame = 0;
  const flushDeltas = (only?: string) => {
    for (const [sid, d] of pendingDeltas) {
      if (only && sid !== only) continue;
      pendingDeltas.delete(sid);
      if (!d.text && !d.thinking) continue;
      patchChat(sid, (c) => {
        const cur = c.draft ?? { text: "", thinking: "", pendingTool: null };
        return { draft: { ...cur, text: cur.text + d.text, thinking: cur.thinking + d.thinking } };
      });
    }
  };
  const queueDelta = (sid: string, key: "text" | "thinking", text: string) => {
    const d = pendingDeltas.get(sid) ?? { text: "", thinking: "" };
    d[key] += text;
    pendingDeltas.set(sid, d);
    if (!deltaFrame)
      deltaFrame = requestAnimationFrame(() => {
        deltaFrame = 0;
        flushDeltas();
      });
  };

  const loadChat = async (id: string) => {
    const sess = await api.loadSession(id);
    patchChat(id, (c) => ({ messages: sess.messages, usage: sess.usage, runs: sess.runs, running: c.running }));
  };

  /** Change the current chat's folder ("" for none). With no chat open yet,
   *  it becomes the folder the next new chat starts in. */
  const setFolder = async (path: string) => {
    const sid = get().sessionId;
    if (sid) {
      try {
        await api.setSessionProject(sid, path);
      } catch (e) {
        get().notify(String(e));
        return;
      }
      set((s) => ({ sessions: s.sessions.map((x) => (x.id === sid ? { ...x, project: path } : x)) }));
    }
    set({ project: path || null });
  };

  /** Save a chat with one turn changed. Returns false if nothing was saved. */
  const rewrite = async (start: number, change: (messages: Message[], t: Turn) => Message[]) => {
    const sid = get().sessionId;
    const chat = sid ? get().chats[sid] : undefined;
    if (!sid || !chat || chat.running) return false;
    const t = turns(chat.messages).find((x) => x.start === start);
    if (!t) return false;
    const next = change(chat.messages, t);
    try {
      await api.setMessages(sid, next);
    } catch (e) {
      get().notify(String(e));
      return false;
    }
    patchChat(sid, () => ({ messages: next, lastRun: null, error: null }));
    return true;
  };

  return {
    ready: false,
    settings: null,
    providers: [],
    models: {},
    modelsLoading: {},
    project: null,
    sessions: [],
    sessionId: null,
    chats: {},
    panel: "plan",
    panelOpen: true,
    modal: null,
    settingsTab: "providers",
    editingProject: null,
    pendingPlugin: null,
    projects: [],
    mcpServers: [],
    focusFile: null,
    toast: null,

    async init() {
      const [settings, providers, running] = await Promise.all([api.getSettings(), api.listProviders(), api.running()]);
      applyTheme(settings.palette, settings.theme);
      applyTextSize(settings.chat_text);
      set({ settings, providers, project: null, ready: true });
      void get().refreshProjects();
      void get().refreshMcp();
      for (const sid of running) patchChat(sid, () => ({ running: true }));
      loadUsableModels();
      await get().refreshSessions();
      const first = get().sessions[0];
      if (first) await get().selectSession(first.id);
    },

    async refreshProviders() {
      set({ providers: await api.listProviders() });
      loadUsableModels();
    },

    async loadModels(provider, refresh = false) {
      if (get().modelsLoading[provider]) return get().models[provider] ?? null;
      set((s) => ({ modelsLoading: { ...s.modelsLoading, [provider]: true } }));
      try {
        const list = await api.listModels(provider, refresh);
        set((s) => ({ models: { ...s.models, [provider]: list } }));
        return list;
      } catch {
        return null;
      } finally {
        set((s) => ({ modelsLoading: { ...s.modelsLoading, [provider]: false } }));
      }
    },

    async leaveProject() {
      await setFolder("");
    },

    async updateSettings(patch) {
      const cur = get().settings;
      if (!cur) return false;
      const next = { ...cur, ...patch };
      set({ settings: next });
      if (patch.theme || patch.palette) applyTheme(next.palette, next.theme);
      if (patch.chat_text) applyTextSize(next.chat_text);
      try {
        await api.saveSettings(next);
        return true;
      } catch (e) {
        // Show what is really saved, not the change that failed.
        set({ settings: cur });
        if (patch.theme || patch.palette) applyTheme(cur.palette, cur.theme);
        if (patch.chat_text) applyTextSize(cur.chat_text);
        get().notify(`Couldn't save settings: ${e}`);
        return false;
      }
    },

    async openProject(path) {
      set({ settings: await api.addRecentProject(path) });
      await setFolder(path);
    },

    async closeProject(path) {
      // Only forgets it in the recent list; chats keep their folders.
      set({ settings: await api.removeRecentProject(path) });
    },

    async refreshSessions() {
      // Every chat, whatever its folder.
      set({ sessions: await api.listSessions() });
    },

    async newChat(projectId = null) {
      const { settings } = get();
      if (!settings) return null;
      // A chat in a project starts in the project's folder.
      const group = projectId ? get().projects.find((p) => p.id === projectId) : undefined;
      const folder = group ? group.folder : get().project ?? "";
      const s = await api.createSession(folder, settings.provider, settings.model, group?.id ?? null);
      set({ project: folder || null });
      patchChat(s.id, () => emptyChat());
      set({ sessionId: s.id });
      await get().refreshSessions();
      return s.id;
    },

    async refreshProjects() {
      try {
        set({ projects: await api.projectsList() });
      } catch {
        /* older core */
      }
    },

    editProject(id) {
      set({ editingProject: id, modal: "project" });
    },

    async moveToProject(sessionId, projectId) {
      try {
        const s = await api.setSessionGroup(sessionId, projectId);
        set((st) => ({ sessions: st.sessions.map((x) => (x.id === sessionId ? { ...x, project_id: s.project_id ?? null, project: s.project } : x)) }));
        if (get().sessionId === sessionId) set({ project: s.project || null });
      } catch (e) {
        get().notify(String(e));
      }
    },

    toggleTheme() {
      void get().updateSettings({ theme: resolveMode(get().settings?.theme) === "light" ? "dark" : "light" });
    },

    openSettings(tab) {
      set({ settingsTab: tab, modal: "settings" });
    },

    async refreshMcp() {
      try {
        set({ mcpServers: await api.mcpStatus() });
      } catch {
        /* older core */
      }
    },

    async selectSession(id) {
      const summary = get().sessions.find((s) => s.id === id);
      set({ sessionId: id, project: summary ? summary.project || null : get().project });
      try {
        await loadChat(id);
      } catch (e) {
        get().notify(`Couldn't open this chat: ${e}`);
      }
    },

    async deleteSession(id) {
      try {
        await api.deleteSession(id);
      } catch (e) {
        get().notify(String(e));
        return;
      }
      const wasCurrent = get().sessionId === id;
      const order = get().sessions;
      const at = order.findIndex((s) => s.id === id);
      const chats = { ...get().chats };
      delete chats[id];
      set({ chats, sessionId: wasCurrent ? null : get().sessionId });
      await get().refreshSessions();
      // Deleting the open chat moves to the one next to it, not to a blank page.
      if (wasCurrent) {
        const rest = get().sessions;
        const next = rest.find((s) => s.id === order[at + 1]?.id) ?? rest.find((s) => s.id === order[at - 1]?.id) ?? rest[0];
        if (next) await get().selectSession(next.id);
      }
    },

    async renameSession(id, title) {
      try {
        await api.renameSession(id, title);
        await get().refreshSessions();
      } catch (e) {
        get().notify(String(e));
      }
    },

    async reloadSettings() {
      try {
        set({ settings: await api.getSettings() });
      } catch {
        /* keep the copy we have */
      }
    },

    async send(text, attachments = []) {
      const { settings } = get();
      if (!settings) return;
      let sid = get().sessionId;
      if (!sid) sid = await get().newChat();
      if (!sid) return;
      patchChat(sid, () => ({ running: true, error: null, notices: [], lastRun: null, draft: { text: "", thinking: "", pendingTool: null } }));
      try {
        await api.send(sid, text, attachments, settings.provider, settings.model);
      } catch (e) {
        patchChat(sid, () => ({ running: false, draft: null, error: String(e) }));
      }
    },

    async deleteTurn(start) {
      await rewrite(start, withoutTurn);
    },

    async deleteReply(start) {
      await rewrite(start, withoutReply);
    },

    async retry(start) {
      const sid = get().sessionId;
      const prompt = sid ? get().chats[sid]?.messages[start] : undefined;
      if (!prompt) return;
      const { text, attachments } = promptParts(prompt);
      if (await rewrite(start, before)) await get().send(text, attachments);
    },

    async editAndSend(start, text, attachments) {
      if (!text.trim() && !attachments.length) return;
      if (await rewrite(start, before)) await get().send(text, attachments);
    },

    async stop() {
      const sid = get().sessionId;
      if (sid) await api.stop(sid);
    },

    async decide(toolUseId, decision) {
      const sid = get().sessionId;
      if (!sid) return;
      const ap = get().chats[sid]?.approvals[toolUseId];
      if (!ap) return;
      patchChat(sid, (c) => {
        const approvals = { ...c.approvals };
        delete approvals[toolUseId];
        return { approvals };
      });
      try {
        await api.decide(ap.requestId, decision);
      } catch (e) {
        // Put the question back so the run isn't left waiting with no buttons.
        patchChat(sid, (c) => ({ approvals: { ...c.approvals, [toolUseId]: ap } }));
        get().notify(String(e));
      }
    },

    async revert(runId) {
      const sid = get().sessionId;
      if (!sid) return;
      try {
        const files = await api.revertRun(sid, runId);
        get().notify(`Undid changes to ${files.length} file${files.length === 1 ? "" : "s"}`);
        await loadChat(sid);
        patchChat(sid, (c) => ({ lastRun: c.lastRun?.id === runId ? null : c.lastRun }));
      } catch (e) {
        get().notify(String(e));
      }
    },

    setPanel(tab) {
      set({ panel: tab, panelOpen: true });
    },
    togglePanel() {
      set({ panelOpen: !get().panelOpen });
    },
    setModal(m) {
      set({ modal: m });
    },
    showFile(path) {
      set({ focusFile: path, panel: "changes", panelOpen: true });
    },
    notify(msg) {
      set({ toast: msg });
      window.clearTimeout(toastTimer);
      toastTimer = window.setTimeout(() => set({ toast: null }), 3200);
    },

    handleEvent(ev) {
      const sid = ev.session_id;
      // Anything but a delta must see every delta that came before it.
      if (ev.kind !== "text_delta" && ev.kind !== "thinking_delta") flushDeltas(sid);
      switch (ev.kind) {
        case "started":
          patchChat(sid, () => ({ running: true, error: null, notices: [], draft: { text: "", thinking: "", pendingTool: null } }));
          break;
        case "text_delta":
          queueDelta(sid, "text", ev.text);
          break;
        case "thinking_delta":
          queueDelta(sid, "thinking", ev.text);
          break;
        case "tool_started":
          patchChat(sid, (c) => ({ draft: { ...(c.draft ?? { text: "", thinking: "", pendingTool: null }), pendingTool: ev.name } }));
          break;
        case "message":
          patchChat(sid, (c) => ({
            messages: [...c.messages, ev.message],
            draft: ev.message.role === "assistant" ? null : c.running ? { text: "", thinking: "", pendingTool: null } : null,
            activeTool: null,
            liveResults: ev.message.role === "user" ? {} : c.liveResults,
          }));
          if (ev.message.role === "user" && ev.message.content.some((b) => b.type === "text")) void get().refreshSessions();
          break;
        case "tool_result":
          patchChat(sid, (c) => ({ liveResults: { ...c.liveResults, [ev.block.tool_use_id]: ev.block }, activeTool: null }));
          break;
        case "tool_running":
          patchChat(sid, () => ({ activeTool: ev.tool_use_id }));
          break;
        case "approval":
          patchChat(sid, (c) => ({
            approvals: { ...c.approvals, [ev.tool_use_id]: { requestId: ev.request_id, name: ev.name, input: ev.input } },
          }));
          break;
        case "usage":
          patchChat(sid, () => ({ usage: ev.total }));
          break;
        case "error":
          patchChat(sid, () => ({ error: ev.message }));
          break;
        case "notice": {
          // Kept in the chat, not only in a toast that is gone in 3 seconds
          // (and that would show over a different chat).
          patchChat(sid, (c) => ({ notices: [...c.notices, ev.message].slice(-5) }));
          if (get().sessionId !== sid) {
            const title = get().sessions.find((x) => x.id === sid)?.title;
            get().notify(title ? `${title}: ${ev.message}` : ev.message);
          }
          break;
        }
        case "done":
          patchChat(sid, () => ({
            running: false,
            draft: null,
            approvals: {},
            activeTool: null,
            liveResults: {},
            lastRun: ev.files_changed > 0 ? { id: ev.run_id, files: ev.files_changed } : null,
          }));
          void get().refreshSessions();
          if (get().sessionId === sid) void loadChat(sid);
          break;
      }
    },
  };
});

export const useChat = () =>
  useStore((s) => (s.sessionId ? s.chats[s.sessionId] : undefined) ?? EMPTY);
const EMPTY = emptyChat();

export const currentProvider = (s: { settings: Settings | null; providers: Provider[] }) =>
  s.providers.find((p) => p.id === s.settings?.provider);
