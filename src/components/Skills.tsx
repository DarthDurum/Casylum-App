import { useEffect, useRef, useState } from "react";
import { ArrowLeft, FileUp, FolderGit2, Globe, Plus, Sparkles, Trash2 } from "lucide-react";
import { open } from "@tauri-apps/plugin-dialog";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { api, type Skill } from "../lib/api";
import { useStore } from "../store";
import { CodeView } from "./Code";
import { ConfirmButton } from "./ConfirmButton";

const TEMPLATE = (name: string) => `---
name: ${name}
description: One sentence on when the agent should use this skill.
---

# ${name}

Step-by-step instructions the agent follows when this skill applies.

1. ...
2. ...
`;

type Scope = "global" | "project";

/** A button with a small menu: "All projects" or "This folder". */
function ScopeButton({ icon, label, onPick, hasFolder }: { icon: React.ReactNode; label: string; onPick: (s: Scope) => void; hasFolder: boolean }) {
  const [menu, setMenu] = useState(false);
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!menu) return;
    const close = (e: MouseEvent) => !ref.current?.contains(e.target as Node) && setMenu(false);
    document.addEventListener("mousedown", close);
    return () => document.removeEventListener("mousedown", close);
  }, [menu]);
  return (
    <div className="menu-anchor" ref={ref}>
      <button className="btn sm" onClick={() => (hasFolder ? setMenu((m) => !m) : onPick("global"))}>
        {icon} {label}
      </button>
      {menu && (
        <div className="menu down scope-menu">
          <button className="menu-item" onClick={() => (setMenu(false), onPick("global"))}>
            <Globe size={14} /> For all chats
          </button>
          <button className="menu-item" onClick={() => (setMenu(false), onPick("project"))}>
            <FolderGit2 size={14} /> Only this chat's folder
          </button>
        </div>
      )}
    </div>
  );
}

