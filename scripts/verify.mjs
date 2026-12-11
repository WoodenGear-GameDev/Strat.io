#!/usr/bin/env node
/**
 * Статический гейт проверки сборки Stratio (AGENTS.md §7).
 * Проверяет:
 * 1. cargo check --workspace
 * 2. cargo check -p stratio-wasm --target wasm32-unknown-unknown + сборка .wasm
 * 3. tsc --noEmit и vite build в client/
 * Дополнительно печатает неблокирующее предупреждение для файлов > 300 строк чистого кода.
 */
import { execSync } from "node:child_process";
import { readdirSync, readFileSync, statSync } from "node:fs";
import { extname, join, relative } from "node:path";

const ROOT = process.cwd();
const SOFT_CODE_LINE_LIMIT = 300;

function runStep(title, cmd, cwd = ROOT) {
  console.log(`\n==> ${title}`);
  console.log(`    $ ${cmd}`);
  execSync(cmd, { cwd, stdio: "inherit" });
}

function countCodeLines(filePath) {
  const text = readFileSync(filePath, "utf8");
  let count = 0;
  let inBlockComment = false;
  for (const rawLine of text.split(/\r?\n/)) {
    const line = rawLine.trim();
    if (!line) continue;
    if (inBlockComment) {
      if (line.includes("*/")) inBlockComment = false;
      continue;
    }
    if (line.startsWith("/*")) {
      if (!line.includes("*/")) inBlockComment = true;
      continue;
    }
    if (line.startsWith("//") || line.startsWith("#")) continue;
    count += 1;
  }
  return count;
}

function checkFileSizes(dir, warnings) {
  let entries;
  try {
    entries = readdirSync(dir);
  } catch {
    return;
  }
  for (const name of entries) {
    if (name === "node_modules" || name === "target" || name === "dist" || name === "wasm-pkg") {
      continue;
    }
    const full = join(dir, name);
    const st = statSync(full);
    if (st.isDirectory()) {
      checkFileSizes(full, warnings);
    } else if ([".rs", ".ts"].includes(extname(name))) {
      const codeLines = countCodeLines(full);
      if (codeLines > SOFT_CODE_LINE_LIMIT) {
        warnings.push(`${relative(ROOT, full)}: ${codeLines} строк кода (ориентир <= ${SOFT_CODE_LINE_LIMIT})`);
      }
    }
  }
}

try {
  runStep("1/4 Rust workspace check", "cargo check --workspace");
  runStep(
    "2/4 WASM target check",
    "cargo check -p stratio-wasm --target wasm32-unknown-unknown",
  );
  runStep(
    "3/4 Build WASM package",
    "wasm-pack build crates/stratio-wasm --target web --dev --out-dir ../../client/src/wasm-pkg",
  );
  runStep("4/4 Client TypeScript & Vite build", "npm run build", join(ROOT, "client"));

  const warnings = [];
  checkFileSizes(join(ROOT, "crates"), warnings);
  checkFileSizes(join(ROOT, "client", "src"), warnings);
  if (warnings.length > 0) {
    console.log("\n[WARN] Файлы превышают мягкий ориентир размера (неблокирующе):");
    for (const w of warnings) console.log(`  - ${w}`);
  }

  console.log("\n[OK] verify.mjs пройден успешно.");
} catch (err) {
  console.error("\n[FAIL] verify.mjs завершился с ошибкой.");
  process.exit(typeof err?.status === "number" ? err.status : 1);
}
