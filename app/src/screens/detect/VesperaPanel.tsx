import { Icon } from "../../components/Icon";
import { useImport } from "../../components/ImportProvider";
import { InfoLine } from "../../components/InfoLine";
import { Notice } from "../../components/Notice";
import { Waiting } from "../../components/Waiting";
import { WizardFoot } from "../../components/WizardFrame";
import { useI18n } from "../../i18n";
import type { VesperaObservation } from "../../lib/bridge";
import {
  VESPERA_NAME,
  allTicked,
  copyPercent,
  megabytes,
  observationDate,
  type VesperaStage,
} from "../../lib/deviceFlow";
import { displayPath, homeOf } from "../../lib/home";
import { pluralText, dateFormat } from "../../lib/written";
import {
  badgeClassName,
  buttonClassName,
  helpTextClassName,
  progressClassName,
} from "../../theme";
import { DeviceCard } from "./FoldersStep";

/**
 * A Vespera read over its Wi-Fi (P2f, P2g, P2gc). Its network found:
 * « Se connecter à la Vespera », with the warning that the computer's Wi-Fi
 * has no internet during the reading. Astro Sync joins the network itself;
 * when the system refuses, the person joins it in the system's settings,
 * then « Vérifier la connexion ». Connected: one tick per observation, the
 * ones copied before unticked (« déjà copiée », recopiable). « Copier et
 * lire » copies the ones ticked into the working folder (the Vespera is never
 * changed), goes back to the computer's network, then the detection reads
 * the copies.
 */
export function VesperaPanel() {
  const { t, locale } = useI18n();
  const imp = useImport();
  const device = imp.state.device;
  const stage = device.vespera!;
  const actions = imp.device;
  const usual = stage.previous ?? device.current;
  const joined =
    stage.phase === "listing" ||
    stage.phase === "list" ||
    stage.phase === "copying";

  const other = stage.phase !== "copying" && stage.phase !== "restoring" && (
    <div className="as-actions as-actions--start">
      <button
        type="button"
        className={`${buttonClassName("link")} as-detect-other`}
        onClick={actions.ownFolder}
      >
        {t("device.otherFolder")}
      </button>
    </div>
  );

  const card = (
    <DeviceCard
      icon="wifi"
      name={VESPERA_NAME}
      path={
        stage.ssid
          ? t("vespera.network", { network: stage.ssid })
          : t("vespera.networkUnknown")
      }
      badge={
        joined ? (
          <span className={badgeClassName("success")}>
            {t("vespera.badge.connected")}
          </span>
        ) : (
          <span className={badgeClassName("neutral")}>
            {t("vespera.badge.found")}
          </span>
        )
      }
    />
  );

  if (stage.phase === "copying" || stage.phase === "restoring") {
    return (
      <>
        {card}
        <CopyProgress stage={stage} />
        <WizardFoot
          secondary={
            stage.phase === "copying"
              ? {
                  label: t("vespera.stopCopy"),
                  onClick: actions.stopCopy,
                  className: "as-vespera-stop",
                }
              : null
          }
        />
      </>
    );
  }

  if (stage.phase === "list" || stage.phase === "listing") {
    const count = stage.ticked.length;
    return (
      <>
        {card}
        {stage.phase === "listing" ? (
          <div className="as-detect-search">
            <Waiting size="inline" label={t("vespera.listing")} />
          </div>
        ) : (
          <Observations stage={stage} />
        )}
        {stage.folder && (
          <InfoLine
            line={t("vespera.copyTo", {
              path: displayPath(stage.folder, homeOf(stage.folder)),
            })}
            details={<p>{t("vespera.copyToDetails")}</p>}
          />
        )}
        <Notice tone="error" reveal>
        {stage.error}
      </Notice>
        {other}
        <WizardFoot
          primary={{
            label: pluralText(t, locale, "vespera.copyRead", count),
            onClick: actions.copy,
            enabled: stage.phase === "list" && count > 0,
            className: "as-vespera-copy",
          }}
        />
      </>
    );
  }

  // Found, joining, or joined by hand.
  return (
    <>
      {card}
      <div className="as-notice as-notice--warning" role="status">
        <p>
          {usual
            ? t("vespera.warn.internet", { network: usual })
            : t("vespera.warn.internetNoNetwork")}
        </p>
      </div>
      <BackNotice />
      {stage.phase === "manual" && (
        <div className="as-notice as-notice--neutral" role="status">
          <p>
            {stage.ssid
              ? t("vespera.manual", { network: stage.ssid })
              : t("vespera.manualUnnamed")}
          </p>
          <div className="as-actions as-actions--start">
            <button
              type="button"
              className={`${buttonClassName("tertiary")} as-vespera-check`}
              onClick={actions.check}
            >
              {t("vespera.manual.check")}
            </button>
          </div>
        </div>
      )}
      <Notice tone="error" reveal>
        {stage.error}
      </Notice>
      {other}
      <WizardFoot
        primary={{
          label: t("vespera.connect"),
          onClick: actions.connect,
          enabled: stage.phase !== "connecting",
          busy: stage.phase === "connecting",
          className: "as-vespera-connect",
        }}
      />
    </>
  );
}

