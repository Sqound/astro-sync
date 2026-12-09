import { useEffect, useRef, useState } from "react";

import { useImport } from "../../components/ImportProvider";
import { WizardFrame } from "../../components/WizardFrame";
import { useI18n } from "../../i18n";
import type { WizardStep } from "../../lib/bridge";
import {
  IMPORT_STEP_LABEL_KEY,
  importThread,
  type ImportState,
} from "../../lib/importFlow";
import type { ScreenId } from "../../lib/menu";
import { AdjustScreen } from "../adjust/AdjustScreen";
import { ImportDone } from "./ImportDone";
import { ImportSummary, summaryHead } from "./ImportSummary";
import { ImportTreatments, treatmentsLine } from "./ImportTreatments";
import { FoldersStep } from "./FoldersStep";
import { deviceHead } from "../../lib/deviceFlow";
import { ReviewStep, reviewLine } from "./ReviewStep";

/**
 * « Détecter les sessions »: one wizard of five steps in the frame of the
 * night's wizard -- 1 Dossier (the folders, then the reading), 2 Nuits et
 * matériel (the review, « Continuer »: nothing written), 3 Traitements (on
 * provisional nights), 4 Récapitulatif (what will be created, « Images à
 * envoyer », « Créer et envoyer »), 5 Terminé. The import lives in
 * `ImportProvider`: leaving the page (« Retour aux sessions », the menu)
 * keeps it, the page reopens at the same step. Leaving « Terminé », or a page
 * where nothing was read yet, closes it.
 */
export function ImportScreen({
  onLeave,
  onSessions,
  onOpenNight,
  onOpen,
}: {
  /** « Retour à l'envoi ». */
  onLeave: () => void;
  /** « Retour aux sessions » of « Terminé »: the list of the sessions. */
  onSessions?: () => void;
  onOpenNight: (
    sessionId: string,
    step: WizardStep | null,
    targetId?: string | null,
  ) => void;
  onOpen: (screen: ScreenId) => void;
}) {
  const { t, locale } = useI18n();
  const imp = useImport();
  const { state } = imp;
  const held = useRef(state);
  held.current = state;
  const { open, close } = imp;
  // « Régler l'image » on an image of « Images à envoyer »: the page in
  // place of the wizard, « Retour aux images à envoyer » brings it back.
  const [adjusting, setAdjusting] = useState<{
    path: string;
    target: string;
    render: string;
  } | null>(null);
  const [adjustKey, setAdjustKey] = useState(0);

  useEffect(() => {
    open();
    // An import that read nothing yet, or that is over, is not kept when the
    // page is left (whatever the way: the link, the menu).
    return () => {
      const now = held.current;
      if (now.sent !== null || (!now.scan && !now.proposal)) close();
    };
  }, [open, close]);

  const head = headOf(t, locale, state);
  const steps = importThread(state).map((item) => ({
    step: String(item.step),
    n: item.step,
    labelKey: IMPORT_STEP_LABEL_KEY[item.step],
    status: item.status,
    go: item.reopens ? () => imp.goTo(item.step) : undefined,
  }));

  if (adjusting && state.step === 4) {
    return (
      <AdjustScreen
        path={adjusting.path}
        target={adjusting.target}
        render={adjusting.render}
        eyebrow={t("detect.title")}
        back={{
          label: t("adjust.back"),
          onClick: () => setAdjusting(null),
        }}
        onSaved={() => {
          setAdjustKey((n) => n + 1);
          setAdjusting(null);
        }}
      />
    );
  }

  return (
    <WizardFrame
      className={`as-import as-import--step-${state.step}`}
      back={{ label: t("entry.back"), onClick: onLeave }}
      eyebrow={t("entry.auto.title")}
      title={head.title}
      line={head.line}
      steps={steps}
      stepKey={state.step}
    >
      {state.step === 1 && <FoldersStep onHome={() => onOpen("home")} />}
      {state.step === 2 && <ReviewStep onOpen={onOpen} />}
      {state.step === 3 && <ImportTreatments />}
      {state.step === 4 && (
        <ImportSummary
          onOpenNight={onOpenNight}
          adjustKey={adjustKey}
          onAdjust={(row, render) =>
            setAdjusting({ path: row.path, target: row.designation, render })
          }
        />
      )}
      {state.step === 5 && <ImportDone onLeave={onSessions ?? onLeave} />}
    </WizardFrame>
  );
}

type Translate = ReturnType<typeof useI18n>["t"];

/** The title and the line of the page, step by step. */
function headOf(
  t: Translate,
  locale: string,
  state: ImportState,
): { title: string; line: string | null } {
  switch (state.step) {
    case 1:
      return state.scan
        ? {
            title: state.device.picked
              ? t("device.reading", { device: state.device.picked.name })
              : t("detect.scan.title"),
            line: t("detect.lead"),
          }
        : deviceHead(t, state.device, locale);
    case 2:
      return {
        title: t("detect.review.title"),
        line: reviewLine(t, locale, state),
      };
    case 3:
      return {
        title: t("import.treat.title"),
        line: treatmentsLine(t, locale, state),
      };
    case 4:
      return summaryHead(t, locale, state);
    case 5:
      return { title: t("import.done.title"), line: t("import.done.lead") };
  }
}
