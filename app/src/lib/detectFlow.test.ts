import assert from "node:assert/strict";
import test from "node:test";

import {
  EMPTY_DETECT_WINDOW,
  buildRequest,
  isCancelled,
  isEngineError,
  scanPercent,
  windowReady,
  withFolder,
} from "./detectFlow.ts";

test("the window starts empty with the sub-folders ticked", () => {
  assert.equal(EMPTY_DETECT_WINDOW.subfolders, true);
  assert.equal(windowReady(EMPTY_DETECT_WINDOW), false);
});

test("« Vos images » is required, even when the optional folders are chosen", () => {
  let state = withFolder(EMPTY_DETECT_WINDOW, "darks", "/d");
  state = withFolder(state, "logs", "/l");
  assert.equal(windowReady(state), false);
  state = withFolder(state, "fits", "/f");
  assert.equal(windowReady(state), true);
  assert.equal(windowReady(withFolder(state, "fits", null)), false);
  // The copies of a Vespera are images to read too.
  assert.equal(
    windowReady({ ...EMPTY_DETECT_WINDOW, copies: ["/w/vespera/m65"] }),
    true,
  );
});

test("the request carries each calibration folder with its type, and the copies as images", () => {
  let state = withFolder(EMPTY_DETECT_WINDOW, "fits", "/f");
  state = withFolder(state, "darks", "/d");
  state = withFolder(state, "flats", "/fl");
  state = withFolder(state, "darkFlats", "/df");
  state = withFolder(state, "bias", "/b");
  state = withFolder(state, "logs", "/l");
  assert.deepEqual(buildRequest({ ...state, copies: ["/c1"] }), {
    fits: ["/f", "/c1"],
    calibration: [],
    darks: ["/d"],
    flats: ["/fl"],
    darkFlats: ["/df"],
    bias: ["/b"],
    logs: ["/l"],
    subfolders: true,
  });
  assert.equal(buildRequest({ ...state, subfolders: false }).subfolders, false);
  assert.deepEqual(buildRequest(EMPTY_DETECT_WINDOW).darks, []);
});

test("the bar follows the files read and stays empty without a total", () => {
  assert.equal(scanPercent(482, 1423), 34);
  assert.equal(scanPercent(0, 0), 0);
  assert.equal(scanPercent(5, 0), 0);
  assert.equal(scanPercent(9, 3), 100);
});

test("the engine's errors are told apart from a cancellation", () => {
  assert.equal(isEngineError("no_fits_folder"), true);
  assert.equal(isEngineError("folder_missing"), true);
  assert.equal(isEngineError("cancelled"), false);
  assert.equal(isCancelled("cancelled"), true);
});

test("the step opens empty, the last folder offered; a device's folder is not kept as yours", async () => {
  const { windowFromLast, lastFoldersOf, lastImagesFolder, foundLines } =
    await import("./detectFlow.ts");
  const last = { fits: "/a", logs: "/l", sessionFits: "/s" };
  const opened = windowFromLast(last);
  assert.equal(opened.fits, null);
  assert.equal(lastImagesFolder(last), "/a");
  const chosen = { ...opened, fits: "/b", logs: "/l2" };
  assert.deepEqual(lastFoldersOf(chosen, last), {
    sessionFits: "/s",
    fits: "/b",
    logs: "/l2",
  });
  assert.deepEqual(lastFoldersOf(chosen, last, true), last);
  const t = (key: string, values?: Record<string, string | number>) =>
    `${key}${values ? JSON.stringify(values) : ""}`;
  const plural = (key: string, count: number) => `${key}:${count}`;
  assert.equal(foundLines(t, plural, null), null);
  const lines = foundLines(t, plural, {
    nights: 5,
    targets: 3,
    places: 1,
    instruments: 1,
    lights: 9,
    calibrationFiles: 214,
    calibrationSets: 9,
    calibrationKinds: ["dark", "bias"],
    logFiles: 0,
    logKinds: [],
    toSolve: 1,
  })!;
  assert.match(lines.found, /detect.nights:5/);
  assert.match(
    lines.files!,
    /detect.scan.files:214.*detect.scan.kind.dark, detect.scan.kind.bias/,
  );
  assert.equal(lines.solving, "detect.scan.solving:1");
});
