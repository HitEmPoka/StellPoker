/**
 * Warm the table's first-hand assets before the first deal (Issue #938).
 *
 * The card faces are drawn with CSS and the sound effects are synthesised with
 * Web Audio, so there is no card sprite sheet or audio file to fetch. What does
 * load on first use, and caused the pop-in and the missed first sound, is:
 *
 * - the seat sprites in `/cat_sprites/`, fetched when the first seats render;
 * - the "Press Start 2P" pixel font used for card ranks and chip counts, which
 *   swaps in after the first paint (`font-display: swap`);
 * - the Web Audio context, which browsers keep suspended until a user gesture.
 *   The first deal sound fires from an effect, not a gesture, so it was dropped.
 *
 * After the table mounts we decode the sprites and load the font while the
 * browser is idle, and unlock audio on the player's first pointer or key
 * press. Nothing is preloaded when the player opted out: reduced-data mode
 * (the in-app toggle or the browser's Save-Data hint) or
 * `prefers-reduced-motion`. The 6–7 MB music tracks are never prefetched.
 */

/** Seat sprites shown on the first deal. */
export const TABLE_SPRITES = [
  "/cat_sprites/17.png",
  "/cat_sprites/18.png",
  "/cat_sprites/19.png",
  "/cat_sprites/20.png",
  "/cat_sprites/21.png",
  "/cat_sprites/bot.png",
] as const;

/** Font face used for card ranks and chip counts. */
export const TABLE_FONT = "10px 'Press Start 2P'";

export interface PreloadEnvironment {
  /** In-app reduced-data toggle or the browser Save-Data hint. */
  reducedData: boolean;
  /** `prefers-reduced-motion: reduce`. */
  prefersReducedMotion: boolean;
}

export type PreloadSkipReason = "reduced-data" | "reduced-motion" | null;

/** Why preloading should be skipped, or `null` to go ahead. */
export function preloadSkipReason(env: PreloadEnvironment): PreloadSkipReason {
  if (env.reducedData) return "reduced-data";
  if (env.prefersReducedMotion) return "reduced-motion";
  return null;
}

export interface PreloadDeps {
  /** Creates an image element; defaults to `new Image()`. */
  createImage?: () => HTMLImageElement;
  /** Loads a font; defaults to `document.fonts.load`. */
  loadFont?: (font: string) => Promise<unknown>;
}

export interface PreloadResult {
  skipped: PreloadSkipReason;
  images: { url: string; ok: boolean }[];
  font: boolean;
}

async function decodeImage(url: string, createImage: () => HTMLImageElement): Promise<boolean> {
  const img = createImage();
  img.decoding = "async";
  img.src = url;
  try {
    if (typeof img.decode === "function") {
      await img.decode();
    } else {
      await new Promise<void>((resolve, reject) => {
        img.onload = () => resolve();
        img.onerror = () => reject(new Error(`failed to load ${url}`));
      });
    }
    return true;
  } catch {
    return false;
  }
}

/**
 * Fetches and decodes the sprites and loads the font, unless the player opted
 * out. Failures are reported, never thrown: a missing asset just loads later.
 */
export async function preloadTableAssets(
  env: PreloadEnvironment,
  deps: PreloadDeps = {}
): Promise<PreloadResult> {
  const skipped = preloadSkipReason(env);
  if (skipped) return { skipped, images: [], font: false };

  const createImage = deps.createImage ?? (() => new Image());
  const loadFont =
    deps.loadFont ??
    ((font: string) =>
      typeof document !== "undefined" && document.fonts
        ? document.fonts.load(font)
        : Promise.reject(new Error("FontFaceSet unavailable")));

  const [images, font] = await Promise.all([
    Promise.all(TABLE_SPRITES.map(async (url) => ({ url, ok: await decodeImage(url, createImage) }))),
    loadFont(TABLE_FONT).then(
      () => true,
      () => false
    ),
  ]);
  return { skipped: null, images, font };
}

/** Reads the player's opt-out settings from the browser. */
export function readPreloadEnvironment(reducedData: boolean): PreloadEnvironment {
  const prefersReducedMotion =
    typeof window !== "undefined" &&
    typeof window.matchMedia === "function" &&
    window.matchMedia("(prefers-reduced-motion: reduce)").matches;
  return { reducedData, prefersReducedMotion };
}

/** Runs `task` when the main thread is idle (falls back to a short timeout). */
export function whenIdle(task: () => void, timeoutMs = 2000): () => void {
  if (typeof window === "undefined") return () => {};
  const w = window as Window & {
    requestIdleCallback?: (cb: () => void, opts?: { timeout: number }) => number;
    cancelIdleCallback?: (id: number) => void;
  };
  if (typeof w.requestIdleCallback === "function") {
    const id = w.requestIdleCallback(task, { timeout: timeoutMs });
    return () => w.cancelIdleCallback?.(id);
  }
  const id = window.setTimeout(task, 200);
  return () => window.clearTimeout(id);
}

/**
 * Unlocks Web Audio on the first pointer, touch or key press, so the first
 * deal sound (fired from an effect) is not dropped by the autoplay policy.
 * Returns a cleanup that removes the listeners if no gesture happened.
 */
export function unlockAudioOnFirstGesture(
  prime: () => Promise<unknown> | void,
  target: Pick<Window, "addEventListener" | "removeEventListener"> = window
): () => void {
  const events = ["pointerdown", "touchstart", "keydown"] as const;
  const handler = () => {
    cleanup();
    void prime();
  };
  const cleanup = () => {
    for (const event of events) target.removeEventListener(event, handler, true);
  };
  for (const event of events) target.addEventListener(event, handler, { capture: true, passive: true });
  return cleanup;
}
