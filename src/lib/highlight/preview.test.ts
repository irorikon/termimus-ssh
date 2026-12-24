import { test, expect } from "bun:test";
import { createPreviewHighlighter } from "./preview";
import { TERMINAL_THEMES, getTerminalTheme } from "../terminalThemes";

const colors = getTerminalTheme("obsidian").semantic;

test("segments always join back to the input line", () => {
  const highlight = createPreviewHighlighter(colors);
  for (const line of [
    "root@termimus:~$ ssh admin@192.168.1.10 -p 2200",
    "INFO: connected — session ready [0O 1lI != <= >=]",
    "WARNING: cipher fallback negotiated for 192.168.1.10:22",
    "error: failed to reach 00:1a:2b:3c:4d:5e — debug trace below",
    "no rule matches this line",
    "",
  ]) {
    expect([line, highlight(line).map((s) => s.text).join("")]).toEqual([line, line]);
  }
});

test("prompt and addresses take the theme colours the live overlay uses", () => {
  const highlight = createPreviewHighlighter(colors);
  const styled = highlight("root@host:~$ ssh 10.0.0.1 -p 22");
  expect(styled.find((s) => s.text === "root@host")?.color).toBe(colors.command);
  expect(styled.find((s) => s.text === "10.0.0.1")?.color).toBe(colors.ip);
});

test("each role is painted with its theme colour", () => {
  const highlight = createPreviewHighlighter(colors);
  const pick = (line: string, text: string) => highlight(line).find((s) => s.text === text);
  expect(pick("error: failed", "error")?.color).toBe(colors.error);
  expect(pick("WARNING: deprecated", "WARNING")?.color).toBe(colors.warning);
  expect(pick("OK: passed", "passed")?.color).toBe(colors.success);
  expect(pick("INFO: notice", "INFO")?.color).toBe(colors.info);
  expect(pick("DEBUG trace", "trace")?.color).toBe(colors.debug);
  expect(pick("mac 00:1a:2b:3c:4d:5e", "00:1a:2b:3c:4d:5e")?.color).toBe(colors.mac);
  expect(pick("fe80::1", "fe80::1")?.color).toBe(colors.ip);
});

test("disabled rules leave their text unstyled, the rest still highlighted", () => {
  const all = createPreviewHighlighter(colors);
  const noPrompt = createPreviewHighlighter(colors, { disabledRules: ["common/prompt"] });
  const line = "root@host 10.0.0.1";
  expect(all(line).find((s) => s.text === "root@host")?.color).toBe(colors.command);
  expect(noPrompt(line).find((s) => s.text === "root@host")?.color).toBeUndefined();
  expect(noPrompt(line).find((s) => s.text === "10.0.0.1")?.color).toBe(colors.ip);
});

test("highlighting switched off leaves the whole line plain", () => {
  const off = createPreviewHighlighter(colors, { enabled: false });
  expect(off("error: failed 10.0.0.1")).toEqual([{ text: "error: failed 10.0.0.1" }]);
});

test("the prompt gets the theme's bold green — what a shell prompt is painted with", () => {
  for (const theme of TERMINAL_THEMES) {
    const segments = createPreviewHighlighter(theme.semantic)("root@host:~# uptime");
    const color = segments.find((s) => s.text === "root@host")?.color;
    // Solarized's bright slots are base tones, so its prompt keeps the green.
    const expected = theme.id === "solarized-dark" ? theme.xterm.green : theme.xterm.brightGreen;
    expect([theme.id, color]).toEqual([theme.id, theme.semantic.command]);
    expect([theme.id, color]).toEqual([theme.id, expected]);
  }
});
