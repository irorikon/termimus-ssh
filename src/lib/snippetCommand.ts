/**
 * Normalizes a snippet command before it is saved.
 *
 * - Leading whitespace (indentation picked up from a pasted block) is removed.
 * - A trailing run of spaces/tabs, if any, collapses to a single space.
 * - Trailing newlines are dropped so running the snippet doesn't submit an
 *   extra empty line.
 */
export function normalizeSnippetCommand(raw: string): string {
  const withoutLeading = raw.replace(/^\s+/, "");
  const trailingBlanks = /[ \t]*$/.exec(withoutLeading)?.[0] ?? "";
  const body = withoutLeading.replace(/\s+$/, "");
  if (!body) return "";
  return trailingBlanks.length > 0 ? `${body} ` : body;
}
