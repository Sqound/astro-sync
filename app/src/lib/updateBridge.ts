// The commands of the update (`app/src-tauri/src/updater.rs`). Kept apart from
// `bridge.ts`, like `openSystem.ts`, so the card and Réglages can be tested
// with a stand-in for Tauri.
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

import type { UpdateView } from "./update.ts";

/** The event every change of the update is emitted under. */
export const UPDATE_EVENT = "astro-sync://update-event";

/** Where the update stands now. */
export function updateView(): Promise<UpdateView> {
  return invoke<UpdateView>("update_view");
}

/** « Rechercher une mise à jour ». */
export function updateCheck(): Promise<UpdateView> {
  return invoke<UpdateView>("update_check");
}

/** « Vérifier automatiquement les mises à jour ». */
export function updateAutoSet(enabled: boolean): Promise<UpdateView> {
  return invoke<UpdateView>("update_auto_set", { enabled });
}

/** « Plus tard »: the version is hidden for a day. */
export function updateLater(): Promise<UpdateView> {
  return invoke<UpdateView>("update_later");
}

/** « Mettre à jour et redémarrer »: answers at once, the rest follows on
 * the event. */
export function updateInstall(): Promise<UpdateView> {
  return invoke<UpdateView>("update_install");
}

export function onUpdateEvent(
  handler: (view: UpdateView) => void,
): Promise<UnlistenFn> {
  return listen<UpdateView>(UPDATE_EVENT, (event) => handler(event.payload));
}
