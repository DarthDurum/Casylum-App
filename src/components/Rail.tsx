import { useEffect, useRef, useState } from "react";
import { Check, ChevronDown, ChevronRight, Command, Folder, FolderOpen, MessageSquare, Moon, Pencil, Plus, Puzzle, Settings2, Sun, Trash2, X } from "lucide-react";
import { open } from "@tauri-apps/plugin-dialog";
import { basename, type SessionSummary } from "../lib/api";
import { useStore } from "../store";
import { ConfirmButton } from "./ConfirmButton";
import { resolveMode, themeById } from "../lib/themes";

function ago(ms: number) {
  const s = (Date.now() - ms) / 1000;
  if (s < 60) return "now";
  if (s < 3600) return `${Math.floor(s / 60)}m`;
  if (s < 86400) return `${Math.floor(s / 3600)}h`;
  return `${Math.floor(s / 86400)}d`;
}

export function Rail() {
  const settings = useStore((s) => s.settings);
  const project = useStore((s) => s.project);
  const sessions = useStore((s) => s.sessions);
  const sessionId = useStore((s) => s.sessionId);
  const chats = useStore((s) => s.chats);
  const st = useStore.getState;
  const projects = useStore((s) => s.projects);
  const mcp = useStore((s) => s.mcpServers);
  const [picker, setPicker] = useState(false);
  const pickerRef = useRef<HTMLDivElement>(null);
  // The folder menu closes on a click elsewhere or Escape, like every other menu.
  useEffect(() => {
    if (!picker) return;
    const down = (e: MouseEvent) => !pickerRef.current?.contains(e.target as Node) && setPicker(false);
    const key = (e: KeyboardEvent) => e.key === "Escape" && setPicker(false);
    document.addEventListener("mousedown", down);
    window.addEventListener("keydown", key);
    return () => {
      document.removeEventListener("mousedown", down);
      window.removeEventListener("keydown", key);
    };
  }, [picker]);
  const known = new Set(projects.map((p) => p.id));
  // Chats outside any project (or in one that was deleted).
  const loose = sessions.filter((s) => !s.project_id || !known.has(s.project_id));
  // Folder tags only help when chats are spread over more than one folder.
  const mixedFolders = new Set(loose.map((s) => s.project)).size > 1;
  const [openProjects, setOpenProjects] = useState<Record<string, boolean>>(() => {
    const out: Record<string, boolean> = {};
    try {
      for (let i = 0; i < localStorage.length; i++) {
        const k = localStorage.key(i);
        if (k?.startsWith("project-open:")) out[k.slice(13)] = localStorage.getItem(k) === "1";
      }
    } catch {
      /* storage unavailable */
    }
    return out;
  });
  const setOpen = (id: string, v: boolean) => {
    setOpenProjects((o) => ({ ...o, [id]: v }));
    try {
      localStorage.setItem(`project-open:${id}`, v ? "1" : "0");
    } catch {
      /* storage unavailable */
    }
  };
  // The chat you're in stays visible until you fold its project.
  const current = sessions.find((s) => s.id === sessionId);
  const toggleProject = (id: string) => setOpen(id, !(openProjects[id] ?? current?.project_id === id));
  const mcpLive = mcp.filter((m) => m.status === "connected").length;
  const mcpErrors = mcp.filter((m) => m.status === "error").length;
  const theme = themeById(settings?.palette);
  const mode = resolveMode(settings?.theme);
  const mcpTitle = mcp.length ? `${mcpLive} of ${mcp.length} MCP servers connected${mcpErrors ? `, ${mcpErrors} failed` : ""}` : "Connect MCP servers";

  const pickFolder = async () => {
    const dir = await open({ directory: true, multiple: false });
    if (typeof dir === "string") await st().openProject(dir);
    setPicker(false);
  };

  return (
    <aside className="rail">
      <div className="brand" data-tauri-drag-region="deep">
        <div className="brand-mark" />
        <span>Casylum</span>
        <span className="brand-by" role="img" aria-label="by LarpAI Labs" title="by LarpAI Labs">
          <i aria-hidden="true" />
          <span className="by-text" aria-hidden="true"><b>LarpAI</b> Labs</span>
        </span>
      </div>

      <div className="project-switch" ref={pickerRef}>
        <button className="project-btn" onClick={() => setPicker((p) => !p)} title="Folder for this chat. Other chats keep their own." aria-expanded={picker} aria-haspopup="menu">
          <FolderOpen size={14} />
          <span className="project-name">{project ? basename(project) : "No folder"}</span>
          <ChevronDown size={13} />
        </button>
        {picker && (
          <div className="menu down">
            {settings?.recent_projects.map((p) => (
              <div key={p} className="menu-item row">
                <button
                  className="mi-main"
                  onClick={() => {
                    void st().openProject(p);
                    setPicker(false);
                  }}
                >
                  {basename(p)}
                  <small>{p}</small>
                </button>
                <button className="icon-btn sm" title="Remove from list" onClick={() => st().closeProject(p)}>
                  <X size={12} />
                </button>
              </div>
            ))}
            <button className="menu-item subtle" onClick={pickFolder}>
              <FolderOpen size={14} /> Open folder…
            </button>
            <button
              className="menu-item subtle"
              onClick={() => {
                void st().leaveProject();
                setPicker(false);
              }}
            >
              <MessageSquare size={14} /> No folder
              {!project && <Check size={14} />}
            </button>
          </div>
        )}
      </div>

      <button className="new-chat" onClick={() => st().newChat()}>
        <Plus size={16} />
        New chat
        <kbd>Ctrl N</kbd>
      </button>
      <button className="new-chat" onClick={() => st().setModal("palette")}>
        <Command size={15} />
        Commands
        <kbd>Ctrl K</kbd>
      </button>

      <nav className="session-list">
        <div className="rail-label row">
          Projects
          <button className="icon-btn xs" title="New project" onClick={() => st().editProject(null)}>
            <Plus size={13} />
          </button>
        </div>
        {projects.length === 0 && (
          <button className="rail-empty link" onClick={() => st().editProject(null)}>
            Group chats with a folder and instructions
          </button>
        )}
        {projects.map((p) => {
          const list = sessions.filter((s) => s.project_id === p.id);
          const isOpen = openProjects[p.id] ?? current?.project_id === p.id;
          return (
            <div key={p.id} className="rail-project">
              <div
                className="project-row"
                role="button"
                tabIndex={0}
                aria-expanded={isOpen}
                onClick={() => toggleProject(p.id)}
                onKeyDown={(e) => {
                  if (e.target === e.currentTarget && (e.key === "Enter" || e.key === " ")) {
                    e.preventDefault();
                    toggleProject(p.id);
                  }
                }}
                title={p.folder || p.name}
              >
                {isOpen ? <ChevronDown size={13} /> : <ChevronRight size={13} />}
                <Folder size={14} className="project-icon" />
                <span className="session-title">{p.name}</span>
                {!isOpen && list.some((s) => waiting(chats[s.id])) ? (
                  <span className="ask-dot" title="A chat is waiting for your approval" />
                ) : (
                  list.some((s) => chats[s.id]?.running) && !isOpen && <span className="live-dot" title="Working" />
                )}
                <button
                  className="icon-btn sm row-action"
                  title="Edit project"
                  onClick={(e) => {
                    e.stopPropagation();
                    st().editProject(p.id);
                  }}
                >
                  <Pencil size={12} />
                </button>
                <button
                  className="icon-btn sm row-action"
                  title={`New chat in ${p.name}`}
                  onClick={(e) => {
                    e.stopPropagation();
                    setOpen(p.id, true);
                    void st().newChat(p.id);
                  }}
                >
                  <Plus size={13} />
                </button>
              </div>
              {isOpen && (
                <div className="project-chats">
                  {list.length === 0 && <div className="rail-empty">No chats yet</div>}
                  {list.map((s) => (
                    <SessionRow key={s.id} s={s} active={s.id === sessionId} running={!!chats[s.id]?.running} asking={waiting(chats[s.id])} />
                  ))}
                </div>
              )}
            </div>
          );
        })}

        <div className="rail-label">Chats</div>
        {loose.length === 0 && <div className="rail-empty">No chats yet</div>}
        {loose.map((s) => (
          <SessionRow key={s.id} s={s} active={s.id === sessionId} running={!!chats[s.id]?.running} asking={waiting(chats[s.id])} folderTag={mixedFolders} />
        ))}
      </nav>

      <div className="rail-foot">
        <button className="rail-btn" onClick={() => st().openSettings(mcpErrors ? "mcp" : "providers")} title={`Settings (Ctrl+,)${mcpErrors ? ` · ${mcpTitle}` : ""}`}>
          <Settings2 size={15} /> Settings
          {mcpErrors > 0 && <span className="rail-dot err" />}
        </button>
        <button className="icon-btn" title="Plugin catalog" onClick={() => st().setModal("catalog")}>
          <Puzzle size={15} />
        </button>
        <button className="icon-btn" title={`Switch to ${theme.name} ${mode === "light" ? theme.variants[0] : theme.variants[1]} (Ctrl+Shift+L)`} onClick={() => st().toggleTheme()}>
          {mode === "light" ? <Moon size={15} /> : <Sun size={15} />}
        </button>
      </div>
    </aside>
  );
}

