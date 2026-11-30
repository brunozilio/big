import { expect, test } from "bun:test";
import { effects, execute, spec, summary } from "./WebFetch";

const URL = "https://docs.example.dev/guide/install";
const READING = { mainContent: true, cleanup: true, links: true, formats: true, emptyPageError: true };
const HTML = "text/html; charset=utf-8";

type Answer = { status?: number; url?: string; contentType?: string | null; body: string };

function run(answer: Answer, reading: Partial<typeof READING> = {}, url = URL): { content: string; isError: boolean; asked: any } {
  let asked: any;
  const ctx = {
    http: {
      reading: () => ({ ...READING, ...reading, configured: READING }),
      fetch: (request: any) => {
        asked = request;
        return { status: 200, url, contentType: null, ...answer };
      },
    },
  };
  const out: any = execute({ url, prompt: "p" }, ctx);
  return typeof out === "string" ? { content: out, isError: false, asked } : { ...out, asked };
}

const read = (body: string, contentType: string | null, url = URL, reading: Partial<typeof READING> = {}): string =>
  run({ body, contentType }, reading, url).content;

const html = (page: string): string => read(page, HTML);

const prose = (words: number): string => Array.from({ length: words }, (_, at) => `word${at}`).join(" ");

const times = (count: number, part: (at: number) => string): string => Array.from({ length: count }, (_, at) => part(at)).join("");

const shell = `<html><head>${"<script>x</script>".repeat(800)}</head><body><div id='root'></div></body></html>`;

test("it declares its host, its reader and what it needs", () => {
  expect(spec.reader).toEqual({ url: "url", lookingFor: "prompt" });
  expect(spec.input.required).toEqual(["url", "prompt"]);
  expect(effects({ url: "https://Docs.RS./serde?x=1", prompt: "p" })).toEqual([{ fetch: "docs.rs" }]);
  expect(effects({ url: "https://user@[::1]:80/", prompt: "p" })).toEqual([{ fetch: "::1" }]);
  expect(effects(null)).toEqual([{ fetch: null }]);
  expect(summary({ url: "https://docs.rs/", prompt: "p" })).toBe("https://docs.rs/");
  expect(execute({ prompt: "p" } as any, {})).toEqual({ content: "Missing required parameter `url`.", isError: true });
  expect(spec.profile).toEqual({ effects: ["read"], risk: "low", reversible: true, untrusted: true, sensitive: false });
});

test("a page is read as text, a refusal and a bad status are errors", () => {
  expect(run({ body: "<h1>Serde</h1><p>A framework.</p>" }).content).toBe("# Serde\n\nA framework.");
  expect(run({ status: 404, url: "https://x.dev/a", body: "" })).toMatchObject({ content: "https://x.dev/a answered 404", isError: true });
  const ctx = {
    http: {
      reading: () => READING,
      fetch: () => {
        throw new Error("private network");
      },
    },
  };
  expect(execute({ url: "https://localhost/", prompt: "p" }, ctx)).toEqual({ content: "private network", isError: true });
});

test("markdown is asked for before html, unless formats are off", () => {
  const asked = run({ body: "# Already markdown" });
  expect(asked.content).toBe("# Already markdown");
  expect(asked.asked.accept.startsWith("text/markdown")).toBe(true);
  expect(run({ body: "<p>Plain</p>" }, { formats: false }).asked).toEqual({ url: URL });
});

test("a page with no text is an error, not an answer", () => {
  const out = run({ body: shell }, {}, "https://app.dev/");
  expect(out.isError).toBe(true);
  expect(out.content).toContain("JavaScript");
  expect(out.content).toStartWith("https://app.dev/ has no readable text in its HTML (0 characters of text in ");
});

test("a long page is cut", () => {
  const out = read("a".repeat(5 << 20), "text/plain", "https://big.dev/");
  expect(out.length).toBeLessThan(100_000);
  expect(out).toEndWith("more characters cut]");
});

test("the main content comes first and the menus after it", () => {
  const text = html(
    `<html><body><header><a href='/'>Home</a> <a href='/blog'>Blog</a></header><nav><ul><li><a href='/a'>Menu A</a></li><li><a href='/b'>Menu B</a></li></ul></nav><main><h1>Install</h1><p>${prose(700)}</p></main><footer>Copyright footer</footer></body></html>`,
  );
  expect(text).toStartWith("# Install\n");
  const main = text.indexOf("word699");
  expect(main).toBeGreaterThan(0);
  expect(text.indexOf("Menu A")).toBeGreaterThan(main);
  expect(text.indexOf("Copyright footer")).toBeGreaterThan(main);
});

