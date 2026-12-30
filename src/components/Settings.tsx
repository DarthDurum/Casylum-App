import { useRef, useState } from "react";
import { Check } from "lucide-react";
import { useStore } from "../store";
import { Modal } from "./Modal";
import { useUpdates } from "../lib/updates";
import { SkillsPane } from "./Skills";
import { McpPane } from "./Mcp";
import { PluginsPane } from "./Plugins";
import { ProvidersPane } from "./Providers";
import type { SettingsTab } from "../store";
import { THEMES, resolveMode } from "../lib/themes";

const TABS: Array<[SettingsTab, string]> = [
  ["providers", "Providers & keys"],
  ["plugins", "Plugins"],
  ["mcp", "MCP servers"],
  ["skills", "Skills"],
  ["tokens", "Token saving"],
  ["appearance", "Appearance"],
  ["general", "General"],
];

export function SettingsModal() {
  const setModal = useStore((s) => s.setModal);
  const settings = useStore((s) => s.settings)!;
  const update = useStore((s) => s.updateSettings);
  const tab = useStore((s) => s.settingsTab);
  const setTab = (t: SettingsTab) => useStore.setState({ settingsTab: t });
  // Skill and JSON editors fill the page instead of scrolling with it.
  const [flush, setFlush] = useState(false);
  // A skill with unsaved edits: closing Settings or changing tabs asks for the
  // same action again within 3 seconds, like the other two-step buttons.
  const unsaved = useRef(false);
  const warnedAt = useRef(0);
  const leave = (go: () => void) => {
    if (unsaved.current && Date.now() - warnedAt.current > 3000) {
      warnedAt.current = Date.now();
      useStore.getState().notify("This skill has unsaved changes. Save it, or do that again to discard them.");
      return;
    }
    unsaved.current = false;
    go();
  };

  return (
    <Modal title="Settings" onClose={() => leave(() => setModal(null))} wide>
      <div className="settings">
        <nav className="settings-nav">
          {TABS.map(([t, label]) => (
            <button
              key={t}
              className={tab === t ? "on" : ""}
              onClick={() =>
                t !== tab &&
                leave(() => {
                  setFlush(false);
                  setTab(t);
                })
              }
            >
              {label}
            </button>
          ))}
        </nav>
        <div className={`settings-main ${flush && (tab === "skills" || tab === "mcp") ? "flush" : ""}`}>
          {tab === "skills" && <SkillsPane onEditing={setFlush} onDirty={(d) => (unsaved.current = d)} />}
          {tab === "mcp" && <McpPane onEditing={setFlush} />}
          {tab === "plugins" && <PluginsPane />}
          {tab === "providers" && <ProvidersPane />}
          {tab === "appearance" && <AppearancePane />}
          {tab === "tokens" && <TokensPane />}
          {tab === "general" && (
            <div className="form">
              <label>
                <span>When the agent wants to change things</span>
                <div className="seg">
                  {(
                    [
                      ["ask", "Ask first"],
                      ["auto_edit", "Auto-edit"],
                      ["full_auto", "Full auto"],
                    ] as const
                  ).map(([v, l]) => (
                    <button key={v} className={settings.permission_mode === v ? "on" : ""} onClick={() => update({ permission_mode: v })}>
                      {l}
                    </button>
                  ))}
                </div>
              </label>
              <label>
                <span>Auto continue</span>
                <div className="seg">
                  {(
                    [
                      [true, "On"],
                      [false, "Off"],
                    ] as const
                  ).map(([v, l]) => (
                    <button key={l} className={settings.auto_continue === v ? "on" : ""} onClick={() => update({ auto_continue: v })}>
                      {l}
                    </button>
                  ))}
                </div>
                <small className="muted small field-note">
                  {settings.auto_continue
                    ? "When a reply reaches the model's output limit, Casylum has the model continue and marks the spot with a thin line. After 10 limits in a row it stops and waits for you."
                    : "When a reply reaches the model's output limit, it stops there until you send a message."}
                </small>
              </label>
              <UpdatesRow />
            </div>
          )}
        </div>
      </div>
    </Modal>
  );
}

