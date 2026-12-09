import { useI18n } from "../i18n";
import { openInBrowser } from "../lib/openSystem";
import {
  cardShown,
  downloadPercent,
  noteLines,
  releasePage,
  type UpdateView,
} from "../lib/update";
import { formatBytes } from "../lib/written";
import { buttonClassName } from "../theme";
import { BrandLoader } from "./BrandLoader";
import { Icon } from "./Icon";
import { useUpdate, type UpdateActions } from "./useUpdate";

/**
 * The card of a new version, at the top of every screen (a durable state, in
 * the flow of the page). It carries the primary « Mettre à jour et
 * redémarrer », so it is a card, not a notice; « Plus tard » is a link. While
 * the file comes, a bar and the star; while a sending or a stacking runs, the
 * card says the restart waits for its end; on a failure, the reason and the
 * page of the release for a manual download.
 */
export function UpdateBanner() {
  const [view, actions] = useUpdate();
  if (view === null || !cardShown(view.phase)) return null;
  return (
    <div className="as-update-slot">
      <UpdateCard
        view={view}
        actions={actions}
        open={(url) => void openInBrowser(url)}
      />
    </div>
  );
}

export function UpdateCard({
  view,
  actions,
  open,
}: {
  view: UpdateView;
  actions: UpdateActions;
  open: (url: string) => void;
}) {
  const { t, locale } = useI18n();
  const phase = view.phase;
  if (!cardShown(phase)) return null;

  const pageLink = (url: string, level: "primary" | "tertiary") => (
    <button
      type="button"
      className={buttonClassName(level)}
      onClick={() => open(url)}
    >
      <Icon name="external" className="as-button__icon" />
      {t("update.openPage")}
    </button>
  );
  const later = (
    <button
      type="button"
      className={buttonClassName("link")}
      onClick={actions.later}
    >
      {t("update.later")}
    </button>
  );

  if (phase.kind === "available") {
    const lines = noteLines(phase.notes);
    return (
      <section
        className="as-update as-card as-card--current"
        aria-labelledby="as-update-title"
        data-update={phase.canInstall ? "available" : "manual"}
      >
        <div className="as-update__head">
          <Icon name="sparkle" className="as-update__glyph" />
          <div className="as-update__text">
            <h2 id="as-update-title" className="as-update__title">
              {t("update.available.title", { version: phase.version })}
            </h2>
            {lines.length > 0 && (
              <ul className="as-update__notes">
                {lines.map((line, index) => (
                  <li key={index} title={line}>
                    {line}
                  </li>
                ))}
              </ul>
            )}
            {!phase.canInstall && (
              <p className="as-update__line">{t("update.available.deb")}</p>
            )}
            {phase.canInstall && view.busy && (
              <p className="as-update__line" role="status">
                {t("update.available.busy")}
              </p>
            )}
          </div>
        </div>
        <div className="as-actions as-update__actions">
          <button
            type="button"
            className={`${buttonClassName("link")} as-update__news`}
            onClick={() => open(phase.releaseUrl)}
          >
            {t("update.available.news")}
          </button>
          {later}
          {phase.canInstall ? (
            <button
              type="button"
              className={buttonClassName("primary")}
              onClick={actions.install}
            >
              {t("update.available.install")}
            </button>
          ) : (
            pageLink(phase.releaseUrl, "primary")
          )}
        </div>
      </section>
    );
  }

  if (phase.kind === "failed") {
    return (
      <section
        className="as-update as-update--failed as-card"
        aria-labelledby="as-update-title"
        data-update="failed"
      >
        <div className="as-update__head">
          <Icon name="warning" className="as-update__glyph" />
          <div className="as-update__text">
            <h2 id="as-update-title" className="as-update__title">
              {t("update.failed.title", { version: phase.version })}
            </h2>
            <p className="as-update__line">{t("update.failed.line")}</p>
            <p className="as-update__reason as-selectable" role="alert">
              {phase.message}
            </p>
          </div>
        </div>
        <div className="as-actions as-update__actions">
          {later}
          <button
            type="button"
            className={buttonClassName("link")}
            onClick={actions.install}
          >
            {t("update.failed.retry")}
          </button>
          {pageLink(phase.releaseUrl, "primary")}
        </div>
      </section>
    );
  }

  // Downloading, waiting for the work in progress, installing: the bar and
  // the star, and no button (the restart is already decided).
  if (
    phase.kind !== "downloading" &&
    phase.kind !== "waiting" &&
    phase.kind !== "installing"
  )
    return null;
  const percent =
    phase.kind === "downloading"
      ? downloadPercent(phase.downloaded, phase.total)
      : 100;
  const title =
    phase.kind === "downloading"
      ? t("update.downloading.title", { version: phase.version })
      : phase.kind === "waiting"
        ? t("update.waiting.title", { version: phase.version })
        : t("update.installing.title", { version: phase.version });
  const line =
    phase.kind === "downloading"
      ? phase.total
        ? t("update.downloading.progress", {
            done: formatBytes(t, phase.downloaded, locale),
            total: formatBytes(t, phase.total, locale),
          })
        : phase.downloaded > 0
          ? t("update.downloading.progressUnknown", {
              done: formatBytes(t, phase.downloaded, locale),
            })
          : t("update.downloading.starting")
      : phase.kind === "waiting"
        ? t("update.waiting.line")
        : t("update.installing.line");
  return (
    <section
      className="as-update as-card as-card--current"
      aria-labelledby="as-update-title"
      aria-busy="true"
      data-update={phase.kind}
    >
      <div className="as-update__head">
        <Icon name="sparkle" className="as-update__glyph" />
        <div className="as-update__text">
          <h2 id="as-update-title" className="as-update__title">
            {title}
          </h2>
          <div className="as-frame__bar-row">
            <BrandLoader className="as-frame__star" size={22} />
            <div
              className="as-frame__bar"
              role="progressbar"
              aria-labelledby="as-update-title"
              aria-valuemin={0}
              aria-valuemax={100}
              aria-valuenow={percent ?? undefined}
            >
              {percent === null ? (
                <div className="as-frame__fill as-frame__fill--sliding" />
              ) : (
                <div
                  className="as-frame__fill"
                  style={{ width: `${percent}%` }}
                />
              )}
            </div>
            {percent !== null && phase.kind === "downloading" && (
              <span className="as-update__percent">
                {t("update.downloading.percent", { percent })}
              </span>
            )}
          </div>
          <p className="as-update__line" role="status">
            {line}
          </p>
        </div>
      </div>
      {phase.kind === "waiting" && (
        <div className="as-actions as-update__actions">
          <button
            type="button"
            className={buttonClassName("link")}
            onClick={() => open(releasePage(phase.version))}
          >
            {t("update.available.news")}
          </button>
        </div>
      )}
    </section>
  );
}
