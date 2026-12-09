import assert from "node:assert/strict";
import test from "node:test";

import type { FoundDevice, VesperaObservation } from "./bridge.ts";
import { EMPTY_DETECT_WINDOW } from "./detectFlow.ts";
import {
  NO_DEVICE,
  afterSearch,
  allTicked,
  answeringUnlisted,
  toggleAll,
  wayBack,
  afterUsb,
  afterWifi,
  chooseOwnFolder,
  choicesForDevice,
  choicesWithoutDevice,
  isVesperaNetwork,
  vesperaByHand,
  copyPercent,
  deviceHead,
  deviceView,
  listed,
  megabytes,
  pickDevice,
  tickedObservations,
  toggleObservation,
  vesperaStage,
} from "./deviceFlow.ts";

const seestar: FoundDevice = {
  kind: "seestar",
  name: "Seestar",
  volume: "Seestar",
  volumePath: "/media/astro/Seestar",
  folder: "/media/astro/Seestar/MyWorks",
  folderName: "MyWorks",
};
const dwarf: FoundDevice = {
  kind: "dwarf",
  name: "DWARF",
  volume: "DWARF",
  volumePath: "E:\\",
  folder: "E:\\Astronomy",
  folderName: "Astronomy",
};

function observation(
  name: string,
  copied: VesperaObservation["copied"] = "new",
): VesperaObservation {
  return {
    name,
    remoteDir: `/${name}`,
    date: "2026-05-14",
    target: "M65",
    files: [],
    bytes: 0,
    hasFinalImage: true,
    hasFits: false,
    fitsCount: 0,
    copied,
  };
}

const t = (key: string, values?: Record<string, string | number>) =>
  `${key}${values ? JSON.stringify(values) : ""}`;

test("before the first answer the step waits; nothing found asks for a folder", () => {
  assert.equal(deviceView(NO_DEVICE), "searching");
  const none = afterSearch(NO_DEVICE, [], [], "Home");
  assert.equal(deviceView(none), "none");
  assert.equal(none.current, "Home");
  assert.equal(deviceHead(t, none).title, "detect.pickTitle");
});

test("one device plugged in is taken at once: its folder, its name in the title", () => {
  const found = afterSearch(NO_DEVICE, [seestar], [], null);
  assert.equal(deviceView(found), "usb");
  assert.equal(found.picked, seestar);
  assert.equal(found.source, "Seestar");
  assert.match(deviceHead(t, found).title, /device\.title.*"volume":"Seestar"/);
});

test("several devices are listed, each one chosen by its own button", () => {
  const found = afterSearch(
    NO_DEVICE,
    [seestar, dwarf],
    [{ ssid: "vespera-4f2a", connected: false }],
    null,
  );
  assert.equal(deviceView(found), "choose");
  assert.equal(found.picked, null);
  const picked = pickDevice(found, dwarf);
  assert.equal(deviceView(picked), "usb");
  assert.equal(picked.picked, dwarf);
});

test("one Vespera in range opens its panel; « Choisir un autre dossier » leaves it", () => {
  const found = afterSearch(
    NO_DEVICE,
    [],
    [{ ssid: "vespera-4f2a", connected: false }],
    "Home",
  );
  assert.equal(deviceView(found), "vespera");
  assert.equal(found.vespera?.ssid, "vespera-4f2a");
  assert.equal(found.vespera?.phase, "found");
  const own = chooseOwnFolder(found);
  assert.equal(deviceView(own), "folder");
  // A search again keeps the person's own folder.
  assert.equal(deviceView(afterSearch(own, [seestar], [], null)), "folder");
});

test("observations copied before are unticked and recopiable; partial ones are ticked", () => {
  const stage = listed(
    vesperaStage("vespera-4f2a"),
    [observation("a"), observation("b", "copied"), observation("c", "partial")],
    "/work/vespera",
  );
  assert.equal(stage.phase, "list");
  assert.deepEqual(stage.ticked, ["a", "c"]);
  const again = toggleObservation(stage, "b");
  assert.deepEqual(
    tickedObservations(again).map((item) => item.name),
    ["a", "b", "c"],
  );
  assert.deepEqual(toggleObservation(again, "a").ticked, ["c", "b"]);
});

