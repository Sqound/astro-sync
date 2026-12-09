import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

import { SUPPORTED_LOCALES } from "../i18n/locale.ts";

// With no session yet, the Sessions screen (reached by « Envoi manuel » or
// « Voir mes sessions ») has no primary: the detection lives on « Envoyer vos
// nuits », the page before. The empty state offers the creation alone, as a
// secondary, and says where the detection is.

const source = (relative: string) =>
  readFileSync(new URL(`../${relative}`, import.meta.url), "utf8");

/** The JSX of the empty state: from its opening `{empty && (` to the next
 * block of the screen. */
function emptyBlock(): string {
  const text = source("screens/SessionsScreen.tsx");
  const start = text.search(/\{empty && \(\n\s+<div/);
  assert.ok(start >= 0, "the empty state is drawn");
  const end = text.indexOf("{rows && rows.length > 0", start);
  assert.ok(end > start, "the empty state ends before the list");
  return text.slice(start, end);
}

test("the empty state has no primary: the creation alone, as a secondary", () => {
  const block = emptyBlock();
  const buttons = [...block.matchAll(/<button[\s\S]*?<\/button>/g)].map(
    (match) => match[0],
  );
  assert.equal(buttons.length, 1, "one action");
  assert.match(buttons[0], /buttonClassName\("secondary"\)/);
  assert.match(buttons[0], /setCreating\(true\)/);
  assert.doesNotMatch(block, /buttonClassName\("primary"\)/);
  assert.match(block, /t\("nights\.emptyEntry"\)/, "the detection is placed");
});

test("the list leaves no way to the detection but « Retour à l'envoi »", () => {
  const text = source("screens/SessionsScreen.tsx");
  assert.doesNotMatch(text, /t\("sessions\.detect"\)/);
  assert.match(text, /t\("entry\.back"\)/);
});

test("where the detection is, written in every language", () => {
  for (const locale of SUPPORTED_LOCALES) {
    const dictionary = JSON.parse(source(`i18n/${locale}.json`)) as Record<
      string,
      string
    >;
    assert.ok(
      (dictionary["nights.emptyEntry"] ?? "").trim().length > 0,
      locale,
    );
  }
});
