import type { ThinkingLevel } from "./api";

// Model names for people: "gemini-4-argon" -> "Gemini 4 Argon",
// "claude-opus-5-5" -> "Claude Opus 5.5", "gpt-5-mini" -> "GPT-5 Mini".
// Providers that return a display name (Anthropic, Gemini, OpenRouter) use
// theirs; everything else is prettified from the id.

export interface ModelInfo {
  id: string;
  name?: string;
}

export interface ModelList {
  provider: string;
  models: ModelInfo[];
  source: "live" | "cache" | "fallback";
  fetched_at: number | null;
  error: string | null;
}

const WORDS: Record<string, string> = {
  gpt: "GPT",
  oss: "OSS",
  ai: "AI",
  api: "API",
  llm: "LLM",
  vl: "VL",
  moe: "MoE",
  it: "IT",
  hd: "HD",
  r1: "R1",
  v3: "V3",
  chatgpt: "ChatGPT",
  deepseek: "DeepSeek",
  openai: "OpenAI",
  xai: "xAI",
  phi: "Phi",
  exp: "Experimental",
};

const isNum = (t: string) => /^\d{1,2}$/.test(t);

function word(t: string): string {
  const lower = t.toLowerCase();
  if (WORDS[lower]) return WORDS[lower];
  // OpenAI's reasoning models keep their lowercase names: o3, o4.
  if (/^o\d+$/.test(lower)) return lower;
  // Sizes and versions: 70b, 8x7b, 4o, 2.5
  if (/^\d/.test(t)) return lower;
  return t.charAt(0).toUpperCase() + t.slice(1);
}

export function prettifyModelId(id: string): string {
  if (!id) return id;
  // "anthropic/claude-sonnet-5-5" -> "claude-sonnet-5-5"; "qwen3-coder:30b" keeps the tag.
  let base = id.split("/").pop() ?? id;
  let tag = "";
  const colon = base.indexOf(":");
  if (colon >= 0) {
    tag = base.slice(colon + 1);
    base = base.slice(0, colon);
  }
  const raw = base.split(/[-_\s]+/).filter(Boolean);
  // Drop date stamps like 20250514 or 2024-08-06, and "latest".
  const tokens: string[] = [];
  for (let i = 0; i < raw.length; i++) {
    const t = raw[i];
    if (t.toLowerCase() === "latest") continue;
    if (/^\d{8}$/.test(t)) continue;
    if (/^\d{4}$/.test(t) && isNum(raw[i + 1] ?? "") && isNum(raw[i + 2] ?? "") && i > 0) {
      i += 2;
      continue;
    }
    tokens.push(t);
  }
  // Join version parts: ["opus", "5", "5"] -> ["opus", "5.5"].
  const merged: string[] = [];
  for (const t of tokens) {
    const prev = merged[merged.length - 1];
    if (prev && isNum(t) && !t.startsWith("0") && !prev.startsWith("0") && /^\d{1,2}(\.\d+)*$/.test(prev)) merged[merged.length - 1] = `${prev}.${t}`;
    else merged.push(t);
  }
  const words = merged.map(word);
  // "GPT 5" reads as "GPT-5" the way OpenAI writes it.
  let out = words.join(" ").replace(/\bGPT (\d[\w.]*|OSS)\b/g, "GPT-$1");
  if (tag && tag.toLowerCase() !== "latest") out += ` (${tag})`;
  return out;
}

/** "Anthropic: Claude Fable 5.2" -> "Fable 5.2": the provider is shown elsewhere, so the maker's name is noise. */
export function shortName(name: string): string {
  const out = name
    .replace(/^[^:()]{1,40}:\s+/, "")
    .replace(/^Claude\s+(?=\S)/i, "");
  return out || name;
}

export function modelLabel(id: string, models?: ModelInfo[]): string {
  const m = models?.find((x) => x.id === id);
  return shortName(m?.name || prettifyModelId(id));
}


export const THINKING_LABELS: Record<ThinkingLevel, { label: string; hint: string }> = {
  off: { label: "Off", hint: "Answer straight away" },
  low: { label: "Low", hint: "Quick, light reasoning" },
  medium: { label: "Medium", hint: "Balanced" },
  high: { label: "High", hint: "Thinks things through (default)" },
  xhigh: { label: "Extra high", hint: "Best for long coding tasks" },
  max: { label: "Max", hint: "Slowest, most thorough" },
};

