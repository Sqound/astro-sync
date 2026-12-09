import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { mkdir, writeFile } from "node:fs/promises";
import test, { before } from "node:test";
import { fileURLToPath } from "node:url";

import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { rolldown } from "rolldown";

import type { UpdatePhase, UpdateView } from "../lib/update.ts";

// The card of a new version and the zone « Mises à jour » of Réglages,
// bundled on the fly and drawn to a string: what each phase shows, which
// buttons at which level, and nothing when there is nothing to say.

type Harness = typeof import("./updateBannerHarness.tsx");
let harness: Harness;

before(async () => {
  const stubCss = {
    name: "stub-css",
    load(id: string) {
      return id.endsWith(".css")
        ? { code: "export default '';", moduleType: "js" as const }
        : null;
    },
  };
  const bundle = await rolldown({
    input: fileURLToPath(new URL("./updateBannerHarness.tsx", import.meta.url)),
    platform: "node",
    plugins: [stubCss],
    external: ["react", "react/jsx-runtime", "react-dom"],
    logLevel: "silent",
  });
  const { output } = await bundle.generate({ format: "esm" });
  const folder = new URL(
    "../../node_modules/.cache/astro-sync-tests/",
    import.meta.url,
  );
  await mkdir(folder, { recursive: true });
  const file = new URL("update-banner.mjs", folder);
  await writeFile(file, output[0].code);
  harness = await import(file.href);
});

const NOTES = `- Uploads resume where they stopped after a restart of the computer.
- The stacked image of a DWARF is filed with its target.
- A third line that is never shown.`;

const PAGE = "https://github.com/Sqound/astro-sync/releases/tag/v1.3.2";

const view = (phase: UpdatePhase, busy = false): UpdateView => ({
  currentVersion: "1.3.1",
  autoCheck: true,
  busy,
  phase,
});

const actions = {
  check: () => {},
  setAuto: () => {},
  later: () => {},
  install: () => {},
};

const draw = (child: unknown, locale = "fr") =>
  renderToStaticMarkup(
    createElement(
      harness.I18nProvider,
      { locale, onLocaleChange: () => {} },
      child as never,
    ),
  ).replaceAll(" ", " ");

const card = (phase: UpdatePhase, busy = false, locale = "fr") =>
  draw(
    createElement(harness.UpdateCard, {
      view: view(phase, busy),
      actions,
      open: () => {},
    }),
    locale,
  );

const available = (canInstall = true): UpdatePhase => ({
  kind: "available",
  version: "1.3.2",
  notes: NOTES,
  date: null,
  canInstall,
  releaseUrl: PAGE,
});

/** The buttons of a drawing, in order: [level, label]. */
function buttons(html: string): [string, string][] {
  return [
    ...html.matchAll(
      /<button[^>]*class="as-button as-button--(\w+)[^"]*"[^>]*>(.*?)<\/button>/g,
    ),
  ].map((match) => [match[1], match[2].replace(/<[^>]+>/g, "")]);
}

test("the card says the version, two lines of news, « Plus tard » then the primary", () => {
  const html = card(available());
  assert.match(html, /Astro Sync 1\.3\.2 est disponible/);
  assert.match(html, /Uploads resume where they stopped/);
  assert.match(html, /The stacked image of a DWARF/);
  assert.doesNotMatch(html, /A third line/);
  assert.deepEqual(buttons(html), [
    ["link", "Voir les nouveautés"],
    ["link", "Plus tard"],
    ["primary", "Mettre à jour et redémarrer"],
  ]);
  assert.doesNotMatch(html, /en cours/);
});

test("while a sending or a stacking runs, the card says the restart waits", () => {
  const html = card(available(), true);
  assert.match(
    html,
    /Un envoi ou un empilement est en cours : la mise à jour attendra sa fin\./,
  );
  // The button stays: it downloads now and restarts after the work.
  assert.ok(
    buttons(html).some(([, label]) => label === "Mettre à jour et redémarrer"),
  );
});

test("a Linux installed from the .deb gets the page of the release, no install button", () => {
  const html = card(available(false));
  assert.match(html, /paquet \.deb/);
  assert.deepEqual(buttons(html), [
    ["link", "Voir les nouveautés"],
    ["link", "Plus tard"],
    ["primary", "Ouvrir la page de téléchargement"],
  ]);
  assert.doesNotMatch(html, /Mettre à jour et redémarrer/);
});

