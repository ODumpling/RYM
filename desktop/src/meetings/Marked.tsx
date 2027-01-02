import { mark } from "./words";

/** A text with the words of the query marked. */
export function Marked({ text, query }: { text: string; query: string }) {
  if (!query) return text;
  return mark(text, query).map((part, index) =>
    index % 2 === 1 ? <mark key={index}>{part}</mark> : part,
  );
}
