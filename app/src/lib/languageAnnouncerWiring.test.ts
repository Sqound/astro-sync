import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

// The window tells the core which language it shows, so that the portal is
// told in `Accept-Language`. The components are not rendered here (no DOM in
// this suite): the wiring is read from the sources, as the other wiring tests
// do.

const source = (relative: string) =>
  readFileSync(new URL(`../${relative}`, import.meta.url), "utf8");

test("the announcer says the language at start-up and at every change, and fails silently", () => {
  const app = source("App.tsx");
  const start = app.indexOf("function LanguageAnnouncer()");
  assert.ok(start > 0, "the component exists");
  const body = app.slice(start, app.indexOf("\n}\n", start));
  // The language comes from the i18n context and is the effect's only
  // dependency: it runs once on mount and again whenever it changes.
  assert.match(body, /const \{ locale \} = useI18n\(\);/);
  assert.match(
    body,
    /useEffect\(\(\) => \{[\s\S]*uiLanguageSet\(locale\)\.catch\(\(\) => \{\}\);[\s\S]*\}, \[locale\]\);/,
  );
  assert.match(body, /return null;/);
});

test("the announcer sits inside the i18n provider, and the bridge calls the core's command", () => {
  const app = source("App.tsx");
  const provider = app.indexOf("<I18nProvider");
  const announcer = app.indexOf("<LanguageAnnouncer />");
  assert.ok(provider > 0 && announcer > provider, "inside the provider");
  assert.match(app, /uiLanguageSet,\n/);
  assert.match(
    source("lib/bridge.ts"),
    /invoke<void>\("ui_language_set", \{ language \}\)/,
  );
});