test("the download shows its bar, its share and its size, and no button", () => {
  const html = card({
    kind: "downloading",
    version: "1.3.2",
    downloaded: 12 * 1024 * 1024,
    total: 48 * 1024 * 1024,
  });
  assert.match(html, /Téléchargement d’Astro Sync 1\.3\.2/);
  assert.match(html, /role="progressbar"/);
  assert.match(html, /aria-valuenow="25"/);
  assert.match(html, /width:25%/);
  assert.match(html, /25 %/);
  assert.match(html, /12,0 Mo sur 48,0 Mo/);
  assert.match(html, /data-brand-loader/, "the star says the window is alive");
  assert.deepEqual(buttons(html), []);
});

test("a download of unknown size slides, and the wait for the work is said", () => {
  const sliding = card({
    kind: "downloading",
    version: "1.3.2",
    downloaded: 0,
    total: null,
  });
  assert.match(sliding, /as-frame__fill--sliding/);
  assert.match(sliding, /Le téléchargement commence…/);
  const waiting = card({ kind: "waiting", version: "1.3.2" });
  assert.match(waiting, /Astro Sync 1\.3\.2 est prêt à être installé/);
  assert.match(
    waiting,
    /installera la mise à jour à sa fin, puis se relancera/,
  );
  const installing = card({ kind: "installing", version: "1.3.2" });
  assert.match(installing, /va se relancer dans un instant/);
});

test("a failure says why and offers the manual download", () => {
  const html = card({
    kind: "failed",
    version: "1.3.2",
    message: "the signature does not match",
    releaseUrl: PAGE,
  });
  assert.match(html, /La mise à jour vers Astro Sync 1\.3\.2 n’a pas abouti/);
  assert.match(html, /role="alert"[^>]*>the signature does not match/);
  assert.deepEqual(buttons(html), [
    ["link", "Plus tard"],
    ["link", "Réessayer la mise à jour"],
    ["primary", "Ouvrir la page de téléchargement"],
  ]);
});

test("nothing is drawn when there is nothing to announce", () => {
  for (const kind of ["idle", "checking", "upToDate", "checkFailed"] as const)
    assert.equal(card({ kind }), "", kind);
});

test("the card speaks the language of the window", () => {
  assert.match(card(available(), false, "en"), /Update and restart/);
  assert.match(card(available(), false, "ja"), /アップデートして再起動/);
  assert.match(card(available(), false, "de"), /Aktualisieren und neu starten/);
});

const zone = (phase: UpdatePhase, autoCheck = true) =>
  draw(
    createElement(harness.UpdateSettingsZone, {
      view: { ...view(phase), autoCheck },
      actions,
    }),
  );

test("Réglages: « Version 1.3.1 · Rechercher une mise à jour » and the switch, on by default", () => {
  const html = zone({ kind: "idle" });
  assert.match(html, /Mises à jour/);
  assert.match(
    html,
    /Version 1\.3\.1<\/span><span aria-hidden="true">·<\/span>/,
  );
  assert.deepEqual(buttons(html), [["link", "Rechercher une mise à jour"]]);
  assert.match(html, /role="switch"[^>]*checked=""/);
  assert.match(html, /Vérifier automatiquement les mises à jour/);
  assert.doesNotMatch(zone({ kind: "idle" }, false), /checked=""/);
});

test("Réglages says what the search found, and greys the link while it searches", () => {
  assert.match(zone({ kind: "upToDate" }), /Astro Sync est à jour\./);
  assert.match(zone({ kind: "checkFailed" }), /ne répond pas/);
  assert.match(zone(available()), /Astro Sync 1\.3\.2 est disponible\./);
  const searching = zone({ kind: "checking" });
  assert.match(searching, /<button[^>]*disabled=""[^>]*aria-busy="true"/);
  assert.match(searching, /data-brand-loader/);
});

test("the update is mounted once in the frame, and in Réglages", () => {
  const app = readFileSync(new URL("../App.tsx", import.meta.url), "utf8");
  assert.equal(app.match(/<UpdateBanner \/>/g)?.length, 1);
  const settings = readFileSync(
    new URL("./SettingsScreen.tsx", import.meta.url),
    "utf8",
  );
  assert.match(settings, /<UpdateSettings \/>/);
});
