// « Détection automatique », step 1: the smart telescopes found before the
// detection. A Seestar or a DWARF plugged in over USB pre-fills the folder of
// the images; a Vespera is read over its Wi-Fi (joined, listed, copied into
// the working folder, then the computer goes back to its network); with
// nothing found the person chooses a folder. Pure TypeScript, tested under
// `node --test`; `screens/detect/FoldersStep.tsx` draws it and runs the
// commands.

import type {
  FoundDevice,
  RestoreOutcome,
  VesperaCopyProgress,
  VesperaFound,
  VesperaNetwork,
  VesperaObservation,
} from "./bridge";
import type { DetectWindowState } from "./detectFlow";

/** Where the reading of a Vespera stands. */
export type VesperaPhase =
  /** Its network is in range; « Se connecter à la Vespera ». */
  | "found"
  /** Astro Sync joins its network. */
  | "connecting"
  /** The system refused: the person joins it, then « Vérifier la connexion ». */
  | "manual"
  /** Connected: its observations are read. */
  | "listing"
  /** The observations, one tick each; « Copier et lire ». */
  | "list"
  /** The copy runs; « Arrêter la copie ». */
  | "copying"
  /** Back to the computer's network. */
  | "restoring";

export interface VesperaStage {
  /** Its network, `""` when the system hid the names and the person joined
   * it by hand (the window then says « Réseau Wi-Fi de la Vespera »). */
  ssid: string;
  phase: VesperaPhase;
  /** The network the computer was on before: the one it goes back to. */
  previous: string | null;
  observations: VesperaObservation[];
  /** The observations ticked, by name. */
  ticked: string[];
  /** Where they are copied (`<working folder>/vespera`). */
  folder: string | null;
  progress: VesperaCopyProgress | null;
  /** The Vespera went away during the copy: said, the copy tries again. */
  lost: boolean;
  /** What stopped the last gesture, said in the panel. */
  error: string | null;
}

export interface DeviceState {
  /** A search ran once: what it found plugged in is known. */
  searched: boolean;
  /** The devices plugged in are looked for (quick). */
  searching: boolean;
  /** The Wi-Fi is looked for (seconds on macOS): its line says it, the
   * devices plugged in are shown before. */
  wifiSearching: boolean;
  /** The system hid the names of the networks in range: a Vespera may be
   * there unseen, the person joins its network by hand then checks. */
  namesUnknown: boolean;
  /** « Vérifier la connexion » of that joining by hand runs. */
  handChecking: boolean;
  /** What that check said when no Vespera answered. */
  handError: string | null;
  /** The search asked `10.0.0.1` (the current network unknown or a
   * Vespera's) and a Vespera answered: the computer is on its network, the
   * Vespera is shown connected. */
  answering: boolean;
  /** macOS refused Astro Sync the local network: said with where to allow
   * it. */
  blocked: boolean;
  devices: FoundDevice[];
  vesperas: VesperaNetwork[];
  /** The network the computer is on. */
  current: string | null;
  /** The device whose folder « Vos images » reads. */
  picked: FoundDevice | null;
  /** « Choisir un autre dossier »: the person's own folder. */
  ownFolder: boolean;
  vespera: VesperaStage | null;
  /** After a copy from a Vespera: the way back to the network, said on the
   * review. */
  back: DeviceBack | null;
  /** The device the nights come from (« Seestar », « Vespera »): the line of
   * the review starts with it. */
  source: string | null;
}

export const NO_DEVICE: DeviceState = {
  searched: false,
  searching: false,
  wifiSearching: false,
  namesUnknown: false,
  handChecking: false,
  handError: null,
  answering: false,
  blocked: false,
  devices: [],
  vesperas: [],
  current: null,
  picked: null,
  ownFolder: false,
  vespera: null,
  back: null,
  source: null,
};

