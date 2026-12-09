// The update of Astro Sync by itself, as the window shows it: the shapes of
// `app/src-tauri/src/updater.rs` (`UpdateView`, `Phase`) and the few pure
// readings the card and Réglages make of them. Pure TypeScript, tested under
// `node --test`; the commands are in `updateBridge.ts`.

import type { TranslateParams } from "../i18n/locale.ts";

type Translate = (key: string, params?: TranslateParams) => string;

/** Where the update stands (`updater::Phase`, tagged by `kind`). */
export type UpdatePhase =
  | { kind: "idle" }
  | { kind: "checking" }
  | { kind: "upToDate" }
  | { kind: "checkFailed" }
  | {
      kind: "available";
      version: string;
      notes: string | null;
      date: string | null;
      /** `false` on a Linux installed from the `.deb`. */
      canInstall: boolean;
      releaseUrl: string;
    }
  | {
      kind: "downloading";
      version: string;
      downloaded: number;
      total: number | null;
    }
  | { kind: "waiting"; version: string }
  | { kind: "installing"; version: string }
  | { kind: "failed"; version: string; message: string; releaseUrl: string };

export interface UpdateView {
  currentVersion: string;
  autoCheck: boolean;
  /** A sending, a stacking or a tidying runs now: the restart waits. */
  busy: boolean;
  phase: UpdatePhase;
}

/** The page of the releases; a release's own page is `…/tag/v<version>`. */
export const RELEASES_URL = "https://github.com/Sqound/astro-sync/releases";

export function releasePage(version: string): string {
  return `${RELEASES_URL}/tag/v${version.replace(/^v/, "")}`;
}

/**
 * The news of a release in `max` lines at most, from the notes of
 * `latest.json` (the release's section of the changelog, in Markdown): each
 * item of a list is one line, its wrapped lines joined; headings are left
 * out; the marks of code and emphasis are dropped.
 */
export function noteLines(notes: string | null, max = 2): string[] {
  if (!notes) return [];
  const items: string[] = [];
  let current: string | null = null;
  const close = () => {
    if (current !== null && current.trim()) items.push(current.trim());
    current = null;
  };
  for (const raw of notes.split(/\r?\n/)) {
    const line = raw.trim();
    if (!line) {
      close();
      continue;
    }
    if (/^#{1,6}\s/.test(line)) {
      close();
      continue;
    }
    const bullet = /^(?:[-*+]|\d+[.)])\s+(.*)$/.exec(line);
    if (bullet) {
      close();
      current = bullet[1];
    } else {
      current = current === null ? line : `${current} ${line}`;
    }
  }
  close();
  return items.slice(0, max).map((item) =>
    item
      .replace(/`([^`]*)`/g, "$1")
      .replace(/\*\*([^*]+)\*\*/g, "$1")
      .replace(/\[([^\]]+)\]\([^)]*\)/g, "$1"),
  );
}

/** How far a download is, 0 to 100; `null` when its size is not known. */
export function downloadPercent(
  downloaded: number,
  total: number | null,
): number | null {
  if (!total || total <= 0) return null;
  return Math.max(0, Math.min(100, Math.round((downloaded / total) * 100)));
}

/** Whether the card of the update is shown (the phases of a manual check
 * are said in Réglages only). */
export function cardShown(phase: UpdatePhase): boolean {
  return (
    phase.kind === "available" ||
    phase.kind === "downloading" ||
    phase.kind === "waiting" ||
    phase.kind === "installing" ||
    phase.kind === "failed"
  );
}

/** What Réglages says beside « Rechercher une mise à jour », or `null`. */
export function settingsStatus(
  t: Translate,
  phase: UpdatePhase,
): string | null {
  switch (phase.kind) {
    case "checking":
      return t("update.settings.checking");
    case "upToDate":
      return t("update.settings.upToDate");
    case "checkFailed":
      return t("update.settings.checkFailed");
    case "available":
    case "downloading":
    case "waiting":
    case "installing":
      return t("update.settings.available", { version: phase.version });
    case "failed":
      return t("update.failed.title", { version: phase.version });
    default:
      return null;
  }
}
