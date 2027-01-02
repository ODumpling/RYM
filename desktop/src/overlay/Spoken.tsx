import { describe, type Working } from "./view";
import { useClock, type Voice } from "./voice";

/** What a screen reader gets, in the same words for every theme. */
export function Spoken(props: { view: Working; mode: string | null; voice: Voice }) {
  const { view, mode, voice } = props;
  const time = useClock(voice);
  const { label, hint, words, context } = describe(view, mode);
  return (
    <div className="sr-only">
      {view.state === "recording" ? (
        <div>
          <span>Recording</span>
          {label && <span>{label}</span>}
          <span role="timer">{time ?? "0:00"}</span>
        </div>
      ) : (
        <div>
          <span>{`${label}…`}</span>
          {hint && <span>{hint}</span>}
        </div>
      )}
      {words && (
        <p>
          {words.stable} <span>{words.provisional}</span>
        </p>
      )}
      {context.length > 0 && (
        <ul>
          {context.map((line) => (
            <li key={line}>{line}</li>
          ))}
        </ul>
      )}
    </div>
  );
}
