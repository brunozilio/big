import { usd } from "sdk/providers/index.ts";
import { LOGO } from "../shared/plumbing.ts";

export { base, catalog, check, headers, page, refresh, retriesAfterRefresh, tokens } from "../shared/plumbing.ts";

export function provider() {
  return {
    id: "reseller-sub",
    name: "Reseller Subscription",
    label: "Reseller",
    logo: LOGO,
    access: "browser",
    rank: 212,
    slot: "0x6669_7874_7572_6500_0000_0000_0000_0003",
    window: 100_000,
    wire: "messages",
    path: "/messages",
    smallModel: "mk-small-r",
    priceDate: "2026-01-01",
    basis: "subscription",
    prices: {
      "mk-large-2": usd(3, 15, 0.3, 3.75),
      "mk-small-2": usd(1, 5, 0.1, 1.25),
      "ot-big": usd(2, 8, 0.2, 0),
    },
  };
}
