import { useEffect, useMemo, useState, type CSSProperties } from "react";
import { ArrowDown, ArrowLeft, ArrowUp, Check, ChevronRight, ExternalLink, KeyRound, Link2, Lock, Pencil, Plus, RefreshCw, Search, Trash2, X } from "lucide-react";
import { api, type CustomProvider, type Provider, type Settings } from "../lib/api";
import { modelLabel, type ModelInfo } from "../lib/models";
import { customProviderId, forgetProvider, isModelEnabled, parseModelIds, setModelsEnabled } from "../lib/modelPrefs";
import { useStore } from "../store";
import { providerColor } from "./Composer";
import { ConfirmButton } from "./ConfirmButton";
import "./providers.css";

/** Settings > Providers & keys. */
export function ProvidersPane() {
  const providers = useStore((s) => s.providers);
  const settings = useStore((s) => s.settings)!;
  const models = useStore((s) => s.models);
  const [filter, setFilter] = useState("");
  // null: the list. "new" or a custom provider id: the add/edit form.
  const [editing, setEditing] = useState<null | string>(null);
  const [open, setOpen] = useState<string | null>(null);

  const f = filter.trim().toLowerCase();
  const matches = (p: Provider) => !f || p.name.toLowerCase().includes(f) || p.id.includes(f);
  // Configured: a key, a custom endpoint, the one in use, or a local server that answered.
  const connected = (p: Provider) =>
    p.has_key ||
    p.custom ||
    p.id === settings.provider ||
    (p.id === "custom" && !!settings.custom_base_url.trim()) ||
    (p.local && (models[p.id]?.source ?? "fallback") !== "fallback" && (models[p.id]?.models.length ?? 0) > 0);
  // The old single "Custom (OpenAI-compatible)" entry only shows while it is set up; new ones are added by name.
  const listed = providers.filter((p) => p.id !== "custom" || connected(p));
  const mine = listed.filter((p) => connected(p) && matches(p));
  const rest = listed.filter((p) => !connected(p) && matches(p));

  if (editing) {
    const existing = settings.custom_providers?.find((c) => c.id === editing);
    return <CustomProviderForm existing={existing} done={() => setEditing(null)} />;
  }

  return (
    <div className="pv">
      <div className="pv-intro">
        <p className="muted small">
          <Lock size={12} /> Keys are stored in your operating system's keychain and never leave this computer except to call the provider. Switch models off to hide them from the model picker.
        </p>
      </div>
      <div className="pv-toolbar">
        <label className="pv-search">
          <Search size={14} />
          <input placeholder={`Search ${listed.length} providers`} value={filter} onChange={(e) => setFilter(e.target.value)} />
          {filter && (
            <button className="icon-btn xs" title="Clear" onClick={() => setFilter("")}>
              <X size={12} />
            </button>
          )}
        </label>
        <button className="btn sm" onClick={() => setEditing("new")}>
          <Plus size={13} /> Custom provider
        </button>
      </div>

      {mine.length > 0 && (
        <section className="pv-section">
          <h4 className="pv-label">
            Connected <span className="pv-count">{mine.length}</span>
          </h4>
          {mine.map((p) => (
            <ConnectedCard key={p.id} p={p} onEdit={() => setEditing(p.id)} />
          ))}
        </section>
      )}

      {rest.length > 0 && (
        <section className="pv-section">
          <h4 className="pv-label">
            {mine.length ? "More providers" : "Providers"} <span className="pv-count">{rest.length}</span>
          </h4>
          <div className="pv-list">
            {rest.map((p) => (
              <AvailableRow key={p.id} p={p} open={open === p.id} toggle={() => setOpen(open === p.id ? null : p.id)} />
            ))}
          </div>
        </section>
      )}

      {mine.length === 0 && rest.length === 0 && (
        <div className="pv-empty">
          <p>No provider matches “{filter}”.</p>
          <small className="muted">Any API that speaks the OpenAI format can be added as a custom provider.</small>
          <button className="btn sm" onClick={() => setEditing("new")}>
            <Plus size={13} /> Add a custom provider
          </button>
        </div>
      )}
    </div>
  );
}

