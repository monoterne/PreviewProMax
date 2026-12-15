import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";

const binary = process.argv[2] ?? join("target", "release", process.platform === "win32" ? "preview-pro-max.exe" : "preview-pro-max");
const work = await mkdtemp(join(tmpdir(), "preview-pro-max-"));
function test(...args: string[]) {
  const cmd = Bun.spawnSync([binary, ...args], {
    stdout: "inherit", stderr: "inherit", timeout: 90_000,
    env: { ...process.env, PPM_PROFILE_DIR: work },
  });
  if (!cmd.success) throw new Error(`${args[0]} failed with status ${cmd.exitCode}`);
}
try {
  test("--smoke-test");
  const marker = join(work, "ui-passed");
  test("--ui-test", marker);
  if (!await Bun.file(marker).exists() || (await Bun.file(marker).text()).trim() !== "ok") throw new Error("The native UI test did not finish");
} finally {
  await rm(work, { recursive: true, force: true });
}
