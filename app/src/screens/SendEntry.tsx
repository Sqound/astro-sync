import { useEffect, useState } from "react";

import { Icon } from "../components/Icon";
import { InfoLine } from "../components/InfoLine";
import { PageTop } from "../components/PageTop";
import { useI18n } from "../i18n";
import { workingFolderGet } from "../lib/bridge";
import { displayPath, homeOf } from "../lib/home";
import { buttonClassName, helpTextClassName } from "../theme";
import { ImportCard } from "./detect/ImportCard";

/**
 * « Envoyer vos nuits » (P1), the page of « Sessions » in the menu: two equal
 * ways, both tertiary (no primary on the page). « Détection automatique »
 * opens the import (a smart telescope plugged in, a Vespera over its Wi-Fi,
 * or a folder); « Envoi manuel, nuit par nuit » opens the list of the
 * sessions, with « Créer une session » and its window as they were. « Voir
 * mes sessions » opens the same list.
 */
export function SendEntry({
  onDetect,
  onManual,
  onSessions,
}: {
  /** « Détecter mes nuits », and « Reprendre » of an import alive. */
  onDetect: () => void;
  /** « Choisir une session ». */
  onManual: () => void;
  /** « Voir mes sessions ». */
  onSessions: () => void;
}) {
  const { t } = useI18n();
  const [root, setRoot] = useState<string | null>(null);
  useEffect(() => {
    workingFolderGet()
      .then((state) => setRoot(state.root))
      .catch(() => setRoot(null));
  }, []);
  return (
    <div className="as-page as-entry-page">
      <PageTop>
        <h1 className="as-page__title">{t("entry.title")}</h1>
        <p className={helpTextClassName}>{t("entry.lead")}</p>
      </PageTop>
      <ImportCard onResume={onDetect} />
      <div className="as-entry">
        <section
          className="as-entry__choice"
          aria-label={t("entry.auto.title")}
        >
          <div className="as-entry__head">
            <span className="as-card__avatar">
              <Icon name="usb" />
            </span>
            <h2 className="as-entry__title">{t("entry.auto.title")}</h2>
          </div>
          <div className="as-entry__body">
            <p>{t("entry.auto.text")}</p>
            <p className={helpTextClassName}>{t("entry.auto.hint")}</p>
          </div>
          <div className="as-entry__foot">
            <button
              type="button"
              className={`${buttonClassName("tertiary")} as-entry-auto`}
              onClick={onDetect}
            >
              {t("entry.auto.button")}
            </button>
          </div>
        </section>
        <section
          className="as-entry__choice"
          aria-label={t("entry.manual.title")}
        >
          <div className="as-entry__head">
            <span className="as-card__avatar">
              <Icon name="pencil" />
            </span>
            <h2 className="as-entry__title">{t("entry.manual.title")}</h2>
          </div>
          <div className="as-entry__body">
            <p>{t("entry.manual.text")}</p>
            <p className={helpTextClassName}>{t("entry.manual.hint")}</p>
          </div>
          <div className="as-entry__foot">
            <button
              type="button"
              className={`${buttonClassName("tertiary")} as-entry-manual`}
              onClick={onManual}
            >
              {t("entry.manual.button")}
            </button>
          </div>
        </section>
      </div>
      {root && (
        <InfoLine
          line={t("nights.workingFolder", {
            path: displayPath(root, homeOf(root)),
          })}
          details={<p>{t("nights.workingFolderDetails")}</p>}
        />
      )}
      <div className="as-actions">
        <button
          type="button"
          className={`${buttonClassName("link")} as-entry-sessions`}
          onClick={onSessions}
        >
          {t("entry.viewSessions")}
        </button>
      </div>
    </div>
  );
}