function Tags({ p }: { p: Provider }) {
  const settings = useStore((s) => s.settings)!;
  return (
    <>
      {settings.provider === p.id && <span className="tag">In use</span>}
      {p.custom && <span className="pv-chip">Custom</span>}
      {p.local && <span className="pv-chip">Local</span>}
      {p.tools === false && (
        <span className="pv-chip warn" title="This provider's API can't call tools, so it can chat but not edit files or run commands.">
          Chat only
        </span>
      )}
    </>
  );
}

function Dot({ id }: { id: string }) {
  return <span className="pv-dot" style={{ "--dot": providerColor(id) } as CSSProperties} />;
}

function ConnectedCard({ p, onEdit }: { p: Provider; onEdit: () => void }) {
  const settings = useStore((s) => s.settings)!;
  const list = useStore((s) => s.models[p.id]);
  const update = useStore((s) => s.updateSettings);
  const refresh = useStore((s) => s.refreshProviders);
  const notify = useStore((s) => s.notify);
  const [panel, setPanel] = useState<null | "models" | "key">(null);
  const all: ModelInfo[] = list?.models ?? p.models.map((id) => ({ id }));
  const enabled = all.filter((m) => isModelEnabled(settings, p.id, m.id)).length;
  const keyCount = p.key_hints?.length ?? (p.has_key ? 1 : 0);

  const status = p.custom ? (
    <span className="mono pv-url" title={p.base_url}>
      {p.base_url.replace(/^https?:\/\//, "")}
    </span>
  ) : p.has_key ? (
    <>
      <Check size={12} className="ok" /> {keyCount > 1 ? `${keyCount} keys saved, ${keyCount - 1} as fallback` : "Key saved"} <span className="mono">{p.key_hint}</span>
    </>
  ) : p.local ? (
    <>
      <Check size={12} className="ok" /> Running on this computer
    </>
  ) : p.needs_key ? (
    "No key yet"
  ) : (
    "No key needed"
  );

  const remove = async () => {
    try {
      if (p.custom) {
        const custom_providers = (settings.custom_providers ?? []).filter((c) => c.id !== p.id);
        const disabled_models = forgetProvider(settings.disabled_models, p.id);
        const patch: Parameters<typeof update>[0] = { custom_providers, disabled_models };
        if (settings.provider === p.id) Object.assign(patch, fallbackChoice(p.id));
        await update(patch);
        await api.deleteApiKey(p.id).catch(() => {});
        notify(`Removed ${p.name}`);
      } else {
        await api.deleteApiKey(p.id);
        void useStore.getState().loadModels(p.id, true);
      }
      await refresh();
      // With its key gone the provider in use can't answer: switch to one that can.
      if (!p.custom && p.needs_key && useStore.getState().settings?.provider === p.id) {
        const next = fallbackChoice(p.id);
        if ("provider" in next) await update(next);
      }
    } catch (e) {
      notify(String(e));
    }
  };

  return (
    <div className={`pv-card ${panel ? "open" : ""}`}>
      <div className="pv-head">
        <Dot id={p.id} />
        <div className="pv-meta">
          <div className="pv-name">
            {p.name}
            <Tags p={p} />
          </div>
          <div className="pv-status muted small">{status}</div>
        </div>
        <div className="pv-actions">
          {p.key_url && (
            <a className="icon-btn sm" href={p.key_url} target="_blank" rel="noreferrer" title={p.needs_key ? "Get a key" : "Docs"}>
              <ExternalLink size={13} />
            </a>
          )}
          {p.custom && (
            <button className="icon-btn sm" title="Edit" onClick={onEdit}>
              <Pencil size={13} />
            </button>
          )}
          {(p.has_key || p.custom) && (
            <ConfirmButton label={p.custom ? "Remove provider" : keyCount > 1 ? "Remove all keys" : "Remove key"} confirmLabel="Remove?" onConfirm={() => void remove()}>
              <Trash2 size={13} />
            </ConfirmButton>
          )}
        </div>
      </div>
      <div className="pv-tabs">
        <button className={panel === "models" ? "on" : ""} aria-expanded={panel === "models"} onClick={() => setPanel(panel === "models" ? null : "models")}>
          <ChevronRight size={12} className={`step-chev ${panel === "models" ? "open" : ""}`} />
          Models
          <span className="pv-count">{all.length ? `${enabled} of ${all.length} on` : "none yet"}</span>
        </button>
        <button className={panel === "key" ? "on" : ""} aria-expanded={panel === "key"} onClick={() => setPanel(panel === "key" ? null : "key")}>
          <ChevronRight size={12} className={`step-chev ${panel === "key" ? "open" : ""}`} />
          {p.url_setting ? "Connection" : "API keys"}
          {keyCount > 0 && <span className="pv-count">{keyCount}</span>}
        </button>
      </div>
      {panel === "models" && <ModelSwitches p={p} />}
      {panel === "key" && (
        <div className="pv-body">
          {p.url_setting || !p.has_key ? <ConnectionForm p={p} onSaved={() => setPanel(null)} /> : null}
          {p.has_key && <KeyList p={p} />}
        </div>
      )}
    </div>
  );
}

/** Another provider to switch to when the one in use goes away. */
function fallbackChoice(removed: string): { provider: string; model: string } | {} {
  const st = useStore.getState();
  const next = st.providers.find((x) => x.id !== removed && (x.has_key || x.local));
  if (!next) return {};
  const model = st.models[next.id]?.models[0]?.id ?? next.models[0];
  return model ? { provider: next.id, model } : {};
}

function ModelSwitches({ p }: { p: Provider }) {
  const settings = useStore((s) => s.settings)!;
  const list = useStore((s) => s.models[p.id]);
  const loading = useStore((s) => !!s.modelsLoading[p.id]);
  const loadModels = useStore((s) => s.loadModels);
  const update = useStore((s) => s.updateSettings);
  const [q, setQ] = useState("");
  useEffect(() => {
    if (!list) void loadModels(p.id);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [p.id]);
  const all: ModelInfo[] = useMemo(() => list?.models ?? p.models.map((id) => ({ id })), [list, p.models]);
  const query = q.trim().toLowerCase();
  const shown = query ? all.filter((m) => m.id.toLowerCase().includes(query) || modelLabel(m.id, all).toLowerCase().includes(query)) : all;
  const setOn = (ids: string[], on: boolean) => void update({ disabled_models: setModelsEnabled(settings.disabled_models, p.id, ids, on) });
  const allOn = shown.every((m) => isModelEnabled(settings, p.id, m.id));

  return (
    <div className="pv-body">
      <div className="pv-models-bar">
        {all.length > 8 && (
          <label className="pv-search sm">
            <Search size={12} />
            <input placeholder={`Filter ${all.length} models`} value={q} onChange={(e) => setQ(e.target.value)} />
          </label>
        )}
        <span className="spacer" />
        {shown.length > 1 && (
          <button className="link-btn" onClick={() => setOn(shown.map((m) => m.id), !allOn)}>
            {allOn ? (query ? "Turn these off" : "Turn all off") : query ? "Turn these on" : "Turn all on"}
          </button>
        )}
        <button className="icon-btn sm" title={list?.error ? `Couldn't refresh: ${list.error}` : "Refresh model list"} onClick={() => void loadModels(p.id, true)}>
          <RefreshCw size={12} className={loading ? "spin" : ""} />
        </button>
      </div>
      {list?.error && list.source !== "live" && (
        <div className="pv-note warn" title={list.error}>
          {list.source === "cache" ? "Showing the last list we fetched." : "Couldn't load the model list, showing defaults."} <span className="mono">{list.error}</span>
        </div>
      )}
      {!list && loading && <div className="pv-note">Loading models…</div>}
      {list && all.length === 0 && (
        <div className="pv-note">{p.custom ? "This endpoint lists no models. Edit the provider to type model ids in." : "No models found."}</div>
      )}
      {shown.length > 0 && (
        <ul className="pv-models">
          {shown.map((m) => {
            const on = isModelEnabled(settings, p.id, m.id);
            const current = settings.provider === p.id && settings.model === m.id;
            return (
              <li key={m.id} className={on ? "" : "off"}>
                <label>
                  <span className="pv-model">
                    <span className="pv-model-name">
                      {modelLabel(m.id, all)}
                      {current && <span className="tag">Selected</span>}
                    </span>
                    <small className="mono">{m.id}</small>
                  </span>
                  <span className="switch">
                    <input type="checkbox" checked={on} onChange={(e) => setOn([m.id], e.target.checked)} aria-label={`Show ${m.id} in the model picker`} />
                    <span />
                  </span>
                </label>
              </li>
            );
          })}
        </ul>
      )}
      {query && shown.length === 0 && <div className="pv-note">No model matches “{q}”.</div>}
    </div>
  );
}

function AvailableRow({ p, open, toggle }: { p: Provider; open: boolean; toggle: () => void }) {
  return (
    <div className={`pv-row ${open ? "open" : ""}`}>
      <button className="pv-row-head" onClick={toggle} aria-expanded={open}>
        <Dot id={p.id} />
        <span className="pv-name">
          {p.name}
          <Tags p={p} />
        </span>
        <span className="spacer" />
        <span className="pv-row-hint muted small">{p.local ? "Not running" : p.needs_key ? "Add key" : "Set up"}</span>
        <ChevronRight size={14} className={`step-chev ${open ? "open" : ""}`} />
      </button>
      {open && (
        <div className="pv-body">
          <ConnectionForm p={p} autoFocus />
          {p.key_url && (
            <a className="link-btn pv-key-link" href={p.key_url} target="_blank" rel="noreferrer">
              {p.needs_key ? `Get a ${p.name} key` : `${p.name} docs`} <ExternalLink size={12} />
            </a>
          )}
        </div>
      )}
    </div>
  );
}

/** The address the user set for a provider whose address can change. */
function savedBaseUrl(settings: Settings, p: Provider): string {
  if (p.url_setting === "provider_urls") return settings.provider_urls?.[p.id] ?? "";
  return p.url_setting ? settings[p.url_setting] : "";
}

/** Key and, for local servers, account-specific endpoints and the old custom entry, base URL. */
function ConnectionForm({ p, autoFocus, onSaved }: { p: Provider; autoFocus?: boolean; onSaved?: () => void }) {
  const refresh = useStore((s) => s.refreshProviders);
  const settings = useStore((s) => s.settings)!;
  const update = useStore((s) => s.updateSettings);
  const notify = useStore((s) => s.notify);
  const urlField = p.url_setting;
  const savedUrl = savedBaseUrl(settings, p);
  const [key, setKey] = useState("");
  const [url, setUrl] = useState(savedUrl);
  const [busy, setBusy] = useState(false);
  const dirty = !!key.trim() || (!!urlField && url.trim() !== savedUrl);

  const save = async () => {
    if (!dirty && !urlField) return;
    setBusy(true);
    try {
      if (key.trim()) await api.setApiKey(p.id, key.trim());
      // A failed save already showed why; stop before saying it was saved.
      if (urlField === "provider_urls" && !(await update({ provider_urls: { ...settings.provider_urls, [p.id]: url.trim() } }))) return;
      if (urlField && urlField !== "provider_urls" && !(await update({ [urlField]: url.trim() }))) return;
      setKey("");
      await refresh();
      const list = await useStore.getState().loadModels(p.id, true);
      await selectIfNothingWorks(p, list?.models);
      if (p.local && list?.source === "fallback") notify(`Couldn't reach ${p.name}${list.error ? `: ${list.error}` : ""}`);
      else notify(`${p.name} saved`);
      onSaved?.();
    } catch (e) {
      notify(String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="pv-form">
      {urlField && (
        <div className="pv-field">
          <Link2 size={14} />
          <input
            className="mono"
            autoFocus={autoFocus && !p.needs_key}
            placeholder={`Base URL, e.g. ${p.base_url || "https://api.example.com/v1"}`}
            value={url}
            onChange={(e) => setUrl(e.target.value)}
            onKeyDown={(e) => e.key === "Enter" && void save()}
          />
        </div>
      )}
      <div className="pv-field">
        <KeyRound size={14} />
        <input
          type="password"
          autoFocus={autoFocus && p.needs_key}
          placeholder={p.has_key ? "Paste a new key to replace the primary one" : p.needs_key ? "Paste API key" : "API key (optional)"}
          value={key}
          onChange={(e) => setKey(e.target.value)}
          onKeyDown={(e) => e.key === "Enter" && void save()}
        />
        <button className="btn primary sm" onClick={() => void save()} disabled={busy || (!dirty && !urlField)}>
          {busy ? "Checking…" : p.local && !key.trim() ? "Connect" : "Save"}
        </button>
      </div>
    </div>
  );
}

/**
 * Every saved key for a provider, in the order they are tried. Keys after the
 * first are fallbacks: when a request fails because a key is out of quota,
 * rate limited or rejected, the next one is used automatically.
 */
function KeyList({ p }: { p: Provider }) {
  const refresh = useStore((s) => s.refreshProviders);
  const notify = useStore((s) => s.notify);
  const [key, setKey] = useState("");
  const [busy, setBusy] = useState(false);
  const hints = p.key_hints ?? (p.key_hint ? [p.key_hint] : []);

  const run = async (f: () => Promise<void>, done?: string) => {
    setBusy(true);
    try {
      await f();
      await refresh();
      void useStore.getState().loadModels(p.id, true);
      if (done) notify(done);
    } catch (e) {
      notify(String(e));
    } finally {
      setBusy(false);
    }
  };
  const add = () =>
    key.trim() &&
    void run(async () => {
      await api.addApiKey(p.id, key.trim());
      setKey("");
    }, `Added a fallback key for ${p.name}`);

  return (
    <div className="pv-keys">
      <ol className="pv-key-list">
        {hints.map((h, i) => (
          <li key={`${i}-${h}`}>
            <span className="pv-key-n">{i + 1}</span>
            <span className="mono pv-key-hint">{h}</span>
            <span className={`pv-chip ${i === 0 ? "" : "soft"}`}>{i === 0 ? "Primary" : "Fallback"}</span>
            <span className="spacer" />
            {hints.length > 1 && (
              <>
                <button className="icon-btn xs" title="Try this key earlier" disabled={busy || i === 0} onClick={() => void run(() => api.moveApiKey(p.id, i, i - 1))}>
                  <ArrowUp size={12} />
                </button>
                <button className="icon-btn xs" title="Try this key later" disabled={busy || i === hints.length - 1} onClick={() => void run(() => api.moveApiKey(p.id, i, i + 1))}>
                  <ArrowDown size={12} />
                </button>
              </>
            )}
            <ConfirmButton className="icon-btn xs" label="Remove this key" confirmLabel="Remove?" disabled={busy} onConfirm={() => void run(() => api.deleteApiKey(p.id, i), `Removed key ${i + 1}`)}>
              <Trash2 size={12} />
            </ConfirmButton>
          </li>
        ))}
      </ol>
      <div className="pv-field">
        <KeyRound size={14} />
        <input type="password" placeholder="Paste another key to use as a fallback" value={key} onChange={(e) => setKey(e.target.value)} onKeyDown={(e) => e.key === "Enter" && add()} />
        <button className="btn sm" onClick={add} disabled={busy || !key.trim()}>
          <Plus size={13} /> Add key
        </button>
      </div>
      <p className="muted small pv-key-note">
        Keys are tried from the top. If one runs out of quota, hits a rate limit or is rejected, Casylum switches to the next one and tells you.
      </p>
    </div>
  );
}

/** After the first provider is set up, make it the one in use. */
async function selectIfNothingWorks(p: Provider, models: ModelInfo[] | undefined) {
  const st = useStore.getState();
  const cur = st.providers.find((x) => x.id === st.settings?.provider);
  if (cur && (cur.has_key || !cur.needs_key)) return;
  const model = models?.find((m) => isModelEnabled(st.settings, p.id, m.id))?.id ?? p.models[0];
  if (model) await st.updateSettings({ provider: p.id, model });
}

function CustomProviderForm({ existing, done }: { existing?: CustomProvider; done: () => void }) {
  const settings = useStore((s) => s.settings)!;
  const providers = useStore((s) => s.providers);
  const update = useStore((s) => s.updateSettings);
  const refresh = useStore((s) => s.refreshProviders);
  const notify = useStore((s) => s.notify);
  const hasKey = !!existing && !!providers.find((p) => p.id === existing.id)?.has_key;
  const [name, setName] = useState(existing?.name ?? "");
  const [url, setUrl] = useState(existing?.base_url ?? "");
  const [key, setKey] = useState("");
  const [modelText, setModelText] = useState((existing?.models ?? []).join(", "));
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const urlOk = /^https?:\/\/\S+$/.test(url.trim());
  const valid = !!name.trim() && urlOk;

  const save = async () => {
    if (!valid) return;
    setBusy(true);
    setError(null);
    try {
      const list = settings.custom_providers ?? [];
      const entry: CustomProvider = {
        id: existing?.id ?? customProviderId(name, list),
        name: name.trim(),
        base_url: url.trim().replace(/\/+$/, ""),
        models: parseModelIds(modelText),
      };
      const custom_providers = existing ? list.map((c) => (c.id === entry.id ? entry : c)) : [...list, entry];
      if (!(await update({ custom_providers }))) throw new Error("Couldn't save this provider. Try again.");
      if (key.trim()) await api.setApiKey(entry.id, key.trim());
      await refresh();
      const models = await useStore.getState().loadModels(entry.id, true);
      const p = useStore.getState().providers.find((x) => x.id === entry.id);
      if (p) await selectIfNothingWorks(p, models?.models);
      if (models?.error && models.models.length === 0) {
        notify(`${entry.name} saved, but its model list didn't load. Add model ids by hand if it has no /models endpoint.`);
      } else {
        notify(existing ? `${entry.name} saved` : `Added ${entry.name}`);
      }
      done();
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="form pv-custom">
      <div className="form-title">
        <button className="icon-btn" title="Back" onClick={done}>
          <ArrowLeft size={15} />
        </button>
        <span className="skill-title">{existing ? `Edit ${existing.name}` : "Add a custom provider"}</span>
      </div>
      <p className="muted small pv-custom-note">
        Works with any API that speaks the OpenAI Chat Completions format: a company gateway, LiteLLM, vLLM, a proxy, or a provider that isn't listed. Give it a name so you can tell it apart in the model picker.
      </p>
      <label>
        <span>Name</span>
        <input className="text-input" autoFocus={!existing} value={name} placeholder="e.g. Work gateway" maxLength={40} onChange={(e) => setName(e.target.value)} />
      </label>
      <label>
        <span>Base URL</span>
        <input className="text-input mono" value={url} placeholder="https://api.example.com/v1" onChange={(e) => setUrl(e.target.value)} />
        {url.trim() && !urlOk && <small className="pv-field-error">Start with http:// or https://</small>}
        <small className="muted pv-field-note">The address before /chat/completions. Casylum reads the model list from /models.</small>
      </label>
      <label>
        <span>
          API key <span className="muted">· optional</span>
        </span>
        <input
          className="text-input mono"
          type="password"
          value={key}
          placeholder={hasKey ? "Leave empty to keep the saved keys" : "Sent as a Bearer token"}
          onChange={(e) => setKey(e.target.value)}
        />
      </label>
      <label>
        <span>
          Model ids <span className="muted">· optional, separated by commas</span>
        </span>
        <input className="text-input mono" value={modelText} placeholder="Only needed if the endpoint has no /models list" onChange={(e) => setModelText(e.target.value)} />
      </label>
      {error && <div className="form-error">{error}</div>}
      <div className="form-actions">
        <div className="spacer" />
        <button className="btn" onClick={done}>
          Cancel
        </button>
        <button className="btn primary" onClick={() => void save()} disabled={!valid || busy}>
          {busy ? "Saving…" : existing ? "Save" : "Add provider"}
        </button>
      </div>
    </div>
  );
}