test("links are numbered once and listed at the end", () => {
  const page =
    "<body><p>See <a href='/guide/setup?utm_source=x'>setup</a>, <a href='https://docs.example.dev/guide/setup'>the same setup</a>, <a href='https://crates.io/serde'>serde</a>, <a href='#top'>top</a> and <a href='javascript:void(0)'>menu</a>.</p></body>";
  expect(html(page)).toBe(
    "See setup [1], the same setup [1], serde [2], top and menu.\n\nLinks (paths are on https://docs.example.dev):\n[1] /guide/setup\n[2] https://crates.io/serde",
  );
});

test("addresses are resolved, cleaned and encoded", () => {
  const page =
    "<body><p><a href='../up/./a b?x=1&amp;utm_medium=m&q=a/b#frag'>one</a> <a HREF=\"//Other.DEV:443/p/../q?\" class='x y' data-n=3>two</a> <a href='HTTPS://docs.example.dev:443/ação'>three</a> <a href='?page=2'>four</a> <a href='mailto:a@b.dev'>five</a> <a href='http://[::1]:8080/x'>six</a></p></body>";
  expect(html(page)).toBe(
    "one [1] two [2] three [3] four [4] five six [5]\n\nLinks (paths are on https://docs.example.dev):\n[1] /up/a%20b?x=1&q=a%2Fb\n[2] https://other.dev/q\n[3] /a%C3%A7%C3%A3o\n[4] /guide/install?page=2\n[5] http://[::1]:8080/x",
  );
});

test("hidden parts and controls repeated on every item are dropped", () => {
  const rows = times(6, (at) => `<li>Result ${at} explained <a href='/share/${at}'>Share</a> <button>Like</button></li>`);
  const text = html(
    `<body><div hidden>secret</div><p style='display: none'>gone</p><span aria-hidden='true'>icon</span><select><option>Brazil</option></select><ul>${rows}</ul></body>`,
  );
  for (const absent of ["secret", "gone", "icon", "Brazil", "Like", "Share", "[1]"]) expect(text).not.toContain(absent);
  expect(text).toContain("- Result 5 explained");
});

test("long runs of menu links outside the content shrink to one line", () => {
  const menu = times(30, (at) => `<li><a href='/topic/${at}'>Topic ${at}</a></li>`);
  const text = html(`<body><nav><ul>${menu}</ul></nav><main><h1>Guide</h1><p>${prose(700)}</p></main></body>`);
  expect(text).toContain("\nTopic 0 · Topic 1 · Topic 2");
  expect(text).toContain("(+22 more links)");
  expect(text).not.toContain("Topic 29");
  expect(text).not.toContain("Links");
});

test("a cut page lists only the links it kept and long addresses are left out", () => {
  const items = times(6_000, (at) => `<p>Item <a href='/item/${at}'>number ${at}</a></p>`);
  const page = `<body><p><a href='https://play.dev/?code=${"x".repeat(300)}'>Run</a></p>${items}</body>`;
  const short = read(page, "text/html", "https://x.dev/");
  expect([...short].length).toBeLessThanOrEqual(60_100);
  expect(short).toStartWith("Run\n\nItem number 0 [1]");
  expect(short).toContain("more characters cut");
  expect(short).toContain("\n[1] /item/0\n");
  expect(short.split("\n").pop()).toStartWith("[");
  expect(short).not.toContain("[6000]");
});

test("a main tag holding its own menus narrows to the article column", () => {
  const tools = times(12, (at) => `<li><a href='/tool/${at}'>Tool ${at}</a></li>`);
  expect(
    html(`<body><main><div class='tools'><ul>${tools}</ul></div><div class='body'><h1>Rust</h1><p>${prose(700)}</p></div></main></body>`),
  ).toStartWith("# Rust\n");
});

test("empty table cells and source line breaks leave no trace", () => {
  const page =
    "<body><table><tr><td></td><td class='v'> </td><td>1.</td><td><a href='/x'>Story</a>\n(site)</td></tr><tr><td></td><td>42 points</td></tr></table><p>One sentence\nbroken in the source.</p></body>";
  expect(html(page)).toBe(
    "1. | Story [1] (site)\n42 points\n\nOne sentence broken in the source.\n\nLinks (paths are on https://docs.example.dev):\n[1] /x",
  );
});

