export type ObjectOperation = "put" | "get" | "head" | "delete" | "list";

export type ObjectAsked = {
  operation: ObjectOperation;
  place: string;
  key: string;
  size: number;
  sha256: string;
  contentType: string;
  absent: boolean;
  range: { start: number; end: number } | null;
  cursor: string | null;
  limit: number;
  renewed: boolean;
  environment: Record<string, string>;
};

export type ObjectRequest = {
  method: string;
  url: string;
  headers?: Record<string, string>;
  sha256Header?: string;
};

export type ObjectListing = { place: string; key: string; body: string };

export type ObjectPage = { objects: { key: string; size: number; modified?: number }[]; cursor?: string | null };

export type ObjectRefusal = { operation: ObjectOperation; status: number; body: string };

export type ObjectFailureKind = "missing" | "exists" | "auth" | "transient" | "permanent";

export type ObjectFailure = { kind: ObjectFailureKind; message?: string };

export type ObjectStorage = {
  objects: (asked: ObjectAsked, ctx: unknown) => ObjectRequest | Promise<ObjectRequest>;
  objectsListed: (listing: ObjectListing) => ObjectPage;
  objectsFailed?: (refusal: ObjectRefusal) => ObjectFailure;
  objectsEnvironment?: () => string[];
};
