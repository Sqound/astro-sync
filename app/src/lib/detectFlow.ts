import type { DetectRequest, FoundSoFar, LastFolders } from "./bridge";

/** The locations of « Détecter les sessions »: « Vos images » (raw FITS, the
 * device's master FITS or a final image) is the one needed; under
 * « Facultatif », a folder per calibration type and the logs. */
export type DetectSlot =
  "fits" | "darks" | "flats" | "darkFlats" | "bias" | "logs";

/** « Facultatif », always shown, in its order. */
export const OPTIONAL_SLOTS: readonly DetectSlot[] = [
  "darks",
  "flats",
  "darkFlats",
  "bias",
  "logs",
];

export const DETECT_SLOTS: readonly DetectSlot[] = ["fits", ...OPTIONAL_SLOTS];

/** What the step keeps: a folder or nothing per location, the folders copied
 * from a Vespera (read as images too), and the ticked « Lire aussi les
 * sous-dossiers » (ticked from the start). */
export interface DetectWindowState {
  fits: string | null;
  darks: string | null;
  flats: string | null;
  darkFlats: string | null;
  bias: string | null;
  logs: string | null;
  /** The observations copied from a Vespera into the working folder. */
  copies: string[];
  subfolders: boolean;
}

export const EMPTY_DETECT_WINDOW: DetectWindowState = {
  fits: null,
  darks: null,
  flats: null,
  darkFlats: null,
  bias: null,
  logs: null,
  copies: [],
  subfolders: true,
};

/** « Lancer la détection » needs images to read: the folder of « Vos
 * images » or copies of a Vespera (a night is born of images). */
export function windowReady(state: DetectWindowState): boolean {
  return Boolean(state.fits) || state.copies.length > 0;
}

/** The location's folder chosen, replaced or removed. */
export function withFolder(
  state: DetectWindowState,
  slot: DetectSlot,
  folder: string | null,
): DetectWindowState {
  return { ...state, [slot]: folder };
}

const one = (folder: string | null): string[] => (folder ? [folder] : []);

/** The request of the engine: one folder at most per location, each
 * calibration folder with its type. */
export function buildRequest(state: DetectWindowState): DetectRequest {
  return {
    fits: [...one(state.fits), ...state.copies],
    calibration: [],
    darks: one(state.darks),
    flats: one(state.flats),
    darkFlats: one(state.darkFlats),
    bias: one(state.bias),
    logs: one(state.logs),
    subfolders: state.subfolders,
  };
}

/** The bar of the scan, 0 to 100; empty while the total is not known. */
export function scanPercent(read: number, total: number): number {
  if (!(total > 0) || !(read > 0)) return 0;
  return Math.min(100, Math.round((read / total) * 100));
}

/** What the detection is doing, said instead of a count that stays at 0:
 * `space` (the places, equipment and plans read from the service before
 * anything else), `catalogue` (the target catalogue refreshed), `files` (the
 * search for the files, then their headers, counted), `sessions` (the
 * sessions of the dates found, read from the service). The core says
 * `catalogue`, `files` and `sessions` (`detect-phase`). */
export type ScanPhase = "space" | "catalogue" | "files" | "sessions";

export function isScanPhase(value: unknown): value is ScanPhase {
  return (
    value === "space" ||
    value === "catalogue" ||
    value === "files" ||
    value === "sessions"
  );
}

/** The words of a phase other than the files' (their own head counts). */
export function scanPhaseKey(phase: ScanPhase): string | null {
  return phase === "files" ? null : `detect.scan.phase.${phase}`;
}

/** The error codes of the engine that the window explains itself. */
const ENGINE_ERRORS = ["no_fits_folder", "folder_missing", "scan_failed"];

export function isEngineError(code: string): boolean {
  return ENGINE_ERRORS.includes(code);
}

/** « Arrêter la détection » answers `cancelled` from the engine: back to the
 * window, without a message. */
export function isCancelled(code: string): boolean {
  return code === "cancelled";
}

/** The step opens empty: the last folder of images is offered beside
 * « Vos images » (« Dernier dossier utilisé »), never chosen for the person. */
export function windowFromLast(
  _last: LastFolders | undefined,
): DetectWindowState {
  return { ...EMPTY_DETECT_WINDOW };
}

/** « Dernier dossier utilisé »: the folder of images read last time. */
export function lastImagesFolder(last: LastFolders | undefined): string | null {
  return last?.fits ?? null;
}

/** The folders of « Lancer la détection » kept for next time (the images and
 * the logs); the folders of the sending are left as they were. A device's
 * folder or a Vespera's copies are not « your » folder: kept as they were. */
export function lastFoldersOf(
  state: DetectWindowState,
  previous: LastFolders | undefined,
  fromDevice = false,
): LastFolders {
  if (fromDevice || !state.fits) return { ...previous };
  return {
    ...previous,
    fits: state.fits,
    logs: state.logs ?? previous?.logs ?? null,
  };
}

type Translate = (
  key: string,
  values?: Record<string, string | number>,
) => string;
type Plural = (key: string, count: number) => string;

const CALIBRATION_WORDS: Record<
  FoundSoFar["calibrationKinds"][number],
  string
> = {
  dark: "detect.scan.kind.dark",
  flat: "detect.scan.kind.flat",
  "dark-flat": "detect.scan.kind.darkFlat",
  bias: "detect.scan.kind.bias",
};
const LOG_WORDS: Record<FoundSoFar["logKinds"][number], string> = {
  nina: "N.I.N.A.",
  asiair: "ASIAIR",
  phd2: "PHD2",
};

/** « Trouvé jusqu'ici »: the three lines of the scan, or `null`
 * before the first count. `plural` writes `key.one` / `key.other`. */
export function foundLines(
  t: Translate,
  plural: Plural,
  found: FoundSoFar | null,
): { found: string; files: string | null; solving: string | null } | null {
  if (!found) return null;
  const parts: string[] = [];
  if (found.calibrationFiles > 0)
    parts.push(
      t("detect.scan.calibration", {
        files: plural("detect.scan.files", found.calibrationFiles),
        sets: plural("detect.scan.sets", found.calibrationSets),
        kinds: found.calibrationKinds
          .map((kind) => t(CALIBRATION_WORDS[kind]))
          .join(", "),
      }),
    );
  if (found.logFiles > 0)
    parts.push(
      t("detect.scan.logs", {
        files: plural("detect.scan.files", found.logFiles),
        kinds: found.logKinds.map((kind) => LOG_WORDS[kind]).join(", "),
      }),
    );
  return {
    found: t("detect.scan.found", {
      nights: plural("detect.nights", found.nights),
      targets: plural("detect.scan.targets", found.targets),
      places: plural("detect.scan.places", found.places),
      instruments: plural("detect.scan.instruments", found.instruments),
    }),
    files: parts.length ? parts.join(t("detect.join")) : null,
    solving:
      found.toSolve > 0 ? plural("detect.scan.solving", found.toSolve) : null,
  };
}