/** What step 1 shows. */
export type DeviceView =
  /** The first search, not answered yet. */
  | "searching"
  /** One device plugged in: its folder is read (P2). */
  | "usb"
  /** Several devices: each with its button. */
  | "choose"
  /** A Vespera being read (P2f to P2gc). */
  | "vespera"
  /** Nothing found (P2b). */
  | "none"
  /** « Choisir un autre dossier » (P2b without the notice). */
  | "folder";

export function deviceView(state: DeviceState): DeviceView {
  if (!state.searched) return "searching";
  if (state.vespera) return "vespera";
  if (state.picked) return "usb";
  if (state.ownFolder) return "folder";
  const count =
    state.devices.length +
    state.vesperas.length +
    (answeringUnlisted(state) ? 1 : 0);
  return count === 0 ? "none" : "choose";
}

/** A Vespera answered on the computer's network but no network of the list
 * is the one the computer is on (its name hidden): it gets its own card,
 * « Connectée ». */
export function answeringUnlisted(state: DeviceState): boolean {
  return (
    state.answering && !state.vesperas.some((network) => network.connected)
  );
}

/** The way back to the computer's network after a Vespera: done, failed
 * (« Reconnectez le Wi-Fi de cet ordinateur à votre réseau habituel
 * (Maison) »), or `unknown` when the network before was not known (its name
 * hidden by the system, or the Vespera joined by hand): the person
 * reconnects to their usual network. */
export type DeviceBack =
  | { kind: "restored"; network: string }
  | { kind: "failed"; network: string }
  | { kind: "unknown" };

/** What the core's way back means for the person: with nothing to go back
 * to, the computer stays on the Vespera's network, so they reconnect. */
export function wayBack(outcome: RestoreOutcome): DeviceBack {
  return outcome.kind === "nothing-to-restore" ? { kind: "unknown" } : outcome;
}

/** The name the window gives a Vespera: its network says no model. */
export const VESPERA_NAME = "Vespera";

export function vesperaStage(ssid: string): VesperaStage {
  return {
    ssid,
    phase: "found",
    previous: null,
    observations: [],
    ticked: [],
    folder: null,
    progress: null,
    lost: false,
    error: null,
  };
}

/** What a search found. One device alone is taken at once (its folder, or
 * its Wi-Fi); several are listed, each with its button. A person who chose
 * their own folder keeps it. */
export function afterSearch(
  state: DeviceState,
  devices: FoundDevice[],
  vesperas: VesperaNetwork[],
  current: string | null,
): DeviceState {
  const next: DeviceState = {
    ...state,
    searched: true,
    searching: false,
    wifiSearching: false,
    devices,
    vesperas,
    current,
  };
  if (state.ownFolder || state.vespera) return next;
  if (devices.length === 1 && vesperas.length === 0) {
    return pickDevice(next, devices[0]);
  }
  if (devices.length === 0 && vesperas.length === 1) {
    return pickVespera(next, vesperas[0].ssid);
  }
  // The device read before is gone, or there are several now: listed.
  return { ...next, picked: null, source: null };
}

/** The devices plugged in answered (before the Wi-Fi, which takes
 * seconds): one device alone is taken at once; a Vespera alone is taken
 * only once the Wi-Fi has answered too. */
export function afterUsb(
  state: DeviceState,
  devices: FoundDevice[],
): DeviceState {
  const next: DeviceState = {
    ...state,
    searched: true,
    searching: false,
    devices,
  };
  if (state.ownFolder || state.vespera) return next;
  if (devices.length === 1) return pickDevice(next, devices[0]);
  if (!next.wifiSearching && devices.length === 0 && next.answering)
    return vesperaByHand(next);
  if (!next.wifiSearching && devices.length === 0 && next.vesperas.length === 1)
    return pickVespera(next, next.vesperas[0].ssid);
  return { ...next, picked: null, source: null };
}

