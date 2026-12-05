import { spawnSync } from "node:child_process";

const steps = [
  {
    name: "cargo clippy",
    command: "cargo",
    args: ["clippy", "--workspace", "--all-targets", "--", "-D", "warnings"],
  },
  {
    name: "wasm-pack build",
    command: "wasm-pack",
    args: [
      "build",
      "crates/stratio-wasm",
      "--dev",
      "--target",
      "web",
      "--out-dir",
      "../../client/src/wasm",
    ],
  },
  {
    name: "client tsc",
    command: "pnpm",
    args: ["--dir", "client", "exec", "tsc", "--noEmit"],
  },
];

for (const step of steps) {
  console.log(`\n==> [${step.name}] ${step.command} ${step.args.join(" ")}`);
  const result = spawnSync(step.command, step.args, {
    stdio: "inherit",
    shell: process.platform === "win32",
  });

  if (result.error) {
    console.error(`Failed to start "${step.command}": ${result.error.message}`);
    process.exit(1);
  }

  if (result.status !== 0) {
    console.error(`Step "${step.name}" failed with exit code ${result.status ?? 1}`);
    process.exit(result.status ?? 1);
  }
}

console.log("\nAll verify checks passed.");
