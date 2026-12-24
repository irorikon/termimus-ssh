import { useMemo } from "react";
import { createPreviewHighlighter } from "../../lib/highlight/preview";
import type { TerminalTheme } from "../../lib/terminalThemes";
import type { HighlightSettings } from "../../stores/terminalThemeMigrate";
import type { TerminalFontSettings } from "../../stores/useTerminalThemeStore";

/** Sample output shown in the preview — highlighted by the real rules. */
const PREVIEW_LINES = [
  "root@termimus:~$ ssh admin@192.168.1.10 -p 2200",
  "INFO: connected — session ready [0O 1lI != <= >=]",
  "WARNING: cipher fallback negotiated for 192.168.1.10:22",
  "error: failed to reach 00:1a:2b:3c:4d:5e — debug trace below",
];

/** Fake terminal preview — plain divs, never a real xterm instance. */
export function TerminalPreview({
  theme,
  font,
  highlight,
}: {
  theme: TerminalTheme;
  font?: TerminalFontSettings;
  highlight?: HighlightSettings;
}) {
  const fg = theme.xterm.foreground ?? "#f0f6fc";
  const bg = theme.xterm.background ?? "#0a0e14";
  const enabled = highlight?.enabled ?? true;
  const disabledRules = highlight?.disabledBuiltinRules;

  // Same profile, rules and colour resolution as the live overlay, so the
  // preview can only colour what the terminal itself would colour, in the
  // same theme colour.
  const lines = useMemo(() => {
    const highlightLine = createPreviewHighlighter(theme.semantic, {
      enabled,
      disabledRules,
    });
    return PREVIEW_LINES.map((line) => highlightLine(line));
  }, [theme, enabled, disabledRules]);

  return (
    <div
      className="overflow-hidden rounded-xl border border-[var(--border)] select-text shadow-sm"
      style={{
        background: bg,
        color: fg,
        fontFamily: font?.fontFamily || "'JetBrains Mono', 'Symbols Nerd Font Mono', 'Symbols Nerd Font', 'Fira Code', monospace",
        fontSize: font?.fontSize ? `${Math.min(font.fontSize, 13)}px` : "12px",
        lineHeight: font?.lineHeight || 1.35,
        fontWeight: font?.fontWeight,
      }}
    >
      <div className="flex items-center justify-between border-b border-white/10 px-3 py-2 opacity-75 font-sans">
        <div className="flex items-center gap-1.5">
          <span className="h-2.5 w-2.5 rounded-full bg-[#ff5f57]" />
          <span className="h-2.5 w-2.5 rounded-full bg-[#febc2e]" />
          <span className="h-2.5 w-2.5 rounded-full bg-[#28c840]" />
          <span className="ml-2 truncate text-[10px] text-[var(--text-muted)]">
            preview — ssh prod@web-01
          </span>
        </div>
        {font && (
          <span className="text-[10px] font-mono text-[var(--text-muted)] opacity-80">
            {font.fontSize.toFixed(1)}px · lh {font.lineHeight.toFixed(2)}
          </span>
        )}
      </div>
      <div className="space-y-1 p-3.5">
        {lines.map((segments, i) => (
          <div key={i} className="whitespace-pre-wrap break-all">
            {segments.map((seg, j) => (
              <span
                key={j}
                style={{
                  color: seg.color,
                  backgroundColor: seg.background,
                  textDecoration: seg.underline ? "underline" : undefined,
                }}
              >
                {seg.text}
              </span>
            ))}
          </div>
        ))}
      </div>
    </div>
  );
}
