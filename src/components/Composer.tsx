import { useEffect, useRef, useState, type CSSProperties } from "react";
import { ArrowUp, Brain, Check, ChevronDown, Paperclip, RefreshCw, Shield, ShieldCheck, ShieldOff, Square } from "lucide-react";
import { open } from "@tauri-apps/plugin-dialog";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { api, type Attachment, type PermissionMode, type Provider, type SlashCommand } from "../lib/api";
import { AttachmentRow, readPastedImages, readPaths } from "./Attachments";
import { THINKING_LABELS, effectiveThinking, modelLabel, resolveTypedModel, thinkingLevels, type ModelInfo } from "../lib/models";
import { isConfigured, isModelEnabled } from "../lib/modelPrefs";
import { useChat, useStore } from "../store";

const MODES: Record<PermissionMode, { label: string; hint: string; icon: any }> = {
  ask: { label: "Ask first", hint: "Approve every edit and command", icon: Shield },
  auto_edit: { label: "Auto-edit", hint: "Edits apply, commands ask", icon: ShieldCheck },
  full_auto: { label: "Full auto", hint: "Never asks. With no folder, it can use your whole PC", icon: ShieldOff },
};

export function Composer() {
  const chat = useChat();
  const send = useStore((s) => s.send);
  const stop = useStore((s) => s.stop);
  const settings = useStore((s) => s.settings);
  const update = useStore((s) => s.updateSettings);
  const sessionId = useStore((s) => s.sessionId);
  const providerModels = useStore((s) => (s.settings ? s.models[s.settings.provider]?.models : undefined));
  const providerName = useStore((s) => s.providers.find((p) => p.id === s.settings?.provider)?.name);
  const notify = useStore((s) => s.notify);
  const [text, setText] = useState("");
  const [atts, setAtts] = useState<Attachment[]>([]);
  const [dropping, setDropping] = useState(false);
  const [menu, setMenu] = useState<null | "model" | "mode" | "thinking">(null);
  const ta = useRef<HTMLTextAreaElement>(null);
  const project = useStore((s) => s.project) ?? undefined;

  // "/" at the start opens the list of commands and skills.
  const typed = /^\/([^\s/]*)$/.exec(text)?.[1];
  const [commands, setCommands] = useState<SlashCommand[]>([]);
  const [pick, setPick] = useState(0);
  const [dismissed, setDismissed] = useState(false);
  const slashing = typed !== undefined && !dismissed;
  useEffect(() => {
    if (text === "") setDismissed(false);
    if (typed === undefined) return;
    let live = true;
    api
      .commandsList(project)
      .then((c) => live && setCommands(c))
      .catch(() => {});
    return () => {
      live = false;
    };
  }, [typed === undefined, project]);
  useEffect(() => setPick(0), [typed]);
  const matches = slashing ? rank(commands, typed!) : [];
  const choose = (c: SlashCommand) => {
    setText(`/${c.name} `);
    ta.current?.focus();
  };

  const add = (more: Attachment[]) => {
    if (more.length) setAtts((a) => [...a, ...more]);
    ta.current?.focus();
  };

  const pickFiles = async () => {
    const picked = await open({ multiple: true, directory: false, title: "Attach files" });
    const paths = Array.isArray(picked) ? picked : typeof picked === "string" ? [picked] : [];
    add(await readPaths(paths, notify));
  };

  // Files dragged onto the window arrive as paths from Tauri, not as DOM drops.
  useEffect(() => {
    let un: (() => void) | undefined;
    let gone = false;
    try {
      void getCurrentWebview()
        .onDragDropEvent((e) => {
          // Settings and other dialogs handle their own drops.
          if (useStore.getState().modal) return setDropping(false);
          const p = e.payload;
          if (p.type === "enter" || p.type === "over") setDropping(true);
          else if (p.type === "leave") setDropping(false);
          else if (p.type === "drop") {
            setDropping(false);
            void readPaths(p.paths, useStore.getState().notify).then(add);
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

  useEffect(() => {
    ta.current?.focus();
  }, [sessionId]);

  useEffect(() => {
    const el = ta.current;
    if (!el) return;
    el.style.height = "0px";
    el.style.height = Math.min(el.scrollHeight, 260) + "px";
  }, [text]);

  useEffect(() => {
    const close = () => setMenu(null);
    const key = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      setMenu(null);
      ta.current?.focus();
    };
    if (menu) {
      window.addEventListener("click", close);
      window.addEventListener("keydown", key);
    }
    return () => {
      window.removeEventListener("click", close);
      window.removeEventListener("keydown", key);
    };
  }, [menu]);

  const submit = () => {
    const t = text.trim();
    if (!t && !atts.length) return;
    if (chat.running) return notify("Casylum is still working on this chat. Send this when it finishes, or press Stop.");
    setText("");
    setAtts([]);
    void send(t, atts);
  };

  if (!settings) return null;
  const levels = thinkingLevels(settings.provider, settings.model);
  const thinking = levels ? effectiveThinking(settings.thinking ?? "high", levels) : "high";
  const mode = MODES[settings.permission_mode];
  const ModeIcon = mode.icon;

  return (
    <div className="composer-wrap">
      <div className={`composer ${chat.running ? "busy" : ""} ${dropping ? "dropping" : ""}`}>
        {dropping && <div className="drop-hint">Drop files to attach</div>}
        {matches.length > 0 && (
          <div className="menu up slash-menu" role="listbox" aria-label="Commands">
            {matches.map((c, i) => (
              <button
                key={c.name}
                id={`slash-${i}`}
                role="option"
                aria-selected={i === pick}
                className={`menu-item ${i === pick ? "picked" : ""}`}
                onMouseEnter={() => setPick(i)}
                onMouseDown={(e) => {
                  e.preventDefault();
                  choose(c);
                }}
              >
                <span className="mi-main">
                  <span>
                    /{c.name} {c.hint && <span className="muted">{c.hint}</span>}
                  </span>
                  <small>{c.description}</small>
                </span>
                <span className="tag">{c.kind === "command" ? c.source : c.kind}</span>
              </button>
            ))}
          </div>
        )}
        <AttachmentRow items={atts} onRemove={(i) => setAtts((a) => a.filter((_, j) => j !== i))} />
        <textarea
          ref={ta}
          value={text}
          placeholder={chat.running ? "Casylum is working… you can type your next message" : "Ask Casylum to build, fix or explain…"}
          onChange={(e) => setText(e.target.value)}
          onPaste={(e) => {
            const files = Array.from(e.clipboardData.files);
            if (!files.some((f) => f.type.startsWith("image/"))) return;
            e.preventDefault();
            void readPastedImages(files, notify).then(add);
          }}
          onKeyDown={(e) => {
            if (matches.length && !e.nativeEvent.isComposing) {
              const move = e.key === "ArrowDown" ? 1 : e.key === "ArrowUp" ? -1 : 0;
              if (move) {
                e.preventDefault();
                const next = (pick + move + matches.length) % matches.length;
                setPick(next);
                document.getElementById(`slash-${next}`)?.scrollIntoView({ block: "nearest" });
                return;
              }
              // Enter on a fully typed name sends it; otherwise it completes it.
              if (e.key === "Tab" || (e.key === "Enter" && !e.shiftKey && matches[pick]?.name !== typed)) {
                e.preventDefault();
                choose(matches[pick]);
                return;
              }
              if (e.key === "Escape") {
                e.preventDefault();
                setDismissed(true);
                return;
              }
            }
            if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
              e.preventDefault();
              submit();
            }
          }}
          rows={1}
        />
        <div className="composer-bar">
          <div className="pill-row">
            <button className="pill icon-pill" onClick={() => void pickFiles()} title="Attach files or images" aria-label="Attach files">
              <Paperclip size={14} />
            </button>
            <div className="menu-anchor" onClick={(e) => e.stopPropagation()}>
              <button className={`pill mode-${settings.permission_mode}`} onClick={() => setMenu(menu === "mode" ? null : "mode")}>
                <ModeIcon size={12} />
                {mode.label}
                <ChevronDown size={12} />
              </button>
              {menu === "mode" && (
                <div className="menu up">
                  {(Object.keys(MODES) as PermissionMode[]).map((m) => {
                    const I = MODES[m].icon;
                    return (
                      <button
                        key={m}
                        className="menu-item"
                        onClick={() => {
                          void update({ permission_mode: m });
                          setMenu(null);
                        }}
                      >
                        <I size={14} />
                        <span className="mi-main">
                          {MODES[m].label}
                          <small>{MODES[m].hint}</small>
                        </span>
                        {settings.permission_mode === m && <Check size={14} />}
                      </button>
                    );
                  })}
                </div>
              )}
            </div>
          </div>
          <div className="composer-end">
            {levels && (
              <div className="menu-anchor" onClick={(e) => e.stopPropagation()}>
                <button
                  className={`pill thinking-pill level-${thinking}`}
                  onClick={() => setMenu(menu === "thinking" ? null : "thinking")}
                  title={`Thinking: ${THINKING_LABELS[thinking].label}`}
                  aria-label={`Thinking: ${THINKING_LABELS[thinking].label}`}
                >
                  <Brain size={14} />
                  <span className="pill-label">{THINKING_LABELS[thinking].label}</span>
                </button>
                {menu === "thinking" && (
                  <div className="menu up end thinking-menu">
                    <div className="menu-label">Thinking</div>
                    {levels.map((l) => (
                      <button
                        key={l}
                        className="menu-item"
                        onClick={() => {
                          void update({ thinking: l });
                          setMenu(null);
                        }}
                      >
                        <span className={`thinking-bars level-${l}`} aria-hidden="true">
                          <i />
                          <i />
                          <i />
                          <i />
                        </span>
                        <span className="mi-main">
                          {THINKING_LABELS[l].label}
                          <small>{THINKING_LABELS[l].hint}</small>
                        </span>
                        {thinking === l && <Check size={14} />}
                      </button>
                    ))}
                  </div>
                )}
              </div>
            )}
            <div className="menu-anchor" onClick={(e) => e.stopPropagation()}>
              <button className="pill" onClick={() => setMenu(menu === "model" ? null : "model")} title={`Choose model (${providerName ?? settings.provider}: ${settings.model})`}>
                {modelLabel(settings.model, providerModels)}
                <ChevronDown size={12} />
              </button>
              {menu === "model" && <ModelMenu close={() => setMenu(null)} />}
            </div>
            {chat.running ? (
            <button className="send stop" onClick={() => stop()} title="Stop" aria-label="Stop">
              <Square size={13} fill="currentColor" />
            </button>
          ) : (
            <button className="send" onClick={submit} disabled={!text.trim() && !atts.length} title="Send (Enter)" aria-label="Send">
              <ArrowUp size={16} />
            </button>
          )}
          </div>
        </div>
      </div>
    </div>
  );
}

/** Names that start with what was typed come first, then ones containing it. */
function rank(commands: SlashCommand[], typed: string) {
  const t = typed.toLowerCase();
  const score = (c: SlashCommand) => {
    const n = c.name.toLowerCase();
    return n.startsWith(t) ? 0 : n.split(":").pop()!.startsWith(t) ? 1 : n.includes(t) ? 2 : 3;
  };
  return commands
    .map((c) => [score(c), c] as const)
    .filter(([s]) => s < 3)
    .sort((a, b) => a[0] - b[0])
    .map(([, c]) => c)
    .slice(0, 50);
}

function ModelMenu({ close }: { close: () => void }) {
  const providers = useStore((s) => s.providers);
  const models = useStore((s) => s.models);
  const loading = useStore((s) => s.modelsLoading);
  const loadModels = useStore((s) => s.loadModels);
  const settings = useStore((s) => s.settings)!;
  const update = useStore((s) => s.updateSettings);
  const openSettings = useStore((s) => s.openSettings);
  const [query, setQuery] = useState("");
  // Only providers that are set up, plus a local one in use whose server is off right now.
  const usable = providers.filter((p) => isConfigured(p, settings, models[p.id]) || (p.local && p.id === settings.provider));
  const q = query.trim().toLowerCase();
  // Providers picked in the dot rail; none picked shows them all.
  const [picked, setPicked] = useState<string[]>(() => {
    try {
      return JSON.parse(localStorage.getItem("casylum.modelFilter") ?? "[]");
    } catch {
      return [];
    }
  });
  const active = picked.filter((id) => usable.some((p) => p.id === id));
  const togglePick = (id: string) => {
    const next = active.includes(id) ? active.filter((x) => x !== id) : [...active, id];
    setPicked(next);
    try {
      localStorage.setItem("casylum.modelFilter", JSON.stringify(next));
    } catch {
      /* private mode */
    }
  };
  const visible = active.length ? usable.filter((p) => active.includes(p.id)) : usable;
  // Models switched off in Settings stay out of the picker.
  const enabledModels = (p: Provider): ModelInfo[] => (models[p.id]?.models ?? p.models.map((id) => ({ id }))).filter((m) => isModelEnabled(settings, p.id, m.id));

  useEffect(() => {
    // Ask local servers that didn't answer before again: one started since then should show up.
    for (const p of providers) {
      const list = models[p.id];
      if ((p.has_key || !p.needs_key) && !loading[p.id] && (!list || (p.local && list.source === "fallback"))) void loadModels(p.id);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const pick = (provider: string, model: string) => {
    void update({ provider, model });
    close();
  };

  return (
    <div className="menu up wide end model-menu">
      {usable.length > 1 && (
        <div className="prov-rail" aria-label="Filter by provider">
          <div className="prov-rail-inner">
            <button className={`prov-dot all ${active.length === 0 ? "on" : ""}`} title="All providers" onClick={() => setPicked([])}>
              <span className="dot" />
              <span className="prov-name">All providers</span>
            </button>
            {usable.map((p) => {
              const on = active.includes(p.id);
              const count = models[p.id] ? enabledModels(p).length : undefined;
              return (
                <button
                  key={p.id}
                  className={`prov-dot ${on ? "on" : ""}`}
                  style={{ "--dot": providerColor(p.id) } as CSSProperties}
                  title={p.name}
                  aria-pressed={on}
                  onClick={() => togglePick(p.id)}
                >
                  <span className="dot" />
                  <span className="prov-name">{p.name}</span>
                  {count !== undefined && <span className="prov-count">{count}</span>}
                </button>
              );
            })}
          </div>
        </div>
      )}
      <div className="model-list">
      <form
        className="menu-search"
        onSubmit={(e) => {
          e.preventDefault();
          if (!query.trim()) return;
          // Send the model to the provider that lists it, not whichever one is active.
          const lists = visible.map((p) => ({ provider: p.id, models: enabledModels(p) }));
          const r = resolveTypedModel(query, lists, settings.provider);
          pick(r.provider, r.model);
        }}
      >
        <input autoFocus placeholder="Search models, or type a model id…" value={query} onChange={(e) => setQuery(e.target.value)} />
      </form>
      {usable.length === 0 && <div className="menu-note">Add an API key to choose a model.</div>}
      {visible.map((p) => {
        const list = models[p.id];
        const all = enabledModels(p);
        // Searching a provider's name ("abacus") shows all of its models.
        const providerHit = !!q && (p.name.toLowerCase().includes(q) || p.id.includes(q));
        const shown = q && !providerHit ? all.filter((m) => m.id.toLowerCase().includes(q) || modelLabel(m.id, all).toLowerCase().includes(q)) : all;
        if (q && shown.length === 0) return null;
        // A local endpoint that isn't set up yet has nothing to offer.
        if (all.length === 0 && (list || !loading[p.id])) return null;
        return (
          <div key={p.id} className="menu-group">
            <div className="menu-label">
              <span className="dot" style={{ background: providerColor(p.id) }} />
              {p.name}
              <span className="spacer" />
              <button
                className="icon-btn xs"
                title={list?.error ? `Couldn't refresh: ${list.error}` : "Refresh model list"}
                onClick={() => void loadModels(p.id, true)}
              >
                <RefreshCw size={11} className={loading[p.id] ? "spin" : ""} />
              </button>
            </div>
            {list?.error && list.source !== "live" && (
              <div className="menu-hint warn" title={list.error}>
                {list.source === "cache" ? "Showing the last list we fetched." : "Couldn't load the model list. Showing defaults."}
                <span className="menu-error">{list.error}</span>
              </div>
            )}
            {!list && loading[p.id] && <div className="menu-hint">Loading models…</div>}
            {shown.map((m) => (
              <button key={m.id} className="menu-item" onClick={() => pick(p.id, m.id)} title={m.id}>
                <span className="mi-main">
                  {modelLabel(m.id, all)}
                  <small className="mono">{m.id}</small>
                </span>
                {settings.provider === p.id && settings.model === m.id && <Check size={14} />}
              </button>
            ))}
          </div>
        );
      })}
      <button
        className="menu-item subtle"
        onClick={() => {
          openSettings("providers");
          close();
        }}
      >
        Manage providers and keys…
      </button>
      </div>
    </div>
  );
}

/** A stable color per provider for the dot rail. */
export function providerColor(id: string): string {
  const fixed: Record<string, string> = {
    anthropic: "#d97757",
    openai: "#10a37f",
    gemini: "#4285f4",
    openrouter: "#8b5cf6",
    groq: "#f55036",
    abacus: "#22b8cf",
    mistral: "#fa520f",
    deepseek: "#4d6bfe",
    xai: "#9ca3af",
    ollama: "#e5e7eb",
  };
  if (fixed[id]) return fixed[id];
  let h = 0;
  for (const c of id) h = (h * 31 + c.charCodeAt(0)) % 360;
  return `hsl(${h} 65% 58%)`;
}
