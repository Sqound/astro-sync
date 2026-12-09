import { useI18n } from "../../../i18n";
import type {
  DetectedSession,
  DetectedTarget,
  SourceChoice,
} from "../../../lib/bridge";
import {
  allChoice,
  askingTargets,
  chooseAll,
  chooseStack,
  stackOf,
  targetKinds,
} from "../../../lib/stackChoice";
import { pluralText } from "../../../lib/written";
import { buttonClassName, helpTextClassName } from "../../../theme";
import { Tick, type ReviewContext } from "./parts";

/** Two equal choices, tertiary, one chosen (a radio group). */
function Choices({
  label,
  chosen,
  options,
  disabled,
  onChoose,
}: {
  label: string;
  chosen: SourceChoice | null;
  options: [SourceChoice, string][];
  disabled?: boolean;
  onChoose: (choice: SourceChoice) => void;
}) {
  return (
    <div className="as-review__end" role="radiogroup" aria-label={label}>
      {options.map(([choice, text]) => (
        <button
          key={choice}
          type="button"
          role="radio"
          aria-checked={chosen === choice}
          disabled={disabled}
          className={`${buttonClassName("tertiary")} as-review__answer-button${chosen === choice ? " is-chosen" : ""}`}
          onClick={() => onChoose(choice)}
        >
          {chosen === choice && <Tick />}
          {text}
        </button>
      ))}
    </div>
  );
}

/** « Bruts et master : » under a night: stack the raw FITS (proposed) or
 * send the device's image, without stacking. */
export function StackAsk({
  session,
  target,
  several,
  disabled,
  state,
  change,
}: {
  session: DetectedSession;
  target: DetectedTarget;
  /** The night has more than one target: the line names it. */
  several: boolean;
  disabled?: boolean;
} & Pick<ReviewContext, "state" | "change">) {
  const { t, locale } = useI18n();
  const kinds = targetKinds(target);
  const master = kinds.master;
  const chosen = stackOf(state.stacks, session, target);
  const label = t(
    master ? "detect.stackAsk.label" : "detect.stackAsk.labelFinal",
  );
  return (
    <div
      className="as-stack-ask"
      role="group"
      data-stack={`${session.id}:${target.key}`}
    >
      <span className={`${helpTextClassName} as-stack-ask__text`}>
        {several ? `${target.designation} · ${label}` : label}
      </span>
      <Choices
        label={label}
        chosen={chosen}
        disabled={disabled}
        options={[
          [
            "stack",
            pluralText(t, locale, "detect.stackAsk.stack", kinds.raw),
          ],
          [
            "device",
            t(master ? "detect.stackAsk.master" : "detect.stackAsk.final"),
          ],
        ]}
        onChoose={(choice) =>
          change((current) => ({
            ...current,
            stacks: chooseStack(current.stacks, session, target, choice),
          }))
        }
      />
    </div>
  );
}

/** « Pour toutes les nuits qui ont des FITS bruts et un master : », above
 * the nights, only when two or more targets ask; each row stays editable. */
export function AllStackAsk({
  proposal,
  state,
  change,
}: Pick<ReviewContext, "proposal" | "state" | "change">) {
  const { t } = useI18n();
  if (askingTargets(proposal).length < 2) return null;
  const label = t("detect.stackAsk.allLabel");
  return (
    <div className="as-stack-ask as-stack-ask--all" role="group">
      <p className={`${helpTextClassName} as-stack-ask__text`}>{label}</p>
      <Choices
        label={label}
        chosen={allChoice(proposal, state.stacks)}
        options={[
          ["stack", t("detect.stackAsk.stackAll")],
          ["device", t("detect.stackAsk.masterAll")],
        ]}
        onChoose={(choice) =>
          change((current) => ({
            ...current,
            stacks: chooseAll(proposal, current.stacks, choice),
          }))
        }
      />
    </div>
  );
}