/** Skills page inside Settings: a list, and an editor for one skill. */
export function SkillsPane({ onEditing, onDirty }: { onEditing: (editing: boolean) => void; onDirty?: (dirty: boolean) => void }) {
  const project = useStore((s) => s.project) ?? undefined;
  const notify = useStore((s) => s.notify);
  const [skills, setSkills] = useState<Skill[]>([]);
  const [sel, setSel] = useState<Skill | null>(null);
  const [draft, setDraft] = useState<{ scope: Scope; name: string; content: string; isNew: boolean } | null>(null);
  // The text as last opened or saved, to tell whether leaving loses edits.
  const [saved, setSaved] = useState<string | null>(null);
  const dirty = !!draft && draft.content !== saved;
  const [paths, setPaths] = useState<{ global: string; project: string | null }>({ global: "", project: null });

  const load = async () => {
    setSkills(await api.skillsList(project));
    setPaths(await api.skillsPaths(project));
  };
  useEffect(() => {
    void load();
  }, [project]);
  useEffect(() => onEditing(!!draft), [draft]);
  useEffect(() => onDirty?.(dirty), [dirty]);

  const openSkill = async (s: Skill) => {
    try {
      const content = await api.skillRead(s.dir);
      setSel(s);
      setSaved(content);
      setDraft({ scope: s.scope, name: s.name, content, isNew: false });
    } catch (e) {
      notify(`Couldn't open ${s.name}: ${e}`);
    }
  };

  const save = async () => {
    if (!draft) return;
    // A new skill must not silently replace one that already has its name.
    if (draft.isNew && skills.some((x) => x.scope === draft.scope && x.dir.replace(/\\/g, "/").split("/").pop() === draft.name)) {
      return notify(`A skill named ${draft.name} already exists here. Pick another name.`);
    }
    try {
      const folder = draft.isNew ? draft.name : sel ? sel.dir.replace(/\\/g, "/").split("/").pop()! : draft.name;
      const dir = await api.skillSave(draft.scope, project, folder, draft.content);
      notify("Skill saved");
      setSaved(draft.content);
      setDraft((d) => (d ? { ...d, isNew: false } : d));
      await load();
      // A skill made here can be deleted right away, like one that was opened.
      if (!sel) setSel({ name: draft.name, description: "", scope: draft.scope, dir, enabled: true });
    } catch (e) {
      notify(String(e));
    }
  };

  const importPaths = async (paths: string[], scope: Scope) => {
    if (!paths.length) return;
    try {
      const { imported, errors } = await api.skillImportFiles(paths, scope, project);
      const names = imported.map((g) => g.name).join(", ");
      const replaced = imported.filter((g) => g.replaced).length;
      const failed = errors.length ? `. Couldn't import: ${errors.join("; ")}` : "";
      notify(`Imported ${imported.length === 1 ? "skill" : `${imported.length} skills`}: ${names}${replaced ? ` (${replaced} replaced)` : ""}${failed}`);
      await load();
    } catch (e) {
      notify(String(e));
    }
  };

  const importFiles = async (scope: Scope) => {
    const picked = await open({
      multiple: true,
      directory: false,
      title: "Import skills",
      filters: [{ name: "Skill (.md, .zip, .skill)", extensions: ["md", "markdown", "zip", "skill"] }],
    });
    const paths = Array.isArray(picked) ? picked : typeof picked === "string" ? [picked] : [];
    await importPaths(paths, scope);
  };

  // Files dropped on the list are added for all chats.
  const [dropping, setDropping] = useState(false);
  const editingRef = useRef(false);
  editingRef.current = !!draft;
  const importRef = useRef(importPaths);
  importRef.current = importPaths;
  useEffect(() => {
    let un: (() => void) | undefined;
    let gone = false;
    try {
      void getCurrentWebview()
        .onDragDropEvent((e) => {
          if (editingRef.current) return;
          const p = e.payload;
          if (p.type === "enter" || p.type === "over") setDropping(true);
          else if (p.type === "leave") setDropping(false);
          else if (p.type === "drop") {
            setDropping(false);
            const ok = p.paths.filter((f) => /\.(md|markdown|zip|skill)$/i.test(f));
            if (!ok.length) notify("Drop a .md, .zip or .skill file to add a skill.");
            else void importRef.current(ok, "global");
          }
        })
        .then((f) => (gone ? f() : (un = f)))
        .catch(() => {});
    } catch {
      // plain browser preview
    }
    return () => {
      gone = true;
      un?.();
    };
  }, []);

  if (draft)
    return (
      <div className="skill-edit">
        <div className="skill-editor-head">
          <ConfirmButton
            className="icon-btn"
            label="Back to skills"
            confirmLabel="Discard changes?"
            skip={!dirty}
            onConfirm={() => {
              setDraft(null);
              setSel(null);
            }}
          >
            <ArrowLeft size={15} />
          </ConfirmButton>
          {draft.isNew ? (
            <input
              className="name-input"
              value={draft.name}
              onChange={(e) => {
                const name = e.target.value.replace(/[^A-Za-z0-9_-]/g, "-");
                setDraft({ ...draft, name, content: draft.content.replace(/^name: .*$/m, `name: ${name}`) });
              }}
            />
          ) : (
            <span className="skill-title">{draft.name}</span>
          )}
          <span className="tag">{draft.scope === "project" ? "This folder" : "All chats"}</span>
          <div className="spacer" />
          {sel && (
            <ConfirmButton
              className="icon-btn"
              label="Delete skill (removes its folder)"
              onConfirm={async () => {
                try {
                  await api.skillDelete(sel.dir);
                  notify(`Deleted ${sel.name}`);
                  setSel(null);
                  setDraft(null);
                  await load();
                } catch (e) {
                  notify(String(e));
                }
              }}
            >
              <Trash2 size={14} />
            </ConfirmButton>
          )}
          <button className="btn primary sm" onClick={save}>
            Save
          </button>
        </div>
        <div className="skill-code">
          <CodeView key={(sel?.dir ?? "new") + draft.scope} path="SKILL.md" value={draft.content} onChange={(content) => setDraft((d) => (d ? { ...d, content } : d))} />
        </div>
      </div>
    );

  const groups: Array<[Scope, string]> = [
    ["project", "This chat's folder"],
    ["global", "All chats"],
  ];

  return (
    <>
      <div className="pane-head">
        <p className="muted small">
          Skills are reusable instructions. The agent sees each skill's description and loads the full text when a task needs it. Claude Code-style skill folders (a SKILL.md, plus any scripts) work as they are. Import any .md file to make it a skill, or a .zip / .skill package, or drop the files here.
        </p>
        <div className="pane-actions">
          <ScopeButton
            icon={<Plus size={13} />}
            label="New skill"
            hasFolder={!!project}
            onPick={(scope) => {
              setSel(null);
              setSaved(TEMPLATE("my-skill"));
              setDraft({ scope, name: "my-skill", content: TEMPLATE("my-skill"), isNew: true });
            }}
          />
          <ScopeButton icon={<FileUp size={13} />} label="Import file" hasFolder={!!project} onPick={importFiles} />
        </div>
      </div>
      {dropping && <div className="skill-drop">Drop .md, .zip or .skill files to add them for all chats</div>}
      {groups.map(([scope, label]) => {
        const list = skills.filter((s) => s.scope === scope);
        if (scope === "project" && !project) return null;
        return (
          <div key={scope} className="skill-group">
            <div className="menu-label">
              {scope === "project" ? <FolderGit2 size={12} /> : <Globe size={12} />} {label}
            </div>
            {list.length === 0 && <div className="rail-empty">None yet</div>}
            {list.map((s) => (
              <div
                key={s.dir}
                className="skill-row"
                role="button"
                tabIndex={0}
                onClick={() => openSkill(s)}
                onKeyDown={(e) => e.target === e.currentTarget && (e.key === "Enter" || e.key === " ") && (e.preventDefault(), void openSkill(s))}
              >
                <Sparkles size={13} />
                <div className="skill-meta">
                  <span>{s.name}</span>
                  <small>{s.description || "No description"}</small>
                </div>
                <label className="switch" onClick={(e) => e.stopPropagation()} title={s.enabled ? "On" : "Off"}>
                  <input
                    type="checkbox"
                    aria-label={`${s.name} on`}
                    checked={s.enabled}
                    onChange={async (e) => {
                      try {
                        await api.skillToggle(s.scope, s.name, e.target.checked);
                        await useStore.getState().reloadSettings();
                      } catch (err) {
                        notify(String(err));
                      }
                      await load();
                    }}
                  />
                  <span />
                </label>
              </div>
            ))}
          </div>
        );
      })}
      <div className="skill-paths muted small">
        <div>
          All chats: <span className="mono">{paths.global}</span>
        </div>
        {paths.project && (
          <div>
            This folder: <span className="mono">{paths.project}</span>
          </div>
        )}
      </div>
    </>
  );
}
