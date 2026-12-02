import cs from './locales/cs.json';
import en from './locales/en.json';
import ru from './locales/ru.json';
import sk from './locales/sk.json';

const catalogs = { cs, en, ru, sk } satisfies Record<string, typeof en>;
type Language = keyof typeof catalogs;
type Values = Record<string, string | number>;
type PluralMessage = Partial<Record<Intl.LDMLPluralRule, string>> & { other: string };

function isSupported(language: string): language is Language {
  return Object.prototype.hasOwnProperty.call(catalogs, language);
}

const nativeLanguage = (window as Window & { __PREVIEW_PRO_MAX_LANGUAGE__?: string }).__PREVIEW_PRO_MAX_LANGUAGE__;
const preferredLanguages = nativeLanguage ? [nativeLanguage] : navigator.languages;
export const language = preferredLanguages.map(tag => tag.toLowerCase().split(/[-_]/, 1)[0]).find(isSupported) ?? 'en';
export const ui = catalogs[language];
const plurals = new Intl.PluralRules(language);

export function format(message: string, values: Values): string {
  return message.replace(/\{(\w+)\}/g, (_, key: string) => String(values[key]));
}

export function plural(message: PluralMessage, count: number, values?: Values): string {
  return format(message[plurals.select(count)] ?? message.other, { ...values, count });
}
