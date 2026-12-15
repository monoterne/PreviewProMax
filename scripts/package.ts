import { copyFile, mkdir } from "node:fs/promises";
import { join } from "node:path";
import { version } from "../package.json";
import { notices } from "./notices";

function run(...command: string[]) {
  const result = Bun.spawnSync(command, { stdout: "inherit", stderr: "inherit" });
  if (!result.success) throw new Error(`${command[0]} failed with status ${result.exitCode}`);
}

const [platform, variant] = process.argv.slice(2);
const host: Record<string, string> = { linux: "linux", darwin: "mac", win32: "win" };
if (platform !== host[process.platform]) throw new Error(`Build ${platform} packages on their native host`);
const metadata = Bun.spawnSync(["cargo", "metadata", "--no-deps", "--format-version=1", "--locked"], { stderr: "inherit" });
if (!metadata.success) throw new Error("Cannot read Cargo package metadata");
const { packages, target_directory } = JSON.parse(metadata.stdout.toString());
if (packages.find((pkg: { name: string }) => pkg.name === "preview-pro-max")?.version !== version)
  throw new Error("Version mismatch between package.json and Cargo.toml");
const release = join(target_directory, "release");
const artifacts = join(release, "bundle");
await mkdir(artifacts, { recursive: true });
const thirdParty = await notices(release);
if (platform === "win") process.env.PPM_NOTICES = thirdParty;
run("cargo", "build", "--release", "--locked", "--bin", "preview-pro-max");
const executable = join(release, platform === "win" ? "preview-pro-max.exe" : "preview-pro-max");
console.log(`Executable ${Bun.file(executable).size} bytes`);
if (platform === "mac") {
  const icon = variant || (Number(Bun.spawnSync(["sw_vers", "-productVersion"]).stdout.toString().split(".")[0]) >= 26 ? "adaptive" : "legacy");
  if (icon === "adaptive") run("bun", "run", "icons:mac");
  run("bash", "packaging/mac.sh", release, version, icon);
} else if (platform === "linux") {
  run("bash", "packaging/linux/build.sh", release, version);
} else {
  const machine = Bun.spawnSync(["rustc", "-vV"]).stdout.toString().match(/^host: (\w+)-pc-windows-msvc\s*$/m)?.[1];
  if (machine !== "x86_64" && machine !== "aarch64") throw new Error("Use an x64 or ARM64 Windows MSVC toolchain");
  const arch = machine === "aarch64" ? "arm64" : "x64";
  const output = join(artifacts, "windows");
  await mkdir(output, { recursive: true });
  const portable = `PreviewProMax${arch === "arm64" ? "-arm64" : ""}-portable.exe`;
  await copyFile(executable, join(output, portable));
  for (const file of ["LICENSE", "NOTICE", "LICENSE-APACHE", "LICENSE-BSD"])
    await copyFile(file, join(output, file));
  await copyFile(thirdParty, join(output, "THIRD-PARTY.txt.gz"));
  const compiler = Bun.which("makensis") || join(process.env["ProgramFiles(x86)"]!, "NSIS", "makensis.exe");
  const installer = join(output, `Preview_Pro_Max_${version}_${arch}-setup.exe`);
  run(compiler, "/V2", `/DVERSION=${version}`, `/DBINARY=${executable}`, `/DNOTICES=${thirdParty}`, `/DINSTALLER=${installer}`, "packaging/windows.nsi");
  console.log(`${installer} ${Bun.file(installer).size} bytes`);
}
