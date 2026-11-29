export const spec = {
  name: "beta-ls",
  command: "beta-ls",
  args: ["--stdio"],
  extensionToLanguage: { ".beta": "beta", ".betax": "betax" },
  rootMarkers: ["beta.json"],
  install: { npm: ["beta-ls@1.0.0"] },
};
