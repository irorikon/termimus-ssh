import { test, expect } from "bun:test";
import {
  DEFAULT_TERMINAL_THEME_ID,
  TERMINAL_THEMES,
  getTerminalTheme,
  type TerminalSemanticColors,
} from "./terminalThemes";

/** The 16 ANSI slots every theme must define. */
const ANSI_SLOTS = [
  "black",
  "red",
  "green",
  "yellow",
  "blue",
  "magenta",
  "cyan",
  "white",
  "brightBlack",
  "brightRed",
  "brightGreen",
  "brightYellow",
  "brightBlue",
  "brightMagenta",
  "brightCyan",
  "brightWhite",
] as const;

type AnsiSlot = (typeof ANSI_SLOTS)[number];

/** The palette slot each semantic role resolves to in every theme. */
const EXPECTED_SLOT: Record<keyof TerminalSemanticColors, AnsiSlot> = {
  error: "red",
  warning: "yellow",
  success: "green",
  info: "blue",
  debug: "magenta",
  ip: "cyan",
  mac: "brightCyan",
  command: "brightGreen",
};

test("every theme defines the full 16-colour ANSI palette", () => {
  for (const theme of TERMINAL_THEMES) {
    for (const slot of ANSI_SLOTS) {
      const hex = theme.xterm[slot] ?? "";
      expect([theme.id, slot, /^#[0-9a-f]{6}$/i.test(hex)]).toEqual([theme.id, slot, true]);
    }
  }
});

test("semantic roles resolve to the same palette slot in every theme", () => {
  for (const theme of TERMINAL_THEMES) {
    for (const [role, slot] of Object.entries(EXPECTED_SLOT) as Array<
      [keyof TerminalSemanticColors, AnsiSlot]
    >) {
      // Solarized's bright slots are base tones (brightGreen is grey), so its
      // prompt uses the palette's real green instead.
      const expected =
        theme.id === "solarized-dark" && role === "command"
          ? theme.xterm.green
          : theme.xterm[slot];
      expect([theme.id, role, theme.semantic[role]]).toEqual([theme.id, role, expected]);
    }
  }
});

test("semantic colours are always entries of the theme's own ANSI palette", () => {
  for (const theme of TERMINAL_THEMES) {
    const palette = ANSI_SLOTS.map((s) => (theme.xterm[s] ?? "").toLowerCase());
    for (const [role, color] of Object.entries(theme.semantic)) {
      expect([theme.id, role, palette.includes(color.toLowerCase())]).toEqual([
        theme.id,
        role,
        true,
      ]);
    }
  }
});

test("theme ids are unique and lookups fall back to the first theme", () => {
  expect(new Set(TERMINAL_THEMES.map((t) => t.id)).size).toBe(TERMINAL_THEMES.length);
  expect(getTerminalTheme(DEFAULT_TERMINAL_THEME_ID).id).toBe(DEFAULT_TERMINAL_THEME_ID);
  expect(getTerminalTheme("no-such-theme").id).toBe(TERMINAL_THEMES[0].id);
  for (const theme of TERMINAL_THEMES) {
    expect([theme.id, theme.label.length > 0, theme.description.length > 0]).toEqual([
      theme.id,
      true,
      true,
    ]);
  }
});
