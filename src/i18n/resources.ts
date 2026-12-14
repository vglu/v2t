/**
 * i18n resource bundler.
 *
 * Vite glob-imports `src/locales/<lang>/<namespace>.json` at build time.
 *
 * - English (the fallback) is bundled eagerly into `resources`, so the first
 *   render always has text — except `LAZY_NAMESPACES`, loaded with their screen.
 * - Every other language is a separate chunk, fetched by `loadCatalog` only
 *   when i18next asks for it (card 128: the catalogs were ~2/3 of the start-up
 *   chunk). New `src/locales/<lang>/*.json` files are still picked up without
 *   code changes.
 */

type Catalog = Record<string, unknown>;
type Resources = Record<string, Record<string, Catalog>>;

const eager = import.meta.glob<Catalog>(["../locales/en/*.json", "!../locales/en/help.json", "!../locales/en/jobs.json", "!../locales/en/settings.json"], {
  eager: true,
  import: "default",
});

/** Namespaces that only a lazily loaded screen uses: not in the start-up chunk, even in English. */
export const LAZY_NAMESPACES = ["help", "jobs", "settings"] as const;

const lazy = {
  ...import.meta.glob<Catalog>(["../locales/*/*.json", "!../locales/en/*.json"], {
    import: "default",
  }),
  ...import.meta.glob<Catalog>("../locales/en/{help,jobs,settings}.json", { import: "default" }),
};

function key(path: string): { lang: string; ns: string } | null {
  const m = path.match(/locales\/([a-z]+)\/([a-z]+)\.json$/);
  return m ? { lang: m[1]!, ns: m[2]! } : null;
}

function buildResources(): Resources {
  const out: Resources = {};
  for (const [path, content] of Object.entries(eager)) {
    const k = key(path);
    if (!k) continue;
    if (!out[k.lang]) out[k.lang] = {};
    out[k.lang][k.ns] = content;
  }
  return out;
}

export const resources: Resources = buildResources();

const loaders = new Map<string, () => Promise<Catalog>>();
for (const [path, load] of Object.entries(lazy)) {
  const k = key(path);
  if (k) loaders.set(`${k.lang}/${k.ns}`, load);
}

/** One namespace of one language; `{}` when there is no such file. */
export async function loadCatalog(lang: string, ns: string): Promise<Catalog> {
  const bundled = resources[lang]?.[ns];
  if (bundled) return bundled;
  const load = loaders.get(`${lang}/${ns}`);
  return load ? load() : {};
}

/** All language codes with at least one namespace file present. */
export const detectedLanguages: string[] = [
  ...new Set([...Object.keys(resources), ...[...loaders.keys()].map((k) => k.split("/")[0]!)]),
];
