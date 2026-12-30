//! Thing 2 native desktop widget host (`thing-hbgpu` + `wgpu 30` GPU renderer + `winit 0.30.13` + WireGuard WS).

pub mod app;
pub mod backdrop;
pub mod cli;
pub mod commands;
pub mod demo;
pub mod gpu;
pub mod hbgpu_wgpu;
pub mod host;
pub mod input;
pub mod mosaic;
pub mod ws_client;

pub use ws_client as ws;
