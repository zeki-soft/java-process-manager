import { copyFileSync, mkdirSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const profile = process.argv[2] === "release" ? "release" : "debug";
const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const targetDir = path.resolve(root, "..", "..", "target", profile);
const destDir = path.join(root, "src-tauri", "resources");

mkdirSync(destDir, { recursive: true });
for (const name of ["java-managerd.exe", "java-manager.exe"]) {
  copyFileSync(path.join(targetDir, name), path.join(destDir, name));
}
