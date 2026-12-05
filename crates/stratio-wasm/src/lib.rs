use wasm_bindgen::prelude::wasm_bindgen;

#[wasm_bindgen(start)]
pub fn wasm_start() {
    #[cfg(debug_assertions)]
    console_error_panic_hook::set_once();
}
