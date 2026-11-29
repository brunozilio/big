import { usd } from "sdk/providers/index.ts";
import { LOGO, keyConnect, keyWays } from "../shared/plumbing.ts";

export { base, catalog, check, headers, page, refresh, retriesAfterRefresh, tokens } from "../shared/plumbing.ts";

export function provider() {
  return {
    id: "maker-sub",
    name: "Maker Subscription",
    label: "Maker",
    logo: LOGO,
    access: "browser",
    rank: 210,
    slot: "0x6669_7874_7572_6500_0000_0000_0000_0001",
    window: 200_000,
    wire: "messages",
    path: "/messages",
    owns: ["mk-"],
    makers: [["mk", LOGO]],
    aliases: { small: "mk-small-2", large: "mk-large-2" },
    smallModel: "mk-small-2",
    priceDate: "2026-01-01",
    basis: "subscription",
    prices: {
      "mk-large-2": { ...usd(3, 15, 0.3, { short: 3.75, long: 6 }), laterDiscount: 0.5 },
      "mk-small-2": usd(1, 5, 0.1, { short: 1.25, long: 2 }),
    },
  };
}

export const ways = keyWays("Maker");

export const connect = keyConnect("Maker");