/** The Wi-Fi answered: its Vespera networks are listed beside the devices
 * plugged in; a Vespera alone, with nothing plugged in, is taken. A device
 * already read stays read (the Vespera is offered beside it). A Vespera that
 * answered on the computer's network is connected: with nothing plugged in,
 * its observations are read at once (`phase: "listing"`). */
export function afterWifi(
  state: DeviceState,
  found: VesperaFound,
): DeviceState {
  const next: DeviceState = {
    ...state,
    wifiSearching: false,
    vesperas: found.networks,
    current: found.current,
    namesUnknown: found.namesUnknown === true,
    answering: found.answering === true,
    blocked: found.localNetworkBlocked === true,
  };
  if (state.ownFolder || state.vespera || state.picked || state.searching)
    return next;
  if (!state.searched) return next;
  if (state.devices.length === 0 && next.answering) return vesperaByHand(next);
  if (state.devices.length === 0 && found.networks.length === 1)
    return pickVespera(next, found.networks[0].ssid);
  return next;
}

/** Whether a Wi-Fi network is a Vespera's (the core's `is_vespera_network`):
 * its name starts with `vespera`, case ignored. */
export function isVesperaNetwork(ssid: string | null | undefined): boolean {
  return /^vespera/i.test((ssid ?? "").trim());
}

/** The person joined the Vespera's network by hand and a Vespera answered:
 * its observations are read. Its network is named when the system says it;
 * the network to go back to is the one the computer was on before, when it
 * was not a Vespera's. */
export function vesperaByHand(state: DeviceState): DeviceState {
  const on = isVesperaNetwork(state.current) ? state.current! : "";
  const next = pickVespera(
    { ...state, handChecking: false, handError: null, blocked: false },
    on,
  );
  return withVespera(next, (stage) => ({
    ...stage,
    phase: "listing",
    previous: on ? null : state.current,
  }));
}

/** « Vos images » reads the device's folder, « Les darks » its own darks
 * (the Seestar's `darklibrary/`); darks pre-filled by another device are
 * replaced, darks the person chose are kept. */
export function choicesForDevice(
  choices: DetectWindowState,
  picked: FoundDevice,
  devices: FoundDevice[],
): DetectWindowState {
  const fromDevice = (folder: string | null) =>
    folder !== null && devices.some((device) => device.darks === folder);
  return {
    ...choices,
    fits: picked.folder,
    darks:
      choices.darks !== null && !fromDevice(choices.darks)
        ? choices.darks
        : (picked.darks ?? null),
    copies: [],
  };
}

/** « Choisir un autre dossier » after a device: its folder and its darks
 * leave « Vos images » and « Les darks ». */
export function choicesWithoutDevice(
  choices: DetectWindowState,
  devices: FoundDevice[],
): DetectWindowState {
  const fromDevice = (folder: string | null) =>
    folder !== null &&
    devices.some((device) => device.darks === folder || device.folder === folder);
  return {
    ...choices,
    fits: null,
    darks: fromDevice(choices.darks) ? null : choices.darks,
    copies: [],
  };
}

export function pickDevice(
  state: DeviceState,
  device: FoundDevice,
): DeviceState {
  return {
    ...state,
    picked: device,
    ownFolder: false,
    vespera: null,
    source: device.name,
  };
}

export function pickVespera(state: DeviceState, ssid: string): DeviceState {
  return {
    ...state,
    picked: null,
    ownFolder: false,
    vespera: vesperaStage(ssid),
    source: VESPERA_NAME,
  };
}

/** « Choisir un autre dossier ». */
export function chooseOwnFolder(state: DeviceState): DeviceState {
  return {
    ...state,
    picked: null,
    vespera: null,
    ownFolder: true,
    source: null,
  };
}

/** The Vespera's stage changed (no-op without one). */
export function withVespera(
  state: DeviceState,
  change: (stage: VesperaStage) => VesperaStage,
): DeviceState {
  return state.vespera ? { ...state, vespera: change(state.vespera) } : state;
}

