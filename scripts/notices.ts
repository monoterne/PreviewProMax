import { readdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";

type Package = {
  name: string;
  version: string;
  manifest_path: string;
  license: string | null;
  authors: string[];
  repository: string | null;
};

function output(...command: string[]) {
  const result = Bun.spawnSync(command, { stderr: "inherit" });
  if (!result.success) throw new Error(`${command.join(" ")} failed`);
  return result.stdout.toString();
}

function packages(): Package[] {
  const host = output("rustc", "-vV").match(/^host: (\S+)/m)![1];
  const metadata = output("cargo", "metadata", "--locked", "--format-version=1", "--filter-platform", host);
  return JSON.parse(metadata).packages;
}

// Cargo vendor follows mupdf-sys's include list, which omits these upstream
// notices. Save a copy beside the packaging scripts in the source tarball.
const native = Bun.file("packaging/mupdf-notices.txt");
function nativeNotices(deps: Package[]) {
  const mupdf = deps.find(pkg => pkg.name === "mupdf-sys")!;
  const root = join(dirname(mupdf.manifest_path), "mupdf");
  const files = [
    "resources/fonts/urw/OFL.txt", "thirdparty/freetype/docs/FTL.TXT",
    "thirdparty/harfbuzz/COPYING", "thirdparty/jbig2dec/LICENSE",
    "thirdparty/lcms2/LICENSE", "thirdparty/libjpeg/README",
    "thirdparty/openjpeg/LICENSE", "thirdparty/zlib/LICENSE",
  ];
  return files.map(file => `MuPDF / ${file}\n\n${readFileSync(join(root, file), "utf8")}`).join("\n\n");
}

if (import.meta.main) await Bun.write(native, nativeNotices(packages()));

export async function notices(release: string) {
  // Select normal dependencies of the native executable, excluding tests,
  // build tools and proc macros even when they occur in Cargo.lock.
  const tree = output("cargo", "tree", "--locked", "--edges", "normal,no-proc-macro", "--prefix", "none");
  const linked = new Set(tree.match(/^\S+ v\S+/gm));
  const deps = packages().filter(pkg => linked.has(`${pkg.name} v${pkg.version}`));
  const texts = new Map<string, string[]>();
  const index = ["Preview Pro Max third-party notices", ""];
  for (const pkg of deps) {
    if (pkg.name === "preview-pro-max") continue;
    const label = `${pkg.name} ${pkg.version}`;
    index.push(`${label}  ${pkg.license ?? "see license text"}  ${pkg.repository ?? ""}`, ...pkg.authors);
    const dir = dirname(pkg.manifest_path);
    for (const file of readdirSync(dir, { withFileTypes: true })) {
      if (!file.isFile() || !/^(?:licen[cs]e|copying|unlicen[cs]e|notice|copyright)/i.test(file.name)) continue;
      const text = readFileSync(join(dir, file.name), "utf8").replaceAll("\r\n", "\n").trim();
      if (!text) continue;
      if (!texts.has(text)) texts.set(text, []);
      texts.get(text)!.push(`${label} / ${file.name}`);
    }
  }
  for (const [text, sources] of texts) index.push("", ...sources, "", text);
  index.push("", "Embedded CFF fixture / FoxitSerif", await Bun.file("tests/fixtures/native/LICENSE_FOXIT").text());
  index.push("", await native.exists() ? await native.text() : nativeNotices(deps));
  const file = join(release, "THIRD-PARTY.txt.gz");
  await Bun.write(file, Bun.gzipSync(Buffer.from(index.join("\n")), { level: 9 }));
  return file;
}
