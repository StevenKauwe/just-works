//! BrushWorks' demo page: lay down flat shapes, the way a film feeds the engine, then paint them in oil. This crate
//! is only the page's UI ([`app`]) and its drawing aid ([`stabilize`], which calms a finger- or mouse-drawn
//! outline); the scene and the painting are BrushWorks' WebAssembly binding, `brushworks-wasm`, whose functions
//! the page's Web Worker (`web/worker.js`) calls. Built by `just brushworks web`.

pub mod app;
pub mod stabilize;