const ALL_LEVELS: ThinkingLevel[] = ["off", "low", "medium", "high", "xhigh", "max"];

/** "openai/gpt-5.2:free" -> "gpt-5.2". Also drops a gateway's vendor prefix ("openai.gpt-5", "azure-o4-mini"). */
const bareModel = (model: string) => ((model.toLowerCase().split("/").pop() ?? "").split(":")[0]).replace(/^(openai|azure)[.-]/, "");

/** GPT-5 minor version: "gpt-5" -> 0, "gpt-5.2-codex" -> 2, anything else -> null. */
function gpt5Minor(m: string): number | null {
  const r = /^gpt-5(?:\.(\d+))?(?:-|$)/.exec(m);
  return r ? Number(r[1] ?? 0) : null;
}

const openaiReasoning = (m: string) => /^o\d/.test(m) || (gpt5Minor(m) !== null && !m.includes("-chat") && !m.includes("-pro"));
const openaiXhigh = (m: string) => (gpt5Minor(m) ?? 0) >= 2 || m.includes("codex-max");

/** Models OpenRouter can steer with its `reasoning` setting. */
const REASONING_FAMILY =
  /^(o\d|gpt-5|gpt-oss|claude-(3-7|(opus|sonnet|haiku)-[4-9]|fable|mythos)|gemini-(2\.5|[3-9])|deepseek-(r1|v3\.[1-9]|reasoner)|qwen3|qwq|grok-(3-mini|4|code)|glm-(4\.[5-9]|[5-9])|kimi-k2-thinking|magistral|minimax-m|.*thinking)/;

/**
 * Model families that reason wherever they're hosted: "always" thinks (no
 * off), "hybrid" can switch it off. Mirrors `reasoning_family` in openai.rs.
 */
export function reasoningFamily(bare: string): "always" | "hybrid" | null {
  if (/^(deepseek-r1|deepseek-reasoner|qwq|kimi-k2-thinking|magistral|minimax-m\d)|thinking|reasoning/.test(bare)) return "always";
  const hybrid = /^(claude-(3-7|(opus|sonnet|haiku)-[4-9]|fable|mythos)|gemini-(2\.5|[3-9])|deepseek-(v3\.[1-9]|v[4-9])|qwen3|qwen-(plus|flash|turbo)|glm-(4\.[5-9]|[5-9])|grok-3-mini)/;
  return hybrid.test(bare) && !/coder|instruct|image|tts|embed|-vl/.test(bare) ? "hybrid" : null;
}

/**
 * The thinking levels a model can use, or null when the setting does nothing
 * for it. Mirrors the provider adapters in src-tauri/src/providers
 * (anthropic.rs `adaptive`, gemini.rs `apply_thinking`, openai.rs `apply_reasoning`).
 */
