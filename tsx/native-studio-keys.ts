import { cleanup, keymap, signal, untracked } from "nsh";

import type { StepKeys } from "./native-studio-number";

export type FocusKeys = { onFocus: () => void; onBlur: () => void };
export type KeyActions = Record<string, () => void>;

// why: nsh gives onKeyDown neither to a focused native input nor in headless tests, while a forFocus binding reaches both.
export function focusKeys(actions: KeyActions): FocusKeys {
  let release: (() => void) | null = null;
  const unbind = (): void => {
    release?.();
    release = null;
  };
  cleanup(unbind);
  return {
    onFocus: () => {
      unbind();
      release = keymap.bind(actions, { when: "always", forFocus: true, overFocused: true, repeat: true });
    },
    onBlur: unbind,
  };
}

const fields = signal(0);

export const typing = (): boolean => fields() > 0;

export function typingIn(own: Partial<FocusKeys> = {}): FocusKeys {
  let here = false;
  const count = (now: boolean): void => {
    if (now === here) return;
    here = now;
    fields.set(untracked(fields) + (now ? 1 : -1));
  };
  cleanup(() => count(false));
  return {
    onFocus: () => {
      count(true);
      own.onFocus?.();
    },
    onBlur: () => {
      count(false);
      own.onBlur?.();
    },
  };
}

const STEPS: readonly [prefix: string, keys: StepKeys][] = [
  ["", { shift: false, alt: false }],
  ["shift+", { shift: true, alt: false }],
  ["alt+", { shift: false, alt: true }],
];
const ARROWS: readonly [key: string, x: number, y: number][] = [["left", -1, 0], ["right", 1, 0], ["up", 0, 1], ["down", 0, -1]];

export function arrowKeys(axis: "x" | "y" | "both", go: (x: number, y: number, keys: StepKeys) => void): KeyActions {
  const actions: KeyActions = {};
  for (const [prefix, keys] of STEPS) {
    for (const [key, x, y] of ARROWS) {
      if ((axis === "x" && x === 0) || (axis === "y" && y === 0)) continue;
      actions[prefix + key] = () => go(x, y, keys);
    }
  }
  return actions;
}
