import { useState } from "react";

/** A name that is saved with Return, or when the user goes on. Give it `value` as its key too. */
export function Field(props: {
  label: string;
  value: string;
  placeholder?: string;
  save: (value: string) => void;
}) {
  const { label, value, placeholder } = props;
  const [draft, setDraft] = useState(value);
  const save = () => {
    if (draft.trim() !== value) props.save(draft);
  };
  return (
    <input
      type="text"
      aria-label={label}
      placeholder={placeholder}
      value={draft}
      maxLength={200}
      onChange={({ target }) => setDraft(target.value)}
      onBlur={save}
      onKeyDown={(event) => event.key === "Enter" && !event.nativeEvent.isComposing && save()}
    />
  );
}