/** A chat that stopped to ask before an edit or command. */
const waiting = (c: { approvals: Record<string, unknown> } | undefined) => !!c && Object.keys(c.approvals).length > 0;

function SessionRow({ s, active, running, asking, folderTag }: { s: SessionSummary; active: boolean; running: boolean; asking: boolean; folderTag?: boolean }) {
  const st = useStore.getState;
  const [renaming, setRenaming] = useState(false);
  const [name, setName] = useState(s.title);
  // Enter and Escape end the edit, and then the box loses focus too: only the
  // first of those may decide, or Escape would save through the blur.
  const ended = useRef(false);
  const startRename = () => {
    if (running) return st().notify("Wait for this chat to finish before renaming it.");
    ended.current = false;
    setName(s.title);
    setRenaming(true);
  };
  const finishRename = (save: boolean) => {
    if (ended.current) return;
    ended.current = true;
    setRenaming(false);
    if (save && name.trim() && name.trim() !== s.title) void st().renameSession(s.id, name);
  };
  return (
    <div
      className={`session ${active ? "active" : ""}`}
      role="button"
      tabIndex={0}
      aria-current={active ? "page" : undefined}
      onClick={() => !renaming && st().selectSession(s.id)}
      onDoubleClick={startRename}
      onKeyDown={(e) => {
        if (renaming || e.target !== e.currentTarget) return;
        if (e.key === "Enter" || e.key === " ") {
          e.preventDefault();
          void st().selectSession(s.id);
        } else if (e.key === "F2") {
          e.preventDefault();
          startRename();
        }
      }}
    >
      {asking ? <span className="ask-dot" title="Waiting for your approval" /> : running && <span className="live-dot" title="Working" />}
      {renaming ? (
        <input
          className="session-rename"
          autoFocus
          value={name}
          maxLength={120}
          aria-label="Chat name"
          onChange={(e) => setName(e.target.value)}
          onFocus={(e) => e.target.select()}
          onClick={(e) => e.stopPropagation()}
          onBlur={() => finishRename(true)}
          onKeyDown={(e) => {
            e.stopPropagation();
            if (e.key === "Enter") finishRename(true);
            else if (e.key === "Escape") finishRename(false);
          }}
        />
      ) : (
        <span className="session-title" title={s.title}>
          {s.title}
        </span>
      )}
      {!renaming && folderTag && s.project && (
        <span className="session-folder" title={s.project}>
          {basename(s.project)}
        </span>
      )}
      {!renaming && (
        <>
          <span className="session-time">{ago(s.updated_at)}</span>
          <button
            className="icon-btn sm session-edit"
            title="Rename chat (F2)"
            aria-label="Rename chat"
            onClick={(e) => {
              e.stopPropagation();
              startRename();
            }}
          >
            <Pencil size={12} />
          </button>
          <ConfirmButton
            className="icon-btn sm session-del"
            label={running ? "Stop this chat before deleting it" : "Delete chat"}
            disabled={running}
            onConfirm={() => void st().deleteSession(s.id)}
          >
            <Trash2 size={12} />
          </ConfirmButton>
        </>
      )}
    </div>
  );
}