test("the title leads a page that starts without a heading and footnote marks go", () => {
  expect(
    html(
      "<html><head><title>Rust - Wikipedia</title></head><body><p>Rust is fast.<sup><a href='#cite_note-1'>[1]</a></sup></p></body></html>",
    ),
  ).toBe("# Rust - Wikipedia\n\nRust is fast.");
  expect(html("<html><head><title>Site</title></head><body><h1>Install</h1></body></html>")).toBe("# Install");
});

test("a list item holding a block stays on one line and code keeps its lines", () => {
  expect(html("<body><ul><li><p>Try it</p></li><li><div>Syntax</div></li></ul></body>")).toBe("- Try it\n- Syntax");
  expect(html("<body><pre><code><span>fn</span> main() {\n    <span>run</span>();\n}</code></pre></body>")).toBe(
    "```\nfn main() {\n    run();\n}\n```",
  );
});

test("entities decode and strangers stay", () => {
  expect(html("<body><p>a &amp; b&nbsp;&#x2764;&#39; &mdash; &bogus; & &ação;çã</p></body>")).toBe("a & b ❤' — &bogus; & &ação;çã");
});

test("unclosed items and raw text still make a tree", () => {
  expect(html("<body><ul><li>one<li>two <b>bold</b></ul><script>if (a < b) {}</script><p>x &amp; y</body>")).toBe("- one\n- two bold\n\nx & y");
  expect(html("<TITLE>Hi <b>there</b></TiTlE><p>after</p>")).toBe("# Hi <b>there</b>\n\nHi <b>there</b>\nafter");
});

test("a page nested without end is read flat past a depth", () => {
  const deep = `${"<b>".repeat(200_000)}deepest${"</b>".repeat(200_000)}`;
  expect(read(deep, "text/html", URL, { emptyPageError: false })).toBe("deepest");
  expect(html(deep)).toContain("(7 characters of text in 1400007 of markup)");
  expect(read(`<rss><channel><title>${deep}</title></channel></rss>`, "application/rss+xml")).toBe("# deepest");
});

test("five mebibytes of tags are read in one pass", () => {
  const five = 5 << 20;
  const open = "<i>".repeat(15_000);
  const pages = [
    "<title></title>".repeat(Math.floor(five / 15)),
    `${open}${"</x>".repeat(Math.floor((five - open.length) / 4))}`,
    "<SCRIPT>a</SCRIPT><Style>b</sTyle>".repeat(Math.floor(five / 34)),
  ];
  for (const page of pages) expect(read(page, "text/html")).toContain("no readable text");
}, 30_000);

test("a feed reads as its entries", () => {
  const rss =
    "<?xml version='1.0'?><rss><channel><title>Blog</title><item><title>Release 2.0</title><link>https://blog.dev/2</link><pubDate>Tue, 10 Nov 2026 10:00:00 GMT</pubDate><description><![CDATA[<p>Faster <b>builds</b>.</p>]]></description></item></channel></rss>";
  expect(read(rss, "application/rss+xml", "https://blog.dev/feed")).toBe(
    "# Blog\n\n- Release 2.0 (Tue, 10 Nov 2026 10:00:00 GMT) https://blog.dev/2\n  Faster builds.",
  );
  const atom =
    "<feed xmlns='http://www.w3.org/2005/Atom'><title>Log</title><entry><title>One</title><link href='https://log.dev/1'/><updated>2026-11-01</updated><summary>Short.</summary></entry></feed>";
  expect(read(atom, null, "https://log.dev/atom")).toBe("# Log\n\n- One (2026-11-01) https://log.dev/1\n  Short.");
  expect(read("<rss><日本:item kind=\"a\"><dc:title id='7'>Prefixed</dc:title></日本:item></rss>", "application/rss+xml")).toBe("- Prefixed");
});

