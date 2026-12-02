export type Os = "windows" | "linux" | "macos" | "other";

/** Pure so it can be tested; the page passes navigator values. Phones count as "other" so no desktop card is highlighted. */
export function detectOs(platform: string, userAgent: string): Os {
  const s = `${platform} ${userAgent}`;
  if (/android|iphone|ipad|ipod|cros/i.test(s)) return "other";
  if (/^win/i.test(platform) || /windows/i.test(userAgent)) return "windows";
  if (/^mac/i.test(platform) || /macintosh|mac os x/i.test(userAgent)) return "macos";
  if (/linux|x11/i.test(s)) return "linux";
  return "other";
}

export function currentOs(): Os {
  const nav = navigator as Navigator & { userAgentData?: { platform?: string } };
  return detectOs(nav.userAgentData?.platform ?? navigator.platform ?? "", navigator.userAgent ?? "");
}
