import { type ReactNode, useId, useRef } from "react";
import { InfoCircle } from "./icons";

/** Puts a popover that opens next to its button, where it fits. */
export function putBelow(button: HTMLElement, popover: HTMLElement) {
  const { left, top, bottom } = button.getBoundingClientRect();
  const { offsetWidth: width, offsetHeight: height } = popover;
  const below = bottom + 6 + height < innerHeight;
  popover.style.left = `${Math.max(12, Math.min(left - 12, innerWidth - width - 12))}px`;
  popover.style.top = `${below ? bottom + 6 : Math.max(12, top - 6 - height)}px`;
}

/** A button that opens more about something, for what the user rarely needs. */
export function Info({ label, children }: { label: string; children: ReactNode }) {
  const id = useId();
  const button = useRef<HTMLButtonElement>(null);
  return (
    <>
      <button
        ref={button}
        type="button"
        className="info"
        aria-label={`About ${label}`}
        popoverTarget={id}
      >
        <InfoCircle />
      </button>
      <div
        id={id}
        popover="auto"
        className="more"
        onToggle={({ currentTarget, newState }) =>
          newState === "open" && putBelow(button.current!, currentTarget)
        }
      >
        {children}
      </div>
    </>
  );
}
