// Which models show up in the model picker. Everything is on by default;
// Settings stores the ones the user switched off as "<provider>:<model>", so
// models a provider adds later appear without any setup.
import type { CustomProvider, Settings } from "./api";

export const modelKey = (provider: string, model: string) => `${provider}:${model}`;

export function isModelEnabled(settings: Pick<Settings, "disabled_models"> | null | undefined, provider: string, model: string): boolean {
  return !settings?.disabled_models?.includes(modelKey(provider, model));
}

/** The disabled list after switching `models` of `provider` on or off. */
export function setModelsEnabled(disabled: string[] | undefined, provider: string, models: string[], on: boolean): string[] {
  const keys = new Set(models.map((m) => modelKey(provider, m)));
  const rest = (disabled ?? []).filter((k) => !keys.has(k));
  return on ? rest : [...rest, ...keys];
}

/** Drop every switch for a provider, e.g. when a custom provider is removed. */
export const forgetProvider = (disabled: string[] | undefined, provider: string) => (disabled ?? []).filter((k) => !k.startsWith(`${provider}:`));

/** A new id for a custom provider: "custom-<name>-<random>". */
export function customProviderId(name: string, taken: CustomProvider[]): string {
  const slug =
    name
      .toLowerCase()
      .replace(/[^a-z0-9]+/g, "-")
      .replace(/^-+|-+$/g, "")
      .slice(0, 24) || "provider";
  for (;;) {
    const id = `custom-${slug}-${Math.random().toString(36).slice(2, 6)}`;
    if (!taken.some((c) => c.id === id)) return id;
  }
}

/** "a, b\nc" -> ["a", "b", "c"] */
export const parseModelIds = (text: string) =>
  text
    .split(/[\s,]+/)
    .map((s) => s.trim())
    .filter(Boolean);
