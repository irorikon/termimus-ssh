/**
 * Terminal-set (OSC 0/2) titles.
 *
 * Shells re-emit a title on every prompt that only repeats where you already
 * are — Debian/Ubuntu bash and oh-my-zsh send `user@host: cwd`, macOS sends
 * `host: cwd`. Showing those on a tab replaces the user's own host label
 * ("Jumper") with a host name, so they count as "no title set" and the tab
 * keeps its host/workspace label. Titles a program chooses (vim, htop, tmux,
 * build scripts, capture tools, …) are kept.
 */

/** Longest title kept; a program can set an arbitrarily long one. */
export const MAX_TITLE_LENGTH = 256;

/** `user@host` with an optional `: cwd` / ` cwd` tail, e.g. `zhangjie@box: ~/src`. */
const USER_HOST_TITLE = /^([^\s@/]+)@([^\s@:]+)(?::|\s+)?(.*)$/;

/** `host: cwd`, the macOS default prompt title, e.g. `macbook: ~/src`. */
const HOST_PATH_TITLE = /^[^\s@:/]+:\s*[~/]/;

/** A tail that is only a path: `~`, `~/src`, `/var/log`, `./x`. */
const PATH_TAIL = /^(?:~|\/|\.{1,2}\/)/;

/**
 * True when an OSC 0/2 title is the default shell prompt title rather than a
 * title a program chose, e.g. `zhangjie@yunqi-3-new: ~` or `macbook: /tmp`.
 */
export function isShellPromptTitle(title: string): boolean {
  const trimmed = title.trim();
  if (!trimmed) return true;

  const userHost = USER_HOST_TITLE.exec(trimmed);
  if (userHost) {
    const tail = userHost[3].trim();
    // `user@host`, `user@host: ~`, `user@host: /var/log`, `user@host:~/src`.
    // `user@host: 3 jobs left` is a program's own title and is kept.
    return tail === "" || PATH_TAIL.test(tail);
  }

  // `host: ~/src` / `host: /var/log` (macOS). A bare `host` is not matched
  // here: without an `@` it could be any program's one-word title.
  return HOST_PATH_TITLE.test(trimmed);
}
