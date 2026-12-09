import { useI18n } from "../i18n";
import { settingsStatus, type UpdateView } from "../lib/update";
import { buttonClassName, helpTextClassName } from "../theme";
import { BrandLoader } from "./BrandLoader";
import { useUpdate, type UpdateActions } from "./useUpdate";

/** « Mises à jour » of Réglages › Général: the version and « Rechercher une
 * mise à jour » on one line, what the search found, and the switch of the
 * automatic checks. Nothing without the core. */
export function UpdateSettings() {
  const [view, actions] = useUpdate();
  if (view === null) return null;
  return <UpdateSettingsZone view={view} actions={actions} />;
}

export function UpdateSettingsZone({
  view,
  actions,
}: {
  view: UpdateView;
  actions: UpdateActions;
}) {
  const { t } = useI18n();
  const phase = view.phase;
  const status = settingsStatus(t, phase);
  const searching = phase.kind === "checking";
  const installing =
    phase.kind === "downloading" ||
    phase.kind === "waiting" ||
    phase.kind === "installing";
  return (
    <section
      className="as-zone as-update-settings"
      aria-labelledby="as-update-settings-title"
    >
      <h2 id="as-update-settings-title" className="as-zone__title">
        {t("update.settings.title")}
      </h2>
      <div className="as-update-settings__line">
        <span className="as-selectable">
          {t("settings.version.version", { version: view.currentVersion })}
        </span>
        <span aria-hidden="true">·</span>
        <button
          type="button"
          className={buttonClassName("link")}
          disabled={searching || installing}
          aria-busy={searching || undefined}
          onClick={actions.check}
        >
          {t("update.settings.check")}
        </button>
        {searching && (
          <BrandLoader className="as-update-settings__star" size={18} />
        )}
      </div>
      {status && !searching && (
        <p
          className={`${helpTextClassName} as-update-settings__status`}
          role="status"
          data-update-status={phase.kind}
        >
          {status}
        </p>
      )}
      <label className="as-update-settings__switch">
        <input
          type="checkbox"
          role="switch"
          className="as-switch"
          checked={view.autoCheck}
          onChange={(event) => actions.setAuto(event.target.checked)}
        />
        <span>{t("update.settings.auto")}</span>
      </label>
    </section>
  );
}
