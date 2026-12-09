// The gestures of step 1 that touch a device: the search of the smart
// telescopes plugged in, the choice of one, and the reading of a Vespera over
// its Wi-Fi (join its network, list its observations, copy the ones ticked,
// go back to the computer's network). They live with the import
// (`ImportProvider`): leaving the page during a copy does not lose it.

import {
  isCommandError,
  localWorkCancel,
  onVesperaCopy,
  smartDevicesFind,
  vesperaCheck,
  vesperaConnect,
  vesperaCopy,
  vesperaFind,
  vesperaList,
  vesperaRestore,
  type FoundDevice,
  type VesperaCheck,
} from "../lib/bridge";
import { EMPTY_DETECT_WINDOW, type DetectWindowState } from "../lib/detectFlow";
import {
  afterUsb,
  afterWifi,
  chooseOwnFolder,
  choicesForDevice,
  choicesWithoutDevice,
  listed,
  pickDevice,
  pickVespera,
  tickedObservations,
  toggleAll,
  toggleObservation,
  vesperaByHand,
  wayBack,
  withVespera,
  type DeviceBack,
  type DeviceState,
  type VesperaStage,
} from "../lib/deviceFlow";
import type { ImportState } from "../lib/importFlow";

export interface DeviceActions {
  /** « Chercher à nouveau » (and the first search of the step). */
  search: () => void;
  /** A device of the list: its folder becomes « Vos images ». */
  pick: (device: FoundDevice) => void;
  /** A Vespera of the list. */
  pickVespera: (ssid: string) => void;
  /** « Choisir un autre dossier »: back to the computer's network first when
   * a Vespera was joined. */
  ownFolder: () => void;
  /** « Se connecter à la Vespera ». */
  connect: () => void;
  /** « Vérifier la connexion », after the person joined it themselves. */
  check: () => void;
  /** « Vérifier la connexion » when the system hid the names of the
   * networks: the person joined the Vespera's network by hand. */
  checkByHand: () => void;
  /** The Vespera that answered on the computer's network during the search:
   * its observations are read. */
  readConnected: () => void;
  /** « Lire à nouveau »: the observations read again. */
  list: () => void;
  toggle: (name: string) => void;
  /** « Tout cocher » / « Tout décocher ». */
  toggleAll: () => void;
  /** « Copier et lire »: copy, go back to the network, then the detection. */
  copy: () => void;
  /** « Arrêter la copie ». */
  stopCopy: () => void;
  /** The page is left for good: back to the computer's network. */
  release: () => void;
}

/** Words the actions need, read when they run. */
export interface DeviceWords {
  error: (caught: unknown) => string;
  t: (key: string, values?: Record<string, string | number>) => string;
}

/** A Vespera whose network the computer is on (joined by Astro Sync or by
 * the person). */
function joined(stage: VesperaStage | null): boolean {
  return (
    stage !== null &&
    (stage.phase === "listing" ||
      stage.phase === "list" ||
      stage.phase === "copying")
  );
}

