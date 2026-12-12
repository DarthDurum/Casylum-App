import { useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import { openUrl } from "@tauri-apps/plugin-opener";
import type { AgentEvent } from "./lib/api";
import { useStore } from "./store";
import { Rail } from "./components/Rail";
import { Chat } from "./components/Chat";
import { ContextPanel } from "./components/ContextPanel";
import { SettingsModal } from "./components/Settings";
import { ProjectModal } from "./components/ProjectModal";
import { Palette } from "./components/Palette";
import { PluginCatalog } from "./components/Plugins";
import { Onboarding } from "./components/Onboarding";
import { UpdateBanner } from "./components/UpdateBanner";
import { WindowControls } from "./components/WindowControls";

export default function App() {
  const ready = useStore((s) => s.ready);
  const modal = useStore((s) => s.modal);
  const panelOpen = useStore((s) => s.panelOpen);
  const toast = useStore((s) => s.toast);
  const providers = useStore((s) => s.providers);
  const settings = useStore((s) => s.settings);
  const [onboarded, setOnboarded] = useState(() => localStorage.getItem("onboarded") === "1");
  // Decided once, when the app has loaded: saving a key in step 1 must not
  // close onboarding before step 2 (choosing a folder) is shown.
  const [onboarding, setOnboarding] = useState<boolean | null>(null);

  useEffect(() => {
    const st = useStore.getState();
    void st.init();
    const un = listen<AgentEvent>("agent", (e) => useStore.getState().handleEvent(e.payload));
    // MCP servers connecting, failing or changing their tools.
    const unMcp = listen("mcp", () => void useStore.getState().refreshMcp());
    return () => {
      void un.then((f) => f());
      void unMcp.then((f) => f());
    };
  }, []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const st = useStore.getState();
      const mod = e.ctrlKey || e.metaKey;
      if (!mod) return;
      const k = e.key.toLowerCase();
      // Inside the terminal, Ctrl+K, Ctrl+N, Ctrl+O and Ctrl+L belong to the
      // shell (kill line, next command…). Only the panel shortcuts stay.
      const inTerminal = !!(e.target as HTMLElement | null)?.closest?.(".terminal-host");
      if (inTerminal && k !== "`" && k !== "\\" && k !== ",") return;
      if (k === "k") {
        e.preventDefault();
        st.setModal(st.modal === "palette" ? null : "palette");
      } else if (k === "n") {
        e.preventDefault();
        void st.newChat();
      } else if (k === ",") {
        e.preventDefault();
        st.openSettings(st.settingsTab);
      } else if (k === "\\") {
        e.preventDefault();
        st.togglePanel();
      } else if (k === "`") {
        e.preventDefault();
        st.setPanel("terminal");
      } else if (k === "l" && e.shiftKey) {
        e.preventDefault();
        st.toggleTheme();
      } else if (k === "o") {
        e.preventDefault();
        void open({ directory: true }).then((d) => {
          if (typeof d === "string") void st.openProject(d);
        });
      }
    };
    // External links open in the system browser, never inside the app window.
    const onClick = (e: MouseEvent) => {
      const a = (e.target as HTMLElement).closest?.("a[href]") as HTMLAnchorElement | null;
      if (a && /^(https?|mailto):/i.test(a.href)) {
        e.preventDefault();
        void openUrl(a.href);
      }
    };
    window.addEventListener("keydown", onKey);
    document.addEventListener("click", onClick);
    return () => {
      window.removeEventListener("keydown", onKey);
      document.removeEventListener("click", onClick);
    };
  }, []);

  if (ready && onboarding === null) {
    const current = providers.find((p) => p.id === settings?.provider);
    const has = providers.some((p) => p.has_key) || (!!current?.url_setting && !current.needs_key);
    setOnboarding(!onboarded && !has);
  }

  if (!ready || onboarding === null)
    return (
      <div className="boot" data-tauri-drag-region="deep">
        <WindowControls />
      </div>
    );

  // Local providers (Ollama, vLLM, custom endpoints) count as connected without a key.
  // A folder is optional: chats without one just can't touch files.
  if (onboarding && !onboarded) {
    return (
      <>
        <div className="drag-strip" data-tauri-drag-region="deep" />
        <WindowControls />
        <Onboarding
          onDone={() => {
            localStorage.setItem("onboarded", "1");
            setOnboarded(true);
          }}
        />
      </>
    );
  }

  return (
    <div className={`app ${panelOpen ? "with-panel" : ""}`}>
      <Rail />
      <Chat />
      {/* Hidden, not unmounted: closing the panel must not kill the terminal's shell. */}
      <ContextPanel hidden={!panelOpen} />
      {modal === "settings" && <SettingsModal />}
      {modal === "project" && <ProjectModal />}
      {modal === "palette" && <Palette />}
      {modal === "catalog" && <PluginCatalog />}
      <WindowControls />
      <UpdateBanner />
      {toast && <div className="toast">{toast}</div>}
    </div>
  );
}
