#!/usr/bin/env node
/**
 * Адаптивный статический гейт сборки Stratio (AGENTS.md §7).
 * Проверяет только те крейты и таргеты, которые уже физически присутствуют в репозитории:
 * 1. cargo check --workspace — если есть корневой Cargo.toml и хотя бы один крейт в crates/;
 * 2. cargo check wasm32 + wasm-pack build — если есть crates/stratio-wasm/Cargo.toml;
 * 3. npm run build (tsc --noEmit + vite build) — если есть client/package.json.
 * Неблокирующе предупреждает о файлах > 300 строк чистого кода.
 */
import { execSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { extname, join, relative } from "node:path";

const ROOT = process.cwd();
const SOFT_CODE_LINE_LIMIT = 300;

function rustCheckEnv() {
  const denyFlags = "-D dead_code -D unused";
  const existing = process.env.RUSTFLAGS?.trim();
  const rustflags = existing ? `${existing} ${denyFlags}` : denyFlags;
  return { ...process.env, RUSTFLAGS: rustflags };
}

function runStep(title, cmd, cwd = ROOT, env = process.env) {
  console.log(`\n==> ${title}`);
  console.log(`    $ ${cmd}`);
  execSync(cmd, { cwd, env, stdio: "inherit" });
}

function hasAnyCrate() {
  const cratesDir = join(ROOT, "crates");
  if (!existsSync(join(ROOT, "Cargo.toml")) || !existsSync(cratesDir)) {
    return false;
  }
  return readdirSync(cratesDir).some((name) =>
    existsSync(join(cratesDir, name, "Cargo.toml")),
  );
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
  if (!existsSync(dir)) return;
  for (const name of readdirSync(dir)) {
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
  let executed = 0;

  if (hasAnyCrate()) {
    runStep("Rust workspace check", "cargo check --workspace", ROOT, rustCheckEnv());
    executed += 1;
  } else {
    console.log("[skip] Rust workspace (нет Cargo.toml / живых крейтов)");
  }

  if (existsSync(join(ROOT, "crates", "stratio-wasm", "Cargo.toml"))) {
    runStep(
      "WASM target check",
      "cargo check -p stratio-wasm --target wasm32-unknown-unknown",
      ROOT,
      rustCheckEnv(),
    );
    runStep(
      "Build WASM package",
      "wasm-pack build crates/stratio-wasm --target web --dev --out-dir ../../client/src/wasm-pkg",
    );
    executed += 2;
  } else {
    console.log("[skip] stratio-wasm (крейт ещё не создан)");
  }

  if (existsSync(join(ROOT, "client", "package.json"))) {
    runStep("Client TypeScript & Vite build", "npm run build", join(ROOT, "client"));
    executed += 1;
  } else {
    console.log("[skip] client/ (ещё не создан)");
  }

  const warnings = [];
  checkFileSizes(join(ROOT, "crates"), warnings);
  checkFileSizes(join(ROOT, "client", "src"), warnings);
  if (warnings.length > 0) {
    console.log("\n[WARN] Файлы превышают мягкий ориентир размера (неблокирующе):");
    for (const w of warnings) console.log(`  - ${w}`);
  }

  console.log(`\n[OK] verify.mjs пройден успешно (выполнено проверок: ${executed}).`);
} catch (err) {
  console.error("\n[FAIL] verify.mjs завершился с ошибкой.");
  process.exit(typeof err?.status === "number" ? err.status : 1);
}
