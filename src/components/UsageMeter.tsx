import { useEffect, useRef, useState } from "react";
import type { Usage } from "../lib/api";
import { formatTokens } from "../lib/steps";
import { useStore } from "../store";

const money = (usd: number) => (usd >= 0.01 ? `$${usd.toFixed(2)}` : usd > 0 ? "<$0.01" : "$0");
const level = (pct: number) => (pct >= 90 ? "hot" : pct >= 70 ? "warm" : "");

/** A ring that fills as the conversation uses up the model's context window. */
function Ring({ pct }: { pct: number }) {
  const r = 6;
  const c = 2 * Math.PI * r;
  return (
    <svg className={`ctx-ring ${level(pct)}`} width="16" height="16" viewBox="0 0 16 16" aria-hidden>
      <circle cx="8" cy="8" r={r} className="track" />
      <circle cx="8" cy="8" r={r} className="fill" strokeDasharray={`${(c * Math.min(pct, 100)) / 100} ${c}`} transform="rotate(-90 8 8)" />
    </svg>
  );
}

/** Chat header: how full the model's memory is, what the chat cost, and tokens per model. */
export function UsageMeter({ usage }: { usage: Usage }) {
  const settings = useStore((s) => s.settings);
  const [open, setOpen] = useState(false);
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const close = (e: MouseEvent) => {
      if (!box.current?.contains(e.target as Node)) setOpen(false);
    };
    const esc = (e: KeyboardEvent) => {
      if (e.key === "Escape") setOpen(false);
    };
    window.addEventListener("mousedown", close);
    window.addEventListener("keydown", esc);
    return () => {
      window.removeEventListener("mousedown", close);
      window.removeEventListener("keydown", esc);
    };
  }, [open]);

  if (usage.input_tokens + usage.output_tokens === 0) return null;
  const ctx = usage.context_tokens ?? 0;
  const win = usage.context_window ?? 0;
  const pct = win > 0 && ctx > 0 ? Math.max(1, Math.round((ctx / win) * 100)) : null;
  const cost = usage.cost_usd ?? 0;
  const unpriced = !!usage.unpriced;
  const peak = usage.peak_turns ?? 0;
  const cached = usage.cached_tokens ?? 0;
  const models = Object.entries(usage.by_model ?? {});
  const long = settings?.long_context ?? "off";
  const at = settings?.long_context_at ?? 150000;

  return (
    <div className="usage-meter" ref={box}>
      <button className="usage" onClick={() => setOpen((o) => !o)} title="Context and usage" aria-expanded={open}>
        {pct !== null && (
          <>
            <Ring pct={pct} />
            <span>{pct}%</span>
          </>
        )}
        {(cost > 0 || !unpriced) && (
          <span className="usage-cost">
            {money(cost)}
            {unpriced && cost > 0 ? "+" : ""}
          </span>
        )}
        {pct === null && cost === 0 && unpriced && (
          <span>
            {formatTokens(usage.input_tokens)} in / {formatTokens(usage.output_tokens)} out
          </span>
        )}
      </button>
      {open && (
        <div className="usage-pop" role="dialog" aria-label="Context and usage">
          <div className="up-head">Context</div>
          {pct !== null ? (
            <>
              <div className="up-bar">
                <i style={{ width: `${Math.min(pct, 100)}%` }} className={level(pct)} />
              </div>
              <div className="up-row">
                <span>
                  {formatTokens(ctx)} of {formatTokens(win)} tokens
                </span>
                <b>{pct}% full</b>
              </div>
            </>
          ) : (
            <div className="up-row muted">
              <span>{formatTokens(ctx)} tokens. This model's window is unknown.</span>
            </div>
          )}
          {long !== "off" && (
            <div className="up-note muted">
              {long === "compact" ? "Older turns are summarized" : "Old tool output is cleared"} at {formatTokens(at)} tokens.
            </div>
          )}

          <div className="up-head">This chat</div>
          <div className="up-row">
            <span>Cost</span>
            <b>{cost > 0 || !unpriced ? `${money(cost)}${unpriced ? " +" : ""}` : "price unknown"}</b>
          </div>
          {unpriced && <div className="up-note muted">Some requests used a model without a known price; they aren't in this total.</div>}
          {peak > 0 && (
            <div className="up-note muted">
              {peak} {peak === 1 ? "request was" : "requests were"} billed at peak-hour prices.
            </div>
          )}
          <div className="up-row">
            <span>Input</span>
            <b>{formatTokens(usage.input_tokens)}</b>
          </div>
          {cached > 0 && (
            <div className="up-row sub">
              <span>read from the cache</span>
              <b>{Math.round((cached / Math.max(usage.input_tokens, 1)) * 100)}%</b>
            </div>
          )}
          <div className="up-row">
            <span>Output</span>
            <b>{formatTokens(usage.output_tokens)}</b>
          </div>

          {models.length > 0 && (
            <>
              <div className="up-head">By model</div>
              {models.map(([m, u]) => (
                <div className="up-model" key={m}>
                  <div className="up-row">
                    <span className="up-name">{m}</span>
                    <b>{u.unpriced && u.cost_usd === 0 ? "price unknown" : money(u.cost_usd)}</b>
                  </div>
                  <div className="up-row sub">
                    <span>
                      {formatTokens(u.input_tokens)} in · {formatTokens(u.output_tokens)} out
                      {u.cached_tokens > 0 ? ` · ${formatTokens(u.cached_tokens)} cached` : ""}
                    </span>
                  </div>
                </div>
              ))}
            </>
          )}
          <div className="up-note muted">
            Costs are estimates from each provider's list prices (models.dev, updated daily), including cache prices, long-context tiers and peak hours.
            OpenRouter's own reported cost is used when it sends one.
          </div>
        </div>
      )}
    </div>
  );
}
