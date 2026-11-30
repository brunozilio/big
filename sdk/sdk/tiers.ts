export const TIER_PURPOSES = [
  "background",
  "title",
  "suggestion",
  "recap",
  "side-question",
  "learning",
  "permission-suggestions",
  "permission-review",
  "follow-through",
  "reading",
  "script-adaptation",
  "device-tools",
  "stuck",
] as const;

export type TierPurpose = (typeof TIER_PURPOSES)[number];

export type Words = string | string[];
export type Spoken = { en?: string; es?: string; pt?: string };
export type ModelTier = {
  name: string;
  about?: string;
  label?: Spoken;
  session?: boolean;
  fallback?: string;
  weight?: string;
  aliases?: Words;
  purposes?: TierPurpose | TierPurpose[];
  modes?: Words;
  agents?: Words;
};
