"use client";

import { useEffect } from "react";
import {
  preloadTableAssets,
  unlockAudioOnFirstGesture,
  whenIdle,
} from "./asset-preload";
import { isReducedDataMode } from "./reduced-data-mode";
import { isReducedMotion } from "./reduced-motion";
import { primeAudio } from "./sound-engine";

let preloadedThisSession = false;

/**
 * After the table mounts, warm the first-hand assets while the browser is idle
 * and unlock audio on the first gesture (Issue #938). Runs once per page load
 * and does nothing for players in reduced-data mode or with reduced motion on
 * (the in-app setting from #931, or the OS `prefers-reduced-motion`).
 */
export function useTableAssetPreload(): void {
  useEffect(() => {
    const env = { reducedData: isReducedDataMode(), prefersReducedMotion: isReducedMotion() };
    if (env.reducedData || env.prefersReducedMotion) return;

    const stopUnlock = unlockAudioOnFirstGesture(primeAudio);
    let cancelIdle = () => {};
    if (!preloadedThisSession) {
      preloadedThisSession = true;
      cancelIdle = whenIdle(() => {
        void preloadTableAssets(env);
      });
    }
    return () => {
      stopUnlock();
      cancelIdle();
    };
  }, []);
}
