import { useEffect, useRef, type ReactNode } from "react";

import { noticeClassName, type BadgeTone } from "../theme";
import { Icon, type IconName } from "./Icon";

/**
 * The one shared success/warning/error/neutral banner every screen uses so
 * these four states stay visually and semantically consistent across the
 * app ("états succès/avertissement/erreur cohérents"). Renders nothing
 * when there is no message, so screens can pass a possibly-null string
 * directly.
 *
 * With an `icon` the banner leads with it (`info`: « ⓘ »): the message that
 * informs, tinted like the others, never a warning.
 *
 * With `reveal` the banner is scrolled into view each time its message
 * changes: an error said below the fold is never missed.
 */
export function Notice({
  tone,
  icon,
  reveal,
  children,
}: {
  tone: BadgeTone;
  icon?: IconName;
  reveal?: boolean;
  children: ReactNode;
}) {
  const box = useRef<HTMLDivElement>(null);
  const said = typeof children === "string" ? children : null;
  useEffect(() => {
    if (reveal && children)
      box.current?.scrollIntoView?.({ block: "center", behavior: "smooth" });
    // Again only when the message changes.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [reveal, said, !children]);
  if (!children) {
    return null;
  }
  return (
    <div
      ref={box}
      className={[
        noticeClassName(tone),
        icon ? "as-notice--icon" : "",
        // An error or a warning is copied as it is read, to be sent or looked up.
        tone === "error" || tone === "warning" ? "as-selectable" : "",
      ]
        .filter(Boolean)
        .join(" ")}
      role={tone === "error" ? "alert" : "status"}
    >
      {icon && <Icon name={icon} className="as-notice__icon" />}
      {icon ? <div className="as-notice__body">{children}</div> : children}
    </div>
  );
}
