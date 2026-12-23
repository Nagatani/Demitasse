//! プロジェクト名が Espresso だったときのクラス名。使っているアプリがすぐに動かなくならないように残してある

use wasm_bindgen::prelude::*;

use crate::DemitasseSession;

/// @deprecated `DemitasseSession` を使ってください。将来のバージョンで取り除きます
#[wasm_bindgen]
pub struct EspressoSession(DemitasseSession);

#[wasm_bindgen]
impl EspressoSession {
    #[wasm_bindgen(constructor)]
    pub fn new(source: &str, max_steps: u32, rng_seed: Option<u32>) -> EspressoSession {
        Self(DemitasseSession::new(source, max_steps, rng_seed))
    }

    pub fn from_files(
        names: Vec<String>,
        sources: Vec<String>,
        max_steps: u32,
        rng_seed: Option<u32>,
    ) -> EspressoSession {
        Self(DemitasseSession::from_files(names, sources, max_steps, rng_seed))
    }

    pub fn set_limits(
        &mut self,
        max_steps: u64,
        max_call_depth: u32,
        max_array_length: u32,
        max_output_bytes: Option<u32>,
    ) {
        self.0.set_limits(max_steps, max_call_depth, max_array_length, max_output_bytes);
    }

    pub fn set_locale(&mut self, locale: &str) -> bool {
        self.0.set_locale(locale)
    }

    pub fn set_max_output_bytes(&mut self, max_output_bytes: u32) {
        self.0.set_max_output_bytes(max_output_bytes);
    }

    pub fn run(&mut self) -> String {
        self.0.run()
    }

    pub fn provide_input(&mut self, line: &str) -> String {
        self.0.provide_input(line)
    }

    pub fn provide_eof(&mut self) -> String {
        self.0.provide_eof()
    }

    pub fn run_with_stdin(&mut self, stdin: &str) -> String {
        self.0.run_with_stdin(stdin)
    }
}