/** The observations listed: the new ones and the ones partly copied are
 * ticked; the ones a reading before copied whole are not (and stay
 * recopiable). */
export function listed(
  stage: VesperaStage,
  observations: VesperaObservation[],
  folder: string,
): VesperaStage {
  return {
    ...stage,
    phase: "list",
    observations,
    folder,
    ticked: observations
      .filter((observation) => observation.copied !== "copied")
      .map((observation) => observation.name),
    error: null,
  };
}

export function toggleObservation(
  stage: VesperaStage,
  name: string,
): VesperaStage {
  const ticked = stage.ticked.includes(name)
    ? stage.ticked.filter((item) => item !== name)
    : [...stage.ticked, name];
  return { ...stage, ticked };
}

/** « Tout cocher » when some are not ticked, « Tout décocher » when all
 * are. */
export function allTicked(stage: VesperaStage): boolean {
  return (
    stage.observations.length > 0 &&
    stage.observations.every((observation) =>
      stage.ticked.includes(observation.name),
    )
  );
}

/** « Tout cocher » / « Tout décocher »: one gesture that flips the list. */
export function toggleAll(stage: VesperaStage): VesperaStage {
  return {
    ...stage,
    ticked: allTicked(stage)
      ? []
      : stage.observations.map((observation) => observation.name),
  };
}

/** The observations « Copier et lire » copies, in the list's order. */
export function tickedObservations(stage: VesperaStage): VesperaObservation[] {
  return stage.observations.filter((observation) =>
    stage.ticked.includes(observation.name),
  );
}

/** The bar of the copy, 0 to 100. */
export function copyPercent(progress: VesperaCopyProgress | null): number {
  if (!progress || !(progress.bytesTotal > 0)) return 0;
  return Math.min(
    100,
    Math.round((progress.bytesDone / progress.bytesTotal) * 100),
  );
}

/** Megabytes, whole, for « 38 sur 140 Mo ». */
export function megabytes(bytes: number): number {
  return Math.round(bytes / 1_000_000);
}

/** `2026-05-14` read as a local date (no time zone shift). */
export function observationDate(date: string | null): Date | null {
  if (!date || !/^\d{4}-\d{2}-\d{2}$/.test(date)) return null;
  const [y, m, d] = date.split("-").map(Number);
  return new Date(y, m - 1, d);
}

type Translate = (
  key: string,
  values?: Record<string, string | number>,
) => string;

/** The title and the line of step 1 before the reading. */
export function deviceHead(
  t: Translate,
  state: DeviceState,
  locale = "en",
): { title: string; line: string } {
  const view = deviceView(state);
  const kinds = t("detect.lead.kinds");
  switch (view) {
    case "searching":
      return { title: t("device.title.searching"), line: kinds };
    case "usb":
      return {
        title: t("device.title", {
          device: state.picked!.name,
          volume: state.picked!.volume,
        }),
        line: kinds,
      };
    case "choose":
      return { title: t("device.title.several"), line: kinds };
    case "none":
    case "folder":
      return { title: t("detect.pickTitle"), line: kinds };
    case "vespera": {
      const stage = state.vespera!;
      if (stage.phase === "copying" || stage.phase === "restoring")
        return {
          title: t("vespera.copying", { device: VESPERA_NAME }),
          line: t("vespera.copyingLine"),
        };
      if (stage.phase === "list" || stage.phase === "listing")
        return {
          title: t("vespera.title.connected", { device: VESPERA_NAME }),
          line:
            stage.phase === "list"
              ? t(
                  `vespera.lead.list.${new Intl.PluralRules(locale).select(stage.observations.length) === "one" ? "one" : "other"}`,
                  { count: stage.observations.length },
                )
              : t("vespera.lead.found"),
        };
      return {
        title: t("vespera.title.found", { device: VESPERA_NAME }),
        line: t("vespera.lead.found"),
      };
    }
  }
}
