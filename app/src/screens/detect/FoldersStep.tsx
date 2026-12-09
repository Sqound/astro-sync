import { useEffect, useRef, type ReactNode } from "react";

import { useCapabilities } from "../../components/CapabilitiesProvider";
import { Icon } from "../../components/Icon";
import { useImport } from "../../components/ImportProvider";
import { InfoLine } from "../../components/InfoLine";
import { Notice } from "../../components/Notice";
import { ScanHead } from "../../components/ScanHead";
import { Waiting } from "../../components/Waiting";
import { WizardFoot } from "../../components/WizardFrame";
import { useI18n } from "../../i18n";
import { chooseFolder, type FoundDevice } from "../../lib/bridge";
import {
  OPTIONAL_SLOTS,
  foundLines,
  windowReady,
  withFolder,
  type DetectSlot,
} from "../../lib/detectFlow";
import {
  answeringUnlisted,
  deviceView,
  type DeviceView,
} from "../../lib/deviceFlow";
import { displayPath, homeOf } from "../../lib/home";
import { footRule, startBlock } from "../../lib/importFlow";
import { pluralText } from "../../lib/written";
import {
  badgeClassName,
  buttonClassName,
  helpTextClassName,
} from "../../theme";
import { plainPrimaryLabel, secondaryLabel } from "./importWords";
import { BackNotice, VesperaPanel } from "./VesperaPanel";

/**
 * Step 1 of the import, « Dossier ». Before anything, the smart telescopes
 * are looked for: a Seestar or a DWARF plugged in pre-fills « Vos images »
 * with its folder (P2); several devices are listed, each with its button; a
 * Vespera is read over its Wi-Fi (`VesperaPanel`); with nothing found, the
 * person chooses the folder of their images (P2b). « Facultatif » (a folder
 * per calibration type and the logs) is always shown, never folded. Then, on
 * the same page, the reading with its bar and « Trouvé jusqu'ici » (P2c).
 */
