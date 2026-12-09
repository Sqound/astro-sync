import { useEffect, useSyncExternalStore } from "react";

import type { UpdateView } from "../lib/update.ts";
import {
  onUpdateEvent,
  updateAutoSet,
  updateCheck,
  updateInstall,
  updateLater,
  updateView,
} from "../lib/updateBridge.ts";

// One view of the update for the whole window: the card of the frame and the
// zone of Réglages read the same, kept by the core and followed on its event.
// Without the core (a plain browser preview) it stays `null` and nothing is
// shown.

let current: UpdateView | null = null;
const subscribers = new Set<() => void>();
let started = false;

function publish(view: UpdateView) {
  current = view;
  for (const notify of subscribers) notify();
}

function start() {
  if (started) return;
  started = true;
  onUpdateEvent(publish).catch(() => {
    // No event channel: nothing to follow.
  });
  updateView()
    .then(publish)
    .catch(() => {
      // No core: nothing to show.
    });
}

function subscribe(notify: () => void) {
  subscribers.add(notify);
  return () => {
    subscribers.delete(notify);
  };
}

/** Answers of a command are views too: kept as they come. A refusal leaves
 * the view as it was (the core says its failures in the view itself). */
function run(command: () => Promise<UpdateView>) {
  command()
    .then(publish)
    .catch(() => {});
}

export interface UpdateActions {
  check: () => void;
  setAuto: (enabled: boolean) => void;
  later: () => void;
  install: () => void;
}

const actions: UpdateActions = {
  check: () => run(updateCheck),
  setAuto: (enabled) => run(() => updateAutoSet(enabled)),
  later: () => run(updateLater),
  install: () => run(updateInstall),
};

/** The view of the update (`null` until the core answers) and its actions. */
export function useUpdate(): [UpdateView | null, UpdateActions] {
  useEffect(start, []);
  const view = useSyncExternalStore(
    subscribe,
    () => current,
    () => null,
  );
  return [view, actions];
}
