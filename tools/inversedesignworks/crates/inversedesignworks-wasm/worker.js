// The worker's script: a module from `wasm-bindgen --target web` starts only when its init runs.
import init from "./inversedesignworks_wasm.js";
await init();
