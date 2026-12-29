// Plugins that bundle skills, commands, agents, MCP servers and hooks:
// adding them (from a link, a folder or a marketplace) and managing them.

import { useEffect, useState, type ReactNode } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import { ArrowLeft, Bot, Check, ChevronRight, FileArchive, FolderOpen, LoaderCircle, Plug, Puzzle, RefreshCw, ScrollText, Search, SlidersHorizontal, Sparkles, SquareSlash, Store, Trash2, Webhook } from "lucide-react";
import { api, type Marketplace, type PluginContents, type PluginField, type PluginInfo, type PluginPreview } from "../lib/api";
import { useStore } from "../store";
import { ConfirmButton } from "./ConfirmButton";
import "./plugins.css";

/** Well-known marketplaces, one click to browse. */
const FEATURED: Array<[string, string, string]> = [
  ["anthropics/claude-plugins-official", "Claude plugins", "Anthropic's plugin directory for Claude Code"],
  ["anthropics/skills", "Anthropic skills", "Documents, design and example skills"],
  ["openai/plugins", "Codex plugins", "OpenAI's curated plugins"],
  ["obra/superpowers-marketplace", "Superpowers", "Planning, testing and debugging workflows"],
  ["anthropics/claude-code", "Claude Code examples", "Code review, git and feature-building plugins"],
];

const FORMATS: Record<string, string> = { claude: "Claude Code", codex: "Codex", cursor: "Cursor", gemini: "Gemini CLI", mcpb: "Desktop extension", "agent-plugin": "Agent plugin", skills: "Skills" };

const plural = (n: number, one: string) => `${n} ${one}${n === 1 ? "" : "s"}`;

/** "3 skills · 1 MCP server" */
function summary(c: PluginContents) {
  return [
    c.skills.length && plural(c.skills.length, "skill"),
    c.commands.length && plural(c.commands.length, "command"),
    c.agents.length && plural(c.agents.length, "agent"),
    c.servers.length && plural(c.servers.length, "MCP server"),
    c.hooks.length && plural(c.hooks.length, "hook"),
  ]
    .filter(Boolean)
    .join(" · ");
}

function Group({ icon, title, children }: { icon: ReactNode; title: string; children: ReactNode }) {
  return (
    <section className="bd-group">
      <h4>
        {icon} {title}
      </h4>
      <ul>{children}</ul>
    </section>
  );
}

/** Everything a plugin adds, listed so the user knows what they are agreeing to. */
export function Contents({ c }: { c: PluginContents }) {
  const named = (items: PluginContents["skills"], prefix = "") =>
    items.map((i) => (
      <li key={i.name}>
        <b>
          {prefix}
          {i.name}
        </b>
        <span className="muted">{i.description}</span>
      </li>
    ));
  return (
    <div className="bd-contents">
      {c.skills.length > 0 && (
        <Group icon={<Sparkles size={13} />} title={plural(c.skills.length, "skill")}>
          {named(c.skills)}
        </Group>
      )}
      {c.commands.length > 0 && (
        <Group icon={<SquareSlash size={13} />} title={plural(c.commands.length, "command")}>
          {named(c.commands, "/")}
        </Group>
      )}
      {c.agents.length > 0 && (
        <Group icon={<Bot size={13} />} title={plural(c.agents.length, "agent")}>
          {named(c.agents)}
        </Group>
      )}
      {c.servers.length > 0 && (
        <Group icon={<Plug size={13} />} title={plural(c.servers.length, "MCP server")}>
          {c.servers.map((s) => (
            <li key={s.name}>
              <b>{s.name}</b>
              <code>{s.target}</code>
            </li>
          ))}
        </Group>
      )}
      {c.hooks.length > 0 && (
        <Group icon={<Webhook size={13} />} title={`${plural(c.hooks.length, "hook")} that run on their own`}>
          {c.hooks.map((h, i) => (
            <li key={i}>
              <b>
                {h.event}
                {h.matcher && ` · ${h.matcher}`}
              </b>
              <code>{h.command}</code>
            </li>
          ))}
        </Group>
      )}
      {c.context.length > 0 && (
        <Group icon={<ScrollText size={13} />} title="Instructions added to every chat">
          {c.context.map((f) => (
            <li key={f}>
              <b>{f}</b>
            </li>
          ))}
        </Group>
      )}
      {c.unsupported.length > 0 && <p className="muted small">Casylum doesn't use this plugin's {c.unsupported.join(", ")}.</p>}
    </div>
  );
}

