import { test, expect } from "bun:test";
import { isShellPromptTitle } from "./terminalTitle";

test("user@host prompt titles are the shell's own, not a program title", () => {
  expect(isShellPromptTitle("zhangjie@yunqi-3-new: ~")).toBe(true);
  expect(isShellPromptTitle("zhangjie@yunqi-3-new: /var/www/html")).toBe(true);
  expect(isShellPromptTitle("zhangjie@yunqi-3-new:~/src")).toBe(true);
  expect(isShellPromptTitle("zhangjie@yunqi-3-new")).toBe(true);
  expect(isShellPromptTitle("zhangjie@yunqi-3-new: ~/proj (main)")).toBe(true);
  expect(isShellPromptTitle("  root@box: ~#  ")).toBe(true);
  expect(isShellPromptTitle("user@host:")).toBe(true);
});

test("host: path prompt titles (macOS default) are the shell's own", () => {
  expect(isShellPromptTitle("macbook: ~")).toBe(true);
  expect(isShellPromptTitle("macbook: ~/Documents")).toBe(true);
  expect(isShellPromptTitle("macbook: /tmp")).toBe(true);
});

test("titles a program sets are kept", () => {
  expect(isShellPromptTitle("vim nginx.conf")).toBe(false);
  expect(isShellPromptTitle("nvim /etc/hosts")).toBe(false);
  expect(isShellPromptTitle("htop")).toBe(false);
  expect(isShellPromptTitle("tmux")).toBe(false);
  expect(isShellPromptTitle("capture: 12 files")).toBe(false);
  expect(isShellPromptTitle("build 3/10")).toBe(false);
  // Same shape as a prompt title, but the tail is not a path.
  expect(isShellPromptTitle("deploy@prod: build 3/10")).toBe(false);
  expect(isShellPromptTitle("zhangjie@yunqi-3-new: 3 jobs left")).toBe(false);
});

test("an empty title counts as no title", () => {
  expect(isShellPromptTitle("")).toBe(true);
  expect(isShellPromptTitle("   ")).toBe(true);
});