test("a json list is one line per record with shared fields said once", () => {
  const body = `{"total": 2, "items": [
    {"name": "serde", "version": "1.0.2", "license": "MIT", "owner": {"login": "dtolnay"}, "yanked": null, "tags": ["a", "b"]},
    {"name": "toml", "version": "0.8.0", "license": "MIT", "owner": {"login": "epage"}, "yanked": null, "tags": []}
  ]}`;
  expect(read(body, "application/json", "https://x.dev/api")).toBe(
    "total: 2\nevery item: license=MIT\n[1] name=serde; owner.login=dtolnay; tags=a, b; version=1.0.2\n[2] name=toml; owner.login=epage; version=0.8.0",
  );
});

test("a json object loses its indentation and nulls and its numbers keep their value", () => {
  const body = '{\n  "name": "serde",\n  "homepage": null,\n  "deps": {\n    "std": "1"\n  }\n}';
  expect(read(body, null, "https://x.dev/api")).toBe('{"deps":{"std":"1"},"name":"serde"}');
  const numbers = '{"b": [1.0, 2.50, -0, 1e2, 12345678901234567890, 1e-7, 3], "a": "é\\n"}';
  expect(read(numbers, null, "https://x.dev/api")).toBe('{"a":"é\\n","b":[1.0,2.5,-0.0,100.0,12345678901234567890,1e-7,3]}');
  expect(read('{"a": 1,}', "application/json", "https://x.dev/api")).toBe('{"a": 1,}');
});

test("without main content the page reads in its own order", () => {
  const page = `<body><nav><p>Menu first</p></nav><main><h1>Install</h1><p>${prose(700)}</p></main></body>`;
  const text = read(page, "text/html", URL, { mainContent: false });
  expect(text).toStartWith("Menu first\n\n# Install");
  expect(text).not.toContain("around the main content");
});

test("without cleanup hidden parts, buttons and repeats stay", () => {
  const rows = times(6, (at) => `<li>Row ${at} <a href='/s/${at}'>Share</a></li>`);
  const text = read(`<body><div hidden>secret</div><button>Like</button><ul>${rows}</ul></body>`, "text/html", URL, { cleanup: false });
  for (const kept of ["secret", "Like", "Row 5 Share"]) expect(text).toContain(kept);
});

test("without the link list addresses stay beside their text", () => {
  const page = "<body><p>See <a href='/guide/setup'>setup</a> and <a href='/guide/setup'>again</a>.</p></body>";
  expect(read(page, "text/html", URL, { links: false })).toBe(
    "See setup [https://docs.example.dev/guide/setup] and again [https://docs.example.dev/guide/setup].",
  );
});

test("without formats json and feeds come back as sent", () => {
  const json = '{\n  "name": "serde",\n  "homepage": null\n}';
  expect(read(json, "application/json", URL, { formats: false })).toBe(json);
  const rss = "<rss><channel><title>Blog</title></channel></rss>";
  expect(read(rss, "application/rss+xml", URL, { formats: false })).toBe(rss);
});

test("without the empty page error a bare shell is read as it is", () => {
  expect(run({ body: shell, contentType: "text/html" }, { emptyPageError: false })).toMatchObject({ content: "", isError: false });
  expect(run({ body: shell, contentType: "text/html" }).isError).toBe(true);
});

test("without a main tag the column holding the prose leads", () => {
  const links = times(40, (at) => `<li><a href='/t/${at}'>Topic ${at}</a></li>`);
  expect(
    html(
      `<body><div id='layout'><div class='side'><ul>${links}</ul></div><div class='content'><div class='inner'><h2>Usage</h2><p>${prose(700)}</p></div></div></div></body>`,
    ),
  ).toStartWith("## Usage\n");
});

test("a prefixed tag in any script keeps its attributes and never breaks the reader", () => {
  const pieces = ["a", "日本", "é", ":", "x", "-", "/", " ", "=", '"', "'", ">", "<", "ü"];
  let seed = 0x2545f491;
  let page = "<rss><channel><title>T</title>";
  for (let round = 0; round < 2_000; round += 1) {
    let name = "";
    for (let part = 0; part < 1 + (seed % 8); part += 1) {
      seed = (seed ^ (seed << 13)) >>> 0;
      seed = (seed ^ (seed >>> 17)) >>> 0;
      seed = (seed ^ (seed << 5)) >>> 0;
      name += pieces[seed % pieces.length];
    }
    page += `<${name} k="v">t</${name}><${name}/>`;
  }
  for (const kind of ["application/rss+xml", "text/html"]) {
    expect(run({ body: page, contentType: kind }, { emptyPageError: false }).isError).toBe(false);
  }
});
