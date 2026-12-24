// The display at a terminal while a call of the client's is running: each step with its time
// and a bar for the one that is under way. What it shows, and when it shows by itself, is the
// Rust library's, which makes the frames; here is only the clock that asks for them.
//
// It is drawn while somebody waits for a call and at no other time, so that it is never over a
// prompt or a program's own output: the last frame of a call takes what was running off the
// screen. Several calls at once are one stretch, from the first that begins to the last that
// ends. The cursor is on between frames and the terminal is in no mode of its own, so a program
// that is stopped leaves nothing to put right.

import type * as Module from '../wasm/blindapi_wasm.js';

/** Where the frames are written. */
export interface Screen {
  columns(): number;
  write(text: string): void;
}

const EVERY_MS = 100;
/** A call that is over sooner shows nothing. */
const FIRST_MS = 300;

/** A program's one display. */
export class Live {
  readonly shown: Module.Display;
  readonly #screen: Screen;
  #calls = 0;
  #timer?: ReturnType<typeof setTimeout>;

  constructor(shown: Module.Display, screen: Screen) {
    this.shown = shown;
    this.#screen = screen;
  }

  /** Draw while `work` is running. */
  async during<T>(work: () => Promise<T>): Promise<T> {
    this.#calls += 1;
    if (this.#calls === 1) this.#next(FIRST_MS);
    try {
      return await work();
    } finally {
      this.#calls -= 1;
      if (this.#calls === 0) {
        clearTimeout(this.#timer);
        this.#write(true);
        this.shown.over();
      }
    }
  }

  #next(wait: number): void {
    this.#timer = setTimeout(() => {
      this.#write(false);
      this.#next(EVERY_MS);
    }, wait);
    // What keeps a program running is its work, and not that it is shown. (In Node.)
    (this.#timer as { unref?: () => void }).unref?.();
  }

  #write(last: boolean): void {
    const [now, columns] = [performance.now() / 1000, this.#screen.columns()];
    const frame = last ? this.shown.leave(now, columns) : this.shown.draw(now, columns);
    if (frame) this.#screen.write(frame);
  }

  /** Draw now, for what a person has to see. Whether there was anything to draw: a terminal can
   * be too narrow for it. */
  now(): boolean {
    const frame = this.shown.draw(performance.now() / 1000, this.#screen.columns());
    if (frame) this.#screen.write(frame);
    return frame !== '';
  }

  /** Take what is running off the screen now, before a callback of the caller's, which may
   * write something. What is still running is drawn again under it. */
  settle(): void {
    if (this.#calls > 0) this.#write(true);
  }

  /** A line for the person that stays, with nothing drawn after it. */
  say(line: string): void {
    this.settle();
    this.#screen.write(`${line}\n`);
  }
}
