/** Finds in a text what the search of src/review.rs found there, to mark it. */

const fold = (text: string) => text.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase();

const tokens = (text: string) => fold(text).match(/[\p{L}\p{N}]+/gu) ?? [];

/** The text in parts, of which every second one starts with a word of the query. */
export function mark(text: string, query: string) {
  const wanted = tokens(query);
  const parts = [""];
  let end = 0;
  for (const { 0: word, index } of text.matchAll(/[\p{L}\p{N}\p{M}]+/gu)) {
    const folded = fold(word);
    if (!wanted.some((start) => folded.startsWith(start))) continue;
    parts[parts.length - 1] += text.slice(end, index);
    end = index + word.length;
    parts.push(word, "");
  }
  parts[parts.length - 1] += text.slice(end);
  return parts;
}

/** The text from shortly before the first marked word on. */
export function excerpt(text: string, query: string) {
  const before = mark(text, query)[0]!;
  if (before.length === text.length || before.length < 40) return text;
  const start = before.lastIndexOf(" ", before.length - 20);
  return start > 0 ? `…${text.slice(start + 1)}` : text;
}
