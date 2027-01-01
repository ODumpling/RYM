import { type ReactNode, useId, useRef } from "react";
import { InfoCircle } from "./icons";

const WIDTH = 300;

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
        onToggle={({ currentTarget: more, newState }) => {
          if (newState !== "open") return;
          const { left, top, bottom } = button.current!.getBoundingClientRect();
          const below = bottom + 6 + more.offsetHeight < innerHeight;
          more.style.left = `${Math.max(12, Math.min(left - 12, innerWidth - WIDTH - 12))}px`;
          more.style.top = `${below ? bottom + 6 : Math.max(12, top - 6 - more.offsetHeight)}px`;
        }}
      >
        {children}
      </div>
    </>
  );
}
