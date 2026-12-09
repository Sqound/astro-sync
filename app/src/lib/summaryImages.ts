// « Images à envoyer »: the words of one row of the list the detection's
// « Récapitulatif » draws, kept apart from the window so that they can be
// tested under `node --test`. Pure TypeScript (no React, no Tauri).

import type { TranslateParams } from "../i18n/locale.ts";
import { CONTRAST_STOPS, hasContrast } from "./contrast.ts";
import { type ImageBlock, type SummaryImage } from "./detectTreatments.ts";
import { renderFormatText } from "./renderFormat.ts";
import { finishSummaries } from "./finish.ts";
import { formatBytes, pluralText } from "./written.ts";

type Translate = (key: string, params?: TranslateParams) => string;

/** What a row says of itself. */
export interface SummaryImageView {
  /** « IC 1805 » for the capture, « Variante de la capture de IC 1805 » for a
   * variant: the strong part of the first line. */
  title: string;
  /** « Rendu naturel », or « Correction bibande · Présentation · 2,0 · Couleurs +40 % ». */
  render: string;
  /** The name of the render alone, « Correction bibande ». */
  name: string;
  /** « 3 nuits empilées · PNG · 13 Mo ». */
  meta: string;
  /** Why the box cannot be ticked, or `null`. */
  blocked: string | null;
  /** What the linear file is, under its line (the file of « Sans traitement
   * »): `null` for an image. */
  sentence: string | null;
}

/** « Trop lourde pour votre espace (46,5 Mo > 26,2 Mo) ». */
export function blockText(
  t: Translate,
  locale: string,
  block: ImageBlock,
): string {
  return block.kind === "tooHeavy"
    ? t("detect.send.tooHeavy", {
        size: formatBytes(t, block.size, locale),
        max: formatBytes(t, block.max, locale),
      })
    : t("detect.send.noVariants");
}

/** The words of `row`. `pipelineName` gives the name of a pipeline. */
export function summaryImageView(
  t: Translate,
  locale: string,
  row: SummaryImage,
  pipelineName: (id: string) => string,
): SummaryImageView {
  const stop = CONTRAST_STOPS.find((item) => item.value === row.contrast);
  const curve = !hasContrast(row.contrast)
    ? null
    : stop
      ? t(stop.labelKey)
      : t("wizard.treatments.contrast.summary.custom", {
          value: new Intl.NumberFormat(locale, { useGrouping: false,
            minimumFractionDigits: 1,
            maximumFractionDigits: 2,
          }).format(row.contrast ?? 0),
        });
  if (row.role === "file") {
    // The linear file: not a variant of the capture, a file attached to it,
    // with no picture to look at (a non-stretched 16-bit TIFF shows nothing).
    return {
      title: t("wizard.linear.of", { target: row.designation }),
      // The file is always "Sans traitement".
      render: t("wizard.treatments.noProcessing"),
      name: t("wizard.treatments.noProcessing"),
      meta: [t("wizard.linear.format"), formatBytes(t, row.size, locale)].join(
        t("detect.join"),
      ),
      blocked: row.blocked ? blockText(t, locale, row.blocked) : null,
      sentence: t("wizard.linear.sentence"),
    };
  }
  return {
    sentence: null,
    title:
      row.role === "variant"
        ? t("wizard.sending.variant", { target: row.designation })
        : row.designation,
    name: pipelineName(row.pipelineId),
    render: [pipelineName(row.pipelineId), curve, ...finishSummaries(row, t)]
      .filter(Boolean)
      .join(t("detect.join")),
    meta: [
      row.role === "capture" && row.nights > 1
        ? pluralText(t, locale, "detect.send.stacked", row.nights)
        : null,
      // « PNG », « TIFF pleine résolution » under its PNG, « TIFF seul ».
      renderFormatText(t, {
        path: row.path,
        twinSha256: row.fullResolution ? row.twinOf : null,
      }),
      formatBytes(t, row.size, locale),
    ]
      .filter(Boolean)
      .join(t("detect.join")),
    blocked: row.blocked ? blockText(t, locale, row.blocked) : null,
  };
}

/** How a card is named in a sentence about the main image: the name of its
 * render, « Palette HOO », and the whole of it (« Palette HOO · Présentation ·
 * 2,0 ») only when another card of the group has the same name. */
export function mainImageName(
  t: Translate,
  locale: string,
  card: SummaryImage,
  group: readonly SummaryImage[],
  pipelineName: (id: string) => string,
): string {
  const view = summaryImageView(t, locale, card, pipelineName);
  const twin = group.some(
    (other) =>
      other.key !== card.key &&
      summaryImageView(t, locale, other, pipelineName).name === view.name,
  );
  return twin ? view.render : view.name;
}