function ConfigFields({ fields, values, onChange }: { fields: PluginField[]; values: Record<string, string>; onChange: (v: Record<string, string>) => void }) {
  return (
    <div className="pl-fields">
      {fields.map((f) => (
        <label key={f.key} className="pl-field">
          <span className="pl-field-label">
            {f.title}
            {!f.required && <span className="muted"> · optional</span>}
          </span>
          <input
            className="text-input mono"
            type={f.sensitive ? "password" : "text"}
            spellCheck={false}
            value={values[f.key] ?? ""}
            placeholder={f.sensitive ? "" : f.default}
            onChange={(e) => onChange({ ...values, [f.key]: e.target.value })}
          />
          {f.description && <small className="muted">{f.description}</small>}
        </label>
      ))}
    </div>
  );
}

/** The last step before installing: what it contains, its settings, yes or no. */
function Confirm({ preview, onBack, onDone }: { preview: PluginPreview; onBack: () => void; onDone: () => void }) {
  const notify = useStore((s) => s.notify);
  const [values, setValues] = useState<Record<string, string>>(preview.config);
  const [busy, setBusy] = useState(false);
  const missing = preview.fields.some((f) => f.required && !f.default && !values[f.key]?.trim());
  const runs = preview.contents.hooks.length > 0 || preview.contents.servers.some((s) => !/^https?:/.test(s.target));
  const install = async () => {
    setBusy(true);
    try {
      await api.pluginInstall(preview.staging_id, values);
      await useStore.getState().refreshMcp();
      notify(`${preview.display_name} ${preview.replaces !== null ? "updated" : "installed"}`);
      onDone();
    } catch (e) {
      notify(String(e));
      setBusy(false);
    }
  };
  return (
    <div className="pl-detail bd-confirm">
      <button
        className="link-btn pl-back"
        onClick={() => {
          void api.pluginDiscard(preview.staging_id);
          onBack();
        }}
      >
        <ArrowLeft size={13} /> Back
      </button>
      <div className="pl-detail-head">
        <span className="pl-icon bd-icon" style={{ width: 48, height: 48 }}>
          <Puzzle size={22} />
        </span>
        <div className="pl-detail-title">
          <h2>{preview.display_name}</h2>
          <span className="muted small">
            {[FORMATS[preview.format], preview.version && `v${preview.version}`, preview.source.replace(/^market:/, "")].filter(Boolean).join(" · ")}
          </span>
        </div>
        <div className="spacer" />
        <button className="btn primary" disabled={busy || missing} onClick={() => void install()}>
          {busy ? <LoaderCircle size={13} className="spin" /> : null}
          {preview.replaces !== null ? "Update" : "Install"}
        </button>
      </div>
      {preview.description && <p className="pl-blurb">{preview.description}</p>}
      {runs && <div className="pl-box bd-warn">This plugin runs programs on your computer (listed below). Install it only if you trust where it comes from.</div>}
      {preview.fields.length > 0 && <ConfigFields fields={preview.fields} values={values} onChange={setValues} />}
      <Contents c={preview.contents} />
    </div>
  );
}