function TokensPane() {
  const settings = useStore((s) => s.settings)!;
  const update = useStore((s) => s.updateSettings);
  const cache = settings.prompt_cache ?? true;
  const keep = settings.cache_keepalive_min ?? 15;
  const long = settings.long_context ?? "off";
  const at = settings.long_context_at ?? 150000;
  return (
    <div className="form">
      <small className="muted small field-note">
        These apply to Claude models through the Anthropic API. OpenAI and Gemini already cache repeated prompts on their own.
      </small>
      <label>
        <span>Cache the conversation</span>
        <div className="seg">
          {(
            [
              [true, "On"],
              [false, "Off"],
            ] as const
          ).map(([v, l]) => (
            <button key={l} className={cache === v ? "on" : ""} onClick={() => update({ prompt_cache: v })}>
              {l}
            </button>
          ))}
        </div>
        <small className="muted small field-note">
          Each turn rereads the earlier conversation from the cache instead of paying for it again. A cached token costs 2.5% of the normal input price
          on Fable 5.2 and 5% on Opus 5.5. The model sees exactly the same text, so answers don't change.
        </small>
      </label>
      <label>
        <span>Keep the cache warm after a reply</span>
        <div className="seg">
          {(
            [
              [0, "Off"],
              [15, "15 min"],
              [30, "30 min"],
              [60, "60 min"],
            ] as const
          ).map(([v, l]) => (
            <button key={l} className={keep === v ? "on" : ""} disabled={!cache} onClick={() => update({ cache_keepalive_min: v })}>
              {l}
            </button>
          ))}
        </div>
        <small className="muted small field-note">
          The cache forgets a chat after 5 idle minutes. While you think about your reply, Casylum refreshes it every 4½ minutes for this long. A refresh
          costs only a cache read (about $0.02 for a 100K-token chat on Fable 5.2); a cold start costs a full write (about $1).
        </small>
      </label>
      <label>
        <span>When a chat gets long</span>
        <div className="seg">
          {(
            [
              ["off", "Keep everything"],
              ["clear_tools", "Clear old tool output"],
              ["compact", "Summarize older turns"],
            ] as const
          ).map(([v, l]) => (
            <button key={v} className={long === v ? "on" : ""} onClick={() => update({ long_context: v })}>
              {l}
            </button>
          ))}
        </div>
        <small className="muted small field-note">
          {long === "clear_tools"
            ? "Old file reads and command output are replaced by a short note on the server; the model's own messages and your messages stay, and it can read a file again when it needs it. The last 4 tool results, the plan and skills are always kept. Your saved chat is not changed."
            : long === "compact"
              ? "Claude writes a summary of the older turns and continues from it. The biggest saving for very long chats, but details the summary leaves out are gone for the model. Your saved chat is not changed."
              : "The model always sees the whole chat. Best memory, highest cost in long chats."}
        </small>
      </label>
      {long !== "off" && (
        <label>
          <span>Start at</span>
          <div className="seg">
            {[50000, 100000, 150000, 200000].map((v) => (
              <button key={v} className={at === v ? "on" : ""} onClick={() => update({ long_context_at: v })}>
                {v / 1000}K tokens
              </button>
            ))}
          </div>
        </label>
      )}
    </div>
  );
}

