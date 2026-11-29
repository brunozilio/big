const asset = { url: "https://example.invalid/alpha-ls.gz", archive: "gzip", sha256: "00" };

const platforms = Object.fromEntries(
  ["macos", "linux", "windows"].flatMap((os) => ["aarch64", "x86_64"].map((arch) => [`${os}-${arch}`, asset])),
);

export const spec = {
  name: "alpha-ls",
  command: "alpha-ls",
  extensionToLanguage: { ".alpha": "alpha" },
  rootMarkers: ["alpha.toml"],
  install: { download: { program: "alpha-ls", platforms } },
};
