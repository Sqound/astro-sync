// « Nuits et matériel », what makes the image of a target: its raw FITS
// stacked, the device's master FITS, or a final image (a Vespera's TIFF, a
// JPG, a PNG). A target that has raw frames and a device image asks; the
// stacking of the raw frames is proposed by default, « Envoyer le master,
// sans empiler » is the other choice. The answer is sent with the target
// (`sourceChoice`): it decides what is tidied and what the treatment does.
// Pure TypeScript, tested under `node --test`.

import type {
  DetectedSession,
  DetectedTarget,
  Proposal,
  SourceChoice,
} from "./bridge";
import { pluralText } from "./written.ts";

/** The extensions of a final image (the core's `FINAL_IMAGE_EXTENSIONS`). */
const FINAL_EXTENSIONS = ["tif", "tiff", "jpg", "jpeg", "png"];

export function isFinalImage(path: string): boolean {
  const name = path.split(/[\\/]/).pop() ?? path;
  const dot = name.lastIndexOf(".");
  return (
    dot > 0 && FINAL_EXTENSIONS.includes(name.slice(dot + 1).toLowerCase())
  );
}

/** What a target's images are. */
export interface TargetKinds {
  /** The raw frames (0: none). */
  raw: number;
  /** The device's master FITS. */
  master: boolean;
  /** A final image. */
  final: boolean;
  /** The poses the device images say they stacked. */
  devicePoses: number;
}

export function targetKinds(target: DetectedTarget): TargetKinds {
  const device = target.deviceImages ?? [];
  return {
    // The poses of the raw frames (a file may hold several, as the engine
    // counts them); the files when the count is missing.
    raw: target.files.length > 0 ? target.frames || target.files.length : 0,
    master: device.some((path) => !isFinalImage(path)),
    final: device.some(isFinalImage),
    devicePoses: target.devicePoses ?? 0,
  };
}

/** Raw frames and a device image: the person chooses (the core's
 * `asks_source`). */
export function asksSource(target: DetectedTarget): boolean {
  return target.files.length > 0 && (target.deviceImages ?? []).length > 0;
}

/** The choices of the review, by `stackKey`; absent: the stacking. */
export type StackChoices = Record<string, SourceChoice>;

export function stackKey(session: DetectedSession, target: DetectedTarget) {
  return `${session.id}:${target.key}`;
}

export function stackOf(
  stacks: StackChoices | undefined,
  session: DetectedSession,
  target: DetectedTarget,
): SourceChoice {
  return stacks?.[stackKey(session, target)] ?? "stack";
}

/** The targets of the proposal that ask, with their night. */
export function askingTargets(
  proposal: Proposal,
): { session: DetectedSession; target: DetectedTarget }[] {
  return proposal.sessions.flatMap((session) =>
    session.targets.filter(asksSource).map((target) => ({ session, target })),
  );
}

/** One target's answer. */
export function chooseStack(
  stacks: StackChoices | undefined,
  session: DetectedSession,
  target: DetectedTarget,
  choice: SourceChoice,
): StackChoices {
  return { ...stacks, [stackKey(session, target)]: choice };
}

/** « Pour toutes les nuits qui ont des FITS bruts et un master »: every
 * target that asks takes the answer (each row stays editable). */
export function chooseAll(
  proposal: Proposal,
  stacks: StackChoices | undefined,
  choice: SourceChoice,
): StackChoices {
  const next: StackChoices = { ...stacks };
  for (const { session, target } of askingTargets(proposal))
    next[stackKey(session, target)] = choice;
  return next;
}

/** The answer of the line « Pour toutes les nuits »: the one every target
 * shares, or `null` when they differ. */
export function allChoice(
  proposal: Proposal,
  stacks: StackChoices | undefined,
): SourceChoice | null {
  const choices = new Set(
    askingTargets(proposal).map(({ session, target }) =>
      stackOf(stacks, session, target),
    ),
  );
  return choices.size === 1 ? [...choices][0] : null;
}

/** The proposal as it is sent: every target that asks carries its answer
 * (the stacking unless the person chose the device's image). */
export function withSourceChoices(
  proposal: Proposal,
  stacks: StackChoices | undefined,
): Proposal {
  // Nothing asks: the proposal goes as the engine made it.
  if (askingTargets(proposal).length === 0) return proposal;
  return {
    ...proposal,
    sessions: proposal.sessions.map((session) => ({
      ...session,
      targets: session.targets.map((target) =>
        asksSource(target)
          ? { ...target, sourceChoice: stackOf(stacks, session, target) }
          : target,
      ),
    })),
  };
}

type Translate = (
  key: string,
  values?: Record<string, string | number>,
) => string;

/** The chips of a target: « FITS bruts (720 poses) », « Master FITS de
 * l'appareil (80 poses) », « Image finale », each count in the language's
 * plural (« FITS bruts (1 pose) »). A master that stacked more poses than
 * the raw frames kept (a Seestar keeps only some of them) says so: « Master
 * FITS de l'appareil (1203 poses empilées par l'appareil, 720 gardées en
 * FITS bruts) ». */
export function kindChips(
  t: Translate,
  target: DetectedTarget,
  locale = "en",
): string[] {
  const kinds = targetKinds(target);
  const plural = (key: string, count: number, values = {}) =>
    pluralText(t, locale, key, count, values);
  const chips: string[] = [];
  if (kinds.raw > 0) chips.push(plural("detect.kind.raw", kinds.raw));
  if (kinds.master) {
    if (kinds.raw === 0)
      chips.push(
        kinds.devicePoses > 0
          ? plural("detect.kind.masterOnly", kinds.devicePoses)
          : t("detect.kind.master"),
      );
    else if (kinds.devicePoses > kinds.raw)
      chips.push(
        plural("detect.kind.masterMore", kinds.raw, {
          count: kinds.devicePoses,
          raw: kinds.raw,
        }),
      );
    else
      chips.push(
        kinds.devicePoses > 0
          ? plural("detect.kind.masterFrames", kinds.devicePoses)
          : t("detect.kind.master"),
      );
  }
  if (kinds.final)
    chips.push(
      kinds.devicePoses > 0 && !kinds.master
        ? plural("detect.kind.finalFrames", kinds.devicePoses)
        : t("detect.kind.final"),
    );
  return chips;
}

/** What will be done for a target of a night to create, in plain words. */
export function doneText(
  t: Translate,
  target: DetectedTarget,
  choice: SourceChoice,
): string {
  const kinds = targetKinds(target);
  const device = kinds.master || kinds.final;
  if (!device) return t("detect.done.stack");
  if (kinds.raw === 0) {
    return kinds.master ? t("detect.done.masterOnly") : t("vespera.done.final");
  }
  if (choice === "stack")
    return t("detect.done.stackChosen", { count: kinds.raw });
  return kinds.master ? t("detect.done.fromDevice") : t("vespera.done.final");
}