/** The catalog's "Plugins" tab: add from anywhere, or pick from a marketplace. */
export function BundleBrowser({ onInstalled }: { onInstalled: () => void }) {
  const notify = useStore((s) => s.notify);
  const [markets, setMarkets] = useState<Marketplace[]>([]);
  const [market, setMarket] = useState<string | null>(null);
  const [preview, setPreview] = useState<PluginPreview | null>(useStore.getState().pendingPlugin);
  const [source, setSource] = useState("");
  const [q, setQ] = useState("");
  // What is being fetched, to show a spinner on it.
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const load = () => api.marketplaceList().then(setMarkets).catch(() => {});
  useEffect(() => {
    useStore.setState({ pendingPlugin: null });
    void load();
  }, []);

  const run = async (key: string, fn: () => Promise<void>) => {
    if (busy) return;
    setBusy(key);
    setError(null);
    try {
      await fn();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(null);
    }
  };

  const inspect = (src: string) =>
    run(src, async () => {
      const got = await api.pluginInspect(src);
      if (got.kind === "plugin") setPreview(got.preview);
      else {
        await load();
        setMarket(got.catalog.name);
        setSource("");
        setQ("");
      }
    });

  const pickFile = async (directory: boolean) => {
    const picked = await open({
      directory,
      multiple: false,
      title: directory ? "Choose a plugin or skills folder" : "Choose a plugin package",
      filters: directory ? undefined : [{ name: "Plugin (.zip, .plugin, .mcpb, .dxt, .skill)", extensions: ["zip", "plugin", "mcpb", "dxt", "skill"] }],
    });
    if (typeof picked === "string") void inspect(picked);
  };

  if (preview)
    return (
      <Confirm
        preview={preview}
        onBack={() => setPreview(null)}
        onDone={() => {
          setPreview(null);
          void load();
          onInstalled();
        }}
      />
    );

  const current = markets.find((m) => m.name === market);
  const spinner = <LoaderCircle size={13} className="spin" />;

  if (current) {
    const t = q.trim().toLowerCase();
    const shown = current.entries.filter((e) => !t || `${e.name} ${e.category} ${e.description}`.toLowerCase().includes(t));
    return (
      <div className="pl-catalog">
        <div className="pl-toolbar">
          <button className="link-btn" onClick={() => setMarket(null)}>
            <ArrowLeft size={13} /> Marketplaces
          </button>
          <label className="pv-search">
            <Search size={14} />
            <input autoFocus value={q} placeholder={`Search ${current.entries.length} plugins in ${current.name}`} onChange={(e) => setQ(e.target.value)} />
          </label>
          <button
            className="icon-btn"
            title="Refresh this marketplace"
            onClick={() =>
              void run("refresh", async () => {
                await api.marketplaceRefresh(current.name);
                await load();
              })
            }
          >
            <RefreshCw size={14} className={busy === "refresh" ? "spin" : ""} />
          </button>
          <ConfirmButton
            className="icon-btn"
            label="Remove this marketplace"
            confirmLabel="Remove?"
            onConfirm={async () => {
              await api.marketplaceRemove(current.name).catch((e) => notify(String(e)));
              setMarket(null);
              await load();
            }}
          >
            <Trash2 size={14} />
          </ConfirmButton>
        </div>
        {error && <div className="form-error">{error}</div>}
        <div className="pl-grid">
          {shown.slice(0, 120).map((e) => (
            <button key={e.name} className="pl-card" disabled={!!busy} onClick={() => void run(e.name, async () => setPreview(await api.pluginInspectEntry(current.name, e.name)))}>
              <div className="pl-card-head">
                <div className="pl-card-name">
                  <b>{e.name}</b>
                  {e.category && <span className="muted small">{e.category}</span>}
                </div>
                {busy === e.name ? (
                  spinner
                ) : e.installed ? (
                  <span className="pl-installed">
                    <Check size={12} /> Installed
                  </span>
                ) : (
                  <span className="pl-get">Get</span>
                )}
              </div>
              <p className="muted small bd-clamp">{e.description}</p>
            </button>
          ))}
          {shown.length === 0 && <p className="muted small">No plugins match.</p>}
        </div>
        {shown.length > 120 && <p className="muted small pl-foot">Showing 120 of {shown.length}. Search to narrow them down.</p>}
      </div>
    );
  }

  const added = new Set(markets.map((m) => m.source));
  return (
    <div className="pl-catalog">
      <form
        className="pl-toolbar"
        onSubmit={(e) => {
          e.preventDefault();
          if (source.trim()) void inspect(source);
        }}
      >
        <label className="pv-search">
          <Puzzle size={14} />
          <input autoFocus value={source} spellCheck={false} placeholder="GitHub owner/repo, a link, or npm:package" onChange={(e) => setSource(e.target.value)} />
        </label>
        <button className="btn primary sm" disabled={!source.trim() || !!busy}>
          {busy === source && source ? spinner : null} Add
        </button>
        <button type="button" className="btn sm" onClick={() => void pickFile(true)}>
          <FolderOpen size={13} /> Folder
        </button>
        <button type="button" className="btn sm" onClick={() => void pickFile(false)}>
          <FileArchive size={13} /> File
        </button>
      </form>
      <p className="muted small bd-hint">Takes Claude Code, Codex, Cursor and Gemini CLI plugins, desktop extensions (.mcpb), plugin marketplaces and plain skill folders.</p>
      {error && <div className="form-error">{error}</div>}
      {markets.length > 0 && (
        <>
          <div className="menu-label">Your marketplaces</div>
          <div className="pl-grid">
            {markets.map((m) => (
              <button
                key={m.name}
                className="pl-card"
                onClick={() => {
                  setQ("");
                  setMarket(m.name);
                }}
              >
                <div className="pl-card-head">
                  <span className="pl-icon bd-icon" style={{ width: 36, height: 36 }}>
                    <Store size={18} />
                  </span>
                  <div className="pl-card-name">
                    <b>{m.name}</b>
                    <span className="muted small">{plural(m.entries.length, "plugin")}</span>
                  </div>
                  <ChevronRight size={14} />
                </div>
                <p className="muted small bd-clamp">{m.description || m.source}</p>
              </button>
            ))}
          </div>
        </>
      )}
      {FEATURED.some(([src]) => !added.has(src)) && (
        <>
          <div className="menu-label">Popular</div>
          <div className="pl-grid">
            {FEATURED.filter(([src]) => !added.has(src)).map(([src, name, blurb]) => (
              <button key={src} className="pl-card" disabled={!!busy} onClick={() => void inspect(src)}>
                <div className="pl-card-head">
                  <span className="pl-icon bd-icon" style={{ width: 36, height: 36 }}>
                    <Store size={18} />
                  </span>
                  <div className="pl-card-name">
                    <b>{name}</b>
                    <span className="muted small mono">{src}</span>
                  </div>
                  {busy === src ? spinner : <span className="pl-get">Browse</span>}
                </div>
                <p className="muted small bd-clamp">{blurb}</p>
              </button>
            ))}
          </div>
        </>
      )}
    </div>
  );
}

