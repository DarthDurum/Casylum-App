import { useEffect, useRef } from "react";
import { Terminal as XTerm } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { listen } from "@tauri-apps/api/event";
import "@xterm/xterm/css/xterm.css";
import { api } from "../lib/api";

function cssVar(name: string) {
  return getComputedStyle(document.documentElement).getPropertyValue(name).trim();
}

const termTheme = () => ({
  background: cssVar("--surface"),
  foreground: cssVar("--text"),
  cursor: cssVar("--accent"),
  // A plain colour: the theme tokens may be color-mix(), which xterm can't parse.
  selectionBackground: /^#[0-9a-f]{6}$/i.test(cssVar("--accent")) ? cssVar("--accent") + "4d" : "rgba(128, 128, 128, 0.3)",
});

/** One shell per project, kept alive while the panel is mounted. */
export function TerminalView({ cwd, visible }: { cwd: string; visible: boolean }) {
  const host = useRef<HTMLDivElement>(null);
  const fitRef = useRef<FitAddon | null>(null);
  const idRef = useRef<string | null>(null);
  const termRef = useRef<XTerm | null>(null);

  useEffect(() => {
    if (!host.current) return;
    const term = new XTerm({
      fontFamily: "'Geist Mono Variable', ui-monospace, monospace",
      fontSize: 12.5,
      lineHeight: 1.25,
      cursorBlink: true,
      allowProposedApi: true,
      theme: termTheme(),
    });
    const fit = new FitAddon();
    term.loadAddon(fit);
    term.open(host.current);
    fitRef.current = fit;
    termRef.current = term;
    fit.fit();

    let disposed = false;
    // Set when the shell has exited: the next key starts a new one.
    let exited = false;
    const unlisten: Array<() => void> = [];
    const start = async () => {
      try {
        const id = await api.ptySpawn(cwd, term.cols, term.rows);
        if (disposed) return void api.ptyKill(id);
        idRef.current = id;
        exited = false;
      } catch (e) {
        exited = true;
        term.write(`\r\n\x1b[31mCouldn't start a shell: ${e}\x1b[0m\r\n\x1b[2mPress any key to try again.\x1b[0m\r\n`);
      }
    };
    (async () => {
      unlisten.push(await listen<{ id: string; data: string }>("pty-output", (e) => e.payload.id === idRef.current && term.write(e.payload.data)));
      unlisten.push(
        await listen<{ id: string }>("pty-exit", (e) => {
          if (e.payload.id !== idRef.current) return;
          exited = true;
          void api.ptyKill(e.payload.id);
          idRef.current = null;
          term.write("\r\n\x1b[2m[process exited, press any key to start a new shell]\x1b[0m\r\n");
        }),
      );
      if (disposed) return unlisten.forEach((u) => u());
      await start();
    })();
    term.onData((d) => {
      if (exited) {
        exited = false;
        term.reset();
        void start();
      } else if (idRef.current) void api.ptyWrite(idRef.current, d);
    });
    term.onResize(({ cols, rows }) => idRef.current && void api.ptyResize(idRef.current, cols, rows));

    const ro = new ResizeObserver(() => {
      try {
        fit.fit();
      } catch {
        /* hidden */
      }
    });
    ro.observe(host.current);
    // Follow theme changes without restarting the shell.
    const retheme = () => (term.options.theme = termTheme());
    window.addEventListener("casylum-theme", retheme);

    return () => {
      disposed = true;
      ro.disconnect();
      window.removeEventListener("casylum-theme", retheme);
      unlisten.forEach((u) => u());
      if (idRef.current) void api.ptyKill(idRef.current);
      term.dispose();
    };
  }, [cwd]);

  useEffect(() => {
    if (visible)
      requestAnimationFrame(() => {
        fitRef.current?.fit();
        termRef.current?.focus();
      });
  }, [visible]);

  return <div className="terminal-host" ref={host} />;
}
