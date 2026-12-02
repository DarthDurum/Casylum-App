import { useMemo, useState } from "react";
import { ArrowLeft, Check, ExternalLink, Eye, EyeOff, KeyRound, LayoutGrid, Puzzle, Search, Trash2 } from "lucide-react";
import { api } from "../lib/api";
import { useStore } from "../store";
import { Modal } from "./Modal";
import {
  PLUGINS,
  applyValues,
  buildServer,
  missingFields,
  readValues,
  serverNameFor,
  useInstalledPlugins,
  type FieldValues,
  type InstalledPlugin,
  type PluginCategory,
  type PluginPreset,
} from "../lib/plugins";
import "./plugins.css";

const CATEGORIES: Array<PluginCategory | "All"> = ["All", "Automation", "Email", "Chat", "Developer", "Docs", "Web"];

function PluginIcon({ p, size = 36 }: { p: PluginPreset; size?: number }) {
  const Icon = p.icon;
  return (
    <span className="pl-icon" style={{ "--tint": p.tint, width: size, height: size } as React.CSSProperties}>
      <Icon size={Math.round(size * 0.5)} />
    </span>
  );
}

function SecretInput({ value, onChange, placeholder, secret, autoFocus }: { value: string; onChange: (v: string) => void; placeholder?: string; secret?: boolean; autoFocus?: boolean }) {
  const [show, setShow] = useState(false);
  return (
    <div className="key-row">
      <input className="mono" type={secret && !show ? "password" : "text"} value={value} placeholder={placeholder} autoFocus={autoFocus} spellCheck={false} onChange={(e) => onChange(e.target.value)} />
      {secret && (
        <button type="button" className="icon-btn sm" title={show ? "Hide" : "Show"} onClick={() => setShow(!show)}>
          {show ? <EyeOff size={13} /> : <Eye size={13} />}
        </button>
      )}
    </div>
  );
}

function Fields({ p, values, onChange }: { p: PluginPreset; values: FieldValues; onChange: (v: FieldValues) => void }) {
  return (
    <>
      {p.fields.map((f, i) => (
        <label key={f.key} className="pl-field">
          <span className="pl-field-label">
            {f.label}
            {f.optional && <span className="muted"> · optional</span>}
            {f.help && (
              <a className="pl-help" href={f.help.url}>
                {f.help.label} <ExternalLink size={11} />
              </a>
            )}
          </span>
          <SecretInput value={values[f.key] ?? ""} secret={f.secret} placeholder={f.placeholder} autoFocus={i === 0} onChange={(v) => onChange({ ...values, [f.key]: v })} />
        </label>
      ))}
    </>
  );
}

/* ---------- the catalog: browse and install ---------- */

