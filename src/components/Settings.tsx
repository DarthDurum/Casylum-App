import { useState } from "react";
import { useStore } from "../store";
import { Modal } from "./Modal";
import { useUpdates } from "../lib/updates";
import { SkillsPane } from "./Skills";
import { McpPane } from "./Mcp";
import { ProvidersPane } from "./Providers";
import type { SettingsTab } from "../store";

const TABS: Array<[SettingsTab, string]> = [
  ["providers", "Providers & keys"],
  ["mcp", "MCP servers"],
  ["skills", "Skills"],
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

  return (
    <Modal title="Settings" onClose={() => setModal(null)} wide>
      <div className="settings">
        <nav className="settings-nav">
          {TABS.map(([t, label]) => (
            <button
              key={t}
              className={tab === t ? "on" : ""}
              onClick={() => {
                setFlush(false);
                setTab(t);
              }}
            >
              {label}
            </button>
          ))}
        </nav>
        <div className={`settings-main ${flush && (tab === "skills" || tab === "mcp") ? "flush" : ""}`}>
          {tab === "skills" && <SkillsPane onEditing={setFlush} />}
          {tab === "mcp" && <McpPane onEditing={setFlush} />}
          {tab === "providers" && <ProvidersPane />}
          {tab === "general" && (
            <div className="form">
              <label>
                <span>Theme</span>
                <div className="seg">
                  {(["dark", "light"] as const).map((t) => (
                    <button key={t} className={settings.theme === t ? "on" : ""} onClick={() => update({ theme: t })}>
                      {t === "dark" ? "Dark" : "Light"}
                    </button>
                  ))}
                </div>
              </label>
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
              <UpdatesRow />
            </div>
          )}
        </div>
      </div>
    </Modal>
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
