//! inversedesignworks in a browser. Start the package's `worker.js` as a module worker (`new Worker(url, { type:
//! "module" })`; it loads this module and runs its init): post it a
//! `WorkRequest` as a JSON string and it fits TabICL and runs the whole tournament off the page's thread, posting
//! back JSON strings: `{"state":"ready"}` once loaded, then `{"state":"status","text":...}` while it reads weights,
//! `{"state":"generation","generation":...}` after each generation, and finally `{"state":"done","result":...}` or
//! `{"state":"error","error":...}`. To stop a tournament, terminate the worker.
//!
//! Which package: `pkg/` when the work will run on the GPU (a real WebGPU adapter and at least `cardRows()`
//! records), since WebGPU beats the CPU's threads there; otherwise `pkg-threaded/` (the CPU on every core, and no
//! WebGPU) on a cross-origin-isolated page, else `pkg/` (one thread). The timings behind it are in the README.
//!
//! ```js
//! import init, { cardRows } from "./pkg/inversedesignworks_wasm.js";
//! await init();
//! const adapter = await navigator.gpu?.requestAdapter();
//! const gpu = adapter && adapter.info.isFallbackAdapter !== true && records >= cardRows();
//! const pkg = gpu || !crossOriginIsolated ? "pkg/" : "pkg-threaded/";
//! const worker = new Worker(pkg + "worker.js", { type: "module" });
//! ```
//!
//! The threaded worker starts one CPU thread per core (up to 32) before accepting messages and posting `ready`.
//!
//! The weights are fetched from `weights/` beside the worker script: the 16-bit TabICL v2 bundles that
//! `just priorworks weights` makes, each a parts list (`regressor-v2-half.json`, `classifier-v2-half.json`)
//! and its parts. Only the kinds the request's outcomes need are fetched.
//!
//! `read_workbook` (usable on the page itself, too) turns a workbook file's bytes into its sheets and a starting
//! set of columns.

/// The largest request a worker accepts, the largest weight part and the largest whole weight bundle.
pub const MAX_REQUEST_BYTES: usize = 24_000_000;
pub const MAX_PART_BYTES: usize = 16 << 20;
pub const MAX_WEIGHT_BYTES: usize = 64 << 20;

/// A workbook's sheet names, warnings and formula count, and one sheet as a dataset with inferred columns, as JSON.
pub fn workbook_json(bytes: &[u8], sheet: usize) -> Result<String, String> {
    let book = inversedesignworks::Book::read(bytes)?;
    let dataset = book.dataset(sheet)?;
    let columns = dataset.infer_columns();
    let sheets: Vec<_> = book.sheets.iter().map(|s| &s.name).collect();
    Ok(serde_json::json!({
        "sheets": sheets,
        "warnings": book.warnings,
        "formulas": book.formulas(),
        "dataset": dataset,
        "columns": columns,
    })
    .to_string())
}

#[cfg(target_arch = "wasm32")]
mod browser {
    use inversedesignworks::{Choice, Kind, Ran, Role, WorkRequest, WorkResult};
    use serde_json::{Value, json};
    use wasm_bindgen::{JsCast, JsError, closure::Closure, prelude::wasm_bindgen};
    use wasm_bindgen_futures::JsFuture;
    use web_sys::{DedicatedWorkerGlobalScope, MessageEvent, Response};

    /// `read_workbook(bytes, sheet)`: see `workbook_json`.
    #[wasm_bindgen]
    pub fn read_workbook(bytes: &[u8], sheet: usize) -> Result<String, JsError> {
        super::workbook_json(bytes, sheet).map_err(|e| JsError::new(&e))
    }

    /// `cardRows()`: the records from which `auto` runs on the GPU (`CARD_ROWS`); below it the work runs on the CPU,
    /// so a cross-origin-isolated page loads `pkg-threaded/` for it even when the browser has WebGPU.
    #[wasm_bindgen(js_name = cardRows)]
    pub fn card_rows() -> usize {
        inversedesignworks::CARD_ROWS
    }

    fn send(scope: &DedicatedWorkerGlobalScope, value: Value) {
        // Posting a string cannot fail short of the worker being torn down, when there is no one to tell.
        let _ = scope.post_message(&value.to_string().into());
    }

    async fn fetch(scope: &DedicatedWorkerGlobalScope, url: &str) -> Result<Vec<u8>, String> {
        let r: Response = JsFuture::from(scope.fetch_with_str(url))
            .await
            .map_err(|_| format!("Could not download {url}"))?
            .dyn_into()
            .map_err(|_| format!("{url}: not a response"))?;
        if !r.ok() {
            return Err(format!("{url}: HTTP {}", r.status()));
        }
        let body = r
            .array_buffer()
            .map_err(|_| format!("Could not read {url}"))?;
        let body = JsFuture::from(body)
            .await
            .map_err(|_| format!("Could not read {url}"))?;
        let bytes = js_sys::Uint8Array::new(&body);
        if bytes.length() as usize > super::MAX_PART_BYTES {
            return Err(format!("{url} is larger than a weight part may be"));
        }
        Ok(bytes.to_vec())
    }

