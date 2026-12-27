import en from "./locales/en.json";
import zhCN from "./locales/zh-CN.json";
import zhTW from "./locales/zh-TW.json";
import ja from "./locales/ja.json";
import ko from "./locales/ko.json";
import es from "./locales/es.json";
import fr from "./locales/fr.json";
import de from "./locales/de.json";
import ptBR from "./locales/pt-BR.json";
import ru from "./locales/ru.json";

export type Messages = typeof en;
const builtins: Messages[] = [en, zhCN, zhTW, ja, ko, es, fr, de, ptBR, ru];
export const languages = new Map(builtins.map(pack => [pack.locale, pack]));
const customKey = "dragon_custom_locale";
const preferenceKey = "dragon_language";

export function parsePack(contents: string): Messages {
  const input = JSON.parse(contents);
  if (!input || typeof input.locale !== "string" || typeof input.name !== "string") throw Error("Missing locale or name");
  const locale = Intl.getCanonicalLocales(input.locale)[0];
  if (!locale || input.name.length > 32) throw Error("Invalid language name");
  const pack = { ...en };
  for (const key of Object.keys(en) as (keyof Messages)[]) {
    const value = input[key];
    if (value === undefined) continue;
    if (typeof value !== "string" || !value.trim() || value.length > 600 || /[\x00-\x1f]/.test(value)) {
      throw Error("Invalid translation: " + key);
    }
    const tokens = (s: string) => s.match(/\{\w+\}/g)?.sort().join() ?? "";
    if (tokens(value) !== tokens(en[key])) throw Error("Check placeholders: " + key);
    pack[key] = value;
  }
  pack.locale = locale;
  return pack;
}

export function matchLanguage(preferences: readonly string[]): string {
  for (const tag of preferences) {
    const {language, script, region, baseName} = new Intl.Locale(tag);
    if (languages.has(baseName)) return baseName;
    if (language === "zh") {
      return script === "Hant" || (!script && ["TW","HK","MO"].includes(region ?? "")) ? "zh-TW" : "zh-CN";
    }
    if (language === "pt") return "pt-BR";
    if (languages.has(language)) return language;
    const custom = languages.get("custom");
    if (custom && new Intl.Locale(custom.locale).language === language) return "custom";
  }
  return "en";
}

// A malformed user file must not stop the pet from launching.
const saved = localStorage.getItem(customKey);
if (saved) {
  try { languages.set("custom", parsePack(saved)); }
  catch (error) { console.error("Cannot load custom language", error); }
}

export let selection = localStorage.getItem(preferenceKey) ?? "auto";
if (!languages.has(selection)) selection = "auto";
function resolve() {
  const id = selection === "auto" ? matchLanguage(navigator.languages.length ? navigator.languages : [navigator.language]) : selection;
  return languages.get(id) ?? en;
}
export let labels = resolve();
export function chooseLanguage(id: string, pack?: Messages) {
  if (pack) {
    localStorage.setItem(customKey, JSON.stringify(pack));
    languages.set("custom", pack);
  }
  localStorage.setItem(preferenceKey, id);
  selection = id;
  labels = resolve();
}

export function describeError(error: unknown, fallback: keyof Messages): string {
  const code = String(error).split(":", 1)[0];
  switch (code) {
    case "login": case "notFound": case "connection": case "timeout":
    case "rateLimit": case "quotaError": case "node": case "modified":
      return labels[code];
    default:
      return labels[fallback];
  }
}
