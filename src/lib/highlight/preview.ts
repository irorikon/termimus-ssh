import type { TerminalSemanticColors } from "../terminalThemes";
import { BUILTIN_PROFILES, DEFAULT_PROFILE_ID } from "./builtins";
import { resolveHighlightColor } from "./color";
import { matchLine } from "./match";
import { resolveProfile, toMatchRules } from "./resolve";

/** One run of preview text, styled the way the live overlay would paint it. */
export interface PreviewSegment {
  text: string;
  color?: string;
  background?: string;
  underline?: boolean;
}

export interface PreviewHighlighterOptions {
  /** Highlighting is on/off in Settings. */
  enabled?: boolean;
  /** Qualified ids (`profile/rule`) of built-in rules turned off in Settings. */
  disabledRules?: readonly string[];
}

/**
 * Highlights Settings preview lines with the same profile, rules and colour
 * resolution as the live terminal overlay, so the preview can only colour
 * what the terminal itself would colour. Synchronous: preview lines are
 * short and few, so they run here instead of in the matcher worker.
 */
export function createPreviewHighlighter(
  colors: TerminalSemanticColors,
  opts: PreviewHighlighterOptions = {}
): (text: string) => PreviewSegment[] {
  if (opts.enabled === false) {
    return (text) => [{ text }];
  }
  const rules = resolveProfile(
    DEFAULT_PROFILE_ID,
    BUILTIN_PROFILES,
    new Set(opts.disabledRules ?? [])
  );
  const matchRules = toMatchRules(rules);
  const byId = new Map(rules.map((r) => [r.qualifiedId, r]));

  return (text) => {
    const segments: PreviewSegment[] = [];
    let at = 0;
    for (const span of matchLine(text, matchRules)) {
      const rule = byId.get(span.ruleId);
      const color = rule && resolveHighlightColor(rule.color, colors);
      if (!rule || !color) continue;
      if (span.start > at) segments.push({ text: text.slice(at, span.start) });
      const background = resolveHighlightColor(rule.background, colors);
      segments.push({
        text: text.slice(span.start, span.end),
        color,
        ...(background ? { background } : {}),
        ...(rule.underline ? { underline: true } : {}),
      });
      at = span.end;
    }
    if (at < text.length) segments.push({ text: text.slice(at) });
    return segments;
  };
}
