import { Application } from "pixi.js";
import initWasm from "./wasm/stratio_wasm.js";

async function bootstrap(): Promise<void> {
  await initWasm();

  const root = document.getElementById("app");
  if (!root) {
    throw new Error("Missing #app container");
  }

  const app = new Application();
  await app.init({
    resizeTo: window,
    background: 0x0b0f17,
    antialias: true,
  });

  root.appendChild(app.canvas);
}

void bootstrap();
