import assert from "node:assert/strict";
import test from "node:test";

import type { DetectedSession, DetectedTarget, Proposal } from "./bridge.ts";
import {
  allChoice,
  asksSource,
  askingTargets,
  chooseAll,
  chooseStack,
  doneText,
  isFinalImage,
  kindChips,
  stackOf,
  withSourceChoices,
} from "./stackChoice.ts";

function target(partial: Partial<DetectedTarget>): DetectedTarget {
  return {
    key: "ic443",
    designation: "IC 443",
    files: [],
    deviceImages: [],
    ...partial,
  } as DetectedTarget;
}

function night(id: string, targets: DetectedTarget[]): DetectedSession {
  return { id, targets } as unknown as DetectedSession;
}

const poses = (count: number) =>
  Array.from({ length: count }, (_, i) => `Light_${i}.fit`);
const both = target({
  files: poses(720),
  deviceImages: ["Stacked_720_IC 443.fit"],
  devicePoses: 720,
});
const masterOnly = target({
  key: "m110",
  designation: "M110",
  deviceImages: ["Stacked_93_M110.fit"],
  devicePoses: 93,
});
const final = target({
  key: "m65",
  designation: "M65",
  deviceImages: ["M65.tiff"],
  devicePoses: 282,
});

const t = (key: string, values?: Record<string, string | number>) =>
  `${key}${values ? JSON.stringify(values) : ""}`;

test("a final image is told by its extension, case ignored", () => {
  assert.equal(isFinalImage("/x/M65.TIFF"), true);
  assert.equal(isFinalImage("C:\\x\\a.png"), true);
  assert.equal(isFinalImage("Stacked_1.fit"), false);
});

test("only a target with raw frames and a device image asks; the stacking is proposed", () => {
  assert.equal(asksSource(both), true);
  assert.equal(asksSource(masterOnly), false);
  assert.equal(asksSource(target({ files: poses(3) })), false);
  const session = night("n1", [both]);
  assert.equal(stackOf(undefined, session, both), "stack");
  assert.equal(
    stackOf(chooseStack(undefined, session, both, "device"), session, both),
    "device",
  );
});

test("the chips say what each target holds, without a thousands separator", () => {
  assert.deepEqual(kindChips(t, both), [
    'detect.kind.raw.other{"count":720}',
    'detect.kind.masterFrames.other{"count":720}',
  ]);
  assert.deepEqual(kindChips(t, masterOnly), [
    'detect.kind.masterOnly.other{"count":93}',
  ]);
  assert.deepEqual(kindChips(t, final), [
    'detect.kind.finalFrames.other{"count":282}',
  ]);
});

test("one raw frame is one pose, in the language's plural", () => {
  const one = target({ files: poses(1) });
  assert.deepEqual(kindChips(t, one, "fr"), ['detect.kind.raw.one{"count":1}']);
  assert.deepEqual(kindChips(t, one, "ja"), [
    'detect.kind.raw.other{"count":1}',
  ]);
});

test("a master that stacked more poses than the raw frames kept says so", () => {
  // The Seestar night of 29 Nov: 720 raw frames kept, 1203 poses stacked.
  const seestar = target({
    files: poses(720),
    deviceImages: ["Stacked_1203_IC 443.fit"],
    devicePoses: 1203,
  });
  assert.deepEqual(kindChips(t, seestar, "fr"), [
    'detect.kind.raw.other{"count":720}',
    'detect.kind.masterMore.other{"count":1203,"raw":720}',
  ]);
});

test("the answer drives what is sent: every target that asks carries its choice", () => {
  const n1 = night("n1", [both, masterOnly]);
  const other = { ...both, key: "ic443b" };
  const n2 = night("n2", [other]);
  const proposal = { sessions: [n1, n2] } as unknown as Proposal;
  assert.equal(askingTargets(proposal).length, 2);
  // Untouched: the stacking for each.
  const sent = withSourceChoices(proposal, undefined);
  assert.equal(sent.sessions[0].targets[0].sourceChoice, "stack");
  assert.equal(sent.sessions[0].targets[1].sourceChoice, undefined);
  // « Pour toutes les nuits »: then one row changed back.
  let stacks = chooseAll(proposal, undefined, "device");
  assert.equal(allChoice(proposal, stacks), "device");
  stacks = chooseStack(stacks, n2, other, "stack");
  assert.equal(allChoice(proposal, stacks), null);
  const mixed = withSourceChoices(proposal, stacks);
  assert.equal(mixed.sessions[0].targets[0].sourceChoice, "device");
  assert.equal(mixed.sessions[1].targets[0].sourceChoice, "stack");
  // Nothing asks: the proposal is sent as it is.
  const plain = {
    sessions: [night("n3", [masterOnly])],
  } as unknown as Proposal;
  assert.equal(withSourceChoices(plain, stacks), plain);
});

test("what will be done follows the choice", () => {
  assert.equal(
    doneText(t, both, "stack"),
    'detect.done.stackChosen{"count":720}',
  );
  assert.equal(doneText(t, both, "device"), "detect.done.fromDevice");
  assert.equal(doneText(t, masterOnly, "stack"), "detect.done.masterOnly");
  assert.equal(doneText(t, final, "stack"), "vespera.done.final");
  const rawAndFinal = target({ files: poses(10), deviceImages: ["a.tif"] });
  assert.equal(doneText(t, rawAndFinal, "device"), "vespera.done.final");
  assert.equal(
    doneText(t, target({ files: poses(4) }), "stack"),
    "detect.done.stack",
  );
});