test("the copy's bar and its sizes, without a thousands separator", () => {
  assert.equal(copyPercent(null), 0);
  const progress = {
    observation: "a",
    file: "x",
    filesDone: 2,
    filesTotal: 7,
    bytesDone: 38_000_000,
    bytesTotal: 140_000_000,
    lost: false,
    finishedObservations: [],
  };
  assert.equal(copyPercent(progress), 27);
  assert.equal(megabytes(1_188_000_000), 1188);
});

const searching = {
  ...NO_DEVICE,
  searching: true,
  wifiSearching: true,
};

test("the devices plugged in are shown before the Wi-Fi answers", () => {
  const usb = afterUsb(searching, [seestar]);
  assert.equal(deviceView(usb), "usb", "no wait for the Wi-Fi");
  assert.equal(usb.wifiSearching, true, "the Wi-Fi line still waits");
  const both = afterWifi(usb, {
    networks: [{ ssid: "vespera-4f2a", connected: false }],
    current: "Home",
    namesUnknown: false,
  });
  assert.equal(both.picked, seestar, "the device read stays read");
  assert.equal(both.vesperas.length, 1, "the Vespera is offered beside it");
  assert.equal(both.wifiSearching, false);
});

test("a Vespera alone is taken once both answers are in, whatever their order", () => {
  const found = {
    networks: [{ ssid: "vespera-4f2a", connected: false }],
    current: "Home",
    namesUnknown: false,
  };
  const usbFirst = afterWifi(afterUsb(searching, []), found);
  assert.equal(usbFirst.vespera?.ssid, "vespera-4f2a");
  const wifiFirst = afterUsb(afterWifi(searching, found), []);
  assert.equal(wifiFirst.vespera?.ssid, "vespera-4f2a");
  // Nothing plugged in yet: the Wi-Fi alone does not end the waiting.
  assert.equal(deviceView(afterWifi(searching, found)), "searching");
});

test("hidden network names are kept: the step offers to join the Vespera by hand", () => {
  const state = afterWifi(afterUsb(searching, []), {
    networks: [],
    current: "Home",
    namesUnknown: true,
  });
  assert.equal(deviceView(state), "none");
  assert.equal(state.namesUnknown, true);
  const joined = vesperaByHand({ ...state, handChecking: true });
  assert.equal(deviceView(joined), "vespera");
  assert.equal(joined.vespera?.ssid, "", "its name is unknown");
  assert.equal(joined.vespera?.phase, "listing");
  assert.equal(joined.vespera?.previous, "Home", "back to the home network");
  assert.equal(joined.handChecking, false);
  // The system names the Vespera's network: kept, nothing to go back to.
  const named = vesperaByHand({ ...state, current: "Vespera2_b1" });
  assert.equal(named.vespera?.ssid, "Vespera2_b1");
  assert.equal(named.vespera?.previous, null);
  assert.equal(isVesperaNetwork("VESPERA-1"), true);
  assert.equal(isVesperaNetwork("Home"), false);
  assert.equal(isVesperaNetwork(null), false);
});

test("the Seestar's darklibrary fills « Les darks », the person's darks are kept", () => {
  const withDarks: FoundDevice = {
    ...seestar,
    darks: "/media/astro/Seestar/darklibrary",
  };
  const devices = [withDarks, dwarf];
  const first = choicesForDevice(EMPTY_DETECT_WINDOW, withDarks, devices);
  assert.equal(first.fits, "/media/astro/Seestar/MyWorks");
  assert.equal(first.darks, "/media/astro/Seestar/darklibrary");
  // The DWARF next: the Seestar's darks leave with it.
  const next = choicesForDevice(first, dwarf, devices);
  assert.equal(next.fits, "E:\\Astronomy");
  assert.equal(next.darks, null);
  // Darks the person chose stay.
  const mine = { ...EMPTY_DETECT_WINDOW, darks: "/home/darks" };
  assert.equal(choicesForDevice(mine, dwarf, devices).darks, "/home/darks");
  assert.equal(choicesForDevice(mine, withDarks, devices).darks, "/home/darks");
  // « Choisir un autre dossier »: the device's folder and darks leave.
  const own = choicesWithoutDevice(first, devices);
  assert.equal(own.fits, null);
  assert.equal(own.darks, null);
  assert.equal(choicesWithoutDevice(mine, devices).darks, "/home/darks");
});