export function PluginCatalog() {
  const setModal = useStore((s) => s.setModal);
  const notify = useStore((s) => s.notify);
  const { installed, raw, reload } = useInstalledPlugins();
  const [q, setQ] = useState("");
  const [cat, setCat] = useState<PluginCategory | "All">("All");
  const [picked, setPicked] = useState<PluginPreset | null>(null);
  const [values, setValues] = useState<FieldValues>({});
  const [busy, setBusy] = useState(false);

  const isInstalled = (id: string) => installed.some((i) => i.preset.id === id);
  const shown = useMemo(() => {
    const t = q.trim().toLowerCase();
    return PLUGINS.filter((p) => (cat === "All" || p.category === cat) && (!t || `${p.name} ${p.category} ${p.blurb}`.toLowerCase().includes(t)));
  }, [q, cat]);

  const manage = () => useStore.getState().openSettings("plugins");

  const install = async (p: PluginPreset) => {
    setBusy(true);
    try {
      await api.mcpPutServer(serverNameFor(p, raw ?? {}), buildServer(p, values));
      notify(`${p.name} installed. Turn it on or off in Settings › Plugins.`);
      await useStore.getState().refreshMcp();
      await reload();
    } catch (e) {
      notify(String(e));
    } finally {
      setBusy(false);
    }
  };

  if (picked) {
    const p = picked;
    const done = isInstalled(p.id);
    const missing = missingFields(p, values);
    return (
      <Modal title="Plugin catalog" onClose={() => setModal(null)} wide>
        <div className="pl-detail">
          <button className="link-btn pl-back" onClick={() => setPicked(null)}>
            <ArrowLeft size={13} /> All plugins
          </button>
          <div className="pl-detail-head">
            <PluginIcon p={p} size={52} />
            <div className="pl-detail-title">
              <h2>{p.name}</h2>
              <span className="muted small">
                {p.category}&nbsp;·&nbsp;<span className="mono">{p.source}</span>
              </span>
            </div>
            <div className="spacer" />
            {done ? (
              <button className="btn sm" onClick={manage}>
                <Check size={13} /> Installed · Manage
              </button>
            ) : (
              <button className="btn primary" disabled={busy || missing.length > 0} onClick={() => void install(p)}>
                {busy ? "Installing…" : "Install"}
              </button>
            )}
          </div>
          <p className="pl-blurb">{p.blurb}</p>
          <ul className="pl-can">
            {p.can.map((c) => (
              <li key={c}>
                <Check size={13} /> {c}
              </li>
            ))}
          </ul>
          {p.setup && !done && (
            <div className="pl-box">
              <div className="pl-box-title">Before you install</div>
              <ol>
                {p.setup.map((s) => (
                  <li key={s}>{s}</li>
                ))}
              </ol>
            </div>
          )}
          {!done && p.fields.length > 0 && (
            <div className="pl-fields">
              <Fields p={p} values={values} onChange={setValues} />
              <p className="muted small">Saved on this computer in mcp.json, like every MCP server.</p>
            </div>
          )}
          {p.after && <p className="muted small pl-after">{p.after}</p>}
          {done && <p className="muted small">Change its keys or turn it on and off in Settings › Plugins.</p>}
          <a className="pl-help pl-docs" href={p.docs}>
            Documentation <ExternalLink size={11} />
          </a>
        </div>
      </Modal>
    );
  }

  return (
    <Modal title="Plugin catalog" onClose={() => setModal(null)} wide>
      <div className="pl-catalog">
        <div className="pl-toolbar">
          <label className="pv-search">
            <Search size={14} />
            <input autoFocus value={q} placeholder="Search plugins" onChange={(e) => setQ(e.target.value)} />
          </label>
          <button className="btn sm" onClick={manage}>
            <Puzzle size={13} /> Installed ({installed.length})
          </button>
        </div>
        <div className="pl-cats">
          {CATEGORIES.map((c) => (
            <button key={c} className={cat === c ? "on" : ""} onClick={() => setCat(c)}>
              {c}
            </button>
          ))}
        </div>
        <div className="pl-grid">
          {shown.map((p) => {
            const done = isInstalled(p.id);
            return (
              <button
                key={p.id}
                className="pl-card"
                onClick={() => {
                  setValues({});
                  setPicked(p);
                }}
              >
                <div className="pl-card-head">
                  <PluginIcon p={p} />
                  <div className="pl-card-name">
                    <b>{p.name}</b>
                    <span className="muted small">{p.category}</span>
                  </div>
                  {done ? (
                    <span className="pl-installed">
                      <Check size={12} /> Installed
                    </span>
                  ) : (
                    <span className="pl-get">Get</span>
                  )}
                </div>
                <p className="muted small">{p.blurb}</p>
              </button>
            );
          })}
          {shown.length === 0 && <p className="muted small">No plugins match.</p>}
        </div>
        <p className="muted small pl-foot">Plugins are MCP servers with the setup done for you. For anything not listed, add it yourself under Settings › MCP servers.</p>
      </div>
    </Modal>
  );
}

/* ---------- settings: installed plugins, on and off ---------- */

const STATE: Record<string, string> = { connected: "Connected", connecting: "Connecting…", error: "Failed", disabled: "Off" };

