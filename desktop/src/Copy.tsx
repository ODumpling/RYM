import { useEffect, useState } from "react";

/** Puts the text on the clipboard when the user presses it, and says so for a moment. */
export function Copy(props: { label: string; text: string; describedBy: string }) {
  const { label, text, describedBy } = props;
  const [result, setResult] = useState<"Copied" | "Not copied">();
  useEffect(() => {
    if (!result) return;
    const timer = setTimeout(() => setResult(undefined), 2000);
    return () => clearTimeout(timer);
  }, [result]);
  return (
    <>
      <span role="status" className="spoken">
        {result}
      </span>
      <button
        className="copy"
        aria-describedby={describedBy}
        onClick={() =>
          navigator.clipboard.writeText(text).then(
            () => setResult("Copied"),
            () => setResult("Not copied"),
          )
        }
      >
        {result ?? label}
      </button>
    </>
  );
}