test("a Vespera that answers during the search is shown connected and read at once", () => {
  const answering = {
    networks: [],
    current: null,
    namesUnknown: true,
    answering: true,
  };
  // Nothing plugged in: read at once, whatever the order of the answers.
  const usbFirst = afterWifi(afterUsb(searching, []), answering);
  assert.equal(deviceView(usbFirst), "vespera");
  assert.equal(usbFirst.vespera?.phase, "listing", "no « Vérifier la connexion »");
  assert.equal(usbFirst.vespera?.ssid, "");
  assert.equal(usbFirst.vespera?.previous, null);
  const wifiFirst = afterUsb(afterWifi(searching, answering), []);
  assert.equal(wifiFirst.vespera?.phase, "listing");
  // A device plugged in stays read; the Vespera gets its own card, connected.
  const beside = afterWifi(afterUsb(searching, [seestar]), answering);
  assert.equal(beside.picked, seestar);
  assert.equal(beside.vespera, null);
  assert.equal(answeringUnlisted(beside), true);
  const two = afterWifi(afterUsb(searching, [seestar, dwarf]), answering);
  assert.equal(deviceView(two), "choose");
  assert.equal(answeringUnlisted(two), true);
  // Its network named and listed as the current one: that card says it.
  const named = afterWifi(afterUsb(searching, [seestar, dwarf]), {
    ...answering,
    networks: [{ ssid: "Vespera2_b1", connected: true }],
    current: "Vespera2_b1",
    namesUnknown: false,
  });
  assert.equal(answeringUnlisted(named), false);
  // Nobody answered: as before, the person joins it by hand.
  const silent = afterWifi(afterUsb(searching, []), {
    ...answering,
    answering: false,
  });
  assert.equal(deviceView(silent), "none");
  assert.equal(silent.answering, false);
});

test("macOS refusing the local network is kept for the Wi-Fi line", () => {
  const state = afterWifi(afterUsb(searching, []), {
    networks: [],
    current: null,
    namesUnknown: true,
    localNetworkBlocked: true,
  });
  assert.equal(state.blocked, true);
  assert.equal(deviceView(state), "none");
  assert.equal(vesperaByHand(state).blocked, false, "answered later: gone");
});

test("« Tout cocher » ticks every observation, « Tout décocher » none", () => {
  const stage = listed(
    vesperaStage("vespera-4f2a"),
    [observation("a"), observation("b", "copied"), observation("c")],
    "/work/vespera",
  );
  assert.equal(allTicked(stage), false, "the one copied before is not ticked");
  const all = toggleAll(stage);
  assert.deepEqual(all.ticked, ["a", "b", "c"]);
  assert.equal(allTicked(all), true);
  const none = toggleAll(all);
  assert.deepEqual(none.ticked, []);
  assert.equal(allTicked(none), false);
  assert.equal(allTicked(listed(vesperaStage("v"), [], "/work")), false);
});

test("with no network to go back to, the person reconnects to their usual one", () => {
  assert.deepEqual(wayBack({ kind: "nothing-to-restore" }), { kind: "unknown" });
  assert.deepEqual(wayBack({ kind: "failed", network: "Home" }), {
    kind: "failed",
    network: "Home",
  });
  assert.deepEqual(wayBack({ kind: "restored", network: "Home" }), {
    kind: "restored",
    network: "Home",
  });
});
