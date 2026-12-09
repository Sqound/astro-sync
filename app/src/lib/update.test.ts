import assert from "node:assert/strict";
import test from "node:test";

import { createTranslator } from "../i18n/locale.ts";
import {
  cardShown,
  downloadPercent,
  noteLines,
  releasePage,
  settingsStatus,
  type UpdatePhase,
} from "./update.ts";

// The readings of the update the card and Réglages make: the news in two
// lines from the notes of `latest.json`, the share of the download, which
// phases show the card, what Réglages says.

const CHANGELOG_SECTION = `- A folder copied from a smart telescope is read as the telescope wrote it.
  A Seestar \`MyWorks\` folder that holds only the stacked image now gives its
  nights and targets.
- The stacked image of a DWARF (\`stacked-*.fits\`) is recognised like the
  Seestar's and filed with its target.
- The export of a Vespera is read as the final image of its night.`;

test("the news are the first two items of the notes, each on one line", () => {
  assert.deepEqual(noteLines(CHANGELOG_SECTION), [
    "A folder copied from a smart telescope is read as the telescope wrote it. A Seestar MyWorks folder that holds only the stacked image now gives its nights and targets.",
    "The stacked image of a DWARF (stacked-*.fits) is recognised like the Seestar's and filed with its target.",
  ]);
  assert.equal(noteLines(CHANGELOG_SECTION, 1).length, 1);
});

test("headings, links and emphasis are read as plain text; no notes, no lines", () => {
  assert.deepEqual(
    noteLines(
      "## 1.3.2\n\n**Faster** uploads, see [the guide](https://x.test).\n",
    ),
    ["Faster uploads, see the guide."],
  );
  assert.deepEqual(noteLines("* one\n* two\n* three"), ["one", "two"]);
  assert.deepEqual(noteLines("1. first\n2. second"), ["first", "second"]);
  assert.deepEqual(noteLines(null), []);
  assert.deepEqual(noteLines("   \n\n"), []);
});

test("the share of the download, unknown without a size", () => {
  assert.equal(downloadPercent(0, 100), 0);
  assert.equal(downloadPercent(50, 200), 25);
  assert.equal(downloadPercent(200, 200), 100);
  assert.equal(downloadPercent(250, 200), 100);
  assert.equal(downloadPercent(10, null), null);
  assert.equal(downloadPercent(10, 0), null);
});

test("the card shows a version to install and its installation, not a manual search", () => {
  const shown: UpdatePhase[] = [
    {
      kind: "available",
      version: "1.3.2",
      notes: null,
      date: null,
      canInstall: true,
      releaseUrl: releasePage("1.3.2"),
    },
    { kind: "downloading", version: "1.3.2", downloaded: 1, total: 2 },
    { kind: "waiting", version: "1.3.2" },
    { kind: "installing", version: "1.3.2" },
    {
      kind: "failed",
      version: "1.3.2",
      message: "signature",
      releaseUrl: releasePage("1.3.2"),
    },
  ];
  for (const phase of shown) assert.ok(cardShown(phase), phase.kind);
  for (const kind of ["idle", "checking", "upToDate", "checkFailed"] as const)
    assert.ok(!cardShown({ kind }), kind);
});

test("Réglages says what the search found, in the language of the window", () => {
  const fr = createTranslator("fr");
  assert.equal(settingsStatus(fr, { kind: "idle" }), null);
  assert.equal(
    settingsStatus(fr, { kind: "upToDate" }),
    "Astro Sync est à jour.",
  );
  assert.match(
    settingsStatus(fr, { kind: "checkFailed" }) ?? "",
    /ne répond pas/,
  );
  assert.equal(
    settingsStatus(fr, { kind: "waiting", version: "1.3.2" }),
    "Astro Sync 1.3.2 est disponible.",
  );
  const ja = createTranslator("ja");
  assert.equal(
    settingsStatus(ja, { kind: "upToDate" }),
    "Astro Sync は最新です。",
  );
});

test("the page of a release names its tag", () => {
  assert.equal(
    releasePage("1.3.2"),
    "https://github.com/Sqound/astro-sync/releases/tag/v1.3.2",
  );
  assert.equal(releasePage("v1.3.2"), releasePage("1.3.2"));
});