function AppearancePane() {
  const settings = useStore((s) => s.settings)!;
  const update = useStore((s) => s.updateSettings);
  const mode = resolveMode(settings.theme);
  return (
    <div className="form">
      <label>
        <span>Mode</span>
        <div className="seg">
          {(
            [
              ["dark", "Dark"],
              ["light", "Light"],
              ["system", "Match system"],
            ] as const
          ).map(([v, l]) => (
            <button key={v} className={settings.theme === v ? "on" : ""} onClick={() => update({ theme: v })}>
              {l}
            </button>
          ))}
        </div>
        <small className="muted small field-note">The sun and moon button in the sidebar (Ctrl+Shift+L) switches between the light and dark version of your theme.</small>
      </label>
      <label>
        <span>Chat text size</span>
        <div className="seg">
          {(
            [
              ["small", "Small"],
              ["default", "Default"],
              ["large", "Large"],
              ["larger", "Larger"],
            ] as const
          ).map(([v, l]) => (
            <button key={v} className={(settings.chat_text ?? "default") === v ? "on" : ""} onClick={() => update({ chat_text: v })}>
              {l}
            </button>
          ))}
        </div>
        <div className="md text-sample">
          <p>
            Messages, the message box and the thought process use this size. Pick the one you can read for a long time without
            straining: <code className="inline">ılıİ 0O 1lI</code>
          </p>
        </div>
      </label>
      <div className="form-field">
        <span>Theme</span>
        <div className="theme-grid" role="radiogroup" aria-label="Theme">
          {THEMES.map((th) => (
            <button
              key={th.id}
              role="radio"
              aria-checked={settings.palette === th.id}
              className={`theme-card ${settings.palette === th.id || (!settings.palette && th.id === "casylum") ? "on" : ""}`}
              onClick={() => update({ palette: th.id })}
            >
              <span className="theme-preview">
                {(["dark", "light"] as const).map((m) => {
                  const k = th[m];
                  return (
                    <span key={m} className={`tp-half ${mode === m ? "cur" : ""}`} style={{ background: k.bg }}>
                      <i style={{ background: k.canvas, borderColor: k.line }} />
                      <span className="tp-lines">
                        <b style={{ background: k.text }} />
                        <b style={{ background: k.muted, width: "60%" }} />
                        <span className="tp-dots">
                          <em style={{ background: k.accent }} />
                          <em style={{ background: k["accent-2"] }} />
                          <em style={{ background: k.mint }} />
                          <em style={{ background: k.rose }} />
                        </span>
                      </span>
                    </span>
                  );
                })}
              </span>
              <span className="theme-name">
                {th.name}
                {settings.palette === th.id && <Check size={13} />}
              </span>
              <span className="theme-variants">{th.variants.join(" · ")}</span>
            </button>
          ))}
        </div>
      </div>
    </div>
  );
}

function UpdatesRow() {
  const { current, status, update, error, check, install } = useUpdates();
  const settings = useStore((s) => s.settings)!;
  const updateSettings = useStore((s) => s.updateSettings);
  const auto = settings.auto_update;
  const label =
    status === "checking"
      ? "Checking…"
      : status === "downloading"
        ? "Downloading the update…"
        : status === "installing"
          ? "Installing…"
          : status === "ready" && update
            ? `Version ${update.version} is downloaded. It installs when you close Casylum.`
            : update && status !== "none"
              ? `Version ${update.version} is available.`
              : status === "none"
                ? "You're on the latest version."
                : status === "error"
                  ? `Couldn't update: ${error}`
                  : "Updates come from GitHub Releases.";
  return (
    <>
      <label>
        <span>Automatic updates</span>
        <div className="seg">
          {(
            [
              [true, "On"],
              [false, "Off"],
            ] as const
          ).map(([v, l]) => (
            <button key={l} className={auto === v ? "on" : ""} onClick={() => updateSettings({ auto_update: v })}>
              {l}
            </button>
          ))}
        </div>
      </label>
      <div className="form-field">
        <span>Updates{current && <span className="muted"> · version {current}</span>}</span>
        <div className="update-row">
          <span className="muted small">{label}</span>
          {update && status !== "none" && status !== "checking" ? (
            <button className="btn primary sm" onClick={() => void install()} disabled={status === "downloading" || status === "installing"}>
              {status === "ready" ? "Restart now" : "Update and restart"}
            </button>
          ) : (
            <button className="btn sm" onClick={() => void check({ manual: true, auto })} disabled={status === "checking"}>
              Check for updates
            </button>
          )}
        </div>
      </div>
    </>
  );
}