/** Installed plugins in Settings: switch, settings, update, remove. */
export function InstalledBundles({ onCount }: { onCount?: (n: number) => void }) {
  const notify = useStore((s) => s.notify);
  const [list, setList] = useState<PluginInfo[]>([]);
  const [open, setOpen] = useState<Record<string, "contents" | "config" | undefined>>({});
  const [values, setValues] = useState<Record<string, string>>({});
  const [updating, setUpdating] = useState<string | null>(null);
  const modal = useStore((s) => s.modal);

  const load = () =>
    api
      .pluginList()
      .then((l) => {
        setList(l);
        onCount?.(l.length);
      })
      .catch(() => {});
  useEffect(() => void load(), [modal]);

  const act = async (fn: () => Promise<unknown>) => {
    try {
      await fn();
    } catch (e) {
      notify(String(e));
    }
    await useStore.getState().refreshMcp();
    await load();
  };

  const update = async (p: PluginInfo) => {
    setUpdating(p.name);
    try {
      const got = await api.pluginInspectUpdate(p.name);
      if (got.kind === "plugin") {
        // The catalog window shows what changed before anything is replaced.
        useStore.setState({ pendingPlugin: got.preview, modal: "catalog" });
      }
    } catch (e) {
      notify(`Couldn't update ${p.display_name}: ${e}`);
    } finally {
      setUpdating(null);
    }
  };

  return (
    <>
      {list.map((p) => {
        const view = open[p.name];
        const needs = p.fields.find((f) => f.required && !f.default && !p.config[f.key]);
        const toggle = (v: "contents" | "config") => setOpen((o) => ({ ...o, [p.name]: view === v ? undefined : v }));
        return (
          <div key={p.name} className="mcp-card">
            <div className="mcp-head">
              <span className="pl-icon bd-icon" style={{ width: 30, height: 30 }}>
                <Puzzle size={15} />
              </span>
              <div className="mcp-meta">
                <div className="provider-name">
                  {p.display_name}
                  {p.version && <span className="mcp-kind">{p.version}</span>}
                  {needs && <span className="pv-chip warn">Needs {needs.title}</span>}
                </div>
                <div className="muted small pl-sub">{summary(p.contents) || p.description}</div>
              </div>
              <label className="switch" title={p.enabled ? "Turn off" : "Turn on"}>
                <input type="checkbox" aria-label={`${p.display_name} on`} checked={p.enabled} onChange={(e) => void act(() => api.pluginSetEnabled(p.name, e.target.checked))} />
                <span />
              </label>
            </div>
            <div className="mcp-actions">
              <button className="link-btn" onClick={() => toggle("contents")}>
                <ChevronRight size={12} className={`step-chev ${view === "contents" ? "open" : ""}`} /> Contents
              </button>
              {p.fields.length > 0 && (
                <button
                  className="link-btn"
                  onClick={() => {
                    setValues(p.config);
                    toggle("config");
                  }}
                >
                  <SlidersHorizontal size={12} /> Settings
                </button>
              )}
              <button className="link-btn" disabled={updating === p.name} onClick={() => void update(p)}>
                <RefreshCw size={12} className={updating === p.name ? "spin" : ""} /> Update
              </button>
              <div className="spacer" />
              <ConfirmButton label="Uninstall plugin" confirmLabel="Uninstall?" onConfirm={() => act(() => api.pluginRemove(p.name))}>
                <Trash2 size={13} />
              </ConfirmButton>
            </div>
            {view === "contents" && (
              <>
                {p.description && <p className="muted small bd-hint">{p.description}</p>}
                <Contents c={p.contents} />
              </>
            )}
            {view === "config" && (
              <>
                <ConfigFields fields={p.fields} values={values} onChange={setValues} />
                <div className="form-actions bd-save">
                  <div className="spacer" />
                  <button
                    className="btn primary sm"
                    onClick={() =>
                      void act(async () => {
                        await api.pluginSetConfig(p.name, values);
                        setOpen((o) => ({ ...o, [p.name]: undefined }));
                        notify("Settings saved");
                      })
                    }
                  >
                    Save
                  </button>
                </div>
              </>
            )}
          </div>
        );
      })}
    </>
  );
}
