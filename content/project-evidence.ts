export type Source = {
  label: string;
  path: string;
  field?: string;
  lines?: string;
  variables?: boolean;
};

export const SOURCES: Source[] = [];
