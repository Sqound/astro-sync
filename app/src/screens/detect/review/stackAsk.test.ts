import assert from "node:assert/strict";
import { mkdir, writeFile } from "node:fs/promises";
import test, { before } from "node:test";
import { fileURLToPath } from "node:url";

import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { rolldown } from "rolldown";

import type {
  DetectedSession,
  DetectedTarget,
  Proposal,
} from "../../../lib/bridge.ts";
import type { ReviewState } from "../../../lib/detectReview.ts";
import { chooseStack } from "../../../lib/stackChoice.ts";

// « Bruts et master : »: a target with raw FITS and the device's master asks
// what makes its image; the stacking is chosen from the start, « Envoyer le
// master, sans empiler » is the other tertiary. The line for all the nights
// shows only when two targets ask. Drawn to a string from a bundle made on
// the fly (the test runner reads no JSX).

type Harness = typeof import("./stackAskHarness.tsx");
let harness: Harness;

before(async () => {
  const bundle = await rolldown({
    input: fileURLToPath(new URL("./stackAskHarness.tsx", import.meta.url)),
    platform: "node",
    plugins: [
      {
        name: "stub-css",
        load(id: string) {
          return id.endsWith(".css")
            ? { code: "export default '';", moduleType: "js" as const }
            : null;
        },
      },
    ],
    external: ["react", "react/jsx-runtime", "react-dom"],
    logLevel: "silent",
  });
  const { output } = await bundle.generate({ format: "esm" });
  const folder = new URL(
    "../../../../node_modules/.cache/astro-sync-tests/",
    import.meta.url,
  );
  await mkdir(folder, { recursive: true });
  const file = new URL("stack-ask.mjs", folder);
  await writeFile(file, output[0].code);
  harness = await import(file.href);
});

const poses = (count: number) =>
  Array.from({ length: count }, (_, i) => `Light_${i}.fit`);
function target(key: string, frames: number): DetectedTarget {
  return {
    key,
    designation: "IC 443",
    files: poses(frames),
    deviceImages: [`Stacked_${frames}.fit`],
    devicePoses: frames,
  } as unknown as DetectedTarget;
}
const night = (id: string, targets: DetectedTarget[]) =>
  ({ id, targets }) as unknown as DetectedSession;
const state = (stacks?: ReviewState["stacks"]) =>
  ({
    ticked: {},
    answers: {},
    places: {},
    shifts: {},
    filters: {},
    stacks,
  }) as ReviewState;

function drawn(element: ReturnType<typeof createElement>): string {
  return renderToStaticMarkup(
    createElement(
      harness.I18nProvider,
      { locale: "fr", onLocaleChange: () => {} },
      element,
    ),
  );
}

test("the row proposes the stacking, numbers without a separator", () => {
  const ic = target("ic", 1188);
  const session = night("n1", [ic]);
  const html = drawn(
    createElement(harness.StackAsk, {
      session,
      target: ic,
      several: false,
      state: state(),
      change: () => {},
    }),
  );
  assert.match(html, /Bruts et master/);
  assert.match(html, /role="radiogroup"/);
  assert.match(
    html,
    /aria-checked="true"[^>]*is-chosen[^>]*>.*?Empiler les FITS bruts \(1188 poses\)<\/button>/,
  );
  assert.match(
    html,
    /aria-checked="false"[^>]*>Envoyer le master, sans empiler<\/button>/,
  );
  // The other choice, once made, is the one ticked.
  const chosen = drawn(
    createElement(harness.StackAsk, {
      session,
      target: ic,
      several: false,
      state: state(chooseStack(undefined, session, ic, "device")),
      change: () => {},
    }),
  );
  assert.match(
    chosen,
    /aria-checked="true"[^>]*is-chosen[^>]*>.*?Envoyer le master, sans empiler<\/button>/,
  );
});

test("the line for all the nights shows from two targets that ask", () => {
  const one = {
    sessions: [night("n1", [target("a", 10)])],
  } as unknown as Proposal;
  assert.equal(
    drawn(
      createElement(harness.AllStackAsk, {
        proposal: one,
        state: state(),
        change: () => {},
      }),
    ),
    "",
  );
  const two = {
    sessions: [night("n1", [target("a", 10)]), night("n2", [target("b", 20)])],
  } as unknown as Proposal;
  const html = drawn(
    createElement(harness.AllStackAsk, {
      proposal: two,
      state: state(),
      change: () => {},
    }),
  );
  assert.match(
    html,
    /Pour toutes les nuits qui ont des FITS bruts et un master/,
  );
  assert.match(
    html,
    /aria-checked="true"[^>]*>.*?Empiler les FITS bruts<\/button>/,
  );
});
