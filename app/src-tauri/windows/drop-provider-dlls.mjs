// beforeBundleCommand of the Windows installer build (tauri.bundle.windows.json), run from app/.
// ort copies its CUDA and TensorRT provider DLLs (95 MB) beside the exe, and the MSI bundler takes
// every DLL there. The app never needs them: the CUDA pack downloads its own.
import { readdirSync, rmSync } from "node:fs";

const dir = "../target/release";
for (const name of readdirSync(dir)) {
  if (/^onnxruntime_providers_.*\.dll$/.test(name)) {
    rmSync(`${dir}/${name}`);
    console.log(`left out of the installers: ${name}`);
  }
}