export function PluginsPane() {
  const notify = useStore((s) => s.notify);
  const { installed, loaded, reload } = useInstalledPlugins();
  const [editing, setEditing] = useState<string | null>(null);
  const [values, setValues] = useState<FieldValues>({});

  const refresh = async () => {
    await useStore.getState().refreshMcp();
    await reload();
  };

  const toggle = async (i: InstalledPlugin, on: boolean) => {
    try {
      await api.mcpSetEnabled(i.name, on);
    } catch (e) {
      notify(String(e));
    }
    await refresh();
  };

  const saveKeys = async (i: InstalledPlugin) => {
    try {
      // Keeps anything changed by hand, like autoApprove or disabled.
      await api.mcpPutServer(i.name, applyValues(i.preset, i.raw, values), i.name);
      notify(`${i.preset.name} updated`);
      setEditing(null);
      await refresh();
    } catch (e) {
      notify(String(e));
    }
  };

  return (
    <>
      <div className="pane-head">
        <p className="muted small">Plugins connect the agent to your apps, like email, Slack and GitHub. Turn them on and off here. Find new ones in the catalog.</p>
        <div className="pane-actions">
          <button className="btn sm" onClick={() => useStore.getState().setModal("catalog")}>
            <LayoutGrid size={13} /> Browse catalog
          </button>
        </div>
      </div>
      {loaded && installed.length === 0 && (
        <div className="mcp-empty">
          <Puzzle size={20} />
          <p>No plugins yet.</p>
          <small className="muted">Open the catalog to add Zapier, Gmail, Outlook, Slack, GitHub and more.</small>
        </div>
      )}
      {installed.map((i) => {
        const status = i.server?.status ?? "connecting";
        const isEditing = editing === i.name;
        const needs = missingFields(i.preset, readValues(i.preset, i.raw));
        return (
          <div key={i.name} className={`mcp-card ${status}`}>
            <div className="mcp-head">
              <PluginIcon p={i.preset} size={30} />
              <div className="mcp-meta">
                <div className="provider-name">
                  {i.preset.name}
                  {i.name !== i.preset.id && <span className="mcp-kind">{i.name}</span>}
                  {needs.length > 0 && <span className="pv-chip warn">Needs {needs[0].label}</span>}
                </div>
                <div className="muted small pl-sub">{i.preset.blurb}</div>
              </div>
              <span className={`mcp-state ${status}`}>{status === "connected" ? `${i.server!.tools.length} tool${i.server!.tools.length === 1 ? "" : "s"}` : STATE[status]}</span>
              <label className="switch" title={status === "disabled" ? "Turn on" : "Turn off"}>
                <input type="checkbox" checked={status !== "disabled"} onChange={(e) => void toggle(i, e.target.checked)} />
                <span />
              </label>
            </div>
            {i.server?.error && <pre className="mcp-error">{i.server.error}</pre>}
            {isEditing && (
              <div className="pl-fields">
                <Fields p={i.preset} values={values} onChange={setValues} />
                <div className="form-actions">
                  <div className="spacer" />
                  <button className="btn sm" onClick={() => setEditing(null)}>
                    Cancel
                  </button>
                  <button className="btn primary sm" disabled={missingFields(i.preset, values).length > 0} onClick={() => void saveKeys(i)}>
                    Save
                  </button>
                </div>
              </div>
            )}
            <div className="mcp-actions">
              {i.preset.fields.length > 0 && !isEditing && (
                <button
                  className="link-btn"
                  onClick={() => {
                    setValues(readValues(i.preset, i.raw));
                    setEditing(i.name);
                  }}
                >
                  <KeyRound size={12} /> Keys
                </button>
              )}
              <a className="link-btn" href={i.preset.docs}>
                <ExternalLink size={12} /> Docs
              </a>
              <div className="spacer" />
              <button
                className="icon-btn sm"
                title="Remove plugin"
                onClick={async () => {
                  await api.mcpRemoveServer(i.name);
                  notify(`Removed ${i.preset.name}`);
                  await refresh();
                }}
              >
                <Trash2 size={13} />
              </button>
            </div>
          </div>
        );
      })}
    </>
  );
}
