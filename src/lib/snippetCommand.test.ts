import { test, expect } from "bun:test";
import { normalizeSnippetCommand } from "./snippetCommand";

test("leading whitespace is removed", () => {
  expect(normalizeSnippetCommand("  ls -la")).toBe("ls -la");
  expect(normalizeSnippetCommand("\t\t systemctl restart nginx")).toBe(
    "systemctl restart nginx"
  );
  expect(normalizeSnippetCommand("\n  echo hi")).toBe("echo hi");
});

test("trailing spaces and tabs collapse to a single space", () => {
  expect(normalizeSnippetCommand("ls -la   ")).toBe("ls -la ");
  expect(normalizeSnippetCommand("ls -la\t\t")).toBe("ls -la ");
  expect(normalizeSnippetCommand("ls -la \t  ")).toBe("ls -la ");
  expect(normalizeSnippetCommand("  ls -la  ")).toBe("ls -la ");
});

test("no trailing whitespace stays untouched", () => {
  expect(normalizeSnippetCommand("docker ps")).toBe("docker ps");
  expect(normalizeSnippetCommand("  docker ps")).toBe("docker ps");
});

test("trailing newlines are dropped instead of leaving a space", () => {
  expect(normalizeSnippetCommand("echo hi\n")).toBe("echo hi");
  expect(normalizeSnippetCommand("echo hi  \n")).toBe("echo hi");
});

test("interior whitespace and line breaks are preserved", () => {
  expect(normalizeSnippetCommand("  echo a\n  echo b  ")).toBe("echo a\n  echo b ");
  expect(normalizeSnippetCommand("a  b")).toBe("a  b");
});

test("blank input becomes empty", () => {
  expect(normalizeSnippetCommand("")).toBe("");
  expect(normalizeSnippetCommand("   \t\n ")).toBe("");
});

test("normalization is idempotent", () => {
  const once = normalizeSnippetCommand("  ls -la  \t ");
  expect(once).toBe("ls -la ");
  expect(normalizeSnippetCommand(once)).toBe(once);
});