export function thinkingLevels(provider: string, model: string): ThinkingLevel[] | null {
  const m = model.toLowerCase();
  const bare = bareModel(model);
  if (provider === "anthropic") {
    if (/claude-3-(?!7)|claude-2|claude-instant/.test(m)) return null;
    // Fable, Mythos and Opus 5.5 always think: "off" would only mean "low".
    if (/fable|mythos|opus-5-5/.test(m)) return ALL_LEVELS.filter((l) => l !== "off");
    // The 4.6 models have no extra-high step.
    return m.includes("-4-6") ? ALL_LEVELS.filter((l) => l !== "xhigh") : ALL_LEVELS;
  }
  if (provider === "gemini") {
    if (/gemma|2\.0|1\.5/.test(m)) return null;
    if (m.includes("2.5")) return ["off", "low", "medium", "high", "max"];
    // Gemini 3: Pro has low/high, Flash adds minimal and medium.
    return m.includes("flash") ? ["off", "low", "medium", "high"] : ["low", "high"];
  }
  // GPT-5 and o-series models take the same efforts wherever they're hosted:
  // OpenAI, OpenRouter, Abacus, Azure or a custom gateway.
  if (openaiReasoning(bare)) {
    const levels: ThinkingLevel[] = /^o\d/.test(bare) || bare.includes("codex") ? ["low", "medium", "high"] : ["off", "low", "medium", "high"];
    return openaiXhigh(bare) ? [...levels, "xhigh"] : levels;
  }
  if (provider === "openai") return null;
  if (provider === "openrouter") {
    if (!REASONING_FAMILY.test(bare)) return null;
    // OpenRouter turns an effort into a thinking budget for Claude, with room for extra high.
    return bare.startsWith("claude") ? ["off", "low", "medium", "high", "xhigh"] : ["off", "low", "medium", "high"];
  }
  // OpenAI-compatible hosts, local servers and custom endpoints.
  if (bare.startsWith("gpt-oss")) return ["low", "medium", "high"];
  if (provider === "xai" && bare.startsWith("grok-3-mini")) return ["low", "high"];
  if (provider === "groq" && bare.startsWith("qwen3")) return ["off", "high"];
  if (provider === "zai" && bare.startsWith("glm-")) return ["off", "high"];
  if (provider === "qwen" && /^(qwen3|qwen-plus|qwen-flash|qwen-turbo)/.test(bare) && !/coder|instruct|thinking|-vl|-mt|max/.test(bare)) {
    return ["off", "low", "medium", "high"];
  }
  // Any other host (Abacus, Together, Fireworks, Ollama, custom gateways…):
  // a known reasoning model gets the standard reasoning_effort field.
  if (provider === "xai") return null;
  const family = reasoningFamily(bare);
  if (family === "always") return ["low", "medium", "high"];
  if (family === "hybrid") return ["off", "low", "medium", "high"];
  return null;
}

/** The level actually used: the saved one, or the nearest the model supports below it. */
export function effectiveThinking(level: ThinkingLevel, levels: ThinkingLevel[]): ThinkingLevel {
  if (levels.includes(level)) return level;
  for (let i = ALL_LEVELS.indexOf(level); i >= 0; i--) if (levels.includes(ALL_LEVELS[i])) return ALL_LEVELS[i];
  return levels[0];
}

/** The part of a model id people type: "cognitivecomputations/dolphin:free" -> "dolphin". */
const bareId = (id: string) => (id.split("/").pop() ?? id).split(":")[0].toLowerCase();

/**
 * Work out which provider and model the user means when they type into the
 * model search and press Enter. The model must be sent to the provider that
 * lists it: sending an OpenRouter model id to Gemini fails with a Gemini error.
 *
 * Order: exact id, then the id without its vendor prefix or ":tag", then the
 * first search result. Only when no list has a match is the text used as a
 * raw model id. A "vendor/model" id stays on the current provider when that
 * provider names its models that way (Groq, Together, DeepInfra, Hugging
 * Face…), otherwise it goes to OpenRouter. Anything else uses the current
 * provider.
 */
export function resolveTypedModel(
  query: string,
  lists: { provider: string; models: ModelInfo[] }[],
  current: string,
): { provider: string; model: string } {
  const raw = query.trim();
  const q = raw.toLowerCase();
  // The current provider wins ties.
  const ordered = [...lists].sort((a, b) => Number(b.provider === current) - Number(a.provider === current));
  const find = (test: (m: ModelInfo) => boolean) => {
    for (const l of ordered) {
      const m = l.models.find(test);
      if (m) return { provider: l.provider, model: m.id };
    }
    return null;
  };
  const bare = bareId(raw);
  return (
    find((m) => m.id.toLowerCase() === q) ??
    find((m) => bareId(m.id) === bare) ??
    find((m) => m.id.toLowerCase().includes(q) || modelLabel(m.id, [m]).toLowerCase().includes(q)) ?? {
      provider: rawProvider(raw, lists, current),
      model: raw,
    }
  );
}

function rawProvider(raw: string, lists: { provider: string; models: ModelInfo[] }[], current: string): string {
  if (!raw.includes("/")) return current;
  const cur = lists.find((l) => l.provider === current);
  if (cur?.models.some((m) => m.id.includes("/"))) return current;
  return lists.some((l) => l.provider === "openrouter") ? "openrouter" : current;
}