export function makeDeviceActions(options: {
  state: () => ImportState;
  change: (change: (device: DeviceState) => DeviceState) => void;
  setChoices: (choices: DetectWindowState) => void;
  startScan: (choices: DetectWindowState) => void;
  words: () => DeviceWords;
}): DeviceActions {
  const { state, change, setChoices, startScan, words } = options;
  const device = () => state().device;
  const stage = (update: (stage: VesperaStage) => VesperaStage) =>
    change((current) => withVespera(current, update));
  // A search answered after a newer one began is dropped.
  let searches = 0;

  /** « Vos images » reads the device's folder (a choice of the person's own
   * folder is never replaced). */
  const useFolderOf = (next: DeviceState) => {
    if (!next.picked) return;
    setChoices(choicesForDevice(state().choices, next.picked, next.devices));
  };

  const restore = async (previous: string | null): Promise<DeviceBack> => {
    try {
      return wayBack(await vesperaRestore(previous));
    } catch {
      return previous ? { kind: "failed", network: previous } : { kind: "unknown" };
    }
  };

  /** What a check found that is not the Vespera: not there yet, or macOS
   * refusing the local network. */
  const notOn = (answer: VesperaCheck, absent: string): string =>
    answer === "blocked"
      ? words().t("errors.local_network_blocked")
      : absent;

  /** A Vespera that answered during the search, taken at once: read. */
  const listIfJoined = (before: DeviceState, after: DeviceState) => {
    if (after.vespera?.phase === "listing" && before.vespera?.phase !== "listing")
      list();
  };

  const list = () => {
    stage((current) => ({ ...current, phase: "listing", error: null }));
    void vesperaList()
      .then((listing) =>
        stage((current) =>
          listed(current, listing.observations, listing.folder),
        ),
      )
      .catch((caught) =>
        stage((current) => ({
          ...current,
          phase: "list",
          observations: [],
          ticked: [],
          error: words().error(caught),
        })),
      );
  };

  const leaveVespera = () => {
    const current = device().vespera;
    // A copy running keeps the network: it goes back by itself at its end.
    if (!joined(current) || current!.phase === "copying") return;
    const previous = current!.previous;
    void restore(previous).then((back) =>
      change((now) => ({
        ...withVespera(now, (stage) => ({ ...stage, phase: "found" })),
        back,
      })),
    );
  };

  return {
    search() {
      const mine = ++searches;
      change((current) => ({
        ...current,
        searching: true,
        wifiSearching: true,
        handError: null,
      }));
      // The devices plugged in are shown at once; the Wi-Fi (seconds on
      // macOS) comes after, with its own line.
      void smartDevicesFind()
        .catch(() => [])
        .then((devices) => {
          if (mine !== searches) return;
          const before = device();
          const next = afterUsb(before, devices);
          change(() => next);
          useFolderOf(next);
          listIfJoined(before, next);
        });
      void vesperaFind()
        .catch(() => ({ networks: [], current: null, namesUnknown: false }))
        .then((found) => {
          if (mine !== searches) return;
          const before = device();
          const next = afterWifi(before, found);
          change(() => next);
          listIfJoined(before, next);
        });
    },
    pick(found) {
      const next = pickDevice(device(), found);
      change(() => next);
      useFolderOf(next);
    },
    pickVespera(ssid) {
      change((current) => pickVespera(current, ssid));
    },
    ownFolder() {
      leaveVespera();
      const wasDevice = device().picked !== null;
      change((current) => chooseOwnFolder(current));
      const choices = state().choices;
      // The device's folder, its darks or the Vespera's copies are not the
      // person's.
      if (wasDevice || choices.copies.length > 0)
        setChoices(choicesWithoutDevice(choices, device().devices));
    },
    connect() {
      const current = device().vespera;
      if (!current) return;
      // Its network unnamed (joined by hand): the person joins it again.
      if (!current.ssid) {
        stage((now) => ({ ...now, phase: "manual", error: null }));
        return;
      }
      stage((now) => ({ ...now, phase: "connecting", error: null }));
      // The network the computer is on is remembered by the core before it
      // switches: `previous` is where it goes back.
      void vesperaConnect(current.ssid)
        .then((answer) => {
          stage((now) => ({
            ...now,
            previous: answer.previous,
            phase: answer.kind === "connected" ? "listing" : "manual",
          }));
          if (answer.kind === "connected") list();
        })
        .catch((caught) =>
          stage((now) => ({
            ...now,
            phase: "manual",
            previous: now.previous ?? device().current,
            error: words().error(caught),
          })),
        );
    },
    check() {
      const current = device().vespera;
      if (!current) return;
      void vesperaCheck(current.ssid || null)
        .catch((): VesperaCheck => "absent")
        .then((answer) => {
          if (answer === "on") {
            list();
          } else {
            stage((now) => ({
              ...now,
              error: notOn(
                answer,
                now.ssid
                  ? words().t("vespera.manual.notYet", { network: now.ssid })
                  : words().t("vespera.hidden.notYet"),
              ),
            }));
          }
        });
    },
    checkByHand() {
      change((current) => ({ ...current, handChecking: true, handError: null }));
      void vesperaCheck(null)
        .catch((): VesperaCheck => "absent")
        .then((answer) => {
          if (answer === "on") {
            change((current) => vesperaByHand(current));
            list();
          } else {
            change((current) => ({
              ...current,
              handChecking: false,
              handError: notOn(answer, words().t("vespera.hidden.notYet")),
            }));
          }
        });
    },
    readConnected() {
      change((current) => vesperaByHand(current));
      list();
    },
    list,
    toggle(name) {
      stage((current) => toggleObservation(current, name));
    },
    toggleAll() {
      stage((current) => toggleAll(current));
    },
    copy() {
      const current = device().vespera;
      if (!current || current.phase !== "list") return;
      const chosen = tickedObservations(current);
      if (chosen.length === 0) return;
      stage((now) => ({
        ...now,
        phase: "copying",
        progress: null,
        lost: false,
        error: null,
      }));
      void (async () => {
        const off = await onVesperaCopy((progress) =>
          stage((now) => ({ ...now, progress, lost: progress.lost })),
        ).catch(() => () => undefined);
        try {
          const outcome = await vesperaCopy(chosen);
          stage((now) => ({ ...now, phase: "restoring" }));
          const back = await restore(current.previous);
          // The copies are read as « Vos images »; the detection starts.
          const choices: DetectWindowState = {
            ...EMPTY_DETECT_WINDOW,
            copies: outcome.folders,
          };
          change((now) => ({
            // Back on the computer's network: listing again reconnects.
            ...withVespera(now, (s) => ({ ...s, phase: "found" })),
            back,
          }));
          setChoices(choices);
          startScan(choices);
        } catch (caught) {
          const cancelled =
            isCommandError(caught) && caught.code === "cancelled";
          stage((now) => ({ ...now, phase: "restoring" }));
          const back = await restore(current.previous);
          change((now) => ({
            ...withVespera(now, (s) => ({
              ...s,
              // Back on the computer's network: « Copier et lire » again
              // reconnects and resumes what is partly copied.
              phase: "found",
              progress: null,
              error: cancelled ? null : words().error(caught),
            })),
            back,
          }));
        } finally {
          off();
        }
      })();
    },
    stopCopy() {
      void localWorkCancel().catch(() => undefined);
    },
    release() {
      leaveVespera();
    },
  };
}
