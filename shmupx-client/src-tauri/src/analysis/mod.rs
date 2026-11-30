//! Análise local por scripts de jogo (ADR 004), com o motor de validação externo.
//!
//! O pipeline ONNX experimental (modelo placeholder, nunca usado na submissão) saiu: o ONNX Runtime
//! pré-compilado que vinha com ele (crate `ort`) exige AVX2/FMA e fazia o Client fechar ao abrir em
//! processadores sem AVX2 (ex.: Intel Core de 2ª e 3ª geração, erro 0xc000001d).

pub mod offline;

pub use offline::{AnalysisResult, analisar_run};