    async fn weights(scope: &DedicatedWorkerGlobalScope, kind: &str) -> Result<Vec<u8>, String> {
        let manifest = fetch(scope, &format!("weights/{kind}-v2-half.json")).await?;
        let manifest = String::from_utf8(manifest).map_err(|e| e.to_string())?;
        let (total, parts) =
            priorworks::store::read_parts_manifest(&manifest).map_err(|e| e.to_string())?;
        if total > super::MAX_WEIGHT_BYTES {
            return Err(format!(
                "The {kind} weights are larger than the memory budget"
            ));
        }
        let mut bytes = Vec::with_capacity(total);
        for (i, (name, size)) in parts.iter().enumerate() {
            let text = format!("Reading {kind} weights, part {} of {}…", i + 1, parts.len());
            send(scope, json!({"state": "status", "text": text}));
            let part = fetch(scope, &format!("weights/{name}")).await?;
            if part.len() != *size {
                return Err(format!(
                    "{name} is {} bytes, the parts list says {size}",
                    part.len()
                ));
            }
            bytes.extend(part);
        }
        Ok(bytes)
    }

    async fn tournament(
        scope: &DedicatedWorkerGlobalScope,
        text: &str,
    ) -> Result<(WorkResult, Ran), String> {
        let req: WorkRequest = serde_json::from_str(text).map_err(|e| e.to_string())?;
        req.validate()?;
        let needs = |kind: Kind| {
            req.columns
                .iter()
                .any(|c| c.role == Role::Output && c.kind == kind)
        };
        let reg = match needs(Kind::Number) {
            true => Some(weights(scope, "regressor").await?),
            false => None,
        };
        let class = match needs(Kind::Category) {
            true => Some(weights(scope, "classifier").await?),
            false => None,
        };
        send(scope, json!({"state": "status", "text": "Fitting TabICL…"}));
        inversedesignworks::run(&req, reg, class, Choice::Auto, |g| {
            send(scope, json!({"state": "generation", "generation": g}))
        })
        .await
    }

    #[wasm_bindgen(start)]
    pub fn start() {
        // On a page (not in a worker) this module only offers read_workbook.
        let Ok(scope) = js_sys::global().dyn_into::<DedicatedWorkerGlobalScope>() else {
            return;
        };
        #[cfg(feature = "wasm-threads")]
        wasm_bindgen_futures::spawn_local(async move {
            // Each thread needs its own stack in the 2 GiB of shared memory.
            let n = (scope.navigator().hardware_concurrency() as usize).clamp(1, 32);
            if let Err(error) = JsFuture::from(wasm_bindgen_rayon::init_thread_pool(n)).await {
                let reason = js_sys::JsString::from("").concat(&error);
                let error = format!("the CPU threads could not start: {reason}");
                send(&scope, json!({"state": "error", "error": error}));
                return;
            }
            listen(scope);
        });
        #[cfg(not(feature = "wasm-threads"))]
        listen(scope);
    }

    fn listen(scope: DedicatedWorkerGlobalScope) {
        let target = scope.clone();
        let on_message = Closure::<dyn FnMut(MessageEvent)>::new(move |event: MessageEvent| {
            let Some(text) = event
                .data()
                .as_string()
                .filter(|s| s.len() <= super::MAX_REQUEST_BYTES)
            else {
                let error = "Send a WorkRequest as a JSON string of at most 24 MB";
                send(&target, json!({"state": "error", "error": error}));
                return;
            };
            let scope = target.clone();
            wasm_bindgen_futures::spawn_local(async move {
                match tournament(&scope, &text).await {
                    Ok((result, ran)) => send(
                        &scope,
                        json!({"state": "done","device":ran.to_string(), "result": result}),
                    ),
                    Err(error) => send(&scope, json!({"state": "error", "error": error})),
                }
            });
        });
        scope.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
        // The handler lives as long as the worker.
        on_message.forget();
        send(&scope, json!({"state": "ready"}));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn workbook_json_lists_sheets_and_columns() {
        let json = super::workbook_json(b"x,kind\n1,a\n2,b\n", 0).unwrap();
        let v: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(v["sheets"], serde_json::json!(["Sheet1"]));
        assert_eq!(v["dataset"]["rows"][1], serde_json::json!(["2", "b"]));
        assert_eq!(v["columns"][1]["kind"], "Category");
        assert!(super::workbook_json(b"x\n1\n", 3).is_err());
    }
}
