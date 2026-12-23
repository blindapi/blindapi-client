// What the client says while it works. Nothing by default: a program that wants the lines
// gives the client a `logger` (`console`, or any logging library's logger with `debug`,
// `info`, `warn` and `error`) and, if it likes, a `logLevel`.
//
// The lines are the Rust library's own (`sdk/src/logs.rs`), handed over by the module
// (`wasm/src/logs.rs`), so they are worded as the command-line program and the Python
// package word them. At `info`: the stages of a first run in the library's sentences (that
// it happens once, its megabytes every tenth of the way, that it is finished) and every
// change of a session the client waits on, the wait for a machine said once. The rest of
// the keys, which goes up while the program works, is two lines at `info`, when it starts
// and when the service holds every key, with its megabytes at `debug`. That a request is on
// its way and that its answer has arrived is said at `info` too, before the answer is
// opened: the same lines whether or not it opens. At `debug`: every
// request by method and route, its status, sizes and time (a storage link is named as one,
// never by its address, which signs it). At `warn`: what the library goes on from by
// itself (keys in one upload instead of two, the account's earlier keys replaced, a retired
// key renewed). The one line this package adds is when a session it opened ends and how to
// end it now.
//
// No line holds the secret key, the token, the text sent or anything that comes back of
// it, a vault value or the page: sizes, counts, states, routes, statuses, release names and
// times only (`test/logs.test.ts`).

import type { Wasm } from './native.js';

/** Where the client's lines go: `console` fits, and so does most logging libraries' logger. */
export interface Logger {
  debug(message: string): void;
  info(message: string): void;
  warn(message: string): void;
  error(message: string): void;
}

/** The least a line must be to be said; `silent` says nothing. */
export type LogLevel = 'debug' | 'info' | 'warn' | 'error' | 'silent';

type Said = Exclude<LogLevel, 'silent'>;

const RANKS: Record<LogLevel, number> = { debug: 10, info: 20, warn: 30, error: 40, silent: 50 };

/** @internal The client's lines, held to a level, to a logger or to nowhere. */
export class Log {
  readonly #logger?: Logger;
  readonly #level: LogLevel;

  constructor(logger?: Logger, level: LogLevel = 'info') {
    if (!(level in RANKS)) throw new TypeError(`logLevel is one of ${Object.keys(RANKS).join(', ')}`);
    this.#logger = logger;
    this.#level = level;
  }

  /** Whether a line at `level` would be said. */
  on(level: Said): boolean {
    return this.#logger !== undefined && RANKS[level] >= RANKS[this.#level];
  }

  /** A line under the name of its kind (`blindapi.setup`, `blindapi.session`,
   * `blindapi.http`). What the library says in two lines is two lines here, each with the
   * name before it, so that every line of a program's output says whose it is. */
  say(level: Said, name: string, message: string): void {
    if (!this.on(level)) return;
    for (const line of message.split('\n')) this.#logger![level](`${name}: ${line}`);
  }

  /**
   * Have the module hand the library's lines to this logger. The module has one place its
   * lines go, so a program's clients share it: a client made with a logger sets it, and one
   * made without leaves it as it is.
   */
  attach(wasm: Wasm): void {
    if (this.#logger === undefined || this.#level === 'silent') return;
    wasm.setLogger((level: Said, name: string, message: string) => this.say(level, name, message), this.#level);
  }
}
