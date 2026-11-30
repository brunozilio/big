import { usd } from "sdk/providers/index.ts";
import { LOGO, keyConnect, keyWays } from "../shared/plumbing.ts";

export { base, catalog, check, encode, frame, headers, page, refresh, retriesAfterRefresh, tokens } from "../shared/plumbing.ts";

export function provider() {
  return {
    id: "other-sub",
    name: "Other Subscription",
    label: "Other",
    logo: LOGO,
    access: "code",
    rank: 211,
    slot: "0x6669_7874_7572_6500_0000_0000_0000_0002",
    window: 400_000,
    owns: ["ot-"],
    makers: [["ot", LOGO]],
    tierModels: { background: "ot-small", "side-question": "ot-mid" },
    priceDate: "2026-01-01",
    basis: "subscription",
    prices: {
      "ot-big": usd(2, 8, 0.2, 0),
      "ot-mid": usd(1, 4, 0.1, 0),
      "ot-small": usd(0.5, 2, 0.05, 0),
    },
  };
}

export const ways = keyWays("Other");

export const connect = keyConnect("Other");
