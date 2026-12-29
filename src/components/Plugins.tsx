import { useEffect, useMemo, useState } from "react";
import { ArrowLeft, Check, ExternalLink, Eye, EyeOff, KeyRound, LayoutGrid, LoaderCircle, LogIn, LogOut, Puzzle, ScrollText, Search, Trash2 } from "lucide-react";
import { api } from "../lib/api";
import { useStore } from "../store";
import { ConfirmButton } from "./ConfirmButton";
import { Modal } from "./Modal";
import { BundleBrowser, InstalledBundles } from "./Bundles";
import {
  PLUGINS,
  applyValues,
  buildServer,
  missingFields,
  readValues,
  serverNameFor,
  signInPlugin,
  useInstalledPlugins,
  usesToken,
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
  const [busy, setBusy] = useState<null | "install" | "signin">(null);
  const [useToken, setUseToken] = useState(false);
  const [tab, setTab] = useState<"plugins" | "apps">("plugins");
  // Whether this build has Casylum's Google sign-in (for Gmail).
  const [google, setGoogle] = useState(true);
  useEffect(() => {
    if (picked?.signIn?.kind === "google")
      api
        .googleStatus(picked.id)
        .then((g) => setGoogle(g.available))
        .catch(() => setGoogle(false));
  }, [picked]);

  const isInstalled = (id: string) => installed.some((i) => i.preset.id === id);
  const shown = useMemo(() => {
    const t = q.trim().toLowerCase();
    return PLUGINS.filter((p) => (cat === "All" || p.category === cat) && (!t || `${p.name} ${p.category} ${p.blurb}`.toLowerCase().includes(t)));
  }, [q, cat]);

  const manage = () => useStore.getState().openSettings("plugins");

  const install = async (p: PluginPreset) => {
    setBusy("install");
    const name = serverNameFor(p, raw ?? {});
    const signIn = !!p.signIn && !useToken;
    try {
      await api.mcpPutServer(name, buildServer(p, values, !signIn));
      await useStore.getState().refreshMcp();
      await reload();
      if (signIn) {
        // Straight on to the browser, so installing also connects it.
        setBusy("signin");
        await signInPlugin(p, name);
        notify(`${p.name} is installed and signed in. Turn it on or off in Settings › Plugins.`);
      } else notify(`${p.name} installed. Turn it on or off in Settings › Plugins.`);
    } catch (e) {
      notify(signIn ? `${p.name} is installed, but sign-in didn't finish: ${e}. Try again from Settings › Plugins.` : String(e));
    } finally {
      setBusy(null);
      await useStore.getState().refreshMcp();
    }
  };

  if (picked) {
    const p = picked;
    const done = isInstalled(p.id);
    const tokenMode = !p.signIn || useToken;
    const missing = tokenMode ? missingFields(p, values) : [];
    const blocked = p.signIn?.kind === "google" && !google;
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
              <button className="btn primary" disabled={!!busy || missing.length > 0 || blocked} onClick={() => void install(p)}>
                {busy === "signin" ? (
                  <>
                    <LoaderCircle size={13} className="spin" /> Waiting for sign-in…
                  </>
                ) : busy ? (
                  "Installing…"
                ) : tokenMode ? (
                  "Install"
                ) : (
                  <>
                    <LogIn size={13} /> Install and sign in
                  </>
                )}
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
          {!tokenMode && !done && (
            <div className="pl-box">
              <div className="pl-box-title">Signs in with your {p.name} account</div>
              <p className="muted small pl-box-text">
                {blocked
                  ? `${p.name} sign-in isn't in this version of Casylum yet. To send ${p.name} email now, install "Gmail (app password)" from the catalog instead.`
                  : busy === "signin"
                    ? "Finish signing in in your browser. This page updates when you're done."
                    : (p.signIn!.note ?? `Your browser opens ${p.name}. Sign in and allow Casylum.`)}
              </p>
              {p.fields.length > 0 && (
                <button className="link-btn" onClick={() => setUseToken(true)}>
                  <KeyRound size={12} /> Use a token instead
                </button>
              )}
            </div>
          )}
          {tokenMode && p.signIn && !done && (
            <button className="link-btn pl-back" onClick={() => setUseToken(false)}>
              <LogIn size={12} /> Sign in with {p.name} instead
            </button>
          )}
          {p.setup && tokenMode && !done && (
            <div className="pl-box">
              <div className="pl-box-title">Before you install</div>
              <ol>
                {p.setup.map((s) => (
                  <li key={s}>{s}</li>
                ))}
              </ol>
            </div>
          )}
          {!done && tokenMode && p.fields.length > 0 && (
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

  const tabs = (
    <div className="bd-tabs seg">
      <button className={tab === "plugins" ? "on" : ""} onClick={() => setTab("plugins")}>
        Plugins and skills
      </button>
      <button className={tab === "apps" ? "on" : ""} onClick={() => setTab("apps")}>
        App connections
      </button>
    </div>
  );

  if (tab === "plugins")
    return (
      <Modal title="Plugin catalog" onClose={() => setModal(null)} wide>
        <div className="bd-pane">
          {tabs}
          <BundleBrowser onInstalled={manage} />
        </div>
      </Modal>
    );

  return (
    <Modal title="Plugin catalog" onClose={() => setModal(null)} wide>
      <div className="bd-pane">
      {tabs}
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
                  setUseToken(false);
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
        <p className="muted small pl-foot">These are MCP servers with the setup done for you. For anything not listed, add it yourself under Settings › MCP servers.</p>
      </div>
      </div>
    </Modal>
  );
}

/* ---------- settings: installed plugins, on and off ---------- */

const STATE: Record<string, string> = { connected: "Connected", connecting: "Connecting…", error: "Failed", disabled: "Off" };

export function PluginsPane() {
  const notify = useStore((s) => s.notify);
  const { installed, loaded, reload } = useInstalledPlugins();
  const [bundles, setBundles] = useState<number | null>(null);
  const [editing, setEditing] = useState<string | null>(null);
  const [values, setValues] = useState<FieldValues>({});
  const [signing, setSigning] = useState<string | null>(null);
  const [logs, setLogs] = useState<Record<string, string[] | undefined>>({});
  const toggleLogs = async (name: string) => {
    if (logs[name]) return setLogs((l) => ({ ...l, [name]: undefined }));
    const got = await api.mcpLogs(name).catch(() => [] as string[]);
    setLogs((l) => ({ ...l, [name]: got }));
  };
  // Google plugins keep their sign-in in files Casylum writes; ask about those.
  const [googleIn, setGoogleIn] = useState<Record<string, boolean>>({});
  const googleKey = installed
    .filter((i) => i.preset.signIn?.kind === "google")
    .map((i) => i.preset.id)
    .join(",");
  useEffect(() => {
    for (const id of googleKey.split(",").filter(Boolean))
      void api
        .googleStatus(id)
        .then((g) => setGoogleIn((m) => ({ ...m, [id]: g.signed_in })))
        .catch(() => {});
  }, [googleKey, signing]);

  const signIn = async (i: InstalledPlugin) => {
    setSigning(i.name);
    try {
      await signInPlugin(i.preset, i.name);
      notify(`Signed in to ${i.preset.name}`);
    } catch (e) {
      notify(String(e));
    } finally {
      setSigning(null);
      await refresh();
    }
  };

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
        <p className="muted small">Plugins add skills, commands, agents and app connections such as email, Slack and GitHub. Turn them on and off here. Find new ones in the catalog.</p>
        <div className="pane-actions">
          <button className="btn sm" onClick={() => useStore.getState().setModal("catalog")}>
            <LayoutGrid size={13} /> Browse catalog
          </button>
        </div>
      </div>
      <InstalledBundles onCount={setBundles} />
      {loaded && installed.length === 0 && bundles === 0 && (
        <div className="mcp-empty">
          <Puzzle size={20} />
          <p>No plugins yet.</p>
          <small className="muted">Open the catalog to add a plugin from GitHub or a marketplace, or connect Gmail, Slack, GitHub and more.</small>
        </div>
      )}
      {installed.map((i) => {
        const status = i.server?.status ?? "connecting";
        const isEditing = editing === i.name;
        const token = usesToken(i.preset, i.raw);
        const needs = token ? missingFields(i.preset, readValues(i.preset, i.raw)) : [];
        const kind = i.preset.signIn?.kind ?? "mcp";
        // Signed in: known for remote and Google sign-in; a local login command can't be asked.
        const signedIn = token ? false : kind === "google" ? !!googleIn[i.preset.id] : kind === "command" ? status === "connected" : !!i.server?.signed_in;
        const notSignedIn = !token && kind !== "command" && !signedIn;
        const wantsSignIn = !token && status !== "disabled" && (i.server?.needs_auth || notSignedIn || (kind === "command" && status === "error"));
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
              {wantsSignIn && (
                <button className="btn primary sm" disabled={signing === i.name} onClick={() => void signIn(i)}>
                  {signing === i.name ? <LoaderCircle size={13} className="spin" /> : <LogIn size={13} />} {signing === i.name ? "Waiting…" : "Sign in"}
                </button>
              )}
              <span className={`mcp-state ${status}`}>{notSignedIn || i.server?.needs_auth ? "Not signed in" : status === "connected" ? `${i.server!.tools.length} tool${i.server!.tools.length === 1 ? "" : "s"}` : STATE[status]}</span>
              <label className="switch" title={status === "disabled" ? "Turn on" : "Turn off"}>
                <input type="checkbox" checked={status !== "disabled"} onChange={(e) => void toggle(i, e.target.checked)} />
                <span />
              </label>
            </div>
            {i.server?.error && !i.server.needs_auth && !notSignedIn && <pre className="mcp-error">{i.server.error}</pre>}
            {signing === i.name && <p className="muted small pl-wait">Finish signing in in your browser.</p>}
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
              {kind === "command" && !token && !wantsSignIn && (
                <button className="link-btn" disabled={signing === i.name} onClick={() => void signIn(i)}>
                  <LogIn size={12} /> Sign in again
                </button>
              )}
              {kind !== "command" && signedIn && (
                <button
                  className="link-btn"
                  onClick={async () => {
                    if (kind === "google") await api.googleSignOut(i.name, i.preset.id);
                    else await api.mcpSignOut(i.name);
                    notify(`Signed out of ${i.preset.name}`);
                    await refresh();
                  }}
                >
                  <LogOut size={12} /> Sign out
                </button>
              )}
              {token && i.preset.fields.length > 0 && !isEditing && (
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
              <button className="link-btn" onClick={() => void toggleLogs(i.name)}>
                <ScrollText size={12} /> Logs
              </button>
              <a className="link-btn" href={i.preset.docs}>
                <ExternalLink size={12} /> Docs
              </a>
              <div className="spacer" />
              <ConfirmButton
                label="Remove plugin"
                confirmLabel="Remove?"
                onConfirm={async () => {
                  try {
                    await api.mcpRemoveServer(i.name);
                    notify(`Removed ${i.preset.name}`);
                  } catch (e) {
                    notify(String(e));
                  }
                  await refresh();
                }}
              >
                <Trash2 size={13} />
              </ConfirmButton>
            </div>
            {logs[i.name] && <pre className="mcp-logs">{logs[i.name]!.join("\n") || "No output yet."}</pre>}
          </div>
        );
      })}
    </>
  );
}
