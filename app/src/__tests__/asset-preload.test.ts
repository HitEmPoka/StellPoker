import { describe, expect, it, vi } from "vitest";
import {
  TABLE_FONT,
  TABLE_SPRITES,
  preloadSkipReason,
  preloadTableAssets,
  unlockAudioOnFirstGesture,
} from "@/lib/asset-preload";
import nextConfig from "../../next.config";

function fakeImage(fail: Set<string> = new Set()) {
  const created: { src: string; decoding: string }[] = [];
  const createImage = () => {
    const img = {
      src: "",
      decoding: "",
      decode() {
        return fail.has(this.src) ? Promise.reject(new Error("404")) : Promise.resolve();
      },
    };
    created.push(img);
    return img as unknown as HTMLImageElement;
  };
  return { created, createImage };
}

describe("preloadSkipReason", () => {
  it("goes ahead when the player has not opted out", () => {
    expect(preloadSkipReason({ reducedData: false, prefersReducedMotion: false })).toBeNull();
  });

  it("skips in reduced-data mode, which wins over reduced motion", () => {
    expect(preloadSkipReason({ reducedData: true, prefersReducedMotion: true })).toBe("reduced-data");
  });

  it("skips when the player prefers reduced motion", () => {
    expect(preloadSkipReason({ reducedData: false, prefersReducedMotion: true })).toBe("reduced-motion");
  });
});

describe("preloadTableAssets", () => {
  it("decodes every seat sprite and loads the card font", async () => {
    const { created, createImage } = fakeImage();
    const loadFont = vi.fn().mockResolvedValue([]);
    const result = await preloadTableAssets(
      { reducedData: false, prefersReducedMotion: false },
      { createImage, loadFont }
    );
    expect(result.skipped).toBeNull();
    expect(created.map((img) => img.src)).toEqual([...TABLE_SPRITES]);
    expect(created.every((img) => img.decoding === "async")).toBe(true);
    expect(result.images.every((img) => img.ok)).toBe(true);
    expect(loadFont).toHaveBeenCalledWith(TABLE_FONT);
    expect(result.font).toBe(true);
  });

  it("reports failures instead of throwing", async () => {
    const { createImage } = fakeImage(new Set(["/cat_sprites/bot.png"]));
    const result = await preloadTableAssets(
      { reducedData: false, prefersReducedMotion: false },
      { createImage, loadFont: () => Promise.reject(new Error("offline")) }
    );
    expect(result.images.find((img) => img.url === "/cat_sprites/bot.png")?.ok).toBe(false);
    expect(result.images.filter((img) => img.ok)).toHaveLength(TABLE_SPRITES.length - 1);
    expect(result.font).toBe(false);
  });

  it("fetches nothing when the player opted out", async () => {
    const createImage = vi.fn();
    const loadFont = vi.fn();
    const result = await preloadTableAssets(
      { reducedData: true, prefersReducedMotion: false },
      { createImage, loadFont }
    );
    expect(result).toEqual({ skipped: "reduced-data", images: [], font: false });
    expect(createImage).not.toHaveBeenCalled();
    expect(loadFont).not.toHaveBeenCalled();
  });
});

describe("unlockAudioOnFirstGesture", () => {
  it("primes audio once on the first gesture and then stops listening", () => {
    const target = new EventTarget() as unknown as Window;
    const prime = vi.fn();
    unlockAudioOnFirstGesture(prime, target);
    target.dispatchEvent(new Event("keydown"));
    target.dispatchEvent(new Event("pointerdown"));
    expect(prime).toHaveBeenCalledTimes(1);
  });

  it("cleanup removes the listeners if no gesture happened", () => {
    const target = new EventTarget() as unknown as Window;
    const prime = vi.fn();
    const cleanup = unlockAudioOnFirstGesture(prime, target);
    cleanup();
    target.dispatchEvent(new Event("touchstart"));
    expect(prime).not.toHaveBeenCalled();
  });
});

describe("static asset cache headers", () => {
  it("serves sprites, icons and music with a long immutable cache", async () => {
    const rules = await nextConfig.headers!();
    for (const source of ["/cat_sprites/:path*", "/icons/:path*", "/music/:path*"]) {
      const rule = rules.find((r) => r.source === source);
      expect(rule?.headers).toContainEqual({
        key: "Cache-Control",
        value: "public, max-age=31536000, immutable",
      });
    }
  });
});
