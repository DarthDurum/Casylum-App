import { useEffect, useRef, useState } from "react";
import { ArrowLeft, FileUp, FolderGit2, Globe, Plus, Power, PowerOff, Puzzle, Sparkles, Trash2, X } from "lucide-react";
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

/** A checkbox for one skill or a whole list; `some` shows the dash for a partly selected list. */
function SelectBox({ label, on, some, onChange }: { label: string; on: boolean; some?: boolean; onChange: (on: boolean) => void }) {
  return (
    <input
      type="checkbox"
      className="select-box"
      aria-label={label}
      title={label}
      checked={on}
      ref={(el) => {
        if (el) el.indeterminate = !on && !!some;
      }}
      onClick={(e) => e.stopPropagation()}
      onChange={(e) => onChange(e.target.checked)}
    />
  );
}

const count = (n: number) => `${n} ${n === 1 ? "skill" : "skills"}`;

/** Skills page inside Settings: a list, and an editor for one skill. */
export function SkillsPane({ onEditing, onDirty }: { onEditing: (editing: boolean) => void; onDirty?: (dirty: boolean) => void }) {
  const project = useStore((s) => s.project) ?? undefined;
  const notify = useStore((s) => s.notify);
  const [skills, setSkills] = useState<Skill[]>([]);
  const [sel, setSel] = useState<Skill | null>(null);
  const [draft, setDraft] = useState<{ scope: Skill["scope"]; name: string; content: string; isNew: boolean; readOnly?: boolean } | null>(null);
  // The text as last opened or saved, to tell whether leaving loses edits.
  const [saved, setSaved] = useState<string | null>(null);
  const dirty = !!draft && draft.content !== saved;
  const [paths, setPaths] = useState<{ global: string; project: string | null }>({ global: "", project: null });

  // Folders of the ticked skills. Only what is still listed counts.
  const [picked, setPicked] = useState<ReadonlySet<string>>(new Set());
  const [busy, setBusy] = useState(false);
  const chosen = skills.filter((s) => picked.has(s.dir));
  const deletable = chosen.filter((s) => s.editable);
  const pick = (list: Skill[], on: boolean) =>
    setPicked((p) => {
      const next = new Set(p);
      for (const s of list) on ? next.add(s.dir) : next.delete(s.dir);
      return next;
    });

  const setEnabled = async (list: Skill[], enabled: boolean) => {
    setBusy(true);
    try {
      await api.skillsToggle(
        list.map(({ scope, name }) => ({ scope, name })),
        enabled,
      );
      await useStore.getState().reloadSettings();
      notify(`Turned ${enabled ? "on" : "off"} ${count(list.length)}`);
    } catch (e) {
      notify(String(e));
    }
    await load();
    setBusy(false);
  };

  const deleteChosen = async () => {
    setBusy(true);
    try {
      const { deleted, errors } = await api.skillsDelete(deletable.map((s) => s.dir));
      notify(`Deleted ${count(deleted.length)}${errors.length ? `. Couldn't delete: ${errors.join("; ")}` : ""}`);
    } catch (e) {
      notify(String(e));
    }
    await load();
    setBusy(false);
  };

  const load = async () => {
    const list = await api.skillsList(project);
    setSkills(list);
    // Forget ticks on skills that are gone, so one that comes back isn't ticked.
    setPicked((p) => new Set(list.filter((s) => p.has(s.dir)).map((s) => s.dir)));
    setPaths(await api.skillsPaths(project));
  };
  useEffect(() => {
    void load();
  }, [project]);
  // Braces: an effect must not return what the callbacks return.
  useEffect(() => void onEditing(!!draft), [draft]);
  useEffect(() => void onDirty?.(dirty), [dirty]);

  const openSkill = async (s: Skill) => {
    try {
      const content = await api.skillRead(s.dir);
      setSel(s);
      setSaved(content);
      setDraft({ scope: s.scope, name: s.name, content, isNew: false, readOnly: !s.editable });
    } catch (e) {
      notify(`Couldn't open ${s.name}: ${e}`);
    }
  };

  const save = async () => {
    if (!draft || draft.readOnly || draft.scope === "plugin") return;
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
      if (!sel) setSel({ name: draft.name, description: "", scope: draft.scope, dir, enabled: true, source: "casylum", editable: true });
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
          <span className="tag">{draft.scope === "project" ? "This folder" : draft.scope === "plugin" ? `Plugin: ${sel?.source}` : "All chats"}</span>
          {draft.readOnly && <span className="muted small">Read only{draft.scope !== "plugin" && sel ? `, from .${sel.source}` : ""}</span>}
          <div className="spacer" />
          {sel && !draft.readOnly && (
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
          {!draft.readOnly && (
            <button className="btn primary sm" onClick={save}>
              Save
            </button>
          )}
        </div>
        <div className="skill-code">
          <CodeView key={(sel?.dir ?? "new") + draft.scope} path="SKILL.md" value={draft.content} onChange={(content) => setDraft((d) => (d && !d.readOnly ? { ...d, content } : d))} />
        </div>
      </div>
    );

  const groups: Array<[Skill["scope"], string]> = [
    ["project", "This chat's folder"],
    ["global", "All chats"],
    ["plugin", "From plugins"],
  ];

  return (
    <>
      <div className="pane-head">
        <p className="muted small">
          Skills are reusable instructions. The agent sees each skill's description and loads the full text when a task needs it; you can also run one by typing /name. Agent Skills folders from .claude, .agents, .codex and .gemini are picked up too. Import any .md file, or a .zip / .skill package, or drop the files here.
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
      {skills.length > 0 && (
        <div className={`skill-bulk ${chosen.length ? "on" : ""}`} role="toolbar" aria-label="Change several skills">
          <SelectBox label="Select all skills" on={chosen.length === skills.length} some={chosen.length > 0} onChange={(on) => pick(skills, on)} />
          <span className="skill-bulk-count">{chosen.length ? `${chosen.length} selected` : count(skills.length)}</span>
          <div className="spacer" />
          <button className="btn sm" disabled={busy || !(chosen.length ? chosen : skills).some((s) => !s.enabled)} onClick={() => setEnabled(chosen.length ? chosen : skills, true)}>
            <Power size={13} /> {chosen.length ? "Turn on" : "Turn all on"}
          </button>
          <button className="btn sm" disabled={busy || !(chosen.length ? chosen : skills).some((s) => s.enabled)} onClick={() => setEnabled(chosen.length ? chosen : skills, false)}>
            <PowerOff size={13} /> {chosen.length ? "Turn off" : "Turn all off"}
          </button>
          {chosen.length > 0 && (
            <>
              <ConfirmButton
                key={deletable.map((s) => s.dir).join("|")}
                className="btn sm danger"
                label={deletable.length ? `Delete ${count(deletable.length)} (removes their folders)` : "These come from a plugin or another app, so they can't be deleted here"}
                confirmLabel={`${count(deletable.length)}?`}
                disabled={busy || !deletable.length}
                onConfirm={deleteChosen}
              >
                <Trash2 size={13} /> Delete
              </ConfirmButton>
              <button className="icon-btn sm" aria-label="Clear selection" title="Clear selection" onClick={() => setPicked(new Set())}>
                <X size={14} />
              </button>
            </>
          )}
          {deletable.length < chosen.length && (
            <small className="skill-bulk-note">
              {deletable.length ? `${chosen.length - deletable.length} of these can only be turned on or off` : "These can only be turned on or off"}: they come from a plugin or another app.
            </small>
          )}
        </div>
      )}
      {groups.map(([scope, label]) => {
        const list = skills.filter((s) => s.scope === scope);
        if (scope === "project" && !project) return null;
        if (scope === "plugin" && !list.length) return null;
        return (
          <div key={scope} className="skill-group">
            <div className="menu-label">
              {list.length > 0 && (
                <SelectBox label={`Select all in ${label}`} on={list.every((s) => picked.has(s.dir))} some={list.some((s) => picked.has(s.dir))} onChange={(on) => pick(list, on)} />
              )}
              {scope === "project" ? <FolderGit2 size={12} /> : scope === "plugin" ? <Puzzle size={12} /> : <Globe size={12} />} {label}
            </div>
            {list.length === 0 && <div className="rail-empty">None yet</div>}
            {list.map((s) => (
              <div
                key={s.dir}
                className={`skill-row ${picked.has(s.dir) ? "picked" : ""}`}
                role="button"
                tabIndex={0}
                onClick={() => openSkill(s)}
                onKeyDown={(e) => e.target === e.currentTarget && (e.key === "Enter" || e.key === " ") && (e.preventDefault(), void openSkill(s))}
              >
                <SelectBox label={`Select ${s.name}`} on={picked.has(s.dir)} onChange={(on) => pick([s], on)} />
                <Sparkles size={13} />
                <div className="skill-meta">
                  <span>
                    {s.name}
                    {s.scope !== "plugin" && s.source !== "casylum" && <span className="tag">.{s.source}</span>}
                  </span>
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
