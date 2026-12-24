import type { TerminalSemanticColors } from "../terminalThemes";
import type { ColorRef } from "./types";

/**
 * Colour resolution shared by the live highlighter overlay and the Settings
 * preview, so both turn a rule's colour token into the same `#RRGGBB`.
 */

/** xterm decorations only accept #RRGGBB — strip alpha / expand shorthand. */
export function toRgbHex(color: string | undefined): string | undefined {
  const m = color ? /^#([0-9a-fA-F]{3,8})$/.exec(color.trim()) : null;
  if (!m) return undefined;
  let hex = m[1];
  if (hex.length === 3 || hex.length === 4) {
    hex = hex
      .slice(0, 3)
      .split("")
      .map((c) => c + c)
      .join("");
  } else if (hex.length > 6) {
    hex = hex.slice(0, 6);
  }
  return hex.length === 6 ? `#${hex}` : undefined;
}

/** A rule colour token (`error`, `ip`, ...) → theme colour; `#rrggbb` passes through. */
export function resolveHighlightColor(
  ref: ColorRef | undefined,
  colors: TerminalSemanticColors
): string | undefined {
  if (!ref) return undefined;
  if (ref.startsWith("#")) return toRgbHex(ref);
  return toRgbHex(colors[ref as keyof TerminalSemanticColors]);
}