export function FoldersStep({ onHome }: { onHome?: () => void } = {}) {
  const { t, locale } = useI18n();
  const imp = useImport();
  const { state } = imp;
  const choices = state.choices;
  const device = state.device;
  const view = deviceView(device);
  const ready = windowReady(choices);
  // Without a space the detection cannot start: said at once, by the button
  // (`null` while the connection is not read yet: nothing held back).
  const unpaired = useCapabilities().state?.paired === false;
  const rule = footRule(state, { ready, unpaired });
  const block = startBlock({ ready, unpaired });
  const search = imp.device.search;
  const release = useRef(imp.device.release);
  release.current = imp.device.release;

  // The devices are looked for when the step opens (never during a reading).
  useEffect(() => {
    if (!state.device.searched && !state.device.searching && !state.scan)
      search();
    // Once per opening of the step.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);
  // The page left while the computer is on a Vespera's network (not during a
  // copy): back to its own network.
  useEffect(() => () => release.current(), []);

  if (state.scan) {
    const scan = state.scan;
    const lines = foundLines(
      t,
      (key, count) => pluralText(t, locale, key, count),
      scan.found,
    );
    return (
      <>
        {device.picked && <UsbCard device={device.picked} />}
        <BackNotice />
        <div className="as-detect-scan" role="status">
          <ScanHead
            read={scan.read}
            total={scan.total}
            walked={scan.walked}
            folder={scan.folder}
            phase={scan.phase}
          />
          {scan.total > 0 && scan.current && (
            <p
              className="as-detect-scan__current as-selectable"
              title={scan.current}
            >
              {displayPath(scan.current, homeOf(scan.current))}
            </p>
          )}
          {lines && (
            <ul className="as-detect-scan__found">
              <li>
                <Icon name="check" />
                <span>{lines.found}</span>
              </li>
              {lines.files && (
                <li>
                  <Icon name="check" />
                  <span>{lines.files}</span>
                </li>
              )}
              {lines.solving && (
                <li className="is-later">
                  <Icon name="clock" />
                  <span>{lines.solving}</span>
                </li>
              )}
            </ul>
          )}
        </div>
        <WizardFoot
          secondary={
            rule.secondary && {
              label: secondaryLabel(t, rule.secondary),
              onClick: imp.stopScan,
              className: "as-detect-stop",
            }
          }
        />
      </>
    );
  }

  if (view === "searching") {
    return (
      <div className="as-detect-search">
        <Waiting size="inline" label={t("device.searching")} />
      </div>
    );
  }
  if (view === "vespera") return <VesperaPanel />;

  return (
    <>
      <DeviceHead view={view} />
      <section
        className="as-detect-optional"
        aria-label={t("detect.optional.title")}
      >
        <h2 className="as-detect-optional__title">
          {t("detect.optional.title")}
        </h2>
        <p className={helpTextClassName}>{t("detect.optional.lead")}</p>
        {OPTIONAL_SLOTS.map((slot) => (
          <FolderRow
            key={slot}
            slot={slot}
            folder={choices[slot] as string | null}
            onFolder={(folder) =>
              imp.setChoices(withFolder(choices, slot, folder))
            }
          />
        ))}
      </section>
      <label className="as-detect-subfolders">
        <input
          type="checkbox"
          checked={choices.subfolders}
          onChange={(event) =>
            imp.setChoices({ ...choices, subfolders: event.target.checked })
          }
        />
        <span>{t("detect.subfolders")}</span>
      </label>
      <InfoLine
        line={t("detect.readOnly")}
        details={<p>{t("detect.readOnlyDetails")}</p>}
      />
      <Notice tone="error" reveal>
        {state.error}
      </Notice>
      <WizardFoot
        message={
          block === "unpaired" ? (
            <p className={`${helpTextClassName} as-detect-foot__why`}>
              <Icon name="lock" />
              <span>{t("detect.unpaired")}</span>
              {onHome && (
                <button
                  type="button"
                  className={`${buttonClassName("link")} as-detect-home`}
                  onClick={onHome}
                >
                  {t("detect.openHome")}
                </button>
              )}
            </p>
          ) : (
            block === "needImages" && (
              <p className={`${helpTextClassName} as-detect-foot__why`}>
                <Icon name="lock" />
                {t("detect.needImages")}
              </p>
            )
          )
        }
        primary={
          rule.primary && {
            label: plainPrimaryLabel(t, "startScan"),
            onClick: () => imp.startScan(),
            enabled: rule.primary.enabled,
            className: "as-detect-start",
          }
        }
      />
    </>
  );
}

/** What stands above « Facultatif »: the device found, the devices to
 * choose from, or « Vos images ». */
function DeviceHead({ view }: { view: DeviceView }) {
  const { t } = useI18n();
  const imp = useImport();
  const { state } = imp;
  const device = state.device;
  const choices = state.choices;
  const other = (
    <div className="as-actions as-actions--start">
      <button
        type="button"
        className={`${buttonClassName("link")} as-detect-other`}
        onClick={imp.device.ownFolder}
      >
        {t("device.otherFolder")}
      </button>
    </div>
  );
  // A Vespera that answered on the computer's network is connected: read at
  // once, no « Vérifier la connexion ».
  const connectedCard = (key: string, path: string) => (
    <DeviceCard
      key={key}
      icon="wifi"
      name="Vespera"
      path={path}
      badge={
        <span className={badgeClassName("success")}>
          {t("vespera.badge.connected")}
        </span>
      }
      action={
        <button
          type="button"
          className={`${buttonClassName("tertiary")} as-vespera-read`}
          onClick={imp.device.readConnected}
        >
          {t("device.read")}
        </button>
      }
    />
  );
  const vesperaCards = device.vesperas.map((network) =>
    device.answering && network.connected ? (
      connectedCard(
        network.ssid,
        t("vespera.network", { network: network.ssid }),
      )
    ) : (
      <DeviceCard
        key={network.ssid}
        icon="wifi"
        name="Vespera"
        path={t("vespera.network", { network: network.ssid })}
        badge={
          <span className={badgeClassName("neutral")}>
            {t("vespera.badge.found")}
          </span>
        }
        action={
          <button
            type="button"
            className={buttonClassName("tertiary")}
            onClick={() => imp.device.pickVespera(network.ssid)}
          >
            {t("vespera.connectShort")}
          </button>
        }
      />
    ),
  );
  if (answeringUnlisted(device))
    vesperaCards.push(connectedCard("answering", t("vespera.networkUnknown")));
  if (view === "usb" && device.picked) {
    return (
      <>
        <UsbCard device={device.picked} />
        {vesperaCards.length > 0 && (
          <div className="as-device-list" role="list">
            {vesperaCards}
          </div>
        )}
        <WifiLine />
        {other}
      </>
    );
  }
  if (view === "choose") {
    return (
      <>
        <div className="as-device-list" role="list">
          {device.devices.map((found) => (
            <DeviceCard
              key={`${found.kind}:${found.folder}`}
              icon="usb"
              name={found.name}
              path={t("device.name", {
                volume: found.volume,
                path: found.volumePath,
                folder: found.folderName,
              })}
              badge={
                <span className={badgeClassName("success")}>
                  {t("device.plugged")}
                </span>
              }
              action={
                <button
                  type="button"
                  className={buttonClassName("tertiary")}
                  onClick={() => imp.device.pick(found)}
                >
                  {t("device.read", { device: found.name })}
                </button>
              }
            />
          ))}
          {vesperaCards}
        </div>
        <WifiLine />
        {other}
      </>
    );
  }
  // Nothing found, or the person's own folder: « Vos images ».
  return (
    <>
      {view === "none" && <WifiLine />}
      {view === "none" && !device.wifiSearching && !device.namesUnknown && (
        <div className="as-notice as-notice--neutral as-notice--inline as-detect-none">
          <span>{t("device.none")}</span>
          <button
            type="button"
            className={buttonClassName("link")}
            disabled={device.searching}
            onClick={imp.device.search}
          >
            {t("device.searchAgain")}
          </button>
        </div>
      )}
      <FolderRow
        slot="fits"
        folder={choices.fits}
        onFolder={(folder) =>
          imp.setChoices(withFolder(choices, "fits", folder))
        }
      />
      {imp.lastImages && imp.lastImages !== choices.fits && (
        <p className={`${helpTextClassName} as-detect-last`}>
          <span>{t("detect.lastFolderLabel")}</span>
          <span className="as-selectable" title={imp.lastImages}>
            {displayPath(imp.lastImages, homeOf(imp.lastImages))}
          </span>
          <button
            type="button"
            className={buttonClassName("link")}
            onClick={() =>
              imp.setChoices(withFolder(choices, "fits", imp.lastImages))
            }
          >
            {t("detect.useLastFolder")}
          </button>
        </p>
      )}
    </>
  );
}

/** The Wi-Fi's line: a mini-loader while it is looked for (the devices
 * plugged in are already shown); when the system hid the names of the
 * networks, the way to read a Vespera all the same: join its network by
 * hand, then « Vérifier la connexion ». */
function WifiLine() {
  const { t } = useI18n();
  const imp = useImport();
  const device = imp.state.device;
  // macOS refuses the local network: the message stays while the next try
  // runs, with its button waiting, until the answer replaces it.
  if (device.blocked)
    return (
      <Notice tone="warning" reveal>
        <p>{t("errors.local_network_blocked")}</p>
        <div className="as-actions as-actions--start">
          <button
            type="button"
            className={`${buttonClassName("tertiary")} as-detect-retry`}
            disabled={device.searching || device.wifiSearching}
            onClick={imp.device.search}
          >
            {device.wifiSearching ? (
              <Waiting size="inline" label={t("device.retry")} />
            ) : (
              t("device.retry")
            )}
          </button>
        </div>
      </Notice>
    );
  if (device.wifiSearching) {
    return (
      <div className="as-detect-search as-detect-wifi" role="status">
        <Waiting size="inline" label={t("device.wifiSearching")} />
      </div>
    );
  }
  if (!device.namesUnknown || device.vesperas.length > 0 || device.answering)
    return null;
  return (
    <>
      <div
        className="as-notice as-notice--neutral as-detect-wifi-hidden"
        role="status"
      >
        <p>{t("vespera.hidden")}</p>
        <div className="as-actions as-actions--start">
          <button
            type="button"
            className={`${buttonClassName("tertiary")} as-vespera-check`}
            disabled={device.handChecking}
            onClick={imp.device.checkByHand}
          >
            {device.handChecking ? (
              <Waiting size="inline" label={t("vespera.manual.check")} />
            ) : (
              t("vespera.manual.check")
            )}
          </button>
          <button
            type="button"
            className={buttonClassName("link")}
            disabled={device.searching || device.wifiSearching}
            onClick={imp.device.search}
          >
            {t("device.searchAgain")}
          </button>
        </div>
      </div>
      <Notice tone="error" reveal>
        {device.handError}
      </Notice>
    </>
  );
}

/** A device plugged in over USB, as P2 shows it. */
export function UsbCard({ device }: { device: FoundDevice }) {
  const { t } = useI18n();
  return (
    <DeviceCard
      icon="usb"
      name={device.name}
      path={t("device.name", {
        volume: device.volume,
        path: device.volumePath,
        folder: device.folderName,
      })}
      badge={
        <span className={badgeClassName("success")}>{t("device.plugged")}</span>
      }
    />
  );
}

/** The card of a device: its drawing, its name, where it is, its state, and
 * its button when it is one of several. */
export function DeviceCard({
  icon,
  name,
  path,
  badge,
  action,
}: {
  icon: "usb" | "wifi";
  name: string;
  path: string;
  badge: ReactNode;
  action?: ReactNode;
}) {
  return (
    <div className="as-device" role="listitem">
      <span className="as-card__avatar">
        <Icon name={icon} />
      </span>
      <div className="as-device__body">
        <span className="as-device__name">{name}</span>
        <span className="as-device__path as-selectable">{path}</span>
      </div>
      {badge}
      {action}
    </div>
  );
}

function FolderRow({
  slot,
  folder,
  onFolder,
}: {
  slot: DetectSlot;
  folder: string | null;
  onFolder: (folder: string | null) => void;
}) {
  const { t } = useI18n();
  async function choose() {
    const chosen = await chooseFolder(folder).catch(() => null);
    if (chosen) onFolder(chosen);
  }
  return (
    <div className="as-detect-folder" data-slot={slot}>
      <p className="as-detect-folder__label">
        <strong>
          {slot === "fits"
            ? t("detect.images.label")
            : t(`detect.folder.${slot}`)}
        </strong>
        <span>
          {slot === "fits"
            ? t("detect.images.hint")
            : slot === "logs"
              ? t("detect.folder.logsHint")
              : t("detect.optional")}
        </span>
      </p>
      <div className="as-detect-folder__line">
        <span
          className={
            folder
              ? "as-detect-folder__path"
              : "as-detect-folder__path is-empty"
          }
          title={folder ?? undefined}
        >
          <Icon name="folder" />
          <span className="as-selectable">
            {folder ? displayPath(folder, homeOf(folder)) : t("detect.none")}
          </span>
        </span>
        {folder && (
          <button
            type="button"
            className={`${buttonClassName("link")} as-detect-folder__remove`}
            onClick={() => onFolder(null)}
          >
            {t("detect.remove")}
          </button>
        )}
        <button
          type="button"
          className={`${buttonClassName("tertiary")} as-detect-folder__choose`}
          onClick={() => void choose()}
        >
          {folder ? t("detect.changeFolder") : t("detect.chooseFolder")}
        </button>
      </div>
    </div>
  );
}