/** The way back to the computer's network when it did not happen: after a
 * copy (stopped or done, during the reading of the copies too). */
export function BackNotice() {
  const { t } = useI18n();
  const back = useImport().state.device.back;
  if (!back || back.kind === "restored") return null;
  return (
    <Notice tone="warning" reveal>
      {back.kind === "failed"
        ? t("vespera.reconnect", { network: back.network })
        : t("vespera.reconnectUsual")}
    </Notice>
  );
}

function Observations({ stage }: { stage: VesperaStage }) {
  const { t, locale } = useI18n();
  const imp = useImport();
  if (stage.observations.length === 0) {
    return (
      <p className={`${helpTextClassName} as-vespera-empty`}>
        {t("vespera.empty")}
      </p>
    );
  }
  return (
    <section className="as-review__card as-vespera-list">
      <h2 className="as-review__title">{t("vespera.observations")}</h2>
      <div className="as-actions as-actions--start as-vespera-all">
        <button
          type="button"
          className={buttonClassName("link")}
          onClick={imp.device.toggleAll}
        >
          {allTicked(stage) ? t("vespera.untickAll") : t("vespera.tickAll")}
        </button>
      </div>
      <div className="as-review__nights" role="table">
        <div className="as-review__nights-head" role="row">
          <span />
          <span>{t("vespera.col.observation")}</span>
          <span>{t("vespera.col.content")}</span>
          <span />
        </div>
        {stage.observations.map((observation) => (
          <ObservationRow
            key={observation.name}
            observation={observation}
            ticked={stage.ticked.includes(observation.name)}
            onToggle={() => imp.device.toggle(observation.name)}
            t={t}
            locale={locale}
          />
        ))}
      </div>
    </section>
  );
}

function ObservationRow({
  observation,
  ticked,
  onToggle,
  t,
  locale,
}: {
  observation: VesperaObservation;
  ticked: boolean;
  onToggle: () => void;
  t: (key: string, values?: Record<string, string | number>) => string;
  locale: string;
}) {
  const date = observationDate(observation.date);
  const day = date
    ? dateFormat(locale, {
        weekday: "short",
        day: "numeric",
        month: "short",
      }).format(date)
    : t("vespera.noDate");
  const kinds = [
    observation.hasFinalImage ? t("vespera.kind.finalFiles") : null,
    observation.hasFits
      ? pluralText(t, locale, "vespera.kind.fits", observation.fitsCount)
      : null,
  ].filter((kind): kind is string => kind !== null);
  const label = observation.target ?? observation.name;
  return (
    <div className={`as-review__night${ticked ? "" : " is-off"}`} role="row">
      <div className="as-review__c0" role="cell">
        <input
          type="checkbox"
          checked={ticked}
          onChange={onToggle}
          aria-label={label}
        />
      </div>
      <div className="as-review__c1" role="cell">
        <strong>{day}</strong>
      </div>
      <div className="as-review__c2 as-vespera-c2" role="cell">
        <strong>{label}</strong>
        <div className="as-review__sub as-selectable as-vespera-name">
          {observation.name}
        </div>
        <div className="as-review__sub as-kind">
          {kinds.map((kind) => (
            <span key={kind} className="as-kind__chip">
              {kind}
            </span>
          ))}
        </div>
      </div>
      <div className="as-review__c3 as-review__muted" role="cell">
        {observation.copied === "copied" && t("vespera.copied")}
        {observation.copied === "partial" && t("vespera.partial")}
      </div>
    </div>
  );
}

function CopyProgress({ stage }: { stage: VesperaStage }) {
  const { t } = useI18n();
  const progress = stage.progress;
  const percent = copyPercent(progress);
  const current = progress?.observation ?? stage.ticked[0] ?? "";
  return (
    <div className="as-detect-scan" role="status">
      <div className="as-detect-scan__head">
        <Waiting
          size="inline"
          label={
            stage.phase === "restoring"
              ? t("vespera.restoring")
              : t("vespera.copyOf", { observation: current })
          }
        />
        {progress && (
          <span className={helpTextClassName}>
            {t("vespera.progress", {
              done: progress.filesDone,
              total: progress.filesTotal,
              doneMb: megabytes(progress.bytesDone),
              totalMb: megabytes(progress.bytesTotal),
            })}
          </span>
        )}
      </div>
      <div
        className={progressClassName.track}
        role="progressbar"
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={percent}
      >
        <div
          className={progressClassName.fill}
          style={{ width: `${percent}%` }}
        />
      </div>
      {stage.lost && <Notice tone="warning">{t("vespera.lost")}</Notice>}
      <ul className="as-detect-scan__found">
        {(progress?.finishedObservations ?? []).map((name) => (
          <li key={name}>
            <Icon name="check" />
            <span>{t("vespera.done", { observation: name })}</span>
          </li>
        ))}
        {stage.phase === "copying" && current && (
          <li className="is-later">
            <Icon name="clock" />
            <span>{t("vespera.running", { observation: current })}</span>
          </li>
        )}
      </ul>
    </div>
  );
}
